//! A setting that must not sit in the settings file as plain text (a bot token,
//! a webhook address). It is stored encrypted with Windows DPAPI for the
//! current user, so the file is useless when copied to another account or PC.

use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::sync::atomic::{AtomicBool, Ordering};

#[derive(Clone, Default, PartialEq, Eq)]
pub struct Secret(pub String);

impl Secret {
    pub fn is_set(&self) -> bool {
        !self.0.trim().is_empty()
    }
    pub fn get(&self) -> &str {
        self.0.trim()
    }
}

/// Never shows the value in logs or debug output.
impl std::fmt::Debug for Secret {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(if self.is_set() { "Secret(***)" } else { "Secret(empty)" })
    }
}

const PREFIX: &str = "dpapi:";

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

fn unhex(s: &str) -> Option<Vec<u8>> {
    if s.len() % 2 != 0 {
        return None;
    }
    (0..s.len()).step_by(2).map(|i| u8::from_str_radix(s.get(i..i + 2)?, 16).ok()).collect()
}

/// Stored text of the last few values. DPAPI salts every encryption, so without
/// this an unchanged secret would come out different on every save and the
/// settings file would be rewritten each time eframe saves (every 5 s).
static SEALED: std::sync::Mutex<Vec<(String, String)>> = std::sync::Mutex::new(Vec::new());
const SEALED_MAX: usize = 16;

fn remember(plain: &str, stored: &str) {
    if let Ok(mut v) = SEALED.lock() {
        v.retain(|(p, _)| p != plain);
        v.push((plain.to_string(), stored.to_string()));
        if v.len() > SEALED_MAX {
            v.remove(0);
        }
    }
}

fn recall(plain: &str) -> Option<String> {
    SEALED.lock().ok()?.iter().find(|(p, _)| p == plain).map(|(_, s)| s.clone())
}

impl Serialize for Secret {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        if !self.is_set() {
            return s.serialize_str("");
        }
        if let Some(stored) = recall(&self.0) {
            return s.serialize_str(&stored);
        }
        s.serialize_str(&seal_with(&self.0, protect, &SEAL_FAILED))
    }
}

static SEAL_FAILED: AtomicBool = AtomicBool::new(false);

/// Whether the last secret could not be encrypted, so it was not saved.
pub fn seal_failed() -> bool {
    SEAL_FAILED.load(Ordering::Relaxed)
}

/// The stored text for `plain`. If encryption is unavailable the value is left
/// out rather than written in clear, and `failed` says so.
fn seal_with(plain: &str, protect: impl Fn(&[u8]) -> Option<Vec<u8>>, failed: &AtomicBool) -> String {
    match protect(plain.as_bytes()) {
        Some(b) => {
            failed.store(false, Ordering::Relaxed);
            let stored = format!("{PREFIX}{}", hex(&b));
            remember(plain, &stored);
            stored
        }
        None => {
            failed.store(true, Ordering::Relaxed);
            String::new()
        }
    }
}

impl<'de> Deserialize<'de> for Secret {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let s = String::deserialize(d)?;
        // Anything that does not decrypt (another user, another PC) reads as empty.
        let plain = match s.strip_prefix(PREFIX) {
            Some(h) => unhex(h).and_then(|b| unprotect(&b)).and_then(|b| String::from_utf8(b).ok()).unwrap_or_default(),
            None => String::new(),
        };
        if !plain.trim().is_empty() {
            remember(&plain, &s);
        }
        Ok(Secret(plain))
    }
}

#[cfg(windows)]
fn dpapi(data: &[u8], encrypt: bool) -> Option<Vec<u8>> {
    use windows_sys::Win32::Foundation::LocalFree;
    use windows_sys::Win32::Security::Cryptography::{CryptProtectData, CryptUnprotectData, CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB};
    let input = CRYPT_INTEGER_BLOB { cbData: data.len() as u32, pbData: data.as_ptr() as *mut u8 };
    let mut out = CRYPT_INTEGER_BLOB { cbData: 0, pbData: std::ptr::null_mut() };
    let ok = unsafe {
        if encrypt {
            CryptProtectData(&input, std::ptr::null(), std::ptr::null(), std::ptr::null(), std::ptr::null(), CRYPTPROTECT_UI_FORBIDDEN, &mut out)
        } else {
            CryptUnprotectData(&input, std::ptr::null_mut(), std::ptr::null(), std::ptr::null(), std::ptr::null(), CRYPTPROTECT_UI_FORBIDDEN, &mut out)
        }
    };
    if ok == 0 || out.pbData.is_null() {
        return None;
    }
    let v = unsafe { std::slice::from_raw_parts(out.pbData, out.cbData as usize).to_vec() };
    unsafe { LocalFree(out.pbData as _) };
    Some(v)
}

#[cfg(windows)]
fn protect(data: &[u8]) -> Option<Vec<u8>> {
    dpapi(data, true)
}
#[cfg(windows)]
fn unprotect(data: &[u8]) -> Option<Vec<u8>> {
    dpapi(data, false)
}
#[cfg(not(windows))]
fn protect(_: &[u8]) -> Option<Vec<u8>> {
    None
}
#[cfg(not(windows))]
fn unprotect(_: &[u8]) -> Option<Vec<u8>> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stored_encrypted_and_read_back() {
        let s = Secret("123456:ABC-token".into());
        let text = ron::to_string(&s).unwrap();
        assert!(text.starts_with("\"dpapi:") && !text.contains("ABC-token"), "{text}");
        assert_eq!(ron::from_str::<Secret>(&text).unwrap(), s);
    }
    #[test]
    fn a_secret_windows_cannot_encrypt_is_reported_not_written() {
        let failed = AtomicBool::new(false);
        // Never written in clear, and the failure is remembered for the settings page.
        assert_eq!(seal_with("tok-1", |_| None, &failed), "");
        assert!(failed.load(Ordering::Relaxed));
        // A later success clears it.
        assert!(seal_with("tok-2", |b| Some(b.to_vec()), &failed).starts_with(PREFIX));
        assert!(!failed.load(Ordering::Relaxed));
    }
    #[test]
    fn an_unchanged_secret_is_saved_as_the_same_text() {
        // The settings are saved every few seconds; a fresh ciphertext each time
        // would make every save look like a change and rewrite the file.
        let s = Secret("987654:unchanged-token".into());
        let a = ron::to_string(&s).unwrap();
        assert_eq!(ron::to_string(&s).unwrap(), a);
        // The text read from the file is reused too.
        let read: Secret = ron::from_str(&a).unwrap();
        assert_eq!(ron::to_string(&read).unwrap(), a);
        // A changed value gets new text.
        assert_ne!(ron::to_string(&Secret("987654:other-token".into())).unwrap(), a);
    }
    #[test]
    fn empty_damaged_or_plain_values_read_as_empty() {
        assert_eq!(ron::to_string(&Secret::default()).unwrap(), "\"\"");
        for bad in ["\"\"", "\"dpapi:zz\"", "\"dpapi:0102\"", "\"plain-token\""] {
            assert!(!ron::from_str::<Secret>(bad).unwrap().is_set(), "{bad}");
        }
    }
    #[test]
    fn debug_output_hides_the_value() {
        assert_eq!(format!("{:?}", Secret("abc".into())), "Secret(***)");
    }
}
