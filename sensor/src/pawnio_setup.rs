//! Installs the PawnIO driver during `--self-install`, when it is missing.
//! VitalPane (not this program) downloads the official installer into the
//! staging folder. That folder is writable by the user, so the elevated side
//! reads the file once, accepts only the exact release it was built for,
//! moves it to Program Files\VitalPane (administrators only), checks the
//! digital signature there and only then runs it.

use std::path::Path;
use std::time::Duration;

pub use vitalpane_proto::pawnio_setup::{FILE as SETUP_FILE, SHA256, SIZE};

#[derive(Debug, PartialEq)]
pub enum SetupError {
    /// The installer is not in the staging folder.
    Missing,
    /// Not the release this build was made for (size or SHA-256).
    WrongFile,
    /// No valid digital signature.
    BadSignature(i32),
    /// Validly signed, but not by the PawnIO author.
    WrongSigner(String),
    /// Could not be copied or started.
    Io,
    /// The installer ran and reported this error.
    Failed(i32),
}

impl SetupError {
    /// Exit code of `--self-install`: 7 the file was refused, 8 it did not install.
    pub fn exit_code(&self) -> i32 {
        match self {
            SetupError::Missing | SetupError::WrongFile | SetupError::BadSignature(_) | SetupError::WrongSigner(_) => 7,
            SetupError::Io | SetupError::Failed(_) => 8,
        }
    }
}

/// The name on the PawnIO author's code-signing certificate.
const SIGNER_NAME: &str = "namazso.eu";
const SIGNER_ORG: &str = "namazso";
/// Longest the silent installer may take.
const INSTALL_TIMEOUT: Duration = Duration::from_secs(180);
const ERROR_SUCCESS_REBOOT_REQUIRED: i32 = 3010;
/// Working folder of the installer, inside our folder in Program Files.
const WORK_DIR: &str = "pawnio-setup";

pub fn signer_ok(common_name: &str, organization: &str) -> bool {
    common_name == SIGNER_NAME && organization == SIGNER_ORG
}

/// What the installer's exit code means: Ok(true) when Windows must restart
/// before the driver works.
pub fn exit_meaning(code: i32) -> Result<bool, SetupError> {
    match code {
        0 => Ok(false),
        ERROR_SUCCESS_REBOOT_REQUIRED => Ok(true),
        n => Err(SetupError::Failed(n)),
    }
}

/// The file's bytes, read once, if they are exactly the expected release.
pub fn checked_bytes(path: &Path, size: u64, sha256: &str) -> Result<Vec<u8>, SetupError> {
    let len = std::fs::metadata(path).map_err(|_| SetupError::Missing)?.len();
    if len != size {
        return Err(SetupError::WrongFile);
    }
    let bytes = std::fs::read(path).map_err(|_| SetupError::Missing)?;
    if bytes.len() as u64 != size || !crate::files::sha256_matches(&bytes, sha256) {
        return Err(SetupError::WrongFile);
    }
    Ok(bytes)
}

/// True when the PawnIO driver's library is installed.
#[cfg(windows)]
pub fn is_installed() -> bool {
    crate::pawnio::pawnio_dll_path().is_some()
}

