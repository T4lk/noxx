//! Blocking `Read + Seek` over HTTP range requests. This is the old localhost proxy
//! (youtube/proxy.rs) without the HTTP server: upstream is fetched in ranged chunks (1 MiB to
//! start fast, then 4 MiB, because unranged googlevideo requests are throttled to ~2x
//! realtime), network hiccups are retried, and a link that dies mid-stream (403 / 410) is
//! swapped for a fresh one (YouTube: yt-dlp with the same itag; SoundCloud: re-resolved).
//! The next chunk is fetched in the background while the current one is read.

use std::collections::VecDeque;
use std::io::{self, Read, Seek, SeekFrom};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use anyhow::{anyhow, bail, Result};

use super::{block_on, Refresh};
use crate::Core;

const FIRST_CHUNK: u64 = 1 << 20;
const CHUNK: u64 = 4 << 20;
/// Chunks kept in memory (the head and the tail of a file are often read alternately).
const KEEP: usize = 3;
const MAX_HICCUPS: u32 = 4;
const MAX_DEAD: u32 = 2;

fn client() -> &'static reqwest::Client {
    static C: OnceLock<reqwest::Client> = OnceLock::new();
    C.get_or_init(|| {
        reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(8))
            .read_timeout(Duration::from_secs(20))
            .pool_idle_timeout(Duration::from_secs(90))
            .build()
            .expect("http client")
    })
}

#[derive(Debug)]
enum FetchErr {
    /// 4xx: the link is dead (expired / refused).
    Dead(u16),
    Net(String),
}

struct Fetched {
    /// 206, or 200 when the server ignored the range (whole file in `body`).
    partial: bool,
    total: Option<u64>,
    body: Vec<u8>,
}

async fn fetch(url: String, headers: Vec<(String, String)>, a: u64, b: u64) -> Result<Fetched, FetchErr> {
    let mut req = client().get(&url).header("Range", format!("bytes={a}-{b}"));
    for (k, v) in &headers {
        req = req.header(k.as_str(), v.as_str());
    }
    let res = req.send().await.map_err(|e| FetchErr::Net(e.without_url().to_string()))?;
    let status = res.status().as_u16();
    if res.status().is_client_error() {
        return Err(FetchErr::Dead(status));
    }
    if status != 206 && status != 200 {
        return Err(FetchErr::Net(format!("upstream answered {status}")));
    }
    let total = res
        .headers()
        .get("content-range")
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.rsplit('/').next())
        .and_then(|s| s.trim().parse().ok());
    let body = res.bytes().await.map_err(|e| FetchErr::Net(e.without_url().to_string()))?.to_vec();
    Ok(Fetched { partial: status == 206, total, body })
}

type Ahead = (u64, tokio::task::JoinHandle<Result<Fetched, FetchErr>>);

pub struct HttpReader {
    core: Arc<Core>,
    url: String,
    headers: Vec<(String, String)>,
    refresh: Option<Refresh>,
    len: Option<u64>,
    pos: u64,
    /// (start offset, bytes), most recent last.
    chunks: VecDeque<(u64, Vec<u8>)>,
    ahead: Option<Ahead>,
    /// The last read continued right after the previous chunk (use big chunks).
    sequential: bool,
}

impl HttpReader {
    /// Opens the stream: fetches the first chunk (and learns the size when `len` is None).
    pub fn open(core: Arc<Core>, url: String, headers: Vec<(String, String)>, len: Option<u64>, refresh: Option<Refresh>) -> Result<HttpReader> {
        let mut r = HttpReader { core, url, headers, refresh, len, pos: 0, chunks: VecDeque::new(), ahead: None, sequential: true };
        r.load(0).map_err(|e| anyhow!("{e}"))?;
        Ok(r)
    }

    pub fn len(&self) -> Option<u64> {
        self.len
    }

    pub fn url(&self) -> &str {
        &self.url
    }

    /// Swaps a dead link for a fresh one.
    fn renew(&mut self) -> Result<()> {
        let Some(refresh) = self.refresh.clone() else { bail!("the stream link expired") };
        let core = self.core.clone();
        let dead = self.url.clone();
        let len = self.len;
        let url = block_on(&self.core, async move {
            match refresh {
                Refresh::YouTube { video_id, method } => {
                    let method: &'static str = if method == "ytdlp" { "ytdlp" } else { "innertube" };
                    let dead = crate::features::youtube::Stream::from_url(dead, method, None, None, None);
                    let s = core.yt.replace_dead(&video_id, &dead).await.map_err(|e| anyhow!(e))?;
                    if s.clen.is_some() && len.is_some() && s.clen != len {
                        // A different file: the player re-resolves on error.
                        bail!("the replacement YouTube link is a different file");
                    }
                    Ok(s.url)
                }
                Refresh::SoundCloud { track_id } => {
                    core.sc.forget_stream(&track_id);
                    let info = core.sc.stream(&track_id).await.map_err(|e| anyhow!(e.to_string()))?;
                    if info.protocol != "progressive" {
                        bail!("SoundCloud switched this track to HLS");
                    }
                    Ok(info.url)
                }
            }
        })?;
        log::info!("stream: replaced a dead link");
        self.url = url;
        if let Some((_, h)) = self.ahead.take() {
            h.abort();
        }
        Ok(())
    }

