//! Single instance: the first noxx holds a lock, later launches forward their arguments to it
//! as one JSON line `{"argv":[...]}` and exit (replaces tauri-plugin-single-instance; the
//! Tauri app only focused the window, this also carries file paths and `noxx://` links).
//!
//! - Windows: named mutex `noxx-singleton` + named pipe `\\.\pipe\noxx` (from noxx-switcher's
//!   app-shell `ipc` / `win/singleton.rs`).
//! - Unix: `flock` on `noxx.lock` + a unix socket `noxx.sock`, both in `$XDG_RUNTIME_DIR`
//!   (fallback: `<tmp>/noxx-<user>`).

use std::io::{self, BufRead, Read};
use std::time::Duration;

use serde::{Deserialize, Serialize};

use super::SystemEvent;

/// Named mutex held by the running instance (Windows).
pub const MUTEX_NAME: &str = "noxx-singleton";
/// Pipe the running instance listens on (Windows).
pub const PIPE_PATH: &str = r"\\.\pipe\noxx";
/// How long a forwarding client waits for the running instance to accept.
pub const DIAL_TIMEOUT: Duration = Duration::from_secs(3);
/// Write deadline for the forwarded line.
pub const WRITE_DEADLINE: Duration = Duration::from_secs(2);
/// Read deadline on the receiving side.
pub const READ_DEADLINE: Duration = Duration::from_secs(5);
/// Longest line accepted. argv is small; anything bigger is junk.
pub const MAX_LINE: usize = 64 * 1024;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct ArgsEnvelope {
    argv: Vec<String>,
}

/// One newline-terminated JSON line.
pub fn encode_envelope(argv: &[String]) -> Vec<u8> {
    let mut b = serde_json::to_vec(&ArgsEnvelope { argv: argv.to_vec() }).expect("string vec always serialises");
    b.push(b'\n');
    b
}

/// Reads one line (bounded by [`MAX_LINE`]) and decodes it.
pub fn read_envelope<R: Read>(r: R) -> io::Result<Vec<String>> {
    let mut line = Vec::new();
    let mut limited = io::BufReader::new(r.take(MAX_LINE as u64 + 1));
    limited.read_until(b'\n', &mut line)?;
    if line.len() > MAX_LINE {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "ipc line too long"));
    }
    if line.last() != Some(&b'\n') {
        return Err(io::Error::new(io::ErrorKind::UnexpectedEof, "ipc line not terminated"));
    }
    let env: ArgsEnvelope = serde_json::from_slice(&line).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
    Ok(env.argv)
}

/// The arguments worth forwarding: argv without the program name, relative paths that exist
/// made absolute against `cwd` (the running instance has its own working directory).
pub fn forwarded_args(argv: &[String], cwd: Option<&std::path::Path>) -> Vec<String> {
    argv.iter()
        .skip(1)
        .map(|a| {
            let p = std::path::Path::new(a);
            match cwd {
                Some(cwd) if !a.contains("://") && p.is_relative() && cwd.join(p).exists() => {
                    cwd.join(p).to_string_lossy().into_owned()
                }
                _ => a.clone(),
            }
        })
        .collect()
}

/// Outcome of [`acquire`].
pub enum Startup {
    /// This process is the instance. Keep the guard alive (pass it to `SystemConfig::instance`).
    Primary(InstanceGuard),
    /// Another noxx got the arguments; exit with code 0.
    Forwarded,
    /// Multiple instances allowed, or an isolated dev run: nothing was locked.
    Disabled,
}

/// Held by the running instance; dropping it releases the lock and stops listening.
pub struct InstanceGuard {
    _lock: Box<dyn Send>,
    listener: Option<Listener>,
    rx: Option<flume::Receiver<Vec<String>>>,
}

impl InstanceGuard {
    /// Starts passing forwarded arguments on as [`SystemEvent::SecondInstance`].
    /// Arguments that arrived before this are delivered too.
    pub(crate) fn deliver_to(&mut self, tx: flume::Sender<SystemEvent>) {
        let Some(rx) = self.rx.take() else { return };
        let _ = std::thread::Builder::new().name("noxx-instance".into()).spawn(move || {
            while let Ok(argv) = rx.recv() {
                if tx.send(SystemEvent::SecondInstance(argv)).is_err() {
                    break;
                }
            }
        });
    }
}

