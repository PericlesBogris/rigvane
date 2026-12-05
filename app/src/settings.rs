use egui::Color32;
use serde::{Deserialize, Serialize};

use crate::i18n::{t, Lang};

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug)]
pub enum Style {
    Minimal,
    Compact,
    Card,
    Strip,
}

impl Style {
    pub const ALL: [Style; 4] = [Style::Minimal, Style::Compact, Style::Card, Style::Strip];
    pub fn name(self) -> &'static str {
        match self {
            Style::Minimal => "Minimal",
            Style::Compact => "Compact",
            Style::Card => "Card",
            Style::Strip => "Strip",
        }
    }
    pub fn hint(self) -> &'static str {
        match self {
            Style::Minimal => t("One line, unobtrusive", "Μία γραμμή, διακριτικό"),
            Style::Compact => t("Two lines, small", "Δύο γραμμές, μικρό"),
            Style::Card => t("Card with graph and tiles", "Κάρτα με γράφημα και πλακίδια"),
            Style::Strip => t("Thin bar for a screen edge", "Λεπτή μπάρα για άκρη οθόνης"),
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug)]
pub enum Theme {
    Glass,
    Midnight,
    Neon,
    Forge,
    Mono,
    Light,
}

pub struct Palette {
    pub bg: Color32,
    pub border: Color32,
    pub text: Color32,
    pub dim: Color32,
    pub down: Color32,
    pub up: Color32,
    pub glow: bool,
}

impl Theme {
    pub const ALL: [Theme; 6] = [
        Theme::Glass,
        Theme::Midnight,
        Theme::Neon,
        Theme::Forge,
        Theme::Mono,
        Theme::Light,
    ];
    pub fn name(self) -> &'static str {
        match self {
            Theme::Glass => "Glass",
            Theme::Midnight => "Midnight",
            Theme::Neon => "Neon",
            Theme::Forge => "Forge",
            Theme::Mono => "Mono",
            Theme::Light => "Light",
        }
    }
    pub fn palette(self) -> Palette {
        let c = Color32::from_rgb;
        match self {
            Theme::Glass => Palette {
                bg: c(18, 20, 26),
                border: c(255, 255, 255),
                text: c(236, 239, 244),
                dim: c(140, 148, 160),
                down: c(79, 195, 247),
                up: c(255, 138, 101),
                glow: false,
            },
            Theme::Midnight => Palette {
                bg: c(13, 19, 38),
                border: c(100, 140, 255),
                text: c(225, 232, 255),
                dim: c(120, 135, 180),
                down: c(100, 255, 218),
                up: c(179, 136, 255),
                glow: false,
            },
            Theme::Neon => Palette {
                bg: c(6, 6, 12),
                border: c(0, 245, 255),
                text: c(240, 250, 255),
                dim: c(110, 120, 150),
                down: c(0, 245, 255),
                up: c(255, 0, 229),
                glow: true,
            },
            Theme::Forge => Palette {
                bg: c(20, 17, 15),
                border: c(255, 120, 40),
                text: c(245, 236, 228),
                dim: c(150, 130, 115),
                down: c(255, 179, 0),
                up: c(255, 61, 0),
                glow: false,
            },
            Theme::Mono => Palette {
                bg: c(0, 0, 0),
                border: c(255, 255, 255),
                text: c(255, 255, 255),
                dim: c(130, 130, 130),
                down: c(230, 230, 230),
                up: c(150, 150, 150),
                glow: false,
            },
            Theme::Light => Palette {
                bg: c(250, 251, 253),
                border: c(0, 0, 0),
                text: c(20, 24, 32),
                dim: c(110, 116, 128),
                down: c(30, 136, 229),
                up: c(229, 57, 53),
                glow: false,
            },
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug)]
pub enum Anchor {
    TopLeft,
    TopCenter,
    TopRight,
    MiddleLeft,
    Center,
    MiddleRight,
    BottomLeft,
    BottomCenter,
    BottomRight,
    Custom,
}

