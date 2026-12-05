//! GPU usage, memory and temperature. NVIDIA cards go through NVML (which also
//! gives temperature and power). Every other card (AMD, Intel) is read from
//! Windows' own GPU performance counters, the ones Task Manager uses.

use std::collections::HashMap;

use crate::sys::GpuSnap;

/// A display adapter as DXGI reports it.
#[derive(Clone, Debug, PartialEq)]
pub struct Adapter {
    pub name: String,
    /// PCI vendor: 0x10DE NVIDIA, 0x1002 AMD, 0x8086 Intel.
    pub vendor: u32,
    pub dedicated: u64,
    pub shared: u64,
    pub software: bool,
    pub luid_high: i32,
    pub luid_low: u32,
}

/// The adapter's name in the performance counters, lower case.
pub fn luid_key(high: i32, low: u32) -> String {
    format!("luid_0x{high:08x}_0x{low:08x}")
}

/// The real card with the most memory of its own (a laptop's discrete GPU
/// rather than its integrated one). `prefer_vendor`: the card NVML reports on,
/// so both sources describe the same card.
pub fn pick_adapter(list: &[Adapter], prefer_vendor: Option<u32>) -> Option<&Adapter> {
    let real = || list.iter().filter(|a| !a.software);
    prefer_vendor
        .and_then(|v| real().filter(|a| a.vendor == v).max_by_key(|a| (a.dedicated, a.shared)))
        .or_else(|| real().max_by_key(|a| (a.dedicated, a.shared)))
}

/// Cards with little memory of their own (integrated ones) live in shared memory.
pub fn uses_shared_memory(a: &Adapter) -> bool {
    a.dedicated < 512 * 1024 * 1024
}

fn field<'a>(name: &'a str, tag: &str) -> Option<&'a str> {
    let rest = &name[name.find(tag)? + tag.len()..];
    Some(rest.split('_').next().unwrap_or(rest))
}

/// Usage per engine and per process, for one adapter.
/// `rows`: counter instance name and its utilization percentage.
fn by_engine_and_pid<'a>(rows: impl Iterator<Item = (&'a str, f32)>, key: &str) -> (HashMap<String, f32>, HashMap<u32, HashMap<String, f32>>) {
    let mut engines: HashMap<String, f32> = HashMap::new();
    let mut pids: HashMap<u32, HashMap<String, f32>> = HashMap::new();
    for (name, pct) in rows {
        let name = name.to_ascii_lowercase();
        if !name.contains(key) {
            continue;
        }
        // One engine is "eng_3_engtype_videodecode": a card can have several of a type.
        let Some(i) = name.find("_eng_") else { continue };
        let engine = name[i + 1..].to_string();
        *engines.entry(engine.clone()).or_default() += pct;
        if let Some(pid) = field(&name, "pid_").and_then(|p| p.parse().ok()) {
            *pids.entry(pid).or_default().entry(engine).or_default() += pct;
        }
    }
    (engines, pids)
}

fn busiest(engines: &HashMap<String, f32>) -> f32 {
    engines.values().cloned().fold(0.0, f32::max).clamp(0.0, 100.0)
}

/// Load of the adapter: its busiest engine, as Task Manager shows it.
pub fn engine_usage<'a>(rows: impl Iterator<Item = (&'a str, f32)>, key: &str) -> f32 {
    busiest(&by_engine_and_pid(rows, key).0)
}

/// The `n` processes using the adapter most: (pid, percent), busiest first.
pub fn top_pids<'a>(rows: impl Iterator<Item = (&'a str, f32)>, key: &str, n: usize) -> Vec<(u32, f32)> {
    let mut v: Vec<(u32, f32)> = by_engine_and_pid(rows, key).1.iter().map(|(pid, e)| (*pid, busiest(e))).filter(|(_, p)| *p >= 0.5).collect();
    v.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
    v.truncate(n);
    v
}

/// Shorter card name for the widget.
pub fn short_name(name: &str) -> String {
    let mut s = name.to_string();
    for cut in ["NVIDIA ", "GeForce ", "AMD ", "Intel(R) ", "(TM)", "(R)", " Graphics"] {
        s = s.replace(cut, "");
    }
    s.trim().to_string()
}

