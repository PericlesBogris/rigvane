//! Which CPU this is, and whether VitalPane Sensor can read its temperature.

/// (family, model) from CPUID leaf 1 EAX.
pub fn decode_family_model(eax: u32) -> (u32, u32) {
    let base = (eax >> 8) & 0xF;
    let family = if base == 0xF { base + ((eax >> 20) & 0xFF) } else { base };
    let model = (((eax >> 16) & 0xF) << 4) | ((eax >> 4) & 0xF);
    (family, model)
}

/// How VitalPane Sensor reads a CPU's temperature.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum CpuKind {
    /// AMD family 17h to 1Ah, through the AMDFamily17 module.
    Amd17,
    /// Intel Core and newer (family 6, and 18 and up), through the IntelMSR module.
    Intel,
}

pub fn cpu_kind(vendor: &str, family: u32) -> Option<CpuKind> {
    match vendor {
        "AuthenticAMD" if (0x17..=0x1A).contains(&family) => Some(CpuKind::Amd17),
        // Family 15 (Pentium 4) has no digital temperature sensor.
        "GenuineIntel" if family == 6 || family >= 0x12 => Some(CpuKind::Intel),
        _ => None,
    }
}

/// CPUs the sensor can read.
pub fn is_supported(vendor: &str, family: u32) -> bool {
    cpu_kind(vendor, family).is_some()
}

/// Intel MSRs the sensor reads.
pub const MSR_TEMPERATURE_TARGET: u32 = 0x1A2;
pub const MSR_PACKAGE_THERM_STATUS: u32 = 0x1B1;
pub const MSR_THERM_STATUS: u32 = 0x19C;

/// TjMax in °C from MSR_TEMPERATURE_TARGET (bits 23:16); 100 when the CPU does not say.
pub fn intel_tjmax(target: u64) -> f32 {
    match (target >> 16) & 0xFF {
        0 => 100.0,
        t => t as f32,
    }
}

/// Temperature from IA32_THERM_STATUS or IA32_PACKAGE_THERM_STATUS: the digital
/// readout (bits 22:16) is how far below TjMax the CPU is. `None` when the
/// register says the reading is not valid (bit 31; the package register has no
/// such bit and always counts).
pub fn intel_temp(tjmax: f32, status: u64, has_valid_bit: bool) -> Option<f32> {
    if has_valid_bit && status & (1 << 31) == 0 {
        return None;
    }
    Some(tjmax - ((status >> 16) & 0x7F) as f32)
}
/// Registers for CPU package power ("RAPL"): (power unit, package energy counter).
pub fn power_msrs(kind: CpuKind) -> (u32, u32) {
    match kind {
        CpuKind::Intel => (0x606, 0x611),
        CpuKind::Amd17 => (0xC001_0299, 0xC001_029B),
    }
}

/// Joules per step of the energy counter: bits 12:8 of the power unit register
/// give it as 1/2^n J.
pub fn energy_unit(unit_reg: u64) -> f64 {
    1.0 / (1u64 << ((unit_reg >> 8) & 0x1F)) as f64
}

/// Average package power between two reads of the 32-bit energy counter, which
/// wraps around. `None` when no time passed or the value is not believable.
pub fn package_watts(prev: u32, now: u32, unit: f64, secs: f64) -> Option<f32> {
    if secs <= 0.0 {
        return None;
    }
    let w = now.wrapping_sub(prev) as f64 * unit / secs;
    (w.is_finite() && (0.0..1000.0).contains(&w)).then_some(w as f32)
}


/// True on this PC's CPU.
#[cfg(target_arch = "x86_64")]
pub fn this_cpu_supported() -> bool {
    this_cpu_kind().is_some()
}

/// This PC's CPU, when the sensor can read it.
#[cfg(target_arch = "x86_64")]
pub fn this_cpu_kind() -> Option<CpuKind> {
    let (vendor, _, eax) = cpu_identity();
    cpu_kind(&vendor, decode_family_model(eax).0)
}


