//! CPU vendor, brand string and CPUID leaf 1.

/// (vendor, brand, CPUID leaf 1 EAX)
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