#[cfg(windows)]
mod imp {
    use super::*;
    use nvml_wrapper::enum_wrappers::device::TemperatureSensor;
    use nvml_wrapper::Nvml;

    pub fn adapters() -> Vec<Adapter> {
        use std::ffi::c_void;
        use windows_sys::core::GUID;
        // windows-sys leaves DXGI out (it is a COM API), so the two pieces used
        // here are declared by hand.
        #[repr(C)]
        #[allow(non_snake_case, non_camel_case_types, dead_code)]
        struct DXGI_ADAPTER_DESC1 {
            Description: [u16; 128],
            VendorId: u32,
            DeviceId: u32,
            SubSysId: u32,
            Revision: u32,
            DedicatedVideoMemory: usize,
            DedicatedSystemMemory: usize,
            SharedSystemMemory: usize,
            LuidLow: u32,
            LuidHigh: i32,
            Flags: u32,
        }
        const DXGI_ADAPTER_FLAG_SOFTWARE: u32 = 2;
        #[link(name = "dxgi")]
        extern "system" {
            fn CreateDXGIFactory1(riid: *const GUID, factory: *mut *mut c_void) -> i32;
        }
        const IID_IDXGIFACTORY1: GUID = GUID::from_u128(0x770aae78_f26f_4dba_a829_253c83d1b387);
        type EnumAdapters1 = unsafe extern "system" fn(*mut c_void, u32, *mut *mut c_void) -> i32;
        type GetDesc1 = unsafe extern "system" fn(*mut c_void, *mut DXGI_ADAPTER_DESC1) -> i32;
        type Release = unsafe extern "system" fn(*mut c_void) -> u32;
        // COM method `index` of `obj` (vtable slot).
        unsafe fn slot(obj: *mut c_void, index: usize) -> *const c_void {
            *(*(obj as *const *const *const c_void)).add(index)
        }
        let mut out = Vec::new();
        unsafe {
            let mut factory: *mut c_void = std::ptr::null_mut();
            if CreateDXGIFactory1(&IID_IDXGIFACTORY1, &mut factory) < 0 || factory.is_null() {
                return out;
            }
            // IDXGIFactory1::EnumAdapters1 is slot 12, IDXGIAdapter1::GetDesc1 slot 10, Release slot 2.
            let enum_adapters: EnumAdapters1 = std::mem::transmute(slot(factory, 12));
            for i in 0..16 {
                let mut adapter: *mut c_void = std::ptr::null_mut();
                if enum_adapters(factory, i, &mut adapter) < 0 || adapter.is_null() {
                    break;
                }
                let get_desc: GetDesc1 = std::mem::transmute(slot(adapter, 10));
                let mut d: DXGI_ADAPTER_DESC1 = std::mem::zeroed();
                if get_desc(adapter, &mut d) >= 0 {
                    let len = d.Description.iter().position(|c| *c == 0).unwrap_or(d.Description.len());
                    out.push(Adapter {
                        name: String::from_utf16_lossy(&d.Description[..len]),
                        vendor: d.VendorId,
                        dedicated: d.DedicatedVideoMemory as u64,
                        shared: d.SharedSystemMemory as u64,
                        software: d.Flags & DXGI_ADAPTER_FLAG_SOFTWARE != 0,
                        luid_high: d.LuidHigh,
                        luid_low: d.LuidLow,
                    });
                }
                let release: Release = std::mem::transmute(slot(adapter, 2));
                release(adapter);
            }
            let release: Release = std::mem::transmute(slot(factory, 2));
            release(factory);
        }
        out
    }

    /// Any card, through Windows' GPU performance counters (PDH).
    pub struct Counters {
        adapter: Adapter,
        key: String,
        query: isize,
        engine: isize,
        dedicated: isize,
        shared: isize,
        /// Latest "GPU Engine" rows: instance name, utilization percent.
        engines: Vec<(String, f32)>,
        memory: Option<(u64, u64)>,
    }

    // Used from the sampling thread only.
    unsafe impl Send for Counters {}

    impl Drop for Counters {
        fn drop(&mut self) {
            unsafe { windows_sys::Win32::System::Performance::PdhCloseQuery(self.query as _) };
        }
    }

