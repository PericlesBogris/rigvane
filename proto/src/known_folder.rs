//! The real Program Files folder, from Windows (not from the environment,
//! which the user who starts a process can change).

use std::path::PathBuf;

/// `C:\Program Files` as Windows knows it (FOLDERID_ProgramFiles).
pub fn program_files_dir() -> Option<PathBuf> {
    use std::os::windows::ffi::OsStringExt;
    use windows_sys::Win32::System::Com::CoTaskMemFree;
    use windows_sys::Win32::UI::Shell::{FOLDERID_ProgramFiles, SHGetKnownFolderPath, KF_FLAG_DEFAULT};
    unsafe {
        let mut p: windows_sys::core::PWSTR = std::ptr::null_mut();
        let hr = SHGetKnownFolderPath(&FOLDERID_ProgramFiles, KF_FLAG_DEFAULT as _, std::ptr::null_mut(), &mut p);
        let out = if hr == 0 && !p.is_null() {
            let len = (0..).take_while(|&i| *p.add(i) != 0).count();
            Some(PathBuf::from(std::ffi::OsString::from_wide(std::slice::from_raw_parts(p, len))))
        } else {
            None
        };
        CoTaskMemFree(p as _);
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ignores_programfiles_variable() {
        let real = program_files_dir().expect("folder");
        let fake = std::env::temp_dir().join("fake-program-files");
        let old = std::env::var_os("ProgramFiles");
        unsafe { std::env::set_var("ProgramFiles", &fake) };
        let got = program_files_dir();
        match old {
            Some(v) => unsafe { std::env::set_var("ProgramFiles", v) },
            None => unsafe { std::env::remove_var("ProgramFiles") },
        }
        assert_eq!(got, Some(real));
    }
}
