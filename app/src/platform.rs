//! Windows-specific helpers. On other platforms these are no-ops so the
//! code still compiles (handy for development).

/// Work area of the primary monitor (screen minus taskbar), in physical pixels:
/// [left, top, right, bottom]
#[cfg(windows)]
pub fn work_area_px() -> Option<[i32; 4]> {
    use windows_sys::Win32::Foundation::RECT;
    use windows_sys::Win32::UI::WindowsAndMessaging::{SystemParametersInfoW, SPI_GETWORKAREA};
    unsafe {
        let mut r: RECT = std::mem::zeroed();
        let ok = SystemParametersInfoW(SPI_GETWORKAREA, 0, &mut r as *mut RECT as *mut _, 0);
        if ok != 0 {
            Some([r.left, r.top, r.right, r.bottom])
        } else {
            None
        }
    }
}

#[cfg(not(windows))]
pub fn work_area_px() -> Option<[i32; 4]> {
    None
}

const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const VALUE: &str = "Rigvane";

#[cfg(windows)]
pub fn set_autostart(enable: bool) -> Result<(), String> {
    use winreg::enums::{HKEY_CURRENT_USER, KEY_SET_VALUE};
    use winreg::RegKey;
    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    let key = hkcu
        .open_subkey_with_flags(RUN_KEY, KEY_SET_VALUE)
        .map_err(|e| e.to_string())?;
    if enable {
        let exe = std::env::current_exe().map_err(|e| e.to_string())?;
        key.set_value(VALUE, &format!("\"{}\"", exe.display()))
            .map_err(|e| e.to_string())
    } else {
        match key.delete_value(VALUE) {
            Ok(_) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(e.to_string()),
        }
    }
}

#[cfg(not(windows))]
pub fn set_autostart(_enable: bool) -> Result<(), String> {
    Ok(())
}

/// Whether Windows apps are in light mode (Settings → Personalisation → Colours).
#[cfg(windows)]
pub fn system_light() -> bool {
    use winreg::enums::HKEY_CURRENT_USER;
    winreg::RegKey::predef(HKEY_CURRENT_USER)
        .open_subkey(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize")
        .and_then(|k| k.get_value::<u32, _>("AppsUseLightTheme"))
        .is_ok_and(|v| v != 0)
}

#[cfg(not(windows))]
pub fn system_light() -> bool {
    false
}

/// The Windows display language (a LANGID such as 0x0407 for German).
#[cfg(windows)]
pub fn ui_langid() -> u16 {
    unsafe { windows_sys::Win32::Globalization::GetUserDefaultUILanguage() }
}

#[cfg(not(windows))]
pub fn ui_langid() -> u16 {
    0x0409
}

/// Whether a window rectangle covers a monitor rectangle ([left, top, right, bottom]).
pub fn covers(win: [i32; 4], mon: [i32; 4]) -> bool {
    win[0] <= mon[0] && win[1] <= mon[1] && win[2] >= mon[2] && win[3] >= mon[3]
}

/// The process of the window in front when it fills its whole monitor (a
/// full-screen or borderless game); never the desktop or Rigvane itself.
#[cfg(windows)]
pub fn full_screen_app() -> Option<u32> {
    use windows_sys::Win32::Foundation::RECT;
    use windows_sys::Win32::Graphics::Gdi::{GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONULL};
    use windows_sys::Win32::System::Threading::GetCurrentProcessId;
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetClassNameW, GetForegroundWindow, GetShellWindow, GetWindowRect, GetWindowThreadProcessId};
    unsafe {
        let w = GetForegroundWindow();
        if w.is_null() || w == GetShellWindow() {
            return None;
        }
        // The desktop behind the icons fills the screen too.
        let mut class = [0u16; 32];
        let n = GetClassNameW(w, class.as_mut_ptr(), class.len() as i32);
        if n > 0 && matches!(String::from_utf16_lossy(&class[..n as usize]).as_str(), "WorkerW" | "Progman") {
            return None;
        }
        let mut r: RECT = std::mem::zeroed();
        if GetWindowRect(w, &mut r) == 0 {
            return None;
        }
        let m = MonitorFromWindow(w, MONITOR_DEFAULTTONULL);
        if m.is_null() {
            return None;
        }
        let mut mi: MONITORINFO = std::mem::zeroed();
        mi.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
        if GetMonitorInfoW(m, &mut mi) == 0 {
            return None;
        }
        let mon = mi.rcMonitor;
        if !covers([r.left, r.top, r.right, r.bottom], [mon.left, mon.top, mon.right, mon.bottom]) {
            return None;
        }
        let mut pid = 0u32;
        GetWindowThreadProcessId(w, &mut pid);
        (pid != 0 && pid != GetCurrentProcessId()).then_some(pid)
    }
}

