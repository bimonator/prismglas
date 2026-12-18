//! The named-pipe server: one instance, one request line and one answer line per connection, every step with a 1 s limit
//! (overlapped I/O + `CancelIoEx`), so a client that stalls never blocks the service. The control loop does not depend on it.

use crate::svc::Sh;
use prismglas_fan::proto::{self, Answer, Request, MAX_LINE};
use prismglas_fan::state::write_atomic;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};
use windows::core::{w, HRESULT, PCWSTR};
use windows::Win32::Foundation::{CloseHandle, LocalFree, ERROR_IO_PENDING, ERROR_PIPE_CONNECTED, HANDLE, HLOCAL, INVALID_HANDLE_VALUE, WAIT_OBJECT_0};
use windows::Win32::Security::Authorization::{ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1};
use windows::Win32::Security::{PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES};
use windows::Win32::Storage::FileSystem::{ReadFile, WriteFile, FILE_FLAG_FIRST_PIPE_INSTANCE, FILE_FLAG_OVERLAPPED, PIPE_ACCESS_DUPLEX};
use windows::Win32::System::Pipes::{ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe, PIPE_READMODE_BYTE, PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_BYTE, PIPE_WAIT};
use windows::Win32::System::Threading::{CreateEventW, WaitForSingleObject};
use windows::Win32::System::IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED};

/// SYSTEM and Administrators everything; interactive users read + write (0x12019B = FILE_GENERIC_READ | FILE_GENERIC_WRITE
/// without FILE_CREATE_PIPE_INSTANCE = 0x4, so nobody else can open a second server instance).
pub const PIPE_SDDL: PCWSTR = w!("D:(A;;GA;;;SY)(A;;GA;;;BA)(A;;0x12019B;;;IU)");
const IO_MS: u32 = 1000;

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

fn create(name: &str) -> Result<HANDLE, String> {
    let n = wide(name);
    let mut sd = PSECURITY_DESCRIPTOR::default();
    // SAFETY: plain Win32 calls; `n`, `sa` and `sd` outlive them; the descriptor is freed once the pipe exists.
    unsafe {
        ConvertStringSecurityDescriptorToSecurityDescriptorW(PIPE_SDDL, SDDL_REVISION_1, &mut sd, None).map_err(|e| e.to_string())?;
        let sa = SECURITY_ATTRIBUTES { nLength: size_of::<SECURITY_ATTRIBUTES>() as u32, lpSecurityDescriptor: sd.0, bInheritHandle: false.into() };
        let h = CreateNamedPipeW(
            PCWSTR(n.as_ptr()),
            PIPE_ACCESS_DUPLEX | FILE_FLAG_FIRST_PIPE_INSTANCE | FILE_FLAG_OVERLAPPED,
            PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
            1,
            8192,
            8192,
            0,
            Some(&sa),
        );
        let err = std::io::Error::last_os_error();
        let _ = LocalFree(Some(HLOCAL(sd.0)));
        if h == INVALID_HANDLE_VALUE {
            return Err(err.to_string());
        }
        Ok(h)
    }
}

fn pending(e: &windows::core::Error) -> bool {
    e.code() == HRESULT::from_win32(ERROR_IO_PENDING.0)
}

/// Wait for the started overlapped operation; after `ms` it is cancelled. Bytes transferred, or `None`.
///
/// # Safety
/// `ov` must belong to an operation just started on `h` whose buffer is still alive.
unsafe fn finish(h: HANDLE, ov: &mut OVERLAPPED, ev: HANDLE, ms: u32) -> Option<u32> {
    if WaitForSingleObject(ev, ms) != WAIT_OBJECT_0 {
        let _ = CancelIoEx(h, Some(ov));
    }
    let mut n = 0;
    GetOverlappedResult(h, ov, &mut n, true).ok().map(|()| n)
}

fn read_some(h: HANDLE, ev: HANDLE, buf: &mut [u8], ms: u32) -> Option<usize> {
    let mut ov = OVERLAPPED { hEvent: ev, ..Default::default() };
    // SAFETY: `buf` and `ov` live until `finish` has returned, i.e. until the operation is complete or cancelled.
    unsafe {
        match ReadFile(h, Some(buf), None, Some(&mut ov)) {
            Err(e) if !pending(&e) => return None,
            _ => {}
        }
        finish(h, &mut ov, ev, ms).map(|n| n as usize).filter(|n| *n > 0)
    }
}