impl Anchor {
    pub const GRID: [[Anchor; 3]; 3] = [
        [Anchor::TopLeft, Anchor::TopCenter, Anchor::TopRight],
        [Anchor::MiddleLeft, Anchor::Center, Anchor::MiddleRight],
        [Anchor::BottomLeft, Anchor::BottomCenter, Anchor::BottomRight],
    ];
    /// (x, y) factors in 0..=1
    pub fn factors(self) -> Option<(f32, f32)> {
        Some(match self {
            Anchor::TopLeft => (0.0, 0.0),
            Anchor::TopCenter => (0.5, 0.0),
            Anchor::TopRight => (1.0, 0.0),
            Anchor::MiddleLeft => (0.0, 0.5),
            Anchor::Center => (0.5, 0.5),
            Anchor::MiddleRight => (1.0, 0.5),
            Anchor::BottomLeft => (0.0, 1.0),
            Anchor::BottomCenter => (0.5, 1.0),
            Anchor::BottomRight => (1.0, 1.0),
            Anchor::Custom => return None,
        })
    }
    pub fn name(self) -> &'static str {
        match self {
            Anchor::TopLeft => t("Top left", "Πάνω αριστερά"),
            Anchor::TopCenter => t("Top center", "Πάνω κέντρο"),
            Anchor::TopRight => t("Top right", "Πάνω δεξιά"),
            Anchor::MiddleLeft => t("Middle left", "Μέση αριστερά"),
            Anchor::Center => t("Center", "Κέντρο"),
            Anchor::MiddleRight => t("Middle right", "Μέση δεξιά"),
            Anchor::BottomLeft => t("Bottom left", "Κάτω αριστερά"),
            Anchor::BottomCenter => t("Bottom center", "Κάτω κέντρο"),
            Anchor::BottomRight => t("Bottom right", "Κάτω δεξιά"),
            Anchor::Custom => t("Free position", "Ελεύθερη θέση"),
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug)]
pub enum Units {
    Bytes,
    Bits,
}

#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
pub enum Iface {
    /// Physical adapters only (skips vEthernet, VPN, loopback…)
    Auto,
    All,
    Named(String),
}

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug)]
pub enum TaskMgrButton {
    Off,
    Hover,
    Always,
}

#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
#[serde(default)]
pub struct Settings {
    pub language: Lang,
    pub style: Style,
    pub theme: Theme,
    pub anchor: Anchor,
    pub custom_pos: Option<[f32; 2]>,
    pub margin: f32,
    pub opacity: f32,
    pub scale: f32,
    pub corner: f32,
    pub units: Units,
    pub iface: Iface,
    pub interval_ms: u64,
    pub history_secs: usize,
    pub show_totals: bool,
    pub show_net: bool,
    pub show_cpu: bool,
    pub show_gpu: bool,
    pub show_ram: bool,
    pub show_temps: bool,
    pub show_vram: bool,
    pub show_disk: bool,
    pub show_battery: bool,
    pub always_on_top: bool,
    pub click_through: bool,
    pub autostart: bool,
    pub hidden: bool,
    // ping
    pub show_ping: bool,
    pub ping_target: String,
    // server monitoring
    pub show_monitors: bool,
    pub monitors: Vec<crate::probe::MonitorCfg>,
    pub monitor_interval_s: u64,
    pub notify_monitors: bool,
    // alerts
    pub alert_temps: bool,
    pub cpu_alert_c: f32,
    pub gpu_alert_c: f32,
    pub alert_ping: bool,
    pub ping_alert_ms: f32,
    // updates
    pub check_updates: bool,
    // task manager shortcut
    pub taskmgr_button: TaskMgrButton,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            language: Lang::En,
            style: Style::Card,
            theme: Theme::Glass,
            anchor: Anchor::BottomRight,
            custom_pos: None,
            margin: 14.0,
            opacity: 0.88,
            scale: 1.0,
            corner: 10.0,
            units: Units::Bytes,
            iface: Iface::Auto,
            interval_ms: 1000,
            history_secs: 60,
            show_totals: true,
            show_net: true,
            show_cpu: true,
            show_gpu: true,
            show_ram: true,
            show_temps: true,
            show_vram: true,
            show_disk: true,
            show_battery: true,
            always_on_top: true,
            click_through: false,
            autostart: false,
            hidden: false,
            show_ping: true,
            ping_target: "1.1.1.1".into(),
            show_monitors: true,
            monitors: Vec::new(),
            monitor_interval_s: 60,
            notify_monitors: true,
            alert_temps: true,
            cpu_alert_c: 85.0,
            gpu_alert_c: 83.0,
            alert_ping: false,
            ping_alert_ms: 150.0,
            check_updates: true,
            taskmgr_button: TaskMgrButton::Hover,
        }
    }
}


#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn defaults_have_no_personal_monitors() {
        let s = Settings::default();
        assert!(s.monitors.is_empty());
        assert_eq!(s.ping_target, "1.1.1.1");
    }
    #[test]
    fn language_defaults_to_english_for_old_settings() {
        let old: Settings = serde_json::from_str(r#"{"style":"Card"}"#).unwrap();
        assert_eq!(old.language, Lang::En);
        assert_eq!(Settings::default().language, Lang::En);
    }
}
