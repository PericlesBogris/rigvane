//! Turns one register read into a `Reading`. Hardware access sits behind two
//! small traits so this logic can be tested without a driver.

use vitalpane_proto::{plausible, tctl_from_raw, ErrorCode, Reading, Status};

/// SMN address of THM_TCON_CUR_TMP (current Tctl) on AMD family 17h–1Ah.
pub const THM_TCON_CUR_TMP: u32 = 0x0005_9800;

/// Reads a 32-bit register from the System Management Network.
pub trait SmnReader {
    fn read_smn(&mut self, addr: u32) -> Result<u32, String>;
}

/// Reads a model-specific register of an Intel CPU.
pub trait MsrReader {
    fn read_msr(&mut self, msr: u32) -> Result<u64, String>;
}

/// One sample on an Intel CPU: the package temperature, or the current core's
/// on CPUs without a package sensor. `reader` is `None` when PawnIO is not
/// usable; the reading then carries `no_backend` as its status.
pub fn sample_intel(reader: Option<&mut dyn MsrReader>, no_backend: Status) -> Reading {
    use vitalpane_proto::cpu::{intel_temp, intel_tjmax, MSR_PACKAGE_THERM_STATUS, MSR_TEMPERATURE_TARGET, MSR_THERM_STATUS};
    let mk = |status, cpu_c, detail: String, code: Option<ErrorCode>| Reading {
        version: env!("CARGO_PKG_VERSION").to_string(),
        status,
        cpu_c,
        detail,
        code,
        ..Default::default()
    };
    let Some(reader) = reader else {
        return mk(no_backend, None, String::new(), None);
    };
    // Old CPUs lack the target register; they use 100 °C.
    let tjmax = reader.read_msr(MSR_TEMPERATURE_TARGET).map(intel_tjmax).unwrap_or(100.0);
    let package = reader.read_msr(MSR_PACKAGE_THERM_STATUS).ok().and_then(|v| intel_temp(tjmax, v, false)).filter(|t| plausible(*t));
    let t = match package {
        Some(t) => t,
        None => match reader.read_msr(MSR_THERM_STATUS) {
            Err(e) => return mk(Status::Error, None, e, Some(ErrorCode::ReadFailed)),
            Ok(v) => match intel_temp(tjmax, v, true) {
                Some(t) => t,
                None => return mk(Status::Error, None, "the CPU reports no valid temperature".into(), Some(ErrorCode::NoValidTemperature)),
            },
        },
    };
    if plausible(t) {
        mk(Status::Ok, Some(t), String::new(), None)
    } else {
        mk(Status::Error, None, format!("value out of range: {t:.1}"), Some(ErrorCode::OutOfRange))
    }
}

/// The PCI config space lock shared with other monitoring tools.
pub trait BusLock {
    /// Run `f` holding the lock; `None` if it could not be taken in time.
    fn with_lock<T>(&self, timeout_ms: u32, f: impl FnOnce() -> T) -> Option<T>;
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
            detail: "The PCI bus is held by another program.".into(),
            code: Some(ErrorCode::BusBusy),
            ..Default::default()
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
    let mk = |status, cpu_c, detail: String, code: Option<ErrorCode>| Reading {
        version: env!("CARGO_PKG_VERSION").to_string(),
        status,
        cpu_c,
        detail,
        code,
        ..Default::default()
    };
    let Some(reader) = reader else {
        return Sample::Reading(mk(no_backend, None, String::new(), None));
    };
    let Some(raw) = lock.with_lock(10, || reader.read_smn(THM_TCON_CUR_TMP)) else {
        return Sample::Skip;
    };
    Sample::Reading(match raw {
        Err(e) => mk(Status::Error, None, e, Some(ErrorCode::ReadFailed)),
        Ok(raw) => {
            let t = tctl_from_raw(raw) + offset;
            if plausible(t) {
                mk(Status::Ok, Some(t), String::new(), None)
            } else {
                mk(Status::Error, None, format!("value out of range: {t:.1}"), Some(ErrorCode::OutOfRange))
            }
        }
    })
}

/// CPU package power from the energy counter, between one call and the next.
pub struct PowerMeter {
    unit_msr: u32,
    energy_msr: u32,
    last: Option<(u32, std::time::Instant)>,
}

impl PowerMeter {
    pub fn new(kind: vitalpane_proto::cpu::CpuKind) -> Self {
        let (unit_msr, energy_msr) = vitalpane_proto::cpu::power_msrs(kind);
        Self { unit_msr, energy_msr, last: None }
    }