/// Check that `path` carries a valid embedded signature of the PawnIO author.
/// Revocation lists are not fetched: the exact bytes are pinned by hash before
/// this is called.
#[cfg(windows)]
pub fn verify(path: &Path) -> Result<(), SetupError> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Security::Cryptography::{CertGetNameStringW, CERT_CONTEXT, CERT_NAME_ATTR_TYPE};
    use windows_sys::Win32::Security::WinTrust::{
        WTHelperGetProvSignerFromChain, WTHelperProvDataFromStateData, WinVerifyTrust, WINTRUST_ACTION_GENERIC_VERIFY_V2, WINTRUST_DATA,
        WINTRUST_DATA_0, WINTRUST_FILE_INFO, WTD_CHOICE_FILE, WTD_REVOKE_NONE, WTD_STATEACTION_CLOSE,
        WTD_STATEACTION_VERIFY, WTD_UI_NONE,
    };
    const OID_COMMON_NAME: &[u8] = b"2.5.4.3\0";
    const OID_ORGANIZATION: &[u8] = b"2.5.4.10\0";

    unsafe fn name_of(cert: *const CERT_CONTEXT, oid: &[u8]) -> String {
        let mut buf = [0u16; 256];
        let n = CertGetNameStringW(cert, CERT_NAME_ATTR_TYPE, 0, oid.as_ptr().cast(), buf.as_mut_ptr(), buf.len() as u32);
        String::from_utf16_lossy(&buf[..(n as usize).saturating_sub(1).min(buf.len())])
    }

    let wide: Vec<u16> = path.as_os_str().encode_wide().chain(std::iter::once(0)).collect();
    unsafe {
        let mut file: WINTRUST_FILE_INFO = std::mem::zeroed();
        file.cbStruct = std::mem::size_of::<WINTRUST_FILE_INFO>() as u32;
        file.pcwszFilePath = wide.as_ptr();
        let mut data: WINTRUST_DATA = std::mem::zeroed();
        data.cbStruct = std::mem::size_of::<WINTRUST_DATA>() as u32;
        data.dwUIChoice = WTD_UI_NONE;
        data.fdwRevocationChecks = WTD_REVOKE_NONE;
        data.dwUnionChoice = WTD_CHOICE_FILE;
        data.Anonymous = WINTRUST_DATA_0 { pFile: &mut file };
        data.dwStateAction = WTD_STATEACTION_VERIFY;
        let mut action = WINTRUST_ACTION_GENERIC_VERIFY_V2;
        let status = WinVerifyTrust(std::ptr::null_mut(), &mut action, (&mut data as *mut WINTRUST_DATA).cast());

        let mut result = if status == 0 { Ok(()) } else { Err(SetupError::BadSignature(status)) };
        if result.is_ok() {
            let prov = WTHelperProvDataFromStateData(data.hWVTStateData);
            let signer = if prov.is_null() { std::ptr::null_mut() } else { WTHelperGetProvSignerFromChain(prov, 0, 0, 0) };
            let cert = if signer.is_null() || (*signer).csCertChain == 0 || (*signer).pasCertChain.is_null() {
                std::ptr::null()
            } else {
                (*(*signer).pasCertChain).pCert
            };
            result = if cert.is_null() {
                Err(SetupError::BadSignature(0))
            } else {
                let (cn, org) = (name_of(cert, OID_COMMON_NAME), name_of(cert, OID_ORGANIZATION));
                if signer_ok(&cn, &org) {
                    Ok(())
                } else {
                    Err(SetupError::WrongSigner(format!("{cn} ({org})")))
                }
            };
        }
        data.dwStateAction = WTD_STATEACTION_CLOSE;
        WinVerifyTrust(std::ptr::null_mut(), &mut action, (&mut data as *mut WINTRUST_DATA).cast());
        result
    }
}

/// Run the installer silently; its exit code, or None if it did not start or
/// had to be stopped. It works in `work`, a folder only administrators can
/// write to, also for its temporary files: the folder and TEMP we were started
/// with belong to the user.
#[cfg(windows)]
fn run_silent(exe: &Path, work: &Path) -> Option<i32> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let mut child = std::process::Command::new(exe).args(["-install", "-silent"]).current_dir(work).env("TEMP", work).env("TMP", work).creation_flags(CREATE_NO_WINDOW).spawn().ok()?;
    let started = std::time::Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return status.code(),
            Ok(None) if started.elapsed() < INSTALL_TIMEOUT => std::thread::sleep(Duration::from_millis(200)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }
}

