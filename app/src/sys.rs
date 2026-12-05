//! CPU / RAM / GPU / disk / battery / temperature sampling on a background thread.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use vitalpane_proto::{Fps, NetUse};

#[derive(Clone, Default, Debug)]
pub struct GpuSnap {
    pub name: String,
    pub usage: f32,
    pub temp: Option<f32>,
    pub vram_used: u64,
    pub vram_total: u64,
    pub power_w: Option<f32>,
    pub fan: Option<u32>,
}

#[derive(Clone, Default, Debug, PartialEq)]
pub struct DiskSnap {
    /// "C:"
    pub mount: String,
    pub total: u64,
    pub free: u64,
}

impl DiskSnap {
    pub fn used_pct(&self) -> f32 {
        if self.total == 0 {
            0.0
        } else {
            (self.total - self.free.min(self.total)) as f32 / self.total as f32 * 100.0
        }
    }
}

#[derive(Clone, Copy, Default, Debug, PartialEq)]
pub struct Battery {
    pub pct: u8,
    pub plugged: bool,
    /// Plugged in does not mean charging: many laptops stop at a charge limit.
    pub charging: bool,
    /// Time left on battery, when Windows has an estimate.
    pub secs_left: Option<u32>,
}

/// The busiest programs, filled only while the widget asks for them.
#[derive(Clone, Default, Debug, PartialEq)]
pub struct Top {
    /// Program name and percent of the whole CPU.
    pub cpu: Vec<(String, f32)>,
    /// Program name and bytes of memory.
    pub ram: Vec<(String, u64)>,
    /// Program name and percent of the GPU.
    pub gpu: Vec<(String, f32)>,
    /// Program name, download and upload in bytes per second (from VitalPane Sensor).
    pub net: Vec<(String, f32, f32)>,
}

#[derive(Clone, Default, Debug)]
pub struct SysSnap {
    pub cpu_name: String,
    pub cpu_usage: f32,
    pub cpu_temp: Option<f32>,
    pub cpu_temp_source: &'static str,
    /// Package power in watts (from VitalPane Sensor).
    pub cpu_power: Option<f32>,
    pub ram_used: u64,
    pub ram_total: u64,
    pub gpu: Option<GpuSnap>,
    pub disks: Vec<DiskSnap>,
    /// Bytes per second over all disks.
    pub disk_read: f64,
    pub disk_write: f64,
    pub battery: Option<Battery>,
    pub top: Option<Top>,
    /// The full-screen program in front, while it draws frames.
    pub game: Option<Game>,
    /// VitalPane Sensor is sending readings.
    pub sensor_live: bool,
    pub ready: bool,
}

#[derive(Clone, Default, Debug, PartialEq)]
pub struct Game {
    pub name: String,
    pub fps: f32,
    /// "1% low": the frame rate of the slowest 1% of frames.
    pub low: f32,
}

pub type Shared = Arc<Mutex<SysSnap>>;

const TOP_N: usize = 5;

/// "chrome.exe" → "chrome".
pub fn clean_name(name: &str) -> String {
    let n = name.trim();
    match n.len().checked_sub(4) {
        Some(i) if n.is_char_boundary(i) && n[i..].eq_ignore_ascii_case(".exe") => n[..i].to_string(),
        _ => n.to_string(),
    }
}

/// One process: name, percent of the whole CPU, bytes of memory.
pub type Proc = (String, f32, u64);