impl Drop for InstanceGuard {
    fn drop(&mut self) {
        if let Some(mut l) = self.listener.take() {
            l.stop();
        }
    }
}

/// Stops a listener; idempotent.
struct Listener {
    stop: Option<Box<dyn FnOnce() + Send>>,
}

impl Listener {
    fn new(stop: impl FnOnce() + Send + 'static) -> Self {
        Self { stop: Some(Box::new(stop)) }
    }
    fn stop(&mut self) {
        if let Some(f) = self.stop.take() {
            f();
        }
    }
}

/// The startup decision from `main`, before GPUI starts: become the instance, or hand the
/// arguments over. `enabled` is `!multi_instance`; an isolated dev run (`NOXX_DATA_DIR`) and
/// `RIFF_SELFTEST` never lock, like the Tauri app.
pub fn acquire(argv: &[String], enabled: bool) -> io::Result<Startup> {
    if !enabled || !super::is_real() || std::env::var_os("RIFF_SELFTEST").is_some() {
        return Ok(Startup::Disabled);
    }
    let args = forwarded_args(argv, std::env::current_dir().ok().as_deref());
    platform::acquire(&args)
}

#[cfg(windows)]
mod platform {
    use std::io::{self, Read};
    use std::ptr::{null, null_mut};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::Duration;

