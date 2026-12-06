//! The volume icon in the tray, its mixer panel, and the "Rigvane volume"
//! shortcut that opens the panel from a dock or the desktop.

use std::path::{Path, PathBuf};

use egui::{pos2, Pos2, Rect, Vec2};

/// What the shortcut passes to Rigvane: open the mixer panel.
pub const MIXER_ARG: &str = "--mixer";
/// Space between the panel and the screen's edge or the taskbar, in points.
pub const PANEL_GAP: f32 = 8.0;
/// The speaker among the exe's icons (build.rs embeds it second).
pub const ICON_INDEX: i32 = 1;
/// Width of the panel, in points.
pub const PANEL_W: f32 = 430.0;

/// Rigvane was started to open the mixer (by the shortcut).
pub fn wants_mixer(args: &[String]) -> bool {
    args.iter().skip(1).any(|a| a.eq_ignore_ascii_case(MIXER_ARG))
}

/// Where the panel goes for a click on `icon`: centred on it, at the edge of
/// the work area next to the taskbar, and inside the work area.
pub fn panel_pos(icon: Rect, size: Vec2, area: Rect) -> Pos2 {
    let left = area.left() + PANEL_GAP;
    let right = (area.right() - size.x - PANEL_GAP).max(left);
    let x = (icon.center().x - size.x / 2.0).clamp(left, right);
    // the taskbar is at the bottom unless the icon sits in the upper half
    let y = if icon.center().y >= area.center().y { area.bottom() - size.y - PANEL_GAP } else { area.top() + PANEL_GAP };
    pos2(x, y.max(area.top() + PANEL_GAP))
}

/// The panel on a monitor whose work area and the clicked `icon` are in that
/// monitor's pixels (`scale` 1.5 at 150%). `size` is in points. Gives the
/// position in pixels and the size, shortened to fit the work area.
pub fn place(icon: Rect, size: Vec2, work: Rect, scale: f32) -> (Pos2, Vec2) {
    let pts = |r: Rect| Rect::from_min_max((r.min.to_vec2() / scale).to_pos2(), (r.max.to_vec2() / scale).to_pos2());
    let area = pts(work);
    let size = Vec2::new(size.x, size.y.min(area.height() - 2.0 * PANEL_GAP));
    let pos = panel_pos(pts(icon), size, area);
    ((pos.to_vec2() * scale).to_pos2(), size)
}

/// A monitor's work area (without the taskbar), in its pixels, and its scale.
#[derive(Clone, Copy, Debug)]
pub struct Monitor {
    pub work: Rect,
    pub scale: f32,
}

/// The monitor at a point on the screen, in pixels (the nearest one when the
/// point is off every screen).
#[cfg(windows)]
pub fn monitor_at(px: [i32; 2]) -> Option<Monitor> {
    use windows_sys::Win32::Foundation::POINT;
    use windows_sys::Win32::Graphics::Gdi::{GetMonitorInfoW, MonitorFromPoint, MONITORINFO, MONITOR_DEFAULTTONEAREST};
    use windows_sys::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
    unsafe {
        let m = MonitorFromPoint(POINT { x: px[0], y: px[1] }, MONITOR_DEFAULTTONEAREST);
        if m.is_null() {
            return None;
        }
        let mut info: MONITORINFO = std::mem::zeroed();
        info.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
        if GetMonitorInfoW(m, &mut info) == 0 {
            return None;
        }
        let (mut dx, mut dy) = (96u32, 96u32);
        let scale = if GetDpiForMonitor(m, MDT_EFFECTIVE_DPI, &mut dx, &mut dy) == 0 { dx as f32 / 96.0 } else { 1.0 };
        let r = info.rcWork;
        Some(Monitor { work: Rect::from_min_max(pos2(r.left as f32, r.top as f32), pos2(r.right as f32, r.bottom as f32)), scale })
    }
}

#[cfg(not(windows))]
pub fn monitor_at(_px: [i32; 2]) -> Option<Monitor> {
    None
}

/// What Windows 11 remembers about one tray icon, under
/// HKCU\Control Panel\NotifyIconSettings: whose it is, the tooltip it first
/// had, and whether it shows on the taskbar (Settings > Personalization >
/// Taskbar > Other system tray icons). No value means nobody chose yet.
#[derive(Debug)]
pub struct IconEntry {
    pub path: String,
    pub tip: String,
    pub promoted: Option<u32>,
}

