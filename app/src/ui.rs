//! The settings window: sidebar navigation + pages of setting rows,
//! in the spirit of the Windows 11 Settings app.

use crate::i18n::t;
use std::sync::atomic::{AtomicBool, Ordering};

use egui::{
    pos2, vec2, Align, Align2, Color32, CornerRadius, FontFamily, FontId, Frame, Layout, Margin,
    Rect, Response, RichText, Sense, Stroke, StrokeKind, TextEdit, Ui,
};

use crate::history::{self, History, Series};
use crate::net::NetMonitor;
use crate::overlay::{self, regular, semibold};
use crate::probe::{kind_of, Kind, MonState, MonitorCfg, PingState};
use crate::settings::{Anchor, Iface, Metric, Settings, Style, TaskMgrButton, Theme, Units};
use crate::share_app::{short, Cmd};
use crate::sys::SysSnap;
use crate::update;

// ------------------------------------------------------------------ palette

pub const ACCENT: Color32 = Color32::from_rgb(79, 195, 247);
const ACCENT_DIM: Color32 = Color32::from_rgb(33, 92, 120);
const BG: Color32 = Color32::from_rgb(17, 19, 24);
const SIDEBAR: Color32 = Color32::from_rgb(12, 13, 17);
const CARD: Color32 = Color32::from_rgb(26, 29, 36);
const CARD_HI: Color32 = Color32::from_rgb(32, 36, 45);
const BORDER: Color32 = Color32::from_rgb(38, 42, 51);
const TEXT: Color32 = Color32::from_rgb(232, 234, 238);
const SUB: Color32 = Color32::from_rgb(139, 147, 161);
const GOOD: Color32 = Color32::from_rgb(76, 217, 100);
const WARN: Color32 = Color32::from_rgb(255, 183, 0);
const BAD: Color32 = Color32::from_rgb(255, 92, 82);

/// Set by main when the Segoe Fluent / MDL2 icon font could be loaded.
pub static HAS_ICONS: AtomicBool = AtomicBool::new(false);

fn icon_font(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("icons".into()))
}

fn has_icons() -> bool {
    HAS_ICONS.load(Ordering::Relaxed)
}

// Segoe Fluent Icons / MDL2 Assets code points
mod ic {
    pub const PALETTE: &str = "\u{E790}";
    pub const MONITOR: &str = "\u{E7F4}";
    pub const CHART: &str = "\u{E9D2}";
    pub const NETWORK: &str = "\u{E968}";
    pub const GLOBE: &str = "\u{E774}";
    pub const BELL: &str = "\u{EA8F}";
    pub const HISTORY: &str = "\u{E81C}";
    pub const KEYBOARD: &str = "\u{E765}";
    pub const SYNC: &str = "\u{E895}";
    pub const ADD: &str = "\u{E710}";
    pub const DELETE: &str = "\u{E74D}";
    pub const REFRESH: &str = "\u{E72C}";
    pub const INFO: &str = "\u{E946}";
    pub const WARNING: &str = "\u{E7BA}";
    pub const POWER: &str = "\u{E7E8}";
    pub const MINIMIZE: &str = "\u{E921}";
    pub const OPEN: &str = "\u{E8A7}";
    pub const DOWNLOAD: &str = "\u{E896}";
    pub const VOLUME: &str = "\u{E767}";
    pub const MUTE: &str = "\u{E74F}";
    pub const SETTINGS: &str = "\u{E713}";
    pub const SEND: &str = "\u{E724}";
    pub const FOLDER: &str = "\u{E8B7}";
    pub const PLAY: &str = "\u{E768}";
}

// ------------------------------------------------------------------ public API

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Page {
    #[default]
    Appearance,
    Position,
    Metrics,
    Network,
    Servers,
    Alerts,
    History,
    Sound,
    Share,
    Shortcuts,
    Updates,
}

impl Page {
    const ALL: [Page; 11] = [
        Page::Appearance,
        Page::Position,
        Page::Metrics,
        Page::Network,
        Page::Servers,
        Page::Alerts,
        Page::History,
        Page::Sound,
        Page::Share,
        Page::Shortcuts,
        Page::Updates,
    ];
    /// A page by its name on the command line (demo mode), any case.
    pub fn from_name(name: &str) -> Option<Page> {
        let names = ["appearance", "position", "metrics", "network", "servers", "alerts", "history", "sound", "share", "shortcuts", "updates"];
        names.iter().position(|n| n.eq_ignore_ascii_case(name)).map(|i| Page::ALL[i])
    }
    fn title(self) -> &'static str {
        match self {
            Page::Appearance => t("Appearance", "Εμφάνιση"),
            Page::Position => t("Position", "Θέση"),
            Page::Metrics => t("What it shows", "Τι δείχνει"),
            Page::Network => t("Network & ping", "Δίκτυο & ping"),
            Page::Servers => "Servers & sites",
            Page::Alerts => t("Alerts", "Ειδοποιήσεις"),
            Page::History => t("History", "Ιστορικό"),
            Page::Sound => t("Volume mixer", "Μίκτης έντασης"),
            Page::Share => t("Send to PC", "Αποστολή σε PC"),
            Page::Shortcuts => t("Tray & shortcuts", "Tray & συντομεύσεις"),
            Page::Updates => t("Updates", "Ενημερώσεις"),
        }
    }
    fn subtitle(self) -> &'static str {
        match self {
            Page::Appearance => t("Style, colors and size of the widget.", "Στυλ, χρώματα και μέγεθος του widget."),
            Page::Position => t("Where the widget sits on screen and how it behaves.", "Πού κάθεται το widget στην οθόνη και πώς συμπεριφέρεται."),
            Page::Metrics => t("Choose which values are shown.", "Διάλεξε ποιες τιμές εμφανίζονται."),
            Page::Network => t("Units, network adapter and ping.", "Μονάδες, κάρτα δικτύου και ping."),
            Page::Servers => t("Checks that your sites and servers are online.", "Έλεγχος ότι τα sites και οι servers σου είναι online."),
            Page::Alerts => t("Windows notifications for temperatures and connection.", "Ειδοποιήσεις των Windows για θερμοκρασίες και σύνδεση."),
            Page::History => t("How your PC and connection did over the last minutes or hours.", "Πώς τα πήγαν το PC και η σύνδεσή σου τα τελευταία λεπτά ή ώρες."),
            Page::Sound => t("Volume for each program that plays sound.", "Ένταση για κάθε πρόγραμμα που παίζει ήχο."),
            Page::Share => t("Text, pictures and files to your other PC on the same network.", "Κείμενο, εικόνες και αρχεία στο άλλο σου PC στο ίδιο δίκτυο."),
            Page::Shortcuts => t("Keys, tray, Task Manager and startup.", "Πλήκτρα, tray, Task Manager και εκκίνηση."),
            Page::Updates => t("Version and automatic updates from GitHub.", "Έκδοση και αυτόματες ενημερώσεις από το GitHub."),
        }
    }
    fn icon(self) -> &'static str {
        match self {
            Page::Appearance => ic::PALETTE,
            Page::Position => ic::MONITOR,
            Page::Metrics => ic::CHART,
            Page::Network => ic::NETWORK,
            Page::Servers => ic::GLOBE,
            Page::Alerts => ic::BELL,
            Page::History => ic::HISTORY,
            Page::Sound => ic::VOLUME,
            Page::Share => ic::SEND,
            Page::Shortcuts => ic::KEYBOARD,
            Page::Updates => ic::SYNC,
        }
    }
}

pub enum Action {
    None,
    ResetTotals,
    Quit,
    ToTray,
    RunChecks,
    TestToast,
    TestRemote,
    FindTelegramChat,
    CheckUpdate,
    InstallUpdate,
    InstallSensor,
    UninstallSensor,
    SpeedTest,
    OpenUrl(String),
    Audio(crate::audio::Cmd),
    /// Start dragging the "Rigvane volume" shortcut (to a dock, the desktop…).
    DragShortcut,
    SaveShortcutToDesktop,
    Share(Cmd),
}

pub struct Live<'a> {
    pub history: &'a History,
    /// Seconds since the history started.
    pub now: f64,
    pub net: &'a NetMonitor,
    pub snap: &'a SysSnap,
    pub ping: &'a PingState,
    pub mons: &'a [MonState],
    pub update: &'a update::Status,
    pub sensor: &'a crate::sensor_install::SensorView,
    pub sensor_op: &'a crate::sensor_install::SensorOp,
    pub autostart_error: Option<&'a str>,
    /// Outcome of the last "Send test" or "Find chat ID".
    pub remote_status: Option<Result<String, String>>,
    pub speed: &'a crate::speedtest::State,
    /// The volume mixer's last reading; none until the mixer has started.
    pub audio: Option<&'a crate::audio::View>,
    pub share: &'a crate::share_app::View,
}

impl Live<'_> {
    fn data(&self) -> overlay::Data<'_> {
        overlay::Data { net: self.net, sys: self.snap, ping: self.ping, mons: self.mons, audio: None }
    }
}

// ------------------------------------------------------------------ building blocks

fn apply_style(ui: &mut Ui) {
    let st = ui.style_mut();
    st.spacing.item_spacing = vec2(8.0, 8.0);
    st.spacing.button_padding = vec2(14.0, 7.0);
    st.spacing.interact_size.y = 30.0;
    st.spacing.slider_width = 200.0;
    st.spacing.combo_width = 240.0;
    let v = &mut st.visuals;
    v.panel_fill = BG;
    v.extreme_bg_color = Color32::from_rgb(13, 15, 19);
    v.selection.bg_fill = ACCENT_DIM;
    v.selection.stroke = Stroke::new(1.0, ACCENT);
    v.hyperlink_color = ACCENT;
    for w in [
        &mut v.widgets.inactive,
        &mut v.widgets.hovered,
        &mut v.widgets.active,
        &mut v.widgets.open,
        &mut v.widgets.noninteractive,
    ] {
        w.corner_radius = CornerRadius::same(6);
    }
    v.widgets.inactive.bg_fill = Color32::from_rgb(38, 42, 51);
    v.widgets.inactive.weak_bg_fill = Color32::from_rgb(38, 42, 51);
    v.widgets.inactive.bg_stroke = Stroke::new(1.0, Color32::from_rgb(48, 53, 64));
    v.widgets.inactive.fg_stroke = Stroke::new(1.0, TEXT);
    v.widgets.hovered.bg_fill = Color32::from_rgb(47, 52, 64);
    v.widgets.hovered.weak_bg_fill = Color32::from_rgb(47, 52, 64);
    v.widgets.hovered.bg_stroke = Stroke::new(1.0, Color32::from_rgb(70, 78, 94));
    v.widgets.active.bg_fill = ACCENT_DIM;
    v.widgets.active.weak_bg_fill = ACCENT_DIM;
    v.widgets.noninteractive.bg_stroke = Stroke::new(1.0, BORDER);
    v.widgets.noninteractive.fg_stroke = Stroke::new(1.0, SUB);
    v.window_fill = CARD;
    v.window_stroke = Stroke::new(1.0, BORDER);
}

fn icon(ui: &mut Ui, glyph: &str, size: f32, color: Color32) {
    if has_icons() {
        ui.label(RichText::new(glyph).font(icon_font(size)).color(color));
    }
}

/// Button with an optional leading icon glyph.
fn icon_button(ui: &mut Ui, glyph: &str, text: &str, primary: bool) -> Response {
    icon_button_sized(ui, glyph, text, primary, None, TEXT)
}

fn icon_button_sized(ui: &mut Ui, glyph: &str, text: &str, primary: bool, min: Option<egui::Vec2>, fg: Color32) -> Response {
    let mut job = egui::text::LayoutJob::default();
    let col = if primary { Color32::from_rgb(8, 22, 30) } else { fg };
    if has_icons() {
        job.append(glyph, 0.0, egui::TextFormat { font_id: icon_font(13.0), color: col, valign: Align::Center, ..Default::default() });
        job.append("  ", 0.0, egui::TextFormat { font_id: regular(13.0), color: col, valign: Align::Center, ..Default::default() });
    }
    job.append(text, 0.0, egui::TextFormat { font_id: semibold(13.0), color: col, valign: Align::Center, ..Default::default() });
    let mut b = egui::Button::new(job).corner_radius(CornerRadius::same(6));
    if primary {
        b = b.fill(ACCENT);
    }
    if let Some(m) = min {
        b = b.min_size(m);
    }
    ui.add(b)
}

fn page_header(ui: &mut Ui, page: Page) {
    ui.label(RichText::new(page.title()).font(semibold(26.0)).color(TEXT));
    ui.add_space(2.0);
    ui.label(RichText::new(page.subtitle()).font(regular(13.0)).color(SUB));
    ui.add_space(14.0);
}

fn group(ui: &mut Ui, title: &str) {
    ui.add_space(16.0);
    ui.label(RichText::new(title).font(semibold(14.0)).color(TEXT));
    ui.add_space(2.0);
}

fn card_frame() -> Frame {
    Frame::new()
        .fill(CARD)
        .stroke(Stroke::new(1.0, BORDER))
        .corner_radius(CornerRadius::same(8))
        .inner_margin(Margin::symmetric(16, 12))
}

/// One Windows-11-style setting row: title + description on the left,
/// control on the right.
fn row(ui: &mut Ui, title: &str, desc: Option<&str>, control: impl FnOnce(&mut Ui)) {
    card_frame().show(ui, |ui| {
        let w = ui.available_width();
        ui.set_width(w);
        let top = ui.cursor().min;
        let left_w = (w - 310.0).max(200.0);

        // measure the text block so it can be centred against the controls
        let p = ui.painter();
        let tg = p.layout_no_wrap(title.to_string(), semibold(13.5), TEXT);
        let dg = desc.map(|d| p.layout(d.to_string(), regular(11.5), SUB, left_w));
        let gap = 3.0;
        let text_h = tg.size().y + dg.as_ref().map_or(0.0, |g| gap + g.size().y);
        let h = text_h.max(34.0);
        let y0 = top.y + (h - text_h) / 2.0;
        let th = tg.size().y;
        p.galley(pos2(top.x, y0), tg, TEXT);
        if let Some(g) = dg {
            p.galley(pos2(top.x, y0 + th + gap), g, SUB);
        }

        // controls: right-aligned, vertically centred
        let mut right = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(Rect::from_min_max(pos2(top.x + left_w, top.y), pos2(top.x + w, top.y + h)))
                .layout(Layout::right_to_left(Align::Center)),
        );
        control(&mut right);
        let used_h = h.max(right.min_rect().height());
        ui.allocate_rect(Rect::from_min_size(top, vec2(w, used_h)), Sense::hover());
    });
    ui.add_space(2.0);
}

/// Windows-style switch.
fn toggle(ui: &mut Ui, on: &mut bool) -> Response {
    let size = vec2(42.0, 22.0);
    let (rect, mut resp) = ui.allocate_exact_size(size, Sense::click());
    if resp.clicked() {
        *on = !*on;
        resp.mark_changed();
    }
    let t = ui.ctx().animate_bool_responsive(resp.id, *on);
    let enabled = ui.is_enabled();
    let bg = lerp_color(Color32::from_rgb(46, 50, 60), ACCENT, t);
    let bg = if enabled { bg } else { bg.gamma_multiply(0.45) };
    let p = ui.painter();
    p.rect_filled(rect, CornerRadius::same(11), bg);
    if !*on {
        p.rect_stroke(rect, CornerRadius::same(11), Stroke::new(1.0, Color32::from_rgb(78, 85, 100)), StrokeKind::Inside);
    }
    let r = if resp.hovered() && enabled { 8.0 } else { 7.0 };
    let x = egui::lerp((rect.left() + 11.0)..=(rect.right() - 11.0), t);
    let knob = if *on { Color32::from_rgb(10, 24, 32) } else { Color32::from_rgb(200, 205, 214) };
    p.circle_filled(pos2(x, rect.center().y), r, if enabled { knob } else { knob.gamma_multiply(0.5) });
    resp
}

