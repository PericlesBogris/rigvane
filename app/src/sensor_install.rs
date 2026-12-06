//! Installs, updates and removes Rigvane Sensor. The embedded sensor is
//! written to a fresh temporary folder and started from there through UAC with
//! `--self-install` / `--self-uninstall`. The sensor loads only Windows' own
//! DLLs, so nothing planted next to Rigvane.exe (say, in Downloads) gets
//! loaded with administrator rights.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use rigvane_proto::{Reading, Status, STALE_AFTER};

use crate::i18n::t;

/// RigvaneSensor.exe, embedded by build.rs (empty in builds made without build.ps1).
pub const SENSOR_EXE: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/sensor.bin"));

const ERROR_CANCELLED: u32 = 1223;

/// Result of the last install / uninstall request.
#[derive(Clone, Debug, Default)]
pub enum SensorOp {
    #[default]
    Idle,
    /// Fetching the PawnIO installer, before the UAC prompt.
    Downloading,
    Working,
    Done,
    /// Installed; the PawnIO driver works after Windows restarts.
    Restart,
    Cancelled,
    Failed(String),
}

/// What the settings page shows about the sensor. `installed`: the service is
/// still registered and can be removed.
#[derive(Clone, Debug)]
pub enum SensorView {
    NotBundled,
    Unsupported { installed: bool },
    NoPawnio { installed: bool },
    NotInstalled,
    NotResponding,
    Running { version: String, needs_update: bool },
    Error(String),
}

/// `launch`: Ok(exit code of the elevated sensor) or Err(Win32 error starting it).
pub fn op_outcome(launch: Result<u32, u32>) -> SensorOp {
    match launch {
        Ok(0) => SensorOp::Done,
        Ok(4) => SensorOp::Failed(t("This build does not contain the sensor.", "Αυτό το build δεν περιέχει τον αισθητήρα.").into()),
        Ok(5) => SensorOp::Failed(t("The sensor is not in its install folder.", "Ο αισθητήρας δεν βρίσκεται στον φάκελο εγκατάστασης.").into()),
        Ok(2) => SensorOp::Failed(t("Could not copy the files.", "Δεν ήταν δυνατή η αντιγραφή των αρχείων.").into()),
        Ok(6) => SensorOp::Failed(t("The sensor file was changed before it could be installed.", "Το αρχείο του αισθητήρα άλλαξε πριν εγκατασταθεί.").into()),
        Ok(9) => SensorOp::Restart,
        Ok(7) => SensorOp::Failed(t("The PawnIO installer did not pass the checks, so it was not run.", "Ο installer του PawnIO δεν πέρασε τους ελέγχους και δεν εκτελέστηκε.").into()),
        Ok(8) => SensorOp::Failed(t("PawnIO could not be installed. You can install it yourself from pawnio.eu.", "Το PawnIO δεν εγκαταστάθηκε. Μπορείς να το εγκαταστήσεις μόνος σου από το pawnio.eu.").into()),
        Ok(3) => SensorOp::Failed(
            t(
                "The service was removed, but its files in Program Files\\Rigvane were not deleted.",
                "Η υπηρεσία αφαιρέθηκε, αλλά δεν σβήστηκαν τα αρχεία της στο Program Files\\Rigvane.",
            )
            .into(),
        ),
        Ok(n) => SensorOp::Failed(t("Failed (code {n}).", "Αποτυχία (κωδικός {n}).").replace("{n}", &n.to_string())),
        Err(ERROR_CANCELLED) => SensorOp::Cancelled,
        Err(e) => SensorOp::Failed(t("Did not start (error {n}).", "Δεν ξεκίνησε (σφάλμα {n}).").replace("{n}", &e.to_string())),
    }
}

pub fn sensor_view(
    bundled: bool,
    supported: bool,
    pawnio: bool,
    installed: bool,
    latest: Option<(&Reading, Duration)>,
    app_version: &str,
) -> SensorView {
    if !bundled {
        return SensorView::NotBundled;
    }
    if !supported {
        return SensorView::Unsupported { installed };
    }
    if !pawnio {
        return SensorView::NoPawnio { installed };
    }
    if !installed {
        return SensorView::NotInstalled;
    }
    let Some((r, _)) = latest.filter(|(_, age)| *age < STALE_AFTER) else {
        return SensorView::NotResponding;
    };
    match r.status {
        Status::Ok => SensorView::Running { version: r.version.clone(), needs_update: r.version != app_version },
        Status::Unsupported => SensorView::Unsupported { installed: true },
        Status::NoPawnio => SensorView::NoPawnio { installed: true },
        Status::Error => SensorView::Error(error_text(r.code, &r.detail, crate::i18n::lang())),
    }
}

