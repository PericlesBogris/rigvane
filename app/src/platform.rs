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
/// (winit's skip_taskbar only removes the Windows taskbar button.)
/// No window is hidden and shown again for it: that could take its focus, which
/// closes the mixer panel.
#[cfg(windows)]
pub fn hide_from_docks() {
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

    unsafe extern "system" fn cb(hwnd: HWND, owner: LPARAM) -> BOOL {
        unsafe {
            let owner = owner as HWND;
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
            let want_ex = (ex | WS_EX_TOOLWINDOW as isize) & !(WS_EX_APPWINDOW as isize);
            let needs_owner = !owner.is_null() && GetWindow(hwnd, GW_OWNER).is_null();
            if want_ex != ex || needs_owner {
                SetWindowLongPtrW(hwnd, GWL_EXSTYLE, want_ex);
                if needs_owner {
                    SetWindowLongPtrW(hwnd, GWLP_HWNDPARENT, owner as isize);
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
            }
        }
        1
    }
    unsafe {
        EnumWindows(Some(cb), owner as LPARAM);
    }
}

#[cfg(not(windows))]
pub fn hide_from_docks() {}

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

/// winit writes all the styles of a window again whenever one changes, also
/// when it shows the window for the first frame: correct them every time.
#[cfg(windows)]
unsafe extern "system" fn stay_layered(hwnd: windows_sys::Win32::Foundation::HWND, msg: u32, w: usize, l: isize, _id: usize, _data: usize) -> isize {
    use windows_sys::Win32::UI::WindowsAndMessaging::*;
    unsafe {
        let result = windows_sys::Win32::UI::Shell::DefSubclassProc(hwnd, msg, w, l);
        if msg == WM_STYLECHANGING && w as i32 == GWL_EXSTYLE {
            (*(l as *mut STYLESTRUCT)).styleNew |= WS_EX_LAYERED;
        }
        result
    }
}

/// NVIDIA's "Vulkan/OpenGL present method" can be set to show OpenGL through a
/// DXGI swapchain, which is solid: no see-through background, black corners.
/// For a layered window the driver keeps the transparency. It decides at the
/// first visible frame, so call this before it.
#[cfg(windows)]
pub fn keep_see_through(hwnd: isize) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetWindowLongPtrW, SetLayeredWindowAttributes, SetWindowLongPtrW, GWL_EXSTYLE, LWA_ALPHA};
    let hwnd = hwnd as windows_sys::Win32::Foundation::HWND;
    unsafe {
        windows_sys::Win32::UI::Shell::SetWindowSubclass(hwnd, Some(stay_layered), 1, 0);
        SetWindowLongPtrW(hwnd, GWL_EXSTYLE, GetWindowLongPtrW(hwnd, GWL_EXSTYLE));
        SetLayeredWindowAttributes(hwnd, 0, 255, LWA_ALPHA);
    }
}

/// No title bar, and the whole window is the app's. winit gives every window the
/// styles of one with a title bar, again whenever one of them changes.
#[cfg(windows)]
unsafe extern "system" fn no_frame(hwnd: windows_sys::Win32::Foundation::HWND, msg: u32, w: usize, l: isize, _id: usize, _data: usize) -> isize {
    use windows_sys::Win32::UI::WindowsAndMessaging::*;
    // winit leaves a line at the top, for the shadow
    if msg == WM_NCCALCSIZE && w != 0 {
        return 0;
    }
    // Windows paints a title bar when the window gets or loses the focus, even
    // without the styles of one; -1 tells it not to.
    let l = if msg == WM_NCACTIVATE { -1 } else { l };
    unsafe {
        let result = windows_sys::Win32::UI::Shell::DefSubclassProc(hwnd, msg, w, l);
        if msg == WM_STYLECHANGING && w as i32 == GWL_STYLE {
            (*(l as *mut STYLESTRUCT)).styleNew &= !(WS_CAPTION | WS_SYSMENU);
        }
        result
    }
}