fn lerp_color(a: Color32, b: Color32, t: f32) -> Color32 {
    let l = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t).round() as u8;
    Color32::from_rgb(l(a.r(), b.r()), l(a.g(), b.g()), l(a.b(), b.b()))
}

/// Pill-shaped segmented control.
fn segmented<T: PartialEq + Clone>(ui: &mut Ui, value: &mut T, options: &[(T, &str)]) {
    let pad = 3.0;
    let font = semibold(12.5);
    let widths: Vec<f32> = options
        .iter()
        .map(|(_, l)| ui.painter().layout_no_wrap(l.to_string(), font.clone(), TEXT).size().x + 26.0)
        .collect();
    let total = widths.iter().sum::<f32>() + pad * 2.0;
    let (rect, base) = ui.allocate_exact_size(vec2(total, 32.0), Sense::hover());
    let p = ui.painter().clone();
    p.rect_filled(rect, CornerRadius::same(8), Color32::from_rgb(13, 15, 19));
    p.rect_stroke(rect, CornerRadius::same(8), Stroke::new(1.0, BORDER), StrokeKind::Inside);
    let mut x = rect.left() + pad;
    for (i, (v, label)) in options.iter().enumerate() {
        let r = Rect::from_min_size(pos2(x, rect.top() + pad), vec2(widths[i], rect.height() - pad * 2.0));
        let resp = ui.interact(r, base.id.with(i), Sense::click());
        let sel = *value == *v;
        if sel {
            p.rect_filled(r, CornerRadius::same(6), ACCENT_DIM);
            p.rect_stroke(r, CornerRadius::same(6), Stroke::new(1.0, ACCENT), StrokeKind::Inside);
        } else if resp.hovered() {
            p.rect_filled(r, CornerRadius::same(6), Color32::from_rgb(34, 38, 47));
        }
        p.text(r.center(), Align2::CENTER_CENTER, *label, font.clone(), if sel { Color32::WHITE } else { SUB });
        if resp.clicked() {
            *value = v.clone();
        }
        x += widths[i];
    }
}

fn slider_f32(
    ui: &mut Ui,
    v: &mut f32,
    range: std::ops::RangeInclusive<f32>,
    fmt: impl Fn(f64) -> String + 'static,
) -> Response {
    ui.add(egui::Slider::new(v, range).trailing_fill(true).custom_formatter(move |x, _| fmt(x)))
}

fn pill(ui: &mut Ui, text: &str, color: Color32) {
    let g = ui.painter().layout_no_wrap(text.to_string(), semibold(11.5), color);
    let size = g.size() + vec2(18.0, 8.0);
    let (r, _) = ui.allocate_exact_size(size, Sense::hover());
    let p = ui.painter();
    p.rect_filled(r, CornerRadius::same(255), color.gamma_multiply(0.16));
    p.rect_stroke(r, CornerRadius::same(255), Stroke::new(1.0, color.gamma_multiply(0.5)), StrokeKind::Inside);
    p.galley(r.center() - g.size() / 2.0, g, color);
}

fn keycap(ui: &mut Ui, key: &str) {
    let g = ui.painter().layout_no_wrap(key.to_string(), semibold(12.0), TEXT);
    let size = vec2(g.size().x + 16.0, 26.0);
    let (r, _) = ui.allocate_exact_size(size, Sense::hover());
    let p = ui.painter();
    p.rect_filled(r.translate(vec2(0.0, 2.0)), CornerRadius::same(5), Color32::from_rgb(8, 9, 12));
    p.rect_filled(r, CornerRadius::same(5), Color32::from_rgb(44, 48, 58));
    p.rect_stroke(r, CornerRadius::same(5), Stroke::new(1.0, Color32::from_rgb(64, 70, 84)), StrokeKind::Inside);
    p.galley(r.center() - g.size() / 2.0, g, TEXT);
}

fn note(ui: &mut Ui, glyph: &str, color: Color32, text: &str) {
    Frame::new()
        .fill(color.gamma_multiply(0.08))
        .stroke(Stroke::new(1.0, color.gamma_multiply(0.35)))
        .corner_radius(CornerRadius::same(8))
        .inner_margin(Margin::symmetric(14, 10))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                icon(ui, glyph, 15.0, color);
                ui.add(egui::Label::new(RichText::new(text).font(regular(12.0)).color(TEXT.gamma_multiply(0.9))).wrap());
            });
        });
    ui.add_space(2.0);
}

// ------------------------------------------------------------------ sidebar

fn app_logo(ui: &mut Ui, size: f32) {
    let id = egui::Id::new("np-logo");
    let tex = ui.ctx().data_mut(|d| d.get_temp::<egui::TextureHandle>(id));
    let tex = tex.unwrap_or_else(|| {
        let img = egui::ColorImage::from_rgba_unmultiplied([64, 64], &crate::platform::icon_rgba(64));
        let t = ui.ctx().load_texture("np-logo", img, egui::TextureOptions::LINEAR);
        ui.ctx().data_mut(|d| d.insert_temp(id, t.clone()));
        t
    });
    ui.add(egui::Image::new(&tex).fit_to_exact_size(vec2(size, size)));
}

fn sidebar(ui: &mut Ui, page: &mut Page, action: &mut Action) {
    ui.horizontal(|ui| {
        app_logo(ui, 36.0);
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            ui.add_space(1.0);
            ui.label(RichText::new("Rigvane").font(semibold(17.0)).color(TEXT));
            ui.label(RichText::new(format!("v{}", update::VERSION)).font(regular(11.0)).color(SUB));
        });
    });
    ui.add_space(22.0);

    // all of them fit above the two buttons, also in a low window
    let each = (ui.available_height() - 112.0) / Page::ALL.len() as f32;
    ui.spacing_mut().item_spacing.y = 0.0;
    for pg in Page::ALL {
        let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), (each - 5.0).clamp(22.0, 38.0)), Sense::click());
        let sel = *page == pg;
        let p = ui.painter();
        if sel {
            p.rect_filled(rect, CornerRadius::same(7), Color32::from_rgb(30, 36, 46));
            p.rect_filled(
                Rect::from_min_size(pos2(rect.left(), rect.center().y - 9.0), vec2(3.0, 18.0)),
                CornerRadius::same(2),
                ACCENT,
            );
        } else if resp.hovered() {
            p.rect_filled(rect, CornerRadius::same(7), Color32::from_rgb(22, 25, 32));
        }
        let mut x = rect.left() + 14.0;
        if has_icons() {
            p.text(pos2(x, rect.center().y), Align2::LEFT_CENTER, pg.icon(), icon_font(15.0), if sel { ACCENT } else { SUB });
            x += 28.0;
        }
        let (font, color) = if sel { (semibold(13.5), TEXT) } else { (regular(13.5), SUB) };
        let mut job = egui::text::LayoutJob::simple_singleline(pg.title().into(), font, color);
        job.wrap = egui::text::TextWrapping::truncate_at_width(rect.right() - x);
        let title = p.layout_job(job);
        p.galley(pos2(x, rect.center().y - title.size().y / 2.0), title, color);
        if resp.clicked() {
            *page = pg;
        }
        ui.add_space(5.0);
    }
    ui.spacing_mut().item_spacing.y = 8.0;

    ui.with_layout(Layout::bottom_up(Align::Min), |ui| {
        let w = ui.available_width();
        ui.label(RichText::new(t("The X closes only this window.", "Το Χ κλείνει μόνο αυτό το παράθυρο.")).font(regular(10.5)).color(SUB.gamma_multiply(0.8)));
        ui.add_space(4.0);
        if icon_button_sized(ui, ic::POWER, t("Quit", "Έξοδος"), false, Some(vec2(w, 34.0)), BAD)
            .on_hover_text(t("Closes Rigvane completely", "Κλείνει τελείως το Rigvane"))
            .clicked()
        {
            *action = Action::Quit;
        }
        if icon_button_sized(ui, ic::MINIMIZE, t("All to tray", "Όλα στο tray"), false, Some(vec2(w, 34.0)), TEXT)
            .on_hover_text(t("Hides the widget and settings", "Κρύβει widget και ρυθμίσεις"))
            .clicked()
        {
            *action = Action::ToTray;
        }
    });
}

// ------------------------------------------------------------------ previews

/// Draw the real widget, scaled to fit inside `area`.
fn draw_preview(ui: &Ui, area: Rect, s: &Settings, live: &Live, max_scale: f32) {
    let mut ps = s.clone();
    ps.scale = 1.0;
    let base = overlay::size(&ps, &live.data());
    let fit = ((area.width() * 0.92) / base.x).min((area.height() * 0.86) / base.y).min(max_scale).max(0.2);
    ps.scale = fit;
    let size = overlay::size(&ps, &live.data());
    let r = Rect::from_center_size(area.center(), size);
    let painter = ui.painter().with_clip_rect(area);
    overlay::draw(&painter, r, &ps, &live.data());
}

/// Soft "desktop wallpaper" gradient.
fn backdrop(p: &egui::Painter, r: Rect) {
    let mut mesh = egui::epaint::Mesh::default();
    let tl = Color32::from_rgb(36, 52, 78);
    let br = Color32::from_rgb(58, 34, 62);
    let mid = Color32::from_rgb(28, 32, 44);
    mesh.colored_vertex(r.left_top(), tl);
    mesh.colored_vertex(r.right_top(), mid);
    mesh.colored_vertex(r.right_bottom(), br);
    mesh.colored_vertex(r.left_bottom(), mid);
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(0, 2, 3);
    p.add(egui::Shape::mesh(mesh));
}

// ------------------------------------------------------------------ pages

fn page_appearance(ui: &mut Ui, s: &mut Settings, live: &Live) {
    // live preview
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 200.0), Sense::hover());
    {
        let p = ui.painter();
        p.rect_filled(rect, CornerRadius::same(10), CARD);
        backdrop(&p.with_clip_rect(rect.shrink(1.0)), rect.shrink(1.0));
        p.rect_stroke(rect, CornerRadius::same(10), Stroke::new(1.0, BORDER), StrokeKind::Inside);
        p.text(
            rect.left_top() + vec2(14.0, 12.0),
            Align2::LEFT_TOP,
            t("LIVE PREVIEW", "ΖΩΝΤΑΝΗ ΠΡΟΕΠΙΣΚΟΠΗΣΗ"),
            semibold(10.5),
            Color32::from_white_alpha(150),
        );
    }
    draw_preview(ui, Rect::from_min_max(rect.min + vec2(10.0, 30.0), rect.max - vec2(10.0, 10.0)), s, live, s.scale.min(1.2));

    group(ui, t("Language", "Γλώσσα"));
    row(ui, t("Interface language", "Γλώσσα εμφάνισης"), None, |ui| {
        egui::ComboBox::from_id_salt("language").selected_text(s.language.name()).show_ui(ui, |ui| {
            for l in crate::i18n::Lang::ALL {
                ui.selectable_value(&mut s.language, l, l.name());
            }
        });
    });

    group(ui, t("Style", "Στυλ"));
    let gap = 10.0;
    let cols = if ui.available_width() > 600.0 { 4 } else { 2 };
    let tw = (ui.available_width() - gap * (cols as f32 - 1.0)) / cols as f32;
    egui::Grid::new("styles").spacing(vec2(gap, gap)).show(ui, |ui| {
        for (i, st) in Style::ALL.iter().enumerate() {
            let (rect, resp) = ui.allocate_exact_size(vec2(tw, 132.0), Sense::click());
            let sel = s.style == *st;
            let p = ui.painter().clone();
            p.rect_filled(rect, CornerRadius::same(10), if resp.hovered() { CARD_HI } else { CARD });
            let prev = Rect::from_min_size(rect.min + vec2(8.0, 8.0), vec2(rect.width() - 16.0, 76.0));
            p.rect_filled(prev, CornerRadius::same(7), Color32::from_rgb(13, 15, 20));
            let mut ps = s.clone();
            ps.style = *st;
            draw_preview(ui, prev, &ps, live, 0.8);
            p.text(pos2(rect.left() + 12.0, prev.bottom() + 10.0), Align2::LEFT_TOP, st.name(), semibold(13.5), TEXT);
            p.text(pos2(rect.left() + 12.0, prev.bottom() + 29.0), Align2::LEFT_TOP, st.hint(), regular(10.5), SUB);
            p.rect_stroke(
                rect,
                CornerRadius::same(10),
                if sel { Stroke::new(2.0, ACCENT) } else { Stroke::new(1.0, BORDER) },
                StrokeKind::Inside,
            );
            if resp.clicked() {
                s.style = *st;
            }
            if (i + 1) % cols == 0 {
                ui.end_row();
            }
        }
    });

    group(ui, t("Theme", "Θέμα"));
    let cols = if ui.available_width() > 600.0 { Theme::ALL.len() + 1 } else { 4 };
    let tw = (ui.available_width() - gap * (cols as f32 - 1.0)) / cols as f32;
    egui::Grid::new("themes").spacing(vec2(gap, gap)).show(ui, |ui| {
        // The six themes, then "Auto" (follow Windows).
        let auto_now = Theme::auto(crate::settings::SYSTEM_LIGHT.load(Ordering::Relaxed));
        for (i, choice) in Theme::ALL.iter().map(Some).chain(std::iter::once(None)).enumerate() {
            let th = choice.unwrap_or(&auto_now);
            let pal = th.palette();
            let (rect, resp) = ui.allocate_exact_size(vec2(tw, 76.0), Sense::click());
            let sel = if choice.is_some() { !s.theme_auto && s.theme == *th } else { s.theme_auto };
            let label = if choice.is_some() { th.name() } else { t("Auto", "Αυτόματο") };
            let p = ui.painter();
            p.rect_filled(rect, CornerRadius::same(10), pal.bg);
            let g = Rect::from_min_max(rect.left_top() + vec2(10.0, 12.0), rect.right_top() + vec2(-10.0, 40.0));
            for (j, (col, phase)) in [(pal.up, 1.7f32), (pal.down, 0.0)].iter().enumerate() {
                let pts: Vec<egui::Pos2> = (0..14)
                    .map(|k| {
                        let t = k as f32 / 13.0;
                        let y = ((t * 6.0 + phase).sin() * 0.5 + 0.5) * (0.7 - j as f32 * 0.25) + 0.15;
                        pos2(g.left() + t * g.width(), g.bottom() - y * g.height())
                    })
                    .collect();
                p.add(egui::Shape::line(pts, Stroke::new(1.8, *col)));
            }
            p.text(pos2(rect.left() + 10.0, rect.bottom() - 9.0), Align2::LEFT_BOTTOM, label, semibold(12.5), pal.text);
            p.rect_stroke(
                rect,
                CornerRadius::same(10),
                if sel {
                    Stroke::new(2.0, ACCENT)
                } else if resp.hovered() {
                    Stroke::new(1.0, Color32::from_gray(120))
                } else {
                    Stroke::new(1.0, BORDER)
                },
                StrokeKind::Inside,
            );
            if resp.clicked() {
                s.theme_auto = choice.is_none();
                if choice.is_some() {
                    s.theme = *th;
                }
            }
            if (i + 1) % cols == 0 {
                ui.end_row();
            }
        }
    });

    ui.add_space(6.0);
    if s.theme_auto {
        note(ui, ic::INFO, SUB, t("Auto follows Windows: Light in light mode, Glass in dark mode.", "Το Αυτόματο ακολουθεί τα Windows: Light στη φωτεινή λειτουργία, Glass στη σκούρα."));
    }
    row(ui, t("Your own colours", "Δικά σου χρώματα"), Some(t("Pick the download and upload colours instead of the theme's.", "Διάλεξε τα χρώματα για download και upload αντί για του θέματος.")), |ui| {
        toggle(ui, &mut s.custom_colors);
        if s.custom_colors {
            ui.add_space(6.0);
            ui.color_edit_button_srgb(&mut s.accent2).on_hover_text("Upload");
            ui.color_edit_button_srgb(&mut s.accent).on_hover_text("Download");
        }
    });

    group(ui, t("Size & material", "Μέγεθος & υλικό"));
    row(ui, t("Background opacity", "Διαφάνεια φόντου"), Some(t("How solid the widget background is.", "Πόσο συμπαγές είναι το φόντο του widget.")), |ui| {
        slider_f32(ui, &mut s.opacity, 0.2..=1.0, |v| format!("{:.0}%", v * 100.0));
    });
    row(ui, t("Size", "Μέγεθος"), Some(t("Scale of the whole widget.", "Κλίμακα όλου του widget.")), |ui| {
        slider_f32(ui, &mut s.scale, 0.75..=2.0, |v| format!("{:.0}%", v * 100.0));
    });
    row(ui, t("Corner rounding", "Στρογγύλεμα γωνιών"), None, |ui| {
        slider_f32(ui, &mut s.corner, 0.0..=20.0, |v| format!("{v:.0} px"));
    });
}

