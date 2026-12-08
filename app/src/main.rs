#![cfg_attr(windows, windows_subsystem = "windows")]

mod audio;
mod demo;
mod explorer;
mod gpu;
mod guard;
mod history;
mod i18n;
mod net;
mod notify;
mod probe;
mod remote;
mod update;
mod uptime;
mod overlay;
mod platform;
mod sensor_client;
mod sensor_install;
mod secret;
mod speedtest;
mod settings;
mod share;
mod share_app;
mod start;
mod ssl;
mod sys;
mod tray_mixer;
mod ui;

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use eframe::egui;
use egui::{FontData, FontDefinitions, FontFamily, Sense, ViewportBuilder, ViewportCommand, ViewportId, WindowLevel};
use tray_icon::menu::{Menu, MenuEvent, MenuId, MenuItem, PredefinedMenuItem};
use tray_icon::{MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};
use global_hotkey::hotkey::{Code, HotKey, Modifiers};
use global_hotkey::{GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState};

use i18n::t;
use net::NetMonitor;
use settings::{Anchor, Settings};

struct Tray {
    icon: TrayIcon,
    /// In menu order, relabelled when the language changes.
    items: [MenuItem; 7],
    lang: i18n::Lang,
    settings_id: MenuId,
    history_id: MenuId,
    mixer_id: MenuId,
    toggle_id: MenuId,
    taskmgr_id: MenuId,
    update_id: MenuId,
    quit_id: MenuId,
}

struct App {
    s: Settings,
    applied: Option<Settings>,
    net: NetMonitor,
    history: history::History,
    started: Instant,
    /// History time at `started` (the demo begins with an hour of samples).
    history_t0: f64,
    procs_wanted: Arc<std::sync::atomic::AtomicBool>,
    /// The popup opened last; its window is kept between uses.
    popup: Option<overlay::Hover>,
    /// Windows' frame is off the popup's window.
    popup_bare: bool,
    /// Demo mode: a popup kept open without the pointer.
    demo_hover: Option<overlay::Hover>,
    /// Running as `--demo`: sample numbers fill what the sensor does not send.
    demo: bool,
    sys: sys::Shared,
    sensor: sensor_client::SensorShared,
    sensor_probe: sensor_install::Probe,
    sensor_op: Arc<Mutex<sensor_install::SensorOp>>,
    cpu_supported: bool,
    sys_interval: Arc<std::sync::Mutex<u64>>,
    snap: sys::SysSnap,
    last_tick: Instant,
    show_settings: bool,
    tray: Option<Tray>,
    last_size: egui::Vec2,
    last_monitor: Option<egui::Vec2>,
    autostart_error: Option<String>,
    _hotkeys: Option<GlobalHotKeyManager>,
    hk_toggle: u32,
    hk_settings: u32,
    /// The shortcuts pressed, each with the window in front at that moment.
    pressed: std::sync::mpsc::Receiver<(u32, explorer::Front)>,
    last_tooltip: Instant,
    last_dock_check: Instant,
    quitting: bool,
    focus_settings: bool,
    page: ui::Page,
    /// Started the first time the volume mixer is shown.
    mixer: Option<audio::Mixer>,
    /// Its reading for this frame, while the widget or the settings show it.
    audio_view: Option<audio::View>,
    /// The speaker in the tray, while the setting is on.
    vol_tray: Option<TrayIcon>,
    /// The mixer panel is open, placed for a click on this rect (screen pixels).
    panel: Option<egui::Rect>,
    /// The panel has had the focus since it opened (losing it then closes it).
    panel_focused: bool,
    /// When the panel opened, and how often it asked for the focus since.
    panel_opened_at: Instant,
    panel_focus_asks: u8,
    /// The panel window's points per pixel, once it has been shown.
    panel_ppp: Option<f32>,
    /// The height the panel's content asked for in its last frame.
    panel_want: Option<f32>,
    /// When the panel last closed because it lost the focus: the dock click
    /// that took it should not open it again at once.
    panel_closed_at: Option<Instant>,
    /// The panel lost the focus to a press on the speaker: the click that
    /// press ends closed it, so it should not open it again.
    swallow_speaker_click: Option<Instant>,
    /// The speaker's tooltip, in the language it was made in.
    vol_tip: &'static str,
    /// Until when to look for Windows' entry of a new speaker, to show it on
    /// the taskbar rather than among the hidden icons.
    promote_until: Option<Instant>,
    /// Set when the "Rigvane volume" shortcut asks for the panel.
    open_mixer: Arc<std::sync::atomic::AtomicBool>,
    // ping / monitors / updates / alerts
    ping_target: Arc<Mutex<String>>,
    ping: Arc<Mutex<probe::PingState>>,
    ping_snap: probe::PingState,
    mon_cfg: Arc<Mutex<probe::MonConfig>>,
    mons: Arc<Mutex<probe::MonShared>>,
    mon_snap: Vec<probe::MonState>,
    upd: update::Shared,
    upd_snap: update::Status,
    last_update_check: Option<Instant>,
    update_notified: Option<String>,
    remote_status: remote::Status,
    /// A chat ID found by "Find", waiting to go into the settings.
    telegram_chat: Arc<Mutex<Option<String>>>,
    speed: speedtest::Shared,
    cpu_alarm: notify::Alarm,
    gpu_alarm: notify::Alarm,
    ping_alarm: notify::Alarm,
    /// Send to PC.
    share: share_app::ShareApp,
    /// The user said to quit although files are on their way.
    quit_anyway: Arc<std::sync::atomic::AtomicBool>,
    /// That question is open.
    quit_asked: Arc<std::sync::atomic::AtomicBool>,
}

/// Title of the window with the details; it is also found by it.
const POPUP_TITLE: &str = "Rigvane · details";

pub(crate) fn install_fonts(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::default();
    let mut prop_front: Vec<String> = Vec::new();
    for (key, file) in [("segoe", "segoeui.ttf"), ("segoe-sym", "seguisym.ttf")] {
        if let Some(bytes) = platform::system_font(file) {
            fonts.font_data.insert(key.into(), Arc::new(FontData::from_owned(bytes)));
            prop_front.push(key.into());
        }
    }
    let prop = fonts.families.entry(FontFamily::Proportional).or_default();
    for (i, k) in prop_front.iter().enumerate() {
        prop.insert(i, k.clone());
    }
    let mut semi = prop.clone();
    if let Some(bytes) = platform::system_font("seguisb.ttf") {
        fonts.font_data.insert("segoe-semibold".into(), Arc::new(FontData::from_owned(bytes)));
        semi.insert(0, "segoe-semibold".into());
    }
    fonts.families.insert(FontFamily::Name("semibold".into()), semi.clone());
    // Windows 11 Fluent icons, or Windows 10 MDL2 icons
    let mut icons = semi;
    for file in ["SegoeIcons.ttf", "segmdl2.ttf"] {
        if let Some(bytes) = platform::system_font(file) {
            fonts.font_data.insert("icons".into(), Arc::new(FontData::from_owned(bytes)));
            icons.insert(0, "icons".into());
            ui::HAS_ICONS.store(true, std::sync::atomic::Ordering::Relaxed);
            break;
        }
    }
    fonts.families.insert(FontFamily::Name("icons".into()), icons);
    ctx.set_fonts(fonts);
}