    /// Every instance of a counter: (instance name, value).
    fn read_all(counter: isize) -> Vec<(String, f64)> {
        use windows_sys::Win32::System::Performance::{PdhGetFormattedCounterArrayW, PDH_FMT_COUNTERVALUE_ITEM_W, PDH_FMT_DOUBLE};
        const PDH_MORE_DATA: u32 = 0x8000_07D2;
        let mut out = Vec::new();
        unsafe {
            let (mut size, mut count) = (0u32, 0u32);
            if PdhGetFormattedCounterArrayW(counter as _, PDH_FMT_DOUBLE, &mut size, &mut count, std::ptr::null_mut()) != PDH_MORE_DATA || size == 0 {
                return out;
            }
            // u64 storage keeps the items aligned; the names live in the same buffer.
            let mut buf = vec![0u64; (size as usize).div_ceil(8) + 1];
            let items = buf.as_mut_ptr() as *mut PDH_FMT_COUNTERVALUE_ITEM_W;
            if PdhGetFormattedCounterArrayW(counter as _, PDH_FMT_DOUBLE, &mut size, &mut count, items) != 0 {
                return out;
            }
            for i in 0..count as usize {
                let it = &*items.add(i);
                if it.FmtValue.CStatus > 1 || it.szName.is_null() {
                    continue;
                }
                let mut len = 0;
                while *it.szName.add(len) != 0 {
                    len += 1;
                }
                let name = String::from_utf16_lossy(std::slice::from_raw_parts(it.szName, len));
                out.push((name, it.FmtValue.Anonymous.doubleValue));
            }
        }
        out
    }

    impl Counters {
        pub fn new(prefer_vendor: Option<u32>) -> Option<Self> {
            use windows_sys::Win32::System::Performance::{PdhAddEnglishCounterW, PdhCollectQueryData, PdhOpenQueryW};
            let adapter = pick_adapter(&adapters(), prefer_vendor)?.clone();
            let key = luid_key(adapter.luid_high, adapter.luid_low);
            let w = |s: &str| s.encode_utf16().chain(std::iter::once(0)).collect::<Vec<u16>>();
            unsafe {
                let mut query = std::mem::zeroed();
                if PdhOpenQueryW(std::ptr::null(), 0, &mut query) != 0 {
                    return None;
                }
                let mut me = Self { adapter, key, query: query as isize, engine: 0, dedicated: 0, shared: 0, engines: Vec::new(), memory: None };
                let add = |path: &str| {
                    let mut c = std::mem::zeroed();
                    (PdhAddEnglishCounterW(query, w(path).as_ptr(), 0, &mut c) == 0).then_some(c as isize)
                };
                me.engine = add(r"\GPU Engine(*)\Utilization Percentage")?;
                me.dedicated = add(r"\GPU Adapter Memory(*)\Dedicated Usage").unwrap_or(0);
                me.shared = add(r"\GPU Adapter Memory(*)\Shared Usage").unwrap_or(0);
                PdhCollectQueryData(query); // baseline: usage needs two samples
                Some(me)
            }
        }
        /// Take a new sample. Call about once per tick: usage is the average since the last call.
        pub fn refresh(&mut self) {
            use windows_sys::Win32::System::Performance::PdhCollectQueryData;
            if unsafe { PdhCollectQueryData(self.query as _) } != 0 {
                self.engines.clear();
                self.memory = None;
                return;
            }
            self.engines = read_all(self.engine).into_iter().map(|(n, v)| (n, v as f32)).collect();
            let mine = |counter: isize| read_all(counter).into_iter().find(|(n, _)| n.to_ascii_lowercase().contains(&self.key)).map(|(_, v)| v as u64);
            self.memory = mine(self.dedicated).map(|d| (d, mine(self.shared).unwrap_or(0)));
        }
        fn rows(&self) -> impl Iterator<Item = (&str, f32)> {
            self.engines.iter().map(|(n, v)| (n.as_str(), *v))
        }
        pub fn top(&self, n: usize) -> Vec<(u32, f32)> {
            top_pids(self.rows(), &self.key, n)
        }
        pub fn sample(&self) -> GpuSnap {
            let shared = uses_shared_memory(&self.adapter);
            GpuSnap {
                name: short_name(&self.adapter.name),
                usage: engine_usage(self.rows(), &self.key),
                temp: None,
                vram_used: self.memory.map(|(d, s)| if shared { s } else { d }).unwrap_or(0),
                vram_total: if shared { self.adapter.shared } else { self.adapter.dedicated },
                power_w: None,
                fan: None,
            }
        }
    }

