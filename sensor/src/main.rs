//! VitalPane Sensor. Without arguments it runs as the Windows service.
//!   --install     register and start the service (only from Program Files\VitalPane)
//!   --stop        stop the service
//!   --uninstall   stop and remove the service
//!   --console [--module <path>]   print readings (run as administrator)
//! Exit codes: 0 ok, 1 error, 5 not in a trusted location.

use std::path::PathBuf;
use std::time::Duration;

use vitalpane_sensor::engine::Engine;
use vitalpane_sensor::service;

fn arg_value(args: &[String], name: &str) -> Option<String> {
    args.iter().position(|a| a == name).and_then(|i| args.get(i + 1)).cloned()
}

fn report(r: Result<(), String>) -> ! {
    match r {
        Ok(()) => std::process::exit(0),
        Err(e) => {
            eprintln!("VitalPane Sensor: {e}");
            std::process::exit(1)
        }
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let has = |a: &str| args.iter().any(|x| x == a);

    if has("--console") {
        let module = arg_value(&args, "--module").map(PathBuf::from).unwrap_or_else(service::module_path);
        let mut engine = Engine::new(module);
        loop {
            print!("{}", vitalpane_proto::encode(&engine.tick()));
            std::thread::sleep(Duration::from_secs(2));
        }
    }
    if has("--install") {
        let exe = std::env::current_exe().unwrap_or_default();
        let pf = vitalpane_proto::program_files_dir().unwrap_or_default();
        if !vitalpane_sensor::is_trusted_location(&exe, &pf) {
            eprintln!("VitalPane Sensor: must be installed in {}", pf.join(vitalpane_sensor::INSTALL_DIR).display());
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