/// Tray menu texts: settings, history, mixer, show/hide, Task Manager, check for update, quit.
fn tray_texts() -> [&'static str; 7] {
    [
        t("Settings…", "Ρυθμίσεις…"),
        t("History…", "Ιστορικό…"),
        t("Volume mixer…", "Μίκτης έντασης…"),
        t("Show / Hide", "Εμφάνιση / Απόκρυψη"),
        t("Task Manager", "Διαχείριση εργασιών"),
        t("Check for updates", "Έλεγχος για ενημέρωση"),
        t("Quit", "Έξοδος"),
    ]
}

fn build_tray() -> Option<Tray> {
    let menu = Menu::new();
    let [a, h, m, b, tm, c, d] = tray_texts();
    let settings_item = MenuItem::new(a, true, None);
    let history_item = MenuItem::new(h, true, None);
    let mixer_item = MenuItem::new(m, true, None);
    let toggle_item = MenuItem::new(b, true, None);
    let taskmgr_item = MenuItem::new(tm, true, None);
    let update_item = MenuItem::new(c, true, None);
    let quit_item = MenuItem::new(d, true, None);
    menu.append_items(&[
        &settings_item,
        &history_item,
        &mixer_item,
        &toggle_item,
        &taskmgr_item,
        &PredefinedMenuItem::separator(),
        &update_item,
        &PredefinedMenuItem::separator(),
        &quit_item,
    ])
    .ok()?;
    let icon = tray_icon::Icon::from_rgba(platform::icon_rgba(32), 32, 32).ok()?;
    let tray = TrayIconBuilder::new()
        .with_menu(Box::new(menu))
        .with_tooltip("Rigvane")
        .with_icon(icon)
        .with_menu_on_left_click(false)
        .build()
        .ok()?;
    Some(Tray {
        icon: tray,
        settings_id: settings_item.id().clone(),
        history_id: history_item.id().clone(),
        mixer_id: mixer_item.id().clone(),
        toggle_id: toggle_item.id().clone(),
        taskmgr_id: taskmgr_item.id().clone(),
        update_id: update_item.id().clone(),
        quit_id: quit_item.id().clone(),
        items: [settings_item, history_item, mixer_item, toggle_item, taskmgr_item, update_item, quit_item],
        lang: i18n::lang(),
    })
}

impl App {
    fn new(cc: &eframe::CreationContext<'_>, demo: Option<demo::Demo>, open_mixer: bool) -> Self {
        let open_mixer = Arc::new(std::sync::atomic::AtomicBool::new(open_mixer));
        if demo.is_none() {
            tray_mixer::listen(cc.egui_ctx.clone(), open_mixer.clone());
        }
        install_fonts(&cc.egui_ctx);
        cc.egui_ctx.set_visuals(egui::Visuals::dark());
        cc.egui_ctx.all_styles_mut(|st| {
            st.spacing.item_spacing = egui::vec2(8.0, 6.0);
            st.spacing.button_padding = egui::vec2(10.0, 5.0);
            st.visuals.selection.bg_fill = egui::Color32::from_rgb(40, 110, 150);
            st.visuals.widgets.hovered.corner_radius = egui::CornerRadius::same(6);
            st.visuals.widgets.inactive.corner_radius = egui::CornerRadius::same(6);
            st.visuals.widgets.active.corner_radius = egui::CornerRadius::same(6);
        });

        let mut s: Settings = match demo {
            Some(d) => demo::settings(d),
            // A first start speaks the Windows display language when there is a table for it.
            None => cc.storage.and_then(|st| eframe::get_value(st, eframe::APP_KEY)).unwrap_or_else(|| Settings {
                language: i18n::Lang::from_windows(platform::ui_langid()),
                ..Settings::default()
            }),
        };
        // Marked as this version from the start, so the first save changes nothing else.
        s.stamp();
        i18n::set(s.language);
        let mut net = NetMonitor::new();
        net.tick(&s.iface, s.history_secs);

        // Global shortcuts: Ctrl+Alt+N show/hide, Ctrl+Alt+M settings.
        let toggle = HotKey::new(Some(Modifiers::CONTROL | Modifiers::ALT), Code::KeyN);
        let settings_hk = HotKey::new(Some(Modifiers::CONTROL | Modifiers::ALT), Code::KeyM);
        let (press, pressed) = std::sync::mpsc::channel();
        let ctx = cc.egui_ctx.clone();
        GlobalHotKeyEvent::set_event_handler(Some(move |ev: GlobalHotKeyEvent| {
            if ev.state == HotKeyState::Pressed {
                // (a moment later the keys may have moved the focus)
                let _ = press.send((ev.id, explorer::front()));
                ctx.request_repaint();
            }
        }));
        let hotkeys = GlobalHotKeyManager::new().ok().map(|m| {
            let _ = m.register(toggle);
            let _ = m.register(settings_hk);
            m
        });
        let sys_interval = Arc::new(std::sync::Mutex::new(s.interval_ms));
        let sensor = sensor_client::spawn();
        let procs_wanted = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let sys = sys::spawn(sys_interval.clone(), sensor.clone(), procs_wanted.clone());
        notify::init();
        std::thread::spawn(update::cleanup_old);
        let ping_target = Arc::new(Mutex::new(s.ping_target.clone()));
        let ping = probe::spawn_ping(ping_target.clone());
        let mon_cfg = Arc::new(Mutex::new(probe::MonConfig {
            list: s.monitors.clone(),
            interval_s: s.monitor_interval_s,
            enabled: s.monitoring(),
            run_now: true,
            ssl_warned: s.ssl_warned.clone(),
        }));
        let mons = probe::spawn_monitors(mon_cfg.clone());
        // The demo starts with an hour of sample history, for screenshots of the History page.
        let (history, history_t0) = match demo {
            Some(_) => (history::History::sample_hour(), 3600.0),
            None => (history::History::default(), 0.0),
        };
        let started = Instant::now();
        Self {
            history,
            started,
            history_t0,
            ping_target,
            ping,
            ping_snap: probe::PingState::default(),
            mon_cfg,
            mons,
            mon_snap: Vec::new(),
            upd: Arc::new(Mutex::new(update::Status::Idle)),
            upd_snap: update::Status::Idle,
            last_update_check: None,
            update_notified: None,
            remote_status: Default::default(),
            telegram_chat: Default::default(),
            speed: Default::default(),
            cpu_alarm: notify::Alarm::default(),
            gpu_alarm: notify::Alarm::default(),
            ping_alarm: notify::Alarm::default(),
            share: share_app::ShareApp::new(if demo.is_some() { demo::share() } else { Default::default() }),
            quit_anyway: Default::default(),
            quit_asked: Default::default(),
            procs_wanted,
            popup: None,
            popup_bare: false,
            demo_hover: demo.and_then(|d| d.hover),
            demo: demo.is_some(),
            sys,
            sensor,
            sensor_probe: sensor_install::Probe::default(),
            sensor_op: Arc::new(Mutex::new(sensor_install::SensorOp::Idle)),
            cpu_supported: cpu_supported(),
            sys_interval,
            snap: sys::SysSnap::default(),
            show_settings: demo.is_some_and(|d| d.page.is_some()),
            applied: None,
            net,
            last_tick: Instant::now(),
            tray: if demo.is_some() { None } else { build_tray() },
            last_size: egui::Vec2::ZERO,
            last_monitor: None,
            autostart_error: None,
            _hotkeys: hotkeys,
            hk_toggle: toggle.id(),
            hk_settings: settings_hk.id(),
            pressed,
            last_tooltip: Instant::now(),
            last_dock_check: Instant::now() - Duration::from_secs(1),
            quitting: false,
            focus_settings: false,
            page: demo.and_then(|d| d.page).unwrap_or_default(),
            mixer: demo.map(|_| audio::Mixer::demo(demo::audio())),
            audio_view: None,
            vol_tray: None,
            panel: None,
            panel_focused: false,
            panel_opened_at: Instant::now(),
            panel_focus_asks: 0,
            panel_ppp: None,
            panel_want: None,
            panel_closed_at: None,
            swallow_speaker_click: None,
            vol_tip: "",
            promote_until: None,
            open_mixer,
            s,
        }
    }