    use windows_sys::Win32::Foundation::{
        ERROR_ALREADY_EXISTS, ERROR_IO_PENDING, ERROR_PIPE_CONNECTED, GENERIC_WRITE, GetLastError, HANDLE, WAIT_OBJECT_0,
    };
    use windows_sys::Win32::Storage::FileSystem::{
        CreateFileW, FILE_FLAG_FIRST_PIPE_INSTANCE, FILE_FLAG_OVERLAPPED, OPEN_EXISTING, PIPE_ACCESS_INBOUND, ReadFile,
        WriteFile,
    };
    use windows_sys::Win32::System::IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED};
    use windows_sys::Win32::System::Pipes::{
        ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe, PIPE_READMODE_BYTE, PIPE_REJECT_REMOTE_CLIENTS,
        PIPE_TYPE_BYTE, PIPE_UNLIMITED_INSTANCES, PIPE_WAIT, WaitNamedPipeW,
    };
    use windows_sys::Win32::System::Threading::{CreateEventW, CreateMutexW, SetEvent, WaitForMultipleObjects, WaitForSingleObject};

    use super::super::win::{OwnedHandle, last_error, wide, win32_error};
    use super::{
        DIAL_TIMEOUT, InstanceGuard, Listener, MAX_LINE, MUTEX_NAME, PIPE_PATH, READ_DEADLINE, Startup, WRITE_DEADLINE,
        encode_envelope, read_envelope,
    };

    pub fn acquire(args: &[String]) -> io::Result<Startup> {
        let name = wide(MUTEX_NAME);
        let h = unsafe { CreateMutexW(null(), 0, name.as_ptr()) };
        let err = unsafe { GetLastError() };
        let mutex = OwnedHandle::new(h)?;
        if err == ERROR_ALREADY_EXISTS {
            // Let the running instance take the foreground when it shows its window.
            unsafe {
                windows_sys::Win32::UI::WindowsAndMessaging::AllowSetForegroundWindow(
                    windows_sys::Win32::UI::WindowsAndMessaging::ASFW_ANY,
                )
            };
            forward(args)?;
            return Ok(Startup::Forwarded);
        }
        let (tx, rx) = flume::unbounded();
        let listener = listen(Arc::new(move |argv| {
            let _ = tx.send(argv);
        }))?;
        Ok(Startup::Primary(InstanceGuard { _lock: Box::new(mutex), listener: Some(listener), rx: Some(rx) }))
    }

    fn new_event(manual_reset: bool) -> io::Result<OwnedHandle> {
        OwnedHandle::new(unsafe { CreateEventW(null(), manual_reset as i32, 0, null()) })
    }

    fn ms(d: Duration) -> u32 {
        d.as_millis().min(u32::MAX as u128 - 1) as u32
    }

    /// Waits for an overlapped operation on `h` within `timeout`, cancelling it otherwise.
    fn finish_overlapped(h: HANDLE, ov: &mut OVERLAPPED, started_ok: bool, timeout: Duration, stop: Option<HANDLE>) -> io::Result<u32> {
        if !started_ok {
            let e = unsafe { GetLastError() };
            if e != ERROR_IO_PENDING {
                return Err(win32_error(e));
            }
            let rc = match stop {
                Some(stop) => {
                    let handles = [ov.hEvent, stop];
                    unsafe { WaitForMultipleObjects(2, handles.as_ptr(), 0, ms(timeout)) }
                }
                None => unsafe { WaitForSingleObject(ov.hEvent, ms(timeout)) },
            };
            if rc != WAIT_OBJECT_0 {
                unsafe { CancelIoEx(h, ov) };
                let mut n = 0;
                unsafe { GetOverlappedResult(h, ov, &mut n, 1) };
                return Err(if rc == WAIT_OBJECT_0 + 1 {
                    io::Error::new(io::ErrorKind::Interrupted, "stopped")
                } else {
                    io::Error::new(io::ErrorKind::TimedOut, "pipe deadline exceeded")
                });
            }
        }
        let mut n = 0;
        if unsafe { GetOverlappedResult(h, ov, &mut n, 0) } == 0 {
            return Err(last_error());
        }
        Ok(n)
    }

    fn forward(argv: &[String]) -> io::Result<()> {
        let path = wide(PIPE_PATH);
        unsafe { WaitNamedPipeW(path.as_ptr(), ms(DIAL_TIMEOUT)) };
        let h = OwnedHandle::new(unsafe {
            CreateFileW(path.as_ptr(), GENERIC_WRITE, 0, null(), OPEN_EXISTING, FILE_FLAG_OVERLAPPED, null_mut())
        })?;
        let line = encode_envelope(argv);
        let event = new_event(true)?;
        let mut ov: OVERLAPPED = unsafe { std::mem::zeroed() };
        ov.hEvent = event.raw();
        let ok = unsafe { WriteFile(h.raw(), line.as_ptr(), line.len() as u32, null_mut(), &mut ov) } != 0;
        let n = finish_overlapped(h.raw(), &mut ov, ok, WRITE_DEADLINE, None)?;
        if n as usize != line.len() {
            return Err(io::Error::new(io::ErrorKind::WriteZero, "short pipe write"));
        }
        Ok(())
    }

    struct PipeReader {
        h: HANDLE,
        stop: HANDLE,
    }

    impl Read for PipeReader {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            let event = new_event(true)?;
            let mut ov: OVERLAPPED = unsafe { std::mem::zeroed() };
            ov.hEvent = event.raw();
            let len = buf.len().min(MAX_LINE) as u32;
            let ok = unsafe { ReadFile(self.h, buf.as_mut_ptr(), len, null_mut(), &mut ov) } != 0;
            match finish_overlapped(self.h, &mut ov, ok, READ_DEADLINE, Some(self.stop)) {
                Ok(n) => Ok(n as usize),
                // ERROR_BROKEN_PIPE: the client closed; that is EOF.
                Err(e) if e.raw_os_error() == Some(109) => Ok(0),
                Err(e) => Err(e),
            }
        }
    }

    fn listen(handler: Arc<dyn Fn(Vec<String>) + Send + Sync>) -> io::Result<Listener> {
        let path = wide(PIPE_PATH);
        let stop_event = Arc::new(new_event(true)?);
        let stopped = Arc::new(AtomicBool::new(false));
        // First instance up front so a name clash fails here, not on the thread.
        let first = create_instance(&path, true)?;
        let stop_t = stop_event.clone();
        let stopped_t = stopped.clone();
        std::thread::Builder::new().name("noxx-ipc".into()).spawn(move || {
            let mut next = Some(first);
            while !stopped_t.load(Ordering::SeqCst) {
                let pipe = match next.take() {
                    Some(p) => p,
                    None => match create_instance(&path, false) {
                        Ok(p) => p,
                        Err(e) => {
                            log::warn!("[system] ipc create pipe: {e}");
                            return;
                        }
                    },
                };
                match accept(&pipe, stop_t.raw()) {
                    Ok(()) => {}
                    Err(e) if e.kind() == io::ErrorKind::Interrupted => return,
                    Err(e) => {
                        log::warn!("[system] ipc accept: {e}");
                        continue;
                    }
                }
                match read_envelope(PipeReader { h: pipe.raw(), stop: stop_t.raw() }) {
                    Ok(argv) => handler(argv),
                    Err(e) => log::warn!("[system] ipc read: {e}"),
                }
                unsafe { DisconnectNamedPipe(pipe.raw()) };
            }
        })?;
        Ok(Listener::new(move || {
            if !stopped.swap(true, Ordering::SeqCst) {
                unsafe { SetEvent(stop_event.raw()) };
            }
        }))
    }

    fn create_instance(path: &[u16], first: bool) -> io::Result<OwnedHandle> {
        let mut open_mode = PIPE_ACCESS_INBOUND | FILE_FLAG_OVERLAPPED;
        if first {
            open_mode |= FILE_FLAG_FIRST_PIPE_INSTANCE;
        }
        OwnedHandle::new(unsafe {
            CreateNamedPipeW(
                path.as_ptr(),
                open_mode,
                PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
                PIPE_UNLIMITED_INSTANCES,
                4096,
                4096,
                0,
                null(),
            )
        })
    }

    fn accept(pipe: &OwnedHandle, stop: HANDLE) -> io::Result<()> {
        let event = new_event(true)?;
        let mut ov: OVERLAPPED = unsafe { std::mem::zeroed() };
        ov.hEvent = event.raw();
        let ok = unsafe { ConnectNamedPipe(pipe.raw(), &mut ov) } != 0;
        if !ok && unsafe { GetLastError() } == ERROR_PIPE_CONNECTED {
            return Ok(());
        }
        finish_overlapped(pipe.raw(), &mut ov, ok, Duration::from_millis(u32::MAX as u64 - 1), Some(stop)).map(|_| ())
    }
}

