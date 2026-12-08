//! Explorer and Send to PC: the entry in its right-click menu, the files that
//! are selected in it, and a small menu to choose a PC.
//!
//! The entry is in the registry of this Windows user. It names a COM class
//! that the running Rigvane offers, so Explorer hands over the whole selection
//! at once; if Rigvane does not run, Windows starts it first.

use std::path::PathBuf;

/// A paired PC: its id and its name.
pub type Pc = (String, String);

/// What Windows adds to the command line when it starts Rigvane for the class.
pub const STARTED_BY_WINDOWS: &str = "-Embedding";

/// All entries start with this.
#[cfg(windows)]
const OURS: &str = "Rigvane.";

/// What is selected in Explorer.
#[derive(Debug, Clone, PartialEq)]
pub enum Selection {
    /// Nothing, or the window in front is not Explorer's.
    Nothing,
    Files(Vec<PathBuf>),
    /// Something without a path of its own, at least in part: in a zip file, on
    /// a phone, the Recycle Bin.
    NotFiles,
}

/// A window, and the control in it that had the keyboard.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Front {
    pub window: isize,
    pub focus: isize,
}

/// Makes a text fit for a menu: `&` would underline the next letter, and a text
/// that starts with `@` would name a file to read the text from.
fn menu_text(s: &str) -> String {
    s.trim_start_matches(['@', ' ']).replace('&', "&&")
}

/// The name of the entry for a PC. Windows sorts a submenu by these.
fn verb(ours: &str, n: usize, id: &str) -> String {
    format!("{ours}{n:02}.{id}")
}

/// The PC of an entry.
fn pc_of(verb: &str) -> &str {
    verb.rsplit('.').next().unwrap_or_default()
}