    /// Open the mixer panel for a click on `at` (screen pixels), or at the pointer.
    fn open_panel(&mut self, at: Option<egui::Rect>) {
        if self.panel.is_some() {
            return;
        }
        let at = at
            .or_else(|| tray_mixer::cursor_px().map(|[x, y]| egui::Rect::from_center_size(egui::pos2(x as f32, y as f32), egui::Vec2::splat(1.0))))
            // no pointer either: the primary monitor's tray corner
            .unwrap_or_else(|| {
                let work = tray_mixer::monitor_at([0, 0]).map(|m| m.work).unwrap_or(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1920.0, 1040.0)));
                egui::Rect::from_center_size(work.right_bottom(), egui::Vec2::splat(1.0))
            });
        self.panel = Some(at);
        self.panel_focused = false;
        self.panel_opened_at = Instant::now();
        self.panel_focus_asks = 0;
        self.panel_ppp = None;
        self.panel_want = None;
    }

    fn close_panel(&mut self) {
        self.panel = None;
    }

    /// The tray's speaker was clicked: open the panel there, or close it.
    fn click_speaker(&mut self, icon: tray_icon::Rect) {
        if self.panel.is_some() {
            self.close_panel();
            return;
        }
        // the press of this click took the open panel's focus and closed it
        if self.swallow_speaker_click.take().is_some_and(|t| t.elapsed() < Duration::from_secs(3)) {
            return;
        }
        let r = egui::Rect::from_min_size(
            egui::pos2(icon.position.x as f32, icon.position.y as f32),
            egui::vec2(icon.size.width as f32, icon.size.height as f32),
        );
        self.open_panel(Some(r));
    }

    /// The "Rigvane volume" shortcut was started: open the panel, or close it.
    fn shortcut_mixer(&mut self) {
        if self.panel.is_some() {
            self.close_panel();
        } else if !self.panel_closed_at.is_some_and(|t| t.elapsed() < Duration::from_millis(1500)) {
            // (a dock click that just took the panel's focus closed it: done)
            self.open_panel(None);
        }
    }

    /// The mixer panel, while open: closes on Esc, or when it loses the focus.
    fn show_panel(&mut self, ctx: &egui::Context) {
        let Some(at) = self.panel else { return };
        let programs = self.audio_view.as_ref().map(|v| v.programs.len()).unwrap_or(0);
        // what the content asked for, up to about 8 programs (then it scrolls);
        // the first frame guesses
        let height = self.panel_want.map_or(tray_mixer::panel_height(programs), |h| h.min(tray_mixer::panel_height(8)).ceil());
        let size = egui::vec2(tray_mixer::PANEL_W, height);
        // all in the pixels of the monitor it opens on, which may not be the widget's
        let c = at.center();
        let mon = tray_mixer::monitor_at([c.x as i32, c.y as i32]).unwrap_or(tray_mixer::Monitor {
            work: egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1920.0, 1040.0)),
            scale: 1.0,
        });
        let (pos_px, size) = tray_mixer::place(at, size, mon.work, mon.scale);
        // egui turns points back into pixels with the panel window's own scale:
        // until it has one, the scale of the primary monitor, where it is made
        let ppp = self.panel_ppp.unwrap_or_else(|| tray_mixer::monitor_at([0, 0]).map_or(1.0, |m| m.scale) * ctx.zoom_factor());
        let pos = (pos_px.to_vec2() / ppp).to_pos2();
        let view = self.audio_view.clone();
        // ask for the focus when it opens, and once more a moment later
        let ask = !self.panel_focused
            && match self.panel_focus_asks {
                0 => true,
                1 => self.panel_opened_at.elapsed() > Duration::from_millis(300),
                _ => false,
            };
        let mut act = ui::PanelAction::None;
        let (mut esc, mut focused, mut panel_ppp, mut want) = (false, None, None, None);
        let id = ViewportId::from_hash_of("rigvane-mixer");
        ctx.show_viewport_immediate(
            id,
            ViewportBuilder::default()
                .with_title(panel_title())
                .with_decorations(false)
                .with_resizable(false)
                .with_taskbar(false)
                .with_always_on_top()
                .with_active(true)
                .with_inner_size(size)
                .with_position(pos)
                .with_icon(tray_mixer::window_icon()),
            |ui, _class| {
                // egui may run this twice in one frame, and only the first run
                // sees the click: keep what any run did
                let (a, w) = ui::mixer_panel(ui, view.as_ref());
                if !matches!(a, ui::PanelAction::None) {
                    act = a;
                }
                want = Some(w);
                let (e, f) = ui.input(|i| (i.key_pressed(egui::Key::Escape), i.viewport().focused));
                (esc, focused) = (esc || e, f);
                panel_ppp = Some(ui.ctx().pixels_per_point());
            },
        );
        self.panel_ppp = panel_ppp.or(self.panel_ppp);
        self.panel_want = want.or(self.panel_want);
        if ask {
            self.panel_focus_asks += 1;
            ctx.send_viewport_cmd_to(id, ViewportCommand::Focus);
        }
        let mut close = esc;
        match focused {
            Some(true) => self.panel_focused = true,
            Some(false) if self.panel_focused => {
                close = true;
                self.panel_closed_at = Some(Instant::now());
                // lost to a press on the speaker: its click is the closing one
                let on_speaker = self.vol_tray.as_ref().and_then(|v| v.rect()).zip(tray_mixer::cursor_px()).is_some_and(|(r, [x, y])| {
                    let (x, y) = (x as f64, y as f64);
                    x >= r.position.x && y >= r.position.y && x < r.position.x + r.size.width as f64 && y < r.position.y + r.size.height as f64
                });
                if on_speaker {
                    self.swallow_speaker_click = Some(Instant::now());
                }
            }
            _ => {}
        }
        match act {
            ui::PanelAction::Audio(cmd) => {
                if let Some(m) = &self.mixer {
                    m.send(cmd);
                }
            }
            ui::PanelAction::OpenSettings => {
                close = true;
                self.show_settings = true;
                self.focus_settings = true;
                self.page = ui::Page::Sound;
            }
            ui::PanelAction::None => {}
        }
        if close {
            self.close_panel();
        }
    }

    /// Keep the tray's speaker in step with the setting.
    fn sync_speaker(&mut self) {
        match (self.s.tray_volume, self.vol_tray.is_some()) {
            (true, false) => {
                let icon = tray_mixer::volume_rgba(32);
                let icon = tray_icon::Icon::from_rgba(icon, 32, 32).ok();
                self.vol_tip = panel_title();
                self.vol_tray = icon.and_then(|icon| TrayIconBuilder::new().with_tooltip(self.vol_tip).with_icon(icon).build().ok());
                self.promote_until = self.vol_tray.is_some().then(|| Instant::now() + Duration::from_secs(15));
            }
            (false, true) => self.vol_tray = None,
            (true, true) => {
                if self.vol_tip != panel_title() {
                    self.vol_tip = panel_title();
                    if let Some(v) = &self.vol_tray {
                        let _ = v.set_tooltip(Some(self.vol_tip));
                    }
                }
            }
            _ => {}
        }
    }

    /// The "Rigvane volume" shortcut, written fresh so it points at this exe.
    fn shortcut(&self, dir: Option<std::path::PathBuf>) -> Result<std::path::PathBuf, String> {
        let dir = dir.ok_or("no folder")?;
        let exe = std::env::current_exe().map_err(|e| e.to_string())?;
        let lnk = tray_mixer::shortcut_path(&dir);
        tray_mixer::create_shortcut(&lnk, &exe)?;
        Ok(lnk)
    }

    /// The monitor's work area (without the taskbar), in points.
    fn work_area(&self, ctx: &egui::Context) -> Option<egui::Rect> {
        let ppp = ctx.input(|i| i.viewport().native_pixels_per_point.unwrap_or(1.0));
        let [l, t, r, b] = platform::work_area_px()?;
        Some(egui::Rect::from_min_max(egui::pos2(l as f32 / ppp, t as f32 / ppp), egui::pos2(r as f32 / ppp, b as f32 / ppp)))
    }

    /// Where the overlay should sit for the current anchor, in points.
    fn target_pos(&self, ctx: &egui::Context, size: egui::Vec2) -> Option<egui::Pos2> {
        let (fx, fy) = self.s.anchor.factors()?;
        let (monitor, ppp) = ctx.input(|i| {
            let v = i.viewport();
            (v.monitor_size, v.native_pixels_per_point.unwrap_or(1.0))
        });
        let area = match platform::work_area_px() {
            Some([l, t, r, b]) => egui::Rect::from_min_max(
                egui::pos2(l as f32 / ppp, t as f32 / ppp),
                egui::pos2(r as f32 / ppp, b as f32 / ppp),
            ),
            None => egui::Rect::from_min_size(egui::Pos2::ZERO, monitor?),
        };
        let m = self.s.margin;
        let inner = area.shrink(m);
        Some(egui::pos2(
            inner.left() + (inner.width() - size.x) * fx,
            inner.top() + (inner.height() - size.y) * fy,
        ))
    }

    /// Push window commands whenever the settings that affect the window change.
    fn apply_window(&mut self, ctx: &egui::Context) {
        let data = overlay::Data { net: &self.net, sys: &self.snap, ping: &self.ping_snap, mons: &self.mon_snap, audio: self.audio_view.as_ref() };
        let size = overlay::size(&self.s, &data);
        let monitor = ctx.input(|i| i.viewport().monitor_size);
        let prev = self.applied.clone();
        let changed = prev.as_ref() != Some(&self.s);
        let size_changed = size != self.last_size;
        let monitor_changed = monitor.is_some() && monitor != self.last_monitor;

        if size_changed {
            ctx.send_viewport_cmd(ViewportCommand::InnerSize(size));
            self.last_size = size;
        }

        let anchor_related = prev.as_ref().map_or(true, |p| {
            p.anchor != self.s.anchor || p.margin != self.s.margin
        });
        if size_changed || monitor_changed || anchor_related {
            if let Some(pos) = self.target_pos(ctx, size) {
                ctx.send_viewport_cmd(ViewportCommand::OuterPosition(pos));
            } else if prev.is_none() {
                if let Some([x, y]) = self.s.custom_pos {
                    ctx.send_viewport_cmd(ViewportCommand::OuterPosition(egui::pos2(x, y)));
                }
            }
        }
        if monitor.is_some() {
            self.last_monitor = monitor;
        }

        if changed {
            let first = prev.is_none();
            if first || prev.as_ref().unwrap().always_on_top != self.s.always_on_top {
                ctx.send_viewport_cmd(ViewportCommand::WindowLevel(if self.s.always_on_top {
                    WindowLevel::AlwaysOnTop
                } else {
                    WindowLevel::Normal
                }));
            }
            if first || prev.as_ref().unwrap().click_through != self.s.click_through {
                ctx.send_viewport_cmd(ViewportCommand::MousePassthrough(self.s.click_through));
            }
            if !first && prev.as_ref().unwrap().autostart != self.s.autostart {
                self.autostart_error = platform::set_autostart(self.s.autostart).err();
            }
            if first || prev.as_ref().unwrap().hidden != self.s.hidden {
                ctx.send_viewport_cmd(ViewportCommand::Visible(!self.s.hidden));
            }
            self.applied = Some(self.s.clone());
        }
    }

    fn poll_tray(&mut self, ctx: &egui::Context) {
        i18n::set(self.s.language);
        if let Some(tray) = &mut self.tray {
            if tray.lang != self.s.language {
                tray.lang = self.s.language;
                for (item, text) in tray.items.iter().zip(tray_texts()) {
                    item.set_text(text);
                }
            }
        }
        // (no tray at all in the demo)
        if self.tray.is_some() {
            self.sync_speaker();
        }
        if self.open_mixer.swap(false, std::sync::atomic::Ordering::Relaxed) {
            self.shortcut_mixer();
        }
        let Some(tray) = &self.tray else { return };
        let main_id = tray.icon.id().clone();
        let speaker_id = self.vol_tray.as_ref().map(|v| v.id().clone());
        let mut speaker_click = None;
        let mut quit = false;
        while let Ok(ev) = MenuEvent::receiver().try_recv() {
            if ev.id == tray.settings_id {
                self.show_settings = true;
                self.focus_settings = true;
            } else if ev.id == tray.history_id {
                self.show_settings = true;
                self.focus_settings = true;
                self.page = ui::Page::History;
            } else if ev.id == tray.mixer_id {
                self.show_settings = true;
                self.focus_settings = true;
                self.page = ui::Page::Sound;
            } else if ev.id == tray.toggle_id {
                self.s.hidden = !self.s.hidden;
            } else if ev.id == tray.taskmgr_id {
                platform::open_task_manager();
            } else if ev.id == tray.update_id {
                update::check(self.upd.clone());
                self.last_update_check = Some(Instant::now());
                self.update_notified = None;
                self.show_settings = true;
            } else if ev.id == tray.quit_id {
                quit = true;
            }
        }
        while let Ok(ev) = TrayIconEvent::receiver().try_recv() {
            match ev {
                TrayIconEvent::Click { id, rect, button: MouseButton::Left, button_state: MouseButtonState::Up, .. } if Some(&id) == speaker_id.as_ref() => {
                    speaker_click = Some(rect);
                }
                // the speaker's other clicks, and anything not from the main icon
                TrayIconEvent::Click { id, .. } if id != main_id => {}
                // Left click opens / closes the settings window.
                TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } => {
                    self.show_settings = !self.show_settings;
                    if self.show_settings {
                        self.focus_settings = true;
                    }
                }
                // Middle click shows / hides the widget.
                TrayIconEvent::Click { button: MouseButton::Middle, button_state: MouseButtonState::Up, .. } => {
                    self.s.hidden = !self.s.hidden;
                }
                _ => {}
            }
        }
        while let Ok((id, at)) = self.pressed.try_recv() {
            if id == self.hk_toggle {
                self.s.hidden = !self.s.hidden;
            } else if id == self.hk_settings {
                self.show_settings = !self.show_settings;
                self.focus_settings = self.show_settings;
            } else if self.share.is_hotkey(id) {
                self.share.send(&self.s.share, at);
            }
        }
        // Live numbers in the tray tooltip.
        if self.last_tooltip.elapsed() >= Duration::from_millis(self.s.interval_ms) {
            self.last_tooltip = Instant::now();
            let (d, du) = net::fmt_rate(self.net.down, self.s.units);
            let (u, uu) = net::fmt_rate(self.net.up, self.s.units);
            let files = self.share.tooltip().map(|l| l + "\n").unwrap_or_default();
            let mut tip = format!("Rigvane\n{files}↓ {d} {du}   ↑ {u} {uu}\nCPU {:.0}%", self.snap.cpu_usage);
            if let Some(t) = self.snap.cpu_temp {
                tip += &format!(" · {t:.0}°C");
            }
            if let Some(g) = &self.snap.gpu {
                tip += &format!("\nGPU {:.0}%", g.usage);
                if let Some(t) = g.temp {
                    tip += &format!(" · {t:.0}°C");
                }
            }
            if self.snap.ram_total > 0 {
                tip += &format!("\nRAM {:.0}%", self.snap.ram_used as f32 / self.snap.ram_total as f32 * 100.0);
            }
            let _ = tray.icon.set_tooltip(Some(tip));
        }
        if let Some(rect) = speaker_click {
            self.click_speaker(rect);
        }
        if quit {
            self.quit(ctx);
        }
        // ui() isn't called while the overlay is hidden; keep it running if
        // the settings window or the mixer panel is open so it stays alive.
        if self.s.hidden && (self.show_settings || self.panel.is_some()) {
            ctx.send_viewport_cmd(ViewportCommand::RequestPaintWhileHidden);
        }
        // While hidden, ui() isn't called, so un-hide from here.
        if self.applied.as_ref().is_some_and(|a| a.hidden && !self.s.hidden) {
            ctx.send_viewport_cmd(ViewportCommand::Visible(true));
        }
    }
}

