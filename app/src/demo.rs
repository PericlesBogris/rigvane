//! `Rigvane.exe --demo <style> <theme> [--lang de] [--pos X,Y] [--scale S] [--hover cpu|ram|gpu|disk|servers] [--page appearance|metrics|history|…]`: a second,
//! throw-away instance with sample servers, used for screenshots. It does not
//! close the running Rigvane, touch its settings or autostart, or show a tray icon.

use crate::overlay::Hover;
use crate::probe::MonitorCfg;
use crate::settings::{Anchor, Settings, Style, Theme};

pub const TITLE: &str = "Rigvane demo";

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Demo {
    pub style: Style,
    pub theme: Theme,
    /// Top-left corner in points; centered on the screen when absent.
    pub pos: Option<[f32; 2]>,
    pub scale: f32,
    /// A popup to keep open, as if the pointer rested on that item.
    pub hover: Option<Hover>,
    /// Open the settings window on this page.
    pub page: Option<crate::ui::Page>,
    /// Interface language, by its two-letter code (`--lang de`).
    pub lang: crate::i18n::Lang,
}

/// `Some` when the arguments ask for demo mode. Names are matched
/// case-insensitively; missing or unknown ones fall back to Card / Glass.
pub fn parse(args: &[String]) -> Option<Demo> {
    let i = args.iter().position(|a| a == "--demo")?;
    let style = args
        .get(i + 1)
        .and_then(|n| Style::ALL.into_iter().find(|s| s.name().eq_ignore_ascii_case(n)))
        .unwrap_or(Style::Card);
    let theme = args
        .get(i + 2)
        .and_then(|n| Theme::ALL.into_iter().find(|t| t.name().eq_ignore_ascii_case(n)))
        .unwrap_or(Theme::Glass);
    let value = |flag: &str| args.iter().position(|a| a == flag).and_then(|j| args.get(j + 1));
    let pos = value("--pos").and_then(|v| {
        let (x, y) = v.split_once(',')?;
        Some([x.trim().parse().ok()?, y.trim().parse().ok()?])
    });
    let scale = value("--scale").and_then(|v| v.parse::<f32>().ok()).filter(|s| (0.5..=3.0).contains(s)).unwrap_or(1.0);
    let hover = value("--hover").and_then(|v| match v.to_ascii_lowercase().as_str() {
        "cpu" => Some(Hover::Cpu),
        "ram" => Some(Hover::Ram),
        "gpu" => Some(Hover::Gpu),
        "disk" => Some(Hover::Disk),
        "servers" => Some(Hover::Servers),
        "net" => Some(Hover::Net),
        _ => None,
    });
    let page = value("--page").and_then(|v| crate::ui::Page::from_name(v));
    let lang = value("--lang").and_then(|v| crate::i18n::Lang::from_code(v)).unwrap_or_default();
    Some(Demo { style, theme, pos, scale, hover, page, lang })
}

/// Sample numbers for what only Rigvane Sensor sends (a game's frame rate,
/// CPU temperature and power, network use per program), so screenshots show
/// them on any PC. `t` is seconds since start; the frame rate moves with it.
/// Real CPU temperature and power stay; the real game and programs are replaced, so no screenshot shows them.
pub fn fill(snap: &mut crate::sys::SysSnap, t: f64) {
    let wobble = (t * 1.7).sin() as f32 * 6.0 + (t * 0.43).sin() as f32 * 3.0;
    snap.game = Some(crate::sys::Game { name: "Game.exe".into(), fps: 141.0 + wobble, low: 97.0 + wobble * 0.5 });
    snap.cpu_temp.get_or_insert(54.0);
    snap.cpu_power.get_or_insert(65.0);
    snap.sensor_live = true;
    let (down, up) = traffic(t);
    let (down, up) = (down as f32, up as f32);
    snap.top.get_or_insert_with(Default::default).net =
        vec![("steam.exe".into(), down * 0.88, up * 0.5), ("chrome.exe".into(), down * 0.08, up * 0.3), ("Discord.exe".into(), down * 0.02, up * 0.15)];
}

/// Sample download and upload in bytes per second at `t` seconds: a download
/// that rises and falls, as when a game updates.
pub fn traffic(t: f64) -> (f64, f64) {
    let wave = ((t * 0.35).sin() * 0.5 + 0.5).powi(2);
    let ripple = (t * 2.3).sin() * 0.5 + 0.5;
    (3.0e6 + wave * 34.0e6 + ripple * 2.0e6, 0.12e6 + wave * 0.3e6 + ripple * 0.05e6)
}

