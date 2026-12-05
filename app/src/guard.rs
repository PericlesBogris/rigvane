//! Keeps a copy of a settings file this version cannot read. Without it the
//! app would start with default settings and save them over the file, and
//! whatever was in it (the servers, the look) would be gone for good.

use std::collections::HashMap;
use std::path::Path;

use crate::settings::Settings;

const FILE: &str = "app.ron";
pub const KEPT: &str = "app.unreadable.ron";

/// The settings stored in the text of eframe's storage file: `None` when the
/// file holds none yet, `Some(Err)` when they are there but cannot be read.
pub fn stored_settings(file_text: &str) -> Option<Result<Settings, String>> {
    let map: HashMap<String, String> = match ron::from_str(file_text) {
        Ok(m) => m,
        Err(e) => return Some(Err(e.to_string())),
    };
    map.get(eframe::APP_KEY).map(|s| ron::from_str::<Settings>(s).map_err(|e| e.to_string()))
}

/// Copy an unreadable settings file aside before the app overwrites it.
/// Returns whether a copy was made.
pub fn keep_unreadable(dir: &Path) -> bool {
    let file = dir.join(FILE);
    let Ok(text) = std::fs::read_to_string(&file) else { return false };
    matches!(stored_settings(&text), Some(Err(_))) && std::fs::copy(&file, dir.join(KEPT)).is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file_with(settings: &str) -> String {
        ron::to_string(&HashMap::from([(eframe::APP_KEY.to_string(), settings.to_string()), ("egui".to_string(), "()".to_string())])).unwrap()
    }
    fn tmp(name: &str) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("vitalpane-guard-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn reads_the_settings_out_of_the_storage_file() {
        let text = file_with(&ron::to_string(&Settings { opacity: 0.4, ..Settings::default() }).unwrap());
        assert_eq!(stored_settings(&text).unwrap().unwrap().opacity, 0.4);
        assert!(stored_settings("{}").is_none());
        assert!(stored_settings(&file_with("(opacity:\"thick\")")).unwrap().is_err());
        assert!(stored_settings("{ \"app\": \"(cut off").unwrap().is_err());
    }
    #[test]
    fn an_unreadable_file_is_copied_aside_and_a_good_one_is_not() {
        let d = tmp("bad");
        std::fs::write(d.join(FILE), file_with("(opacity:\"thick\")")).unwrap();
        assert!(keep_unreadable(&d));
        assert_eq!(std::fs::read_to_string(d.join(KEPT)).unwrap(), file_with("(opacity:\"thick\")"));
        let d = tmp("good");
        std::fs::write(d.join(FILE), file_with(&ron::to_string(&Settings::default()).unwrap())).unwrap();
        assert!(!keep_unreadable(&d) && !d.join(KEPT).exists());
        assert!(!keep_unreadable(&tmp("empty")));
    }
    /// This PC's own file: `VP_FILE=<path to app.ron> cargo test -p vitalpane real_file -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn real_file() {
        let text = std::fs::read_to_string(std::env::var("VP_FILE").unwrap()).unwrap();
        let s = stored_settings(&text).unwrap().unwrap();
        println!("style {:?}, theme {:?}, {} servers, order_card {:?}", s.style, s.theme, s.monitors.len(), s.order_card);
    }
}