fn monitor_picker(ui: &mut Ui, s: &mut Settings) {
    let w = ui.available_width().min(440.0);
    let h = w * 0.56;
    let (outer, _) = ui.allocate_exact_size(vec2(ui.available_width(), h + 40.0), Sense::hover());
    let screen = Rect::from_min_size(pos2(outer.center().x - w / 2.0, outer.top() + 6.0), vec2(w, h));
    let p = ui.painter().clone();
    let bezel = screen.expand(7.0);
    p.rect_filled(bezel, CornerRadius::same(14), Color32::from_rgb(30, 33, 40));
    backdrop(&p.with_clip_rect(screen), screen);
    p.rect_stroke(bezel, CornerRadius::same(14), Stroke::new(1.0, Color32::from_rgb(58, 63, 74)), StrokeKind::Inside);
    p.rect_filled(
        Rect::from_center_size(pos2(screen.center().x, bezel.bottom() + 8.0), vec2(34.0, 16.0)),
        CornerRadius::ZERO,
        Color32::from_rgb(30, 33, 40),
    );
    p.rect_filled(
        Rect::from_center_size(pos2(screen.center().x, bezel.bottom() + 18.0), vec2(124.0, 6.0)),
        CornerRadius::same(3),
        Color32::from_rgb(42, 46, 55),
    );
    // taskbar
    p.rect_filled(
        Rect::from_min_max(pos2(screen.left(), screen.bottom() - 14.0), screen.right_bottom()),
        CornerRadius::ZERO,
        Color32::from_rgba_unmultiplied(10, 12, 16, 220),
    );
    let area = Rect::from_min_max(screen.min + vec2(14.0, 14.0), screen.max - vec2(14.0, 26.0));
    let size = vec2(w * 0.17, w * 0.085);
    for rowa in Anchor::GRID.iter() {
        for a in rowa.iter() {
            let (fx, fy) = a.factors().unwrap_or((0.0, 0.0));
            let c = pos2(
                area.left() + size.x / 2.0 + (area.width() - size.x) * fx,
                area.top() + size.y / 2.0 + (area.height() - size.y) * fy,
            );
            let r = Rect::from_center_size(c, size);
            let resp = ui.interact(r, ui.id().with(("anchor", a.name())), Sense::click());
            let sel = s.anchor == *a;
            let (fill, stroke) = if sel {
                (ACCENT, Stroke::new(1.0, Color32::WHITE))
            } else if resp.hovered() {
                (Color32::from_white_alpha(70), Stroke::new(1.0, Color32::from_white_alpha(150)))
            } else {
                (Color32::from_white_alpha(20), Stroke::new(1.0, Color32::from_white_alpha(55)))
            };
            p.rect_filled(r, CornerRadius::same(5), fill);
            p.rect_stroke(r, CornerRadius::same(5), stroke, StrokeKind::Inside);
            if resp.clicked() {
                s.anchor = *a;
            }
            resp.on_hover_text(a.name());
        }
    }
}

fn page_position(ui: &mut Ui, s: &mut Settings) {
    card_frame().show(ui, |ui| {
        ui.set_width(ui.available_width());
        monitor_picker(ui, s);
        ui.vertical_centered(|ui| {
            ui.label(RichText::new(s.anchor.name()).font(semibold(15.0)).color(TEXT));
            ui.label(RichText::new(t("Click a position, or drag the widget with the mouse.", "Κλικ σε μια θέση, ή σύρε το widget με το ποντίκι.")).font(regular(11.5)).color(SUB));
        });
        ui.add_space(2.0);
    });
    ui.add_space(4.0);

    let mut free = s.anchor == Anchor::Custom;
    row(ui, t("Free position", "Ελεύθερη θέση"), Some(t("The widget stays where you dragged it.", "Το widget μένει όπου το άφησες με σύρσιμο.")), |ui| {
        if toggle(ui, &mut free).changed() {
            s.anchor = if free { Anchor::Custom } else { Anchor::BottomRight };
        }
    });
    row(ui, t("Distance from the edge", "Απόσταση από την άκρη"), Some(t("Gap between the widget and the screen edge or taskbar.", "Κενό ανάμεσα στο widget και την άκρη της οθόνης ή το taskbar.")), |ui| {
        ui.add_enabled_ui(s.anchor != Anchor::Custom, |ui| {
            slider_f32(ui, &mut s.margin, 0.0..=80.0, |v| format!("{v:.0} px"));
        });
    });

    group(ui, t("Behavior", "Συμπεριφορά"));
    row(ui, t("Always on top", "Πάντα από πάνω"), Some(t("Stays above all windows.", "Μένει πάνω από όλα τα παράθυρα.")), |ui| {
        toggle(ui, &mut s.always_on_top);
    });
    row(ui, t("Click-through", "Τα κλικ περνάνε από μέσα"), Some(t("The widget ignores the mouse. Settings only from the tray or with Ctrl+Alt+M.", "Το widget αγνοεί το ποντίκι. Ρυθμίσεις μόνο από το tray ή με Ctrl+Alt+M.")), |ui| {
        toggle(ui, &mut s.click_through);
    });
    row(ui, t("Hidden widget", "Κρυμμένο widget"), Some(t("Only the tray icon remains.", "Μένει μόνο το εικονίδιο στο tray.")), |ui| {
        toggle(ui, &mut s.hidden);
    });
}

fn page_metrics(ui: &mut Ui, s: &mut Settings, live: &Live, action: &mut Action) {
    let has_gpu = live.snap.gpu.is_some();
    let has_battery = live.snap.battery.is_some();
    group(ui, t("Network", "Δίκτυο"));
    row(ui, t("Network speed", "Ταχύτητα δικτύου"), Some(t("Live download and upload, with a graph.", "Download και upload σε πραγματικό χρόνο, με γράφημα.")), |ui| {
        toggle(ui, &mut s.show_net);
    });
    row(ui, "Ping", Some(t("Latency and packet loss. The target is set on the \"Network & ping\" page.", "Καθυστέρηση και απώλεια πακέτων. Ο στόχος αλλάζει στη σελίδα «Δίκτυο & ping».")), |ui| {
        toggle(ui, &mut s.show_ping);
    });
    row(ui, "Servers & sites", Some(t("Summary of whether the sites you watch are online.", "Σύνοψη για το αν είναι online τα sites που παρακολουθείς.")), |ui| {
        toggle(ui, &mut s.show_monitors);
    });

    group(ui, t("Hardware", "Υλικό"));
    row(ui, "CPU", Some(t("Processor usage.", "Χρήση επεξεργαστή.")), |ui| {
        toggle(ui, &mut s.show_cpu);
    });
    row(ui, "GPU", Some(if has_gpu { t("Graphics card usage and power draw.", "Χρήση κάρτας γραφικών και κατανάλωση.") } else { t("No graphics card found.", "Δεν βρέθηκε κάρτα γραφικών.") }), |ui| {
        ui.add_enabled_ui(has_gpu, |ui| {
            toggle(ui, &mut s.show_gpu);
        });
    });
    row(ui, "RAM", Some(t("Memory in use out of the total.", "Μνήμη σε χρήση από το σύνολο.")), |ui| {
        toggle(ui, &mut s.show_ram);
    });
    row(ui, "VRAM", Some(t("Graphics card memory (in the Card style).", "Μνήμη της κάρτας γραφικών (στο στυλ Card).")), |ui| {
        ui.add_enabled_ui(has_gpu, |ui| {
            toggle(ui, &mut s.show_vram);
        });
    });
    row(ui, t("Disks", "Δίσκοι"), Some(t("How full each drive is. Hover over one for the free space and the read and write speed.", "Πόσο γεμάτος είναι κάθε δίσκος. Με τον κέρσορα από πάνω βλέπεις τον ελεύθερο χώρο και την ταχύτητα ανάγνωσης και εγγραφής.")), |ui| {
        toggle(ui, &mut s.show_disk);
    });
    if s.show_disk && live.snap.disks.len() > 1 {
        // One switch per drive, so any of them can be left out of the widget.
        for d in &live.snap.disks {
            let mut on = !s.hidden_disks.iter().any(|h| h.eq_ignore_ascii_case(&d.mount));
            let desc = format!("{} {} · {:.0}%", overlay::size_str(d.free), t("free", "ελεύθερα"), d.used_pct());
            let mut changed = false;
            row(ui, &format!("      {} {}", t("Drive", "Δίσκος"), d.mount), Some(&desc), |ui| {
                changed = toggle(ui, &mut on).clicked();
            });
            if changed {
                s.hidden_disks.retain(|h| !h.eq_ignore_ascii_case(&d.mount));
                if !on {
                    s.hidden_disks.push(d.mount.clone());
                }
            }
        }
    }
    row(ui, t("Battery", "Μπαταρία"), Some(if has_battery { t("Charge and time left.", "Φόρτιση και χρόνος που απομένει.") } else { t("This PC has no battery.", "Αυτό το PC δεν έχει μπαταρία.") }), |ui| {
        ui.add_enabled_ui(has_battery, |ui| {
            toggle(ui, &mut s.show_battery);
        });
    });
    row(ui, t("Temperatures", "Θερμοκρασίες"), Some(t("Next to CPU and GPU. Yellow from 70°C, red from 82°C.", "Δίπλα σε CPU και GPU. Κίτρινο από 70°C, κόκκινο από 82°C.")), |ui| {
        toggle(ui, &mut s.show_temps);
    });
    row(ui, t("Games (FPS)", "Παιχνίδια (FPS)"), Some(t("While a full-screen game is in front: frames per second and the 1% low (the slowest 1% of frames). Needs Rigvane Sensor, below.", "Όσο ένα παιχνίδι σε πλήρη οθόνη είναι μπροστά: καρέ ανά δευτερόλεπτο και το 1% low (το πιο αργό 1% των καρέ). Χρειάζεται το Rigvane Sensor, παρακάτω.")), |ui| {
        toggle(ui, &mut s.show_game);
    });
    row(ui, t("Volume mixer", "Μίκτης έντασης"), Some(t("Your device's volume and the programs playing now. The mouse wheel on a row changes its volume, a click on the speaker mutes it, a click on the bar sets it.", "Η ένταση της συσκευής σου και τα προγράμματα που παίζουν τώρα. Η ροδέλα του ποντικιού πάνω σε μια γραμμή αλλάζει την ένταση, ένα κλικ στο ηχείο τη σιγάζει, ένα κλικ στη μπάρα την ορίζει.")), |ui| {
        toggle(ui, &mut s.show_sound);
    });

    group(ui, t("Order", "Σειρά"));
    let card = s.style == Style::Card;
    let list: Vec<Metric> = s.movable(card);
    let mut moved = None;
    card_frame().show(ui, |ui| {
        ui.set_width(ui.available_width());
        for (i, m) in list.iter().enumerate() {
            ui.horizontal(|ui| {
                ui.label(RichText::new(format!("{}.", i + 1)).font(regular(12.0)).color(SUB));
                ui.label(RichText::new(m.name()).font(semibold(13.0)).color(TEXT));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui.add_enabled(i + 1 < list.len(), egui::Button::new("▼").small()).clicked() {
                        moved = Some((*m, false));
                    }
                    if ui.add_enabled(i > 0, egui::Button::new("▲").small()).clicked() {
                        moved = Some((*m, true));
                    }
                });
            });
        }
    });
    if let Some((m, up)) = moved {
        s.move_metric(card, m, up);
    }
    ui.add_space(4.0);
    ui.horizontal(|ui| {
        let own = if card { &mut s.order_card } else { &mut s.order };
        if ui.add_enabled(!own.is_empty(), egui::Button::new(t("Back to the built-in order", "Επαναφορά της αρχικής σειράς"))).clicked() {
            own.clear();
        }
    });
    note(
        ui,
        ic::INFO,
        SUB,
        if card {
            t("This is the order of the tiles in the Card style, the one you use now. The network graph stays on top and the servers at the bottom. The other styles keep their own order.", "Αυτή είναι η σειρά των πλακιδίων στο στυλ Card, που χρησιμοποιείς τώρα. Το γράφημα δικτύου μένει πάνω και οι servers κάτω. Τα άλλα στυλ έχουν τη δική τους σειρά.")
        } else {
            t("This is the order in the Minimal, Compact and Strip styles. The Card style keeps its own order of tiles; switch to it to change that one.", "Αυτή είναι η σειρά στα στυλ Minimal, Compact και Strip. Το στυλ Card έχει τη δική του σειρά πλακιδίων· άλλαξε σε αυτό για να τη ρυθμίσεις.")
        },
    );

    group(ui, t("Your system", "Το σύστημά σου"));
    card_frame().show(ui, |ui| {
        ui.set_width(ui.available_width());
        egui::Grid::new("hw").num_columns(2).spacing(vec2(22.0, 8.0)).show(ui, |ui| {
            let kv = |ui: &mut Ui, k: &str, v: String| {
                ui.label(RichText::new(k).font(regular(12.0)).color(SUB));
                ui.label(RichText::new(v).font(semibold(12.5)).color(TEXT));
                ui.end_row();
            };
            kv(ui, t("Processor", "Επεξεργαστής"), if live.snap.cpu_name.is_empty() { "…".into() } else { live.snap.cpu_name.clone() });
            kv(ui, t("Graphics card", "Κάρτα γραφικών"), live.snap.gpu.as_ref().map(|g| g.name.clone()).unwrap_or_else(|| t("No NVIDIA found", "Δεν βρέθηκε NVIDIA").into()));
            kv(
                ui,
                t("CPU temperature", "Θερμοκρασία CPU"),
                match live.snap.cpu_temp {
                    Some(t) => format!("{t:.0}°C · {}", live.snap.cpu_temp_source),
                    None => t("No source", "Δεν υπάρχει πηγή").into(),
                },
            );
        });
    });
    ui.add_space(4.0);
    sensor_section(ui, live, action);
}