    pub struct Gpu {
        nvml: Option<(Nvml, String)>,
        counters: Option<Counters>,
    }

    impl Gpu {
        pub fn new() -> Option<Self> {
            let nvml = Nvml::init().ok().and_then(|n| {
                let name = n.device_by_index(0).ok()?.name().unwrap_or_default();
                Some((n, short_name(&name)))
            });
            // The counters also say which processes use the card, so they are
            // opened next to NVML too; without NVML they are the only source.
            let counters = Counters::new(nvml.is_some().then_some(0x10DE));
            if nvml.is_none() && counters.is_none() {
                return None;
            }
            Some(Self { nvml, counters })
        }
        /// `per_process`: also needed for `top` this tick.
        pub fn sample(&mut self, per_process: bool) -> Option<GpuSnap> {
            if self.nvml.is_none() || per_process {
                if let Some(c) = &mut self.counters {
                    c.refresh();
                }
            }
            let Some((nvml, name)) = &self.nvml else {
                return self.counters.as_ref().map(|c| c.sample());
            };
            let d = nvml.device_by_index(0).ok()?;
            let mem = d.memory_info().ok();
            Some(GpuSnap {
                name: name.clone(),
                usage: d.utilization_rates().map(|u| u.gpu as f32).unwrap_or(0.0),
                temp: d.temperature(TemperatureSensor::Gpu).ok().map(|t| t as f32),
                vram_used: mem.as_ref().map(|m| m.used).unwrap_or(0),
                vram_total: mem.as_ref().map(|m| m.total).unwrap_or(0),
                power_w: d.power_usage().ok().map(|mw| mw as f32 / 1000.0),
                fan: d.fan_speed(0).ok(),
            })
        }
        /// Call when the list of programs is first asked for: usage is measured
        /// between two samples, and next to NVML none was taken while nobody looked.
        pub fn baseline(&mut self) {
            if let (true, Some(c)) = (self.nvml.is_some(), &mut self.counters) {
                c.refresh();
            }
        }
        /// The processes using the card most, as of the last `sample(true)`: (pid, percent).
        pub fn top(&self, n: usize) -> Vec<(u32, f32)> {
            self.counters.as_ref().map(|c| c.top(n)).unwrap_or_default()
        }
    }
}

#[cfg(not(windows))]
mod imp {
    use super::*;
    pub struct Gpu;
    impl Gpu {
        pub fn new() -> Option<Self> {
            None
        }
        pub fn sample(&mut self, _per_process: bool) -> Option<GpuSnap> {
            None
        }
        pub fn baseline(&mut self) {}
        pub fn top(&self, _n: usize) -> Vec<(u32, f32)> {
            Vec::new()
        }
    }
}

pub use imp::Gpu;

#[cfg(test)]
mod tests {
    use super::*;

    fn adapter(name: &str, dedicated_mb: u64, software: bool) -> Adapter {
        Adapter { name: name.into(), vendor: 0, dedicated: dedicated_mb << 20, shared: 16 << 30, software, luid_high: 0, luid_low: 1 }
    }
    const KEY: &str = "luid_0x00000000_0x0000c5a1";
    fn rows() -> Vec<(&'static str, f32)> {
        vec![
            ("pid_100_luid_0x00000000_0x0000C5A1_phys_0_eng_0_engtype_3D", 30.0),
            ("pid_200_luid_0x00000000_0x0000C5A1_phys_0_eng_0_engtype_3D", 25.0),
            ("pid_200_luid_0x00000000_0x0000C5A1_phys_0_eng_1_engtype_VideoDecode", 40.0),
            ("pid_300_luid_0x00000000_0x0000C5A1_phys_0_eng_2_engtype_Copy", 0.2),
            ("pid_900_luid_0x00000000_0x0000FFFF_phys_0_eng_0_engtype_3D", 99.0),
        ]
    }