/// Show the sample traffic in the network numbers and graph.
pub fn add_traffic(net: &mut crate::net::NetMonitor, t: f64, dt: f64) {
    let (down, up) = traffic(t);
    net.down = down;
    net.up = up;
    net.session_down += (down * dt) as u64;
    net.session_up += (up * dt) as u64;
    net.peak_down = net.peak_down.max(down);
    net.peak_up = net.peak_up.max(up);
    if let Some(last) = net.history.back_mut() {
        *last = (down as f32, up as f32);
    }
}

/// Sample programs for the volume mixer, so screenshots never show the PC's own.
pub fn audio() -> crate::audio::View {
    use crate::audio::{group, Session, View};
    let s = |pid: u32, exe: &str, volume: f32, muted: bool, peak: f32| Session { pid, exe: exe.into(), display: String::new(), system: exe.is_empty(), volume, muted, peak };
    let mut programs = group(&[s(10, "Game.exe", 0.8, false, 0.55), s(11, "chrome.exe", 0.45, false, 0.2), s(12, "Discord.exe", 0.3, false, 0.35), s(13, "steam.exe", 0.2, true, 0.0), s(0, "", 0.5, false, 0.0)]);
    for p in programs.iter_mut().filter(|p| p.key != crate::audio::SYSTEM) {
        p.playing = true;
    }
    View {
        ready: true,
        no_device: false,
        device: "Speakers (High Definition Audio)".into(),
        master: 0.62,
        master_muted: false,
        master_peak: 0.48,
        programs,
    }
}

pub fn settings(d: Demo) -> Settings {
    let mon = |name: &str, target: &str| MonitorCfg { name: name.into(), target: target.into() };
    let mut share = crate::share::ShareSettings::default();
    share.on = true;
    share.folder = r"C:\Users\x\Downloads\Rigvane".into();
    Settings {
        style: d.style,
        theme: d.theme,
        language: d.lang,
        anchor: if d.pos.is_some() { Anchor::Custom } else { Anchor::Center },
        custom_pos: d.pos,
        scale: d.scale,
        opacity: 0.92,
        monitors: vec![
            mon("GitHub", "https://github.com"),
            mon("Cloudflare DNS", "1.1.1.1"),
            mon("Wikipedia", "https://www.wikipedia.org"),
            mon("Old NAS", "10.255.255.1:445"),
        ],
        monitor_interval_s: 15,
        notify_monitors: false,
        alert_temps: false,
        alert_ping: false,
        check_updates: false,
        speed_tests: vec![
            crate::speedtest::Result { at: 1_796_400_000, down: 61.2e6, up: 11.8e6, ping_ms: 14.0 },
            crate::speedtest::Result { at: 1_796_486_400, down: 58.9e6, up: 12.1e6, ping_ms: 13.0 },
        ],
        share,
        ..Settings::default()
    }
}

