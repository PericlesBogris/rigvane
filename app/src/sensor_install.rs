//! Installs, updates and removes VitalPane Sensor. The work that needs
//! administrator rights runs in a second, elevated copy of VitalPane.exe
//! (`--install-sensor` / `--uninstall-sensor`), started through UAC.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use vitalpane_proto::{Reading, Status, STALE_AFTER};

/// VitalPaneSensor.exe, embedded by build.rs (empty in builds made without build.ps1).
pub const SENSOR_EXE: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/sensor.bin"));
/// The signed AMDFamily17 PawnIO module.
pub const MODULE_BIN: &[u8] = include_bytes!("../../third_party/PawnIO/AMDFamily17.bin");

const SENSOR_FILE: &str = "VitalPaneSensor.exe";
const MODULE_FILE: &str = "AMDFamily17.bin";
const ERROR_CANCELLED: u32 = 1223;

/// Result of the last install / uninstall request.
#[derive(Clone, Debug, Default)]
pub enum SensorOp {
    #[default]
    Idle,
    Working,
    Done,
    Cancelled,
    Failed(String),
}

/// What the settings page shows about the sensor.
#[derive(Clone, Debug)]
pub enum SensorView {
    NotBundled,
    /// `installed`: the service is still registered and can be removed.
    NoPawnio { installed: bool },
    NotInstalled,
    NotResponding,
    Running { version: String, needs_update: bool },
    Error(String),
}

/// `launch`: Ok(exit code of the elevated copy) or Err(Win32 error starting it).
pub fn op_outcome(launch: Result<u32, u32>) -> SensorOp {
    match launch {
        Ok(0) => SensorOp::Done,
        Ok(4) => SensorOp::Failed("Αυτό το build δεν περιέχει τον αισθητήρα.".into()),
        Ok(5) => SensorOp::Failed("Ο αισθητήρας δεν βρίσκεται στον φάκελο εγκατάστασης.".into()),
        Ok(2) => SensorOp::Failed("Δεν ήταν δυνατή η αντιγραφή των αρχείων.".into()),
        Ok(3) => SensorOp::Failed("Η υπηρεσία αφαιρέθηκε, αλλά δεν σβήστηκαν τα αρχεία της στο Program Files\\VitalPane.".into()),
        Ok(n) => SensorOp::Failed(format!("Αποτυχία (κωδικός {n}).")),
        Err(ERROR_CANCELLED) => SensorOp::Cancelled,
        Err(e) => SensorOp::Failed(format!("Δεν ξεκίνησε (σφάλμα {e}).")),
    }
}

pub fn sensor_view(bundled: bool, pawnio: bool, installed: bool, latest: Option<(&Reading, Duration)>, app_version: &str) -> SensorView {
    if !bundled {
        return SensorView::NotBundled;
    }
    if !pawnio {
        return SensorView::NoPawnio { installed };
    }
    if !installed {
        return SensorView::NotInstalled;
    }
    let Some((r, age)) = latest.filter(|(_, age)| *age < STALE_AFTER) else {
        return SensorView::NotResponding;
    };
    let _ = age;
    match r.status {
        Status::Ok => SensorView::Running { version: r.version.clone(), needs_update: r.version != app_version },
        Status::Unsupported => SensorView::Error("Ο επεξεργαστής δεν υποστηρίζεται (μόνο AMD Ryzen).".into()),
        Status::NoPawnio => SensorView::NoPawnio { installed: true },
        Status::Error => SensorView::Error(if r.detail.is_empty() { "Σφάλμα ανάγνωσης.".into() } else { r.detail.clone() }),
    }
}

/// Registry facts, re-read at most every few seconds.
#[derive(Default)]
pub struct Probe {
    pub installed: bool,
    pub pawnio: bool,
    at: Option<Instant>,
}

