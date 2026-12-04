//! Which CPU this is, and whether VitalPane Sensor can read its temperature.

/// (family, model) from CPUID leaf 1 EAX.
pub fn decode_family_model(eax: u32) -> (u32, u32) {
    let base = (eax >> 8) & 0xF;
    let family = if base == 0xF { base + ((eax >> 20) & 0xFF) } else { base };
    let model = (((eax >> 16) & 0xF) << 4) | ((eax >> 4) & 0xF);
    (family, model)
}

/// CPUs the AMDFamily17 module accepts (AMD family 17h to 1Ah).
pub fn is_supported(vendor: &str, family: u32) -> bool {
    vendor == "AuthenticAMD" && (0x17..=0x1A).contains(&family)
}

/// True on this PC's CPU.
#[cfg(target_arch = "x86_64")]
pub fn this_cpu_supported() -> bool {
    let (vendor, _, eax) = cpu_identity();
    is_supported(&vendor, decode_family_model(eax).0)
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
        assert!(!is_supported("GenuineIntel", 0x1A));
    }
}