impl App {
    /// End Rigvane. While files are on their way it asks first.
    fn quit(&mut self, ctx: &egui::Context) {
        if !self.share.busy() {
            self.quitting = true;
            ctx.send_viewport_cmd(ViewportCommand::Close);
            return;
        }
        if self.quit_asked.swap(true, std::sync::atomic::Ordering::Relaxed) {
            return;
        }
        let (yes, asked, ctx) = (self.quit_anyway.clone(), self.quit_asked.clone(), ctx.clone());
        std::thread::spawn(move || {
            if platform::ask_yes_no(share_app::quit_question()) {
                yes.store(true, std::sync::atomic::Ordering::Relaxed);
                ctx.request_repaint();
            }
            asked.store(false, std::sync::atomic::Ordering::Relaxed);
        });
    }

    /// Exchange settings and results with the background threads.
    fn sync_background(&mut self) {
        if let Ok(mut t) = self.ping_target.try_lock() {
            if *t != self.s.ping_target {
                *t = self.s.ping_target.clone();
            }
        }
        if let Ok(p) = self.ping.try_lock() {
            self.ping_snap = p.clone();
        }
        if let Ok(mut c) = self.mon_cfg.try_lock() {
            if c.list != self.s.monitors {
                c.list = self.s.monitors.clone();
                c.run_now = true;
            }
            c.interval_s = self.s.monitor_interval_s;
            c.enabled = self.s.monitoring();
            if c.ssl_warned != self.s.ssl_warned {
                c.ssl_warned = self.s.ssl_warned.clone();
            }
        }
        let mut events = Vec::new();
        if let Ok(mut m) = self.mons.try_lock() {
            self.mon_snap = m.states.clone();
            events = std::mem::take(&mut m.events);
        }
        for ev in events {
            if let probe::MonEvent::SslExpiring { target, at, .. } = &ev {
                let s = &mut self.s;
                s.ssl_warned.insert(target.clone(), *at);
                let monitors = &s.monitors;
                s.ssl_warned.retain(|k, _| monitors.iter().any(|m| m.target.trim() == k));
            }
            let (event, title, body) = server_notice(ev);
            if self.s.notify_monitors {
                notify::toast(&title, &body);
            }
            let wanted = if event == remote::Event::Ssl { self.s.remote_ssl } else { self.s.remote_servers };
            if wanted {
                remote::send(&self.s.remote, event, &title, &body);
            }
        }
        if let Ok(u) = self.upd.try_lock() {
            self.upd_snap = u.clone();
        }
        // automatic update check: 15 s after start, then every 6 h
        if self.s.check_updates {
            let due = match self.last_update_check {
                None => true,
                Some(t) => t.elapsed() >= Duration::from_secs(6 * 3600),
            };
            if due && self.net.history.len() > 15 {
                self.last_update_check = Some(Instant::now());
                update::check(self.upd.clone());
            }
        }
        if let update::Status::Available { version, .. } = &self.upd_snap {
            if self.update_notified.as_deref() != Some(version.as_str()) {
                self.update_notified = Some(version.clone());
                notify::toast(
                    &t("New Rigvane version {v}", "Νέα έκδοση Rigvane {v}").replace("{v}", version),
                    &match update::this_manager() {
                        Some(m) => format!("{} {}", t("Update it with:", "Ενημέρωσέ το με:"), m.command()),
                        None => t("Open Settings → Updates to install it.", "Άνοιξε τις ρυθμίσεις → Ενημερώσεις για εγκατάσταση.").to_string(),
                    },
                );
            }
        }
    }

