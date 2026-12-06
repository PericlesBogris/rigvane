//! Windows service: registration (install, stop, uninstall) and the service body.

use std::ffi::{OsStr, OsString};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant};

use windows_service::service::{
    ServiceAccess, ServiceAction, ServiceActionType, ServiceControl, ServiceFailureActions, ServiceFailureResetPeriod, ServiceControlAccept, ServiceErrorControl, ServiceExitCode, ServiceInfo,
    ServiceStartType, ServiceState, ServiceStatus, ServiceType,
};
use windows_service::service_control_handler::{self, ServiceControlHandlerResult};
use windows_service::service_manager::{ServiceManager, ServiceManagerAccess};
use windows_service::{define_windows_service, service_dispatcher};

use crate::engine::Engine;

pub const SERVICE_NAME: &str = "RigvaneSensor";
/// The service from before the app was renamed (VitalPane).
pub const OLD_SERVICE_NAME: &str = "VitalPaneSensor";
const DISPLAY_NAME: &str = "Rigvane Sensor";
const DESCRIPTION: &str = "Reads the CPU temperature for Rigvane.";
const TYPE: ServiceType = ServiceType::OWN_PROCESS;
const ERROR_SERVICE_DOES_NOT_EXIST: i32 = 1060;
const ERROR_SERVICE_CANNOT_ACCEPT_CTRL: i32 = 1061;
const ERROR_SERVICE_NOT_ACTIVE: i32 = 1062;

/// The PawnIO module for this PC's CPU, next to the executable.
pub fn module_path() -> PathBuf {
    let file = crate::files::module_file(rigvane_proto::cpu::this_cpu_kind());
    std::env::current_exe().ok().and_then(|p| p.parent().map(|d| d.join(file))).unwrap_or_else(|| PathBuf::from(file))
}

fn not_found(e: &windows_service::Error) -> bool {
    matches!(e, windows_service::Error::Winapi(io) if io.raw_os_error() == Some(ERROR_SERVICE_DOES_NOT_EXIST))
}

fn wait_for(state: ServiceState, svc: &windows_service::service::Service) -> Result<(), String> {
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(10) {
        if svc.query_status().map_err(|e| e.to_string())?.current_state == state {
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(250));
    }
    Err(format!("timeout waiting for {state:?}"))
}

/// Register (or update) the service for this executable and start it.
pub fn install() -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let manager = ServiceManager::local_computer(None::<&str>, ServiceManagerAccess::CONNECT | ServiceManagerAccess::CREATE_SERVICE)
        .map_err(|e| e.to_string())?;
    let info = ServiceInfo {
        name: OsString::from(SERVICE_NAME),
        display_name: OsString::from(DISPLAY_NAME),
        service_type: TYPE,
        start_type: ServiceStartType::AutoStart,
        error_control: ServiceErrorControl::Normal,
        executable_path: exe,
        launch_arguments: vec![],
        dependencies: vec![],
        account_name: None, // LocalSystem
        account_password: None,
    };
    let access = ServiceAccess::CHANGE_CONFIG | ServiceAccess::START | ServiceAccess::QUERY_STATUS;
    let svc = match manager.open_service(SERVICE_NAME, access) {
        Ok(s) => {
            s.change_config(&info).map_err(|e| e.to_string())?;
            s
        }
        Err(e) if not_found(&e) => manager.create_service(&info, access).map_err(|e| e.to_string())?,
        Err(e) => return Err(e.to_string()),
    };
    svc.set_description(DESCRIPTION).map_err(|e| e.to_string())?;
    // Restart after a crash or an error exit: 5 s, 3 times, count reset after a day.
    let restart = ServiceAction { action_type: ServiceActionType::Restart, delay: Duration::from_secs(5) };
    svc.update_failure_actions(ServiceFailureActions {
        reset_period: ServiceFailureResetPeriod::After(Duration::from_secs(24 * 3600)),
        reboot_msg: None,
        command: None,
        actions: Some(vec![restart.clone(), restart.clone(), restart]),
    })
    .map_err(|e| e.to_string())?;
    svc.set_failure_actions_on_non_crash_failures(true).map_err(|e| e.to_string())?;
    if svc.query_status().map_err(|e| e.to_string())?.current_state != ServiceState::Running {
        svc.start::<&OsStr>(&[]).map_err(|e| e.to_string())?;
        wait_for(ServiceState::Running, &svc)?;
    }
    Ok(())
}