    fn chunk_size(&self) -> u64 {
        if self.sequential && !self.chunks.is_empty() { CHUNK } else { FIRST_CHUNK }
    }

    fn range_for(&self, start: u64, size: u64) -> (u64, u64) {
        let mut end = start + size - 1;
        if let Some(len) = self.len {
            end = end.min(len.saturating_sub(1));
        }
        (start, end)
    }

    /// Fetches the chunk starting at `start` (retries, dead-link swaps) and keeps it.
    fn load(&mut self, start: u64) -> io::Result<()> {
        let size = self.chunk_size();
        let mut hiccups = 0;
        let mut dead = 0;
        loop {
            // A background fetch for exactly this spot?
            let res = match self.ahead.take() {
                Some((at, h)) if at == start => block_on(&self.core, h).unwrap_or_else(|e| Err(FetchErr::Net(e.to_string()))),
                other => {
                    if let Some((_, h)) = other {
                        h.abort();
                    }
                    let (a, b) = self.range_for(start, size);
                    let fut = fetch(self.url.clone(), self.headers.clone(), a, b);
                    block_on(&self.core, fut)
                }
            };
            match res {
                Ok(f) => {
                    if f.body.is_empty() {
                        hiccups += 1;
                    } else if f.partial || start == 0 {
                        if let Some(t) = f.total {
                            self.len = Some(t);
                        } else if !f.partial {
                            // No range support: the whole file came back.
                            self.len = Some(f.body.len() as u64);
                        }
                        self.keep(start, f.body);
                        return Ok(());
                    } else {
                        return Err(io::Error::other("the server doesn't support seeking"));
                    }
                }
                Err(FetchErr::Dead(code)) => {
                    dead += 1;
                    if dead > MAX_DEAD {
                        return Err(io::Error::other(format!("upstream answered {code}")));
                    }
                    log::warn!("stream: upstream {code} at {start}, replacing link");
                    self.renew().map_err(|e| io::Error::other(e.to_string()))?;
                }
                Err(FetchErr::Net(e)) => {
                    hiccups += 1;
                    log::warn!("stream: {e} (try {hiccups})");
                }
            }
            if hiccups > MAX_HICCUPS {
                return Err(io::Error::new(io::ErrorKind::TimedOut, "the network keeps failing"));
            }
            if hiccups > 0 {
                std::thread::sleep(Duration::from_millis(300 * hiccups as u64));
            }
        }
    }

    fn keep(&mut self, start: u64, body: Vec<u8>) {
        self.chunks.retain(|(s, _)| *s != start);
        self.chunks.push_back((start, body));
        while self.chunks.len() > KEEP {
            self.chunks.pop_front();
        }
    }

    /// Starts fetching the chunk after `end` in the background.
    fn read_ahead(&mut self, next: u64) {
        if self.ahead.as_ref().is_some_and(|(at, _)| *at == next) {
            return;
        }
        if self.len.is_some_and(|l| next >= l) || self.chunks.iter().any(|(s, _)| *s == next) {
            return;
        }
        if let Some((_, h)) = self.ahead.take() {
            h.abort();
        }
        let (a, b) = self.range_for(next, CHUNK);
        let h = self.core.rt.spawn(fetch(self.url.clone(), self.headers.clone(), a, b));
        self.ahead = Some((next, h));
    }

    /// The kept chunk holding `pos`: (index, offset in it).
    fn find(&self, pos: u64) -> Option<(usize, usize)> {
        self.chunks.iter().enumerate().rev().find_map(|(i, (s, b))| (pos >= *s && pos < s + b.len() as u64).then(|| (i, (pos - s) as usize)))
    }
}

impl Read for HttpReader {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if buf.is_empty() || self.len.is_some_and(|l| self.pos >= l) {
            return Ok(0);
        }
        let (i, off) = match self.find(self.pos) {
            Some(hit) => hit,
            None => {
                self.sequential = self.chunks.back().is_some_and(|(s, b)| s + b.len() as u64 == self.pos);
                self.load(self.pos)?;
                match self.find(self.pos) {
                    Some(hit) => hit,
                    None => return Ok(0), // server sent less than asked at the very end
                }
            }
        };
        let (start, n, next, half) = {
            let (start, data) = &self.chunks[i];
            let n = buf.len().min(data.len() - off);
            buf[..n].copy_from_slice(&data[off..off + n]);
            (*start, n, start + data.len() as u64, off + n >= data.len() / 2)
        };
        self.pos += n as u64;
        // Half way through the newest chunk: get the next one meanwhile.
        if half && i + 1 == self.chunks.len() && start + (n as u64) <= next {
            self.sequential = true;
            self.read_ahead(next);
        }
        Ok(n)
    }
}