/// Windows draws a frame behind a borderless window that has the styles of a
/// title bar: an outline with corners of its own, a shadow and a close button.
/// They show around the rounded corners and through the background.
#[cfg(windows)]
pub fn remove_frame(hwnd: isize) {
    use windows_sys::Win32::UI::WindowsAndMessaging::*;
    let hwnd = hwnd as windows_sys::Win32::Foundation::HWND;
    unsafe {
        windows_sys::Win32::UI::Shell::SetWindowSubclass(hwnd, Some(no_frame), 2, 0);
        SetWindowLongPtrW(hwnd, GWL_STYLE, GetWindowLongPtrW(hwnd, GWL_STYLE));
        SetWindowPos(hwnd, std::ptr::null_mut(), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED);
    }
}

#[cfg(not(windows))]
pub fn remove_frame(_hwnd: isize) {}

/// This thread's window with that title.
#[cfg(windows)]
pub fn own_window(title: &str) -> Option<isize> {
    use windows_sys::core::BOOL;
    use windows_sys::Win32::Foundation::{HWND, LPARAM};
    use windows_sys::Win32::System::Threading::GetCurrentThreadId;
    use windows_sys::Win32::UI::WindowsAndMessaging::{EnumThreadWindows, GetWindowTextW};
    struct Find {
        title: Vec<u16>,
        found: Option<isize>,
    }
    unsafe extern "system" fn cb(hwnd: HWND, find: LPARAM) -> BOOL {
        unsafe {
            let find = &mut *(find as *mut Find);
            let mut title = [0u16; 128];
            let n = GetWindowTextW(hwnd, title.as_mut_ptr(), title.len() as i32);
            if n > 0 && title[..n as usize] == find.title[..] {
                find.found = Some(hwnd as isize);
            }
            find.found.is_none() as BOOL
        }
    }
    let mut find = Find { title: title.encode_utf16().collect(), found: None };
    unsafe { EnumThreadWindows(GetCurrentThreadId(), Some(cb), &raw mut find as LPARAM) };
    find.found
}

#[cfg(not(windows))]
pub fn own_window(_title: &str) -> Option<isize> {
    None
}

#[cfg(not(windows))]
pub fn keep_see_through(_hwnd: isize) {}

/// DirectX draws above the window's own surface, which Windows leaves white
/// until something paints it, so it showed through the see-through parts.
/// Black here means clear: let Windows paint every window of the app with it.
#[cfg(windows)]
pub fn clear_window_surface(hwnd: isize) {
    use windows_sys::Win32::Graphics::Gdi::{GetStockObject, InvalidateRect, BLACK_BRUSH};
    use windows_sys::Win32::UI::WindowsAndMessaging::{SetClassLongPtrW, GCLP_HBRBACKGROUND};
    let hwnd = hwnd as windows_sys::Win32::Foundation::HWND;
    unsafe {
        SetClassLongPtrW(hwnd, GCLP_HBRBACKGROUND, GetStockObject(BLACK_BRUSH) as isize);
        InvalidateRect(hwnd, std::ptr::null(), 1);
    }
}

#[cfg(not(windows))]
pub fn clear_window_surface(_hwnd: isize) {}

/// Tell the user, in the Windows language, that the app could not open.
/// `reasons` is what each renderer said, for a bug report.
#[cfg(windows)]
pub fn start_error(reasons: &str) {
    use crate::i18n::{set, t, Lang};
    use windows_sys::Win32::UI::WindowsAndMessaging::{MessageBoxW, MB_ICONERROR, MB_OK, MB_SETFOREGROUND};
    set(Lang::from_windows(ui_langid()));
    let text = format!(
        "{}\n\n{reasons}",
        t(
            "Rigvane could not open its window. It needs OpenGL 2.0 or DirectX 12; updating the graphics driver usually fixes this.",
            "Το Rigvane δεν μπόρεσε να ανοίξει το παράθυρό του. Χρειάζεται OpenGL 2.0 ή DirectX 12· συνήθως αρκεί μια ενημέρωση του οδηγού της κάρτας γραφικών."
        )
    );
    let wide = |s: &str| s.encode_utf16().chain(Some(0)).collect::<Vec<u16>>();
    unsafe { MessageBoxW(std::ptr::null_mut(), wide(&text).as_ptr(), wide("Rigvane").as_ptr(), MB_OK | MB_ICONERROR | MB_SETFOREGROUND) };
}

#[cfg(not(windows))]
pub fn start_error(reasons: &str) {
    eprintln!("Rigvane: {reasons}");
}