/// The entry is this exe's speaker (by its tooltip, in any language) and
/// nobody has chosen whether it shows: then it should, as it is only there to
/// be clicked. A choice the user made in Windows' settings stays.
pub fn should_promote(e: &IconEntry, exe: &Path, tips: &[&str]) -> bool {
    e.promoted.is_none() && is_speaker(e, exe, tips)
}

/// The entry is this exe's speaker (Windows may write the path in other case).
fn is_speaker(e: &IconEntry, exe: &Path, tips: &[&str]) -> bool {
    e.path.to_lowercase() == exe.to_string_lossy().to_lowercase() && tips.contains(&e.tip.as_str())
}

/// Show this exe's speaker on the taskbar instead of among the hidden icons,
/// when nobody chose for it. True once its entry was found (Windows writes it
/// a moment after the icon appears).
#[cfg(windows)]
pub fn promote_speaker(exe: &Path, tips: &[&str]) -> bool {
    use winreg::enums::{HKEY_CURRENT_USER, KEY_READ, KEY_SET_VALUE};
    use winreg::RegKey;
    let Ok(all) = RegKey::predef(HKEY_CURRENT_USER).open_subkey_with_flags(r"Control Panel\NotifyIconSettings", KEY_READ) else {
        return false;
    };
    let mut found = false;
    for name in all.enum_keys().flatten() {
        let Ok(key) = all.open_subkey_with_flags(&name, KEY_READ | KEY_SET_VALUE) else { continue };
        let e = IconEntry {
            path: key.get_value("ExecutablePath").unwrap_or_default(),
            tip: key.get_value("InitialTooltip").unwrap_or_default(),
            promoted: key.get_value("IsPromoted").ok(),
        };
        if should_promote(&e, exe, tips) {
            let _ = key.set_value("IsPromoted", &1u32);
        }
        found |= is_speaker(&e, exe, tips);
    }
    found
}

#[cfg(not(windows))]
pub fn promote_speaker(_exe: &Path, _tips: &[&str]) -> bool {
    true
}

/// The panel's height for a number of program rows: the device, then the
/// programs, up to 8 before it scrolls.
pub fn panel_height(programs: usize) -> f32 {
    const HEAD: f32 = 46.0;
    const GROUP: f32 = 30.0;
    const ROW: f32 = 66.0;
    HEAD + GROUP + ROW + GROUP + ROW * programs.clamp(1, 8) as f32 + 14.0
}

/// The speaker icon as raw RGBA, 32 or 64 pixels.
pub fn volume_rgba(size: u32) -> Vec<u8> {
    match size {
        64 => include_bytes!("../assets/volume64.rgba").to_vec(),
        _ => include_bytes!("../assets/volume32.rgba").to_vec(),
    }
}

/// The panel window's icon, made once.
pub fn window_icon() -> std::sync::Arc<egui::IconData> {
    static ICON: std::sync::OnceLock<std::sync::Arc<egui::IconData>> = std::sync::OnceLock::new();
    ICON.get_or_init(|| std::sync::Arc::new(egui::IconData { rgba: volume_rgba(64), width: 64, height: 64 })).clone()
}

/// Where Rigvane keeps the shortcut it offers.
pub fn shortcut_path(dir: &Path) -> PathBuf {
    dir.join("Rigvane volume.lnk")
}

const EVENT_NAME: &str = r"Local\Rigvane.OpenMixer";

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

/// Ask a running Rigvane to open its mixer. False when none is running.
#[cfg(windows)]
pub fn signal_running() -> bool {
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::Threading::{OpenEventW, SetEvent, EVENT_MODIFY_STATE};
    use windows_sys::Win32::UI::WindowsAndMessaging::{AllowSetForegroundWindow, ASFW_ANY};
    let name = wide(EVENT_NAME);
    unsafe {
        let h = OpenEventW(EVENT_MODIFY_STATE, 0, name.as_ptr());
        if h.is_null() {
            return false;
        }
        // this copy was just started by a click, so it may hand the
        // foreground on: the panel then gets the focus it needs
        AllowSetForegroundWindow(ASFW_ANY);
        let ok = SetEvent(h) != 0;
        CloseHandle(h);
        ok
    }
}

#[cfg(not(windows))]
pub fn signal_running() -> bool {
    false
}

