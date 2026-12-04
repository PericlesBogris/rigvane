//! Turns one register read into a `Reading`. Hardware access sits behind two
//! small traits so this logic can be tested without a driver.

use vitalpane_proto::{plausible, tctl_from_raw, Reading, Status};

/// SMN address of THM_TCON_CUR_TMP (current Tctl) on AMD family 17h–1Ah.
pub const THM_TCON_CUR_TMP: u32 = 0x0005_9800;

/// Reads a 32-bit register from the System Management Network.
pub trait SmnReader {
    fn read_smn(&mut self, addr: u32) -> Result<u32, String>;
}

/// The PCI config space lock shared with other monitoring tools.
pub trait BusLock {
    /// Run `f` holding the lock; `None` if it could not be taken in time.
    fn with_lock<T>(&self, timeout_ms: u32, f: impl FnOnce() -> T) -> Option<T>;
}

/// (family, model) from CPUID leaf 1 EAX.
pub fn decode_family_model(eax: u32) -> (u32, u32) {
    let base = (eax >> 8) & 0xF;
    let family = if base == 0xF { base + ((eax >> 20) & 0xFF) } else { base };
    let model = (((eax >> 16) & 0xF) << 4) | ((eax >> 4) & 0xF);
    (family, model)
}

/// CPUs the AMDFamily17 module accepts.
pub fn is_supported(vendor: &str, family: u32) -> bool {
    vendor == "AuthenticAMD" && (0x17..=0x1A).contains(&family)
}

/// What to publish when the bus was busy: the previous reading while it is
/// younger than `STALE_AFTER`, then an error, so a frozen value never shows.
/// `last` = previous published reading and its age.
pub fn held_reading(last: Option<(Reading, std::time::Duration)>) -> Reading {
    match last {
        Some((r, age)) if age < vitalpane_proto::STALE_AFTER => r,
        _ => Reading {
            version: env!("CARGO_PKG_VERSION").to_string(),
            status: Status::Error,
            cpu_c: None,
            detail: "Το PCI bus είναι κατειλημμένο από άλλο πρόγραμμα.".into(),
        },
    }
}

pub enum Sample {
    /// The bus was busy: keep the previous reading.
    Skip,
    Reading(Reading),
}

/// Take one sample. `reader` is `None` when PawnIO is not usable; the reading
/// then carries `no_backend` as its status.
pub fn sample(reader: Option<&mut dyn SmnReader>, lock: &impl BusLock, offset: f32, no_backend: Status) -> Sample {
    let mk = |status, cpu_c, detail: String| Reading {
        version: env!("CARGO_PKG_VERSION").to_string(),
        status,
        cpu_c,
        detail,
    };
    let Some(reader) = reader else {
        return Sample::Reading(mk(no_backend, None, String::new()));
    };
    let Some(raw) = lock.with_lock(10, || reader.read_smn(THM_TCON_CUR_TMP)) else {
        return Sample::Skip;
    };
    Sample::Reading(match raw {
        Err(e) => mk(Status::Error, None, e),
        Ok(raw) => {
            let t = tctl_from_raw(raw) + offset;
            if plausible(t) {
                mk(Status::Ok, Some(t), String::new())
            } else {
                mk(Status::Error, None, format!("τιμή εκτός ορίων: {t:.1}"))
            }
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    struct FakeReader(Result<u32, String>);
    impl SmnReader for FakeReader {
        fn read_smn(&mut self, addr: u32) -> Result<u32, String> {
            assert_eq!(addr, THM_TCON_CUR_TMP);
            self.0.clone()
        }
    }

    struct FakeLock {
        free: bool,
        held: Cell<bool>,
    }
    impl BusLock for FakeLock {
        fn with_lock<T>(&self, _timeout_ms: u32, f: impl FnOnce() -> T) -> Option<T> {
            if !self.free {
                return None;
            }
            self.held.set(true);
            let r = f();
            self.held.set(false);
            Some(r)
        }
    }
    fn free() -> FakeLock {
        FakeLock { free: true, held: Cell::new(false) }
    }

    fn reading(s: Sample) -> Reading {
        match s {
            Sample::Reading(r) => r,
            Sample::Skip => panic!("expected a reading"),
        }
    }

    fn ok_reading(t: f32) -> Reading {
        Reading { version: "1.0.0".into(), status: Status::Ok, cpu_c: Some(t), detail: String::new() }
    }
    #[test]
    fn held_reading_keeps_recent_value() {
        let r = held_reading(Some((ok_reading(50.0), std::time::Duration::from_secs(4))));
        assert_eq!(r.status, Status::Ok);
        assert_eq!(r.cpu_c, Some(50.0));
    }
    #[test]
    fn held_reading_expires_when_bus_stays_busy() {
        let r = held_reading(Some((ok_reading(50.0), std::time::Duration::from_secs(10))));
        assert_eq!(r.status, Status::Error);
        assert_eq!(r.cpu_c, None);
    }
    #[test]
    fn held_reading_without_previous() {
        let r = held_reading(None);
        assert_eq!(r.status, Status::Error);
        assert_eq!(r.cpu_c, None);
    }

    #[test]
    fn family_model_9950x3d() {
        assert_eq!(decode_family_model(0x00B4_0F40), (0x1A, 0x44));
    }
    #[test]
    fn family_model_zen2() {
        assert_eq!(decode_family_model(0x0087_0F10), (0x17, 0x71));
    }
    #[test]
    fn supported() {
        assert!(is_supported("AuthenticAMD", 0x1A));
        assert!(is_supported("AuthenticAMD", 0x17));
        assert!(!is_supported("AuthenticAMD", 0x16));
        assert!(!is_supported("AuthenticAMD", 0x1B));
        assert!(!is_supported("GenuineIntel", 0x1A));
    }
    #[test]
    fn sampler_reads_value() {
        let mut r = FakeReader(Ok(400 << 21));
        let s = reading(sample(Some(&mut r), &free(), 0.0, Status::NoPawnio));
        assert_eq!(s.status, Status::Ok);
        assert_eq!(s.cpu_c, Some(50.0));
        assert_eq!(s.version, env!("CARGO_PKG_VERSION"));
    }
    #[test]
    fn sampler_applies_offset() {
        let mut r = FakeReader(Ok(400 << 21));
        assert_eq!(reading(sample(Some(&mut r), &free(), -20.0, Status::NoPawnio)).cpu_c, Some(30.0));
    }
    #[test]
    fn sampler_rejects_implausible() {
        let mut r = FakeReader(Ok(0));
        let s = reading(sample(Some(&mut r), &free(), 0.0, Status::NoPawnio));
        assert_eq!(s.status, Status::Error);
        assert_eq!(s.cpu_c, None);
    }
    #[test]
    fn sampler_skips_when_bus_busy() {
        let mut r = FakeReader(Ok(400 << 21));
        let busy = FakeLock { free: false, held: Cell::new(false) };
        assert!(matches!(sample(Some(&mut r), &busy, 0.0, Status::NoPawnio), Sample::Skip));
    }
    #[test]
    fn sampler_reports_no_backend() {
        let s = reading(sample(None, &free(), 0.0, Status::NoPawnio));
        assert_eq!(s.status, Status::NoPawnio);
        assert_eq!(s.cpu_c, None);
    }
    #[test]
    fn sampler_reports_read_error() {
        let mut r = FakeReader(Err("x".into()));
        let s = reading(sample(Some(&mut r), &free(), 0.0, Status::NoPawnio));
        assert_eq!(s.status, Status::Error);
        assert_eq!(s.detail, "x");
    }
}