#[cfg(not(windows))]
pub fn full_screen_app() -> Option<u32> {
    None
}

/// "2026-12-05 18:42" in this PC's time zone, from Unix seconds.
#[cfg(windows)]
pub fn local_time(unix: i64) -> String {
    use windows_sys::Win32::Foundation::{FILETIME, SYSTEMTIME};
    use windows_sys::Win32::System::Time::{FileTimeToSystemTime, SystemTimeToTzSpecificLocalTime};
    let ticks = (unix.max(0) as u64 + 11_644_473_600) * 10_000_000;
    let ft = FILETIME { dwLowDateTime: ticks as u32, dwHighDateTime: (ticks >> 32) as u32 };
    unsafe {
        let mut utc: SYSTEMTIME = std::mem::zeroed();
        let mut local: SYSTEMTIME = std::mem::zeroed();
        if FileTimeToSystemTime(&ft, &mut utc) == 0 || SystemTimeToTzSpecificLocalTime(std::ptr::null(), &utc, &mut local) == 0 {
            return String::new();
        }
        format!("{:04}-{:02}-{:02} {:02}:{:02}", local.wYear, local.wMonth, local.wDay, local.wHour, local.wMinute)
    }
}

#[cfg(not(windows))]
pub fn local_time(_unix: i64) -> String {
    String::new()
}

/// If VitalPane or NetPulse (the app's old names) started with Windows, make
/// Rigvane start instead: write the new entry first, then remove the old ones.
#[cfg(windows)]
pub fn migrate_autostart() -> Result<(), String> {
    use winreg::enums::{HKEY_CURRENT_USER, KEY_QUERY_VALUE, KEY_SET_VALUE};
    use winreg::RegKey;
    const OLD: [&str; 2] = ["VitalPane", "NetPulse"];
    let key = RegKey::predef(HKEY_CURRENT_USER)
        .open_subkey_with_flags(RUN_KEY, KEY_SET_VALUE | KEY_QUERY_VALUE)
        .map_err(|e| e.to_string())?;
    let found: Vec<&str> = OLD.into_iter().filter(|o| key.get_raw_value(o).is_ok()).collect();
    if found.is_empty() {
        return Ok(());
    }
    set_autostart(true)?;
    for o in found {
        key.delete_value(o).map_err(|e| e.to_string())?;
    }
    Ok(())
}

#[cfg(not(windows))]
pub fn migrate_autostart() -> Result<(), String> {
    Ok(())
}

/// Load Segoe UI from the Windows fonts folder if present.
pub fn system_font(file: &str) -> Option<Vec<u8>> {
    let dir = std::env::var("WINDIR").unwrap_or_else(|_| r"C:\Windows".into());
    std::fs::read(std::path::Path::new(&dir).join("Fonts").join(file)).ok()
}

pub fn icon_rgba(size: u32) -> Vec<u8> {
    match size {
        64 => include_bytes!("../assets/icon64.rgba").to_vec(),
        _ => include_bytes!("../assets/icon32.rgba").to_vec(),
    }
}

