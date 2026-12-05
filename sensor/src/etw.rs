//! A Windows event trace session that counts frames and network bytes per
//! program for `activity`. It needs administrator rights, which the sensor
//! service has. From each event it reads only the header (provider, event id,
//! process id, time) and, for network events, the process id and byte count at
//! the start of the event data.
//!
//! Event ids and keywords: Microsoft-Windows-DXGI, -D3D9 and -DxgKrnl as listed
//! in PresentMon's PresentData/ETW headers; Microsoft-Windows-Kernel-Network
//! from its manifest.

use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use crate::activity::{Activity, Source};
use vitalpane_proto::{Fps, NetUse};
use windows_sys::core::GUID;
use windows_sys::Win32::System::Diagnostics::Etw::*;

pub type Shared = Arc<Mutex<Activity>>;
static SHARED: OnceLock<Shared> = OnceLock::new();

const SESSION: &str = "VitalPane Sensor Activity";
/// Event times are FILETIME: 100 ns steps.
const TICKS_PER_SEC: i64 = 10_000_000;
const RETRY: Duration = Duration::from_secs(30);

const DXGI: GUID = GUID::from_u128(0xCA11C036_0102_4A2D_A6AD_F03CFED5D3C9);
const D3D9: GUID = GUID::from_u128(0x783ACA0A_790E_4D7F_8451_AA850511C6B9);
const DXGKRNL: GUID = GUID::from_u128(0x802EC45A_1E99_4B83_9920_87C98277BA9D);
const NETWORK: GUID = GUID::from_u128(0x7DD42A49_5329_4832_8DFD_43D979153A88);

/// Providers and the keywords that select only their present / traffic events.
const PROVIDERS: [(GUID, u64); 4] = [
    (DXGI, 0x2),           // Events
    (D3D9, 0x2),           // Events
    (DXGKRNL, 0x800_0000), // Present
    (NETWORK, 0x30),       // IPv4, IPv6
];

fn same(a: &GUID, b: &GUID) -> bool {
    a.data1 == b.data1 && a.data2 == b.data2 && a.data3 == b.data3 && a.data4 == b.data4
}

/// What one event means for `Activity`.
#[derive(Debug, PartialEq)]
enum Seen {
    Frame(Source),
    /// true = received
    Traffic(bool),
}

fn classify(provider: &GUID, id: u16) -> Option<Seen> {
    if same(provider, &DXGI) {
        // Present_Start, PresentMultiplaneOverlay_Start
        return matches!(id, 42 | 55).then_some(Seen::Frame(Source::Dxgi));
    }
    if same(provider, &D3D9) {
        return (id == 1).then_some(Seen::Frame(Source::D3d9));
    }
    if same(provider, &DXGKRNL) {
        return match id {
            184 => Some(Seen::Frame(Source::KernelPresent)), // Present_Info
            171 => Some(Seen::Frame(Source::KernelHistory)), // PresentHistory_Start
            _ => None,
        };
    }
    if same(provider, &NETWORK) {
        // TCP v4, TCP v6, UDP v4, UDP v6: send, receive
        return match id {
            10 | 26 | 42 | 58 => Some(Seen::Traffic(false)),
            11 | 27 | 43 | 59 => Some(Seen::Traffic(true)),
            _ => None,
        };
    }
    None
}

/// (process id, bytes) from the start of a network event's data.
fn traffic_fields(data: &[u8]) -> Option<(u32, u32)> {
    let pid = u32::from_le_bytes(data.get(0..4)?.try_into().ok()?);
    let size = u32::from_le_bytes(data.get(4..8)?.try_into().ok()?);
    Some((pid, size))
}

fn lock(s: &Shared) -> std::sync::MutexGuard<'_, Activity> {
    s.lock().unwrap_or_else(|e| e.into_inner())
}

