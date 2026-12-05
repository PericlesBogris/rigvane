//! `VitalPane.exe --demo <style> <theme> [--lang de] [--pos X,Y] [--scale S] [--hover cpu|ram|gpu|disk|servers] [--page appearance|metrics|history|…]`: a second,
//! throw-away instance with sample servers, used for screenshots. It does not
//! close the running VitalPane, touch its settings or autostart, or show a tray icon.

use crate::overlay::Hover;
use crate::probe::MonitorCfg;
use crate::settings::{Anchor, Settings, Style, Theme};

pub const TITLE: &str = "VitalPane demo";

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
        _ => None,
    });
    let page = value("--page").and_then(|v| crate::ui::Page::from_name(v));
    let lang = value("--lang").and_then(|v| crate::i18n::Lang::from_code(v)).unwrap_or_default();
    Some(Demo { style, theme, pos, scale, hover, page, lang })
}

pub fn settings(d: Demo) -> Settings {
    let mon = |name: &str, target: &str| MonitorCfg { name: name.into(), target: target.into() };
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
        ..Settings::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(a: &[&str]) -> Vec<String> {
        a.iter().map(|s| s.to_string()).collect()
    }
    #[test]
    fn no_flag_no_demo() {
        assert!(parse(&args(&["VitalPane.exe"])).is_none());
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
