//! Update check against the GitHub releases of the repo, and self-update.

use crate::i18n::t;
use std::sync::{Arc, Mutex};
use std::time::Duration;

pub const REPO: &str = "PericlesBogris/rigvane";
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

#[derive(Clone, Debug, Default)]
pub enum Status {
    #[default]
    Idle,
    Checking,
    UpToDate,
    Available { version: String, page: String, asset_api: Option<String> },
    Downloading,
    Error(String),
}

pub type Shared = Arc<Mutex<Status>>;

pub(crate) fn agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(60)))
        .http_status_as_error(false)
        .user_agent("Rigvane-updater")
        .tls_config(tls_config())
        .build()
        .into()
}

/// Windows' own TLS with Windows' own certificate store, like a browser on this
/// PC. (ureq's default is a built-in list of roots, which rejects sites whose
/// chain ends in a root that list lacks, although Windows trusts them.)
pub(crate) fn tls_config() -> ureq::tls::TlsConfig {
    ureq::tls::TlsConfig::builder()
        .provider(ureq::tls::TlsProvider::NativeTls)
        .root_certs(ureq::tls::RootCerts::PlatformVerifier)
        .build()
}

fn parse_ver(v: &str) -> Vec<u32> {
    v.trim_start_matches(['v', 'V'])
        .split(['.', '-'])
        .take(3)
        .map(|p| p.parse().unwrap_or(0))
        .collect()
}

pub fn newer(remote: &str, local: &str) -> bool {
    parse_ver(remote) > parse_ver(local)
}

/// Name of the release asset the updater installs: the build for this PC's kind of CPU.
#[cfg(not(target_arch = "aarch64"))]
pub const ASSET: &str = "Rigvane.exe";
#[cfg(target_arch = "aarch64")]
pub const ASSET: &str = "Rigvane-arm64.exe";

/// A package manager that installed this copy and should also update it.
#[derive(Clone, Debug, PartialEq)]
pub enum Manager {
    /// With the name Scoop installed it under: "rigvane", or "vitalpane"
    /// for an install from before the app was renamed.
    Scoop(String),
    Winget,
}

impl Manager {
    pub fn command(&self) -> String {
        match self {
            Manager::Scoop(name) => format!("scoop update {name}"),
            Manager::Winget => "winget upgrade PericlesBogris.Rigvane".into(),
        }
    }
}

/// Which package manager owns the exe at `path`, judged by its folder.
pub fn manager(path: &str) -> Option<Manager> {
    let p = path.to_ascii_lowercase().replace('/', "\\");
    if let Some((_, rest)) = p.split_once(r"\scoop\apps\") {
        Some(Manager::Scoop(rest.split('\\').next().filter(|n| !n.is_empty()).unwrap_or("rigvane").into()))
    } else if p.contains(r"\microsoft\winget\packages\") || p.contains(r"\microsoft\winget\links\") || p.contains(r"\program files\winget\") {
        Some(Manager::Winget)
    } else {
        None
    }
}

/// `manager` of the running exe.
pub fn this_manager() -> Option<Manager> {
    static M: std::sync::OnceLock<Option<Manager>> = std::sync::OnceLock::new();
    M.get_or_init(|| std::env::current_exe().ok().and_then(|p| manager(&p.to_string_lossy()))).clone()
}

/// API URL of the release asset named exactly [`ASSET`].
pub fn pick_asset(release: &serde_json::Value) -> Option<String> {
    release["assets"]
        .as_array()?
        .iter()
        .find(|x| x["name"].as_str() == Some(ASSET))
        .and_then(|x| x["url"].as_str().map(String::from))
}

pub fn check(shared: Shared) {
    *shared.lock().unwrap() = Status::Checking;
    std::thread::spawn(move || {
        let url = format!("https://api.github.com/repos/{REPO}/releases/latest");
        let req = agent()
            .get(&url)
            .header("Accept", "application/vnd.github+json")
            .header("X-GitHub-Api-Version", "2022-11-28");
        let result: Result<Status, String> = (|| {
            let mut resp = req.call().map_err(|e| e.to_string())?;
            let code = resp.status().as_u16();
            if code == 404 {
                return Err(t("No release found.", "Δεν βρέθηκε release.").into());
            }
            if code >= 400 {
                return Err(format!("GitHub HTTP {code}"));
            }
            let v: serde_json::Value = resp.body_mut().read_json().map_err(|e| e.to_string())?;
            let tag = v["tag_name"].as_str().unwrap_or("").to_string();
            let page = v["html_url"].as_str().unwrap_or("").to_string();
            let asset_api = pick_asset(&v);
            Ok(if newer(&tag, VERSION) {
                Status::Available { version: tag.trim_start_matches('v').to_string(), page, asset_api }
            } else {
                Status::UpToDate
            })
        })();
        *shared.lock().unwrap() = match result {
            Ok(s) => s,
            Err(e) => Status::Error(e),
        };
    });
}