fn sensor_section(ui: &mut Ui, live: &Live, action: &mut Action) {
    use crate::sensor_install::{SensorOp, SensorView};
    group(ui, t("Temperature sensor", "Αισθητήρας θερμοκρασίας"));
    let working = matches!(live.sensor_op, SensorOp::Working | SensorOp::Downloading);
    let (status, col) = match live.sensor {
        SensorView::NotBundled => (t("Not included in this build", "Δεν περιέχεται σε αυτό το build").to_string(), WARN),
        SensorView::Unsupported { .. } => (t("CPU not supported", "Μη υποστηριζόμενη CPU").to_string(), SUB),
        SensorView::NoPawnio { .. } => (t("PawnIO missing", "Λείπει το PawnIO").to_string(), WARN),
        SensorView::NotInstalled => (t("Not active", "Δεν είναι ενεργός").to_string(), SUB),
        SensorView::NotResponding => (t("Installed, not responding", "Εγκατεστημένος, χωρίς απόκριση").to_string(), WARN),
        SensorView::Running { version, needs_update: false } => (format!("{} · v{version}", t("Running", "Λειτουργεί")), GOOD),
        SensorView::Running { version, needs_update: true } => (format!("{} v{version}", t("Old version", "Παλιά έκδοση")), WARN),
        SensorView::Error(e) => (e.clone(), BAD),
    };
    row(
        ui,
        "Rigvane Sensor",
        Some(t("A small Windows service that reads the CPU temperature and power (AMD Ryzen, Intel Core) through PawnIO, and counts game frames and network use per program from Windows' own event log. The widget itself stays without administrator rights.", "Μικρή υπηρεσία των Windows που διαβάζει τη θερμοκρασία και την κατανάλωση του επεξεργαστή (AMD Ryzen, Intel Core) μέσω PawnIO και μετράει τα καρέ των παιχνιδιών και τη χρήση δικτύου ανά πρόγραμμα από το αρχείο συμβάντων των ίδιων των Windows. Το widget μένει χωρίς δικαιώματα διαχειριστή.")),
        |ui| pill(ui, &status, col),
    );
    ui.add_space(6.0);
    ui.horizontal(|ui| {
        ui.add_enabled_ui(!working, |ui| match live.sensor {
            SensorView::NotBundled => {}
            SensorView::Unsupported { installed } => {
                if *installed && icon_button(ui, ic::DELETE, t("Uninstall", "Απεγκατάσταση"), false).clicked() {
                    *action = Action::UninstallSensor;
                }
            }
            SensorView::NoPawnio { installed } => {
                if icon_button(ui, ic::DOWNLOAD, t("Enable CPU temperature", "Ενεργοποίηση θερμοκρασίας CPU"), true).clicked() {
                    *action = Action::InstallSensor;
                }
                if icon_button(ui, ic::OPEN, "pawnio.eu", false).clicked() {
                    *action = Action::OpenUrl("https://pawnio.eu".into());
                }
                if *installed && icon_button(ui, ic::DELETE, t("Uninstall", "Απεγκατάσταση"), false).clicked() {
                    *action = Action::UninstallSensor;
                }
            }
            SensorView::NotInstalled => {
                if icon_button(ui, ic::DOWNLOAD, t("Enable CPU temperature", "Ενεργοποίηση θερμοκρασίας CPU"), true).clicked() {
                    *action = Action::InstallSensor;
                }
            }
            SensorView::Running { needs_update, .. } => {
                if *needs_update && icon_button(ui, ic::REFRESH, t("Update sensor", "Ενημέρωση αισθητήρα"), true).clicked() {
                    *action = Action::InstallSensor;
                }
                if icon_button(ui, ic::DELETE, t("Uninstall", "Απεγκατάσταση"), false).clicked() {
                    *action = Action::UninstallSensor;
                }
            }
            SensorView::NotResponding | SensorView::Error(_) => {
                if icon_button(ui, ic::REFRESH, t("Reinstall", "Επανεγκατάσταση"), true).clicked() {
                    *action = Action::InstallSensor;
                }
                if icon_button(ui, ic::DELETE, t("Uninstall", "Απεγκατάσταση"), false).clicked() {
                    *action = Action::UninstallSensor;
                }
            }
        });
    });
    match live.sensor_op {
        SensorOp::Downloading => note(ui, ic::INFO, ACCENT, t("Downloading PawnIO…", "Λήψη του PawnIO…")),
        SensorOp::Restart => note(ui, ic::INFO, WARN, t("Installed. Restart Windows to finish: the driver starts working after that.", "Εγκαταστάθηκε. Κάνε επανεκκίνηση των Windows για να ολοκληρωθεί: ο driver δουλεύει μετά από αυτήν.")),
        SensorOp::Working => note(ui, ic::INFO, ACCENT, t("Approve the Windows prompt (UAC). Installing can take a minute…", "Έγκρινε το παράθυρο των Windows (UAC). Η εγκατάσταση μπορεί να πάρει ένα λεπτό…")),
        SensorOp::Cancelled => note(ui, ic::INFO, SUB, t("Cancelled.", "Ακυρώθηκε.")),
        SensorOp::Failed(e) => note(ui, ic::WARNING, BAD, e),
        SensorOp::Done | SensorOp::Idle => {}
    }
    match live.sensor {
        SensorView::NoPawnio { .. } => note(
            ui,
            ic::INFO,
            ACCENT,
            t("Reading the temperature needs PawnIO, a signed open-source driver. Enabling downloads it (3.4 MB) from its author's GitHub, checks its digital signature and installs it, with one Windows approval.", "Η ανάγνωση της θερμοκρασίας χρειάζεται το PawnIO, έναν υπογεγραμμένο driver ανοιχτού κώδικα. Με την ενεργοποίηση κατεβαίνει (3,4 MB) από το GitHub του δημιουργού του, ελέγχεται η ψηφιακή υπογραφή του και εγκαθίσταται, με μία έγκριση των Windows."),
        ),
        SensorView::Unsupported { .. } => note(
            ui,
            ic::INFO,
            ACCENT,
            t(
                "The sensor reads AMD Ryzen and Threadripper (family 17h to 1Ah) and Intel Core CPUs. On other CPUs Rigvane takes the temperature from LibreHardwareMonitor if it is running.",
                "Ο αισθητήρας διαβάζει AMD Ryzen και Threadripper (family 17h έως 1Ah) και Intel Core. Σε άλλους επεξεργαστές το Rigvane παίρνει τη θερμοκρασία από το LibreHardwareMonitor αν τρέχει.",
            ),
        ),
        SensorView::NotInstalled => note(
            ui,
            ic::INFO,
            ACCENT,
            t("Enabling asks for administrator permission once and copies the sensor to Program Files\\Rigvane. Without it, Rigvane takes the temperature from LibreHardwareMonitor if it is running.", "Η ενεργοποίηση ζητά άδεια διαχειριστή μία φορά και αντιγράφει τον αισθητήρα στο Program Files\\Rigvane. Χωρίς αυτόν, το Rigvane παίρνει τη θερμοκρασία από το LibreHardwareMonitor αν τρέχει."),
        ),
        _ => {}
    }
}

fn page_network(ui: &mut Ui, s: &mut Settings, live: &Live, action: &mut Action) {
    group(ui, t("Measurement", "Μέτρηση"));
    row(ui, t("Units", "Μονάδες"), Some(t("Bytes per second, or bits (like your line speed).", "Bytes ανά δευτερόλεπτο ή bits (όπως η ταχύτητα της γραμμής σου).")), |ui| {
        segmented(ui, &mut s.units, &[(Units::Bytes, "MB/s"), (Units::Bits, "Mbps")]);
    });
    row(ui, t("Network adapter", "Κάρτα δικτύου"), Some(t("\"Automatic\" skips virtual adapters (WSL, Docker, Tailscale, VPN) so traffic is not counted twice.", "Το «Αυτόματα» αγνοεί εικονικές κάρτες (WSL, Docker, Tailscale, VPN) για να μη μετράει διπλά.")), |ui| {
        let current = match &s.iface {
            Iface::Auto => t("Automatic", "Αυτόματα").to_string(),
            Iface::All => t("All", "Όλες").to_string(),
            Iface::Named(n) => n.clone(),
        };
        egui::ComboBox::from_id_salt("iface").width(240.0).selected_text(current).show_ui(ui, |ui| {
            ui.selectable_value(&mut s.iface, Iface::Auto, t("Automatic (physical adapters)", "Αυτόματα (φυσικές κάρτες)"));
            ui.selectable_value(&mut s.iface, Iface::All, t("All", "Όλες"));
            ui.separator();
            for (name, _) in &live.net.interfaces {
                ui.selectable_value(&mut s.iface, Iface::Named(name.clone()), name);
            }
        });
    });
    row(ui, t("Refresh", "Ανανέωση"), Some(t("How often the values are read.", "Πόσο συχνά διαβάζονται οι τιμές.")), |ui| {
        segmented(ui, &mut s.interval_ms, &[(500u64, "0.5 s"), (1000, "1 s"), (2000, "2 s")]);
    });
    row(ui, t("Graph history", "Ιστορικό γραφήματος"), Some(t("How many samples the graph holds.", "Πόσα δείγματα χωράει το γράφημα.")), |ui| {
        let mut h = s.history_secs as f32;
        if slider_f32(ui, &mut h, 20.0..=180.0, |v| format!("{v:.0}")).changed() {
            s.history_secs = h as usize;
        }
    });
    row(ui, t("Session totals & peak", "Σύνολα συνεδρίας & peak"), Some(t("How much data passed since Rigvane started.", "Πόσα δεδομένα πέρασαν από τότε που άνοιξε το Rigvane.")), |ui| {
        toggle(ui, &mut s.show_totals);
        if ui.button(t("Reset", "Μηδενισμός")).clicked() {
            *action = Action::ResetTotals;
        }
    });

    group(ui, "Ping");
    row(ui, t("Target", "Στόχος"), Some(t("IP or domain, e.g. 1.1.1.1, 8.8.8.8 or your server.", "IP ή domain, π.χ. 1.1.1.1, 8.8.8.8 ή ο server σου.")), |ui| {
        toggle(ui, &mut s.show_ping);
        ui.add(TextEdit::singleline(&mut s.ping_target).desired_width(180.0).margin(vec2(8.0, 6.0)));
    });
    let p = live.ping;
    card_frame().show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            let stat = |ui: &mut Ui, label: &str, value: String, col: Color32| {
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 0.0;
                    ui.label(RichText::new(label).font(regular(11.0)).color(SUB));
                    ui.label(RichText::new(value).font(semibold(22.0)).color(col));
                });
                ui.add_space(30.0);
            };
            let now_col = match p.last {
                None => BAD,
                Some(m) if m < 60.0 => GOOD,
                Some(m) if m < 130.0 => WARN,
                _ => BAD,
            };
            let now = match (p.last, p.resolved) {
                (Some(m), _) => format!("{m:.0} ms"),
                (None, true) => t("timeout", "λήξη χρόνου").into(),
                _ => "—".into(),
            };
            stat(ui, t("Now", "Τώρα"), now, now_col);
            stat(ui, t("Average", "Μέσος όρος"), p.avg.map(|m| format!("{m:.0} ms")).unwrap_or_else(|| "—".into()), TEXT);
            stat(ui, t("Loss", "Απώλεια"), format!("{:.0}%", p.loss_pct), if p.loss_pct > 0.0 { WARN } else { TEXT });
        });
        if p.samples > 0 && !p.resolved {
            ui.label(RichText::new(t("Host not found.", "Δεν βρέθηκε ο host.")).font(regular(11.5)).color(BAD));
        }
    });
    speed_test(ui, s, live, action);
}

/// Run a speed test and see the last results.
fn speed_test(ui: &mut Ui, s: &mut Settings, live: &Live, action: &mut Action) {
    use crate::speedtest::Phase;
    group(ui, t("Speed test", "Τεστ ταχύτητας"));
    let rate = |v: f64| {
        let (n, u) = crate::net::fmt_rate(v, s.units);
        format!("{n} {u}")
    };
    let st = live.speed;
    card_frame().show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            let stat = |ui: &mut Ui, label: &str, value: String, col: Color32| {
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 0.0;
                    ui.label(RichText::new(label).font(regular(11.0)).color(SUB));
                    ui.label(RichText::new(value).font(semibold(22.0)).color(col));
                });
                ui.add_space(30.0);
            };
            let last = s.speed_tests.last();
            stat(ui, "Download", last.map(|r| rate(r.down)).unwrap_or_else(|| "—".into()), TEXT);
            stat(ui, "Upload", last.map(|r| rate(r.up)).unwrap_or_else(|| "—".into()), TEXT);
            stat(ui, "Ping", last.map(|r| format!("{:.0} ms", r.ping_ms)).unwrap_or_else(|| "—".into()), TEXT);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.add_enabled_ui(!st.running(), |ui| {
                    if icon_button(ui, ic::SYNC, t("Run speed test", "Εκτέλεση τεστ"), true).clicked() {
                        *action = Action::SpeedTest;
                    }
                });
            });
        });
        if st.running() {
            let doing = match st.phase {
                Phase::Ping => t("Measuring ping…", "Μέτρηση ping…").to_string(),
                Phase::Download => format!("Download… {}", rate(st.live)),
                _ => format!("Upload… {}", rate(st.live)),
            };
            ui.add(egui::ProgressBar::new(st.progress).text(doing));
        }
        if let Phase::Failed(e) = &st.phase {
            ui.label(RichText::new(e).font(regular(11.5)).color(BAD));
        }
        if let Some(r) = s.speed_tests.last() {
            ui.label(RichText::new(crate::platform::local_time(r.at)).font(regular(11.0)).color(SUB));
        }
    });
    if s.speed_tests.len() > 1 {
        card_frame().show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(RichText::new(t("Earlier results", "Προηγούμενα αποτελέσματα")).font(semibold(12.0)).color(TEXT));
            egui::Grid::new("speed-tests").num_columns(4).spacing(vec2(24.0, 4.0)).show(ui, |ui| {
                for r in s.speed_tests.iter().rev().skip(1).take(10) {
                    ui.label(RichText::new(crate::platform::local_time(r.at)).font(regular(11.5)).color(SUB));
                    ui.label(RichText::new(format!("↓ {}", rate(r.down))).font(regular(11.5)).color(TEXT));
                    ui.label(RichText::new(format!("↑ {}", rate(r.up))).font(regular(11.5)).color(TEXT));
                    ui.label(RichText::new(format!("{:.0} ms", r.ping_ms)).font(regular(11.5)).color(SUB));
                    ui.end_row();
                }
            });
            if ui.button(t("Clear results", "Διαγραφή αποτελεσμάτων")).clicked() {
                s.speed_tests.clear();
            }
        });
    }
    note(ui, ic::INFO, SUB, t("Uses Cloudflare's speed test servers and runs only when you start it. It downloads up to 50 MB and uploads up to 20 MB; less on a slower connection.", "Χρησιμοποιεί τους servers τεστ ταχύτητας της Cloudflare και τρέχει μόνο όταν το ξεκινάς. Κατεβάζει έως 50 MB και ανεβάζει έως 20 MB· λιγότερα σε πιο αργή σύνδεση."));
}

/// Last-day uptime, average reply time, certificate days and a small graph of recent checks.
fn server_history(ui: &mut Ui, st: &MonState) {
    let now = std::time::Instant::now();
    let day = crate::uptime::KEEP;
    let mut parts = Vec::new();
    if let Some(p) = st.log.uptime(now, day) {
        parts.push((format!("{} {}", t("24 h", "24 ώρες"), crate::uptime::pct_text(p)), match crate::uptime::grade(p) {
            crate::uptime::Grade::Good => GOOD,
            crate::uptime::Grade::Warn => WARN,
            crate::uptime::Grade::Bad => BAD,
        }));
    }
    if let Some(ms) = st.log.avg_ms(now, day) {
        parts.push((format!("{} {ms:.0} ms", t("avg", "μ.ό.")), SUB));
    }
    match &st.ssl {
        Some(Ok(d)) if *d < 0 => parts.push((t("certificate expired", "το πιστοποιητικό έληξε").to_string(), BAD)),
        Some(Ok(d)) => parts.push((
            format!("SSL {d} {}", if *d == 1 { t("day", "ημέρα") } else { t("days", "ημέρες") }),
            if *d < crate::probe::SSL_WARN_DAYS { WARN } else { SUB },
        )),
        Some(Err(_)) | None => {}
    }
    for (i, (text, color)) in parts.iter().enumerate() {
        if i > 0 {
            ui.label(RichText::new("·").font(regular(11.0)).color(SUB));
        }
        ui.label(RichText::new(text).font(regular(11.0)).color(*color));
    }

    // One bar per check, newest on the right: height = reply time, red = failed.
    const BARS: usize = 60;
    let checks: Vec<_> = st.log.recent(now, day).collect();
    let checks = &checks[checks.len().saturating_sub(BARS)..];
    let w = 3.0;
    let h = 16.0;
    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
        let (r, resp) = ui.allocate_exact_size(vec2(BARS as f32 * w, h), Sense::hover());
        let top = checks.iter().filter_map(|c| c.ms).fold(1.0f32, f32::max);
        let x0 = r.right() - checks.len() as f32 * w;
        for (i, c) in checks.iter().enumerate() {
            let x = x0 + i as f32 * w;
            let (bh, color) = match (c.ok, c.ms) {
                (false, _) => (h, BAD),
                (true, Some(ms)) => ((ms / top * h).max(2.0), GOOD.gamma_multiply(0.8)),
                (true, None) => (h * 0.5, GOOD.gamma_multiply(0.8)),
            };
            ui.painter().rect_filled(egui::Rect::from_min_max(egui::pos2(x, r.bottom() - bh), egui::pos2(x + w - 1.0, r.bottom())), 0.5, color);
        }
        resp.on_hover_text(t("Recent checks: height is the reply time, red is a failed check.", "Πρόσφατοι έλεγχοι: το ύψος είναι ο χρόνος απόκρισης, κόκκινο είναι αποτυχία."));
    });
}