    /// A temperature or ping alert: a Windows toast, and off the PC when chosen.
    fn alert(&self, title: &str, body: &str) {
        notify::toast(title, body);
        if self.s.remote_alerts {
            remote::send(&self.s.remote, remote::Event::Alert, title, body);
        }
    }

    /// Keep a finished speed test, also when the settings window was closed meanwhile.
    fn collect_speed_test(&mut self) {
        let Ok(mut st) = self.speed.lock() else { return };
        if let speedtest::Phase::Done(r) = st.phase {
            speedtest::keep(&mut self.s.speed_tests, r);
            st.phase = speedtest::Phase::Idle;
        }
    }

    fn alerts(&mut self) {
        let cool = Duration::from_secs(600);
        if self.s.alert_temps && self.snap.ready {
            if let Some(t) = self.snap.cpu_temp {
                let lim = self.s.cpu_alert_c;
                if self.cpu_alarm.update(t >= lim, t < lim - 5.0, cool) {
                    self.alert(&format!("🔥 CPU {t:.0}°C"), &over_limit(lim));
                }
            }
            if let Some(t) = self.snap.gpu.as_ref().and_then(|g| g.temp) {
                let lim = self.s.gpu_alert_c;
                if self.gpu_alarm.update(t >= lim, t < lim - 5.0, cool) {
                    self.alert(&format!("🔥 GPU {t:.0}°C"), &over_limit(lim));
                }
            }
        }
        if self.s.alert_ping && self.ping_snap.history.len() >= 10 {
            let p = &self.ping_snap;
            let lim = self.s.ping_alert_ms;
            let lost = p.loss_pct >= 50.0;
            let high = p.avg.is_some_and(|a| a >= lim);
            let fine = p.loss_pct < 10.0 && p.avg.is_some_and(|a| a < lim * 0.8);
            if self.ping_alarm.update(lost || high, fine, cool) {
                if lost {
                    self.alert(
                        t("📡 Connection problem", "📡 Πρόβλημα σύνδεσης"),
                        &t("{n}% packet loss to {target}", "Απώλεια πακέτων {n}% προς {target}").replace("{n}", &format!("{:.0}", p.loss_pct)).replace("{target}", &p.target),
                    );
                } else {
                    self.alert(
                        t("📡 High ping", "📡 Υψηλό ping"),
                        &t("Average {n} ms to {target}", "Μέσος όρος {n} ms προς {target}").replace("{n}", &format!("{:.0}", p.avg.unwrap_or(0.0))).replace("{target}", &p.target),
                    );
                }
            }
        }
    }
}