/// Hide every top-level window of this process from the taskbar, from
/// third-party docks and from Alt+Tab. Docks use different rules, so we apply
/// all the usual "not an app window" markers:
/// * WS_EX_TOOLWINDOW, and no WS_EX_APPWINDOW
/// * owned by a hidden helper window (owned windows are skipped by docks)
/// * the borderless widget gets an empty title
/// (winit's skip_taskbar only removes the Windows taskbar button.)
/// The window titled `keep` (the mixer panel) gets the markers without being
/// hidden and shown again: that would take its focus, which closes it.
#[cfg(windows)]
pub fn hide_from_docks(keep: Option<&str>) {
    use std::sync::OnceLock;
    use windows_sys::core::BOOL;
    use windows_sys::Win32::Foundation::{HWND, LPARAM};
    use windows_sys::Win32::System::Threading::GetCurrentProcessId;
    use windows_sys::Win32::UI::WindowsAndMessaging::*;

    static OWNER: OnceLock<usize> = OnceLock::new();
    let owner = *OWNER.get_or_init(|| unsafe {
        let class: Vec<u16> = "STATIC\0".encode_utf16().collect();
        let title: Vec<u16> = "\0".encode_utf16().collect();
        CreateWindowExW(
            WS_EX_TOOLWINDOW,
            class.as_ptr(),
            title.as_ptr(),
            WS_POPUP,
            0,
            0,
            0,
            0,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null(),
        ) as usize
    });

    struct Pass {
        owner: HWND,
        keep: Option<Vec<u16>>,
    }

    unsafe extern "system" fn cb(hwnd: HWND, pass: LPARAM) -> BOOL {
        unsafe {
            let pass = &*(pass as *const Pass);
            let owner = pass.owner;
            if hwnd == owner {
                return 1;
            }
            let mut pid = 0u32;
            GetWindowThreadProcessId(hwnd, &mut pid);
            if pid != GetCurrentProcessId() || IsWindowVisible(hwnd) == 0 {
                return 1;
            }
            // Only touch our own egui/winit windows (class "Window Class").
            // Leave the tray's popup menu (#32768), tooltips etc. alone: hiding the
            // menu even for a moment closes it.
            let mut class = [0u16; 64];
            let n = GetClassNameW(hwnd, class.as_mut_ptr(), class.len() as i32);
            if n <= 0 || String::from_utf16_lossy(&class[..n as usize]) != "Window Class" {
                return 1;
            }
            let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
            let style = GetWindowLongPtrW(hwnd, GWL_STYLE);
            let want_ex = (ex | WS_EX_TOOLWINDOW as isize) & !(WS_EX_APPWINDOW as isize);
            let needs_owner = !owner.is_null() && GetWindow(hwnd, GW_OWNER).is_null();
            let kept = pass.keep.as_ref().is_some_and(|keep| {
                let mut title = [0u16; 128];
                let n = GetWindowTextW(hwnd, title.as_mut_ptr(), title.len() as i32);
                n > 0 && title[..n as usize] == keep[..]
            });
            let borderless = style & WS_CAPTION as isize == 0 && !kept;
            let has_title = GetWindowTextLengthW(hwnd) > 0;

            if want_ex != ex || needs_owner || (borderless && has_title) {
                let was_fg = GetForegroundWindow() == hwnd;
                // Docks and the shell re-read these only when a window is shown again.
                // Only the borderless widget gets the hide/show cycle; doing it to the
                // settings window can make it close or lose focus.
                if borderless {
                    ShowWindow(hwnd, SW_HIDE);
                }
                SetWindowLongPtrW(hwnd, GWL_EXSTYLE, want_ex);
                if needs_owner {
                    SetWindowLongPtrW(hwnd, GWLP_HWNDPARENT, owner as isize);
                }
                if borderless && has_title {
                    let empty: [u16; 1] = [0];
                    SetWindowTextW(hwnd, empty.as_ptr());
                }
                SetWindowPos(
                    hwnd,
                    std::ptr::null_mut(),
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_FRAMECHANGED | SWP_NOACTIVATE,
                );
                if borderless {
                    ShowWindow(hwnd, if was_fg { SW_SHOW } else { SW_SHOWNOACTIVATE });
                }
            }
        }
        1
    }
    let pass = Pass { owner: owner as HWND, keep: keep.map(|k| k.encode_utf16().collect()) };
    unsafe {
        EnumWindows(Some(cb), &pass as *const Pass as LPARAM);
    }
}

