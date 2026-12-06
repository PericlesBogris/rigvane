//! Message and temperature math shared by Rigvane and Rigvane Sensor.

use serde::{Deserialize, Serialize};
use std::time::Duration;

/// Named pipe the sensor service writes readings to.
pub const PIPE_NAME: &str = r"\\.\pipe\RigvaneSensor";
/// Pipe of the sensor from before the app was renamed (VitalPane Sensor). It
/// writes the same messages, so the app reads it until the sensor is updated.
pub const OLD_PIPE_NAME: &str = r"\\.\pipe\VitalPaneSensor";
/// Longest line a reader accepts.
pub const MAX_LINE: usize = 4096;
/// A reading this old (or older) is no longer shown.
pub const STALE_AFTER: Duration = Duration::from_secs(10);

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Default)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    Ok,
    NoPawnio,
    Unsupported,
    #[default]
    Error,
}

/// One line sent by the sensor service, about every 2 seconds.
/// Fields added after 1.4 are left out when empty, so older apps read the same line.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Default)]
pub struct Reading {
    /// Version of the sensor service.
    pub version: String,
    pub status: Status,
    pub cpu_c: Option<f32>,
    /// English text for logs and older apps.
    #[serde(default)]
    pub detail: String,
    /// What went wrong, so the app can say it in its own language.
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "known_code")]
    pub code: Option<ErrorCode>,
    /// CPU package power in watts.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cpu_w: Option<f32>,
    /// Programs that showed frames in the last sample period, most frames first.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub fps: Vec<Fps>,
    /// Programs that used the network in the last sample period, busiest first.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub net: Vec<NetUse>,
}

/// Frame rate of one program.
#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq)]
pub struct Fps {
    pub pid: u32,
    /// Frames per second over the sample period.
    pub fps: f32,
    /// "1% low": the frame rate of the slowest 1% of frames.
    pub low: f32,
}

/// Network traffic of one program, in bytes per second.
#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq)]
pub struct NetUse {
    pub pid: u32,
    pub down: f32,
    pub up: f32,
}

/// Most programs a reading lists, so a line stays well under `MAX_LINE`.
pub const MAX_FPS: usize = 8;
pub const MAX_NET: usize = 10;

/// Why the sensor has no temperature.
#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ErrorCode {
    PawnioMissing,
    /// The PawnIO module file could not be read; `detail` has the path and error.
    ModuleUnreadable,
    /// PawnIO is installed but could not be opened; `detail` has the error.
    PawnioUnusable,
    CpuUnsupported,
    /// The PCI bus lock that monitoring tools share could not be created.
    PciLock,
    /// Another program held the PCI bus for too long.
    BusBusy,
    /// Reading the CPU register failed; `detail` has the error.
    ReadFailed,
    NoValidTemperature,
    /// `detail` has the value.
    OutOfRange,
}

/// A code this version does not know reads as no code, so the reading still arrives.
fn known_code<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<ErrorCode>, D::Error> {
    let v = Option::<serde_json::Value>::deserialize(d)?;
    Ok(v.and_then(|v| serde_json::from_value(v).ok()))
}

/// One JSON line, ending in '\n'.
pub fn encode(r: &Reading) -> String {
    let mut s = serde_json::to_string(r).unwrap_or_default();
    s.push('\n');
    s
}

/// Parse one line; `None` if it is too long or not a reading.
pub fn decode(line: &str) -> Option<Reading> {
    if line.len() > MAX_LINE {
        return None;
    }
    serde_json::from_str(line.trim()).ok()
}

/// AMD family 17h–1Ah THM_TCON_CUR_TMP register value to Tctl in °C.
/// Bits 31:21 are the temperature in 0.125 °C steps; when the range-select bit
/// (19) is set, or both TJ-select bits (17:16) are set, the scale starts at −49 °C.
pub fn tctl_from_raw(raw: u32) -> f32 {
    let t = (raw >> 21) as f32 * 0.125;
    if raw & 0x8_0000 != 0 || raw & 0x3_0000 == 0x3_0000 {
        t - 49.0
    } else {
        t
    }
}

/// Tdie = Tctl + offset. Only some early Ryzen and Threadripper models report
/// Tctl above the real die temperature.
pub fn tdie_offset(cpu_name: &str) -> f32 {
    if ["1600X", "1700X", "1800X"].iter().any(|m| cpu_name.contains(m)) {
        return -20.0;
    }
    if cpu_name.contains("Threadripper") {
        let model = cpu_name.split_whitespace().find(|w| {
            let d: String = w.chars().take(4).collect();
            d.len() == 4 && d.chars().all(|c| c.is_ascii_digit())
        });
        if model.is_some_and(|m| m.starts_with("19") || m.starts_with("29")) {
            return -27.0;
        }
    }
    if cpu_name.contains("2700X") {
        return -10.0;
    }
    0.0
}

/// A temperature worth showing.
pub fn plausible(t: f32) -> bool {
    t > 0.0 && t < 130.0
}

pub mod cpu;
#[cfg(windows)]
mod known_folder;
#[cfg(windows)]
pub use known_folder::program_files_dir;

/// The PawnIO driver installer Rigvane downloads when PawnIO is missing.
/// One exact release: the elevated sensor refuses anything else.
pub mod pawnio_setup {
    pub const VERSION: &str = "2.2.0";
    pub const URL: &str = "https://github.com/namazso/PawnIO.Setup/releases/download/2.2.0/PawnIO_setup.exe";
    pub const SHA256: &str = "1f519a22e47187f70a1379a48ca604981c4fcf694f4e65b734aaa74a9fba3032";
    pub const SIZE: u64 = 3_410_960;
    pub const FILE: &str = "PawnIO_setup.exe";
}