impl Probe {
    pub fn refresh_if_due(&mut self) {
        if self.at.is_some_and(|t| t.elapsed() < Duration::from_secs(3)) {
            return;
        }
        self.at = Some(Instant::now());
        use winreg::enums::HKEY_LOCAL_MACHINE;
        let hklm = winreg::RegKey::predef(HKEY_LOCAL_MACHINE);
        self.installed = hklm.open_subkey(r"SYSTEM\CurrentControlSet\Services\VitalPaneSensor").is_ok();
        self.pawnio = hklm.open_subkey(r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\PawnIO").is_ok();
    }
    /// Re-read on the next call (after an install or uninstall).
    pub fn invalidate(&mut self) {
        self.at = None;
    }
}

/// `C:\Program Files\VitalPane`, from Windows rather than the environment.
fn install_dir() -> Option<PathBuf> {
    vitalpane_proto::program_files_dir().map(|p| p.join("VitalPane"))
}

/// Run the sensor with one argument, without a console window; its exit code.
fn run_sensor(exe: &Path, arg: &str) -> i32 {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    std::process::Command::new(exe)
        .arg(arg)
        .creation_flags(CREATE_NO_WINDOW)
        .status()
        .ok()
        .and_then(|s| s.code())
        .unwrap_or(1)
}

/// Write via a temporary file and rename, retrying while the old file is in use.
fn write_replace(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let tmp = path.with_extension("new");
    std::fs::write(&tmp, bytes)?;
    let mut last = Ok(());
    for _ in 0..10 {
        last = std::fs::rename(&tmp, path);
        if last.is_ok() {
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(300));
    }
    let _ = std::fs::remove_file(&tmp);
    last
}

fn install_elevated() -> i32 {
    if SENSOR_EXE.is_empty() {
        return 4;
    }
    let Some(dir) = install_dir() else { return 2 };
    let sensor = dir.join(SENSOR_FILE);
    if std::fs::create_dir_all(&dir).is_err() {
        return 2;
    }
    if sensor.exists() {
        run_sensor(&sensor, "--stop");
    }
    if write_replace(&sensor, SENSOR_EXE).is_err() || write_replace(&dir.join(MODULE_FILE), MODULE_BIN).is_err() {
        return 2;
    }
    run_sensor(&sensor, "--install")
}

/// Delete only the files VitalPane put in `dir`, then `dir` itself if it is
/// left empty. Anything else in the folder stays.
fn remove_install_files(dir: &Path) -> std::io::Result<()> {
    if !dir.exists() {
        return Ok(());
    }
    let ours = [SENSOR_FILE, MODULE_FILE, "VitalPaneSensor.new", "AMDFamily17.new"];
    for name in ours {
        let p = dir.join(name);
        if p.exists() {
            std::fs::remove_file(&p)?;
        }
    }
    if std::fs::read_dir(dir)?.next().is_none() {
        std::fs::remove_dir(dir)?;
    }
    Ok(())
}

/// Remove the service without its exe (deleted by hand): `sc.exe delete`.
fn delete_service_without_exe() -> i32 {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let sc = std::env::var_os("SystemRoot").map(PathBuf::from).unwrap_or_else(|| PathBuf::from(r"C:\Windows")).join(r"System32\sc.exe");
    let run = |args: &[&str]| std::process::Command::new(&sc).args(args).creation_flags(CREATE_NO_WINDOW).status().ok().and_then(|s| s.code());
    let _ = run(&["stop", "VitalPaneSensor"]);
    match run(&["delete", "VitalPaneSensor"]) {
        // 1060: the service does not exist, which is the goal.
        Some(0) | Some(1060) => 0,
        Some(n) => n,
        None => 1,
    }
}

fn uninstall_elevated() -> i32 {
    let Some(dir) = install_dir() else { return 2 };
    let sensor = dir.join(SENSOR_FILE);
    let code = if sensor.exists() { run_sensor(&sensor, "--uninstall") } else { delete_service_without_exe() };
    if code != 0 {
        return code;
    }
    // The service process may need a moment to exit and release its exe.
    for _ in 0..10 {
        if remove_install_files(&dir).is_ok() {
            return 0;
        }
        std::thread::sleep(Duration::from_millis(300));
    }
    3
}

/// The elevated modes. Must run before anything else in `main`.
pub fn run_elevated_mode(args: &[String]) -> Option<i32> {
    if args.iter().any(|a| a == "--install-sensor") {
        return Some(install_elevated());
    }
    if args.iter().any(|a| a == "--uninstall-sensor") {
        return Some(uninstall_elevated());
    }
    None
}

/// Start this exe elevated with `arg` (UAC) and report the outcome into `op`.
pub fn launch_elevated(arg: &'static str, op: Arc<Mutex<SensorOp>>) {
    *op.lock().unwrap() = SensorOp::Working;
    std::thread::spawn(move || {
        let result = run_as_admin(arg);
        *op.lock().unwrap() = op_outcome(result);
    });
}

fn run_as_admin(arg: &str) -> Result<u32, u32> {
    use windows_sys::Win32::Foundation::{CloseHandle, GetLastError};
    use windows_sys::Win32::System::Threading::{GetExitCodeProcess, WaitForSingleObject, INFINITE};
    use windows_sys::Win32::UI::Shell::{ShellExecuteExW, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW};
    use windows_sys::Win32::UI::WindowsAndMessaging::SW_HIDE;
    let w = |s: &str| s.encode_utf16().chain(std::iter::once(0)).collect::<Vec<u16>>();
    let exe = std::env::current_exe().map_err(|_| 2u32)?;
    let (verb, file, params) = (w("runas"), w(&exe.to_string_lossy()), w(arg));
    unsafe {
        let mut info: SHELLEXECUTEINFOW = std::mem::zeroed();
        info.cbSize = std::mem::size_of::<SHELLEXECUTEINFOW>() as u32;
        info.fMask = SEE_MASK_NOCLOSEPROCESS;
        info.lpVerb = verb.as_ptr();
        info.lpFile = file.as_ptr();
        info.lpParameters = params.as_ptr();
        info.nShow = SW_HIDE;
        if ShellExecuteExW(&mut info) == 0 {
            return Err(GetLastError());
        }
        if info.hProcess.is_null() {
            return Err(0);
        }
        WaitForSingleObject(info.hProcess, INFINITE);
        let mut code = 1u32;
        GetExitCodeProcess(info.hProcess, &mut code);
        CloseHandle(info.hProcess);
        Ok(code)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use vitalpane_proto::Status;

    #[test]
    fn op_outcome_ok() {
        assert!(matches!(op_outcome(Ok(0)), SensorOp::Done));
    }
    #[test]
    fn op_outcome_cancelled() {
        assert!(matches!(op_outcome(Err(1223)), SensorOp::Cancelled));
    }
    #[test]
    fn op_outcome_exit_code() {
        assert!(matches!(op_outcome(Ok(5)), SensorOp::Failed(_)));
    }
    fn temp_dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("vitalpane-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        for f in ["VitalPaneSensor.exe", "AMDFamily17.bin", "VitalPaneSensor.new"] {
            std::fs::write(d.join(f), b"x").unwrap();
        }
        d
    }
    #[test]
    fn remove_keeps_foreign_files() {
        let d = temp_dir("keep");
        std::fs::write(d.join("notes.txt"), b"user").unwrap();
        remove_install_files(&d).unwrap();
        assert!(d.join("notes.txt").exists());
        assert!(!d.join("VitalPaneSensor.exe").exists());
        assert!(!d.join("AMDFamily17.bin").exists());
        assert!(!d.join("VitalPaneSensor.new").exists());
        std::fs::remove_dir_all(&d).unwrap();
    }
    #[test]
    fn remove_deletes_empty_folder() {
        let d = temp_dir("empty");
        remove_install_files(&d).unwrap();
        assert!(!d.exists());
    }
    #[test]
    fn remove_missing_folder_is_ok() {
        let d = std::env::temp_dir().join("vitalpane-missing-folder-test");
        assert!(remove_install_files(&d).is_ok());
    }
    #[test]
    fn view_order() {
        let ok = Reading { version: "1.0.0".into(), status: Status::Ok, cpu_c: Some(50.0), detail: String::new() };
        let old = Reading { version: "0.9.0".into(), ..ok.clone() };
        let d = Duration::from_secs(1);
        assert!(matches!(sensor_view(false, true, false, None, "1.0.0"), SensorView::NotBundled));
        assert!(matches!(sensor_view(true, false, false, None, "1.0.0"), SensorView::NoPawnio { installed: false }));
        assert!(matches!(sensor_view(true, false, true, None, "1.0.0"), SensorView::NoPawnio { installed: true }));
        assert!(matches!(sensor_view(true, true, false, None, "1.0.0"), SensorView::NotInstalled));
        assert!(matches!(sensor_view(true, true, true, None, "1.0.0"), SensorView::NotResponding));
        assert!(matches!(sensor_view(true, true, true, Some((&ok, Duration::from_secs(11))), "1.0.0"), SensorView::NotResponding));
        assert!(matches!(sensor_view(true, true, true, Some((&ok, d)), "1.0.0"), SensorView::Running { needs_update: false, .. }));
        assert!(matches!(sensor_view(true, true, true, Some((&old, d)), "1.0.0"), SensorView::Running { needs_update: true, .. }));
    }
}