/// A value in the registry: the key below `shell`, the name and the text.
type Value = (String, &'static str, String);

/// `ours`: what their names start with; `one`: the text for the only PC, with
/// `{pc}`; `many`: the one above a submenu.
fn entries(ours: &str, pcs: &[Pc], one: &str, many: &str, exe: &str, class: &str) -> Vec<Value> {
    let mut v = Vec::new();
    let mut add = |key: &str, text: &str, top: bool| {
        v.push((key.to_string(), "MUIVerb", menu_text(text)));
        // any number of files
        v.push((key.to_string(), "MultiSelectModel", "Player".into()));
        if top {
            v.push((key.to_string(), "Icon", format!("\"{exe}\"")));
            // a double click never sends, also where a type of file has no
            // action of its own
            v.push((key.to_string(), "NeverDefault", String::new()));
        }
    };
    let command = |key: &str| (format!(r"{key}\command"), "DelegateExecute", class.to_string());
    match pcs {
        [] => {}
        [(id, name)] => {
            let key = verb(ours, 0, id);
            add(&key, &one.replace("{pc}", name), true);
            v.push(command(&key));
        }
        _ => {
            let top = format!("{ours}Send");
            add(&top, many, true);
            let keys: Vec<String> = pcs.iter().enumerate().map(|(n, (id, _))| format!(r"{top}\shell\{}", verb(ours, n, id))).collect();
            for (key, (_, name)) in keys.iter().zip(pcs) {
                add(key, name, false);
            }
            v.extend(keys.iter().map(|k| command(k)));
            // without it Windows hides the submenu for more than 100 files
            v.push(command(&top));
            // (the submenu is below this key)
            v.push((top, "SubCommands", String::new()));
        }
    }
    v
}

#[cfg(windows)]
pub use win::{choose, front, selected, serve, set_menu};

#[cfg(windows)]
mod win {
    use std::sync::{Arc, Mutex};

    use windows::core::{implement, IUnknown, Interface, Ref, Result, BOOL, GUID, PCWSTR};
    use windows::Win32::Foundation::{CLASS_E_NOAGGREGATION, E_NOTIMPL, POINT};
    use windows::Win32::System::Com::StructuredStorage::IPropertyBag;
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CoRegisterClassObject, CoTaskMemFree, CoUninitialize, IClassFactory, IClassFactory_Impl, IServiceProvider, CLSCTX_ALL, CLSCTX_LOCAL_SERVER, COINIT_APARTMENTTHREADED, COINIT_MULTITHREADED, REGCLS_MULTIPLEUSE,
    };
    use windows::Win32::System::Variant::VARIANT;
    use windows::Win32::UI::Shell::{
        IExecuteCommand, IExecuteCommand_Impl, IFolderView2, IInitializeCommand, IInitializeCommand_Impl, IObjectWithSelection, IObjectWithSelection_Impl, IShellBrowser, IShellItemArray, IShellWindows, IWebBrowserApp, SID_STopLevelBrowser, ShellWindows, SIGDN_FILESYSPATH, SVGIO_SELECTION, SWC_DESKTOP, SWFO_NEEDDISPATCH,
    };
    use winreg::enums::HKEY_CURRENT_USER;
    use winreg::RegKey;

    use super::*;

    const CLASS: GUID = GUID::from_u128(0x6f0c2c1e_93a4_4d0b_8a5d_2b7e41c9d753);
    const CLASSES: &str = r"Software\Classes";
    /// Files and folders.
    const SHELL: &str = r"AllFilesystemObjects\shell";

    fn braces(g: &GUID) -> String {
        format!("{{{g:?}}}")
    }

    // -------------------------------------------------------------- the entry

    /// Show the entry for these PCs; none: no entry.
    pub fn set_menu(pcs: &[Pc], one: &str, many: &str) {
        if let Ok(root) = RegKey::predef(HKEY_CURRENT_USER).create_subkey(CLASSES) {
            let _ = put(&root.0, OURS, &CLASS, pcs, one, many);
        }
    }

    pub(super) fn put(root: &RegKey, ours: &str, class: &GUID, pcs: &[Pc], one: &str, many: &str) -> std::io::Result<()> {
        let class = braces(class);
        if let Ok(shell) = root.open_subkey(SHELL) {
            let old: Vec<String> = shell.enum_keys().flatten().filter(|k| k.starts_with(ours)).collect();
            for k in old {
                root.delete_subkey_all(format!(r"{SHELL}\{k}"))?;
            }
        }
        let server = format!(r"CLSID\{class}");
        if pcs.is_empty() {
            return match root.delete_subkey_all(server) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
                _ => Ok(()),
            };
        }
        let exe = std::env::current_exe()?.display().to_string();
        root.create_subkey(format!(r"{server}\LocalServer32"))?.0.set_value("", &format!("\"{exe}\""))?;
        for (key, name, text) in entries(ours, pcs, one, many, &exe, &class) {
            root.create_subkey(format!(r"{SHELL}\{key}"))?.0.set_value(name, &text)?;
        }
        Ok(())
    }

    // -------------------------------------------------------------- the class behind it

    type Take = Arc<dyn Fn(String, Vec<PathBuf>) + Send + Sync>;

    /// Take what is sent from the menu, until the program ends: the id of the
    /// PC, and the files.
    pub fn serve(take: impl Fn(String, Vec<PathBuf>) + Send + Sync + 'static) {
        let take: Take = Arc::new(take);
        std::thread::spawn(move || {
            if offer(&CLASS, take).is_ok() {
                loop {
                    std::thread::park();
                }
            }
        });
    }

    /// The calling thread has to stay.
    pub(super) fn offer(class: &GUID, take: Take) -> Result<u32> {
        unsafe {
            CoInitializeEx(None, COINIT_MULTITHREADED).ok()?;
            let f: IClassFactory = Factory(take).into();
            CoRegisterClassObject(class, &f, CLSCTX_LOCAL_SERVER, REGCLS_MULTIPLEUSE)
        }
    }

    #[implement(IClassFactory)]
    pub(super) struct Factory(pub(super) Take);

    impl IClassFactory_Impl for Factory_Impl {
        fn CreateInstance(&self, outer: Ref<IUnknown>, iid: *const GUID, out: *mut *mut core::ffi::c_void) -> Result<()> {
            if !outer.is_null() {
                return Err(CLASS_E_NOAGGREGATION.into());
            }
            let o: IUnknown = Order { take: self.0.clone(), verb: Default::default(), files: Default::default() }.into();
            unsafe { o.query(iid, out).ok() }
        }
        fn LockServer(&self, _lock: BOOL) -> Result<()> {
            Ok(())
        }
    }

    /// One click in the menu.
    #[implement(IExecuteCommand, IInitializeCommand, IObjectWithSelection)]
    struct Order {
        take: Take,
        verb: Mutex<String>,
        files: Mutex<Vec<PathBuf>>,
    }

    impl IInitializeCommand_Impl for Order_Impl {
        fn Initialize(&self, verb: &PCWSTR, _bag: Ref<IPropertyBag>) -> Result<()> {
            if let (Ok(mut v), false) = (self.verb.lock(), verb.is_null()) {
                *v = unsafe { String::from_utf16_lossy(verb.as_wide()) };
            }
            Ok(())
        }
    }

    impl IObjectWithSelection_Impl for Order_Impl {
        fn SetSelection(&self, items: Ref<IShellItemArray>) -> Result<()> {
            if let (Ok(mut f), Some(items)) = (self.files.lock(), items.as_ref()) {
                *f = paths(items).0;
            }
            Ok(())
        }
        fn GetSelection(&self, _iid: *const GUID, _out: *mut *mut core::ffi::c_void) -> Result<()> {
            Err(E_NOTIMPL.into())
        }
    }

    impl IExecuteCommand_Impl for Order_Impl {
        fn SetKeyState(&self, _keys: u32) -> Result<()> {
            Ok(())
        }
        fn SetParameters(&self, _p: &PCWSTR) -> Result<()> {
            Ok(())
        }
        fn SetPosition(&self, _at: &POINT) -> Result<()> {
            Ok(())
        }
        fn SetShowWindow(&self, _show: i32) -> Result<()> {
            Ok(())
        }
        fn SetNoShowUI(&self, _no: BOOL) -> Result<()> {
            Ok(())
        }
        fn SetDirectory(&self, _dir: &PCWSTR) -> Result<()> {
            Ok(())
        }
        fn Execute(&self) -> Result<()> {
            let verb = self.verb.lock().map(|v| v.clone()).unwrap_or_default();
            let files = self.files.lock().map(|mut f| std::mem::take(&mut *f)).unwrap_or_default();
            (self.take)(pc_of(&verb).to_string(), files);
            Ok(())
        }
    }

    /// The files and folders among these items, and whether that is all of them.
    fn paths(items: &IShellItemArray) -> (Vec<PathBuf>, bool) {
        let path = |i| unsafe {
            let name = items.GetItemAt(i).ok()?.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
            let p = PathBuf::from(name.to_hstring().to_os_string());
            CoTaskMemFree(Some(name.0 as *const _));
            Some(p)
        };
        let n = unsafe { items.GetCount() }.unwrap_or(0);
        let found: Vec<PathBuf> = (0..n).filter_map(path).collect();
        let all = found.len() == n as usize;
        (found, all)
    }

    pub(super) fn selection(items: &IShellItemArray) -> Selection {
        match paths(items) {
            (files, true) if files.is_empty() => Selection::Nothing,
            (files, true) => Selection::Files(files),
            _ => Selection::NotFiles,
        }
    }

    // -------------------------------------------------------------- what is selected

    /// The window in front.
    pub fn front() -> Front {
        let window = unsafe { windows_sys::Win32::UI::WindowsAndMessaging::GetForegroundWindow() as isize };
        Front { window, focus: focus(window) }
    }

    fn class_of(w: isize) -> String {
        let mut b = [0u16; 64];
        let n = unsafe { windows_sys::Win32::UI::WindowsAndMessaging::GetClassNameW(w as _, b.as_mut_ptr(), b.len() as i32) };
        String::from_utf16_lossy(&b[..n.max(0) as usize])
    }

    /// The control in `window` that has the keyboard.
    fn focus(window: isize) -> isize {
        use windows_sys::Win32::UI::WindowsAndMessaging::{GetGUIThreadInfo, GetWindowThreadProcessId, GUITHREADINFO};
        unsafe {
            let mut i = GUITHREADINFO { cbSize: std::mem::size_of::<GUITHREADINFO>() as u32, ..std::mem::zeroed() };
            let thread = GetWindowThreadProcessId(window as _, std::ptr::null_mut());
            match GetGUIThreadInfo(thread, &mut i) {
                0 => 0,
                _ => i.hwndFocus as isize,
            }
        }
    }

    /// What is selected in the window, if it is one of Explorer's or the desktop
    /// and its list of files has the keyboard. Not while a name or an address is
    /// typed: then the user works with text.
    pub fn selected(at: Front) -> Selection {
        let Front { window, focus } = at;
        let desktop = match class_of(window).as_str() {
            "CabinetWClass" => false,
            "Progman" | "WorkerW" => true,
            _ => return Selection::Nothing,
        };
        if focus == 0 || class_of(focus) == "Edit" {
            return Selection::Nothing;
        }
        let in_list = |list: isize| list == focus || unsafe { windows_sys::Win32::UI::WindowsAndMessaging::IsChild(list as _, focus as _) != 0 };
        unsafe {
            let com = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            // (what cannot be read is not nothing: the clipboard would go instead)
            let found = look(window, desktop, in_list).unwrap_or(Selection::NotFiles);
            if com.is_ok() {
                CoUninitialize();
            }
            found
        }
    }

    /// `is_it`: whether this list of files is the right one. A window of Explorer
    /// has one for each of its tabs.
    pub(super) fn look(window: isize, desktop: bool, is_it: impl Fn(isize) -> bool) -> Result<Selection> {
        unsafe {
            let all: IShellWindows = CoCreateInstance(&ShellWindows, None, CLSCTX_ALL)?;
            let mut shown = Vec::new();
            if desktop {
                let mut h = 0;
                shown.push(all.FindWindowSW(&VARIANT::from(0i32), &VARIANT::default(), SWC_DESKTOP, &mut h, SWFO_NEEDDISPATCH)?);
            } else {
                for i in 0..all.Count()? {
                    // (one may be closing)
                    let Ok(w) = all.Item(&VARIANT::from(i)) else { continue };
                    if w.cast::<IWebBrowserApp>().and_then(|b| b.HWND()).is_ok_and(|h| h.0 as isize == window) {
                        shown.push(w);
                    }
                }
            }
            for w in shown {
                let Ok(view) = w.cast::<IServiceProvider>().and_then(|s| s.QueryService::<IShellBrowser>(&SID_STopLevelBrowser)).and_then(|b| b.QueryActiveShellView()) else { continue };
                if view.GetWindow().is_ok_and(|h| is_it(h.0 as isize)) {
                    let view = view.cast::<IFolderView2>()?;
                    return match view.ItemCount(SVGIO_SELECTION)? {
                        0 => Ok(Selection::Nothing),
                        _ => Ok(selection(&view.GetSelection(false)?)),
                    };
                }
            }
            Ok(Selection::Nothing)
        }
    }

    // -------------------------------------------------------------- choosing

    /// Bring a window of ours to the front.
    unsafe fn to_front(w: windows_sys::Win32::Foundation::HWND) {
        use windows_sys::Win32::UI::Input::KeyboardAndMouse::{SendInput, INPUT, INPUT_MOUSE};
        use windows_sys::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, SetForegroundWindow};
        unsafe {
            SetForegroundWindow(w);
            if GetForegroundWindow() != w {
                // Windows allows it to the program with the latest input: a mouse
                // that does not move
                let nothing = INPUT { r#type: INPUT_MOUSE, ..std::mem::zeroed() };
                SendInput(1, &nothing, std::mem::size_of::<INPUT>() as i32);
                SetForegroundWindow(w);
            }
        }
    }

    /// A menu at the mouse; the number of the chosen line. While one is open, a
    /// second call closes it.
    pub fn choose(title: &str, lines: &[String]) -> Option<usize> {
        use windows_sys::Win32::UI::WindowsAndMessaging::*;
        static OPEN: Mutex<Option<isize>> = Mutex::new(None);
        let open = || OPEN.lock().unwrap_or_else(|e| e.into_inner());
        let wide = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<u16>>();
        let none = std::ptr::null_mut();
        let got = unsafe {
            let mut slot = open();
            if let Some(w) = *slot {
                PostMessageW(w as _, WM_CANCELMODE, 0, 0);
                return None;
            }
            let owner = CreateWindowExW(WS_EX_TOOLWINDOW | WS_EX_TOPMOST, wide("STATIC").as_ptr(), wide("").as_ptr(), WS_POPUP, 0, 0, 0, 0, none, none, none, std::ptr::null());
            *slot = Some(owner as isize);
            drop(slot);
            let menu = CreatePopupMenu();
            AppendMenuW(menu, MF_STRING | MF_GRAYED, 0, wide(&menu_text(title)).as_ptr());
            AppendMenuW(menu, MF_SEPARATOR, 0, std::ptr::null());
            for (i, l) in lines.iter().enumerate() {
                // the first nine also by their number
                let key = if i < 9 { format!("&{}  ", i + 1) } else { String::new() };
                AppendMenuW(menu, MF_STRING, i + 1, wide(&(key + &menu_text(l))).as_ptr());
            }
            let mut at = windows_sys::Win32::Foundation::POINT::default();
            GetCursorPos(&mut at);
            // without it the menu would not close at a click elsewhere
            let before = GetForegroundWindow();
            to_front(owner);
            let got = TrackPopupMenuEx(menu, TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTBUTTON, at.x, at.y, owner, std::ptr::null());
            DestroyMenu(menu);
            *open() = None;
            if GetForegroundWindow() == owner {
                SetForegroundWindow(before);
            }
            DestroyWindow(owner);
            got
        };
        usize::try_from(got).ok()?.checked_sub(1)
    }
}

