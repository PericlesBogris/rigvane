//! CPU / RAM / GPU / temperature sampling on a background thread.

use std::sync::{Arc, Mutex};
use std::time::Duration;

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

#[derive(Clone, Default, Debug)]
pub struct SysSnap {
    pub cpu_name: String,
    pub cpu_usage: f32,
    pub cpu_temp: Option<f32>,
    pub cpu_temp_source: &'static str,
    pub ram_used: u64,
    pub ram_total: u64,
    pub gpu: Option<GpuSnap>,
    pub ready: bool,
}

pub type Shared = Arc<Mutex<SysSnap>>;

pub fn spawn(interval: Arc<Mutex<u64>>, sensor: crate::sensor_client::SensorShared) -> Shared {
    let shared: Shared = Arc::new(Mutex::new(SysSnap::default()));
    let out = shared.clone();
    std::thread::Builder::new()
        .name("vitalpane-sys".into())
        .spawn(move || run(out, interval, sensor))
        .ok();
    shared
}

fn run(out: Shared, interval: Arc<Mutex<u64>>, sensor: crate::sensor_client::SensorShared) {
    use sysinfo::{CpuRefreshKind, MemoryRefreshKind, RefreshKind, System};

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

    let mut gpu = crate::gpu::Gpu::new();
    let mut temps = temp::CpuTemp::new();
    let mut n: u64 = 0;

    loop {
        let ms = (*interval.lock().unwrap()).clamp(500, 5000);
        std::thread::sleep(Duration::from_millis(ms));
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
        n += 1;

        let snap = SysSnap {
            cpu_name: cpu_name.clone(),
            cpu_usage: sys.global_cpu_usage(),
            cpu_temp,
            cpu_temp_source,
            ram_used: sys.used_memory(),
            ram_total: sys.total_memory(),
            gpu: gpu.as_mut().and_then(|g| g.sample(false)),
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