/// In the running Rigvane: set `open` and wake the UI each time the shortcut asks.
#[cfg(windows)]
pub fn listen(ctx: egui::Context, open: std::sync::Arc<std::sync::atomic::AtomicBool>) {
    use std::sync::atomic::Ordering;
    use windows_sys::Win32::Foundation::WAIT_OBJECT_0;
    use windows_sys::Win32::System::Threading::{CreateEventW, WaitForSingleObject, INFINITE};
    let name = wide(EVENT_NAME);
    // auto-reset: each signal opens the panel once
    let h = unsafe { CreateEventW(std::ptr::null(), 0, 0, name.as_ptr()) };
    if h.is_null() {
        return;
    }
    let h = h as usize;
    let _ = std::thread::Builder::new().name("rigvane-mixer-event".into()).spawn(move || loop {
        if unsafe { WaitForSingleObject(h as _, INFINITE) } != WAIT_OBJECT_0 {
            return;
        }
        open.store(true, Ordering::Relaxed);
        ctx.request_repaint();
    });
}

#[cfg(not(windows))]
pub fn listen(_ctx: egui::Context, _open: std::sync::Arc<std::sync::atomic::AtomicBool>) {}

/// Write a shortcut that starts `exe --mixer`, with the speaker icon.
#[cfg(windows)]
pub fn create_shortcut(lnk: &Path, exe: &Path) -> Result<(), String> {
    use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED};
    // on the UI thread COM is already set up (S_FALSE), which needs the same undoing
    let init = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.is_ok();
    let r = write_shortcut(lnk, exe);
    if init {
        unsafe { CoUninitialize() };
    }
    r
}

#[cfg(windows)]
fn write_shortcut(lnk: &Path, exe: &Path) -> Result<(), String> {
    use windows::core::{Interface, HSTRING};
    use windows::Win32::System::Com::{CoCreateInstance, IPersistFile, CLSCTX_INPROC_SERVER};
    use windows::Win32::UI::Shell::{IShellLinkW, ShellLink};
    let e = |e: windows::core::Error| e.to_string();
    unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).map_err(e)?;
        link.SetPath(&HSTRING::from(exe.as_os_str())).map_err(e)?;
        link.SetArguments(&HSTRING::from(MIXER_ARG)).map_err(e)?;
        link.SetIconLocation(&HSTRING::from(exe.as_os_str()), ICON_INDEX).map_err(e)?;
        link.SetDescription(&HSTRING::from("Rigvane volume mixer")).map_err(e)?;
        if let Some(dir) = exe.parent() {
            link.SetWorkingDirectory(&HSTRING::from(dir.as_os_str())).map_err(e)?;
        }
        if let Some(dir) = lnk.parent() {
            std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        }
        link.cast::<IPersistFile>().map_err(e)?.Save(&HSTRING::from(lnk.as_os_str()), true).map_err(e)
    }
}

#[cfg(not(windows))]
pub fn create_shortcut(_lnk: &Path, _exe: &Path) -> Result<(), String> {
    Err("Windows only".into())
}

/// The target and arguments of a shortcut.
#[cfg(all(windows, test))]
fn read_shortcut(lnk: &Path) -> Result<(String, String), String> {
    use windows::core::{Interface, HSTRING};
    use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, IPersistFile, CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, STGM_READ};
    use windows::Win32::UI::Shell::{IShellLinkW, ShellLink};
    let e = |e: windows::core::Error| e.to_string();
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).map_err(e)?;
        link.cast::<IPersistFile>().map_err(e)?.Load(&HSTRING::from(lnk.as_os_str()), STGM_READ).map_err(e)?;
        let mut path = [0u16; 1024];
        link.GetPath(&mut path, std::ptr::null_mut(), 0).map_err(e)?;
        let mut args = [0u16; 1024];
        link.GetArguments(&mut args).map_err(e)?;
        let s = |b: &[u16]| String::from_utf16_lossy(&b[..b.iter().position(|c| *c == 0).unwrap_or(b.len())]);
        Ok((s(&path), s(&args)))
    }
}