/// Programs by CPU, busiest first; processes of the same program are added up.
pub fn top_cpu(procs: &[Proc], n: usize) -> Vec<(String, f32)> {
    let mut by: HashMap<&str, f32> = HashMap::new();
    for (name, cpu, _) in procs {
        *by.entry(name).or_default() += cpu;
    }
    let mut v: Vec<(String, f32)> = by.into_iter().filter(|(_, c)| *c >= 0.05).map(|(k, c)| (k.to_string(), c.min(100.0))).collect();
    v.sort_by(|a, b| b.1.total_cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    v.truncate(n);
    v
}

/// Programs by memory, biggest first.
pub fn top_ram(procs: &[Proc], n: usize) -> Vec<(String, u64)> {
    let mut by: HashMap<&str, u64> = HashMap::new();
    for (name, _, mem) in procs {
        *by.entry(name).or_default() += mem;
    }
    let mut v: Vec<(String, u64)> = by.into_iter().filter(|(_, m)| *m > 0).map(|(k, m)| (k.to_string(), m)).collect();
    v.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    v.truncate(n);
    v
}

/// GPU users by program name. `names`: pid → program.
pub fn top_gpu(pids: &[(u32, f32)], names: &HashMap<u32, String>, n: usize) -> Vec<(String, f32)> {
    let mut by: HashMap<String, f32> = HashMap::new();
    for (pid, pct) in pids {
        let name = names.get(pid).cloned().unwrap_or_else(|| format!("PID {pid}"));
        *by.entry(name).or_default() += pct;
    }
    let mut v: Vec<(String, f32)> = by.into_iter().map(|(k, p)| (k, p.min(100.0))).collect();
    v.sort_by(|a, b| b.1.total_cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    v.truncate(n);
    v
}

/// Frames per second below this are not a game (a blinking cursor, a clock).
const GAME_MIN_FPS: f32 = 5.0;

/// (fps, 1% low) of the program in front, when it is full screen and drawing.
pub fn game_for(fps: &[Fps], front: Option<u32>) -> Option<(f32, f32)> {
    let pid = front?;
    fps.iter().find(|f| f.pid == pid && f.fps >= GAME_MIN_FPS).map(|f| (f.fps, f.low))
}

/// Download and upload per program name, busiest first.
pub fn top_net(use_: &[NetUse], names: &HashMap<u32, String>, n: usize) -> Vec<(String, f32, f32)> {
    let mut by: HashMap<String, (f32, f32)> = HashMap::new();
    for u in use_ {
        let name = names.get(&u.pid).cloned().unwrap_or_else(|| format!("PID {}", u.pid));
        let e = by.entry(name).or_default();
        e.0 += u.down;
        e.1 += u.up;
    }
    let mut v: Vec<(String, f32, f32)> = by.into_iter().map(|(k, (d, u))| (k, d, u)).collect();
    v.sort_by(|a, b| (b.1 + b.2).total_cmp(&(a.1 + a.2)).then_with(|| a.0.cmp(&b.0)));
    v.truncate(n);
    v
}

/// From the fields of Windows' SYSTEM_POWER_STATUS. None on a PC without a battery.
pub fn battery_from(ac_line: u8, flag: u8, percent: u8, secs_left: u32) -> Option<Battery> {
    const NO_BATTERY: u8 = 128;
    if flag == 255 || flag & NO_BATTERY != 0 || percent > 100 {
        return None;
    }
    const CHARGING: u8 = 8;
    let plugged = ac_line == 1;
    // Time left only when Windows knows the PC runs on battery (ac_line 255 = unknown).
    let secs_left = (ac_line == 0 && secs_left != u32::MAX).then_some(secs_left);
    Some(Battery { pct: percent, plugged, charging: flag & CHARGING != 0, secs_left })
}

#[cfg(windows)]
fn battery() -> Option<Battery> {
    use windows_sys::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
    let mut st: SYSTEM_POWER_STATUS = unsafe { std::mem::zeroed() };
    if unsafe { GetSystemPowerStatus(&mut st) } == 0 {
        return None;
    }
    battery_from(st.ACLineStatus, st.BatteryFlag, st.BatteryLifePercent, st.BatteryLifeTime)
}

#[cfg(not(windows))]
fn battery() -> Option<Battery> {
    None
}


/// Drives in letter order (C:, D:, …), whatever order Windows lists them in.
pub fn sort_disks(disks: &mut [DiskSnap]) {
    disks.sort_by_key(|d| d.mount.to_uppercase());
}

/// Bytes read and written since boot, per mount point.
pub type DiskTotals = HashMap<String, (u64, u64)>;

/// Read and write speed in bytes per second between two samples. Only drives
/// present in both count: a drive that has just appeared would otherwise add
/// everything it did since boot to one sample.
pub fn disk_rate(before: &DiskTotals, now: &DiskTotals, secs: f64) -> (f64, f64) {
    let secs = secs.max(0.1);
    let (mut r, mut w) = (0u64, 0u64);
    for (mount, (r1, w1)) in now {
        if let Some((r0, w0)) = before.get(mount) {
            r += r1.saturating_sub(*r0);
            w += w1.saturating_sub(*w0);
        }
    }
    (r as f64 / secs, w as f64 / secs)
}


/// `procs`: set while the widget shows the list of busiest programs.
pub fn spawn(interval: Arc<Mutex<u64>>, sensor: crate::sensor_client::SensorShared, procs: Arc<AtomicBool>) -> Shared {
    let shared: Shared = Arc::new(Mutex::new(SysSnap::default()));
    let out = shared.clone();
    std::thread::Builder::new()
        .name("vitalpane-sys".into())
        .spawn(move || run(out, interval, sensor, procs))
        .ok();
    shared
}

fn run(out: Shared, interval: Arc<Mutex<u64>>, sensor: crate::sensor_client::SensorShared, procs: Arc<AtomicBool>) {
    use sysinfo::{CpuRefreshKind, Disks, MemoryRefreshKind, ProcessRefreshKind, ProcessesToUpdate, RefreshKind, System};

    let Ok(mut sys) = System::new_with_specifics(
        RefreshKind::nothing()
            .with_cpu(CpuRefreshKind::nothing().with_usage())
            .with_memory(MemoryRefreshKind::nothing().with_ram()),
    ) else {
        return;
    };
    let cpu_name = sys
        .cpus()
        .first()
        .map(|c| c.brand().trim().to_string())
        .unwrap_or_default();
    let cores = sys.cpus().len().max(1) as f32;
    let refresh_procs = |sys: &mut System| {
        sys.refresh_processes_specifics(ProcessesToUpdate::All, true, ProcessRefreshKind::nothing().with_cpu().with_memory());
    };

    let mut gpu = crate::gpu::Gpu::new();
    let mut temps = temp::CpuTemp::new();
    let mut disks = Disks::new_with_refreshed_list().ok();
    let mut disk_io: Option<(DiskTotals, Instant)> = None;
    let (mut disk_read, mut disk_write) = (0.0, 0.0);
    let mut disk_snaps: Vec<DiskSnap> = Vec::new();
    let mut procs_on = false;
    let mut n: u64 = 0;

    loop {
        let ms = (*interval.lock().unwrap()).clamp(500, 5000);
        let until = Instant::now() + Duration::from_millis(ms);
        // Sleep in short steps so the list of programs starts as soon as it is asked for.
        loop {
            let want = procs.load(Ordering::Relaxed);
            if want && !procs_on {
                refresh_procs(&mut sys); // first sample: CPU use needs two
                if let Some(g) = gpu.as_mut() {
                    g.baseline();
                }
            }
            procs_on = want;
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() {
                break;
            }
            std::thread::sleep(left.min(Duration::from_millis(100)));
        }
        sys.refresh_cpu_usage();
        sys.refresh_memory();

        // Sources in order: VitalPane Sensor, then LibreHardwareMonitor /
        // OpenHardwareMonitor over WMI (slower; every 2nd sample is plenty).
        let from_sensor = sensor
            .lock()
            .ok()
            .and_then(|g| crate::sensor_client::sensor_value(g.as_ref().map(|(r, at)| (r, at.elapsed()))));
        let (cpu_temp, cpu_temp_source) = match from_sensor {
            Some(t) => (Some(t), "VitalPane Sensor"),
            None => {
                if n % 2 == 0 {
                    temps.refresh();
                }
                (temps.value, temps.source)
            }
        };

        // Disks: every 2nd sample (free space moves slowly; speeds are averaged in between).
        if let (true, Some(disks)) = (n % 2 == 0, disks.as_mut()) {
            disks.refresh(true);
            disk_snaps = disks
                .iter()
                .filter(|d| d.total_space() > 0)
                .map(|d| DiskSnap {
                    mount: d.mount_point().to_string_lossy().trim_end_matches(['\\', '/']).to_string(),
                    total: d.total_space(),
                    free: d.available_space(),
                })
                .collect();
            sort_disks(&mut disk_snaps);
            let totals: DiskTotals = disks
                .iter()
                .map(|d| {
                    let u = d.usage();
                    (d.mount_point().to_string_lossy().into_owned(), (u.total_read_bytes, u.total_written_bytes))
                })
                .collect();
            let now = Instant::now();
            if let Some((before, at)) = &disk_io {
                (disk_read, disk_write) = disk_rate(before, &totals, now.duration_since(*at).as_secs_f64());
            }
            disk_io = Some((totals, now));
        }
        n += 1;

        // Power, frame rates and network use come with a fresh reading.
        let fresh: Option<vitalpane_proto::Reading> = sensor
            .lock()
            .ok()
            .and_then(|g| g.as_ref().filter(|(_, at)| at.elapsed() < vitalpane_proto::STALE_AFTER).map(|(r, _)| r.clone()));
        let cpu_power = fresh.as_ref().and_then(|r| r.cpu_w);
        let game = fresh.as_ref().and_then(|r| {
            let pid = crate::platform::full_screen_app()?;
            let (fps, low) = game_for(&r.fps, Some(pid))?;
            let p = sysinfo::Pid::from_u32(pid);
            if sys.process(p).is_none() {
                sys.refresh_processes(ProcessesToUpdate::Some(&[p]), true);
            }
            let name = sys.process(p).map(|p| clean_name(&p.name().to_string_lossy())).unwrap_or_default();
            Some(Game { name, fps, low })
        });

        let gpu_snap = gpu.as_mut().and_then(|g| g.sample(procs_on));
        let top = procs_on.then(|| {
            refresh_procs(&mut sys);
            let mut names: HashMap<u32, String> = HashMap::new();
            let list: Vec<Proc> = sys
                .processes()
                .iter()
                .filter(|(pid, _)| pid.as_u32() != 0)
                .map(|(pid, p)| {
                    let name = clean_name(&p.name().to_string_lossy());
                    names.insert(pid.as_u32(), name.clone());
                    (name, p.cpu_usage() / cores, p.memory())
                })
                .collect();
            Top {
                cpu: top_cpu(&list, TOP_N),
                ram: top_ram(&list, TOP_N),
                gpu: top_gpu(&gpu.as_ref().map(|g| g.top(TOP_N * 3)).unwrap_or_default(), &names, TOP_N),
                net: top_net(fresh.as_ref().map(|r| r.net.as_slice()).unwrap_or_default(), &names, TOP_N),
            }
        });

        let snap = SysSnap {
            cpu_name: cpu_name.clone(),
            cpu_usage: sys.global_cpu_usage(),
            cpu_temp,
            cpu_temp_source,
            cpu_power,
            ram_used: sys.used_memory(),
            ram_total: sys.total_memory(),
            gpu: gpu_snap,
            disks: disk_snaps.clone(),
            disk_read,
            disk_write,
            battery: battery(),
            top,
            game,
            sensor_live: fresh.is_some(),
            ready: true,
        };
        *out.lock().unwrap() = snap;
    }
}

// ---------------------------------------------------------------- CPU temperature

#[cfg(windows)]
mod temp {
    use serde::Deserialize;
    use wmi::WMIConnection;

    /// Tries, in order:
    /// 1. LibreHardwareMonitor's WMI provider (if LHM is running)
    /// 2. OpenHardwareMonitor's WMI provider
    pub struct CpuTemp {
        pub value: Option<f32>,
        pub source: &'static str,
        lhm: Option<WMIConnection>,
        ohm: Option<WMIConnection>,
        tries: u32,
    }

    #[derive(Deserialize)]
    #[allow(non_snake_case)]
    struct Sensor {
        Name: String,
        Identifier: String,
        Value: f32,
    }

    fn pick(sensors: &[Sensor]) -> Option<f32> {
        let cpu: Vec<&Sensor> = sensors
            .iter()
            .filter(|s| s.Identifier.contains("cpu") && s.Value > 0.0 && s.Value < 130.0)
            .collect();
        for key in ["Tctl/Tdie", "Tdie", "Tctl", "Package", "CCD1", "Core Max", "Core Average"] {
            if let Some(s) = cpu.iter().find(|s| s.Name.contains(key)) {
                return Some(s.Value);
            }
        }
        cpu.first().map(|s| s.Value)
    }

    impl CpuTemp {
        pub fn new() -> Self {
            Self {
                value: None,
                source: "—",
                lhm: None,
                ohm: None,
                tries: 0,
            }
        }

        fn query_hm(conn: &WMIConnection) -> Option<f32> {
            let v: Vec<Sensor> = conn
                .raw_query("SELECT Name, Identifier, Value FROM Sensor WHERE SensorType='Temperature'")
                .ok()?;
            pick(&v)
        }

        pub fn refresh(&mut self) {
            // Reconnect periodically so starting LHM later is picked up.
            if self.tries % 15 == 0 {
                if self.lhm.is_none() {
                    self.lhm = WMIConnection::with_namespace_path("ROOT\\LibreHardwareMonitor").ok();
                }
                if self.ohm.is_none() {
                    self.ohm = WMIConnection::with_namespace_path("ROOT\\OpenHardwareMonitor").ok();
                }
            }
            self.tries += 1;

            if let Some(c) = &self.lhm {
                if let Some(t) = Self::query_hm(c) {
                    self.value = Some(t);
                    self.source = "LibreHardwareMonitor";
                    return;
                }
            }
            if let Some(c) = &self.ohm {
                if let Some(t) = Self::query_hm(c) {
                    self.value = Some(t);
                    self.source = "OpenHardwareMonitor";
                    return;
                }
            }
            // The ACPI thermal zone was dropped: on many boards (e.g. Gigabyte AM5)
            // it reports a fixed, meaningless value such as 17°C.
            self.value = None;
            self.source = "—";
        }
    }
}

#[cfg(not(windows))]
mod temp {
    pub struct CpuTemp {
        pub value: Option<f32>,
        pub source: &'static str,
    }
    impl CpuTemp {
        pub fn new() -> Self {
            Self { value: None, source: "—" }
        }
        pub fn refresh(&mut self) {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn procs() -> Vec<Proc> {
        vec![
            ("chrome".into(), 3.0, 500),
            ("chrome".into(), 4.5, 700),
            ("game".into(), 40.0, 4000),
            ("idle-ish".into(), 0.0, 10),
            ("code".into(), 2.0, 900),
        ]
    }

    #[test]
    fn clean_name_drops_exe() {
        assert_eq!(clean_name("chrome.exe"), "chrome");
        assert_eq!(clean_name("Code.EXE"), "Code");
        assert_eq!(clean_name("System"), "System");
        assert_eq!(clean_name(".exe"), "");
        assert_eq!(clean_name("αβγ"), "αβγ");
    }
    #[test]
    fn top_cpu_adds_up_a_program_and_skips_idle_ones() {
        assert_eq!(top_cpu(&procs(), 5), vec![("game".to_string(), 40.0), ("chrome".to_string(), 7.5), ("code".to_string(), 2.0)]);
        assert_eq!(top_cpu(&procs(), 1).len(), 1);
    }
    #[test]
    fn top_ram_adds_up_a_program() {
        assert_eq!(top_ram(&procs(), 2), vec![("game".to_string(), 4000), ("chrome".to_string(), 1200)]);
    }
    #[test]
    fn top_gpu_uses_names_and_falls_back_to_the_pid() {
        let names: HashMap<u32, String> = [(1, "game".to_string()), (2, "game".to_string())].into();
        assert_eq!(top_gpu(&[(1, 30.0), (2, 5.0), (9, 10.0)], &names, 5), vec![("game".to_string(), 35.0), ("PID 9".to_string(), 10.0)]);
    }
    #[test]
    fn the_game_is_the_full_screen_program_in_front_that_draws_frames() {
        let fps = [Fps { pid: 7, fps: 144.0, low: 90.0 }, Fps { pid: 8, fps: 60.0, low: 58.0 }];
        assert_eq!(game_for(&fps, Some(8)), Some((60.0, 58.0)));
        // the program in front draws nothing (a paused game, a desktop app): no game row
        assert_eq!(game_for(&fps, Some(9)), None);
        // nothing full screen in front
        assert_eq!(game_for(&fps, None), None);
        // a frame or two (a cursor blink) is not a game
        assert_eq!(game_for(&[Fps { pid: 8, fps: 0.5, low: 0.5 }], Some(8)), None);
    }
    #[test]
    fn network_use_is_summed_per_program_name() {
        let names: HashMap<u32, String> = [(1, "chrome".to_string()), (2, "chrome".to_string()), (3, "steam".to_string())].into();
        let use_ = [
            NetUse { pid: 1, down: 1000.0, up: 10.0 },
            NetUse { pid: 3, down: 5000.0, up: 0.0 },
            NetUse { pid: 2, down: 3000.0, up: 20.0 },
            NetUse { pid: 99, down: 50.0, up: 0.0 },
        ];
        assert_eq!(
            top_net(&use_, &names, 3),
            vec![("steam".to_string(), 5000.0, 0.0), ("chrome".to_string(), 4000.0, 30.0), ("PID 99".to_string(), 50.0, 0.0)]
        );
        assert_eq!(top_net(&use_, &names, 1).len(), 1);
    }
    #[test]
    fn battery_none_on_a_desktop() {
        assert_eq!(battery_from(1, 128, 255, u32::MAX), None);
        assert_eq!(battery_from(1, 255, 255, u32::MAX), None);
    }
    #[test]
    fn battery_on_a_laptop() {
        assert_eq!(battery_from(0, 0, 73, 5400), Some(Battery { pct: 73, plugged: false, charging: false, secs_left: Some(5400) }));
        assert_eq!(battery_from(0, 0, 73, u32::MAX), Some(Battery { pct: 73, plugged: false, charging: false, secs_left: None }));
        assert_eq!(battery_from(1, 8, 60, u32::MAX), Some(Battery { pct: 60, plugged: true, charging: true, secs_left: None }));
    }
    #[test]
    fn battery_plugged_in_but_held_at_a_charge_limit() {
        assert_eq!(battery_from(1, 0, 80, u32::MAX), Some(Battery { pct: 80, plugged: true, charging: false, secs_left: None }));
        // Power source unknown: no time estimate.
        assert_eq!(battery_from(255, 0, 80, 3600).unwrap().secs_left, None);
    }
    #[test]
    fn disk_rate_ignores_drives_that_just_appeared() {
        let t = |list: &[(&str, u64, u64)]| -> DiskTotals { list.iter().map(|(m, r, w)| (m.to_string(), (*r, *w))).collect() };
        let before = t(&[("C:", 1000, 500)]);
        let now = t(&[("C:", 3000, 1500), ("E:", 9_000_000, 9_000_000)]);
        assert_eq!(disk_rate(&before, &now, 2.0), (1000.0, 500.0));
        // A counter that went backwards (drive swapped) counts as nothing.
        assert_eq!(disk_rate(&now, &before, 1.0), (0.0, 0.0));
    }
    #[test]
    fn drives_come_in_letter_order() {
        let d = |m: &str| DiskSnap { mount: m.into(), total: 100, free: 25 };
        let mut list = [d("D:"), d("c:"), d("G:")];
        sort_disks(&mut list);
        assert_eq!(list.iter().map(|x| x.mount.as_str()).collect::<Vec<_>>(), ["c:", "D:", "G:"]);
    }
    #[test]
    fn used_share_of_a_drive() {
        let d = |m: &str| DiskSnap { mount: m.into(), total: 100, free: 25 };
        assert_eq!(d("C:").used_pct(), 75.0);
        assert_eq!(DiskSnap::default().used_pct(), 0.0);
    }
}
