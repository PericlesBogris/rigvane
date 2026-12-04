//! Windows toast notifications shown as "VitalPane" with its own icon,
//! plus the alert rules for temperatures and ping.

use std::time::{Duration, Instant};

const APP_ID: &str = "HydraWeb.VitalPane";

/// Register an AppUserModelID so toasts carry our name and icon
/// (works for unpackaged apps on Windows 10/11).
#[cfg(windows)]
pub fn init() {
    use winreg::enums::HKEY_CURRENT_USER;
    use winreg::RegKey;
    let dir = std::env::var("LOCALAPPDATA")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|_| std::env::temp_dir())
        .join("VitalPane");
    let _ = std::fs::create_dir_all(&dir);
    let icon = dir.join("icon.png");
    let _ = std::fs::write(&icon, include_bytes!("../assets/icon.png"));
    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    if let Ok((key, _)) = hkcu.create_subkey(format!(r"Software\Classes\AppUserModelId\{APP_ID}")) {
        let _ = key.set_value("DisplayName", &"VitalPane");
        let _ = key.set_value("IconUri", &icon.display().to_string());
    }
}

#[cfg(not(windows))]
pub fn init() {}

#[cfg(windows)]
pub fn toast(title: &str, body: &str) {
    let (title, body) = (title.to_string(), body.to_string());
    std::thread::spawn(move || {
        use tauri_winrt_notification::{Duration as TD, Toast};
        let ok = Toast::new(APP_ID).title(&title).text1(&body).duration(TD::Short).show();
        if ok.is_err() {
            let _ = Toast::new(Toast::POWERSHELL_APP_ID)
                .title(&format!("VitalPane · {title}"))
                .text1(&body)
                .show();
        }
    });
}

#[cfg(not(windows))]
pub fn toast(_title: &str, _body: &str) {}

/// One alert rule with hysteresis and a cooldown, so it doesn't spam.
pub struct Alarm {
    armed: bool,
    last: Option<Instant>,
}

impl Default for Alarm {
    fn default() -> Self {
        Self { armed: true, last: None }
    }
}

impl Alarm {
    /// `over`: condition is true now. `clear`: condition is clearly gone (re-arms).
    /// Returns true when a notification should fire.
    pub fn update(&mut self, over: bool, clear: bool, cooldown: Duration) -> bool {
        if clear {
            self.armed = true;
        }
        if over && self.armed && self.last.is_none_or(|l| l.elapsed() >= cooldown) {
            self.armed = false;
            self.last = Some(Instant::now());
            return true;
        }
        false
    }
}