/// Install PawnIO from the installer staged at `staged`. `dir` is our folder in
/// Program Files, which only administrators can write to. Ok(true): installed,
/// Windows must restart first.
#[cfg(windows)]
pub fn install(staged: &Path, dir: &Path) -> Result<bool, SetupError> {
    let bytes = checked_bytes(staged, SIZE, SHA256)?;
    let copy = dir.join(SETUP_FILE);
    crate::files::write_replace(&copy, &bytes).map_err(|_| SetupError::Io)?;
    let work = dir.join(WORK_DIR);
    let _ = std::fs::remove_dir_all(&work);
    let result = verify(&copy)
        .and_then(|()| std::fs::create_dir(&work).map_err(|_| SetupError::Io))
        .and_then(|()| run_silent(&copy, &work).ok_or(SetupError::Io))
        .and_then(exit_meaning);
    let _ = std::fs::remove_dir_all(&work);
    let _ = std::fs::remove_file(&copy);
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_file(name: &str, bytes: &[u8]) -> std::path::PathBuf {
        let p = std::env::temp_dir().join(format!("vitalpane-setup-{name}-{}", std::process::id()));
        std::fs::write(&p, bytes).unwrap();
        p
    }

    #[test]
    fn only_the_pawnio_author_is_accepted() {
        assert!(signer_ok("namazso.eu", "namazso"));
        assert!(!signer_ok("namazso.eu", "Someone Else"));
        assert!(!signer_ok("Microsoft Windows", "Microsoft Corporation"));
        assert!(!signer_ok("namazso.eu.evil.example", "namazso"));
        assert!(!signer_ok("", ""));
    }
    #[test]
    fn installer_exit_codes() {
        assert_eq!(exit_meaning(0), Ok(false));
        assert_eq!(exit_meaning(3010), Ok(true)); // installed, restart needed
        assert_eq!(exit_meaning(5), Err(SetupError::Failed(5)));
        assert_eq!(exit_meaning(1602), Err(SetupError::Failed(1602)));
    }
    #[test]
    fn refuses_a_missing_file() {
        let p = std::env::temp_dir().join("vitalpane-setup-not-there.exe");
        assert_eq!(checked_bytes(&p, 3, &vitalpane_proto::sha256_hex(b"abc")), Err(SetupError::Missing));
    }
    #[test]
    fn accepts_only_the_expected_bytes() {
        let p = temp_file("ok", b"abc");
        let h = vitalpane_proto::sha256_hex(b"abc");
        assert_eq!(checked_bytes(&p, 3, &h), Ok(b"abc".to_vec()));
        assert_eq!(checked_bytes(&p, 3, &vitalpane_proto::sha256_hex(b"abd")), Err(SetupError::WrongFile));
        assert_eq!(checked_bytes(&p, 4, &h), Err(SetupError::WrongFile), "size is checked before reading");
        std::fs::remove_file(p).unwrap();
    }
    #[test]
    fn exit_codes_for_the_app() {
        assert_eq!(SetupError::WrongFile.exit_code(), 7);
        assert_eq!(SetupError::WrongSigner("x".into()).exit_code(), 7);
        assert_eq!(SetupError::BadSignature(-1).exit_code(), 7);
        assert_eq!(SetupError::Failed(5).exit_code(), 8);
        assert_eq!(SetupError::Io.exit_code(), 8);
    }
    #[cfg(windows)]
    #[test]
    fn unsigned_file_is_refused() {
        let p = temp_file("unsigned.exe", b"MZ not really a program");
        assert!(matches!(verify(&p), Err(SetupError::BadSignature(_))));
        std::fs::remove_file(p).unwrap();
    }
    #[cfg(windows)]
    #[test]
    fn install_refuses_the_wrong_file_and_leaves_nothing() {
        let dir = std::env::temp_dir().join(format!("vitalpane-setup-dir-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let staged = temp_file("staged.exe", b"MZ swapped by someone");
        assert_eq!(install(&staged, &dir), Err(SetupError::WrongFile));
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0);
        std::fs::remove_file(staged).unwrap();
        std::fs::remove_dir_all(dir).unwrap();
    }
    /// Needs PawnIO 2.2.0 installed: its uninstall.exe is the installer itself.
    #[cfg(windows)]
    #[test]
    #[ignore]
    fn the_real_installer_passes() {
        let p = vitalpane_proto::program_files_dir().unwrap().join("PawnIO").join("uninstall.exe");
        assert!(checked_bytes(&p, SIZE, SHA256).is_ok());
        assert_eq!(verify(&p), Ok(()));
    }
}