fn page_servers(ui: &mut Ui, s: &mut Settings, live: &Live, action: &mut Action) {
    ui.horizontal(|ui| {
        if icon_button(ui, ic::ADD, t("Add", "Προσθήκη"), true).clicked() {
            s.monitors.push(MonitorCfg { name: t("New site", "Νέο site").into(), target: "https://".into() });
        }
        if icon_button(ui, ic::REFRESH, t("Check now", "Έλεγχος τώρα"), false).clicked() {
            *action = Action::RunChecks;
        }
    });
    ui.add_space(8.0);

    let mut remove: Option<usize> = None;
    for (i, m) in s.monitors.iter_mut().enumerate() {
        let st = live.mons.iter().find(|x| x.target.trim() == m.target.trim());
        let (dot, status) = match st.and_then(|x| x.up) {
            Some(true) => (GOOD, st.and_then(|x| x.ms).map(|v| format!("{} · {v:.0} ms", t("Online", "Ενεργός"))).unwrap_or_else(|| t("Online", "Ενεργός").into())),
            Some(false) => (BAD, t("Offline", "Εκτός").to_string()),
            None => (SUB, t("Waiting…", "Αναμονή…").to_string()),
        };
        ui.push_id(i, |ui| {
            card_frame().show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    let (r, _) = ui.allocate_exact_size(vec2(16.0, 30.0), Sense::hover());
                    ui.painter().circle_filled(r.center(), 5.5, dot);
                    ui.painter().circle_stroke(r.center(), 9.0, Stroke::new(2.0, dot.gamma_multiply(0.25)));
                    ui.add(
                        TextEdit::singleline(&mut m.name)
                            .font(semibold(14.5))
                            .desired_width(200.0)
                            .frame(Frame::NONE)
                            .margin(vec2(4.0, 4.0)),
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let del = if has_icons() {
                            egui::Button::new(RichText::new(ic::DELETE).font(icon_font(13.0)).color(SUB)).frame(false)
                        } else {
                            egui::Button::new(RichText::new("×").color(SUB)).frame(false)
                        };
                        if ui.add(del).on_hover_text(t("Remove", "Αφαίρεση")).clicked() {
                            remove = Some(i);
                        }
                        ui.add_space(4.0);
                        pill(ui, &status, dot);
                    });
                });
                ui.horizontal(|ui| {
                    ui.add_space(24.0);
                    let kind = match kind_of(&m.target) {
                        Kind::Http => "HTTP",
                        Kind::Tcp => "TCP",
                        Kind::Ping => "PING",
                    };
                    pill(ui, kind, ACCENT);
                    ui.add(
                        TextEdit::singleline(&mut m.target)
                            .desired_width(ui.available_width())
                            .margin(vec2(8.0, 6.0))
                            .hint_text("https://site.gr  ·  host:port  ·  IP"),
                    );
                });
                if let Some(st) = st {
                    if st.log.len() > 0 {
                        ui.horizontal(|ui| {
                            ui.add_space(24.0);
                            server_history(ui, st);
                        });
                    }
                    let detail = st.detail.text();
                    if !detail.is_empty() {
                        ui.horizontal(|ui| {
                            ui.add_space(24.0);
                            ui.label(RichText::new(&detail).font(regular(11.0)).color(SUB));
                        });
                    }
                }
            });
        });
        ui.add_space(2.0);
    }
    if let Some(i) = remove {
        s.monitors.remove(i);
    }
    if s.monitors.is_empty() {
        note(ui, ic::INFO, ACCENT, t("No servers yet. Press \"Add\".", "Δεν υπάρχουν servers. Πάτα «Προσθήκη»."));
    }

    group(ui, t("Check settings", "Ρυθμίσεις ελέγχου"));
    row(ui, t("Check every", "Έλεγχος κάθε"), None, |ui| {
        let mut v = s.monitor_interval_s as f32;
        let r = slider_f32(ui, &mut v, 30.0..=600.0, |x| {
            if x >= 60.0 {
                format!("{:.1} {}", x / 60.0, t("min", "λεπτά"))
            } else {
                format!("{x:.0} s")
            }
        });
        if r.changed() {
            s.monitor_interval_s = v as u64;
        }
    });
    row(ui, t("Notify when it goes down or comes back", "Ειδοποίηση όταν πέφτει ή επανέρχεται"), Some(t("A site counts as offline after 2 failed checks in a row.", "Ένα «offline» μετράει μετά από 2 αποτυχημένους ελέγχους στη σειρά.")), |ui| {
        toggle(ui, &mut s.notify_monitors);
    });
    row(ui, t("Show on the widget", "Εμφάνιση στο widget"), None, |ui| {
        toggle(ui, &mut s.show_monitors);
    });
    ui.add_space(4.0);
    note(
        ui,
        ic::INFO,
        ACCENT,
        t("https://… checks the page. host:port checks a TCP connection (e.g. example.com:22 for SSH). A bare host or IP is pinged. Replies 401/403/429 count as online: the server answers, it just blocks bots.", "https://… ελέγχει τη σελίδα. host:port ελέγχει σύνδεση TCP (π.χ. example.com:22 για SSH). Σκέτο host ή IP κάνει ping. Απαντήσεις 401/403/429 μετράνε ως online: ο server απαντά, απλώς μπλοκάρει bots."),
    );
}

fn page_alerts(ui: &mut Ui, s: &mut Settings, live: &Live, action: &mut Action) {
    group(ui, t("Temperatures", "Θερμοκρασίες"));
    row(ui, t("High temperature alert", "Ειδοποίηση υψηλής θερμοκρασίας"), Some(t("For CPU and GPU.", "Για CPU και GPU.")), |ui| {
        toggle(ui, &mut s.alert_temps);
    });
    let cpu_desc = if live.snap.cpu_temp.is_none() { Some(t("Needs the temperature sensor (\"What it shows\" page).", "Θέλει τον αισθητήρα θερμοκρασίας (σελίδα «Τι δείχνει»).")) } else { None };
    row(ui, t("CPU limit", "Όριο CPU"), cpu_desc, |ui| {
        ui.add_enabled_ui(s.alert_temps, |ui| {
            slider_f32(ui, &mut s.cpu_alert_c, 60.0..=100.0, |v| format!("{v:.0} °C"));
        });
    });
    row(ui, t("GPU limit", "Όριο GPU"), None, |ui| {
        ui.add_enabled_ui(s.alert_temps, |ui| {
            slider_f32(ui, &mut s.gpu_alert_c, 60.0..=95.0, |v| format!("{v:.0} °C"));
        });
    });

    group(ui, t("Connection", "Σύνδεση"));
    row(ui, t("High ping or connection loss", "Υψηλό ping ή απώλεια σύνδεσης"), Some(t("When the average passes the limit or more than half the packets are lost.", "Όταν ο μέσος όρος περάσει το όριο ή χαθούν πάνω από τα μισά πακέτα.")), |ui| {
        toggle(ui, &mut s.alert_ping);
    });
    row(ui, t("Ping limit", "Όριο ping"), None, |ui| {
        ui.add_enabled_ui(s.alert_ping, |ui| {
            slider_f32(ui, &mut s.ping_alert_ms, 50.0..=500.0, |v| format!("{v:.0} ms"));
        });
    });

    group(ui, t("On your phone", "Στο κινητό σου"));
    note(
        ui,
        ic::INFO,
        ACCENT,
        t(
            "Get the same notifications on Telegram, Discord or any service that takes a webhook (ntfy, Slack, Home Assistant…). Fill in only the ones you use. Tokens and addresses are stored encrypted for your Windows account.",
            "Λάβε τις ίδιες ειδοποιήσεις στο Telegram, στο Discord ή σε όποια υπηρεσία δέχεται webhook (ntfy, Slack, Home Assistant…). Συμπλήρωσε μόνο όσα χρησιμοποιείς. Τα tokens και οι διευθύνσεις αποθηκεύονται κρυπτογραφημένα για τον λογαριασμό σου στα Windows.",
        ),
    );
    if crate::secret::seal_failed() {
        note(
            ui,
            ic::WARNING,
            BAD,
            t(
                "Windows could not encrypt a token or address, so it was not saved: it works until Rigvane closes. Try again after signing out and back in to Windows.",
                "Τα Windows δεν μπόρεσαν να κρυπτογραφήσουν ένα token ή μια διεύθυνση, οπότε δεν αποθηκεύτηκε: δουλεύει μέχρι να κλείσει το Rigvane. Ξαναδοκίμασε αφού αποσυνδεθείς και ξανασυνδεθείς στα Windows.",
            ),
        );
    }
    row(
        ui,
        t("Telegram bot token", "Token του Telegram bot"),
        Some(t("Create a bot with @BotFather in Telegram and paste the token it gives you.", "Φτιάξε bot με τον @BotFather στο Telegram και επικόλλησε το token που σου δίνει.")),
        |ui| {
            ui.add(TextEdit::singleline(&mut s.remote.telegram_token.0).password(true).desired_width(280.0).margin(vec2(8.0, 6.0)).hint_text("123456789:AA…"));
        },
    );
    row(
        ui,
        t("Telegram chat ID", "Chat ID στο Telegram"),
        Some(t("Send any message to your bot, then press \"Find\".", "Στείλε οποιοδήποτε μήνυμα στο bot σου και πάτα «Εύρεση».")),
        |ui| {
            if ui.add_enabled(s.remote.telegram_token.is_set(), egui::Button::new(t("Find", "Εύρεση"))).clicked() {
                *action = Action::FindTelegramChat;
            }
            ui.add(TextEdit::singleline(&mut s.remote.telegram_chat).desired_width(180.0).margin(vec2(8.0, 6.0)));
        },
    );
    row(ui, t("Discord webhook", "Discord webhook"), Some(t("Channel settings → Integrations → Webhooks → Copy URL.", "Ρυθμίσεις καναλιού → Integrations → Webhooks → Copy URL.")), |ui| {
        ui.add(TextEdit::singleline(&mut s.remote.discord.0).password(true).desired_width(280.0).margin(vec2(8.0, 6.0)).hint_text("https://discord.com/api/webhooks/…"));
    });
    row(
        ui,
        "Webhook",
        Some(t("Any address that accepts a JSON POST: {source, event, title, message, time}.", "Όποια διεύθυνση δέχεται JSON POST: {source, event, title, message, time}.")),
        |ui| {
            ui.add(TextEdit::singleline(&mut s.remote.webhook.0).password(true).desired_width(280.0).margin(vec2(8.0, 6.0)).hint_text("https://…"));
        },
    );
    row(ui, t("Sites going down or coming back", "Sites που πέφτουν ή επανέρχονται"), None, |ui| {
        toggle(ui, &mut s.remote_servers);
    });
    row(ui, t("Certificates about to expire", "Πιστοποιητικά που λήγουν"), Some(t("When a site's TLS certificate has less than 14 days left; once a day.", "Όταν το πιστοποιητικό TLS ενός site έχει λιγότερο από 14 ημέρες· μία φορά τη μέρα.")), |ui| {
        toggle(ui, &mut s.remote_ssl);
    });
    row(ui, t("Temperature and ping alerts", "Ειδοποιήσεις θερμοκρασίας και ping"), None, |ui| {
        toggle(ui, &mut s.remote_alerts);
    });
    row(ui, t("Test the channels", "Δοκιμή καναλιών"), None, |ui| {
        if ui.add_enabled(s.remote.any(), egui::Button::new(t("Send test", "Αποστολή δοκιμής"))).clicked() {
            *action = Action::TestRemote;
        }
    });
    match &live.remote_status {
        Some(Ok(m)) => note(ui, ic::INFO, GOOD, m),
        Some(Err(e)) => note(ui, ic::WARNING, BAD, e),
        None => {}
    }

    group(ui, t("Test", "Δοκιμή"));
    row(
        ui,
        t("Test notification", "Δοκιμαστική ειδοποίηση"),
        Some(t("The same alert does not repeat within 10 minutes or before the value drops below the limit.", "Η ίδια ειδοποίηση δεν ξαναβγαίνει πριν περάσουν 10 λεπτά ή πριν πέσει η τιμή κάτω από το όριο.")),
        |ui| {
            if icon_button(ui, ic::BELL, t("Send", "Αποστολή"), false).clicked() {
                *action = Action::TestToast;
            }
        },
    );
}

/// "5 min", "2 h 10 min", "40 s".
fn span_text(secs: f64) -> String {
    let s = secs.max(0.0).round() as u64;
    match (s / 3600, s % 3600 / 60) {
        (0, 0) => format!("{s} s"),
        (0, m) => format!("{m} min"),
        (h, 0) => format!("{h} h"),
        (h, m) => format!("{h} h {m} min"),
    }
}

struct Line<'a> {
    series: Series,
    label: &'a str,
    color: Color32,
}

/// One graph card of the History page.
fn chart(ui: &mut Ui, live: &Live, range: f64, title: &str, lines: &[Line], ceiling: &dyn Fn(f32) -> f32, fmt: &dyn Fn(f32) -> String) {
    card_frame().show(ui, |ui| {
        let w = ui.available_width();
        ui.set_width(w);
        // No more columns than there are stored samples in the range, so short ranges stay sharp.
        let n = ((w / 2.0) as usize).min((range / history::BUCKET_S) as usize).max(2);
        let cols: Vec<Vec<Option<f32>>> = lines.iter().map(|l| live.history.columns(l.series, live.now, range, n)).collect();
        ui.label(RichText::new(title).font(semibold(13.5)).color(TEXT));
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            for (l, c) in lines.iter().zip(&cols) {
                let (dot, _) = ui.allocate_exact_size(vec2(8.0, 8.0), Sense::hover());
                ui.painter().circle_filled(dot.center(), 4.0, l.color);
                let text = match history::stats(c) {
                    Some((avg, max)) => format!("{}   {} {} · {} {}", l.label, t("avg", "μ.ό."), fmt(avg), t("max", "μέγ."), fmt(max)),
                    None => format!("{}   {}", l.label, t("no readings", "χωρίς μετρήσεις")),
                };
                ui.label(RichText::new(text).font(regular(11.5)).color(SUB));
                ui.add_space(12.0);
            }
        });
        let (rect, resp) = ui.allocate_exact_size(vec2(w, 92.0), Sense::hover());
        let p = ui.painter().with_clip_rect(rect);
        let top = ceiling(cols.iter().flatten().flatten().copied().fold(0.0, f32::max));
        for f in [0.0, 0.5, 1.0] {
            let y = rect.bottom() - 1.0 - f * (rect.height() - 2.0);
            p.line_segment([pos2(rect.left(), y), pos2(rect.right(), y)], Stroke::new(1.0, BORDER));
            if f > 0.0 {
                p.text(pos2(rect.left() + 4.0, y + 2.0), Align2::LEFT_TOP, fmt(top * f), regular(10.0), SUB.gamma_multiply(0.8));
            }
        }
        let at = |i: usize, v: f32| pos2(rect.left() + (i as f32 + 0.5) / n as f32 * rect.width(), rect.bottom() - 1.0 - (v / top).clamp(0.0, 1.0) * (rect.height() - 2.0));
        for (l, c) in lines.iter().zip(&cols) {
            // A gap in the readings breaks the line instead of being drawn as zero.
            let mut run: Vec<egui::Pos2> = Vec::new();
            for (i, v) in c.iter().chain(std::iter::once(&None)).enumerate() {
                match v {
                    Some(v) => run.push(at(i, *v)),
                    None => {
                        match run.len() {
                            0 => {}
                            1 => {
                                p.circle_filled(run[0], 1.5, l.color);
                            }
                            _ => {
                                p.add(egui::Shape::line(std::mem::take(&mut run), Stroke::new(1.6, l.color)));
                            }
                        }
                        run.clear();
                    }
                }
            }
        }
        if let Some(pos) = resp.hover_pos() {
            let i = (((pos.x - rect.left()) / rect.width() * n as f32) as usize).min(n - 1);
            let x = rect.left() + (i as f32 + 0.5) / n as f32 * rect.width();
            p.line_segment([pos2(x, rect.top()), pos2(x, rect.bottom())], Stroke::new(1.0, Color32::from_white_alpha(70)));
            let ago = range * (1.0 - (i as f64 + 0.5) / n as f64);
            let mut tip = t("{span} ago", "πριν από {span}").replace("{span}", &span_text(ago));
            for (l, c) in lines.iter().zip(&cols) {
                if let Some(v) = c[i] {
                    p.circle_filled(at(i, v), 3.0, l.color);
                    tip += &format!("\n{}: {}", l.label, fmt(v));
                }
            }
            resp.on_hover_text_at_pointer(tip);
        }
        ui.horizontal(|ui| {
            ui.label(RichText::new(t("{span} ago", "πριν από {span}").replace("{span}", &span_text(range))).font(regular(10.5)).color(SUB));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.label(RichText::new(t("now", "τώρα")).font(regular(10.5)).color(SUB));
            });
        });
    });
    ui.add_space(4.0);
}