/// A question in a window of Windows', also before and outside our own.
#[cfg(windows)]
pub fn ask_yes_no(text: &str) -> bool {
    use windows_sys::Win32::UI::WindowsAndMessaging::{MessageBoxW, IDYES, MB_DEFBUTTON2, MB_ICONQUESTION, MB_SETFOREGROUND, MB_TOPMOST, MB_YESNO};
    let wide = |s: &str| s.encode_utf16().chain(Some(0)).collect::<Vec<u16>>();
    let style = MB_YESNO | MB_DEFBUTTON2 | MB_ICONQUESTION | MB_SETFOREGROUND | MB_TOPMOST;
    unsafe { MessageBoxW(std::ptr::null_mut(), wide(text).as_ptr(), wide("Rigvane").as_ptr(), style) == IDYES }
}

#[cfg(not(windows))]
pub fn ask_yes_no(_text: &str) -> bool {
    true
}

/// Exists while files are on their way, so that a second Rigvane asks before it
/// closes this one.
pub struct TransferFlag(#[allow(dead_code)] isize);

#[cfg(windows)]
fn transfer_event() -> Vec<u16> {
    "Local\\Rigvane.Transfer\0".encode_utf16().collect()
}

impl TransferFlag {
    #[cfg(windows)]
    pub fn new() -> TransferFlag {
        use windows_sys::Win32::System::Threading::CreateEventW;
        TransferFlag(unsafe { CreateEventW(std::ptr::null(), 1, 0, transfer_event().as_ptr()) } as isize)
    }
    #[cfg(not(windows))]
    pub fn new() -> TransferFlag {
        TransferFlag(0)
    }
}

#[cfg(windows)]
impl Drop for TransferFlag {
    fn drop(&mut self) {
        if self.0 != 0 {
            unsafe { windows_sys::Win32::Foundation::CloseHandle(self.0 as _) };
        }
    }
}

/// Whether a Rigvane of this user is sending or receiving files.
#[cfg(windows)]
pub fn transfer_running() -> bool {
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::Threading::{OpenEventW, EVENT_MODIFY_STATE};
    unsafe {
        let h = OpenEventW(EVENT_MODIFY_STATE, 0, transfer_event().as_ptr());
        !h.is_null() && CloseHandle(h) != 0
    }
}

#[cfg(not(windows))]
pub fn transfer_running() -> bool {
    false
}

/// Keep the PC from going to sleep. Counts for the calling thread.
pub fn keep_awake(on: bool) {
    #[cfg(windows)]
    unsafe {
        use windows_sys::Win32::System::Power::{SetThreadExecutionState, ES_CONTINUOUS, ES_SYSTEM_REQUIRED};
        SetThreadExecutionState(if on { ES_CONTINUOUS | ES_SYSTEM_REQUIRED } else { ES_CONTINUOUS });
    }
    #[cfg(not(windows))]
    let _ = on;
}

/// Windows' window to choose a folder, above `owner`.
#[cfg(windows)]
pub fn pick_folder(now: &std::path::Path, owner: Option<isize>) -> Option<std::path::PathBuf> {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED};
    use windows::Win32::UI::Shell::{FileOpenDialog, IFileOpenDialog, IShellItem, SHCreateItemFromParsingName, FOS_FORCEFILESYSTEM, FOS_PICKFOLDERS, SIGDN_FILESYSPATH};
    unsafe {
        let com = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let pick = || -> windows::core::Result<std::path::PathBuf> {
            let d: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER)?;
            d.SetOptions(d.GetOptions()? | FOS_PICKFOLDERS | FOS_FORCEFILESYSTEM)?;
            if let Ok(item) = SHCreateItemFromParsingName::<_, _, IShellItem>(&windows::core::HSTRING::from(now.as_os_str()), None) {
                let _ = d.SetFolder(&item);
            }
            d.Show(owner.map(|h| HWND(h as *mut _)))?;
            let name = d.GetResult()?.GetDisplayName(SIGDN_FILESYSPATH)?;
            let path = name.to_hstring().to_os_string().into();
            CoTaskMemFree(Some(name.0 as *const _));
            Ok(path)
        };
        let picked = pick().ok();
        if com.is_ok() {
            CoUninitialize();
        }
        picked
    }
}