/// Lowercase hex SHA-256.
pub fn sha256_hex(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    Sha256::digest(bytes).iter().map(|b| format!("{b:02x}")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn error_codes_travel_with_the_reading() {
        let r = Reading { version: "1.3.1".into(), status: Status::Error, cpu_c: None, detail: "PawnIO is not installed.".into(), code: Some(ErrorCode::PawnioMissing), ..Default::default() };
        let line = encode(&r);
        assert!(line.contains("\"code\":\"pawnio_missing\""), "{line}");
        assert_eq!(decode(&line), Some(r));
    }
    #[test]
    fn readings_without_or_with_unknown_codes_still_decode() {
        // An older sensor sends no code; a newer one may send a code this app does not know.
        let old = decode(r#"{"version":"1.2.0","status":"error","cpu_c":null,"detail":"x"}"#).unwrap();
        assert_eq!((old.code, old.detail.as_str()), (None, "x"));
        let newer = decode(r#"{"version":"9.0.0","status":"error","cpu_c":null,"detail":"y","code":"from_the_future"}"#).unwrap();
        assert_eq!((newer.code, newer.detail.as_str()), (None, "y"));
        // No code, no field: what older apps read stays the same.
        let ok = Reading { version: "1.3.1".into(), status: Status::Ok, cpu_c: Some(50.0), detail: String::new(), code: None, ..Default::default() };
        assert!(!encode(&ok).contains("code"));
    }

    #[test]
    fn sha256_known_vector() {
        assert_eq!(sha256_hex(b"abc"), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
    }

    #[test]
    fn tctl_plain() {
        assert_eq!(tctl_from_raw(400 << 21), 50.0);
    }
    #[test]
    fn tctl_range_sel() {
        assert_eq!(tctl_from_raw((400 << 21) | 0x80000), 1.0);
    }
    #[test]
    fn tctl_tj_sel() {
        assert_eq!(tctl_from_raw((600 << 21) | 0x30000), 26.0);
    }
    #[test]
    fn tctl_tj_partial() {
        assert_eq!(tctl_from_raw((600 << 21) | 0x10000), 75.0);
    }
    #[test]
    fn offsets() {
        assert_eq!(tdie_offset("AMD Ryzen 7 1800X Eight-Core Processor"), -20.0);
        assert_eq!(tdie_offset("AMD Ryzen 5 1600X Six-Core Processor"), -20.0);
        assert_eq!(tdie_offset("AMD Ryzen Threadripper 2950X 16-Core Processor"), -27.0);
        assert_eq!(tdie_offset("AMD Ryzen Threadripper 1920X 12-Core Processor"), -27.0);
        assert_eq!(tdie_offset("AMD Ryzen 7 2700X Eight-Core Processor"), -10.0);
        assert_eq!(tdie_offset("AMD Ryzen 9 9950X3D 16-Core Processor"), 0.0);
        assert_eq!(tdie_offset("AMD Ryzen Threadripper 3970X 32-Core Processor"), 0.0);
    }
    #[test]
    fn plausible_bounds() {
        assert!(!plausible(0.0));
        assert!(plausible(45.0));
        assert!(!plausible(130.0));
    }
    #[test]
    fn roundtrip() {
        let r = Reading { version: "1.0.0".into(), status: Status::Ok, cpu_c: Some(48.5), detail: String::new(), code: None, ..Default::default() };
        let line = encode(&r);
        assert!(line.ends_with('\n') && !line.trim_end().contains('\n'));
        assert_eq!(decode(line.trim_end()), Some(r));
    }
    #[test]
    fn power_frames_and_traffic_travel_with_the_reading() {
        let r = Reading {
            version: "1.5.0".into(),
            status: Status::Ok,
            cpu_c: Some(50.0),
            cpu_w: Some(65.5),
            fps: vec![Fps { pid: 4242, fps: 144.0, low: 98.5 }],
            net: vec![NetUse { pid: 77, down: 1.5e6, up: 2e4 }],
            ..Default::default()
        };
        assert_eq!(decode(&encode(&r)), Some(r));
    }
    #[test]
    fn a_line_from_an_older_sensor_has_no_power_frames_or_traffic() {
        let old = decode(r#"{"version":"1.4.2","status":"ok","cpu_c":51.0,"detail":""}"#).unwrap();
        assert_eq!((old.cpu_w, old.fps.len(), old.net.len()), (None, 0, 0));
        // and an older app sees exactly the fields it knows when there is nothing new
        let line = encode(&Reading { version: "1.5.0".into(), status: Status::Ok, cpu_c: Some(51.0), ..Default::default() });
        assert!(!line.contains("cpu_w") && !line.contains("fps") && !line.contains("net"), "{line}");
    }
    #[test]
    fn a_full_reading_fits_in_one_line() {
        let r = Reading {
            version: "10.10.10".into(),
            status: Status::Error,
            detail: "x".repeat(300),
            cpu_w: Some(999.9),
            fps: vec![Fps { pid: u32::MAX, fps: 12345.678, low: 12345.678 }; MAX_FPS],
            net: vec![NetUse { pid: u32::MAX, down: 1.234_567_8e12, up: 1.234_567_8e12 }; MAX_NET],
            ..Default::default()
        };
        assert!(encode(&r).len() < MAX_LINE / 2);
    }
    #[test]
    fn decode_rejects_garbage() {
        assert_eq!(decode("not json"), None);
        assert_eq!(decode(""), None);
    }
    #[test]
    fn decode_rejects_oversized() {
        assert_eq!(decode(&"x".repeat(MAX_LINE + 1)), None);
    }
}