#[cfg(unix)]
mod platform {
    use std::fs::{File, TryLockError};
    use std::io::{self, Write};
    use std::os::unix::net::{UnixListener, UnixStream};
    use std::path::{Path, PathBuf};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::Instant;

    use super::{DIAL_TIMEOUT, InstanceGuard, Listener, READ_DEADLINE, Startup, WRITE_DEADLINE, encode_envelope, read_envelope};

    /// `$XDG_RUNTIME_DIR`, else a private folder in the temp dir.
    pub fn runtime_dir() -> PathBuf {
        if let Some(d) = std::env::var_os("XDG_RUNTIME_DIR").filter(|v| !v.is_empty()) {
            return PathBuf::from(d);
        }
        let user = std::env::var("USER").unwrap_or_else(|_| "user".into());
        let d = std::env::temp_dir().join(format!("noxx-{user}"));
        use std::os::unix::fs::DirBuilderExt;
        let _ = std::fs::DirBuilder::new().recursive(true).mode(0o700).create(&d);
        d
    }

    pub fn acquire(args: &[String]) -> io::Result<Startup> {
        acquire_in(&runtime_dir(), args)
    }

    pub fn acquire_in(dir: &Path, args: &[String]) -> io::Result<Startup> {
        std::fs::create_dir_all(dir)?;
        let lock = File::options().create(true).truncate(false).write(true).open(dir.join("noxx.lock"))?;
        let sock = dir.join("noxx.sock");
        match lock.try_lock() {
            Ok(()) => {}
            Err(TryLockError::WouldBlock) => {
                forward(&sock, args)?;
                return Ok(Startup::Forwarded);
            }
            Err(TryLockError::Error(e)) => return Err(e),
        }
        // We hold the lock, so any socket file left behind is stale.
        let _ = std::fs::remove_file(&sock);
        let listener = UnixListener::bind(&sock)?;
        let (tx, rx) = flume::unbounded();
        let stopped = Arc::new(AtomicBool::new(false));
        let stopped_t = stopped.clone();
        std::thread::Builder::new().name("noxx-ipc".into()).spawn(move || {
            for conn in listener.incoming() {
                if stopped_t.load(Ordering::SeqCst) {
                    break;
                }
                let Ok(conn) = conn else { continue };
                let _ = conn.set_read_timeout(Some(READ_DEADLINE));
                match read_envelope(&conn) {
                    Ok(argv) => {
                        let _ = tx.send(argv);
                    }
                    Err(e) => log::warn!("[system] ipc read: {e}"),
                }
            }
        })?;
        let sock_stop = sock.clone();
        let listener = Listener::new(move || {
            if !stopped.swap(true, Ordering::SeqCst) {
                // Wake the accept loop so it sees the flag.
                let _ = UnixStream::connect(&sock_stop);
                let _ = std::fs::remove_file(&sock_stop);
            }
        });
        Ok(Startup::Primary(InstanceGuard { _lock: Box::new(lock), listener: Some(listener), rx: Some(rx) }))
    }