fn page_history(ui: &mut Ui, s: &Settings, live: &Live) {
    let id = ui.scope_id().with("vp-history-range");
    let mut range: u32 = ui.data(|d| d.get_temp(id)).unwrap_or(3600);
    ui.horizontal(|ui| {
        segmented(
            ui,
            &mut range,
            &[(300, "5 min"), (3600, t("1 hour", "1 ώρα")), (6 * 3600, t("6 hours", "6 ώρες")), (24 * 3600, t("24 hours", "24 ώρες"))],
        );
    });
    ui.data_mut(|d| d.insert_temp(id, range));
    ui.add_space(8.0);
    if live.history.len() < 2 {
        note(ui, ic::INFO, SUB, t("Collecting the first readings…", "Μαζεύονται οι πρώτες μετρήσεις…"));
    }
    let range = range as f64;
    let pal = s.palette();
    let second = Color32::from_rgb(255, 138, 101);
    let pct = |v: f32| format!("{v:.0}%");
    let deg = |v: f32| format!("{v:.0}°C");
    let rate = |v: f32| {
        let (n, u) = crate::net::fmt_rate(v as f64, s.units);
        format!("{n} {u}")
    };
    chart(ui, live, range, t("Network", "Δίκτυο"), &[Line { series: Series::Down, label: "Download", color: pal.down }, Line { series: Series::Up, label: "Upload", color: pal.up }], &|max| crate::net::rate_ceiling(max, s.units), &rate);
    chart(ui, live, range, t("CPU and GPU usage", "Χρήση CPU και GPU"), &[Line { series: Series::Cpu, label: "CPU", color: ACCENT }, Line { series: Series::Gpu, label: "GPU", color: second }], &|_| 100.0, &pct);
    chart(ui, live, range, t("Temperatures", "Θερμοκρασίες"), &[Line { series: Series::CpuTemp, label: "CPU", color: ACCENT }, Line { series: Series::GpuTemp, label: "GPU", color: second }], &|_| 100.0, &deg);
    chart(ui, live, range, "RAM", &[Line { series: Series::Ram, label: "RAM", color: GOOD }], &|_| 100.0, &pct);
    chart(ui, live, range, "Ping", &[Line { series: Series::Ping, label: live.ping.target.as_str(), color: WARN }], &history::nice_ceiling, &|v| format!("{v:.0} ms"));
    chart(ui, live, range, t("CPU power", "Κατανάλωση CPU"), &[Line { series: Series::CpuPower, label: "CPU", color: ACCENT }], &history::nice_ceiling, &|v| format!("{v:.0} W"));
    if live.history.columns(Series::Fps, live.now, range, 64).iter().any(Option::is_some) {
        chart(ui, live, range, t("Game frame rate", "Καρέ παιχνιδιού"), &[Line { series: Series::Fps, label: "FPS", color: GOOD }], &history::nice_ceiling, &|v| format!("{v:.0} fps"));
    }
    note(ui, ic::INFO, SUB, t("The history is kept in memory since Rigvane started, for up to 24 hours. Nothing is written to disk.", "Το ιστορικό κρατιέται στη μνήμη από τότε που ξεκίνησε το Rigvane, έως 24 ώρες. Τίποτα δεν γράφεται στον δίσκο."));
}

fn page_sound(ui: &mut Ui, s: &mut Settings, live: &Live, action: &mut Action) {
    // the level meters move
    ui.ctx().request_repaint_after(std::time::Duration::from_millis(80));
    match live.audio.filter(|v| v.ready) {
        None => note(ui, ic::INFO, SUB, t("Reading the sound settings…", "Διαβάζονται οι ρυθμίσεις ήχου…")),
        Some(v) => {
            if let Some(cmd) = mixer_list(ui, v, 200.0) {
                *action = Action::Audio(cmd);
            }
            if !v.no_device {
                ui.add_space(10.0);
                ui.label(RichText::new(t("Changes apply at once and Windows keeps them.", "Οι αλλαγές ισχύουν αμέσως και τις κρατούν τα Windows.")).font(regular(11.5)).color(SUB));
            }
        }
    }

    group(ui, t("Tray and docks", "Tray και docks"));
    row(ui, t("Volume icon in the tray", "Εικονίδιο έντασης στο tray"), Some(t("A speaker next to Rigvane's icon. A click on it opens this mixer in a small panel.", "Ένα ηχείο δίπλα στο εικονίδιο του Rigvane. Ένα κλικ πάνω του ανοίγει αυτόν τον μίκτη σε ένα μικρό πάνελ.")), |ui| {
        toggle(ui, &mut s.tray_volume);
    });
    row(ui, t("Shortcut for a dock", "Συντόμευση για dock"), Some(t("Drag it onto a dock, the desktop or a folder. A click on it opens the mixer.", "Σύρε την σε ένα dock, στην επιφάνεια εργασίας ή σε έναν φάκελο. Ένα κλικ πάνω της ανοίγει τον μίκτη.")), |ui| {
        if ui.button(t("Save to desktop", "Αποθήκευση στην επιφάνεια εργασίας")).clicked() {
            *action = Action::SaveShortcutToDesktop;
        }
        if shortcut_tile(ui).drag_started() {
            *action = Action::DragShortcut;
        }
    });
}

/// What is typed on the Send to PC page.
#[derive(Clone, Default)]
struct ShareForm {
    entering: bool,
    code: String,
    address: String,
    picked: Option<std::net::SocketAddr>,
    looked: Option<f64>,
    /// It was trying to connect.
    busy: bool,
    /// The PC that may be forgotten.
    forget: Option<String>,
}

fn page_share(ui: &mut Ui, s: &mut Settings, v: &crate::share_app::View, action: &mut Action) {
    let was_on = s.share.on;
    row(
        ui,
        t("Send to my other PC", "Αποστολή στο άλλο μου PC"),
        Some(t("Copy text or a picture, or select files, press the shortcut, and paste on the other PC. Files also go from the right-click menu. Nothing is sent by itself.", "Αντίγραψε κείμενο ή εικόνα, ή επίλεξε αρχεία, πάτα τη συντόμευση και κάνε επικόλληση στο άλλο PC. Τα αρχεία στέλνονται και από το δεξί κλικ. Τίποτα δεν στέλνεται από μόνο του.")),
        |ui| {
            toggle(ui, &mut s.share.on);
        },
    );
    if !was_on || v.snap.pcs.is_empty() {
        note(
            ui,
            ic::INFO,
            ACCENT,
            t("Both PCs need Rigvane, with this switched on, on the same network. The first time, Windows Firewall asks about Rigvane: allow it on private networks.", "Και τα δύο PC χρειάζονται το Rigvane, με αυτό ενεργό, στο ίδιο δίκτυο. Την πρώτη φορά το τείχος προστασίας των Windows ρωτά για το Rigvane: επίτρεψέ το στα ιδιωτικά δίκτυα."),
        );
    }
    if !was_on {
        return;
    }
    // codes, transfers and the connection change by themselves
    ui.ctx().request_repaint_after(std::time::Duration::from_millis(250));
    if let Some(e) = &v.error {
        note(ui, ic::WARNING, BAD, &format!("{} {e}", t("It could not start. Another program may be using the port below.", "Δεν μπόρεσε να ξεκινήσει. Ίσως ένα άλλο πρόγραμμα χρησιμοποιεί την παρακάτω θύρα.")));
    }
    let linked = v.snap.pcs.iter().any(|p| p.linked);
    if v.public && !linked {
        note(
            ui,
            ic::WARNING,
            WARN,
            t("Windows has this network as public, so its firewall may block Rigvane. If it is your own network, set it to private in Windows: Settings → Network & internet → your connection. Then allow Rigvane on private networks.", "Τα Windows έχουν αυτό το δίκτυο ως δημόσιο, οπότε το τείχος προστασίας ίσως μπλοκάρει το Rigvane. Αν είναι δικό σου δίκτυο, κάνε το ιδιωτικό στα Windows: Ρυθμίσεις → Δίκτυο και Internet → η σύνδεσή σου. Μετά επίτρεψε το Rigvane στα ιδιωτικά δίκτυα."),
        );
    }
    let id = egui::Id::NULL.with("rigvane-share-form");
    let mut form = ui.ctx().data_mut(|d| d.get_temp::<ShareForm>(id)).unwrap_or_default();
    // (nothing of it works before it has started)
    if v.error.is_none() {
        if !v.snap.pcs.is_empty() {
            share_peers(ui, &v.snap.pcs, linked, &mut form, action);
        }
        share_transfers(ui, &v.snap.pcs, action);
        if v.snap.pcs.len() < crate::share::MOST_PCS {
            share_pairing(ui, s, v, &mut form, action);
        }
    }
    ui.ctx().data_mut(|d| d.insert_temp(id, form));

    group(ui, t("Settings", "Ρυθμίσεις"));
    row(ui, t("Shortcut", "Συντόμευση"), Some(t("Sends the files selected in Explorer, or else what you copied last.", "Στέλνει τα επιλεγμένα αρχεία της Εξερεύνησης, αλλιώς ό,τι αντέγραψες τελευταίο.")), |ui| {
        // (from the right)
        let k = &mut s.share.shortcut;
        egui::ComboBox::from_id_salt("share-key").width(58.0).selected_text(k.key.to_string()).show_ui(ui, |ui| {
            for c in crate::share::Shortcut::KEYS.chars() {
                ui.selectable_value(&mut k.key, c, c.to_string());
            }
        });
        ui.spacing_mut().button_padding.x = 9.0;
        for (name, on) in [("Shift", &mut k.shift), ("Alt", &mut k.alt), ("Win", &mut k.win), ("Ctrl", &mut k.ctrl)] {
            if ui.add(egui::Button::new(RichText::new(name).font(semibold(12.0))).selected(*on)).clicked() {
                *on = !*on;
            }
        }
    });
    if !s.share.shortcut.allowed() {
        note(ui, ic::WARNING, WARN, t("Choose two or more of Ctrl, Win, Alt and Shift. Ctrl+Alt needs Win too: on many keyboards it types letters.", "Διάλεξε δύο ή περισσότερα από τα Ctrl, Win, Alt και Shift. Το Ctrl+Alt χρειάζεται και Win: σε πολλά πληκτρολόγια γράφει γράμματα."));
    } else if v.taken {
        note(ui, ic::WARNING, WARN, t("Another program uses this shortcut. Choose a different one.", "Ένα άλλο πρόγραμμα χρησιμοποιεί αυτή τη συντόμευση. Διάλεξε διαφορετική."));
    }
    if v.snap.pcs.len() > 1 {
        let ask = t("Ask each time", "Ερώτηση κάθε φορά");
        row(ui, t("The shortcut sends to", "Η συντόμευση στέλνει στο"), None, |ui| {
            let to = &mut s.share.shortcut_to;
            let now = v.snap.pcs.iter().find(|p| p.id == *to).map_or(ask.to_string(), |p| short(&p.name, 24));
            egui::ComboBox::from_id_salt("share-to").width(180.0).selected_text(now).show_ui(ui, |ui| {
                ui.selectable_value(to, String::new(), ask);
                for p in &v.snap.pcs {
                    ui.selectable_value(to, p.id.clone(), &p.name);
                }
            });
        });
    }
    row(ui, t("In Explorer's right-click menu", "Στο μενού δεξιού κλικ της Εξερεύνησης"), Some(t("For files and folders. Windows 11 has it under “Show more options”; Shift and a right click open that at once.", "Για αρχεία και φακέλους. Στα Windows 11 είναι στο «Εμφάνιση περισσότερων επιλογών»· το Shift με δεξί κλικ το ανοίγει αμέσως.")), |ui| {
        toggle(ui, &mut s.share.menu);
    });
    let folder = s.share.folder().display().to_string();
    row(ui, t("Received files", "Αρχεία που λαμβάνονται"), Some(&folder), |ui| {
        if ui.button(t("Change…", "Αλλαγή…")).clicked() {
            *action = Action::Share(Cmd::PickFolder);
        }
        if icon_button(ui, ic::FOLDER, t("Open", "Άνοιγμα"), false).clicked() {
            *action = Action::Share(Cmd::OpenFolder);
        }
    });
    row(ui, t("Full speed in games too", "Πλήρης ταχύτητα και στα παιχνίδια"), Some(t("Otherwise files go at 20 MB/s at most while a full-screen program is open, so that an online game keeps its ping.", "Αλλιώς τα αρχεία πηγαίνουν με έως 20 MB/s όσο είναι ανοιχτό πρόγραμμα πλήρους οθόνης, για να κρατά το online παιχνίδι το ping του.")), |ui| {
        toggle(ui, &mut s.share.full_speed);
    });
    row(ui, t("Network port", "Θύρα δικτύου"), Some(t("Use the same one on all your PCs.", "Βάλε την ίδια σε όλα τα PC σου.")), |ui| {
        ui.add(egui::DragValue::new(&mut s.share.port).range(1024..=65535).speed(0.0).update_while_editing(false));
    });
    note(ui, ic::INFO, SUB, t("What you send goes encrypted, straight from PC to PC, with no server in between.", "Ό,τι στέλνεις πάει κρυπτογραφημένο, απευθείας από PC σε PC, χωρίς διακομιστή ενδιάμεσα."));
}

/// The paired PCs.
fn share_peers(ui: &mut Ui, pcs: &[crate::share::PcView], linked: bool, form: &mut ShareForm, action: &mut Action) {
    group(ui, t("Your other PCs", "Τα άλλα σου PC"));
    for pc in pcs {
        row(ui, &short(&pc.name, 18), None, |ui| {
            if form.forget.as_ref() == Some(&pc.id) {
                if ui.button(t("Keep", "Διατήρηση")).clicked() {
                    form.forget = None;
                }
                if icon_button_sized(ui, ic::DELETE, t("Yes, forget it", "Ναι, να ξεχαστεί"), false, None, BAD).clicked() {
                    form.forget = None;
                    *action = Action::Share(Cmd::Forget(pc.id.clone()));
                }
            } else {
                if ui.button(t("Forget", "Να ξεχαστεί")).clicked() {
                    form.forget = Some(pc.id.clone());
                }
                if pc.linked {
                    pill(ui, t("Connected", "Συνδεδεμένο"), GOOD);
                } else {
                    pill(ui, t("Not found", "Δεν βρέθηκε"), WARN);
                }
            }
        });
    }
    // (with several, one of them is often off)
    if !linked {
        note(
            ui,
            ic::INFO,
            SUB,
            t("Rigvane keeps looking for it. If it is on, with Rigvane running, Windows Firewall may be blocking Rigvane: allow it in Windows Security → Firewall & network protection → Allow an app through firewall. One of the two PCs is enough.", "Το Rigvane συνεχίζει να το ψάχνει. Αν είναι ανοιχτό, με το Rigvane να τρέχει, ίσως το τείχος προστασίας μπλοκάρει το Rigvane: επίτρεψέ το στην Ασφάλεια των Windows → Τείχος προστασίας και προστασία δικτύου → Να επιτρέπεται μια εφαρμογή μέσω του τείχους προστασίας. Αρκεί το ένα από τα δύο PC."),
        );
    }
}

