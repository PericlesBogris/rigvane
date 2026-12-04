//! `Global\Access_PCI`: the mutex monitoring tools (LibreHardwareMonitor and
//! others) hold around PCI config space access, so SMN reads do not interleave.

use std::ffi::c_void;

use windows_sys::Win32::Foundation::{CloseHandle, LocalFree, HANDLE, WAIT_ABANDONED, WAIT_OBJECT_0};
use windows_sys::Win32::Security::Authorization::{ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1};
use windows_sys::Win32::Security::SECURITY_ATTRIBUTES;
use windows_sys::Win32::System::Threading::{CreateMutexW, ReleaseMutex, WaitForSingleObject};

use crate::BusLock;

pub struct PciMutex(HANDLE);

unsafe impl Send for PciMutex {}
unsafe impl Sync for PciMutex {}

fn w(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

impl PciMutex {
    /// Create or open the shared mutex (everyone may use it, like other tools create it).
    pub fn new() -> Option<Self> {
        unsafe {
            let mut sd: *mut c_void = std::ptr::null_mut();
            if ConvertStringSecurityDescriptorToSecurityDescriptorW(
                w("D:(A;;GA;;;WD)").as_ptr(),
                SDDL_REVISION_1,
                &mut sd,
                std::ptr::null_mut(),
            ) == 0
            {
                return None;
            }
            let sa = SECURITY_ATTRIBUTES {
                nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
                lpSecurityDescriptor: sd,
                bInheritHandle: 0,
            };
            let h = CreateMutexW(&sa, 0, w(r"Global\Access_PCI").as_ptr());
            LocalFree(sd);
            (!h.is_null()).then_some(Self(h))
        }
    }
}

impl BusLock for PciMutex {
    fn with_lock<T>(&self, timeout_ms: u32, f: impl FnOnce() -> T) -> Option<T> {
        let r = unsafe { WaitForSingleObject(self.0, timeout_ms) };
        if r != WAIT_OBJECT_0 && r != WAIT_ABANDONED {
            return None;
        }
        let out = f();
        unsafe { ReleaseMutex(self.0) };
        Some(out)
    }
}

impl Drop for PciMutex {
    fn drop(&mut self) {
        unsafe { CloseHandle(self.0) };
    }
}