#[cfg(not(windows))]
pub fn pick_folder(_now: &std::path::Path, _owner: Option<isize>) -> Option<std::path::PathBuf> {
    None
}

/// Whether Windows has the network with the internet connection as a public one,
/// where its firewall lets in less. None when Windows does not say.
#[cfg(windows)]
pub fn public_network() -> Option<bool> {
    use windows::Win32::Networking::NetworkListManager::{INetwork, INetworkListManager, NetworkListManager, NLM_ENUM_NETWORK_CONNECTED, NLM_NETWORK_CATEGORY_PUBLIC};
    use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_ALL, COINIT_MULTITHREADED};
    unsafe {
        let com = CoInitializeEx(None, COINIT_MULTITHREADED);
        let ask = || -> windows::core::Result<bool> {
            let m: INetworkListManager = CoCreateInstance(&NetworkListManager, None, CLSCTX_ALL)?;
            let all = m.GetNetworks(NLM_ENUM_NETWORK_CONNECTED)?;
            let mut public = false;
            loop {
                let mut one: [Option<INetwork>; 1] = [None];
                let mut n = 0;
                let _ = all.Next(&mut one, Some(&mut n));
                let [Some(net)] = one else { return Ok(public) };
                // (not the virtual ones of other programs)
                public |= net.IsConnectedToInternet()?.as_bool() && net.GetCategory()? == NLM_NETWORK_CATEGORY_PUBLIC;
            }
        };
        let public = ask().ok();
        if com.is_ok() {
            CoUninitialize();
        }
        public
    }
}

#[cfg(not(windows))]
pub fn public_network() -> Option<bool> {
    None
}

/// Open a folder in Explorer.
pub fn open_folder(p: &std::path::Path) {
    if p.is_dir() {
        shell_open(&p.display().to_string(), None);
    }
}

/// Task Manager auto-elevates, so it has to go through ShellExecute.
pub fn open_task_manager() {
    shell_open("taskmgr.exe", None);
}

pub fn open_url(url: &str) {
    if url.starts_with("https://") || url.starts_with("http://") {
        shell_open(url, None);
    }
}

/// True for another copy of the app: Rigvane*.exe, also saved under another
/// file name (Rigvane-v2.exe). Never the sensor service (RigvaneSensor.exe).
pub fn is_other_instance(exe_name: &str) -> bool {
    let n = exe_name.to_lowercase();
    n.ends_with(".exe") && !n.contains("sensor") && n.starts_with("rigvane")
}

/// Only one Rigvane may run: end any other copy (see `is_other_instance`).
/// Two copies would fight over the hotkeys and show two tray icons.
pub fn close_other_instances() {
    if other_instances(|p| p.kill()) {
        // let the old tray icon and hotkeys go away before we register ours
        std::thread::sleep(std::time::Duration::from_millis(600));
    }
}

/// Whether another copy of the app runs for this user. (One of somebody else who
/// is signed in too does not take what is sent here.)
pub fn other_instance_runs() -> bool {
    use windows_sys::Win32::System::RemoteDesktop::ProcessIdToSessionId;
    let session = |pid: u32| {
        let mut s = 0;
        (unsafe { ProcessIdToSessionId(pid, &mut s) } != 0).then_some(s)
    };
    let here = session(std::process::id());
    other_instances(|p| session(p.pid().as_u32()) == here)
}

