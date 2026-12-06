//! Reads the CPU temperature lines Rigvane Sensor writes to its pipe.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use rigvane_proto::{plausible, Reading, Status, STALE_AFTER};

/// Latest reading and when it arrived.
pub type SensorShared = Arc<Mutex<Option<(Reading, Instant)>>>;

/// Temperature worth showing from the latest reading (`age` = time since it arrived).
pub fn sensor_value(latest: Option<(&Reading, Duration)>) -> Option<f32> {
    let (r, age) = latest?;
    if r.status != Status::Ok || age >= STALE_AFTER {
        return None;
    }
    r.cpu_c.filter(|t| plausible(*t))
}

/// The sensor's pipe, then the one of the old VitalPane Sensor.
const SENSOR_PIPES: [&str; 2] = [rigvane_proto::PIPE_NAME, rigvane_proto::OLD_PIPE_NAME];

/// Keep reading the sensor pipe on a background thread; reconnects every 5 s.
pub fn spawn() -> SensorShared {
    let shared: SensorShared = Arc::new(Mutex::new(None));
    let out = shared.clone();
    std::thread::Builder::new()
        .name("rigvane-sensor-client".into())
        .spawn(move || loop {
            if let Some(f) = SENSOR_PIPES.iter().find_map(|name| open_pipe(name).ok()) {
                read_lines(f, &out);
            }
            std::thread::sleep(Duration::from_secs(5));
        })
        .ok();
    shared
}

/// Open a pipe for reading. A server that took the name first may only learn
/// who we are (SecurityIdentification), never act as us.
pub fn open_pipe(name: &str) -> std::io::Result<std::fs::File> {
    use std::os::windows::fs::OpenOptionsExt;
    use windows_sys::Win32::Storage::FileSystem::{SECURITY_IDENTIFICATION, SECURITY_SQOS_PRESENT};
    std::fs::OpenOptions::new().read(true).security_qos_flags(SECURITY_SQOS_PRESENT | SECURITY_IDENTIFICATION).open(name)
}

fn read_lines(f: std::fs::File, out: &SensorShared) {
    use std::io::{BufRead, BufReader, Read};
    let mut reader = BufReader::new(f);
    let mut line = String::new();
    loop {
        line.clear();
        // One byte more than allowed tells us the line is too long.
        match (&mut reader).take(rigvane_proto::MAX_LINE as u64 + 1).read_line(&mut line) {
            Ok(0) | Err(_) => return,
            Ok(_) if line.len() > rigvane_proto::MAX_LINE => return,
            Ok(_) => {
                if let Some(r) = rigvane_proto::decode(&line) {
                    if let Ok(mut s) = out.lock() {
                        *s = Some((r, Instant::now()));
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_old_vitalpane_sensor_is_read_until_it_is_updated() {
        // the new pipe first; the old sensor speaks the same messages
        assert_eq!(SENSOR_PIPES, [r"\\.\pipe\RigvaneSensor", r"\\.\pipe\VitalPaneSensor"]);
    }

    fn r(status: Status, c: Option<f32>) -> Reading {
        Reading { version: "1.0.0".into(), status, cpu_c: c, detail: String::new(), code: None, ..Default::default() }
    }
    #[test]
    fn sensor_value_fresh_ok() {
        assert_eq!(sensor_value(Some((&r(Status::Ok, Some(50.0)), Duration::from_secs(2)))), Some(50.0));
    }
    #[test]
    fn sensor_value_stale() {
        assert_eq!(sensor_value(Some((&r(Status::Ok, Some(50.0)), Duration::from_secs(10)))), None);
    }
    #[test]
    fn sensor_value_ignores_non_ok() {
        assert_eq!(sensor_value(Some((&r(Status::NoPawnio, Some(50.0)), Duration::ZERO))), None);
    }
    #[test]
    fn sensor_value_implausible() {
        assert_eq!(sensor_value(Some((&r(Status::Ok, Some(150.0)), Duration::ZERO))), None);
    }
    #[test]
    fn sensor_value_none() {
        assert_eq!(sensor_value(None), None);
    }

    /// A server that owns the pipe name must only learn who the widget's user
    /// is (SecurityIdentification), never get a usable impersonation token.
    #[test]
    fn pipe_client_allows_identification_only() {
        use windows_sys::Win32::Foundation::{CloseHandle, HANDLE, INVALID_HANDLE_VALUE};
        use windows_sys::Win32::Security::{GetTokenInformation, RevertToSelf, TokenImpersonationLevel, TOKEN_QUERY};
        use windows_sys::Win32::Storage::FileSystem::PIPE_ACCESS_DUPLEX;
        use windows_sys::Win32::System::Pipes::{ConnectNamedPipe, CreateNamedPipeW, ImpersonateNamedPipeClient, PIPE_TYPE_BYTE, PIPE_WAIT};
        use windows_sys::Win32::System::Threading::{GetCurrentThread, OpenThreadToken};

        let name = format!(r"\\.\pipe\rigvane-test-{}", std::process::id());
        let w: Vec<u16> = name.encode_utf16().chain(std::iter::once(0)).collect();
        unsafe {
            let srv = CreateNamedPipeW(w.as_ptr(), PIPE_ACCESS_DUPLEX, PIPE_TYPE_BYTE | PIPE_WAIT, 1, 512, 512, 0, std::ptr::null());
            assert_ne!(srv, INVALID_HANDLE_VALUE);
            let n2 = name.clone();
            let client = std::thread::spawn(move || {
                let f = open_pipe(&n2).expect("client open");
                std::thread::sleep(Duration::from_millis(500));
                drop(f);
            });
            ConnectNamedPipe(srv, std::ptr::null_mut());
            let level = if ImpersonateNamedPipeClient(srv) != 0 {
                let mut tok: HANDLE = std::ptr::null_mut();
                let mut lvl: i32 = -1;
                let mut len = 0u32;
                if OpenThreadToken(GetCurrentThread(), TOKEN_QUERY, 1, &mut tok) != 0 {
                    GetTokenInformation(tok, TokenImpersonationLevel, &mut lvl as *mut i32 as *mut _, 4, &mut len);
                    CloseHandle(tok);
                }
                RevertToSelf();
                lvl
            } else {
                -1 // ERROR_CANNOT_IMPERSONATE: we never write, so nothing to impersonate
            };
            client.join().unwrap();
            CloseHandle(srv);
            // SECURITY_IMPERSONATION_LEVEL: 0 Anonymous, 1 Identification, 2 Impersonation, 3 Delegation
            assert!(level <= 1, "server got impersonation level {level}");
        }
    }

    /// Needs the installed service: cargo test -p rigvane -- --ignored
    #[test]
    #[ignore]
    fn reads_live_pipe() {
        let s = spawn();
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(8) {
            if let Some((r, at)) = s.lock().unwrap().clone() {
                assert!(sensor_value(Some((&r, at.elapsed()))).is_some(), "{r:?}");
                return;
            }
            std::thread::sleep(Duration::from_millis(200));
        }
        panic!("no reading from the sensor pipe");
    }
}