fn write_all(h: HANDLE, ev: HANDLE, data: &[u8]) -> bool {
    let mut ov = OVERLAPPED { hEvent: ev, ..Default::default() };
    // SAFETY: as in `read_some`.
    unsafe {
        match WriteFile(h, Some(data), None, Some(&mut ov)) {
            Err(e) if !pending(&e) => return false,
            _ => {}
        }
        finish(h, &mut ov, ev, IO_MS) == Some(data.len() as u32)
    }
}

/// One request line (without the line end), within 1 s in total. `Err(Some(text))` = answer with that error.
fn read_line(h: HANDLE, ev: HANDLE) -> Result<String, Option<&'static str>> {
    let end = Instant::now() + Duration::from_millis(u64::from(IO_MS));
    let (mut buf, mut chunk) = (Vec::new(), [0u8; 1024]);
    loop {
        let left = end.saturating_duration_since(Instant::now()).as_millis() as u32;
        if left == 0 {
            return Err(None);
        }
        let n = read_some(h, ev, &mut chunk, left).ok_or(None)?;
        buf.extend_from_slice(&chunk[..n]);
        if let Some(i) = buf.iter().position(|b| *b == b'\n') {
            buf.truncate(i);
            return String::from_utf8(buf).map_err(|_| Some("not text"));
        }
        if buf.len() > MAX_LINE + 2 {
            return Err(Some("too long"));
        }
    }
}

fn answer(sh: &Sh) -> String {
    let g = crate::svc::lock(sh);
    proto::encode_answer(&Answer { version: prismglas_fan::VERSION.into(), hw: g.hw, temp: g.status.temp, error: g.error.clone(), fans: g.status.fans.clone(), state: g.state.clone() })
}

/// `get` / `set`: the answer line. `set` saves first (atomic); the loop picks the new state up at its next tick.
fn respond(sh: &Sh, file: &Path, line: &str) -> String {
    match proto::parse_request(line) {
        Ok(Request::Get) => answer(sh),
        Ok(Request::Set(s)) => match write_atomic(file, &s.to_text()) {
            Ok(()) => {
                crate::svc::lock(sh).state = s;
                answer(sh)
            }
            Err(_) => proto::err_line("could not save"),
        },
        Err(e) => proto::err_line(e),
    }
}

fn serve_one(h: HANDLE, ev: HANDLE, sh: &Sh, file: &Path) {
    let reply = match read_line(h, ev) {
        Ok(line) => respond(sh, file, &line),
        Err(Some(e)) => proto::err_line(e),
        Err(None) => return, // stalled or gone
    };
    if write_all(h, ev, format!("{reply}\n").as_bytes()) {
        let _ = read_some(h, ev, &mut [0u8; 1], IO_MS); // the client closes after reading; disconnecting earlier would drop the answer
    }
}