/// Drag a file out of Rigvane, as Explorer does: a dock, the desktop or a
/// folder takes it. Returns when it is dropped or the drag is cancelled.
#[cfg(windows)]
pub fn drag_file(path: &Path) -> Result<(), String> {
    use windows::core::{implement, BOOL, HRESULT, HSTRING};
    use windows::Win32::Foundation::{DRAGDROP_S_CANCEL, DRAGDROP_S_DROP, DRAGDROP_S_USEDEFAULTCURSORS, S_OK};
    use windows::Win32::System::Com::IDataObject;
    use windows::Win32::System::Ole::{DoDragDrop, IDropSource, IDropSource_Impl, DROPEFFECT, DROPEFFECT_COPY, DROPEFFECT_LINK};
    use windows::Win32::System::SystemServices::{MK_LBUTTON, MODIFIERKEYS_FLAGS};
    use windows::Win32::UI::Shell::{BHID_DataObject, IShellItem, SHCreateItemFromParsingName};

    #[implement(IDropSource)]
    struct Source;

    impl IDropSource_Impl for Source_Impl {
        fn QueryContinueDrag(&self, escape: BOOL, keys: MODIFIERKEYS_FLAGS) -> HRESULT {
            if escape.as_bool() {
                DRAGDROP_S_CANCEL
            } else if (keys & MK_LBUTTON).0 == 0 {
                DRAGDROP_S_DROP
            } else {
                S_OK
            }
        }
        fn GiveFeedback(&self, _effect: DROPEFFECT) -> HRESULT {
            DRAGDROP_S_USEDEFAULTCURSORS
        }
    }

    use windows_sys::Win32::UI::Input::KeyboardAndMouse::GetCapture;
    use windows_sys::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_LBUTTONUP};
    let e = |e: windows::core::Error| e.to_string();
    unsafe {
        // the window the drag starts from (it holds the mouse since the
        // button went down): it never sees the button go up
        let from = GetCapture();
        // the shell's own description of the file, as Explorer hands out
        let item: IShellItem = SHCreateItemFromParsingName(&HSTRING::from(path.as_os_str()), None).map_err(e)?;
        let data: IDataObject = item.BindToHandler(None, &BHID_DataObject).map_err(e)?;
        let source: IDropSource = Source.into();
        let mut effect = DROPEFFECT::default();
        let r = DoDragDrop(&data, &source, DROPEFFECT_COPY | DROPEFFECT_LINK, &mut effect);
        // ...so tell it, or it would think the button is still held
        if !from.is_null() {
            PostMessageW(from, WM_LBUTTONUP, 0, 0);
        }
        r.ok().map_err(e)
    }
}

#[cfg(not(windows))]
pub fn drag_file(_path: &Path) -> Result<(), String> {
    Err("Windows only".into())
}

/// The mouse pointer, in pixels.
#[cfg(windows)]
pub fn cursor_px() -> Option<[i32; 2]> {
    use windows_sys::Win32::Foundation::POINT;
    use windows_sys::Win32::UI::WindowsAndMessaging::GetCursorPos;
    let mut p = POINT { x: 0, y: 0 };
    (unsafe { GetCursorPos(&mut p) } != 0).then_some([p.x, p.y])
}

#[cfg(not(windows))]
pub fn cursor_px() -> Option<[i32; 2]> {
    None
}

/// Show a file selected in Explorer.
#[cfg(windows)]
pub fn reveal(path: &Path) {
    use std::os::windows::process::CommandExt;
    let _ = std::process::Command::new("explorer").raw_arg(format!("/select,\"{}\"", path.display())).spawn();
}

#[cfg(not(windows))]
pub fn reveal(_path: &Path) {}

/// The user's desktop folder (also when OneDrive moved it).
#[cfg(windows)]
pub fn desktop_dir() -> Option<PathBuf> {
    use windows::Win32::System::Com::CoTaskMemFree;
    use windows::Win32::UI::Shell::{FOLDERID_Desktop, SHGetKnownFolderPath, KF_FLAG_DEFAULT};
    unsafe {
        let p = SHGetKnownFolderPath(&FOLDERID_Desktop, KF_FLAG_DEFAULT, None).ok()?;
        let s = p.to_string().ok();
        CoTaskMemFree(Some(p.0 as *const _));
        s.map(PathBuf::from)
    }
}

