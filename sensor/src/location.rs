//! The service runs as LocalSystem, so it may only be registered from a folder
//! that only administrators can write to.

use std::path::{Component, Path};

/// Install folder name under Program Files.
pub const INSTALL_DIR: &str = "Rigvane";
/// The folder of the sensor from before the app was renamed.
pub const OLD_INSTALL_DIR: &str = "VitalPane";

/// True when `exe` sits directly in `<program_files>\Rigvane`, with no `..`.
pub fn is_trusted_location(exe: &Path, program_files: &Path) -> bool {
    if exe.components().any(|c| matches!(c, Component::ParentDir | Component::CurDir)) {
        return false;
    }
    let low = |p: &Path| p.to_string_lossy().to_lowercase().trim_end_matches('\\').to_string();
    exe.parent().is_some_and(|dir| low(dir) == low(&program_files.join(INSTALL_DIR)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trusted_location() {
        let pf = Path::new(r"C:\Program Files");
        assert!(is_trusted_location(Path::new(r"C:\Program Files\Rigvane\RigvaneSensor.exe"), pf));
        assert!(is_trusted_location(Path::new(r"c:\program files\rigvane\RigvaneSensor.exe"), pf));
        assert!(!is_trusted_location(Path::new(r"C:\Users\x\Downloads\RigvaneSensor.exe"), pf));
        assert!(!is_trusted_location(Path::new(r"C:\Program Files\Rigvane\..\Evil\RigvaneSensor.exe"), pf));
        assert!(!is_trusted_location(Path::new(r"C:\Program Files\Rigvane\sub\RigvaneSensor.exe"), pf));
    }
}