/// Runs until `stop` is set. Keeps one pipe instance for its whole life (nobody can take the name in between).
pub fn serve(name: &str, sh: &Sh, file: &Path, stop: &AtomicBool) {
    // SAFETY: plain event creation; closed below.
    let Ok(ev) = (unsafe { CreateEventW(None, true, false, None) }) else { return };
    while !stop.load(Ordering::Relaxed) {
        let h = match create(name) {
            Ok(h) => h,
            Err(_) => {
                std::thread::sleep(Duration::from_secs(5)); // name taken: try again later
                continue;
            }
        };
        'conn: while !stop.load(Ordering::Relaxed) {
            let mut ov = OVERLAPPED { hEvent: ev, ..Default::default() };
            // SAFETY: valid pipe handle, `ov` outlives the operation (waited for or cancelled below).
            unsafe {
                match ConnectNamedPipe(h, Some(&mut ov)) {
                    Err(e) if pending(&e) => {
                        while WaitForSingleObject(ev, 500) != WAIT_OBJECT_0 {
                            if stop.load(Ordering::Relaxed) {
                                let _ = CancelIoEx(h, Some(&ov));
                                let _ = GetOverlappedResult(h, &ov, &mut 0, true);
                                break 'conn;
                            }
                        }
                    }
                    Err(e) if e.code() == HRESULT::from_win32(ERROR_PIPE_CONNECTED.0) => {}
                    Err(_) => {
                        std::thread::sleep(Duration::from_millis(100));
                        continue;
                    }
                    Ok(()) => {}
                }
            }
            serve_one(h, ev, sh, file);
            // SAFETY: valid pipe handle.
            unsafe {
                let _ = DisconnectNamedPipe(h);
            }
        }
        // SAFETY: `h` is ours and no operation is pending.
        unsafe {
            let _ = CloseHandle(h);
        }
    }
    // SAFETY: `ev` is ours and unused now.
    unsafe {
        let _ = CloseHandle(ev);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::svc::{Shared, Sh};
    use prismglas_fan::proto::Hw;
    use prismglas_fan::state::{FanState, Preset};
    use std::io::{Read, Write};
    use std::sync::{Arc, Mutex};

    struct Server {
        name: String,
        sh: Sh,
        file: std::path::PathBuf,
        stop: Arc<AtomicBool>,
        t: Option<std::thread::JoinHandle<()>>,
    }

    impl Server {
        fn start(tag: &str) -> Server {
            let dir = std::env::temp_dir().join(format!("prismglas-pipe-test-{tag}-{}", std::process::id()));
            std::fs::create_dir_all(&dir).unwrap();
            let name = format!(r"\\.\pipe\prismglas-test-{tag}-{}", std::process::id());
            let sh: Sh = Arc::new(Mutex::new(Shared { hw: Hw::Run, ..Default::default() }));
            let (stop, file) = (Arc::new(AtomicBool::new(false)), dir.join("fans.json"));
            let t = {
                let (n, s, f, st) = (name.clone(), sh.clone(), file.clone(), stop.clone());
                std::thread::spawn(move || serve(&n, &s, &f, &st))
            };
            std::thread::sleep(Duration::from_millis(200));
            Server { name, sh, file, stop, t: Some(t) }
        }

        fn open(&self) -> std::fs::File {
            for _ in 0..50 {
                if let Ok(f) = std::fs::OpenOptions::new().read(true).write(true).open(&self.name) {
                    return f;
                }
                std::thread::sleep(Duration::from_millis(50));
            }
            panic!("pipe busy");
        }

        fn ask(&self, req: &[u8]) -> String {
            let mut f = self.open();
            f.write_all(req).unwrap();
            let mut out = Vec::new();
            let mut b = [0u8; 512];
            while !out.contains(&b'\n') {
                match f.read(&mut b) {
                    Ok(n) if n > 0 => out.extend_from_slice(&b[..n]),
                    _ => break,
                }
            }
            String::from_utf8_lossy(&out).trim_end().to_string()
        }
    }

    impl Drop for Server {
        fn drop(&mut self) {
            self.stop.store(true, Ordering::Relaxed);
            if let Some(t) = self.t.take() {
                let _ = t.join();
            }
        }
    }

    #[test]
    fn get_set_and_garbage() {
        let s = Server::start("a");
        let a = proto::parse_answer(&s.ask(b"get\r\n")).expect("answer");
        assert_eq!((a.hw, a.state.preset), (Hw::Run, Preset::Off));
        // bad requests: error line, nothing changes, nothing saved
        for bad in ["set {\"mode\":\"turbo\",\"curves\":\"\"}", "set junk", "format c:", "set"] {
            assert!(s.ask(format!("{bad}\n").as_bytes()).starts_with("err|"), "{bad}");
        }
        assert!(s.ask(&[b'x'; 6000]).starts_with("err|too long"));
        assert!(s.ask(&[0xFF, 0xFE, b'\n']).starts_with("err|"));
        assert_eq!(s.sh.lock().unwrap().state, FanState::default());
        assert!(!s.file.exists());
        // good request: saved atomically, answered with the new state, loop sees it
        let want = FanState { preset: Preset::Full, ..Default::default() };
        let a = proto::parse_answer(&s.ask(format!("{}\n", proto::encode_set(&want)).as_bytes())).expect("answer");
        assert_eq!(a.state, want);
        assert_eq!(std::fs::read_to_string(&s.file).unwrap(), want.to_text());
        assert_eq!(s.sh.lock().unwrap().state, want);
    }

    #[test]
    fn stalled_client_is_cut_off_after_one_second() {
        let s = Server::start("b");
        let _stalled = s.open(); // connects, sends nothing
        let t = Instant::now();
        let a = s.ask(b"get\n"); // waits for the instance, which frees after ~1 s
        assert!(proto::parse_answer(&a).is_some(), "{a}");
        assert!(t.elapsed() < Duration::from_secs(4), "{:?}", t.elapsed());
        // a half line that never ends
        let mut slow = s.open();
        slow.write_all(b"ge").unwrap();
        assert!(proto::parse_answer(&s.ask(b"get\n")).is_some());
    }

    #[test]
    fn only_one_server_instance_per_name() {
        let s = Server::start("c");
        assert!(create(&s.name).is_err(), "FILE_FLAG_FIRST_PIPE_INSTANCE");
    }
}