/// (vendor, brand, CPUID leaf 1 EAX)
#[cfg(target_arch = "x86_64")]
pub fn cpu_identity() -> (String, String, u32) {
    use std::arch::x86_64::__cpuid;
    let v = __cpuid(0);
    let mut vendor = Vec::with_capacity(12);
    for r in [v.ebx, v.edx, v.ecx] {
        vendor.extend_from_slice(&r.to_le_bytes());
    }
    let eax1 = __cpuid(1).eax;
    let mut brand = Vec::with_capacity(48);
    if __cpuid(0x8000_0000).eax >= 0x8000_0004 {
        for leaf in 0x8000_0002u32..=0x8000_0004 {
            let r = __cpuid(leaf);
            for x in [r.eax, r.ebx, r.ecx, r.edx] {
                brand.extend_from_slice(&x.to_le_bytes());
            }
        }
    }
    let s = |b: &[u8]| String::from_utf8_lossy(b).trim_matches(char::from(0)).trim().to_string();
    (s(&vendor), s(&brand), eax1)
}

#[cfg(test)]
mod tests {
    use super::*;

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
        assert!(!is_supported("HygonGenuine", 0x18));
    }
    #[test]
    fn kinds() {
        assert_eq!(cpu_kind("AuthenticAMD", 0x19), Some(CpuKind::Amd17));
        assert_eq!(cpu_kind("GenuineIntel", 6), Some(CpuKind::Intel));
        assert_eq!(cpu_kind("GenuineIntel", 0x13), Some(CpuKind::Intel));
        assert_eq!(cpu_kind("GenuineIntel", 5), None);
        assert_eq!(cpu_kind("GenuineIntel", 15), None);
    }
    #[test]
    fn energy_unit_from_the_power_unit_register() {
        // Intel default: ESU 14 (61 uJ); AMD Zen: ESU 16 (15.3 uJ). Other fields do not matter.
        assert_eq!(energy_unit(0x000A_0E03), 1.0 / 16384.0);
        assert_eq!(energy_unit(0x000A_1003), 1.0 / 65536.0);
    }
    #[test]
    fn package_watts_from_two_counter_reads() {
        let unit = 1.0 / 16384.0;
        // 65 J in 2 s
        assert_eq!(package_watts(1000, 1000 + 65 * 16384 * 2, unit, 2.0), Some(65.0));
        // the 32-bit counter wraps
        assert_eq!(package_watts(u32::MAX - 16383, 16384, unit, 1.0), Some(2.0));
        // no time passed, or nonsense: no value
        assert_eq!(package_watts(0, 100, unit, 0.0), None);
        assert_eq!(package_watts(0, u32::MAX / 2, unit, 0.001), None);
    }
    #[test]
    fn power_registers_per_cpu_kind() {
        assert_eq!(power_msrs(CpuKind::Intel), (0x606, 0x611));
        assert_eq!(power_msrs(CpuKind::Amd17), (0xC001_0299, 0xC001_029B));
    }
    #[test]
    fn intel_tjmax_from_the_target_register() {
        assert_eq!(intel_tjmax(100 << 16), 100.0);
        assert_eq!(intel_tjmax((90 << 16) | 0xFF00_0000_0000 | 0x3F00_0000), 90.0);
        assert_eq!(intel_tjmax(0), 100.0);
    }
    #[test]
    fn intel_temperature_is_tjmax_minus_the_readout() {
        // readout 45 below a TjMax of 100, valid bit set
        assert_eq!(intel_temp(100.0, (1 << 31) | (45 << 16), true), Some(55.0));
        // other bits (status flags, resolution) do not disturb it
        assert_eq!(intel_temp(105.0, (1 << 31) | (0x8 << 27) | (20 << 16) | 0xFFFF, true), Some(85.0));
        // core register without the valid bit: no reading
        assert_eq!(intel_temp(100.0, 45 << 16, true), None);
        // package register has no valid bit
        assert_eq!(intel_temp(100.0, 45 << 16, false), Some(55.0));
    }
}