    #[test]
    fn luid_key_matches_counter_names() {
        assert_eq!(luid_key(0, 0xC5A1), KEY);
    }
    #[test]
    fn usage_is_the_busiest_engine_of_our_adapter() {
        assert_eq!(engine_usage(rows().into_iter(), KEY), 55.0);
    }
    #[test]
    fn usage_never_passes_100() {
        let r = vec![("pid_1_luid_0x00000000_0x0000c5a1_phys_0_eng_0_engtype_3D", 80.0), ("pid_2_luid_0x00000000_0x0000c5a1_phys_0_eng_0_engtype_3D", 70.0)];
        assert_eq!(engine_usage(r.into_iter(), KEY), 100.0);
    }
    #[test]
    fn two_engines_of_one_type_are_not_added_up() {
        let r = vec![
            ("pid_1_luid_0x00000000_0x0000c5a1_phys_0_eng_3_engtype_VideoDecode", 40.0),
            ("pid_2_luid_0x00000000_0x0000c5a1_phys_0_eng_3_engtype_VideoDecode", 10.0),
            ("pid_1_luid_0x00000000_0x0000c5a1_phys_0_eng_4_engtype_VideoDecode", 30.0),
        ];
        assert_eq!(engine_usage(r.clone().into_iter(), KEY), 50.0);
        assert_eq!(top_pids(r.into_iter(), KEY, 5), vec![(1, 40.0), (2, 10.0)]);
    }
    #[test]
    fn usage_is_zero_without_rows_for_the_adapter() {
        assert_eq!(engine_usage(rows().into_iter(), "luid_0x00000000_0x00000001"), 0.0);
    }
    #[test]
    fn top_pids_sorted_without_idle_or_other_adapters() {
        assert_eq!(top_pids(rows().into_iter(), KEY, 5), vec![(200, 40.0), (100, 30.0)]);
        assert_eq!(top_pids(rows().into_iter(), KEY, 1), vec![(200, 40.0)]);
    }
    #[test]
    fn picks_the_discrete_card_and_skips_software() {
        let list = [adapter("Intel(R) UHD Graphics", 128, false), adapter("AMD Radeon RX 7800 XT", 16384, false), adapter("Microsoft Basic Render Driver", 0, true)];
        assert_eq!(pick_adapter(&list, None).unwrap().name, "AMD Radeon RX 7800 XT");
        assert!(pick_adapter(&[adapter("Microsoft Basic Render Driver", 0, true)], None).is_none());
    }
    #[test]
    fn prefers_the_card_nvml_reports_on() {
        let nvidia = Adapter { vendor: 0x10DE, ..adapter("NVIDIA GeForce RTX 4060", 8192, false) };
        let list = [adapter("AMD Radeon RX 7900 XTX", 24576, false), nvidia];
        assert_eq!(pick_adapter(&list, Some(0x10DE)).unwrap().name, "NVIDIA GeForce RTX 4060");
        // No such card: fall back to the biggest.
        assert_eq!(pick_adapter(&list[..1], Some(0x10DE)).unwrap().name, "AMD Radeon RX 7900 XTX");
    }
    #[test]
    fn integrated_cards_use_shared_memory() {
        assert!(uses_shared_memory(&adapter("Intel(R) UHD Graphics", 128, false)));
        assert!(!uses_shared_memory(&adapter("AMD Radeon RX 7800 XT", 16384, false)));
    }
    #[test]
    fn short_names() {
        assert_eq!(short_name("NVIDIA GeForce RTX 4080"), "RTX 4080");
        assert_eq!(short_name("AMD Radeon RX 7800 XT"), "Radeon RX 7800 XT");
        assert_eq!(short_name("Intel(R) UHD Graphics 770"), "UHD 770");
    }
    /// Run by hand: prints what the counters say on this PC, to compare with Task Manager.
    #[cfg(windows)]
    #[test]
    #[ignore]
    fn counters_on_this_pc() {
        println!("{:#?}", imp::adapters());
        let c = imp::Counters::new(None).expect("an adapter");
        let mut c = c;
        for _ in 0..3 {
            std::thread::sleep(std::time::Duration::from_millis(1000));
            let t = std::time::Instant::now();
            c.refresh();
            println!("timing: refresh {:?} {:?} {:?}", t.elapsed(), c.sample(), c.top(5));
        }
    }
}