/// Title and text of a notification about a server.
fn server_notice(ev: probe::MonEvent) -> (remote::Event, String, String) {
    match ev {
        probe::MonEvent::Down { name, detail } => (remote::Event::Down, t("🔴 {name} is DOWN", "🔴 {name} είναι DOWN").replace("{name}", &name), detail),
        probe::MonEvent::Up { name, ms } => (
            remote::Event::Up,
            t("🟢 {name} is back up", "🟢 {name} επανήλθε").replace("{name}", &name),
            ms.map(|m| t("Response {ms} ms", "Απόκριση {ms} ms").replace("{ms}", &format!("{m:.0}"))).unwrap_or_default(),
        ),
        probe::MonEvent::SslExpiring { name, days, .. } => (
            remote::Event::Ssl,
            t("🔒 {name}: certificate", "🔒 {name}: πιστοποιητικό").replace("{name}", &name),
            if days < 0 {
                t("The TLS certificate has expired.", "Το πιστοποιητικό TLS έχει λήξει.").to_string()
            } else {
                t("The TLS certificate expires in {n} days.", "Το πιστοποιητικό TLS λήγει σε {n} ημέρες.").replace("{n}", &days.to_string())
            },
        ),
    }
}

#[cfg(target_arch = "x86_64")]
fn cpu_supported() -> bool {
    rigvane_proto::cpu::this_cpu_supported()
}
#[cfg(not(target_arch = "x86_64"))]
fn cpu_supported() -> bool {
    false
}

/// The mixer panel's title, also the speaker's tooltip.
fn panel_title() -> &'static str {
    t("Volume mixer", "Μίκτης έντασης")
}

/// "Above the limit of N°C."
fn over_limit(lim: f32) -> String {
    t("Above the {n}°C limit.", "Πάνω από το όριο των {n}°C.").replace("{n}", &format!("{lim:.0}"))
}

impl eframe::App for App {
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.poll_tray(ctx);
        if self.last_dock_check.elapsed() >= Duration::from_millis(300) {
            self.last_dock_check = Instant::now();
            platform::hide_from_docks();
            if let Some(until) = self.promote_until {
                let tips: Vec<&str> = i18n::Lang::ALL.iter().map(|l| i18n::pick(*l, "Volume mixer", "Μίκτης έντασης")).collect();
                let found = std::env::current_exe().is_ok_and(|exe| tray_mixer::promote_speaker(&exe, &tips));
                if found || Instant::now() > until {
                    self.promote_until = None;
                }
            }
            settings::SYSTEM_LIGHT.store(platform::system_light(), std::sync::atomic::Ordering::Relaxed);
        }
        let interval = Duration::from_millis(self.s.interval_ms);
        let elapsed = self.last_tick.elapsed();
        if let Ok(snap) = self.sys.try_lock() {
            self.snap = snap.clone();
            if self.demo {
                demo::fill(&mut self.snap, self.started.elapsed().as_secs_f64());
            }
        }
        if let Ok(mut iv) = self.sys_interval.try_lock() {
            *iv = self.s.interval_ms;
        }
        if elapsed >= interval {
            self.net.tick(&self.s.iface, self.s.history_secs);
            if self.demo {
                demo::add_traffic(&mut self.net, self.started.elapsed().as_secs_f64(), elapsed.as_secs_f64());
            }
            self.last_tick = Instant::now();
            let ready = self.snap.ready;
            let gpu = self.snap.gpu.as_ref();
            self.history.push(
                self.history_t0 + self.started.elapsed().as_secs_f64(),
                [
                    Some(self.net.down as f32),
                    Some(self.net.up as f32),
                    ready.then_some(self.snap.cpu_usage),
                    (self.snap.ram_total > 0).then(|| self.snap.ram_used as f32 / self.snap.ram_total as f32 * 100.0),
                    gpu.map(|g| g.usage),
                    self.snap.cpu_temp,
                    gpu.and_then(|g| g.temp),
                    self.ping_snap.last.filter(|_| self.s.show_ping),
                    self.snap.cpu_power,
                    self.snap.game.as_ref().map(|g| g.fps),
                ],
            );
        }
        self.sync_background();
        if !self.demo {
            let shown = self.show_settings && self.page == ui::Page::Share;
            self.share.sync(&mut self.s.share, self._hotkeys.as_ref(), shown);
            if self.quit_anyway.swap(false, std::sync::atomic::Ordering::Relaxed) {
                self.share.stop();
                self.quitting = true;
                ctx.send_viewport_cmd(ViewportCommand::Close);
            }
        }
        self.collect_speed_test();
        self.alerts();
        let wait = interval.saturating_sub(self.last_tick.elapsed());
        // Keep the tray responsive even between samples.
        ctx.request_repaint_after(wait.min(Duration::from_millis(250)));
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        // Closing the widget (Alt+F4, a dock's close button…) sends it to the
        // tray. The app quits only from the tray menu or the settings window.
        if ctx.input(|i| i.viewport().close_requested()) && !self.quitting {
            ctx.send_viewport_cmd(ViewportCommand::CancelClose);
            self.s.hidden = true;
        }
        // The mixer reads only while something shows it: the widget, its settings page or the panel.
        let on_page = self.show_settings && self.page == ui::Page::Sound;
        let on_widget = self.s.show_sound && !self.s.hidden;
        let shown = on_page || on_widget || self.panel.is_some();
        if shown && self.mixer.is_none() {
            self.mixer = Some(audio::Mixer::start());
        }
        self.audio_view = self.mixer.as_ref().filter(|_| shown).map(|m| m.view());
        self.apply_window(&ctx);

        self.show_panel(&ctx);

        // ----- overlay -----
        let rect = ui.max_rect();
        let resp = ui.interact(rect, ui.scope_id().with("overlay"), Sense::click_and_drag());
        let data = overlay::Data { net: &self.net, sys: &self.snap, ping: &self.ping_snap, mons: &self.mon_snap, audio: self.audio_view.as_ref() };
        overlay::draw(ui.painter(), rect, &self.s, &data);