    fn forward(sock: &Path, args: &[String]) -> io::Result<()> {
        // The first instance may hold the lock but not have bound the socket yet.
        let start = Instant::now();
        let mut conn = loop {
            match UnixStream::connect(sock) {
                Ok(c) => break c,
                Err(e) if start.elapsed() >= DIAL_TIMEOUT => return Err(e),
                Err(_) => std::thread::sleep(std::time::Duration::from_millis(50)),
            }
        };
        conn.set_write_timeout(Some(WRITE_DEADLINE))?;
        conn.write_all(&encode_envelope(args))?;
        conn.flush()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn envelope_round_trip() {
        let argv = vec!["C:\\Music\\a b.mp3".to_string(), "noxx://play?id=\"x\"".into(), "ü".into()];
        let line = encode_envelope(&argv);
        assert!(line.ends_with(b"\n"));
        assert!(line.starts_with(br#"{"argv":["#));
        assert_eq!(read_envelope(&line[..]).unwrap(), argv);
        assert_eq!(read_envelope(&encode_envelope(&[])[..]).unwrap(), Vec::<String>::new());
    }

    #[test]
    fn envelope_reads_only_first_line() {
        let data = b"{\"argv\":[\"a\"]}\n{\"argv\":[\"b\"]}\n";
        assert_eq!(read_envelope(&data[..]).unwrap(), ["a"]);
    }

    #[test]
    fn envelope_rejects_junk() {
        assert!(read_envelope(&b"not json\n"[..]).is_err());
        assert!(read_envelope(&b"{\"argv\":[\"a\"]}"[..]).is_err(), "unterminated");
        let mut big = vec![b'a'; MAX_LINE + 10];
        big.push(b'\n');
        assert!(read_envelope(&big[..]).is_err());
    }

    #[test]
    fn forwarded_args_are_absolute() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("song.mp3"), b"").unwrap();
        let argv: Vec<String> = ["noxx", "song.mp3", "missing.mp3", "noxx://x/y"].map(String::from).into();
        let out = forwarded_args(&argv, Some(dir.path()));
        assert_eq!(out[0], dir.path().join("song.mp3").to_string_lossy());
        assert_eq!(out[1..], ["missing.mp3", "noxx://x/y"]);
    }

    #[cfg(unix)]
    #[test]
    fn second_instance_forwards_to_first() {
        let dir = tempfile::tempdir().unwrap();
        let Startup::Primary(mut guard) = platform::acquire_in(dir.path(), &[]).unwrap() else { panic!("first must be primary") };
        let (tx, rx) = flume::unbounded();
        guard.deliver_to(tx);
        let args = vec!["/music/a.flac".to_string(), "noxx://open".into()];
        assert!(matches!(platform::acquire_in(dir.path(), &args).unwrap(), Startup::Forwarded));
        assert_eq!(rx.recv_timeout(Duration::from_secs(5)).unwrap(), SystemEvent::SecondInstance(args));
        drop(guard);
        assert!(matches!(platform::acquire_in(dir.path(), &[]).unwrap(), Startup::Primary(_)), "lock released on drop");
    }
}
