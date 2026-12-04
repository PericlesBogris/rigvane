//! Read-only named pipe: every connected client gets the latest reading line
//! about every 2 seconds. Local clients only; logged-on users may read,
//! only SYSTEM and administrators get more.

use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use windows_sys::Win32::Foundation::{CloseHandle, ERROR_PIPE_CONNECTED, GetLastError, HANDLE, INVALID_HANDLE_VALUE};
use windows_sys::Win32::Security::Authorization::{ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1};
use windows_sys::Win32::Security::SECURITY_ATTRIBUTES;
use windows_sys::Win32::Storage::FileSystem::{FlushFileBuffers, WriteFile, FILE_FLAG_FIRST_PIPE_INSTANCE, PIPE_ACCESS_OUTBOUND};
use windows_sys::Win32::System::Pipes::{
    ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe, SetNamedPipeHandleState, PIPE_NOWAIT, PIPE_READMODE_BYTE,
    PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_BYTE, PIPE_WAIT,
};

const INSTANCES: u32 = 8;
const SDDL: &str = "D:P(A;;GA;;;SY)(A;;GA;;;BA)(A;;GR;;;IU)";

pub type Latest = Arc<Mutex<String>>;

fn w(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

struct Sd(*mut c_void);
unsafe impl Send for Sd {}
unsafe impl Sync for Sd {}

fn create(sd: &Sd, first: bool) -> Option<HANDLE> {
    let sa = SECURITY_ATTRIBUTES {
        nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: sd.0,
        bInheritHandle: 0,
    };
    let open_mode = PIPE_ACCESS_OUTBOUND | if first { FILE_FLAG_FIRST_PIPE_INSTANCE } else { 0 };
    let h = unsafe {
        CreateNamedPipeW(
            w(vitalpane_proto::PIPE_NAME).as_ptr(),
            open_mode,
            PIPE_TYPE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
            INSTANCES,
            vitalpane_proto::MAX_LINE as u32,
            0,
            0,
            &sa,
        )
    };
    (h != INVALID_HANDLE_VALUE).then_some(h)
}

/// In non-blocking mode a client that stopped reading fills the buffer and the
/// write comes up short: that client is dropped instead of holding the instance.
fn write_all(h: HANDLE, bytes: &[u8]) -> bool {
    let mut n = 0u32;
    let ok = unsafe { WriteFile(h, bytes.as_ptr(), bytes.len() as u32, &mut n, std::ptr::null_mut()) };
    ok != 0 && n as usize == bytes.len()
}

struct Pipe(HANDLE);
unsafe impl Send for Pipe {}

fn serve(pipe: Pipe, sd: Arc<Sd>, latest: Latest, stop: Arc<AtomicBool>) {
    let mut h = pipe.0;
    while !stop.load(Ordering::Relaxed) {
        let ok = unsafe { ConnectNamedPipe(h, std::ptr::null_mut()) } != 0 || unsafe { GetLastError() } == ERROR_PIPE_CONNECTED;
        if ok {
            // Connected: writes must never block on this client.
            let mode = PIPE_READMODE_BYTE | PIPE_NOWAIT;
            unsafe { SetNamedPipeHandleState(h, &mode, std::ptr::null(), std::ptr::null()) };
            while !stop.load(Ordering::Relaxed) {
                let line = latest.lock().map(|l| l.clone()).unwrap_or_default();
                if !line.is_empty() && !write_all(h, line.as_bytes()) {
                    break;
                }
                unsafe { FlushFileBuffers(h) };
                std::thread::sleep(Duration::from_secs(2));
            }
        }
        unsafe { DisconnectNamedPipe(h) };
        unsafe { CloseHandle(h) };
        // A fresh instance, in blocking mode for the next ConnectNamedPipe.
        loop {
            if stop.load(Ordering::Relaxed) {
                return;
            }
            if let Some(n) = create(&sd, false) {
                h = n;
                break;
            }
            std::thread::sleep(Duration::from_secs(5));
        }
    }
    unsafe { CloseHandle(h) };
}

/// Start the pipe threads. Fails if another process already owns the pipe name.
pub fn start(latest: Latest, stop: Arc<AtomicBool>) -> Result<(), String> {
    let mut raw: *mut c_void = std::ptr::null_mut();
    if unsafe { ConvertStringSecurityDescriptorToSecurityDescriptorW(w(SDDL).as_ptr(), SDDL_REVISION_1, &mut raw, std::ptr::null_mut()) } == 0 {
        return Err("security descriptor".into());
    }
    // Kept for the life of the process: every new instance needs it.
    let sd = Arc::new(Sd(raw));
    let first = create(&sd, true).ok_or_else(|| format!("CreateNamedPipe: {}", unsafe { GetLastError() }))?;
    let mut handles = vec![first];
    for _ in 1..INSTANCES {
        if let Some(h) = create(&sd, false) {
            handles.push(h);
        }
    }
    for h in handles {
        let (sd, latest, stop) = (sd.clone(), latest.clone(), stop.clone());
        let p = Pipe(h);
        std::thread::Builder::new()
            .name("vitalpane-pipe".into())
            .spawn(move || serve(p, sd, latest, stop))
            .map_err(|e| e.to_string())?;
    }
    Ok(())
}