        // Resting the pointer on an item shows a small popup with details (the
        // servers, the busiest programs, the drives), gone when the pointer leaves.
        let hover = match (self.demo_hover, ctx.pointer_hover_pos()) {
            // No popup for a hidden widget, nor while it is being dragged (it would stay behind).
            _ if self.s.hidden || resp.dragged() => None,
            (Some(kind), _) => overlay::hover_areas(rect, &self.s, &data).into_iter().find(|(h, _)| *h == kind),
            (None, Some(p)) if !self.s.click_through => overlay::hover_at(rect, &self.s, &data, p),
            _ => None,
        };
        self.procs_wanted.store(hover.is_some_and(|(h, _)| h.wants_programs()), std::sync::atomic::Ordering::Relaxed);
        if let Some((h, _)) = hover {
            self.popup = Some(h);
        }
        // Once opened, the popup's window stays alive and is parked off-screen
        // between uses: creating it anew on every hover made it flash, and
        // hiding and showing it would take the focus from the user's program.
        if let (Some(kind), Some(win)) = (self.popup, ctx.input(|i| i.viewport().outer_rect)) {
            let size = overlay::popup_size(&self.s, kind, &self.snap);
            let pos = match hover {
                Some((_, r)) => {
                    let area = self.work_area(&ctx).unwrap_or(win.expand(size.x + size.y));
                    // Kept inside the work area: above the widget when there is room, otherwise below.
                    let x = (win.left() + r.left()).min(area.right() - size.x).max(area.left());
                    let y = if win.top() - size.y - 6.0 >= area.top() { win.top() - size.y - 6.0 } else { (win.bottom() + 6.0).min(area.bottom() - size.y) };
                    egui::pos2(x, y)
                }
                None => egui::pos2(-20000.0, -20000.0),
            };
            let shown = hover.is_some().then(|| (self.s.clone(), self.snap.clone(), self.mon_snap.clone()));
            ctx.show_viewport_immediate(
                ViewportId::from_hash_of("rigvane-popup"),
                ViewportBuilder::default()
                    .with_title(POPUP_TITLE)
                    .with_decorations(false)
                    .with_transparent(true)
                    .with_resizable(false)
                    .with_taskbar(false)
                    .with_has_shadow(false)
                    .with_always_on_top()
                    .with_mouse_passthrough(true)
                    .with_active(false)
                    .with_inner_size(size)
                    .with_position(pos),
                |ui, _class| {
                    // the first time, before it shows
                    if !self.popup_bare {
                        if let Some(hwnd) = platform::own_window(POPUP_TITLE) {
                            platform::remove_frame(hwnd);
                            self.popup_bare = true;
                        }
                    }
                    if let Some((s, snap, mons)) = &shown {
                        overlay::draw_popup(ui.painter(), ui.max_rect(), s, kind, snap, mons);
                    }
                },
            );
        }

        // Volume mixer rows: the wheel sets the volume, the speaker mutes, a click on the bar sets that volume.
        if !self.s.click_through && !self.s.hidden {
            let hits = overlay::sound_hits(rect, &self.s, &data);
            let pointer = ctx.pointer_hover_pos();
            // the wheel this frame, in points: a notch is one line, 50 points
            let wheel: f32 = ctx.input(|i| {
                i.events
                    .iter()
                    .map(|e| match e {
                        egui::Event::MouseWheel { unit, delta, .. } => match unit {
                            egui::MouseWheelUnit::Point => delta.y,
                            egui::MouseWheelUnit::Line => delta.y * 50.0,
                            egui::MouseWheelUnit::Page => delta.y * 500.0,
                        },
                        _ => 0.0,
                    })
                    .sum()
            });
            for (i, h) in hits.iter().enumerate() {
                let icon = ui.interact(h.icon, ui.scope_id().with(("mix-icon", i)), Sense::click());
                let bar = ui.interact(h.bar, ui.scope_id().with(("mix-bar", i)), Sense::click());
                let cmd = if icon.clicked() {
                    Some(h.target.mute(!h.muted))
                } else if let Some(at) = bar.interact_pointer_pos().filter(|_| bar.clicked()) {
                    Some(h.target.volume(audio::level((at.x - h.bar.left()) / h.bar.width())))
                } else if wheel != 0.0 && pointer.is_some_and(|p| h.row.contains(p)) {
                    Some(h.target.volume(audio::wheel(h.volume, wheel)))
                } else {
                    None
                };
                if icon.hovered() || bar.hovered() {
                    ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
                }
                if let (Some(cmd), Some(m)) = (cmd, &self.mixer) {
                    m.send(cmd);
                }
            }
        }

        // Task Manager button (registered after the overlay so it wins the click)
        if let Some(br) = overlay::taskmgr_rect(rect, &self.s) {
            let b = ui.interact(br, ui.scope_id().with("taskmgr"), Sense::click());
            overlay::draw_taskmgr_button(ui.painter(), br, &self.s, b.hovered());
            if b.clicked() {
                platform::open_task_manager();
            }
            if b.hovered() {
                ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
            }
        }

        if resp.drag_started() {
            ctx.send_viewport_cmd(ViewportCommand::StartDrag);
            self.s.anchor = Anchor::Custom;
        }
        if resp.secondary_clicked() || resp.double_clicked() {
            self.show_settings = true;
        }
        if self.s.anchor == Anchor::Custom {
            if let Some(r) = ctx.input(|i| i.viewport().outer_rect) {
                let p = [r.min.x, r.min.y];
                if self.s.custom_pos != Some(p) {
                    self.s.custom_pos = Some(p);
                    if let Some(a) = &mut self.applied {
                        a.custom_pos = Some(p);
                    }
                }
            }
        }