/// Stop the service if it exists and runs.
pub fn stop() -> Result<(), String> {
    stop_named(SERVICE_NAME)
}

fn stop_named(name: &str) -> Result<(), String> {
    let manager = ServiceManager::local_computer(None::<&str>, ServiceManagerAccess::CONNECT).map_err(|e| e.to_string())?;
    let svc = match manager.open_service(name, ServiceAccess::QUERY_STATUS | ServiceAccess::STOP) {
        Ok(s) => s,
        Err(e) if not_found(&e) => return Ok(()),
        Err(e) => return Err(e.to_string()),
    };
    if svc.query_status().map_err(|e| e.to_string())?.current_state == ServiceState::Stopped {
        return Ok(());
    }
    // A service that is still starting (say, after an automatic restart)
    // refuses Stop with 1061: wait for it to finish starting, then retry.
    for _ in 0..20 {
        match svc.stop() {
            Ok(_) => break,
            Err(windows_service::Error::Winapi(io)) if io.raw_os_error() == Some(ERROR_SERVICE_NOT_ACTIVE) => return Ok(()),
            Err(windows_service::Error::Winapi(io)) if io.raw_os_error() == Some(ERROR_SERVICE_CANNOT_ACCEPT_CTRL) => {
                std::thread::sleep(Duration::from_millis(500));
            }
            Err(e) => return Err(e.to_string()),
        }
    }
    wait_for(ServiceState::Stopped, &svc)
}

/// Stop and remove the service.
pub fn uninstall() -> Result<(), String> {
    uninstall_named(SERVICE_NAME)
}

/// Stop and remove the service from before the app was renamed, if it is there.
pub fn uninstall_old() -> Result<(), String> {
    uninstall_named(OLD_SERVICE_NAME)
}

fn uninstall_named(name: &str) -> Result<(), String> {
    // Delete even when the stop failed or timed out: the service manager then
    // removes the service as soon as it stops, and it never starts again.
    let stopped = stop_named(name);
    let manager = ServiceManager::local_computer(None::<&str>, ServiceManagerAccess::CONNECT).map_err(|e| e.to_string())?;
    match manager.open_service(name, ServiceAccess::DELETE) {
        Ok(s) => s.delete().map_err(|e| e.to_string())?,
        Err(e) if not_found(&e) => {}
        Err(e) => return Err(e.to_string()),
    }
    stopped
}

/// Hand the process to the service control manager.
pub fn run_dispatcher() -> Result<(), String> {
    service_dispatcher::start(SERVICE_NAME, ffi_service_main).map_err(|e| e.to_string())
}

define_windows_service!(ffi_service_main, service_main);

fn status(state: ServiceState, code: u32) -> ServiceStatus {
    ServiceStatus {
        service_type: TYPE,
        current_state: state,
        controls_accepted: if state == ServiceState::Running { ServiceControlAccept::STOP | ServiceControlAccept::SHUTDOWN } else { ServiceControlAccept::empty() },
        exit_code: ServiceExitCode::Win32(code),
        checkpoint: 0,
        wait_hint: Duration::default(),
        process_id: None,
    }
}

fn service_main(_args: Vec<OsString>) {
    let (tx, rx) = mpsc::channel();
    let handler = move |c| match c {
        ServiceControl::Stop | ServiceControl::Shutdown => {
            let _ = tx.send(());
            ServiceControlHandlerResult::NoError
        }
        ServiceControl::Interrogate => ServiceControlHandlerResult::NoError,
        _ => ServiceControlHandlerResult::NotImplemented,
    };
    let Ok(handle) = service_control_handler::register(SERVICE_NAME, handler) else { return };

    let latest = Arc::new(Mutex::new(String::new()));
    let stop_flag = Arc::new(AtomicBool::new(false));
    if crate::pipe::start(latest.clone(), stop_flag.clone()).is_err() {
        let _ = handle.set_service_status(status(ServiceState::Stopped, 1));
        return;
    }
    let _ = handle.set_service_status(status(ServiceState::Running, 0));

    let mut engine = Engine::new(module_path());
    loop {
        let line = rigvane_proto::encode(&engine.tick());
        if let Ok(mut l) = latest.lock() {
            *l = line;
        }
        match rx.recv_timeout(Duration::from_secs(2)) {
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            _ => break,
        }
    }
    stop_flag.store(true, Ordering::Relaxed);
    crate::etw::stop();
    let _ = handle.set_service_status(status(ServiceState::Stopped, 0));
}