#[cfg(not(windows))]
pub fn desktop_dir() -> Option<PathBuf> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{pos2, vec2, Rect};

    #[test]
    fn the_shortcut_argument_is_recognised() {
        let a = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert!(wants_mixer(&a(&["Rigvane.exe", "--mixer"])));
        assert!(wants_mixer(&a(&[r"C:\x\Rigvane.exe", "--MIXER"])));
        assert!(!wants_mixer(&a(&["Rigvane.exe"])));
        assert!(!wants_mixer(&a(&["Rigvane.exe", "--demo", "card"])));
    }

    #[test]
    fn the_panel_opens_above_the_icon_and_stays_on_screen() {
        let area = Rect::from_min_max(pos2(0.0, 0.0), pos2(1920.0, 1040.0));
        let size = vec2(400.0, 300.0);
        // taskbar at the bottom: above the icon, centred on it
        let icon = Rect::from_min_size(pos2(1500.0, 1050.0), vec2(24.0, 24.0));
        let p = panel_pos(icon, size, area);
        assert_eq!(p, pos2(1312.0, 1040.0 - 300.0 - PANEL_GAP));
        // an icon in the far corner: kept inside the work area
        let icon = Rect::from_min_size(pos2(1890.0, 1050.0), vec2(24.0, 24.0));
        assert_eq!(panel_pos(icon, size, area).x, 1920.0 - 400.0 - PANEL_GAP);
        // taskbar at the top: below the icon
        let top = Rect::from_min_max(pos2(0.0, 40.0), pos2(1920.0, 1080.0));
        let icon = Rect::from_min_size(pos2(1500.0, 8.0), vec2(24.0, 24.0));
        assert_eq!(panel_pos(icon, size, top).y, 40.0 + PANEL_GAP);
    }

    #[test]
    fn the_panel_is_placed_in_the_pixels_of_the_monitor_it_opens_on() {
        // a 150% monitor right of a 100% one: everything there is in its own pixels
        let work = Rect::from_min_max(pos2(1920.0, 0.0), pos2(1920.0 + 2880.0, 1560.0));
        let icon = Rect::from_min_size(pos2(4200.0, 1575.0), vec2(36.0, 36.0));
        let (pos, size) = place(icon, vec2(400.0, 300.0), work, 1.5);
        assert_eq!(size, vec2(400.0, 300.0));
        // centred on the icon (4218 px), 8 points above the work area's bottom
        assert_eq!(pos, pos2(4218.0 - 300.0, 1560.0 - 450.0 - 12.0));
    }

    #[test]
    fn a_tall_panel_is_shortened_to_fit_a_small_screen() {
        // 1280x720 at 150%: 450 points of work area under a 40 px taskbar
        let work = Rect::from_min_max(pos2(0.0, 0.0), pos2(1280.0, 675.0));
        let icon = Rect::from_min_size(pos2(1100.0, 685.0), vec2(36.0, 36.0));
        let (pos, size) = place(icon, vec2(PANEL_W, panel_height(8)), work, 1.5);
        assert_eq!(size.y, 450.0 - 2.0 * PANEL_GAP);
        assert_eq!(pos.y, PANEL_GAP * 1.5);
    }

    #[test]
    fn only_our_speaker_is_shown_and_only_if_nobody_chose_yet() {
        let exe = Path::new(r"C:\Users\x\AppData\Local\Programs\Rigvane\Rigvane.exe");
        let tips = ["Volume mixer", "Μίκτης έντασης"];
        let entry = |path: &str, tip: &str, promoted: Option<u32>| IconEntry { path: path.into(), tip: tip.into(), promoted };
        let ours = r"C:\Users\x\AppData\Local\Programs\Rigvane\Rigvane.exe";
        assert!(should_promote(&entry(ours, "Volume mixer", None), exe, &tips));
        // in another language, and Windows' own path casing
        assert!(should_promote(&entry(&ours.to_lowercase(), "Μίκτης έντασης", None), exe, &tips));
        // Rigvane's main icon, another copy of Rigvane, another program
        assert!(!should_promote(&entry(ours, "Rigvane", None), exe, &tips));
        assert!(!should_promote(&entry(r"D:\Tools\Rigvane.exe", "Volume mixer", None), exe, &tips));
        assert!(!should_promote(&entry(r"C:\Program Files\EarTrumpet\EarTrumpet.exe", "Volume mixer", None), exe, &tips));
        // the user hid it (0) or it is shown already (1): leave it
        assert!(!should_promote(&entry(ours, "Volume mixer", Some(0)), exe, &tips));
        assert!(!should_promote(&entry(ours, "Volume mixer", Some(1)), exe, &tips));
    }

    #[test]
    fn the_speaker_icon_has_both_tray_sizes() {
        assert_eq!(volume_rgba(32).len(), 32 * 32 * 4);
        assert_eq!(volume_rgba(64).len(), 64 * 64 * 4);
    }

    #[test]
    fn the_shortcut_is_named_for_people() {
        assert_eq!(shortcut_path(std::path::Path::new(r"C:\d")), std::path::PathBuf::from(r"C:\d\Rigvane volume.lnk"));
    }

    #[cfg(windows)]
    #[test]
    fn a_shortcut_opens_rigvane_with_the_mixer_argument() {
        let dir = std::env::temp_dir().join(format!("rigvane-lnk-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let lnk = shortcut_path(&dir);
        let exe = std::env::current_exe().unwrap();
        create_shortcut(&lnk, &exe).unwrap();
        let (target, args) = read_shortcut(&lnk).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(std::path::PathBuf::from(target).file_name(), exe.file_name());
        assert_eq!(args, MIXER_ARG);
    }
}