    /// Watts since the previous call; `None` on the first call and after a failed read.
    pub fn sample(&mut self, reader: &mut dyn MsrReader, now: std::time::Instant) -> Option<f32> {
        let read = reader.read_msr(self.unit_msr).and_then(|u| reader.read_msr(self.energy_msr).map(|e| (u, e as u32)));
        let Ok((unit, energy)) = read else {
            self.last = None;
            return None;
        };
        let prev = self.last.replace((energy, now));
        let (e0, t0) = prev?;
        vitalpane_proto::cpu::package_watts(e0, energy, vitalpane_proto::cpu::energy_unit(unit), now.duration_since(t0).as_secs_f64())
    }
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
        Reading { version: "1.0.0".into(), status: Status::Ok, cpu_c: Some(t), detail: String::new(), code: None, ..Default::default() }
    }

    #[test]
    fn every_error_says_what_went_wrong_with_a_code() {
        use vitalpane_proto::ErrorCode;
        // AMD: a failed read and an impossible value.
        let s = reading(sample(Some(&mut FakeReader(Err("smn failed".into()))), &free(), 0.0, Status::NoPawnio));
        assert_eq!((s.code, s.detail.as_str()), (Some(ErrorCode::ReadFailed), "smn failed"));
        let s = reading(sample(Some(&mut FakeReader(Ok(0))), &free(), 0.0, Status::NoPawnio));
        assert_eq!(s.code, Some(ErrorCode::OutOfRange));
        // Intel: a failed read and no valid temperature.
        assert_eq!(sample_intel(Some(&mut FakeMsr(vec![])), Status::NoPawnio).code, Some(ErrorCode::ReadFailed));
        let mut r = FakeMsr(vec![(0x1A2, 100 << 16), (0x19C, 60 << 16)]);
        assert_eq!(sample_intel(Some(&mut r), Status::NoPawnio).code, Some(ErrorCode::NoValidTemperature));
        // The bus held by another program for too long.
        assert_eq!(held_reading(None).code, Some(ErrorCode::BusBusy));
        // A good reading carries no code.
        assert_eq!(reading(sample(Some(&mut FakeReader(Ok(400 << 21))), &free(), 0.0, Status::NoPawnio)).code, None);
    }
    /// Answers from a table of (msr, value); anything else fails.
    struct FakeMsr(Vec<(u32, u64)>);
    impl MsrReader for FakeMsr {
        fn read_msr(&mut self, msr: u32) -> Result<u64, String> {
            self.0.iter().find(|(m, _)| *m == msr).map(|(_, v)| *v).ok_or_else(|| format!("msr 0x{msr:X} failed"))
        }
    }

    #[test]
    fn intel_reads_the_package_temperature() {
        let mut r = FakeMsr(vec![(0x1A2, 100 << 16), (0x1B1, 38 << 16), (0x19C, (1 << 31) | (60 << 16))]);
        let s = sample_intel(Some(&mut r), Status::NoPawnio);
        assert_eq!((s.status, s.cpu_c), (Status::Ok, Some(62.0)));
    }
    #[test]
    fn intel_falls_back_to_the_core_and_to_100_degrees() {
        // no target register, no package register
        let mut r = FakeMsr(vec![(0x19C, (1 << 31) | (60 << 16))]);
        assert_eq!(sample_intel(Some(&mut r), Status::NoPawnio).cpu_c, Some(40.0));
    }
    #[test]
    fn intel_reports_an_invalid_or_failed_reading() {
        let mut r = FakeMsr(vec![(0x1A2, 100 << 16), (0x19C, 60 << 16)]);
        let s = sample_intel(Some(&mut r), Status::NoPawnio);
        assert_eq!((s.status, s.cpu_c), (Status::Error, None));
        let mut r = FakeMsr(vec![]);
        let s = sample_intel(Some(&mut r), Status::NoPawnio);
        assert_eq!((s.status.clone(), s.detail.as_str()), (Status::Error, "msr 0x19C failed"));
        assert_eq!(sample_intel(None, Status::NoPawnio).status, Status::NoPawnio);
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

    #[test]
    fn power_meter_gives_watts_from_the_second_read_on() {
        use std::time::{Duration, Instant};
        use vitalpane_proto::cpu::CpuKind;
        let t0 = Instant::now();
        let mut m = PowerMeter::new(CpuKind::Intel);
        // ESU 14: 16384 steps per joule
        let mut r = FakeMsr(vec![(0x606, 0x0E00), (0x611, 1_000)]);
        assert_eq!(m.sample(&mut r, t0), None);
        r.0[1].1 = 1_000 + 16384 * 90;
        assert_eq!(m.sample(&mut r, t0 + Duration::from_secs(2)), Some(45.0));
        // a failed read forgets the previous value instead of averaging across the gap
        let mut broken = FakeMsr(vec![]);
        assert_eq!(m.sample(&mut broken, t0 + Duration::from_secs(4)), None);
        r.0[1].1 = 1_000 + 16384 * 200;
        assert_eq!(m.sample(&mut r, t0 + Duration::from_secs(6)), None);
    }
    #[test]
    fn power_meter_reads_the_amd_registers_on_amd() {
        use std::time::{Duration, Instant};
        use vitalpane_proto::cpu::CpuKind;
        let t0 = Instant::now();
        let mut m = PowerMeter::new(CpuKind::Amd17);
        let mut r = FakeMsr(vec![(0xC001_0299, 0x1000), (0xC001_029B, 0)]);
        m.sample(&mut r, t0);
        r.0[1].1 = 65536 * 30;
        assert_eq!(m.sample(&mut r, t0 + Duration::from_secs(1)), Some(30.0));
    }
}
