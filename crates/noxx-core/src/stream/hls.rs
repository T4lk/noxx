//! HLS as one byte stream symphonia can demux: segments are fetched in order (a few in
//! flight, in the background) and handed out back to back.
//! - fMP4 (EXT-X-MAP): the init segment, then the fragments (a fragmented MP4).
//! - MPEG-TS: demuxed to raw ADTS AAC or MP3 with the downloads' `TsDemux`.
//! - Packed audio: the segments minus their ID3 timestamp tags.
//! Not seekable (the player restarts the stream to seek); encrypted playlists are refused.

use std::io::{self, Read, Seek, SeekFrom};
use std::sync::Arc;
use std::time::Duration;

use anyhow::{anyhow, bail, Result};
use futures::StreamExt;
use url::Url;

use super::block_on;
use crate::hls::media::{self, TsDemux};
use crate::Core;

const IN_FLIGHT: usize = 4;
/// Segments buffered ahead of the reader.
const QUEUE: usize = 6;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Fmp4,
    Ts,
    Packed,
}

async fn get(http: &reqwest::Client, url: &str, headers: &[(String, String)]) -> Result<Vec<u8>, String> {
    let mut last = String::new();
    for attempt in 0..3u64 {
        if attempt > 0 {
            tokio::time::sleep(Duration::from_millis(400 * attempt)).await;
        }
        let mut req = http.get(url);
        for (k, v) in headers {
            req = req.header(k.as_str(), v.as_str());
        }
        match req.send().await {
            Ok(r) if r.status().is_success() => match r.bytes().await {
                Ok(b) => return Ok(b.to_vec()),
                Err(e) => last = format!("segment interrupted: {e}"),
            },
            Ok(r) if r.status().is_client_error() => return Err(format!("the stream answered {} (link expired?)", r.status().as_u16())),
            Ok(r) => last = format!("the stream answered {}", r.status().as_u16()),
            Err(e) => last = format!("segment failed: {e}"),
        }
    }
    Err(last)
}

fn http() -> reqwest::Client {
    reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(8))
        .read_timeout(Duration::from_secs(20))
        .build()
        .unwrap_or_default()
}

pub struct HlsReader {
    kind: Kind,
    ext: Option<&'static str>,
    rx: tokio::sync::mpsc::Receiver<Result<Vec<u8>, String>>,
    demux: TsDemux,
    buf: Vec<u8>,
    at: usize,
    done: bool,
    pos: u64,
    task: tokio::task::JoinHandle<()>,
}

impl HlsReader {
    /// Reads the playlist (following a master playlist to its best variant) and the first
    /// segment, so the container is known; the rest streams in the background.
    pub fn open(core: Arc<Core>, url: &str, headers: Vec<(String, String)>) -> Result<HlsReader> {
        let http = http();
        let (list, first) = {
            let (http, url, headers) = (http.clone(), url.to_string(), headers.clone());
            block_on(&core, async move {
                let mut base = Url::parse(&url)?;
                let text = get(&http, &url, &headers).await.map_err(|e| anyhow!(e))?;
                let mut list = media::parse_playlist(&String::from_utf8_lossy(&text), &base);
                if list.segments.is_empty() {
                    if let Some(v) = list.variants.first().cloned() {
                        base = Url::parse(&v)?;
                        let text = get(&http, &v, &headers).await.map_err(|e| anyhow!(e))?;
                        list = media::parse_playlist(&String::from_utf8_lossy(&text), &base);
                    }
                }
                if list.encrypted {
                    bail!("This stream is encrypted and can't be played.");
                }
                if list.segments.is_empty() {
                    bail!("The stream playlist is empty.");
                }
                let first = match &list.init {
                    Some(u) => get(&http, u, &headers).await.map_err(|e| anyhow!(e))?,
                    None => get(&http, &list.segments[0], &headers).await.map_err(|e| anyhow!(e))?,
                };
                Ok::<_, anyhow::Error>((list, first))
            })?
        };
        let kind = if list.init.is_some() {
            Kind::Fmp4
        } else if media::is_ts(&first) {
            Kind::Ts
        } else {
            Kind::Packed
        };
        let ext = match kind {
            Kind::Fmp4 => Some("mp4"),
            Kind::Ts => None,
            Kind::Packed => Some(media::sniff(&first)),
        };
        if matches!(ext, Some("opus" | "ogg")) {
            bail!("Opus streams aren't supported yet");
        }
        // The first segment we already have; the init segment goes out as is.
        let rest: Vec<String> = if kind == Kind::Fmp4 { list.segments.clone() } else { list.segments[1..].to_vec() };
        let (tx, rx) = tokio::sync::mpsc::channel(QUEUE);
        let task = core.rt.spawn(async move {
            let s = futures::stream::iter(rest)
                .map(|u| {
                    let (http, headers) = (http.clone(), headers.clone());
                    async move { get(&http, &u, &headers).await }
                })
                .buffered(IN_FLIGHT);
            let mut s = std::pin::pin!(s);
            while let Some(seg) = s.next().await {
                let failed = seg.is_err();
                if tx.send(seg).await.is_err() || failed {
                    break;
                }
            }
        });
        let mut r = HlsReader { kind, ext, rx, demux: TsDemux::default(), buf: Vec::new(), at: 0, done: false, pos: 0, task };
        r.push_segment(first);
        if r.kind == Kind::Ts {
            r.ext = r.demux.kind();
            if r.ext.is_none() {
                bail!("Unsupported audio codec in the stream.");
            }
        }
        Ok(r)
    }

