//! Rigvane Sensor. Without arguments it runs as the Windows service.
//!   --self-install <sha256> [--pawnio-setup]  check its own bytes against <sha256>, copy itself and the PawnIO modules to Program Files\Rigvane,
//!                     then register and start the service from there (elevated)
//!   --self-uninstall  stop and remove the service, delete our files (elevated)
//!   --install     register and start the service (only from Program Files\Rigvane)
//!   --stop        stop the service
//!   --uninstall   stop and remove the service
//!   --console [--module <path>]   print readings (run as administrator)
//! Exit codes: 0 ok, 1 error, 2 files could not be written, 3 service removed
//! but files left, 5 not in a trusted location, 6 own bytes do not match the hash,
//! 7 the PawnIO installer was refused, 8 PawnIO did not install, 9 installed but
//! Windows must restart first.
//! `--pawnio-setup`: if PawnIO is missing, install it from PawnIO_setup.exe next to this exe.

use std::path::{Path, PathBuf};
use std::time::Duration;

use rigvane_sensor::engine::Engine;
use rigvane_sensor::files::{remove_install_files, sha256_matches, write_replace, BACKUP_FILE, MODULES, SENSOR_FILE};
use rigvane_sensor::{pawnio_setup, service};

fn arg_value(args: &[String], name: &str) -> Option<String> {
    args.iter().position(|a| a == name).and_then(|i| args.get(i + 1)).cloned()
}

fn report(r: Result<(), String>) -> ! {
    match r {
        Ok(()) => std::process::exit(0),
        Err(e) => {
            eprintln!("Rigvane Sensor: {e}");
            std::process::exit(1)
        }
    }
}

/// Load DLLs only from System32 and from folders named explicitly.
fn restrict_dll_search() {
    use windows_sys::Win32::System::LibraryLoader::{SetDefaultDllDirectories, LOAD_LIBRARY_SEARCH_SYSTEM32};
    unsafe { SetDefaultDllDirectories(LOAD_LIBRARY_SEARCH_SYSTEM32) };
}

fn install_dir() -> Option<PathBuf> {
    rigvane_proto::program_files_dir().map(|p| p.join(rigvane_sensor::INSTALL_DIR))
}

/// Run `exe arg` without a window; its exit code.
fn run(exe: &Path, arg: &str) -> i32 {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    std::process::Command::new(exe).arg(arg).creation_flags(CREATE_NO_WINDOW).status().ok().and_then(|s| s.code()).unwrap_or(1)
}

/// Remove the sensor of the app's old name (VitalPane Sensor): its service
/// and its files in Program Files\VitalPane. Best effort: a leftover does no harm.
fn remove_old_sensor() {
    if let Err(e) = service::uninstall_old() {
        eprintln!("Rigvane Sensor: old sensor: {e}");
        return;
    }
    let Some(dir) = rigvane_proto::program_files_dir().map(|p| p.join(rigvane_sensor::OLD_INSTALL_DIR)) else { return };
    // The old service process may need a moment to exit and release its exe.
    for _ in 0..10 {
        if rigvane_sensor::files::remove_old_install_files(&dir).is_ok() {
            return;
        }
        std::thread::sleep(Duration::from_millis(300));
    }
}

fn self_install(expected: &str, with_pawnio: bool) -> i32 {
    let (Some(dir), Ok(me)) = (install_dir(), std::env::current_exe()) else { return 2 };
    let Ok(bytes) = std::fs::read(&me) else { return 2 };
    // The staging folder is writable by the user: install exactly the bytes
    // Rigvane embedded, read once, so a swapped file is refused.
    if !sha256_matches(&bytes, expected) {
        return 6;
    }
    if std::fs::create_dir_all(&dir).is_err() {
        return 2;
    }
    let mut restart = false;
    if with_pawnio && !pawnio_setup::is_installed() {
        match pawnio_setup::install(&me.with_file_name(pawnio_setup::SETUP_FILE), &dir) {
            Ok(r) => restart = r,
            Err(e) => {
                eprintln!("Rigvane Sensor: PawnIO setup: {e:?}");
                return e.exit_code();
            }
        }
    }
    let target = dir.join(SENSOR_FILE);
    let backup = dir.join(BACKUP_FILE);
    if let Err(e) = service::stop() {
        eprintln!("Rigvane Sensor: {e}");
    }
    let had_old = target.exists() && std::fs::copy(&target, &backup).is_ok();
    if write_replace(&target, &bytes).is_err() || MODULES.iter().any(|(name, module)| write_replace(&dir.join(name), module).is_err()) {
        // Put the previous version back and start it rather than leave it stopped.
        if had_old && std::fs::rename(&backup, &target).is_ok() {
            run(&target, "--install");
        }
        return 2;
    }
    let _ = std::fs::remove_file(&backup);
    // Only now that the new sensor is in place, so a failed install keeps the old one.
    remove_old_sensor();
    match run(&target, "--install") {
        0 if restart => 9,
        code => code,
    }
}

fn self_uninstall() -> i32 {
    remove_old_sensor();
    // Works through the service manager, so also when the exe was deleted by hand.
    if let Err(e) = service::uninstall() {
        eprintln!("Rigvane Sensor: {e}");
        return 1;
    }
    let Some(dir) = install_dir() else { return 3 };
    // The service process may need a moment to exit and release its exe.
    for _ in 0..10 {
        if remove_install_files(&dir).is_ok() {
            return 0;
        }
        std::thread::sleep(Duration::from_millis(300));
    }
    3
}

fn main() {
    restrict_dll_search();
    let args: Vec<String> = std::env::args().collect();
    let has = |a: &str| args.iter().any(|x| x == a);

    if has("--console") {
        let module = arg_value(&args, "--module").map(PathBuf::from).unwrap_or_else(service::module_path);
        let mut engine = Engine::new(module);
        loop {
            print!("{}", rigvane_proto::encode(&engine.tick()));
            std::thread::sleep(Duration::from_secs(2));
        }
    }
    if has("--self-install") {
        std::process::exit(self_install(&arg_value(&args, "--self-install").unwrap_or_default(), has("--pawnio-setup")));
    }
    if has("--self-uninstall") {
        std::process::exit(self_uninstall());
    }
    if has("--install") {
        let exe = std::env::current_exe().unwrap_or_default();
        let pf = rigvane_proto::program_files_dir().unwrap_or_default();
        if !rigvane_sensor::is_trusted_location(&exe, &pf) {
            eprintln!("Rigvane Sensor: must be installed in {}", pf.join(rigvane_sensor::INSTALL_DIR).display());
            std::process::exit(5);
        }
        report(service::install());
    }
    if has("--stop") {
        report(service::stop());
    }
    if has("--uninstall") {
        report(service::uninstall());
    }
    report(service::run_dispatcher());
}