        // ----- settings window -----
        if self.show_settings {
            let mut s = self.s.clone();
            self.sensor_probe.refresh_if_due();
            let sensor_op = self.sensor_op.lock().map(|o| o.clone()).unwrap_or_default();
            let sensor_view = {
                let latest = self.sensor.lock().ok().and_then(|g| g.clone());
                sensor_install::sensor_view(
                    !sensor_install::SENSOR_EXE.is_empty(),
                    self.cpu_supported,
                    self.sensor_probe.pawnio,
                    self.sensor_probe.installed,
                    latest.as_ref().map(|(r, at)| (r, at.elapsed())),
                    update::VERSION,
                )
            };
            let speed_snap = self.speed.lock().map(|g| g.clone()).unwrap_or_default();
            // a click on the page in the sidebar shows it from the next frame
            if self.page == ui::Page::Sound && self.mixer.is_none() {
                self.mixer = Some(audio::Mixer::start());
            }
            let live = ui::Live {
                history: &self.history,
                now: self.history_t0 + self.started.elapsed().as_secs_f64(),
                net: &self.net,
                snap: &self.snap,
                ping: &self.ping_snap,
                mons: &self.mon_snap,
                update: &self.upd_snap,
                sensor: &sensor_view,
                sensor_op: &sensor_op,
                autostart_error: self.autostart_error.as_deref(),
                remote_status: self.remote_status.lock().ok().and_then(|g| g.clone()),
                speed: &speed_snap,
                audio: self.audio_view.as_ref(),
                share: &self.share.view,
            };
            let mut page = self.page;
            let mut close = false;
            let mut action = ui::Action::None;
            ctx.show_viewport_immediate(
                ViewportId::from_hash_of("rigvane-settings"),
                ViewportBuilder::default()
                    .with_title(t("Rigvane · Settings", "Rigvane · Ρυθμίσεις"))
                    .with_inner_size([940.0, 680.0])
                    .with_min_inner_size([800.0, 520.0])
                    .with_taskbar(false)
                    .with_always_on_top()
                    .with_icon(Arc::new(egui::IconData {
                        rgba: platform::icon_rgba(64),
                        width: 64,
                        height: 64,
                    })),
                |ui, _class| {
                    action = ui::settings_ui(ui, &mut s, &live, &mut page);
                    if ui.ctx().input(|i| i.viewport().close_requested()) {
                        close = true;
                    }
                },
            );
            if self.focus_settings {
                self.focus_settings = false;
                ctx.send_viewport_cmd_to(ViewportId::from_hash_of("rigvane-settings"), ViewportCommand::Focus);
            }
            match action {
                ui::Action::ResetTotals => self.net.reset(),
                ui::Action::Quit => self.quit(&ctx),
                ui::Action::ToTray => {
                    close = true;
                    s.hidden = true;
                }
                ui::Action::RunChecks => {
                    if let Ok(mut c) = self.mon_cfg.lock() {
                        c.run_now = true;
                    }
                }
                ui::Action::TestToast => notify::toast("Rigvane", t("Notifications work.", "Οι ειδοποιήσεις δουλεύουν.")),
                ui::Action::TestRemote => remote::test(&s.remote, self.remote_status.clone()),
                ui::Action::FindTelegramChat => remote::find_chat(&s.remote.telegram_token, self.remote_status.clone(), self.telegram_chat.clone()),
                ui::Action::CheckUpdate => {
                    self.last_update_check = Some(Instant::now());
                    self.update_notified = None;
                    update::check(self.upd.clone());
                }
                ui::Action::InstallUpdate if self.share.busy() => notify::toast(
                    t("The update has to wait", "Η ενημέρωση πρέπει να περιμένει"),
                    t("Files are on their way. Install it when they are done.", "Μεταφέρονται αρχεία. Εγκατάστησέ την όταν τελειώσουν."),
                ),
                ui::Action::InstallUpdate => {
                    if let update::Status::Available { asset_api: Some(url), .. } = &self.upd_snap {
                        update::install(self.upd.clone(), url.clone());
                    }
                }
                ui::Action::InstallSensor => {
                    self.sensor_probe.invalidate();
                    self.sensor_probe.refresh_if_due();
                    self.sensor_probe.invalidate();
                    sensor_install::launch_elevated("--self-install", !self.sensor_probe.pawnio, self.sensor_op.clone());
                }
                ui::Action::UninstallSensor => {
                    self.sensor_probe.invalidate();
                    sensor_install::launch_elevated("--self-uninstall", false, self.sensor_op.clone());
                }
                ui::Action::OpenUrl(u) => platform::open_url(&u),
                ui::Action::Audio(cmd) => {
                    if let Some(m) = &self.mixer {
                        m.send(cmd);
                    }
                }
                ui::Action::SpeedTest => {
                    speedtest::start(&self.speed);
                }
                ui::Action::DragShortcut => {
                    let dir = eframe::storage_dir("Rigvane").and_then(|d| d.parent().map(|p| p.to_path_buf()));
                    match self.shortcut(dir) {
                        Ok(lnk) => {
                            if let Err(e) = tray_mixer::drag_file(&lnk) {
                                notify::toast("Rigvane", &format!("{} {e}", t("The shortcut could not be created.", "Δεν ήταν δυνατή η δημιουργία της συντόμευσης.")));
                            }
                        }
                        Err(e) => notify::toast("Rigvane", &format!("{} {e}", t("The shortcut could not be created.", "Δεν ήταν δυνατή η δημιουργία της συντόμευσης."))),
                    }
                }
                ui::Action::SaveShortcutToDesktop => match self.shortcut(tray_mixer::desktop_dir()) {
                    Ok(lnk) => tray_mixer::reveal(&lnk),
                    Err(e) => notify::toast("Rigvane", &format!("{} {e}", t("The shortcut could not be created.", "Δεν ήταν δυνατή η δημιουργία της συντόμευσης."))),
                },
                ui::Action::Share(cmd) => self.share.act(cmd, &s.share),
                ui::Action::None => {}
            }
            if let Some(id) = self.telegram_chat.lock().ok().and_then(|mut f| f.take()) {
                s.remote.telegram_chat = id;
            }
            self.s = s;
            self.page = page;
            if close {
                self.show_settings = false;
            }
        }
    }

    fn save(&mut self, storage: &mut dyn eframe::Storage) {
        self.s.stamp();
        eframe::set_value(storage, eframe::APP_KEY, &self.s);
    }

    fn auto_save_interval(&self) -> Duration {
        Duration::from_secs(5)
    }

    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        [0.0, 0.0, 0.0, 0.0]
    }
}

fn main() -> eframe::Result {
    let args: Vec<String> = std::env::args().collect();
    let demo = demo::parse(&args);
    let open_mixer = tray_mixer::wants_mixer(&args);
    if demo.is_none() {
        // Windows starts Rigvane for a click in Explorer's menu. One that runs
        // (it may still be starting) is not closed for it.
        if args.iter().any(|a| a == explorer::STARTED_BY_WINDOWS) && platform::other_instance_runs() {
            return Ok(());
        }
        // The "Rigvane volume" shortcut: a running Rigvane opens its mixer, and this copy is done.
        if open_mixer && tray_mixer::signal_running() {
            return Ok(());
        }
        // (after an update the old one is already on its way out)
        if !args.iter().any(|a| a == "--updated") && platform::transfer_running() {
            i18n::set(i18n::Lang::from_windows(platform::ui_langid()));
            if !platform::ask_yes_no(t("The Rigvane that is open is sending or receiving files. Close it and start again? The files can go on later.", "Το Rigvane που είναι ανοιχτό στέλνει ή λαμβάνει αρχεία. Να κλείσει και να ξεκινήσει ξανά; Τα αρχεία θα μπορούν να συνεχίσουν αργότερα.")) {
                return Ok(());
            }
        }
        platform::close_other_instances();
        if let Some(dir) = eframe::storage_dir("Rigvane") {
            guard::protect(&dir);
        }
    }
    let size = egui::vec2(280.0, 200.0);
    let options = eframe::NativeOptions {
        viewport: ViewportBuilder::default()
            .with_title(if demo.is_some() { demo::TITLE } else { "Rigvane" })
            .with_inner_size(size)
            .with_decorations(false)
            .with_transparent(true)
            .with_resizable(false)
            .with_taskbar(false)
            .with_has_shadow(false)
            .with_always_on_top()
            .with_icon(Arc::new(egui::IconData {
                rgba: platform::icon_rgba(64),
                width: 64,
                height: 64,
            })),
        persist_window: false,
        // The demo keeps its own (throw-away) settings file.
        persistence_path: demo.map(|_| std::env::temp_dir().join("Rigvane-demo").join("app.ron")),
        ..Default::default()
    };
    start::run(&args, options, move |cc| App::new(cc, demo, open_mixer))
}