unsafe extern "system" fn on_event(rec: *mut EVENT_RECORD) {
    let (Some(rec), Some(shared)) = (unsafe { rec.as_ref() }, SHARED.get()) else { return };
    let h = &rec.EventHeader;
    match classify(&h.ProviderId, h.EventDescriptor.Id) {
        Some(Seen::Frame(src)) => lock(shared).present(h.ProcessId, src, h.TimeStamp),
        Some(Seen::Traffic(down)) => {
            if rec.UserData.is_null() {
                return;
            }
            let data = unsafe { std::slice::from_raw_parts(rec.UserData as *const u8, rec.UserDataLength as usize) };
            if let Some((pid, size)) = traffic_fields(data) {
                lock(shared).traffic(pid, size, down);
            }
        }
        None => {}
    }
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// EVENT_TRACE_PROPERTIES followed by room for the session name, 8-byte aligned.
fn properties() -> Vec<u64> {
    let head = std::mem::size_of::<EVENT_TRACE_PROPERTIES>();
    let total = head + (SESSION.len() + 1) * 2;
    let mut buf = vec![0u64; total.div_ceil(8)];
    let p = buf.as_mut_ptr() as *mut EVENT_TRACE_PROPERTIES;
    unsafe {
        (*p).Wnode.BufferSize = total as u32;
        (*p).Wnode.Flags = WNODE_FLAG_TRACED_GUID;
        // Performance-counter timestamps: precise enough for frame times.
        (*p).Wnode.ClientContext = 1;
        (*p).LogFileMode = EVENT_TRACE_REAL_TIME_MODE;
        (*p).FlushTimer = 1;
        (*p).LoggerNameOffset = head as u32;
    }
    buf
}

/// Stop our session, also one left over by an earlier run.
pub fn stop() {
    let name = wide(SESSION);
    let mut props = properties();
    unsafe { ControlTraceW(CONTROLTRACE_HANDLE { Value: 0 }, name.as_ptr(), props.as_mut_ptr() as *mut _, EVENT_TRACE_CONTROL_STOP) };
}

/// Run one session until it ends; Err when it could not start.
fn run() -> Result<(), u32> {
    let name = wide(SESSION);
    stop();
    let mut props = properties();
    let mut session = CONTROLTRACE_HANDLE { Value: 0 };
    let e = unsafe { StartTraceW(&mut session, name.as_ptr(), props.as_mut_ptr() as *mut _) };
    if e != 0 {
        return Err(e);
    }
    let enabled = PROVIDERS
        .iter()
        .filter(|(guid, keywords)| unsafe { EnableTraceEx2(session, guid, EVENT_CONTROL_CODE_ENABLE_PROVIDER, TRACE_LEVEL_VERBOSE as u8, *keywords, 0, 0, std::ptr::null()) } == 0)
        .count();
    if enabled == 0 {
        stop();
        return Err(1);
    }
    let mut logger = name.clone();
    let mut log: EVENT_TRACE_LOGFILEW = unsafe { std::mem::zeroed() };
    log.LoggerName = logger.as_mut_ptr();
    log.Anonymous1.ProcessTraceMode = PROCESS_TRACE_MODE_REAL_TIME | PROCESS_TRACE_MODE_EVENT_RECORD;
    log.Anonymous2.EventRecordCallback = Some(on_event);
    let handle = unsafe { OpenTraceW(&mut log) };
    if handle.Value == u64::MAX {
        stop();
        return Err(2);
    }
    // Blocks while the session runs.
    unsafe {
        ProcessTrace(&handle, 1, std::ptr::null(), std::ptr::null());
        CloseTrace(handle);
    }
    stop();
    Ok(())
}

/// Start counting in the background (once per process).
pub fn start() -> Option<Shared> {
    let mut first = false;
    let shared = SHARED
        .get_or_init(|| {
            first = true;
            Arc::new(Mutex::new(Activity::default()))
        })
        .clone();
    if first {
        std::thread::Builder::new()
            .name("vitalpane-etw".into())
            .spawn(|| loop {
                let _ = run();
                std::thread::sleep(RETRY);
            })
            .ok()?;
    }
    Some(shared)
}

fn now() -> i64 {
    let mut ft = windows_sys::Win32::Foundation::FILETIME { dwLowDateTime: 0, dwHighDateTime: 0 };
    unsafe { windows_sys::Win32::System::SystemInformation::GetSystemTimePreciseAsFileTime(&mut ft) };
    ((ft.dwHighDateTime as i64) << 32) | ft.dwLowDateTime as i64
}

/// Frame rates and network use for this tick.
pub fn take(shared: &Shared) -> (Vec<Fps>, Vec<NetUse>) {
    lock(shared).take(now(), TICKS_PER_SEC)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn events_are_told_apart_by_provider_and_id() {
        assert_eq!(classify(&DXGI, 42), Some(Seen::Frame(Source::Dxgi)));
        assert_eq!(classify(&DXGI, 43), None); // Present_Stop
        assert_eq!(classify(&D3D9, 1), Some(Seen::Frame(Source::D3d9)));
        assert_eq!(classify(&DXGKRNL, 184), Some(Seen::Frame(Source::KernelPresent)));
        assert_eq!(classify(&DXGKRNL, 17), None); // VSync
        // id 42 means a frame for DXGI but sent UDP data for the network provider
        assert_eq!(classify(&NETWORK, 42), Some(Seen::Traffic(false)));
        assert_eq!(classify(&NETWORK, 27), Some(Seen::Traffic(true)));
        assert_eq!(classify(&NETWORK, 12), None); // connect
        assert_eq!(classify(&GUID::from_u128(1), 42), None);
    }
    #[test]
    fn network_data_too_short_is_ignored() {
        assert_eq!(traffic_fields(&[1, 0, 0, 0, 0x10, 0x27, 0, 0, 9, 9]), Some((1, 10_000)));
        assert_eq!(traffic_fields(&[1, 0, 0, 0, 0x10]), None);
        assert_eq!(traffic_fields(&[]), None);
    }
    #[test]
    fn the_session_name_fits_after_the_properties() {
        let p = properties();
        let head = unsafe { &*(p.as_ptr() as *const EVENT_TRACE_PROPERTIES) };
        assert!(head.Wnode.BufferSize as usize <= p.len() * 8);
        assert_eq!(head.LoggerNameOffset as usize, std::mem::size_of::<EVENT_TRACE_PROPERTIES>());
    }
}