/// Pair a PC: show a code here, or type the other PC's.
fn share_pairing(ui: &mut Ui, s: &Settings, v: &crate::share_app::View, form: &mut ShareForm, action: &mut Action) {
    use crate::share::{clean_code, read_address, PairError, Pairing};
    let snap = &v.snap;
    let busy = snap.pairing == Pairing::Busy;
    if std::mem::replace(&mut form.busy, busy) && snap.pairing == Pairing::Idle {
        // it worked
        (form.entering, form.picked) = (false, None);
        form.code.clear();
        form.address.clear();
    }
    group(ui, if snap.pcs.is_empty() { t("Connect your other PC", "Σύνδεσε το άλλο σου PC") } else { t("Connect another PC", "Σύνδεσε και άλλο PC") });
    row(ui, t("1. On one PC: show a code", "1. Στο ένα PC: εμφάνισε κωδικό"), Some(t("It works once, for two minutes.", "Ισχύει για μία φορά και για δύο λεπτά.")), |ui| match snap.code {
        Some(_) => {
            if ui.button(t("Hide", "Απόκρυψη")).clicked() {
                *action = Action::Share(Cmd::HideCode);
            }
        }
        None => {
            if icon_button(ui, ic::SEND, t("Show a code", "Εμφάνιση κωδικού"), !form.entering && snap.pcs.is_empty()).clicked() {
                form.entering = false;
                *action = Action::Share(Cmd::ShowCode);
            }
        }
    });
    if let Some((code, left)) = &snap.code {
        card_frame().show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.vertical_centered(|ui| {
                ui.label(RichText::new(code).font(semibold(34.0)).color(ACCENT));
                let left = left.as_secs();
                ui.label(RichText::new(format!("{}:{:02}", left / 60, left % 60)).font(regular(12.0)).color(SUB));
                let at: Vec<String> = snap.addresses.iter().map(|a| a.to_string()).collect();
                if !at.is_empty() {
                    ui.label(RichText::new(format!("{} {}", t("Address of this PC:", "Διεύθυνση αυτού του PC:"), at.join(", "))).font(regular(12.0)).color(SUB));
                }
            });
        });
        ui.add_space(2.0);
    } else if snap.pairing == Pairing::Failed(PairError::WrongCode) && !form.entering {
        note(ui, ic::WARNING, WARN, t("A wrong code was typed five times, so this code no longer works. Show a new one.", "Πληκτρολογήθηκε λάθος κωδικός πέντε φορές, οπότε αυτός ο κωδικός δεν ισχύει πια. Εμφάνισε νέο."));
    }

    row(ui, t("2. On the other PC: enter it", "2. Στο άλλο PC: γράψε τον"), None, |ui| {
        let text = if form.entering { t("Close", "Κλείσιμο") } else { t("Enter a code", "Εισαγωγή κωδικού") };
        if icon_button(ui, ic::KEYBOARD, text, false).clicked() {
            form.entering = !form.entering;
            if form.entering && snap.code.is_some() {
                *action = Action::Share(Cmd::HideCode);
            }
        }
    });
    if !form.entering {
        return;
    }
    let now = ui.input(|i| i.time);
    if matches!(action, Action::None) && !busy && form.looked.is_none_or(|t| now - t > 3.0) {
        form.looked = Some(now);
        *action = Action::Share(Cmd::Look);
    }
    card_frame().show(ui, |ui| {
        ui.set_width(ui.available_width());
        if snap.found.is_empty() {
            ui.label(RichText::new(t("Looking for a PC that shows a code…", "Αναζήτηση PC που εμφανίζει κωδικό…")).font(regular(12.5)).color(SUB));
        } else {
            if form.picked.is_none() && form.address.trim().is_empty() {
                form.picked = snap.found.first().map(|f| f.addr);
            }
            ui.horizontal_wrapped(|ui| {
                for f in &snap.found {
                    let on = form.picked == Some(f.addr);
                    if ui.add(egui::Button::new(RichText::new(&f.name).font(semibold(13.0))).selected(on)).on_hover_text(f.addr.ip().to_string()).clicked() {
                        form.picked = Some(f.addr);
                        form.address.clear();
                    }
                }
            });
        }
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            ui.label(RichText::new(t("Not in the list? Its address:", "Δεν είναι στη λίστα; Η διεύθυνσή του:")).font(regular(12.5)).color(SUB));
            if ui.add(egui::TextEdit::singleline(&mut form.address).hint_text("192.168.1.20").desired_width(150.0)).changed() {
                form.picked = None;
            }
        });
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            ui.label(RichText::new(t("Code", "Κωδικός")).font(semibold(13.0)).color(TEXT));
            let code = ui.add(egui::TextEdit::singleline(&mut form.code).hint_text("XXXX-XXXX").font(semibold(16.0)).desired_width(130.0).char_limit(16));
            let to = form.picked.or_else(|| read_address(&form.address, s.share.port));
            let ready = !busy && clean_code(&form.code).is_some();
            let enter = code.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            let click = ui.add_enabled_ui(ready && to.is_some(), |ui| icon_button(ui, ic::SEND, t("Connect", "Σύνδεση"), true).clicked()).inner;
            if let Some(to) = to.filter(|_| ready && (click || enter)) {
                *action = Action::Share(Cmd::Pair(to, form.code.clone()));
            }
            if busy {
                ui.spinner();
            }
        });
    });
    ui.add_space(2.0);
    let problem = match &snap.pairing {
        Pairing::Idle | Pairing::Busy => return,
        Pairing::Unreachable => t("That PC does not answer. Windows Firewall may be blocking Rigvane there. Allow it, or do it the other way round: show the code on this PC and type it there.", "Αυτό το PC δεν απαντά. Ίσως το τείχος προστασίας μπλοκάρει εκεί το Rigvane. Επίτρεψέ το, ή κάνε το ανάποδα: εμφάνισε τον κωδικό σε αυτό το PC και γράψε τον εκεί."),
        Pairing::Failed(PairError::WrongCode) => t("The code is not right.", "Ο κωδικός δεν είναι σωστός."),
        Pairing::Failed(PairError::NoCode) => t("That PC shows no code now. Show a new one there.", "Αυτό το PC δεν εμφανίζει κωδικό τώρα. Εμφάνισε νέο εκεί."),
        Pairing::Failed(PairError::Version) => t("The two PCs have different versions of Rigvane. Update both.", "Τα δύο PC έχουν διαφορετικές εκδόσεις του Rigvane. Ενημέρωσε και τα δύο."),
        Pairing::Failed(PairError::Lost) => t("The connection was lost. Try again.", "Η σύνδεση χάθηκε. Δοκίμασε ξανά."),
    };
    note(ui, ic::WARNING, WARN, problem);
}

/// Files on their way, in line, and interrupted.
fn share_transfers(ui: &mut Ui, pcs: &[crate::share::PcView], action: &mut Action) {
    use crate::share_app::{label, percent, progress, stop_reason};
    let waiting: usize = pcs.iter().map(|p| p.waiting + p.preparing).sum();
    if waiting == 0 && pcs.iter().all(|p| p.sending.is_none() && p.receiving.is_none() && p.interrupted.is_empty()) {
        return;
    }
    group(ui, t("Files", "Αρχεία"));
    let moving = pcs.iter().flat_map(|p| [(p, &p.sending, t("To {pc}", "Προς {pc}")), (p, &p.receiving, t("From {pc}", "Από {pc}"))]);
    for (pc, tr, what) in moving.filter_map(|(pc, x, what)| Some((pc, x.as_ref()?, what.replace("{pc}", &short(&pc.name, 16))))) {
        card_frame().show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.label(RichText::new(what).font(regular(12.5)).color(SUB));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui.button(t("Cancel", "Ακύρωση")).clicked() {
                        *action = Action::Share(Cmd::Cancel(pc.id.clone(), tr.id.clone()));
                    }
                    ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                        ui.add(egui::Label::new(RichText::new(label(&tr.first, tr.more)).font(semibold(13.5)).color(TEXT)).truncate());
                    });
                });
            });
            ui.add(egui::ProgressBar::new(percent(tr)).desired_height(6.0).fill(ACCENT));
            ui.label(RichText::new(progress(tr, pc.linked)).font(regular(12.0)).color(SUB));
        });
        ui.add_space(2.0);
    }
    if waiting > 0 {
        ui.label(RichText::new(format!("{} {waiting}", t("Waiting in line:", "Σε αναμονή:"))).font(regular(12.5)).color(SUB));
    }
    for (pc, x) in pcs.iter().flat_map(|p| p.interrupted.iter().map(move |x| (p, x))) {
        let why = x.why.as_ref().map(stop_reason).unwrap_or_else(|| t("Interrupted when Rigvane closed.", "Διακόπηκε όταν έκλεισε το Rigvane.").into());
        let why = if pcs.len() > 1 { format!("{}: {why}", t("To {pc}", "Προς {pc}").replace("{pc}", &short(&pc.name, 16))) } else { why };
        row(ui, &label(&short(&x.first, 20), x.more), Some(&why), |ui| {
            if ui.button(t("Remove", "Αφαίρεση")).clicked() {
                *action = Action::Share(Cmd::Cancel(pc.id.clone(), x.id.clone()));
            }
            if icon_button(ui, ic::PLAY, t("Continue", "Συνέχεια"), true).clicked() {
                *action = Action::Share(Cmd::Resume(pc.id.clone(), x.id.clone()));
            }
        });
    }
}

/// The "Rigvane volume" shortcut as a tile to drag out of the window.
fn shortcut_tile(ui: &mut Ui) -> Response {
    let id = egui::Id::NULL.with("rigvane-volume-icon");
    let tex = ui.ctx().data_mut(|d| d.get_temp::<egui::TextureHandle>(id));
    let tex = tex.unwrap_or_else(|| {
        let img = egui::ColorImage::from_rgba_unmultiplied([64, 64], &crate::tray_mixer::volume_rgba(64));
        let t = ui.ctx().load_texture("rigvane-volume-icon", img, egui::TextureOptions::LINEAR);
        ui.ctx().data_mut(|d| d.insert_temp(id, t.clone()));
        t
    });
    let text = t("Rigvane volume", "Ένταση Rigvane");
    let galley = ui.painter().layout_no_wrap(text.to_string(), semibold(12.5), TEXT);
    let size = vec2(10.0 + 22.0 + 8.0 + galley.size().x + 12.0, 32.0);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::drag());
    let hot = resp.hovered() || resp.dragged();
    let p = ui.painter();
    p.rect(rect, CornerRadius::same(6), if hot { CARD_HI } else { CARD }, Stroke::new(1.0, if hot { ACCENT_DIM } else { BORDER }), egui::StrokeKind::Inside);
    let icon = Rect::from_center_size(pos2(rect.left() + 10.0 + 11.0, rect.center().y), vec2(22.0, 22.0));
    p.image(tex.id(), icon, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
    p.galley(pos2(icon.right() + 8.0, rect.center().y - galley.size().y / 2.0), galley, TEXT);
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::Grab);
    }
    resp
}

/// The output device and the programs, as rows. What the user changed, if anything.
fn mixer_list(ui: &mut Ui, v: &crate::audio::View, name_w: f32) -> Option<crate::audio::Cmd> {
    use crate::audio::{Cmd, SYSTEM};
    let mut out = None;
    if v.no_device {
        note(ui, ic::WARNING, WARN, t("No sound output device was found.", "Δεν βρέθηκε συσκευή εξόδου ήχου."));
        return None;
    }
    group(ui, t("Output device", "Συσκευή εξόδου"));
    let device = if v.device.is_empty() { t("Speakers", "Ηχεία") } else { v.device.as_str() };
    let (vol, mute) = mixer_row(ui, "vp-mix-master", device, v.master, v.master_muted, v.master_peak, name_w);
    if let Some(x) = vol {
        out = Some(Cmd::Master(x));
    }
    if mute {
        out = Some(Cmd::MasterMute(!v.master_muted));
    }
    group(ui, t("Programs", "Προγράμματα"));
    if v.programs.is_empty() {
        note(ui, ic::INFO, SUB, t("No program is using the speakers right now.", "Κανένα πρόγραμμα δεν χρησιμοποιεί τα ηχεία αυτή τη στιγμή."));
    }
    for p in &v.programs {
        let name = if p.key == SYSTEM { t("System sounds", "Ήχοι συστήματος") } else { p.name.as_str() };
        let (vol, mute) = mixer_row(ui, &p.key, name, p.volume, p.muted, p.peak, name_w);
        if let Some(x) = vol {
            out = Some(Cmd::Volume(p.key.clone(), x));
        }
        if mute {
            out = Some(Cmd::Mute(p.key.clone(), !p.muted));
        }
    }
    out
}

/// What the user did in the tray mixer panel.
pub enum PanelAction {
    None,
    Audio(crate::audio::Cmd),
    OpenSettings,
}

/// The small mixer panel the tray's speaker and the dock shortcut open.
/// Also gives the height its content needs, so the window can fit it.
pub fn mixer_panel(ui: &mut Ui, view: Option<&crate::audio::View>) -> (PanelAction, f32) {
    let mut out = PanelAction::None;
    let mut want = 0.0;
    ui.ctx().request_repaint_after(std::time::Duration::from_millis(80));
    let full = ui.max_rect();
    ui.painter().rect(full, CornerRadius::ZERO, BG, Stroke::new(1.0, BORDER), egui::StrokeKind::Inside);
    Frame::new().inner_margin(Margin::symmetric(12, 10)).show(ui, |ui| {
        ui.set_width(full.width() - 24.0);
        ui.horizontal(|ui| {
            ui.label(RichText::new(t("Volume mixer", "Μίκτης έντασης")).font(semibold(14.0)).color(TEXT));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let label = if has_icons() { RichText::new(ic::SETTINGS).font(icon_font(14.0)).color(SUB) } else { RichText::new("…").color(SUB) };
                if ui.add(egui::Button::new(label).frame(false)).on_hover_text(t("Settings", "Ρυθμίσεις")).clicked() {
                    out = PanelAction::OpenSettings;
                }
            });
        });
        match view.filter(|v| v.ready) {
            None => {
                note(ui, ic::INFO, SUB, t("Reading the sound settings…", "Διαβάζονται οι ρυθμίσεις ήχου…"));
                want = ui.min_rect().bottom() - full.top();
            }
            Some(v) => {
                let head = ui.min_rect().bottom() - full.top();
                let list = egui::ScrollArea::vertical().auto_shrink([false, true]).show(ui, |ui| {
                    if let Some(cmd) = mixer_list(ui, v, 130.0) {
                        out = PanelAction::Audio(cmd);
                    }
                });
                want = head + ui.spacing().item_spacing.y + list.content_size.y;
            }
        }
    });
    // the frame's bottom margin and the border
    (out, want + 10.0 + 2.0)
}