    pub fn ext_hint(&self) -> Option<&'static str> {
        self.ext
    }

    /// Turns one segment into output bytes.
    fn push_segment(&mut self, seg: Vec<u8>) {
        let out = match self.kind {
            Kind::Fmp4 => seg,
            Kind::Ts => {
                self.demux.push(&seg);
                std::mem::take(&mut self.demux.out)
            }
            Kind::Packed => media::strip_id3(&seg).to_vec(),
        };
        self.buf.drain(..self.at);
        self.at = 0;
        self.buf.extend_from_slice(&out);
    }

    fn fill(&mut self) -> io::Result<bool> {
        while self.at >= self.buf.len() {
            if self.done {
                return Ok(false);
            }
            match self.rx.blocking_recv() {
                Some(Ok(seg)) => self.push_segment(seg),
                Some(Err(e)) => {
                    self.done = true;
                    return Err(io::Error::other(e));
                }
                None => {
                    self.done = true;
                    if self.kind == Kind::Ts {
                        // The last PES packet.
                        self.demux.finish();
                        let tail = std::mem::take(&mut self.demux.out);
                        self.buf.drain(..self.at);
                        self.at = 0;
                        self.buf.extend_from_slice(&tail);
                    }
                }
            }
        }
        Ok(true)
    }
}

impl Read for HlsReader {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        if out.is_empty() || !self.fill()? {
            return Ok(0);
        }
        let n = out.len().min(self.buf.len() - self.at);
        out[..n].copy_from_slice(&self.buf[self.at..self.at + n]);
        self.at += n;
        self.pos += n as u64;
        Ok(n)
    }
}

impl Seek for HlsReader {
    /// Only "where am I" and small forward skips work (the stream is not seekable).
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        let target = match to {
            SeekFrom::Start(n) => n,
            SeekFrom::Current(d) if d >= 0 => self.pos + d as u64,
            SeekFrom::Current(d) => self.pos.checked_sub(d.unsigned_abs()).ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "seek before the start"))?,
            SeekFrom::End(_) => return Err(io::Error::new(io::ErrorKind::Unsupported, "HLS stream has no known end")),
        };
        if target >= self.pos {
            let mut skip = target - self.pos;
            let mut scratch = [0u8; 8192];
            while skip > 0 {
                let n = self.read(&mut scratch[..skip.min(8192) as usize])?;
                if n == 0 {
                    break;
                }
                skip -= n as u64;
            }
            return Ok(self.pos);
        }
        // Backwards within what is still buffered.
        let back = (self.pos - target) as usize;
        if back <= self.at {
            self.at -= back;
            self.pos = target;
            return Ok(self.pos);
        }
        Err(io::Error::new(io::ErrorKind::Unsupported, "HLS stream can't seek backwards"))
    }
}

impl Drop for HlsReader {
    fn drop(&mut self) {
        self.task.abort();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One 188-byte TS packet.
    fn packet(pid: u16, pusi: bool, payload: &[u8]) -> Vec<u8> {
        let mut p = vec![0x47, ((pid >> 8) as u8 & 0x1f) | if pusi { 0x40 } else { 0 }, pid as u8, 0x10];
        p.extend_from_slice(payload);
        p.resize(188, 0xff);
        p
    }

    /// PAT → PMT (pid 0x100) → AAC (stream type 0x0f) on pid 0x101, one PES with `es`.
    fn ts_segment(es: &[u8], with_tables: bool) -> Vec<u8> {
        let mut out = Vec::new();
        if with_tables {
            out.extend(packet(0, true, &[0, 0x00, 0xb0, 13, 0, 1, 0xc1, 0, 0, 0, 1, 0xe1, 0x00, 0, 0, 0, 0]));
            out.extend(packet(0x100, true, &[0, 0x02, 0xb0, 18, 0, 1, 0xc1, 0, 0, 0xe1, 0x01, 0xf0, 0, 0x0f, 0xe1, 0x01, 0xf0, 0, 0, 0, 0, 0]));
        }
        let mut pes = vec![0, 0, 1, 0xc0, 0, 0, 0x80, 0, 0];
        pes.extend_from_slice(es);
        out.extend(packet(0x101, true, &pes));
        out
    }

    #[test]
    fn ts_segments_become_one_adts_stream() {
        let mut d = TsDemux::default();
        d.push(&ts_segment(&[0xff, 0xf1, 1, 2], true));
        assert_eq!(d.kind(), Some("aac"));
        let first = std::mem::take(&mut d.out);
        d.push(&ts_segment(&[0xff, 0xf1, 3, 4], false));
        let second = std::mem::take(&mut d.out);
        d.finish();
        let mut all = first;
        all.extend(second);
        all.extend(std::mem::take(&mut d.out));
        // Each PES is flushed when the next one starts (or at the end); padding is kept by the
        // demuxer's payload copy, so only check the ES bytes are there in order.
        let pos1 = all.windows(4).position(|w| w == [0xff, 0xf1, 1, 2]).unwrap();
        let pos2 = all.windows(4).position(|w| w == [0xff, 0xf1, 3, 4]).unwrap();
        assert!(pos1 < pos2);
    }
}