#[cfg(not(windows))]
pub fn hide_from_docks(_keep: Option<&str>) {}

#[cfg(windows)]
fn shell_open(file: &str, params: Option<&str>) {
    use windows_sys::Win32::UI::Shell::ShellExecuteW;
    use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
    let w = |s: &str| s.encode_utf16().chain(std::iter::once(0)).collect::<Vec<u16>>();
    let op = w("open");
    let f = w(file);
    let p = params.map(w);
    unsafe {
        ShellExecuteW(
            std::ptr::null_mut(),
            op.as_ptr(),
            f.as_ptr(),
            p.as_ref().map_or(std::ptr::null(), |p| p.as_ptr()),
            std::ptr::null(),
            SW_SHOWNORMAL,
        );
    }
}

#[cfg(not(windows))]
fn shell_open(_file: &str, _params: Option<&str>) {}

/// Task Manager auto-elevates, so it has to go through ShellExecute.
pub fn open_task_manager() {
    shell_open("taskmgr.exe", None);
}

pub fn open_url(url: &str) {
    if url.starts_with("https://") || url.starts_with("http://") {
        shell_open(url, None);
    }
}

/// True for another copy of the app: Rigvane*.exe, or VitalPane*.exe and
/// NetPulse*.exe (its old names), also saved under other file names. Never
/// the sensor service (RigvaneSensor.exe, VitalPaneSensor.exe).
pub fn is_other_instance(exe_name: &str) -> bool {
    let n = exe_name.to_lowercase();
    n.ends_with(".exe") && !n.contains("sensor") && ["rigvane", "vitalpane", "netpulse"].iter().any(|p| n.starts_with(p))
}

/// Only one Rigvane may run: end any other copy (see `is_other_instance`).
/// Two copies would fight over the hotkeys and show two tray icons.
pub fn close_other_instances() {
    use sysinfo::{ProcessRefreshKind, ProcessesToUpdate, System};
    let me = std::process::id();
    let Ok(mut sys) = System::new() else { return };
    sys.refresh_processes_specifics(ProcessesToUpdate::All, true, ProcessRefreshKind::nothing());
    let mut killed = false;
    for (pid, p) in sys.processes() {
        if pid.as_u32() == me {
            continue;
        }
        if is_other_instance(&p.name().to_string_lossy()) {
            killed |= p.kill();
        }
    }
    if killed {
        // let the old tray icon and hotkeys go away before we register ours
        std::thread::sleep(std::time::Duration::from_millis(600));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_window_counts_as_full_screen_when_it_covers_its_monitor() {
        let mon = [0, 0, 2560, 1440];
        assert!(covers([0, 0, 2560, 1440], mon));
        // exclusive or borderless games may overhang the edges
        assert!(covers([-8, -8, 2568, 1448], mon));
        // a maximised window leaves the taskbar visible
        assert!(!covers([-8, -8, 2568, 1400], mon));
        // a second monitor to the right
        assert!(covers([2560, 0, 4480, 1080], [2560, 0, 4480, 1080]));
        assert!(!covers([0, 0, 1280, 720], mon));
    }
    #[test]
    fn other_instances() {
        for n in ["Rigvane.exe", "rigvane-v1.0.exe", "VitalPane.exe", "VitalPane-v1.5.0.exe", "NetPulse.exe", "NetPulse-v1.5.exe"] {
            assert!(is_other_instance(n), "{n}");
        }
        for n in ["RigvaneSensor.exe", "rigvane-sensor.exe", "VitalPaneSensor.exe", "notepad.exe"] {
            assert!(!is_other_instance(n), "{n}");
        }
    }
}
