//! PawnIO access through the installed PawnIOLib.dll.

use std::ffi::c_void;
use std::path::{Path, PathBuf};

use windows_sys::Win32::Foundation::{FreeLibrary, HMODULE};
use windows_sys::Win32::System::LibraryLoader::{
    GetProcAddress, LoadLibraryExW, LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR, LOAD_LIBRARY_SEARCH_SYSTEM32,
};

use crate::{MsrReader, SmnReader};

type Handle = *mut c_void;
type HResult = i32;
type OpenFn = unsafe extern "system" fn(*mut Handle) -> HResult;
type LoadFn = unsafe extern "system" fn(Handle, *const u8, usize) -> HResult;
type ExecFn = unsafe extern "system" fn(Handle, *const u8, *const u64, usize, *mut u64, usize, *mut usize) -> HResult;
type CloseFn = unsafe extern "system" fn(Handle) -> HResult;

/// Where PawnIOLib.dll is installed, if PawnIO is installed.
pub fn pawnio_dll_path() -> Option<PathBuf> {
    use winreg::enums::HKEY_LOCAL_MACHINE;
    let from_registry = winreg::RegKey::predef(HKEY_LOCAL_MACHINE)
        .open_subkey(r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\PawnIO")
        .and_then(|k| k.get_value::<String, _>("InstallLocation"))
        .ok()
        .filter(|s| !s.trim().is_empty())
        .map(PathBuf::from);
    let dir = from_registry.or_else(|| vitalpane_proto::program_files_dir().map(|p| p.join("PawnIO")))?;
    let dll = dir.join("PawnIOLib.dll");
    dll.is_file().then_some(dll)
}

/// An open PawnIO executor with one module loaded (AMDFamily17 or IntelMSR).
pub struct PawnIo {
    lib: HMODULE,
    handle: Handle,
    exec: ExecFn,
    close: CloseFn,
}

// The handle is only used from the sampling thread.
unsafe impl Send for PawnIo {}

fn wide(p: &Path) -> Vec<u16> {
    use std::os::windows::ffi::OsStrExt;
    p.as_os_str().encode_wide().chain(std::iter::once(0)).collect()
}

impl PawnIo {
    pub fn open(dll: &Path, module: &[u8]) -> Result<Self, String> {
        unsafe {
            // Its dependencies only from its own folder and System32.
            let flags = LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_SYSTEM32;
            let lib = LoadLibraryExW(wide(dll).as_ptr(), std::ptr::null_mut(), flags);
            if lib.is_null() {
                return Err(format!("could not load {}", dll.display()));
            }
            let get = |name: &[u8]| GetProcAddress(lib, name.as_ptr());
            let (Some(open), Some(load), Some(exec), Some(close)) =
                (get(b"pawnio_open\0"), get(b"pawnio_load\0"), get(b"pawnio_execute\0"), get(b"pawnio_close\0"))
            else {
                FreeLibrary(lib);
                return Err("PawnIOLib.dll lacks the expected functions".into());
            };
            let open: OpenFn = std::mem::transmute(open);
            let load: LoadFn = std::mem::transmute(load);
            let exec: ExecFn = std::mem::transmute(exec);
            let close: CloseFn = std::mem::transmute(close);

            let mut handle: Handle = std::ptr::null_mut();
            let hr = open(&mut handle);
            if hr < 0 {
                FreeLibrary(lib);
                return Err(format!("pawnio_open 0x{hr:08X}"));
            }
            let hr = load(handle, module.as_ptr(), module.len());
            if hr < 0 {
                close(handle);
                FreeLibrary(lib);
                return Err(format!("pawnio_load 0x{hr:08X}"));
            }
            Ok(Self { lib, handle, exec, close })
        }
    }
}

impl PawnIo {
    /// Call a module function that takes one value and returns one. `name` ends in NUL.
    fn read_one(&mut self, name: &'static [u8], arg: u64) -> Result<u64, String> {
        let label = || String::from_utf8_lossy(&name[..name.len() - 1]).into_owned();
        let input = [arg];
        let mut out = [0u64; 1];
        let mut n = 0usize;
        let hr = unsafe { (self.exec)(self.handle, name.as_ptr(), input.as_ptr(), 1, out.as_mut_ptr(), 1, &mut n) };
        if hr < 0 {
            return Err(format!("{} 0x{hr:08X}", label()));
        }
        if n < 1 {
            return Err(format!("{}: no value", label()));
        }
        Ok(out[0])
    }
}

impl SmnReader for PawnIo {
    fn read_smn(&mut self, addr: u32) -> Result<u32, String> {
        self.read_one(b"ioctl_read_smn\0", addr as u64).map(|v| v as u32)
    }
}

/// Only ever reads: the sensor never calls the module's write function.
impl MsrReader for PawnIo {
    fn read_msr(&mut self, msr: u32) -> Result<u64, String> {
        self.read_one(b"ioctl_read_msr\0", msr as u64)
    }
}

impl Drop for PawnIo {
    fn drop(&mut self) {
        unsafe {
            (self.close)(self.handle);
            FreeLibrary(self.lib);
        }
    }
}