#[cfg(not(windows))]
pub fn set_menu(_pcs: &[Pc], _one: &str, _many: &str) {}

#[cfg(not(windows))]
pub fn serve(_take: impl Fn(String, Vec<PathBuf>) + Send + Sync + 'static) {}

#[cfg(not(windows))]
pub fn front() -> Front {
    Front { window: 0, focus: 0 }
}

#[cfg(not(windows))]
pub fn selected(_at: Front) -> Selection {
    Selection::Nothing
}

#[cfg(not(windows))]
pub fn choose(_title: &str, _lines: &[String]) -> Option<usize> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pcs(names: &[&str]) -> Vec<Pc> {
        names.iter().enumerate().map(|(i, n)| (format!("{i:016x}"), n.to_string())).collect()
    }

    fn texts(names: &[&str]) -> Vec<(String, String)> {
        entries("Rigvane.", &pcs(names), "Send to {pc}", "Send", r"C:\R.exe", "{C}").into_iter().filter(|v| v.1 == "MUIVerb").map(|v| (v.0, v.2)).collect()
    }

    #[test]
    fn one_pc_has_no_submenu() {
        assert_eq!(texts(&[]), []);
        assert_eq!(texts(&["LAPTOP"]), [("Rigvane.00.0000000000000000".into(), "Send to LAPTOP".into())]);
        let many = texts(&["LAPTOP", "ΓΡΑΦΕΙΟ"]);
        assert_eq!(many[0], ("Rigvane.Send".into(), "Send".into()));
        assert_eq!(many[2], (r"Rigvane.Send\shell\Rigvane.01.0000000000000001".into(), "ΓΡΑΦΕΙΟ".into()));
        assert_eq!((pc_of("Rigvane.01.0000000000000001"), pc_of("")), ("0000000000000001", ""));
    }

    #[test]
    fn a_double_click_never_sends() {
        for (names, top) in [(&["a"][..], "Rigvane.00.0000000000000000"), (&["a", "b"], "Rigvane.Send")] {
            let v = entries("Rigvane.", &pcs(names), "{pc}", "many", "r.exe", "{C}");
            assert!(v.contains(&(top.into(), "NeverDefault", String::new())), "{v:?}");
        }
    }

    /// The names come from other PCs.
    #[test]
    fn a_name_is_only_a_text() {
        assert_eq!(texts(&["a", r"@\\server\x.dll,-1"])[2].1, r"\\server\x.dll,-1");
        assert_eq!(texts(&["a", " @ @b"])[2].1, "b");
        assert_eq!(texts(&["Tom & Ann", "b"])[1].1, "Tom && Ann");
    }

    #[cfg(windows)]
    mod with_windows {
        use super::super::win::*;
        use super::*;
        use crate::share::Temp;
        use std::sync::mpsc::channel;
        use std::sync::Arc;
        use std::time::Duration;
        use windows::core::{Interface, GUID, HSTRING, PCSTR};
        use windows::Win32::System::Com::*;
        use windows::Win32::UI::Shell::Common::ITEMIDLIST;
        use windows::Win32::UI::Shell::*;
        use winreg::enums::HKEY_CURRENT_USER;
        use winreg::RegKey;

        #[test]
        fn the_entry_comes_changes_and_goes() {
            let path = format!(r"Software\Rigvane-test-{}", std::process::id());
            let hkcu = RegKey::predef(HKEY_CURRENT_USER);
            let root = hkcu.create_subkey(&path).unwrap().0;
            let class = GUID::from_u128(5);
            let keys = |at: &str| root.open_subkey(at).map(|k| k.enum_keys().flatten().collect::<Vec<_>>()).unwrap_or_default();
            let shell = r"AllFilesystemObjects\shell";
            root.create_subkey(format!(r"{shell}\Other program")).unwrap();
            put(&root, "Rigvane.", &class, &pcs(&["a", "b"]), "{pc}", "many").unwrap();
            assert_eq!(keys(shell), ["Other program", "Rigvane.Send"]);
            assert_eq!(keys(&format!(r"{shell}\Rigvane.Send\shell")).len(), 2);
            put(&root, "Rigvane.", &class, &pcs(&["a"]), "{pc}", "many").unwrap();
            assert_eq!(keys(shell), ["Other program", "Rigvane.00.0000000000000000"]);
            assert_eq!(keys("CLSID").len(), 1);
            for _ in 0..2 {
                put(&root, "Rigvane.", &class, &[], "", "").unwrap();
                assert_eq!((keys(shell), keys("CLSID").len()), (vec!["Other program".to_string()], 0));
            }
            hkcu.delete_subkey_all(path).unwrap();
        }

        /// What has no path must not count as nothing: the clipboard would go instead.
        #[test]
        fn what_is_in_a_zip_file_is_not_nothing() {
            let t = Temp::new("zip");
            // one empty file, "a.txt"
            let (name, zeros) = (b"a.txt", |n: usize| vec![0u8; n]);
            let local = [&b"PK\x03\x04\x14\0"[..], &zeros(20), &[5, 0, 0, 0], name].concat();
            let central = [&b"PK\x01\x02\x14\0\x14\0"[..], &zeros(20), &[5, 0], &zeros(16), name].concat();
            let end = [&b"PK\x05\x06"[..], &zeros(4), &[1, 0, 1, 0], &(central.len() as u32).to_le_bytes(), &(local.len() as u32).to_le_bytes(), &zeros(2)].concat();
            // (Windows answers with long names, and the folder may have a short one: RUNNER~1)
            let dir = PathBuf::from(std::fs::canonicalize(&t.0).unwrap().to_str().unwrap().trim_start_matches(r"\\?\"));
            let (zip, plain) = (dir.join("z.zip"), dir.join("plain.txt"));
            std::fs::write(&zip, [local, central, end].concat()).unwrap();
            std::fs::write(&plain, "x").unwrap();
            let of = |paths: &[PathBuf]| unsafe {
                let ids: Vec<*const ITEMIDLIST> = paths
                    .iter()
                    .map(|p| {
                        let mut id = std::ptr::null_mut();
                        SHParseDisplayName(&HSTRING::from(p.as_os_str()), None, &mut id, 0, None).unwrap();
                        id as *const _
                    })
                    .collect();
                let got = selection(&SHCreateShellItemArrayFromIDLists(&ids).unwrap());
                ids.iter().for_each(|i| ILFree(Some(*i)));
                got
            };
            unsafe {
                let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            }
            assert_eq!(of(&[plain.clone(), zip.clone()]), Selection::Files(vec![plain.clone(), zip.clone()]));
            assert_eq!(of(&[zip.join("a.txt")]), Selection::NotFiles);
            assert_eq!(of(&[plain, zip.join("a.txt")]), Selection::NotFiles);
        }

        /// Windows' own menu for these files, with the entries of a class of the
        /// test's: what the user would click.
        #[test]
        #[ignore = "adds entries to Explorer's right-click menu for a moment"]
        fn a_click_in_windows_menu_hands_over_all_files() {
            // the one who clicks is another process, as Explorer is
            if let Ok(order) = std::env::var("RIGVANE_TEST_CLICK") {
                let (dir, rest) = order.split_once('|').unwrap();
                let (item, names) = rest.split_once('|').unwrap();
                let files: Vec<PathBuf> = std::fs::read_dir(dir).unwrap().map(|e| e.unwrap().path()).collect();
                return unsafe { click(&files, &names.split('|').collect::<Vec<_>>(), item.parse().unwrap()) };
            }
            let t = Temp::new("menu");
            // (Windows hides some entries for more than 15 files, or 100)
            let files: Vec<PathBuf> = (0..300).map(|i| t.0.join(format!("αρχείο {i:03}.txt"))).collect();
            files.iter().for_each(|f| std::fs::write(f, "x").unwrap());
            std::fs::create_dir(t.0.join("folder")).unwrap();
            let files: Vec<PathBuf> = [t.0.join("folder")].into_iter().chain(files).collect();
            let class = GUID::from_u128(0x0d8ad6b4_7a1e_4b0e_9f53_000000000000 + std::process::id() as u128);
            let (tx, rx) = channel();
            let tx = std::sync::Mutex::new(tx);
            std::thread::spawn(move || {
                offer(&class, Arc::new(move |pc, files| tx.lock().unwrap().send((pc, files)).unwrap())).unwrap();
                std::thread::park();
            });
            let classes = RegKey::predef(HKEY_CURRENT_USER).create_subkey(r"Software\Classes").unwrap().0;
            for (names, item) in [(&["PC one", "PC two", "PC three"][..], 2), (&["PC one"], 0)] {
                put(&classes, "RigvaneTest.", &class, &pcs(names), "Rigvane test {pc}", "Rigvane test").unwrap();
                let me = std::env::current_exe().unwrap();
                let order = format!("{}|{item}|{}", t.0.display(), names.join("|"));
                let click = std::process::Command::new(me).args(["a_click_in_windows_menu", "--ignored"]).env("RIGVANE_TEST_CLICK", order).output();
                let got = rx.recv_timeout(Duration::from_secs(5));
                put(&classes, "RigvaneTest.", &class, &[], "", "").unwrap();
                let click = click.unwrap();
                assert!(click.status.success(), "{}", String::from_utf8_lossy(&click.stdout));
                let (pc, mut got) = got.expect("nothing arrived");
                got.sort();
                assert_eq!(pc, format!("{item:016x}"));
                assert!(got == files, "{} of {}", got.len(), files.len());
            }
        }

        /// Find the entry in the menu for these files, and choose it.
        unsafe fn click(files: &[PathBuf], names: &[&str], item: usize) {
            use windows::Win32::UI::WindowsAndMessaging::*;
            unsafe {
                let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
                let ids: Vec<*const ITEMIDLIST> = files.iter().map(|f| ILCreateFromPathW(&HSTRING::from(f.as_os_str())) as *const _).collect();
                let items: IShellItemArray = SHCreateShellItemArrayFromIDLists(&ids).unwrap();
                let cm: IContextMenu = items.BindToHandler(None, &BHID_SFUIObject).unwrap();
                let menu = CreatePopupMenu().unwrap();
                cm.QueryContextMenu(menu, 0, 1, 0x7fff, CMF_NORMAL).ok().unwrap();
                let default = GetMenuDefaultItem(menu, 1, GMDI_USEDISABLED) as i32;
                let text = |m: HMENU, i: i32| {
                    let mut b = [0u16; 256];
                    let n = GetMenuStringW(m, i as u32, Some(&mut b), MF_BYPOSITION);
                    String::from_utf16_lossy(&b[..n as usize])
                };
                let find = |m: HMENU, what: &str| {
                    let all: Vec<String> = (0..GetMenuItemCount(Some(m))).map(|i| text(m, i)).collect();
                    all.iter().position(|x| x == what).unwrap_or_else(|| panic!("no {what:?} in {all:?}")) as i32
                };
                assert!(default < 0 || !text(menu, default).starts_with("Rigvane"), "a double click would send");
                let id = if let [one] = names {
                    GetMenuItemID(menu, find(menu, &format!("Rigvane test {one}")))
                } else {
                    let sub = GetSubMenu(menu, find(menu, "Rigvane test"));
                    // (it is filled when it opens)
                    if let Ok(cm2) = cm.cast::<IContextMenu2>() {
                        let _ = cm2.HandleMenuMsg(WM_INITMENUPOPUP, windows::Win32::Foundation::WPARAM(sub.0 as usize), windows::Win32::Foundation::LPARAM(0));
                    }
                    let all: Vec<String> = (0..GetMenuItemCount(Some(sub))).map(|i| text(sub, i)).collect();
                    assert_eq!(all, names);
                    GetMenuItemID(sub, item as i32)
                };
                let info = CMINVOKECOMMANDINFO { cbSize: std::mem::size_of::<CMINVOKECOMMANDINFO>() as u32, lpVerb: PCSTR((id - 1) as usize as *const u8), nShow: 1, ..Default::default() };
                cm.InvokeCommand(&info).unwrap();
                // the call may need this thread's messages
                let until = std::time::Instant::now() + Duration::from_secs(3);
                while std::time::Instant::now() < until {
                    let mut m = MSG::default();
                    while PeekMessageW(&mut m, None, 0, 0, PM_REMOVE).as_bool() {
                        DispatchMessageW(&m);
                    }
                    std::thread::sleep(Duration::from_millis(10));
                }
                let _ = DestroyMenu(menu);
                ids.iter().for_each(|i| ILFree(Some(*i)));
            }
        }

        /// cargo test -p rigvane what_is_selected -- --ignored --no-capture
        #[test]
        #[ignore = "opens a window of Explorer for a moment"]
        fn what_is_selected_in_explorer() {
            use windows::Win32::Foundation::{LPARAM, WPARAM};
            use windows::Win32::UI::WindowsAndMessaging::{FindWindowW, PostMessageW, WM_CLOSE};
            let t = Temp::new("selected");
            let file = t.0.join("επιλεγμένο.txt");
            std::fs::write(&file, "x").unwrap();
            std::fs::write(t.0.join("other.txt"), "x").unwrap();
            // nothing in a window that is not Explorer's
            assert_eq!(selected(Front { window: 0, focus: 0 }), Selection::Nothing);
            std::process::Command::new("explorer.exe").arg(format!("/select,{}", file.display())).status().unwrap();
            let start = std::time::Instant::now();
            let (mut in_front, mut got) = (false, Selection::Nothing);
            let mut window = None;
            while start.elapsed() < Duration::from_secs(8) && got == Selection::Nothing {
                std::thread::sleep(Duration::from_millis(200));
                let w = front();
                unsafe {
                    let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
                    window = FindWindowW(windows::core::w!("CabinetWClass"), None).ok();
                }
                in_front = window.is_some_and(|x| x.0 as isize == w.window);
                got = selected(w);
            }
            let seen = window.and_then(|w| look(w.0 as isize, false, |_| true).ok());
            if let Some(w) = window {
                let _ = unsafe { PostMessageW(Some(w), WM_CLOSE, WPARAM(0), LPARAM(0)) };
            }
            println!("in front: {in_front}, without the keyboard: {seen:?}");
            assert_eq!(got, Selection::Files(vec![file]));
        }
    }
}