/// Made-up PCs with a transfer, for the Send to PC page. The demo opens no port.
pub fn share() -> crate::share_app::View {
    use crate::share::{PcView, Snapshot, Transfer};
    let sending = Transfer { id: String::new(), first: "holiday.mp4".into(), more: 2, done: 13_314_398_618, bytes: 53_794_465_382, speed: 113.0 * 1024.0 * 1024.0, checking: false };
    let pc = |id: &str, name: &str, sending| PcView { id: id.into(), name: name.into(), linked: true, sending, ..Default::default() };
    crate::share_app::View { snap: Snapshot { pcs: vec![pc("1", "LAPTOP", Some(sending)), pc("2", "OFFICE", None)], ..Default::default() }, ..Default::default() }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(a: &[&str]) -> Vec<String> {
        a.iter().map(|s| s.to_string()).collect()
    }
    #[test]
    fn no_flag_no_demo() {
        assert!(parse(&args(&["Rigvane.exe"])).is_none());
    }
    #[test]
    fn reads_style_and_theme() {
        let d = parse(&args(&["x", "--demo", "compact", "NEON"])).unwrap();
        assert_eq!((d.style, d.theme, d.pos, d.scale), (Style::Compact, Theme::Neon, None, 1.0));
    }
    #[test]
    fn defaults_when_missing_or_unknown() {
        let d = parse(&args(&["x", "--demo"])).unwrap();
        assert_eq!((d.style, d.theme), (Style::Card, Theme::Glass));
        let d = parse(&args(&["x", "--demo", "huge", "pink", "--scale", "99"])).unwrap();
        assert_eq!((d.style, d.theme, d.scale), (Style::Card, Theme::Glass, 1.0));
    }
    #[test]
    fn reads_the_settings_page_to_open() {
        assert_eq!(parse(&args(&["x", "--demo", "card", "glass", "--page", "History"])).unwrap().page, Some(crate::ui::Page::History));
        assert_eq!(parse(&args(&["x", "--demo", "--page", "nowhere"])).unwrap().page, None);
        assert_eq!(parse(&args(&["x", "--demo"])).unwrap().page, None);
    }
    #[test]
    fn reads_the_language() {
        let d = parse(&args(&["x", "--demo", "card", "glass", "--lang", "DE"])).unwrap();
        assert_eq!((d.lang, settings(d).language), (crate::i18n::Lang::De, crate::i18n::Lang::De));
        assert_eq!(parse(&args(&["x", "--demo", "--lang", "xx"])).unwrap().lang, crate::i18n::Lang::En);
    }
    #[test]
    fn reads_the_network_hover() {
        assert_eq!(parse(&args(&["x", "--demo", "card", "glass", "--hover", "net"])).unwrap().hover, Some(Hover::Net));
    }
    #[test]
    fn sample_game_power_and_traffic_stand_in_for_the_sensor() {
        let mut snap = crate::sys::SysSnap::default();
        fill(&mut snap, 0.0);
        let game = snap.game.clone().unwrap();
        assert!(game.fps > game.low && game.low > 0.0);
        assert!(snap.cpu_power.is_some() && snap.cpu_temp.is_some() && snap.sensor_live);
        assert_eq!(snap.top.as_ref().unwrap().net.len(), 3);
        // real power stays, but the real programs never show in a screenshot
        let mut real = crate::sys::SysSnap { cpu_power: Some(41.0), ..Default::default() };
        real.top = Some(crate::sys::Top { net: vec![("secret.exe".into(), 1.0, 1.0)], ..Default::default() });
        real.game = Some(crate::sys::Game { name: "private.exe".into(), fps: 60.0, low: 50.0 });
        fill(&mut real, 0.0);
        assert_eq!(real.cpu_power, Some(41.0));
        let names: Vec<_> = real.top.unwrap().net.into_iter().map(|n| n.0).collect();
        assert!(!names.contains(&"secret.exe".to_string()), "{names:?}");
        assert_eq!(real.game.unwrap().name, "Game.exe");
    }
    #[test]
    fn sample_traffic_rises_and_falls_like_a_download() {
        let samples: Vec<(f64, f64)> = (0..200).map(|i| traffic(i as f64 * 0.25)).collect();
        assert!(samples.iter().all(|&(d, u)| d > u && u > 0.0 && d < 50e6));
        let (lo, hi) = samples.iter().fold((f64::MAX, 0.0f64), |(lo, hi), &(d, _)| (lo.min(d), hi.max(d)));
        assert!(hi > 3.0 * lo, "{lo} {hi}");
    }
    #[test]
    fn the_top_programs_add_up_to_no_more_than_the_traffic() {
        for t in [0.0, 3.0, 7.5] {
            let mut snap = crate::sys::SysSnap::default();
            fill(&mut snap, t);
            let sum: f32 = snap.top.unwrap().net.iter().map(|n| n.1).sum();
            assert!((sum as f64) <= traffic(t).0, "{t}");
        }
    }
    #[test]
    fn the_sample_frame_rate_moves_a_little() {
        let (mut a, mut b) = (crate::sys::SysSnap::default(), crate::sys::SysSnap::default());
        fill(&mut a, 0.0);
        fill(&mut b, 1.3);
        assert_ne!(a.game.unwrap().fps, b.game.unwrap().fps);
    }
    #[test]
    fn reads_hover() {
        let d = parse(&args(&["x", "--demo", "card", "glass", "--hover", "GPU"])).unwrap();
        assert_eq!(d.hover, Some(Hover::Gpu));
        assert_eq!(parse(&args(&["x", "--demo", "--hover", "moon"])).unwrap().hover, None);
    }
    #[test]
    fn reads_position_and_scale() {
        let d = parse(&args(&["x", "--demo", "card", "light", "--pos", "40, 60", "--scale", "1.5"])).unwrap();
        assert_eq!((d.pos, d.scale), (Some([40.0, 60.0]), 1.5));
        let s = settings(d);
        assert_eq!((s.anchor, s.custom_pos, s.scale), (Anchor::Custom, Some([40.0, 60.0]), 1.5));
    }
    #[test]
    fn demo_settings_are_quiet() {
        let s = settings(parse(&args(&["x", "--demo", "strip", "forge"])).unwrap());
        assert_eq!((s.style, s.theme, s.anchor), (Style::Strip, Theme::Forge, Anchor::Center));
        assert!(!s.autostart && !s.notify_monitors && !s.check_updates);
        assert_eq!(s.monitors.len(), 4);
    }
}