/// Download the release exe, swap it with the running one and restart.
/// Windows lets you rename a running exe, so: current → .old, new → current.
pub fn install(shared: Shared, asset_api: String) {
    *shared.lock().unwrap() = Status::Downloading;
    std::thread::spawn(move || {
        let result: Result<(), String> = (|| {
            let req = agent().get(&asset_api).header("Accept", "application/octet-stream");
            let mut resp = req.call().map_err(|e| e.to_string())?;
            if resp.status().as_u16() >= 400 {
                return Err(format!("{}: HTTP {}", t("Download", "Λήψη"), resp.status().as_u16()));
            }
            let bytes = resp
                .body_mut()
                .with_config()
                .limit(200 * 1024 * 1024)
                .read_to_vec()
                .map_err(|e| e.to_string())?;
            if bytes.len() < 1024 * 100 || &bytes[..2] != b"MZ" {
                return Err(t("The downloaded file is not an exe.", "Το αρχείο που κατέβηκε δεν είναι exe.").into());
            }
            let exe = std::env::current_exe().map_err(|e| e.to_string())?;
            let new = exe.with_extension("new");
            let old = exe.with_extension("old.exe");
            std::fs::write(&new, &bytes).map_err(|e| format!("{}: {e}", t("Write", "Εγγραφή")))?;
            let _ = std::fs::remove_file(&old);
            std::fs::rename(&exe, &old).map_err(|e| format!("{}: {e}", t("Rename", "Μετονομασία")))?;
            if let Err(e) = std::fs::rename(&new, &exe) {
                let _ = std::fs::rename(&old, &exe);
                return Err(format!("{}: {e}", t("Replace", "Αντικατάσταση")));
            }
            std::process::Command::new(&exe)
                .arg("--updated")
                .spawn()
                .map_err(|e| e.to_string())?;
            std::process::exit(0);
        })();
        if let Err(e) = result {
            *shared.lock().unwrap() = Status::Error(e);
        }
    });
}

/// Remove the previous exe left over by a self-update.
pub fn cleanup_old() {
    if let Ok(exe) = std::env::current_exe() {
        let old = exe.with_extension("old.exe");
        if old.exists() {
            // the old process may still be exiting
            for _ in 0..10 {
                if std::fs::remove_file(&old).is_ok() {
                    break;
                }
                std::thread::sleep(Duration::from_millis(300));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn package_managers_are_recognised_by_the_folder() {
        assert_eq!(manager(r"C:\Users\x\scoop\apps\rigvane\current\Rigvane.exe"), Some(Manager::Scoop("rigvane".into())));
        assert_eq!(manager(r"D:\Tools\Scoop\Apps\rigvane\1.3.0\Rigvane.exe"), Some(Manager::Scoop("rigvane".into())));
        assert_eq!(
            manager(r"C:\Users\x\AppData\Local\Microsoft\WinGet\Packages\PericlesBogris.Rigvane_Microsoft.Winget.Source_8wekyb3d8bbwe\Rigvane.exe"),
            Some(Manager::Winget)
        );
        assert_eq!(manager(r"C:\Users\x\AppData\Local\Microsoft\WinGet\Links\Rigvane.exe"), Some(Manager::Winget));
        assert_eq!(manager(r"C:\Program Files\WinGet\Packages\PericlesBogris.Rigvane_x\Rigvane.exe"), Some(Manager::Winget));
        assert_eq!(manager(r"C:\Users\x\Downloads\Rigvane.exe"), None);
        assert_eq!(manager(r"C:\scoopy\Rigvane.exe"), None);
        assert_eq!(Manager::Scoop("rigvane".into()).command(), "scoop update rigvane");
        assert_eq!(Manager::Winget.command(), "winget upgrade PericlesBogris.Rigvane");
    }
    #[test]
    fn scoop_is_told_the_name_it_installed_the_app_under() {
        // installed as "vitalpane" before the app was renamed
        assert_eq!(manager(r"C:\Users\x\scoop\apps\vitalpane\current\Rigvane.exe").unwrap().command(), "scoop update vitalpane");
        assert_eq!(manager(r"D:\Tools\Scoop\Apps\rigvane\1.3.0\Rigvane.exe").unwrap().command(), "scoop update rigvane");
    }
    #[test]
    fn pick_asset_exact_name() {
        let v = serde_json::json!({"assets":[
            {"name":"RigvaneSensor.exe","url":"u1"},{"name":"Rigvane.exe","url":"u2"}]});
        assert_eq!(pick_asset(&v).as_deref(), Some("u2"));
        assert_eq!(pick_asset(&serde_json::json!({"assets":[{"name":"Other.exe","url":"x"}]})), None);
    }
}
