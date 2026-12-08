use egui::Color32;
use serde::{Deserialize, Serialize};

use std::sync::atomic::{AtomicBool, Ordering};

use crate::i18n::{t, Lang};

/// Whether Windows is in light app mode; refreshed by the app every few seconds.
pub static SYSTEM_LIGHT: AtomicBool = AtomicBool::new(false);

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Style {
    Minimal,
    Compact,
    #[default]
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

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Theme {
    #[default]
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
    /// The theme for "follow Windows": Light in light mode, Glass in dark mode.
    pub fn auto(system_light: bool) -> Theme {
        if system_light {
            Theme::Light
        } else {
            Theme::Glass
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

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Anchor {
    TopLeft,
    TopCenter,
    TopRight,
    MiddleLeft,
    Center,
    MiddleRight,
    BottomLeft,
    BottomCenter,
    #[default]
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

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Units {
    #[default]
    Bytes,
    Bits,
}

#[derive(Serialize, Deserialize, Clone, PartialEq, Debug, Default)]
pub enum Iface {
    /// Physical adapters only (skips vEthernet, VPN, loopback…)
    #[default]
    Auto,
    All,
    Named(String),
}

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum TaskMgrButton {
    Off,
    /// Also what a file from before 2.1.2 with `Hover` becomes.
    #[default]
    Always,
}

/// The things the widget shows, for the user's own order.
#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug)]
pub enum Metric {
    Net,
    Ping,
    Cpu,
    Gpu,
    Ram,
    Vram,
    Disk,
    Battery,
    Servers,
    /// Frame rate of the full-screen game in front.
    Game,
}

impl Metric {
    /// Built-in order of the one-line and row styles.
    pub const LINE: [Metric; 10] =
        [Metric::Net, Metric::Ping, Metric::Cpu, Metric::Gpu, Metric::Ram, Metric::Vram, Metric::Disk, Metric::Battery, Metric::Servers, Metric::Game];
    /// Built-in order of the Card style (ping sits with the tiles, after the hardware).
    pub const CARD: [Metric; 10] =
        [Metric::Net, Metric::Cpu, Metric::Gpu, Metric::Ram, Metric::Vram, Metric::Disk, Metric::Battery, Metric::Ping, Metric::Servers, Metric::Game];
    /// Whether the user's order can move it: in the Card style only the tiles
    /// move (the network block and the servers have fixed places); the other
    /// styles have no VRAM.
    pub fn has_slot(self, card: bool) -> bool {
        match self {
            Metric::Net | Metric::Servers => !card,
            Metric::Vram => card,
            _ => true,
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            Metric::Net => t("Network speed", "Ταχύτητα δικτύου"),
            Metric::Ping => "Ping",
            Metric::Cpu => "CPU",
            Metric::Gpu => "GPU",
            Metric::Ram => "RAM",
            Metric::Vram => "VRAM",
            Metric::Disk => t("Disk", "Δίσκος"),
            Metric::Battery => t("Battery", "Μπαταρία"),
            Metric::Servers => "Servers & sites",
            Metric::Game => t("Games (FPS)", "Παιχνίδια (FPS)"),
        }
    }
}

/// A value that may have been written by a newer Rigvane.
#[derive(Deserialize)]
#[serde(untagged)]
enum Lenient<T> {
    Known(T),
    Unknown(serde::de::IgnoredAny),
}

/// Read a choice; one this version does not know becomes the default instead
/// of making the whole settings file unreadable (which would reset everything).
fn lenient<'de, D: serde::Deserializer<'de>, T: Deserialize<'de> + Default>(d: D) -> Result<T, D::Error> {
    Ok(match Lenient::<T>::deserialize(d)? {
        Lenient::Known(v) => v,
        Lenient::Unknown(_) => T::default(),
    })
}

/// Read a list of choices, leaving out the ones this version does not know.
fn lenient_list<'de, D: serde::Deserializer<'de>, T: Deserialize<'de>>(d: D) -> Result<Vec<T>, D::Error> {
    Ok(match Lenient::<Vec<Lenient<T>>>::deserialize(d)? {
        Lenient::Known(v) => v.into_iter().filter_map(|x| if let Lenient::Known(x) = x { Some(x) } else { None }).collect(),
        Lenient::Unknown(_) => Vec::new(),
    })
}

#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
#[serde(default)]
pub struct Settings {
    #[serde(deserialize_with = "lenient")]
    pub language: Lang,
    #[serde(deserialize_with = "lenient")]
    pub style: Style,
    #[serde(deserialize_with = "lenient")]
    pub theme: Theme,
    /// Follow Windows (Light or Glass) instead of `theme`. Kept apart from
    /// `theme` so that an older Rigvane can still read the file.
    pub theme_auto: bool,
    /// Use `accent` and `accent2` instead of the theme's two graph colours.
    pub custom_colors: bool,
    pub accent: [u8; 3],
    pub accent2: [u8; 3],
    /// The user's own order in the Minimal, Compact and Strip styles; empty means the built-in one.
    #[serde(deserialize_with = "lenient_list")]
    pub order: Vec<Metric>,
    /// The user's own order of the Card tiles; empty means the built-in one.
    #[serde(deserialize_with = "lenient_list")]
    pub order_card: Vec<Metric>,
    #[serde(deserialize_with = "lenient")]
    pub anchor: Anchor,
    pub custom_pos: Option<[f32; 2]>,
    pub margin: f32,
    pub opacity: f32,
    pub scale: f32,
    pub corner: f32,
    #[serde(deserialize_with = "lenient")]
    pub units: Units,
    #[serde(deserialize_with = "lenient")]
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
    /// Drives left out of the widget, by letter ("D:").
    pub hidden_disks: Vec<String>,
    pub show_battery: bool,
    /// Frame rate while a full-screen game is in front (needs Rigvane Sensor).
    pub show_game: bool,
    /// The volume mixer on the widget: the device and the programs playing.
    pub show_sound: bool,
    /// A second tray icon, a speaker, that opens the mixer panel.
    pub tray_volume: bool,
    /// Text and files to the user's other PC.
    pub share: crate::share::ShareSettings,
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
    // notifications off the PC
    pub remote: crate::remote::Channels,
    /// Send a site going down or coming back.
    pub remote_servers: bool,
    /// Send certificates that are about to expire.
    pub remote_ssl: bool,
    /// Send the temperature and ping alerts.
    pub remote_alerts: bool,
    /// When each site was last warned about an expiring certificate (unix
    /// seconds), so a restart does not repeat the day's warning.
    pub ssl_warned: std::collections::HashMap<String, i64>,
    /// Speed test results, oldest first.
    pub speed_tests: Vec<crate::speedtest::Result>,
    /// Version of Rigvane that saved the file. Versions before 1.5.1 do not
    /// know it and leave it out, which is how `guard` tells their files apart.
    pub saved_by: String,
    // updates
    pub check_updates: bool,
    // task manager shortcut
    #[serde(deserialize_with = "lenient")]
    pub taskmgr_button: TaskMgrButton,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            language: Lang::En,
            style: Style::Card,
            theme: Theme::Glass,
            theme_auto: false,
            custom_colors: false,
            accent: [79, 195, 247],
            accent2: [255, 138, 101],
            order: Vec::new(),
            order_card: Vec::new(),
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
            hidden_disks: Vec::new(),
            show_battery: true,
            show_game: true,
            show_sound: false,
            tray_volume: false,
            share: Default::default(),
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
            remote: Default::default(),
            remote_servers: true,
            remote_ssl: true,
            remote_alerts: false,
            ssl_warned: Default::default(),
            speed_tests: Vec::new(),
            saved_by: String::new(),
            check_updates: true,
            taskmgr_button: TaskMgrButton::Always,
        }
    }
}

impl Settings {
    /// Whether servers are checked at all: only when the widget, a Windows
    /// notification or a phone notification uses the result.
    pub fn monitoring(&self) -> bool {
        self.show_monitors || self.notify_monitors || ((self.remote_servers || self.remote_ssl) && self.remote.any())
    }
    /// Colours of the widget: the theme's, with the user's two colours on top when enabled.
    pub fn palette(&self) -> Palette {
        let theme = if self.theme_auto { Theme::auto(SYSTEM_LIGHT.load(Ordering::Relaxed)) } else { self.theme };
        let mut pal = theme.palette();
        if self.custom_colors {
            let [r, g, b] = self.accent;
            pal.down = Color32::from_rgb(r, g, b);
            let [r, g, b] = self.accent2;
            pal.up = Color32::from_rgb(r, g, b);
        }
        pal
    }
    /// Mark the settings as saved by this version.
    pub fn stamp(&mut self) {
        self.saved_by = env!("CARGO_PKG_VERSION").into();
    }
    /// The order to draw in, for the Card style or for the others: the user's,
    /// with anything it leaves out added in the built-in order.
    pub fn ordered(&self, card: bool) -> Vec<Metric> {
        let (own, builtin): (&[Metric], &[Metric]) = if card { (&self.order_card, &Metric::CARD) } else { (&self.order, &Metric::LINE) };
        let mut v: Vec<Metric> = Vec::new();
        for m in own.iter().chain(builtin) {
            if !v.contains(m) {
                v.push(*m);
            }
        }
        v
    }
    /// What the user can reorder in that style, in the current order.
    pub fn movable(&self, card: bool) -> Vec<Metric> {
        self.ordered(card).into_iter().filter(|m| m.has_slot(card)).collect()
    }
    /// Move a metric one place up or down among the ones that style can reorder.
    pub fn move_metric(&mut self, card: bool, m: Metric, up: bool) {
        let list = self.movable(card);
        let Some(i) = list.iter().position(|x| *x == m) else { return };
        let Some(other) = (if up { i.checked_sub(1) } else { Some(i + 1) }).and_then(|j| list.get(j)) else { return };
        let mut v = self.ordered(card);
        if let (Some(a), Some(b)) = (v.iter().position(|x| *x == m), v.iter().position(|x| x == other)) {
            v.swap(a, b);
            *(if card { &mut self.order_card } else { &mut self.order }) = v;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn servers_are_checked_when_anything_uses_the_result() {
        let off = Settings { show_monitors: false, notify_monitors: false, remote_servers: true, remote_ssl: true, ..Settings::default() };
        assert!(!off.monitoring(), "nothing uses the result");
        let mut phone = off.clone();
        phone.remote.discord = crate::secret::Secret("https://discord.com/api/webhooks/1/x".into());
        assert!(phone.monitoring(), "phone notifications alone");
        let mut no_events = phone.clone();
        no_events.remote_servers = false;
        no_events.remote_ssl = false;
        assert!(!no_events.monitoring(), "a channel without site events");
        assert!(Settings { show_monitors: true, ..off.clone() }.monitoring());
        assert!(Settings { notify_monitors: true, ..off }.monitoring());
    }
    #[test]
    fn auto_theme_follows_windows() {
        assert_eq!(Theme::auto(true), Theme::Light);
        assert_eq!(Theme::auto(false), Theme::Glass);
        let s = Settings { theme: Theme::Neon, theme_auto: true, ..Settings::default() };
        assert_eq!(s.palette().bg, Theme::auto(SYSTEM_LIGHT.load(Ordering::Relaxed)).palette().bg);
    }
    /// A file from a newer Rigvane, in the real file format (RON).
    #[test]
    fn choices_from_a_newer_version_do_not_reset_the_rest() {
        let s: Settings = ron::from_str(
            r#"(language:Klingon,style:Hologram,theme:Neon,anchor:Floating(1,2),units:Bits,iface:Named("Ethernet"),order:[Ram,Fans,Net],order_card:"oops",
                taskmgr_button:Sometimes,opacity:0.5,autostart:true,monitors:[(name:"a",target:"example.com")],some_new_field:[1,2])"#,
        )
        .unwrap();
        // unknown choices fall back to the default of that one setting
        assert_eq!((s.language, s.style, s.anchor, s.taskmgr_button), (Lang::En, Style::Card, Anchor::BottomRight, TaskMgrButton::Always));
        assert_eq!((s.order.as_slice(), s.order_card.len()), (&[Metric::Ram, Metric::Net][..], 0));
        // everything this version does know is kept
        assert_eq!((s.theme, s.units, s.iface, s.opacity, s.autostart), (Theme::Neon, Units::Bits, Iface::Named("Ethernet".into()), 0.5, true));
        assert_eq!(s.monitors.len(), 1);
    }
    #[test]
    fn the_task_manager_button_always_shows_unless_turned_off() {
        assert_eq!(Settings::default().taskmgr_button, TaskMgrButton::Always);
        let load = |v: &str| ron::from_str::<Settings>(&format!("(taskmgr_button:{v})")).unwrap().taskmgr_button;
        // up to 2.1.1 it could show on hover only, on top of the text
        assert_eq!((load("Hover"), load("Always"), load("Off")), (TaskMgrButton::Always, TaskMgrButton::Always, TaskMgrButton::Off));
    }
    #[test]
    fn the_volume_icon_in_the_tray_is_off_until_turned_on() {
        assert!(!Settings::default().tray_volume);
        // a file from before 2.1.0 has no such field
        let s: Settings = ron::from_str("(show_sound:true)").unwrap();
        assert!(s.show_sound && !s.tray_volume);
    }
    /// What Rigvane 1.1.0 wrote, shortened: it must load, with nothing reset.
    #[test]
    fn a_file_saved_by_1_1_0_loads() {
        let s: Settings = ron::from_str(
            r#"(language:El,style:Minimal,theme:Forge,anchor:Custom,custom_pos:Some((-521.0,997.0)),margin:14.0,opacity:0.6,units:Bits,iface:Auto,
                show_ping:false,autostart:true,monitors:[(name:"a",target:"https://example.com"),(name:"b",target:"10.0.0.1:445")],taskmgr_button:Always)"#,
        )
        .unwrap();
        assert_eq!((s.language, s.style, s.theme, s.anchor, s.custom_pos), (Lang::El, Style::Minimal, Theme::Forge, Anchor::Custom, Some([-521.0, 997.0])));
        assert_eq!((s.opacity, s.units, s.show_ping, s.autostart, s.monitors.len(), s.taskmgr_button), (0.6, Units::Bits, false, true, 2, TaskMgrButton::Always));
    }
    #[test]
    fn settings_survive_a_save_and_load() {
        let s = Settings {
            language: Lang::El,
            theme_auto: true,
            order: vec![Metric::Ram, Metric::Net],
            iface: Iface::Named("Wi-Fi".into()),
            custom_pos: Some([-521.0, 997.0]),
            monitors: vec![crate::probe::MonitorCfg { name: "a".into(), target: "https://example.com".into() }],
            ..Settings::default()
        };
        let text = ron::to_string(&s).unwrap();
        assert_eq!(ron::from_str::<Settings>(&text).unwrap(), s);
    }
    #[test]
    fn own_colours_replace_the_graph_colours_only_when_enabled() {
        let mut s = Settings { theme: Theme::Neon, accent: [1, 2, 3], accent2: [4, 5, 6], ..Settings::default() };
        assert_eq!(s.palette().down, Theme::Neon.palette().down);
        s.custom_colors = true;
        let p = s.palette();
        assert_eq!((p.down, p.up, p.bg), (Color32::from_rgb(1, 2, 3), Color32::from_rgb(4, 5, 6), Theme::Neon.palette().bg));
    }
    #[test]
    fn order_defaults_to_the_built_in_one() {
        assert_eq!(Settings::default().ordered(true), Metric::CARD.to_vec());
        assert_eq!(Settings::default().ordered(false), Metric::LINE.to_vec());
    }
    #[test]
    fn each_style_family_keeps_its_own_order() {
        let mut s = Settings::default();
        s.move_metric(true, Metric::Ram, true);
        assert_eq!(&s.ordered(true)[1..4], &[Metric::Cpu, Metric::Ram, Metric::Gpu]);
        // the other styles are untouched: ping is still right after the network
        assert_eq!(s.ordered(false), Metric::LINE.to_vec());
    }
    #[test]
    fn a_move_always_changes_what_the_user_sees() {
        let mut s = Settings::default();
        // in Card, CPU is the first tile: nothing above it to swap with (the network block is fixed)
        assert_eq!(s.movable(true)[0], Metric::Cpu);
        s.move_metric(true, Metric::Cpu, true);
        assert!(s.order_card.is_empty());
        // in the other styles RAM jumps over the VRAM that they do not show
        s.move_metric(false, Metric::Ram, false);
        let line = s.movable(false);
        assert!(!line.contains(&Metric::Vram));
        assert_eq!(&line[3..6], &[Metric::Gpu, Metric::Disk, Metric::Ram]);
    }
    #[test]
    fn a_partial_or_repeated_order_still_lists_everything_once() {
        let s = Settings { order: vec![Metric::Ram, Metric::Ram, Metric::Net], ..Settings::default() };
        let v = s.ordered(false);
        assert_eq!(v.len(), 10);
        assert_eq!(&v[..3], &[Metric::Ram, Metric::Net, Metric::Ping]);
    }
    #[test]
    fn moving_a_metric_swaps_it_with_its_neighbour() {
        let mut s = Settings::default();
        s.move_metric(false, Metric::Cpu, true);
        assert_eq!(&s.order[..3], &[Metric::Net, Metric::Cpu, Metric::Ping]);
        s.move_metric(false, Metric::Net, true); // already first
        assert_eq!(s.order[0], Metric::Net);
        s.move_metric(false, Metric::Game, false); // already last
        assert_eq!(s.order[9], Metric::Game);
    }
    #[test]
    fn old_settings_without_the_new_fields_still_load() {
        let old: Settings = serde_json::from_str(r#"{"theme":"Neon"}"#).unwrap();
        assert!(old.order.is_empty() && old.order_card.is_empty() && !old.custom_colors);
    }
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