/// A name, a mute button and a volume slider with the level under it.
/// Returns a new volume (0 to 1) when the slider moved, and whether mute was clicked.
fn mixer_row(ui: &mut Ui, id: &str, name: &str, volume: f32, muted: bool, peak: f32, name_w: f32) -> (Option<f32>, bool) {
    let mut out = (None, false);
    ui.push_id(id, |ui| {
        card_frame().show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.allocate_ui_with_layout(vec2(name_w, 30.0), Layout::left_to_right(Align::Center), |ui| {
                    ui.set_min_width(name_w);
                    ui.add(egui::Label::new(RichText::new(name).font(semibold(13.0)).color(if muted { SUB } else { TEXT })).truncate())
                        .on_hover_text(name);
                });
                let (glyph, color) = if muted { (ic::MUTE, BAD) } else { (ic::VOLUME, TEXT) };
                let label = if has_icons() { RichText::new(glyph).font(icon_font(15.0)).color(color) } else { RichText::new(if muted { "×" } else { "♪" }).color(color) };
                let tip = if muted { t("Unmute", "Κατάργηση σίγασης") } else { t("Mute", "Σίγαση") };
                if ui.add(egui::Button::new(label).min_size(vec2(36.0, 30.0))).on_hover_text(tip).clicked() {
                    out.1 = true;
                }
                let width = (ui.available_width() - 70.0).max(120.0);
                ui.spacing_mut().slider_width = width;
                let mut pct = volume * 100.0;
                let r = ui.add(egui::Slider::new(&mut pct, 0.0..=100.0).step_by(1.0).trailing_fill(true).custom_formatter(|x, _| format!("{x:.0}%")));
                // the slider snaps what Windows reports (0.2500001) to a whole
                // percent and calls that a change: only a real move is one
                if r.changed() && (pct - volume * 100.0).abs() >= 0.5 {
                    out.0 = Some(pct / 100.0);
                }
                // the level, as a thin bar under the slider
                let track = Rect::from_min_size(pos2(r.rect.left(), r.rect.bottom() + 3.0), vec2(width, 3.0));
                let p = ui.painter();
                p.rect_filled(track, CornerRadius::same(2), Color32::from_rgb(38, 42, 51));
                let fill = track.width() * peak.clamp(0.0, 1.0);
                if fill > 0.5 {
                    let lit = Rect::from_min_size(track.min, vec2(fill, track.height()));
                    p.rect_filled(lit, CornerRadius::same(2), if muted { SUB } else { GOOD });
                }
            });
        });
    });
    ui.add_space(2.0);
    out
}

fn page_shortcuts(ui: &mut Ui, s: &mut Settings, live: &Live) {
    group(ui, t("Shortcuts", "Συντομεύσεις"));
    card_frame().show(ui, |ui| {
        ui.set_width(ui.available_width());
        let line = |ui: &mut Ui, keys: &[&str], what: &str| {
            ui.horizontal(|ui| {
                ui.set_min_height(34.0);
                ui.allocate_ui_with_layout(vec2(230.0, 30.0), Layout::left_to_right(Align::Center), |ui| {
                    ui.set_width(230.0);
                    ui.spacing_mut().item_spacing.x = 5.0;
                    for (i, k) in keys.iter().enumerate() {
                        if i > 0 {
                            ui.label(RichText::new("+").color(SUB));
                        }
                        keycap(ui, k);
                    }
                });
                ui.label(RichText::new(what).font(regular(13.0)).color(TEXT));
            });
        };
        line(ui, &["Ctrl", "Alt", "N"], t("Show / hide widget", "Εμφάνιση / απόκρυψη widget"));
        line(ui, &["Ctrl", "Alt", "M"], t("Open / close settings", "Άνοιγμα / κλείσιμο ρυθμίσεων"));
        if s.share.on {
            let keys = s.share.shortcut.parts();
            line(ui, &keys.iter().map(|k| k.as_str()).collect::<Vec<_>>(), t("Send to your other PC what you selected or copied", "Αποστολή όσων επέλεξες ή αντέγραψες στο άλλο σου PC"));
        }
        line(ui, &[t("Tray click", "Κλικ στο tray")], t("Settings", "Ρυθμίσεις"));
        line(ui, &[t("Tray middle click", "Μεσαίο κλικ στο tray")], t("Show / hide widget", "Εμφάνιση / απόκρυψη widget"));
        line(ui, &[t("Tray right click", "Δεξί κλικ στο tray")], t("Menu: Task Manager, update, quit", "Μενού: Task Manager, ενημέρωση, έξοδος"));
        line(ui, &[t("Widget right click", "Δεξί κλικ στο widget")], t("Settings", "Ρυθμίσεις"));
    });

    group(ui, t("Task Manager", "Διαχείριση εργασιών"));
    row(ui, t("Button on the widget", "Κουμπί στο widget"), Some(t("Clicking the icon opens Task Manager.", "Κλικ στο εικονίδιο ανοίγει τον Task Manager.")), |ui| {
        segmented(
            ui,
            &mut s.taskmgr_button,
            &[(TaskMgrButton::Off, t("Hidden", "Κρυφό")), (TaskMgrButton::Always, t("Always", "Πάντα"))],
        );
    });

    group(ui, t("Startup", "Εκκίνηση"));
    row(ui, t("Start with Windows", "Εκκίνηση μαζί με τα Windows"), Some(t("Opens automatically when you sign in.", "Ανοίγει αυτόματα όταν συνδέεσαι.")), |ui| {
        toggle(ui, &mut s.autostart);
    });
    if let Some(e) = live.autostart_error {
        note(ui, ic::WARNING, BAD, &format!("{}: {e}", t("Autostart failed", "Αποτυχία autostart")));
    }
}

fn page_updates(ui: &mut Ui, s: &mut Settings, live: &Live, action: &mut Action) {
    card_frame().show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            app_logo(ui, 48.0);
            ui.add_space(6.0);
            ui.vertical(|ui| {
                ui.label(RichText::new(format!("Rigvane {}", update::VERSION)).font(semibold(18.0)).color(TEXT));
                let (msg, col) = match live.update {
                    update::Status::Idle => (t("Not checked yet", "Δεν έχει γίνει έλεγχος").to_string(), SUB),
                    update::Status::Checking => (t("Checking…", "Έλεγχος…").to_string(), SUB),
                    update::Status::UpToDate => (t("You have the latest version", "Έχεις την τελευταία έκδοση").to_string(), GOOD),
                    update::Status::Available { version, .. } => (format!("{} {version}", t("Available:", "Διαθέσιμη η έκδοση")), ACCENT),
                    update::Status::Downloading => (t("Downloading and installing…", "Λήψη και εγκατάσταση…").to_string(), ACCENT),
                    update::Status::Error(e) => (e.clone(), WARN),
                };
                pill(ui, &msg, col);
            });
        });
        ui.add_space(10.0);
        ui.horizontal(|ui| {
            if let update::Status::Available { asset_api: Some(_), version, .. } = live.update {
                if update::this_manager().is_none() && icon_button(ui, ic::DOWNLOAD, &format!("{} {version}", t("Install", "Εγκατάσταση")), true).clicked() {
                    *action = Action::InstallUpdate;
                }
            }
            if icon_button(ui, ic::REFRESH, t("Check now", "Έλεγχος τώρα"), false).clicked() {
                *action = Action::CheckUpdate;
            }
            if icon_button(ui, ic::OPEN, "Releases", false).clicked() {
                let url = match live.update {
                    update::Status::Available { page, .. } if !page.is_empty() => page.clone(),
                    _ => format!("https://github.com/{}/releases", update::REPO),
                };
                *action = Action::OpenUrl(url);
            }
        });
    });
    if let (Some(m), update::Status::Available { .. }) = (update::this_manager(), &live.update) {
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            note(ui, ic::INFO, ACCENT, &format!("{} {}", t("Installed with a package manager. Update it with:", "Εγκαταστάθηκε με διαχειριστή πακέτων. Ενημέρωσέ το με:"), m.command()));
            if ui.button(t("Copy", "Αντιγραφή")).clicked() {
                ui.ctx().copy_text(m.command().to_string());
            }
        });
    }
    ui.add_space(4.0);
    row(ui, t("Automatic check", "Αυτόματος έλεγχος"), Some(t("At startup and every 6 hours.", "Κατά την εκκίνηση και κάθε 6 ώρες.")), |ui| {
        toggle(ui, &mut s.check_updates);
    });
}

// ------------------------------------------------------------------ entry point

pub fn settings_ui(ui: &mut Ui, s: &mut Settings, live: &Live, page: &mut Page) -> Action {
    let mut action = Action::None;
    apply_style(ui);

    egui::Panel::left("np-nav")
        .exact_size(224.0)
        .resizable(false)
        .show_separator_line(false)
        .frame(Frame::new().fill(SIDEBAR).inner_margin(Margin { left: 14, right: 14, top: 18, bottom: 14 }))
        .show(ui, |ui| sidebar(ui, page, &mut action));

    egui::CentralPanel::default().frame(Frame::new().fill(BG)).show(ui, |ui| {
        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .id_salt(("page", *page as u8))
            .show(ui, |ui| {
                Frame::new()
                    .inner_margin(Margin { left: 32, right: 32, top: 26, bottom: 30 })
                    .show(ui, |ui| {
                        let w = ui.available_width().min(760.0);
                        ui.set_max_width(w);
                        ui.set_width(w);
                        page_header(ui, *page);
                        match *page {
                            Page::Appearance => page_appearance(ui, s, live),
                            Page::Position => page_position(ui, s),
                            Page::Metrics => page_metrics(ui, s, live, &mut action),
                            Page::Network => page_network(ui, s, live, &mut action),
                            Page::Servers => page_servers(ui, s, live, &mut action),
                            Page::Alerts => page_alerts(ui, s, live, &mut action),
                            Page::History => page_history(ui, s, live),
                            Page::Sound => page_sound(ui, s, live, &mut action),
                            Page::Share => page_share(ui, s, live.share, &mut action),
                            Page::Shortcuts => page_shortcuts(ui, s, live),
                            Page::Updates => page_updates(ui, s, live, &mut action),
                        }
                    });
            });
    });

    action
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One frame of a mixer row: the volume it would set, if any.
    fn row_frame(volume: f32) -> Option<f32> {
        let ctx = egui::Context::default();
        let mut out = None;
        let mut frame = ctx.run_ui(egui::RawInput::default(), |ui| {
            out = mixer_row(ui, "row", "Game", volume, false, 0.0, 100.0).0;
        });
        frame.textures_delta.clear();
        out
    }

    #[test]
    fn a_volume_nobody_touched_is_not_sent_back() {
        // what Windows hands back is rarely a whole percent
        for v in [0.25, 0.2500001, 0.149999, 0.58, 0.0, 1.0, 0.123] {
            assert_eq!(row_frame(v), None, "volume {v}");
        }
    }

    /// The texts of what was drawn, each with its place.
    fn texts_of(shape: &egui::Shape, clip: Rect, out: &mut Vec<(String, Rect)>) {
        match shape {
            egui::Shape::Vec(v) => v.iter().for_each(|s| texts_of(s, clip, out)),
            egui::Shape::Text(t) => {
                let at = t.galley.rect.translate(t.pos.to_vec2());
                if at.intersects(clip) && !t.galley.text().trim().is_empty() {
                    out.push((t.galley.text().into(), at));
                }
            }
            _ => {}
        }
    }

    /// What is wrong with a page in the smallest settings window.
    fn problems(size: egui::Vec2, mut draw: impl FnMut(&mut Ui)) -> Vec<String> {
        let ctx = egui::Context::default();
        crate::install_fonts(&ctx);
        let mut texts = Vec::new();
        for _ in 0..3 {
            let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), size)), ..Default::default() };
            let mut out = ctx.run_ui(input, |ui| {
                apply_style(ui);
                draw(ui);
            });
            out.textures_delta.clear();
            texts.clear();
            out.shapes.iter().for_each(|s| texts_of(&s.shape, s.clip_rect, &mut texts));
        }
        assert!(texts.len() > 3);
        let mut bad = Vec::new();
        for (i, (a, ra)) in texts.iter().enumerate() {
            if ra.left() < 0.0 || ra.right() > size.x || ra.bottom() > size.y {
                bad.push(format!("outside: {a:?} {ra:?}"));
            }
            for (b, rb) in &texts[i + 1..] {
                let both = ra.intersect(*rb);
                if both.width() > 1.0 && both.height() > 4.0 {
                    bad.push(format!("over each other: {a:?} and {b:?}"));
                }
            }
        }
        bad
    }

    fn share_views() -> Vec<(&'static str, bool, crate::share_app::View)> {
        use crate::share::{PairError, Pairing, PcView, SendError, Snapshot, Stop, Transfer, Why};
        use crate::share_app::View;
        let long = format!("{}.mkv", "A very long name of a film ".repeat(8));
        let none = Snapshot::default();
        let tr = Transfer { id: "1".into(), first: long.clone(), more: 12, done: 13_314_398_618, bytes: 53_794_465_382, speed: 1.1e8, checking: false };
        let code = Snapshot { code: Some(("ABCD-2345".into(), std::time::Duration::from_secs(99))), addresses: vec![[192, 168, 100, 120].into(), [10, 0, 0, 5].into()], ..none.clone() };
        let found = |n: &str| crate::share::Found { name: n.into(), addr: ([192, 168, 1, 5], 47820).into() };
        let enter = |pairing| Snapshot { found: vec![found("LAPTOP"), found("DESKTOP-ABCDEFG")], pairing, ..none.clone() };
        let stop = |why| crate::share::Interrupted { id: "2".into(), first: long.clone(), more: 3, why };
        let full = |linked| PcView {
            id: "a".into(),
            name: "DESKTOP-ABCDEFG".into(),
            linked,
            waiting: 2,
            sending: Some(tr.clone()),
            receiving: Some(Transfer { checking: true, ..tr.clone() }),
            interrupted: vec![stop(None), stop(Some(Stop::There(Why::NoSpace { need: 1 << 40, free: 1 << 30 }))), stop(Some(Stop::Here(SendError::Read { name: long.clone(), why: "Access is denied. (os error 5)".into() })))],
            ..Default::default()
        };
        // (names are at most 64 letters)
        let other = PcView { id: "b".into(), name: "W".repeat(64), sending: Some(tr.clone()), ..Default::default() };
        let pcs = |pcs| Snapshot { pcs, ..none.clone() };
        let view = |snap| View { snap, ..Default::default() };
        let mut v = vec![
            ("new", false, view(none.clone())),
            ("code", false, view(code.clone())),
            ("looking", true, View { public: true, ..view(none.clone()) }),
            ("linked", false, view(pcs(vec![full(true)]))),
            ("not linked", false, view(pcs(vec![full(false)]))),
            ("two", false, view(Snapshot { code: code.code.clone(), ..pcs(vec![full(true), other.clone()]) })),
            ("two, entering", true, view(pcs(vec![other, full(false)]))),
            ("error", false, View { error: Some("Only one usage of each socket address is normally permitted. (os error 10048)".into()), taken: true, ..Default::default() }),
        ];
        for p in [Pairing::Busy, Pairing::Unreachable, Pairing::Failed(PairError::WrongCode), Pairing::Failed(PairError::NoCode), Pairing::Failed(PairError::Version), Pairing::Failed(PairError::Lost)] {
            v.push(("entering", true, view(enter(p))));
        }
        v
    }

    /// In every language and state, no text of the Send to PC page runs out of
    /// the smallest window or over another one.
    #[test]
    fn the_send_to_pc_page_fits() {
        let mut bad = Vec::new();
        for lang in crate::i18n::Lang::ALL {
            crate::i18n::set(lang);
            for (what, entering, v) in share_views() {
                let mut s = Settings::default();
                s.share.on = true;
                s.share.folder = r"D:\Documents and downloads\Things from my other computer\Received".into();
                // (as wide as the page is in a window of 800 points)
                for p in problems(vec2(800.0 - 224.0 - 64.0, 4000.0), |ui| {
                    ui.ctx().data_mut(|d| d.insert_temp(egui::Id::NULL.with("rigvane-share-form"), ShareForm { entering, ..Default::default() }));
                    page_share(ui, &mut s, &v, &mut Action::None);
                }) {
                    bad.push(format!("{lang:?}, {what}: {p}"));
                }
            }
        }
        assert!(bad.is_empty(), "{} problems\n{}", bad.len(), bad.join("\n"));
    }

    #[test]
    fn the_list_of_pages_fits_a_low_window() {
        for lang in crate::i18n::Lang::ALL {
            crate::i18n::set(lang);
            // (the panel has a margin of 18 and 14 above and below)
            let bad = problems(vec2(224.0 - 28.0, 520.0 - 32.0), |ui| sidebar(ui, &mut Page::Share, &mut Action::None));
            assert!(bad.is_empty(), "{lang:?}\n{}", bad.join("\n"));
        }
    }
}