impl Seek for HttpReader {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        let target = match to {
            SeekFrom::Start(n) => n as i64,
            SeekFrom::Current(d) => self.pos as i64 + d,
            SeekFrom::End(d) => {
                let len = self.len.ok_or_else(|| io::Error::new(io::ErrorKind::Unsupported, "unknown stream length"))?;
                len as i64 + d
            }
        };
        if target < 0 {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "seek before the start"));
        }
        self.pos = target as u64;
        Ok(self.pos)
    }
}

impl Drop for HttpReader {
    fn drop(&mut self) {
        if let Some((_, h)) = self.ahead.take() {
            h.abort();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use std::net::TcpListener;

    /// A tiny range-capable server for `n` requests; the `dead_at`-th request answers 403.
    fn serve(data: Vec<u8>, dead_at: Option<usize>) -> (String, std::thread::JoinHandle<usize>) {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://127.0.0.1:{}/f", l.local_addr().unwrap().port());
        let h = std::thread::spawn(move || {
            let mut served = 0;
            l.set_nonblocking(false).unwrap();
            for (i, s) in l.incoming().enumerate() {
                let Ok(mut s) = s else { break };
                let mut buf = [0u8; 4096];
                let n = s.read(&mut buf).unwrap_or(0);
                let head = String::from_utf8_lossy(&buf[..n]).to_string();
                if head.contains("STOP") {
                    break;
                }
                served += 1;
                if Some(i) == dead_at {
                    let _ = s.write_all(b"HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
                    continue;
                }
                let range = head.lines().find_map(|l| l.to_ascii_lowercase().strip_prefix("range: bytes=").map(str::to_string)).unwrap_or_else(|| "0-".into()).trim().to_string();
                let (a, b) = range.split_once('-').unwrap();
                let a: usize = a.parse().unwrap();
                let b: usize = b.parse::<usize>().unwrap_or(data.len() - 1).min(data.len() - 1);
                let body = &data[a..=b];
                let _ = write!(s, "HTTP/1.1 206 Partial Content\r\nContent-Range: bytes {a}-{b}/{}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", data.len(), body.len());
                let _ = s.write_all(body);
            }
            served
        });
        (url, h)
    }

    fn stop(url: &str) {
        let addr = url.trim_start_matches("http://").split('/').next().unwrap().to_string();
        if let Ok(mut s) = std::net::TcpStream::connect(addr) {
            let _ = s.write_all(b"STOP\r\n\r\n");
        }
    }

    #[test]
    fn reads_and_seeks_in_chunks() {
        let dir = std::env::temp_dir().join(format!("noxx-http-test-{}", std::process::id()));
        let core = Core::start_quiet(crate::Paths::at(dir.clone(), false)).unwrap();
        let data: Vec<u8> = (0..(FIRST_CHUNK as usize + 3 * CHUNK as usize / 2)).map(|i| (i * 7 % 251) as u8).collect();
        let (url, server) = serve(data.clone(), None);
        let mut r = HttpReader::open(core.clone(), url.clone(), vec![], None, None).unwrap();
        assert_eq!(r.len(), Some(data.len() as u64));
        let mut all = Vec::new();
        r.read_to_end(&mut all).unwrap();
        assert!(all == data, "sequential read matches");
        r.seek(SeekFrom::End(-10)).unwrap();
        let mut tail = [0u8; 10];
        r.read_exact(&mut tail).unwrap();
        assert_eq!(&tail[..], &data[data.len() - 10..]);
        r.seek(SeekFrom::Start(5)).unwrap();
        let mut head = [0u8; 4];
        r.read_exact(&mut head).unwrap();
        assert_eq!(&head[..], &data[5..9]);
        drop(r);
        stop(&url);
        let served = server.join().unwrap();
        assert!(served >= 2, "served {served}");
        core.shutdown();
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn dead_link_without_refresh_fails_cleanly() {
        let dir = std::env::temp_dir().join(format!("noxx-http-test-dead-{}", std::process::id()));
        let core = Core::start_quiet(crate::Paths::at(dir.clone(), false)).unwrap();
        let (url, server) = serve(vec![1, 2, 3], Some(0));
        let r = HttpReader::open(core.clone(), url.clone(), vec![], None, None);
        assert!(r.is_err());
        stop(&url);
        let _ = server.join();
        core.shutdown();
        let _ = std::fs::remove_dir_all(dir);
    }
}