/// Does `f` with every other copy of the app; whether it was true for one.
fn other_instances(f: impl Fn(&sysinfo::Process) -> bool) -> bool {
    use sysinfo::{ProcessRefreshKind, ProcessesToUpdate, System};
    let me = std::process::id();
    let Ok(mut sys) = System::new() else { return false };
    sys.refresh_processes_specifics(ProcessesToUpdate::All, true, ProcessRefreshKind::nothing());
    let others = sys.processes().iter().filter(|(pid, p)| pid.as_u32() != me && is_other_instance(&p.name().to_string_lossy()));
    others.fold(false, |any, (_, p)| f(p) || any)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(windows)]
    fn hidden_window() -> windows_sys::Win32::Foundation::HWND {
        use windows_sys::Win32::UI::WindowsAndMessaging::*;
        let class: Vec<u16> = "STATIC\0".encode_utf16().collect();
        let none = std::ptr::null_mut();
        let hwnd = unsafe { CreateWindowExW(WS_EX_TOOLWINDOW, class.as_ptr(), std::ptr::null(), WS_CAPTION | WS_SYSMENU, 0, 0, 10, 10, none, none, none, std::ptr::null()) };
        assert!(!hwnd.is_null());
        hwnd
    }
    /// Windows' frame has its own corners, a shadow and a close button, which all
    /// show around and through the rounded widget.
    #[cfg(windows)]
    #[test]
    fn windows_draws_no_frame_around_the_widget() {
        use windows_sys::Win32::Foundation::{POINT, RECT};
        use windows_sys::Win32::Graphics::{Dwm::*, Gdi::ClientToScreen};
        use windows_sys::Win32::UI::WindowsAndMessaging::*;
        let look = |hwnd| unsafe {
            let (mut window, mut client, mut origin, mut drawn) = (RECT::default(), RECT::default(), POINT::default(), 1i32);
            GetWindowRect(hwnd, &mut window);
            GetClientRect(hwnd, &mut client);
            ClientToScreen(hwnd, &mut origin);
            assert_eq!(DwmGetWindowAttribute(hwnd, DWMWA_NCRENDERING_ENABLED as u32, (&raw mut drawn).cast(), 4), 0);
            let fills = (origin.x, origin.y, client.right, client.bottom) == (window.left, window.top, window.right - window.left, window.bottom - window.top);
            (fills, drawn != 0)
        };
        unsafe {
            let hwnd = hidden_window();
            let before = look(hwnd);
            remove_frame(hwnd as isize);
            let after = look(hwnd);
            // as winit does whenever one of its styles changes; a new size asks for the frame's again
            SetWindowLongW(hwnd, GWL_STYLE, (WS_CAPTION | WS_SYSMENU) as i32);
            SetWindowPos(hwnd, std::ptr::null_mut(), 5, 5, 300, 200, SWP_NOZORDER | SWP_NOACTIVATE);
            let resized = look(hwnd);
            DestroyWindow(hwnd);
            assert_eq!((before, after, resized), ((false, true), (true, false), (true, false)));
        }
    }
    #[cfg(windows)]
    #[test]
    fn the_widget_stays_a_layered_window_at_full_strength() {
        use windows_sys::Win32::UI::WindowsAndMessaging::*;
        unsafe {
            let hwnd = hidden_window();
            keep_see_through(hwnd as isize);
            // as winit does when it shows the window, just before the first frame
            SetWindowLongW(hwnd, GWL_EXSTYLE, WS_EX_TOOLWINDOW as i32);
            let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32;
            let (mut key, mut alpha, mut flags) = (0, 0, 0);
            let set = GetLayeredWindowAttributes(hwnd, &mut key, &mut alpha, &mut flags);
            DestroyWindow(hwnd);
            // without a strength Windows would not show it at all
            assert_eq!(ex & (WS_EX_LAYERED | WS_EX_TOOLWINDOW), WS_EX_LAYERED | WS_EX_TOOLWINDOW);
            assert_eq!((set != 0, alpha, flags), (true, 255, LWA_ALPHA));
        }
    }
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
    #[cfg(windows)]
    #[test]
    fn a_transfer_is_seen_by_another_copy() {
        // (a real transfer of the Rigvane that runs here would show too)
        if !transfer_running() {
            let flag = TransferFlag::new();
            assert!(transfer_running());
            drop(flag);
            assert!(!transfer_running());
        }
    }
    #[test]
    fn other_instances() {
        for n in ["Rigvane.exe", "rigvane-v1.0.exe", "Rigvane-arm64.exe"] {
            assert!(is_other_instance(n), "{n}");
        }
        for n in ["RigvaneSensor.exe", "rigvane-sensor.exe", "notepad.exe"] {
            assert!(!is_other_instance(n), "{n}");
        }
    }

    /// cargo test -p rigvane kind_of_network -- --ignored --no-capture
    #[test]
    #[ignore = "depends on the network of this PC"]
    fn kind_of_network() {
        println!("public: {:?}", public_network());
        assert!(public_network().is_some());
    }
}