/// A sensor error in the app's language. The sensor sends a code for the
/// words and an English `detail`; the detail is kept where it holds facts
/// (an OS error, a value). An older sensor sends only the English text.
fn error_text(code: Option<rigvane_proto::ErrorCode>, detail: &str, lang: crate::i18n::Lang) -> String {
    use rigvane_proto::ErrorCode as E;
    let tr = |en, el| crate::i18n::pick(lang, en, el);
    let (text, with_detail) = match code {
        Some(E::PawnioMissing) => (tr("PawnIO is not installed.", "Το PawnIO δεν είναι εγκατεστημένο."), false),
        Some(E::ModuleUnreadable) => (tr("The PawnIO module could not be read", "Το module του PawnIO δεν διαβάστηκε"), true),
        Some(E::PawnioUnusable) => (tr("PawnIO could not be opened", "Το PawnIO δεν άνοιξε"), true),
        Some(E::CpuUnsupported) => (tr("This CPU is not supported.", "Αυτή η CPU δεν υποστηρίζεται."), false),
        Some(E::PciLock) => (tr("The shared PCI bus lock could not be opened.", "Το κοινό κλείδωμα του διαύλου PCI δεν άνοιξε."), false),
        Some(E::BusBusy) => (tr("The PCI bus is held by another program.", "Άλλο πρόγραμμα κρατά το δίαυλο PCI."), false),
        Some(E::ReadFailed) => (tr("Reading the sensor failed", "Η ανάγνωση του αισθητήρα απέτυχε"), true),
        Some(E::NoValidTemperature) => (tr("The CPU reports no valid temperature.", "Η CPU δεν δίνει έγκυρη θερμοκρασία."), false),
        Some(E::OutOfRange) => (tr("The CPU gave an impossible value", "Η CPU έδωσε αδύνατη τιμή"), true),
        None if detail.is_empty() => (tr("Read error.", "Σφάλμα ανάγνωσης."), false),
        None => return detail.to_string(),
    };
    if with_detail && !detail.is_empty() {
        format!("{text} ({detail})")
    } else {
        text.to_string()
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
        self.installed = any_service_installed(|name| hklm.open_subkey(format!(r"SYSTEM\CurrentControlSet\Services\{name}")).is_ok());
        let location = hklm
            .open_subkey(r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\PawnIO")
            .and_then(|k| k.get_value::<String, _>("InstallLocation"))
            .ok();
        // Same test as the sensor: the library must really be there.
        self.pawnio = pawnio_lib(location.as_deref(), rigvane_proto::program_files_dir().as_deref()).is_some_and(|p| p.is_file());
    }
    /// Re-read on the next call (after an install or uninstall).
    pub fn invalidate(&mut self) {
        self.at = None;
    }
}

/// The sensor's service, or the one of the old VitalPane Sensor: Settings then
/// shows it as an old version to update, and updating removes it.
pub fn any_service_installed(exists: impl Fn(&str) -> bool) -> bool {
    ["RigvaneSensor", "VitalPaneSensor"].into_iter().any(exists)
}

/// Where PawnIOLib.dll should be: in the folder PawnIO registered, else in
/// Program Files\PawnIO.
pub fn pawnio_lib(install_location: Option<&str>, program_files: Option<&Path>) -> Option<PathBuf> {
    let dir = install_location.filter(|s| !s.trim().is_empty()).map(PathBuf::from).or_else(|| program_files.map(|p| p.join("PawnIO")))?;
    Some(dir.join("PawnIOLib.dll"))
}

/// A new, empty folder under %TEMP% for the sensor exe (and the PawnIO installer, when needed).
fn stage_sensor() -> std::io::Result<(PathBuf, PathBuf)> {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
    let dir = std::env::temp_dir().join(format!("Rigvane-{}-{nanos}", std::process::id()));
    std::fs::create_dir(&dir)?; // fails if it exists: never reuse a folder
    let exe = dir.join("RigvaneSensor.exe");
    if let Err(e) = std::fs::write(&exe, SENSOR_EXE) {
        let _ = std::fs::remove_dir_all(&dir);
        return Err(e);
    }
    Ok((dir, exe))
}

/// Arguments for the elevated sensor. `--self-install` carries the hash of the
/// embedded exe, which the sensor checks against its own bytes, and
/// `--pawnio-setup` when the PawnIO installer was staged next to it.
fn elevated_args(arg: &str, exe: &[u8], with_pawnio: bool) -> String {
    if arg == "--self-install" {
        format!("{arg} {}{}", rigvane_proto::sha256_hex(exe), if with_pawnio { " --pawnio-setup" } else { "" })
    } else {
        arg.to_string()
    }
}

/// True for exactly the PawnIO installer release this build was made for.
pub fn pawnio_bytes_ok(bytes: &[u8]) -> bool {
    use rigvane_proto::pawnio_setup as p;
    bytes.len() as u64 == p::SIZE && rigvane_proto::sha256_hex(bytes) == p::SHA256
}

/// Download the official PawnIO installer into the staging folder. The
/// elevated sensor checks it again (hash and digital signature) before running it.
fn download_pawnio(dir: &Path) -> Result<(), SensorOp> {
    use rigvane_proto::pawnio_setup as p;
    let offline = || SensorOp::Failed(t("Could not download PawnIO. Check your connection, or install it from pawnio.eu.", "Δεν ήταν δυνατή η λήψη του PawnIO. Έλεγξε τη σύνδεσή σου ή εγκατάστησέ το από το pawnio.eu.").into());
    let mut resp = crate::update::agent().get(p::URL).call().map_err(|_| offline())?;
    if resp.status() != 200 {
        return Err(offline());
    }
    let bytes = resp.body_mut().with_config().limit(p::SIZE + 1).read_to_vec().map_err(|_| offline())?;
    if !pawnio_bytes_ok(&bytes) {
        return Err(SensorOp::Failed(t("The downloaded PawnIO installer is not the expected file, so it was not run.", "Ο installer του PawnIO που κατέβηκε δεν είναι το αναμενόμενο αρχείο και δεν εκτελέστηκε.").into()));
    }
    std::fs::write(dir.join(p::FILE), bytes).map_err(|_| op_outcome(Ok(2)))
}

/// Start the embedded sensor elevated with `arg` (UAC) and report the outcome
/// into `op`. `with_pawnio`: first download the PawnIO installer for it to install.
pub fn launch_elevated(arg: &'static str, with_pawnio: bool, op: Arc<Mutex<SensorOp>>) {
    *op.lock().unwrap() = if with_pawnio { SensorOp::Downloading } else { SensorOp::Working };
    std::thread::spawn(move || {
        let result = if SENSOR_EXE.is_empty() {
            Ok(4)
        } else {
            match stage_sensor() {
                Ok((dir, exe)) => {
                    if with_pawnio {
                        if let Err(failed) = download_pawnio(&dir) {
                            let _ = std::fs::remove_dir_all(&dir);
                            *op.lock().unwrap() = failed;
                            return;
                        }
                        *op.lock().unwrap() = SensorOp::Working;
                    }
                    let r = run_as_admin(&exe, &elevated_args(arg, SENSOR_EXE, with_pawnio));
                    let _ = std::fs::remove_dir_all(&dir);
                    r
                }
                Err(_) => Ok(2),
            }
        };
        *op.lock().unwrap() = op_outcome(result);
    });
}

fn run_as_admin(exe: &Path, arg: &str) -> Result<u32, u32> {
    use windows_sys::Win32::Foundation::{CloseHandle, GetLastError};
    use windows_sys::Win32::System::Threading::{GetExitCodeProcess, WaitForSingleObject, INFINITE};
    use windows_sys::Win32::UI::Shell::{ShellExecuteExW, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW};
    use windows_sys::Win32::UI::WindowsAndMessaging::SW_HIDE;
    let w = |s: &str| s.encode_utf16().chain(std::iter::once(0)).collect::<Vec<u16>>();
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

    #[test]
    fn the_old_vitalpane_sensor_counts_as_installed() {
        assert!(any_service_installed(|n| n == "RigvaneSensor"));
        // so Settings offers to update it, which removes it
        assert!(any_service_installed(|n| n == "VitalPaneSensor"));
        assert!(!any_service_installed(|_| false));
    }
    use rigvane_proto::Status;

    #[test]
    fn sensor_errors_are_shown_in_the_app_language() {
        use crate::i18n::Lang;
        use rigvane_proto::ErrorCode;
        // Issue #2: the code decides the words, the English detail only adds facts.
        assert_eq!(error_text(Some(ErrorCode::PawnioMissing), "PawnIO is not installed.", Lang::El), "Το PawnIO δεν είναι εγκατεστημένο.");
        assert_eq!(error_text(Some(ErrorCode::PawnioMissing), "PawnIO is not installed.", Lang::En), "PawnIO is not installed.");
        assert_eq!(error_text(Some(ErrorCode::BusBusy), "The PCI bus is held by another program.", Lang::El), "Άλλο πρόγραμμα κρατά το δίαυλο PCI.");
        // Codes whose detail has the facts (an OS error, a value) keep them.
        assert_eq!(error_text(Some(ErrorCode::ReadFailed), "msr 0x19C failed", Lang::El), "Η ανάγνωση του αισθητήρα απέτυχε (msr 0x19C failed)");
        assert_eq!(error_text(Some(ErrorCode::OutOfRange), "value out of range: 250.0", Lang::En), "The CPU gave an impossible value (value out of range: 250.0)");
        // An older sensor sends no code: its English text, or a general message.
        assert_eq!(error_text(None, "something", Lang::El), "something");
        assert_eq!(error_text(None, "", Lang::El), "Σφάλμα ανάγνωσης.");
    }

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
        assert!(matches!(op_outcome(Ok(3)), SensorOp::Failed(_)));
    }
    #[test]
    fn install_args_carry_the_hash() {
        let h = rigvane_proto::sha256_hex(b"exe");
        assert_eq!(elevated_args("--self-install", b"exe", false), format!("--self-install {h}"));
        assert_eq!(elevated_args("--self-install", b"exe", true), format!("--self-install {h} --pawnio-setup"));
        assert_eq!(elevated_args("--self-uninstall", b"exe", true), "--self-uninstall");
    }
    #[test]
    fn pawnio_lib_location() {
        let pf = Path::new(r"C:\Program Files");
        assert_eq!(pawnio_lib(Some(r"D:\Tools\PawnIO"), Some(pf)), Some(PathBuf::from(r"D:\Tools\PawnIO\PawnIOLib.dll")));
        assert_eq!(pawnio_lib(None, Some(pf)), Some(PathBuf::from(r"C:\Program Files\PawnIO\PawnIOLib.dll")));
        assert_eq!(pawnio_lib(Some("  "), Some(pf)), Some(PathBuf::from(r"C:\Program Files\PawnIO\PawnIOLib.dll")));
        assert_eq!(pawnio_lib(None, None), None);
    }
    #[test]
    fn op_outcome_pawnio() {
        assert!(matches!(op_outcome(Ok(9)), SensorOp::Restart));
        assert!(matches!(op_outcome(Ok(7)), SensorOp::Failed(_)));
        assert!(matches!(op_outcome(Ok(8)), SensorOp::Failed(_)));
    }
    #[test]
    fn only_the_pinned_installer_is_kept() {
        assert!(!pawnio_bytes_ok(b"MZ something else"));
        assert!(!pawnio_bytes_ok(b""));
    }
    #[test]
    fn stage_sensor_uses_fresh_folder() {
        let (a, ea) = stage_sensor().unwrap();
        let (b, _) = stage_sensor().unwrap();
        assert_ne!(a, b);
        assert_eq!(std::fs::read_dir(&a).unwrap().count(), 1);
        assert_eq!(std::fs::read(&ea).unwrap(), SENSOR_EXE);
        std::fs::remove_dir_all(a).unwrap();
        std::fs::remove_dir_all(b).unwrap();
    }
    #[test]
    fn view_order() {
        let ok = Reading { version: "1.0.0".into(), status: Status::Ok, cpu_c: Some(50.0), detail: String::new(), code: None, ..Default::default() };
        let old = Reading { version: "0.9.0".into(), ..ok.clone() };
        let d = Duration::from_secs(1);
        let v = |b, s, p, i, l| sensor_view(b, s, p, i, l, "1.0.0");
        assert!(matches!(v(false, true, true, false, None), SensorView::NotBundled));
        assert!(matches!(v(true, false, true, false, None), SensorView::Unsupported { installed: false }));
        assert!(matches!(v(true, false, true, true, None), SensorView::Unsupported { installed: true }));
        assert!(matches!(v(true, true, false, false, None), SensorView::NoPawnio { installed: false }));
        assert!(matches!(v(true, true, false, true, None), SensorView::NoPawnio { installed: true }));
        assert!(matches!(v(true, true, true, false, None), SensorView::NotInstalled));
        assert!(matches!(v(true, true, true, true, None), SensorView::NotResponding));
        assert!(matches!(v(true, true, true, true, Some((&ok, Duration::from_secs(11)))), SensorView::NotResponding));
        assert!(matches!(v(true, true, true, true, Some((&ok, d))), SensorView::Running { needs_update: false, .. }));
        assert!(matches!(v(true, true, true, true, Some((&old, d))), SensorView::Running { needs_update: true, .. }));
    }
}
