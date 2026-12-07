use egui::{
    epaint::Mesh, pos2, vec2, Align2, Color32, CornerRadius, FontFamily, FontId, Painter, Pos2,
    Rect, Shape, Stroke, StrokeKind, Vec2,
};

use crate::i18n::t;
use crate::net::{fmt_rate, fmt_total, NetMonitor};
use crate::probe::{MonState, PingState};
use crate::settings::{Metric, Palette, Settings, Style, TaskMgrButton, Units};
use crate::sys::{Battery, SysSnap};

/// Everything the widget can display.
pub struct Data<'a> {
    pub net: &'a NetMonitor,
    pub sys: &'a SysSnap,
    pub ping: &'a PingState,
    pub mons: &'a [MonState],
    /// The volume mixer's last reading, while the widget shows it.
    pub audio: Option<&'a crate::audio::View>,
}

pub fn semibold(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("semibold".into()))
}
pub fn regular(size: f32) -> FontId {
    FontId::proportional(size)
}

fn with_alpha(c: Color32, a: f32) -> Color32 {
    Color32::from_rgba_unmultiplied(c.r(), c.g(), c.b(), (a.clamp(0.0, 1.0) * 255.0) as u8)
}

const GOOD: Color32 = Color32::from_rgb(76, 217, 100);
const WARN: Color32 = Color32::from_rgb(255, 183, 0);
const BAD: Color32 = Color32::from_rgb(255, 82, 72);

fn heat_color(t: f32, pal: &Palette) -> Color32 {
    if t >= 82.0 {
        BAD
    } else if t >= 70.0 {
        WARN
    } else {
        pal.text
    }
}

fn ping_color(ms: Option<f32>) -> Color32 {
    match ms {
        None => BAD,
        Some(m) if m < 60.0 => GOOD,
        Some(m) if m < 130.0 => WARN,
        _ => BAD,
    }
}

/// Green from 60 fps, yellow from 30, red below.
fn fps_color(fps: f32) -> Color32 {
    if fps >= 60.0 {
        GOOD
    } else if fps >= 30.0 {
        WARN
    } else {
        BAD
    }
}

fn ping_str(ms: Option<f32>, resolved: bool) -> String {
    match ms {
        Some(m) if m < 1.0 => "<1".into(),
        Some(m) => format!("{m:.0}"),
        None if !resolved => "DNS".into(),
        None => "—".into(),
    }
}

fn gb(bytes: u64) -> f64 {
    bytes as f64 / 1024f64.powi(3)
}

fn truncate(s: &str, n: usize) -> String {
    if s.chars().count() > n {
        s.chars().take(n.saturating_sub(1)).collect::<String>() + "…"
    } else {
        s.to_string()
    }
}

// ------------------------------------------------------------------ what to show

#[derive(Clone, Copy, PartialEq)]
enum Item {
    Down,
    Up,
    Ping,
    Cpu,
    Gpu,
    Ram,
    Vram,
    /// One drive, by its place in `SysSnap::disks`.
    Disk(u8),
    Battery,
    Servers,
    Game,
    /// The device volume, in the one-line styles.
    Sound,
}

/// A row of the widget's volume mixer.
#[derive(Clone, Debug)]
struct SoundRow {
    target: crate::audio::Target,
    name: String,
    volume: f32,
    muted: bool,
    peak: f32,
}

/// Programs listed on the widget, after the device.
const SOUND_PROGRAMS: usize = 5;

/// The device, then (where there is room for rows) the programs playing.
fn sound_rows(v: &crate::audio::View, style: Style) -> Vec<SoundRow> {
    use crate::audio::{short_device, Target};
    let device = short_device(&v.device);
    let mut rows = vec![SoundRow {
        target: Target::Master,
        name: if device.is_empty() { t("Speakers", "Ηχεία").into() } else { device.into() },
        volume: v.master,
        muted: v.master_muted,
        peak: v.master_peak,
    }];
    if matches!(style, Style::Card | Style::Compact) {
        rows.extend(v.programs.iter().filter(|p| p.playing).take(SOUND_PROGRAMS).map(|p| SoundRow {
            target: Target::Program(p.key.clone()),
            name: p.name.clone(),
            volume: p.volume,
            muted: p.muted,
            peak: p.peak,
        }));
    }
    rows
}

struct Show {
    /// The drives to show, as places in `SysSnap::disks`.
    disks: Vec<u8>,
    net: bool,
    ping: bool,
    cpu: bool,
    gpu: bool,
    ram: bool,
    vram: bool,
    disk: bool,
    battery: bool,
    temps: bool,
    game: bool,
    servers: bool,
    /// The volume mixer's rows; empty when it is off.
    sound: Vec<SoundRow>,
    /// Order of the one-line and row styles, and of the Card tiles.
    line: Vec<Metric>,
    card: Vec<Metric>,
}

impl Show {
    fn has(&self, m: Metric) -> bool {
        match m {
            Metric::Net => self.net,
            Metric::Ping => self.ping,
            Metric::Cpu => self.cpu,
            Metric::Gpu => self.gpu,
            Metric::Ram => self.ram,
            Metric::Vram => self.vram,
            Metric::Disk => self.disk,
            Metric::Battery => self.battery,
            Metric::Servers => self.servers,
            Metric::Game => self.game,
        }
    }
}

fn item_of(m: Metric) -> Item {
    match m {
        Metric::Net => Item::Down,
        Metric::Ping => Item::Ping,
        Metric::Cpu => Item::Cpu,
        Metric::Gpu => Item::Gpu,
        Metric::Ram => Item::Ram,
        Metric::Vram => Item::Vram,
        Metric::Disk => Item::Disk(0),
        Metric::Battery => Item::Battery,
        Metric::Servers => Item::Servers,
        Metric::Game => Item::Game,
    }
}

fn show(s: &Settings, d: &Data) -> Show {
    let has_gpu = d.sys.gpu.is_some();
    let mut sh = Show {
        net: s.show_net,
        ping: s.show_ping && !s.ping_target.trim().is_empty(),
        cpu: s.show_cpu,
        gpu: s.show_gpu && has_gpu,
        ram: s.show_ram,
        vram: s.show_vram && s.show_gpu && has_gpu,
        disk: false,
        disks: Vec::new(),
        battery: s.show_battery && d.sys.battery.is_some(),
        temps: s.show_temps,
        servers: s.show_monitors && !s.monitors.is_empty(),
        game: s.show_game && d.sys.game.is_some(),
        sound: match d.audio {
            Some(v) if s.show_sound && v.ready && !v.no_device => sound_rows(v, s.style),
            _ => Vec::new(),
        },
        line: s.ordered(false),
        card: s.ordered(true),
    };
    if s.show_disk {
        sh.disks = (0..d.sys.disks.len().min(u8::MAX as usize))
            .filter(|i| !s.hidden_disks.iter().any(|h| h.eq_ignore_ascii_case(&d.sys.disks[*i].mount)))
            .map(|i| i as u8)
            .collect();
        sh.disk = !sh.disks.is_empty();
    }
    if !(sh.net || sh.cpu || sh.gpu || sh.ram || sh.disk || sh.battery || sh.ping || sh.servers) {
        sh.net = true; // never render an empty widget
    }
    sh
}

/// Items drawn in a row (Minimal / Strip) or as rows (Compact).
fn line_items(sh: &Show) -> Vec<Item> {
    let mut v = Vec::new();
    // VRAM has no place in these styles.
    for m in sh.line.iter().filter(|m| **m != Metric::Vram && sh.has(**m)) {
        match m {
            Metric::Disk => v.extend(sh.disks.iter().map(|i| Item::Disk(*i))),
            Metric::Net => v.extend([Item::Down, Item::Up]),
            _ => v.push(item_of(*m)),
        }
    }
    v
}

/// Items of the Minimal and Strip styles: the rows' items, then the device volume.
fn inline_items(sh: &Show) -> Vec<Item> {
    let mut v = line_items(sh);
    if !sh.sound.is_empty() {
        v.push(Item::Sound);
    }
    v
}

/// Tiles in the Card style.
fn tile_items(sh: &Show) -> Vec<Item> {
    // The network block and the servers have their own fixed places in the card.
    let mut v = Vec::new();
    for m in sh.card.iter().filter(|m| !matches!(m, Metric::Net | Metric::Servers) && sh.has(**m)) {
        match m {
            Metric::Disk => v.extend(sh.disks.iter().map(|i| Item::Disk(*i))),
            _ => v.push(item_of(*m)),
        }
    }
    v
}

// Inline segment widths (Minimal / Strip), base units.
const GAP: f32 = 16.0;
const W_GRAPH: f32 = 110.0;
const W_TOTALS: f32 = 150.0;
const W_BTN: f32 = 26.0;

fn inline_width(item: Item, sh: &Show) -> f32 {
    match item {
        Item::Down | Item::Up => 96.0,
        Item::Ping => 84.0,
        Item::Cpu | Item::Gpu => {
            if sh.temps {
                106.0
            } else {
                74.0
            }
        }
        Item::Ram | Item::Vram => 80.0,
        Item::Disk(_) | Item::Battery => 84.0,
        Item::Servers => 84.0,
        Item::Game => 112.0,
        Item::Sound => 66.0,
    }
}

// Card geometry, base units.
const CARD_W: f32 = 280.0;
const CARD_PAD: f32 = 14.0;
const CARD_HEADER: f32 = 22.0;
const CARD_NUMS: f32 = 24.0;
const CARD_GRAPH: f32 = 54.0;
const CARD_TOTALS: f32 = 20.0;
const TILE_H: f32 = 54.0;
const TILE_GAP: f32 = 8.0;
const CHIP_H: f32 = 22.0;

const ROW_H: f32 = 21.0;
/// A volume row in the Card style, and the padding around the rows.
const SOUND_ROW: f32 = 22.0;
const SOUND_PAD: f32 = 4.0;
/// The Compact style is this wide with the volume rows (a name, a bar, a percentage).
const COMPACT_SOUND_W: f32 = 200.0;

fn gutter(s: &Settings) -> f32 {
    if s.taskmgr_button == TaskMgrButton::Always && s.style != Style::Card {
        W_BTN
    } else {
        0.0
    }
}

/// Window size for the current settings, in points.
pub fn size(s: &Settings, d: &Data) -> Vec2 {
    let sh = show(s, d);
    let k = s.scale;
    let v = match s.style {
        Style::Minimal => {
            let items = inline_items(&sh);
            let w: f32 = items.iter().map(|i| inline_width(*i, &sh)).sum::<f32>()
                + GAP * (items.len().saturating_sub(1)) as f32
                + 24.0
                + gutter(s);
            vec2(w, 30.0)
        }
        Style::Strip => {
            let items = inline_items(&sh);
            let mut w: f32 = items.iter().map(|i| inline_width(*i, &sh)).sum::<f32>()
                + GAP * (items.len().saturating_sub(1)) as f32
                + 20.0
                + gutter(s);
            if sh.net {
                w += W_GRAPH + GAP;
                if s.show_totals {
                    w += W_TOTALS;
                }
            }
            vec2(w, 24.0)
        }
        Style::Compact => {
            let rows = (line_items(&sh).len() + sh.sound.len()) as f32;
            let w: f32 = if sh.temps { 170.0 } else { 140.0 };
            let w = if sh.sound.is_empty() { w } else { w.max(COMPACT_SOUND_W) };
            vec2(w + gutter(s), rows * ROW_H + 12.0)
        }
        Style::Card => {
            let mut h = CARD_PAD * 2.0 + CARD_HEADER;
            let mut sections = 0;
            if sh.net {
                h += CARD_NUMS + CARD_GRAPH;
                if s.show_totals {
                    h += CARD_TOTALS;
                }
                sections += 1;
            }
            let tiles = tile_items(&sh).len();
            if tiles > 0 {
                let rows = tiles.div_ceil(2) as f32;
                if sections > 0 {
                    h += 12.0;
                }
                h += rows * TILE_H + (rows - 1.0) * TILE_GAP;
                sections += 1;
            }
            if sh.servers {
                let rows = s.monitors.len().div_ceil(2) as f32;
                if sections > 0 {
                    h += 12.0;
                }
                h += rows * CHIP_H;
                sections += 1;
            }
            if !sh.sound.is_empty() {
                if sections > 0 {
                    h += 12.0;
                }
                h += sh.sound.len() as f32 * SOUND_ROW + SOUND_PAD * 2.0;
            }
            vec2(CARD_W, h)
        }
    };
    (v * k).round()
}

/// Where the Task Manager button sits (also used for hit-testing).
pub fn taskmgr_rect(rect: Rect, s: &Settings) -> Option<Rect> {
    let k = s.scale;
    let size = vec2(20.0, 20.0) * k;
    match (s.taskmgr_button, s.style) {
        (TaskMgrButton::Off, _) => None,
        (_, Style::Card) => Some(Rect::from_center_size(
            pos2(rect.right() - CARD_PAD * k - 8.0 * k, rect.top() + CARD_PAD * k + 6.0 * k),
            vec2(18.0, 18.0) * k,
        )),
        _ => Some(Rect::from_center_size(pos2(rect.right() - 14.0 * k, rect.center().y), size)),
    }
}

// ------------------------------------------------------------------ volume mixer

/// A row of the widget's volume mixer and the places that take the mouse.
#[derive(Clone, Debug, PartialEq)]
pub struct SoundHit {
    pub target: crate::audio::Target,
    /// The wheel changes the volume anywhere in it.
    pub row: Rect,
    /// A click mutes or unmutes.
    pub icon: Rect,
    /// A click sets the volume to that point; empty where there is no bar.
    pub bar: Rect,
    pub volume: f32,
    pub muted: bool,
}

pub fn sound_hits(rect: Rect, s: &Settings, d: &Data) -> Vec<SoundHit> {
    let sh = show(s, d);
    sound_places(rect, s, &sh)
        .into_iter()
        .zip(&sh.sound)
        .map(|((row, icon, bar), r)| SoundHit { target: r.target.clone(), row, icon, bar, volume: r.volume, muted: r.muted })
        .collect()
}

/// Where each volume row sits: the row, its speaker and its bar.
fn sound_places(rect: Rect, s: &Settings, sh: &Show) -> Vec<(Rect, Rect, Rect)> {
    let k = s.scale;
    let n = sh.sound.len();
    if n == 0 {
        return Vec::new();
    }
    let speaker = |x: f32, cy: f32| Rect::from_center_size(pos2(x + 7.0 * k, cy), vec2(16.0, 16.0) * k);
    match s.style {
        Style::Minimal | Style::Strip => inline_layout(rect, s, sh)
            .into_iter()
            .filter(|(it, _)| *it == Item::Sound)
            .map(|(it, x)| {
                let row = Rect::from_min_max(pos2(x - 4.0 * k, rect.top()), pos2(x + (inline_width(it, sh) + 4.0) * k, rect.bottom()));
                let icon = speaker(x, rect.center().y);
                (row, icon, Rect::from_min_size(icon.right_center(), Vec2::ZERO))
            })
            .collect(),
        Style::Compact => {
            let pad = 11.0 * k;
            let right = rect.right() - pad - gutter(s) * k;
            let first = line_items(sh).len();
            (0..n)
                .map(|i| {
                    let top = rect.top() + 6.0 * k + ROW_H * k * (first + i) as f32;
                    let row = Rect::from_min_max(pos2(rect.left(), top), pos2(rect.right() - gutter(s) * k, top + ROW_H * k));
                    let cy = row.center().y;
                    let icon = speaker(rect.left() + pad - 2.0 * k, cy);
                    let bar = Rect::from_min_max(pos2(rect.left() + pad + 78.0 * k, cy - 5.0 * k), pos2(right - 36.0 * k, cy + 5.0 * k));
                    (row, icon, bar)
                })
                .collect()
        }
        Style::Card => {
            let inner = rect.shrink(CARD_PAD * k);
            let top = inner.bottom() - (n as f32 * SOUND_ROW + SOUND_PAD) * k;
            (0..n)
                .map(|i| {
                    let y = top + i as f32 * SOUND_ROW * k;
                    let row = Rect::from_min_max(pos2(inner.left(), y), pos2(inner.right(), y + SOUND_ROW * k));
                    let cy = row.center().y;
                    let icon = speaker(inner.left() + 6.0 * k, cy);
                    let bar = Rect::from_min_max(pos2(inner.left() + 104.0 * k, cy - 5.0 * k), pos2(inner.right() - 44.0 * k, cy + 5.0 * k));
                    (row, icon, bar)
                })
                .collect()
        }
    }
}

/// A speaker, with sound waves or, when muted, a cross.
fn speaker(p: &Painter, r: Rect, muted: bool, color: Color32) {
    let at = |x: f32, y: f32| pos2(r.left() + r.width() * x, r.top() + r.height() * y);
    let body = vec![at(0.08, 0.38), at(0.28, 0.38), at(0.52, 0.14), at(0.52, 0.86), at(0.28, 0.62), at(0.08, 0.62)];
    p.add(Shape::convex_polygon(body, color, Stroke::NONE));
    let w = (r.width() / 11.0).max(1.0);
    if muted {
        p.line_segment([at(0.66, 0.36), at(0.94, 0.64)], Stroke::new(w, color));
        p.line_segment([at(0.94, 0.36), at(0.66, 0.64)], Stroke::new(w, color));
    } else {
        for radius in [0.2, 0.36] {
            let pts: Vec<Pos2> = (-3..=3)
                .map(|i| {
                    let a = i as f32 * 0.22;
                    at(0.5 + radius * a.cos(), 0.5 + radius * a.sin())
                })
                .collect();
            p.add(Shape::line(pts, Stroke::new(w, color)));
        }
    }
}

/// The volume as a bar, and the sound playing now as its brighter part.
fn volume_bar(p: &Painter, r: Rect, row: &SoundRow, pal: &Palette, k: f32) {
    let track = Rect::from_center_size(r.center(), vec2(r.width(), 4.0 * k));
    let round = CornerRadius::same((2.0 * k) as u8);
    p.rect_filled(track, round, with_alpha(pal.dim, 0.18));
    let color = if row.muted { pal.dim } else { pal.down };
    let vol = row.volume.clamp(0.0, 1.0);
    if vol > 0.0 {
        p.rect_filled(Rect::from_min_size(track.min, vec2(track.width() * vol, track.height())), round, with_alpha(color, 0.45));
        let lit = track.width() * vol * row.peak.clamp(0.0, 1.0);
        if lit > 0.5 && !row.muted {
            p.rect_filled(Rect::from_min_size(track.min, vec2(lit, track.height())), round, color);
        }
    }
}

fn volume_pct(row: &SoundRow) -> String {
    format!("{:.0}%", row.volume.clamp(0.0, 1.0) * 100.0)
}

/// The volume rows of the Compact and Card styles.
fn draw_sound_rows(p: &Painter, rect: Rect, s: &Settings, sh: &Show, pal: &Palette) {
    let k = s.scale;
    let places = sound_places(rect, s, sh);
    if s.style == Style::Card {
        if let (Some((first, _, _)), Some((last, _, _))) = (places.first(), places.last()) {
            let panel = Rect::from_min_max(first.min - vec2(0.0, SOUND_PAD * k), last.max + vec2(0.0, SOUND_PAD * k));
            p.rect_filled(panel, CornerRadius::same((8.0 * k) as u8), with_alpha(pal.dim, 0.08));
        }
    }
    let (name_chars, size) = if s.style == Style::Card { (13, 11.0) } else { (11, 10.5) };
    for ((row, icon, bar), r) in places.iter().zip(&sh.sound) {
        let cy = row.center().y;
        speaker(p, *icon, r.muted, if r.muted { BAD } else { pal.dim });
        let name_left = if s.style == Style::Card { row.left() + 24.0 * k } else { icon.right() + 4.0 * k };
        p.text(pos2(name_left, cy), Align2::LEFT_CENTER, truncate(&r.name, name_chars), regular(size * k), if r.muted { pal.dim } else { pal.text });
        volume_bar(p, *bar, r, pal, k);
        let right = if s.style == Style::Card { row.right() - 4.0 * k } else { rect.right() - 11.0 * k - gutter(s) * k };
        p.text(pos2(right, cy), Align2::RIGHT_CENTER, volume_pct(r), semibold(size * k), if r.muted { pal.dim } else { pal.text });
    }
}

// ------------------------------------------------------------------ primitives

fn arrow(p: &Painter, center: Pos2, size: f32, up: bool, color: Color32) {
    let h = size * 0.5;
    let pts = if up {
        vec![
            pos2(center.x, center.y - h),
            pos2(center.x + h, center.y + h * 0.7),
            pos2(center.x - h, center.y + h * 0.7),
        ]
    } else {
        vec![
            pos2(center.x - h, center.y - h * 0.7),
            pos2(center.x + h, center.y - h * 0.7),
            pos2(center.x, center.y + h),
        ]
    };
    p.add(Shape::convex_polygon(pts, color, Stroke::NONE));
}

/// Draw text runs side by side: (text, font, color). Returns width.
fn runs(p: &Painter, pos: Pos2, align: Align2, parts: &[(String, FontId, Color32)]) -> f32 {
    let galleys: Vec<_> = parts
        .iter()
        .map(|(t, f, c)| p.layout_no_wrap(t.clone(), f.clone(), *c))
        .collect();
    let w: f32 = galleys.iter().map(|g| g.size().x).sum();
    let h = galleys.iter().map(|g| g.size().y).fold(0.0, f32::max);
    let rect = align.anchor_size(pos, vec2(w, h));
    let mut x = rect.min.x;
    for g in galleys {
        let y = rect.min.y + (h - g.size().y) * 0.78;
        let gw = g.size().x;
        p.galley(pos2(x, y), g, Color32::WHITE);
        x += gw;
    }
    w
}

fn rate_text(p: &Painter, pos: Pos2, align: Align2, rate: f64, units: Units, size: f32, pal: &Palette) -> f32 {
    let (num, unit) = fmt_rate(rate, units);
    runs(
        p,
        pos,
        align,
        &[
            (num, semibold(size), pal.text),
            (format!(" {unit}"), regular(size * 0.72), pal.dim),
        ],
    )
}

fn background(p: &Painter, rect: Rect, s: &Settings, pal: &Palette) {
    let r = CornerRadius::same((s.corner * s.scale).round().clamp(0.0, 40.0) as u8);
    p.rect_filled(rect, r, with_alpha(pal.bg, s.opacity));
    let border_a = if pal.glow { 0.55 } else { 0.10 };
    p.rect_stroke(
        rect.shrink(0.5),
        r,
        Stroke::new(1.0, with_alpha(pal.border, border_a * (0.4 + s.opacity * 0.6))),
        StrokeKind::Inside,
    );
}

fn series(p: &Painter, rect: Rect, values: &[f32], max: f32, color: Color32, glow: bool) {
    if values.len() < 2 {
        return;
    }
    let n = values.len();
    let step = rect.width() / (n - 1) as f32;
    let pts: Vec<Pos2> = values
        .iter()
        .enumerate()
        .map(|(i, v)| {
            let t = (v / max).clamp(0.0, 1.0);
            pos2(rect.left() + i as f32 * step, rect.bottom() - t * rect.height())
        })
        .collect();
    let mut mesh = Mesh::default();
    let top_c = with_alpha(color, 0.38);
    let bot_c = with_alpha(color, 0.0);
    for (i, pt) in pts.iter().enumerate() {
        mesh.colored_vertex(*pt, top_c);
        mesh.colored_vertex(pos2(pt.x, rect.bottom()), bot_c);
        if i > 0 {
            let b = (i as u32) * 2;
            mesh.add_triangle(b - 2, b - 1, b);
            mesh.add_triangle(b - 1, b + 1, b);
        }
    }
    p.add(Shape::mesh(mesh));
    if glow {
        p.add(Shape::line(pts.clone(), Stroke::new(5.0, with_alpha(color, 0.12))));
        p.add(Shape::line(pts.clone(), Stroke::new(3.0, with_alpha(color, 0.25))));
    }
    p.add(Shape::line(pts, Stroke::new(1.5, color)));
}

fn graph(p: &Painter, rect: Rect, net: &NetMonitor, pal: &Palette) {
    let downs: Vec<f32> = net.history.iter().map(|h| h.0).collect();
    let ups: Vec<f32> = net.history.iter().map(|h| h.1).collect();
    let max = downs.iter().chain(ups.iter()).cloned().fold(64.0 * 1024.0, f32::max) * 1.15;
    for i in 1..4 {
        let y = rect.top() + rect.height() * i as f32 / 4.0;
        p.line_segment(
            [pos2(rect.left(), y), pos2(rect.right(), y)],
            Stroke::new(1.0, with_alpha(pal.dim, 0.10)),
        );
    }
    series(p, rect, &ups, max, pal.up, pal.glow);
    series(p, rect, &downs, max, pal.down, pal.glow);
}

/// Ping sparkline: bars, red marks for timeouts.
fn ping_bars(p: &Painter, rect: Rect, ping: &PingState) {
    let n = 30usize;
    let vals: Vec<Option<f32>> = ping.history.iter().rev().take(n).rev().cloned().collect();
    if vals.is_empty() {
        return;
    }
    let max = vals.iter().filter_map(|v| *v).fold(40.0, f32::max) * 1.1;
    let bw = rect.width() / n as f32;
    let offset = n - vals.len();
    for (i, v) in vals.iter().enumerate() {
        let x = rect.left() + (i + offset) as f32 * bw;
        let (h, c) = match v {
            Some(ms) => ((ms / max).clamp(0.08, 1.0) * rect.height(), ping_color(Some(*ms))),
            None => (rect.height(), with_alpha(BAD, 0.6)),
        };
        p.rect_filled(
            Rect::from_min_max(pos2(x + bw * 0.15, rect.bottom() - h), pos2(x + bw * 0.85, rect.bottom())),
            CornerRadius::same(1),
            with_alpha(c, 0.85),
        );
    }
}

fn bar(p: &Painter, rect: Rect, frac: f32, color: Color32, pal: &Palette) {
    let r = CornerRadius::same((rect.height() / 2.0) as u8);
    p.rect_filled(rect, r, with_alpha(pal.dim, 0.18));
    let mut f = rect;
    f.set_width((rect.width() * frac.clamp(0.0, 1.0)).max(rect.height()));
    p.rect_filled(f, r, color);
}

fn sep(p: &Painter, x: f32, rect: Rect, pal: &Palette, inset: f32) {
    p.line_segment(
        [pos2(x, rect.top() + inset), pos2(x, rect.bottom() - inset)],
        Stroke::new(1.0, with_alpha(pal.dim, 0.30)),
    );
}

/// Little "task manager" glyph: three bars in a rounded badge.
pub fn draw_taskmgr_button(p: &Painter, r: Rect, s: &Settings, hovered: bool) {
    let pal = s.palette();
    let rad = CornerRadius::same((r.height() * 0.3) as u8);
    p.rect_filled(r, rad, with_alpha(pal.bg, if hovered { 1.0 } else { 0.85 }));
    p.rect_stroke(
        r,
        rad,
        Stroke::new(1.0, with_alpha(if hovered { pal.down } else { pal.dim }, if hovered { 0.9 } else { 0.45 })),
        StrokeKind::Inside,
    );
    let inner = r.shrink(r.width() * 0.26);
    let col = if hovered { pal.down } else { pal.text };
    let bw = inner.width() / 5.0;
    for (i, h) in [0.45f32, 0.8, 0.6].iter().enumerate() {
        let x = inner.left() + bw * (i as f32 * 2.0);
        p.rect_filled(
            Rect::from_min_max(pos2(x, inner.bottom() - inner.height() * h), pos2(x + bw, inner.bottom())),
            CornerRadius::same(1),
            col,
        );
    }
}

// ------------------------------------------------------------------ item values

struct Val {
    label: String,
    pct: Option<f32>,
    temp: Option<f32>,
    detail: String,
    color: Color32,
}

/// Where a Card cell puts its detail (watts, sizes, time left).
#[derive(Clone, Copy, Debug, PartialEq)]
enum DetailAt {
    /// Top right, which CPU and GPU leave free when temperatures are off.
    Corner,
    /// Right of the value.
    Middle,
}

fn cell_detail(item: Item, temps: bool) -> Option<DetailAt> {
    match item {
        Item::Ram | Item::Vram | Item::Disk(_) | Item::Battery => Some(DetailAt::Middle),
        // with temperatures on, the corner holds the temperature or "–°C"
        Item::Cpu | Item::Gpu if temps => Some(DetailAt::Middle),
        Item::Cpu | Item::Gpu => Some(DetailAt::Corner),
        _ => None,
    }
}

fn item_val(item: Item, sys: &SysSnap, pal: &Palette) -> Val {
    match item {
        Item::Cpu => Val {
            label: "CPU".into(),
            pct: Some(sys.cpu_usage),
            temp: sys.cpu_temp,
            detail: sys.cpu_power.map(|w| format!("{w:.0} W")).unwrap_or_default(),
            color: pal.down,
        },
        Item::Gpu => {
            let g = sys.gpu.clone().unwrap_or_default();
            Val {
                label: "GPU".into(),
                pct: Some(g.usage),
                temp: g.temp,
                detail: g.power_w.map(|w| format!("{w:.0} W")).unwrap_or_default(),
                color: pal.up,
            }
        }
        Item::Ram => {
            let pct = if sys.ram_total > 0 {
                sys.ram_used as f32 / sys.ram_total as f32 * 100.0
            } else {
                0.0
            };
            Val {
                label: "RAM".into(),
                pct: Some(pct),
                temp: None,
                detail: format!("{:.1} / {:.0} GB", gb(sys.ram_used), gb(sys.ram_total)),
                color: pal.down,
            }
        }
        Item::Vram => {
            let g = sys.gpu.clone().unwrap_or_default();
            let pct = if g.vram_total > 0 {
                g.vram_used as f32 / g.vram_total as f32 * 100.0
            } else {
                0.0
            };
            Val {
                label: "VRAM".into(),
                pct: Some(pct),
                temp: None,
                detail: format!("{:.1} / {:.0} GB", gb(g.vram_used), gb(g.vram_total)),
                color: pal.up,
            }
        }
        Item::Disk(i) => {
            let disk = sys.disks.get(i as usize);
            Val {
                // With several drives each one goes by its letter.
                label: match disk {
                    Some(d) if sys.disks.len() > 1 => d.mount.clone(),
                    _ => "DISK".into(),
                },
                pct: disk.map(|d| d.used_pct()),
                temp: None,
                detail: disk.map(|d| format!("{} {}", size_str(d.free), t("free", "ελεύθερα"))).unwrap_or_default(),
                color: pal.down,
            }
        }
        Item::Battery => {
            let b = sys.battery.unwrap_or_default();
            Val {
                label: "BAT".into(),
                pct: Some(b.pct as f32),
                temp: None,
                detail: battery_detail(&b),
                color: if b.pct <= 15 { BAD } else if b.pct <= 30 { WARN } else { GOOD },
            }
        }
        _ => Val { label: "".into(), pct: None, temp: None, detail: String::new(), color: pal.dim },
    }
}

fn pct_str(v: Option<f32>, ready: bool) -> String {
    match v {
        Some(p) if ready => format!("{:.0}", p),
        _ => "–".into(),
    }
}

struct SrvSummary {
    up: usize,
    down: usize,
    total: usize,
}

fn servers(mons: &[MonState], configured: usize) -> SrvSummary {
    SrvSummary {
        up: mons.iter().filter(|m| m.up == Some(true)).count(),
        down: mons.iter().filter(|m| m.up == Some(false)).count(),
        total: configured.max(mons.len()),
    }
}

/// Inline segment for Minimal / Strip.
#[allow(clippy::too_many_arguments)]
fn inline_item(p: &Painter, x: f32, cy: f32, item: Item, d: &Data, s: &Settings, sh: &Show, pal: &Palette, size: f32) {
    let k = s.scale;
    match item {
        Item::Down | Item::Up => {
            let up = item == Item::Up;
            arrow(p, pos2(x + 4.0 * k, cy), 9.0 * k, up, if up { pal.up } else { pal.down });
            rate_text(p, pos2(x + 13.0 * k, cy), Align2::LEFT_CENTER, if up { d.net.up } else { d.net.down }, s.units, size, pal);
        }
        Item::Ping => {
            let ms = d.ping.last;
            let mut parts = vec![
                ("PING ".to_string(), semibold(size * 0.72), pal.dim),
                (ping_str(ms, d.ping.resolved), semibold(size), ping_color(ms)),
            ];
            if ms.is_some() {
                parts.push((" ms".into(), regular(size * 0.72), pal.dim));
            }
            runs(p, pos2(x, cy), Align2::LEFT_CENTER, &parts);
        }
        Item::Game => {
            let g = d.sys.game.clone().unwrap_or_default();
            let parts = vec![
                ("FPS ".to_string(), semibold(size * 0.72), pal.dim),
                (format!("{:.0}", g.fps), semibold(size), fps_color(g.fps)),
                (format!("  1% {:.0}", g.low), regular(size * 0.72), pal.dim),
            ];
            runs(p, pos2(x, cy), Align2::LEFT_CENTER, &parts);
        }
        Item::Sound => {
            if let Some(r) = sh.sound.first() {
                speaker(p, Rect::from_center_size(pos2(x + 7.0 * k, cy), vec2(16.0, 16.0) * k), r.muted, if r.muted { BAD } else { pal.dim });
                runs(p, pos2(x + 19.0 * k, cy), Align2::LEFT_CENTER, &[(format!("{:.0}", r.volume.clamp(0.0, 1.0) * 100.0), semibold(size), if r.muted { pal.dim } else { pal.text }), ("%".into(), regular(size * 0.72), pal.dim)]);
            }
        }
        Item::Servers => {
            let sm = servers(d.mons, s.monitors.len());
            let c = if sm.down > 0 { BAD } else if sm.up == sm.total { GOOD } else { pal.dim };
            p.circle_filled(pos2(x + 4.0 * k, cy), 4.0 * k, c);
            let parts = if sm.down > 0 {
                vec![(format!("{} DOWN", sm.down), semibold(size * 0.86), BAD)]
            } else {
                vec![
                    ("SRV ".to_string(), semibold(size * 0.72), pal.dim),
                    (format!("{}/{}", sm.up, sm.total), semibold(size), pal.text),
                ]
            };
            runs(p, pos2(x + 13.0 * k, cy), Align2::LEFT_CENTER, &parts);
        }
        _ => {
            let v = item_val(item, d.sys, pal);
            let mut parts = vec![
                (format!("{} ", v.label), semibold(size * 0.72), with_alpha(v.color, 0.95)),
                (pct_str(v.pct, d.sys.ready), semibold(size), pal.text),
                ("%".to_string(), regular(size * 0.72), pal.dim),
            ];
            if sh.temps && matches!(item, Item::Cpu | Item::Gpu) {
                let (t, c) = match v.temp {
                    Some(t) => (format!("  {:.0}°", t), heat_color(t, pal)),
                    None => ("  –°".to_string(), pal.dim),
                };
                parts.push((t, semibold(size * 0.86), c));
            }
            runs(p, pos2(x, cy), Align2::LEFT_CENTER, &parts);
        }
    }
}

fn tile(p: &Painter, rect: Rect, item: Item, d: &Data, sh: &Show, pal: &Palette, k: f32) {
    p.rect_filled(rect, CornerRadius::same((8.0 * k) as u8), with_alpha(pal.dim, 0.08));
    let inner = rect.shrink2(vec2(10.0 * k, 8.0 * k));
    let mid = inner.top() + 22.0 * k;

    if item == Item::Game {
        let g = d.sys.game.clone().unwrap_or_default();
        p.text(inner.left_top(), Align2::LEFT_TOP, "FPS", semibold(9.5 * k), with_alpha(pal.up, 0.95));
        p.text(inner.right_top(), Align2::RIGHT_TOP, truncate(&g.name, 18), regular(9.5 * k), pal.dim);
        runs(p, pos2(inner.left(), mid), Align2::LEFT_CENTER, &[(format!("{:.0}", g.fps), semibold(18.0 * k), fps_color(g.fps)), (" fps".into(), regular(12.0 * k), pal.dim)]);
        p.text(pos2(inner.right(), mid + 2.0 * k), Align2::RIGHT_CENTER, format!("1% low {:.0}", g.low), regular(9.5 * k), pal.dim);
        return;
    }

    if item == Item::Ping {
        let ms = d.ping.last;
        p.text(inner.left_top(), Align2::LEFT_TOP, "PING", semibold(9.5 * k), pal.dim);
        p.text(inner.right_top(), Align2::RIGHT_TOP, truncate(&d.ping.target, 18), regular(9.5 * k), pal.dim);
        let mut parts = vec![(ping_str(ms, d.ping.resolved), semibold(18.0 * k), ping_color(ms))];
        if ms.is_some() {
            parts.push((" ms".into(), regular(12.0 * k), pal.dim));
        }
        runs(p, pos2(inner.left(), mid), Align2::LEFT_CENTER, &parts);
        if d.ping.loss_pct > 0.0 {
            p.text(pos2(inner.right(), mid + 2.0 * k), Align2::RIGHT_CENTER, format!("loss {:.0}%", d.ping.loss_pct), regular(9.5 * k), WARN);
        } else if let Some(a) = d.ping.avg {
            p.text(pos2(inner.right(), mid + 2.0 * k), Align2::RIGHT_CENTER, format!("avg {a:.0} ms"), regular(9.5 * k), pal.dim);
        }
        let b = Rect::from_min_max(pos2(inner.left(), inner.bottom() - 7.0 * k), pos2(inner.right(), inner.bottom()));
        ping_bars(p, b, d.ping);
        return;
    }

    let v = item_val(item, d.sys, pal);
    p.text(inner.left_top(), Align2::LEFT_TOP, &v.label, semibold(9.5 * k), with_alpha(v.color, 0.95));
    if let Item::Disk(i) = item {
        // A PC with one drive shows "DISK" and the letter; with several the letter is the label.
        if let Some(disk) = d.sys.disks.get(i as usize).filter(|_| d.sys.disks.len() == 1) {
            p.text(inner.right_top(), Align2::RIGHT_TOP, &disk.mount, regular(9.5 * k), pal.dim);
        }
    }
    if sh.temps {
        if let Some(t) = v.temp {
            p.text(inner.right_top(), Align2::RIGHT_TOP, format!("{:.0}°C", t), semibold(11.0 * k), heat_color(t, pal));
        } else if matches!(item, Item::Cpu | Item::Gpu) {
            p.text(inner.right_top(), Align2::RIGHT_TOP, "–°C", semibold(11.0 * k), pal.dim);
        }
    }
    if cell_detail(item, sh.temps) == Some(DetailAt::Corner) {
        p.text(inner.right_top(), Align2::RIGHT_TOP, &v.detail, regular(9.5 * k), pal.dim);
    }
    runs(
        p,
        pos2(inner.left(), mid),
        Align2::LEFT_CENTER,
        &[
            (pct_str(v.pct, d.sys.ready), semibold(18.0 * k), pal.text),
            ("%".into(), regular(12.0 * k), pal.dim),
        ],
    );
    if cell_detail(item, sh.temps) == Some(DetailAt::Middle) {
        p.text(pos2(inner.right(), mid + 2.0 * k), Align2::RIGHT_CENTER, &v.detail, regular(9.5 * k), pal.dim);
    }
    let b = Rect::from_min_max(pos2(inner.left(), inner.bottom() - 4.0 * k), pos2(inner.right(), inner.bottom()));
    bar(p, b, v.pct.unwrap_or(0.0) / 100.0, v.color, pal);
}

fn server_chip(p: &Painter, rect: Rect, name: &str, m: Option<&MonState>, pal: &Palette, k: f32) {
    let up = m.and_then(|m| m.up);
    let c = match up {
        Some(true) => GOOD,
        Some(false) => BAD,
        None => pal.dim,
    };
    let cy = rect.center().y;
    p.circle_filled(pos2(rect.left() + 5.0 * k, cy), 3.5 * k, c);
    p.text(pos2(rect.left() + 14.0 * k, cy), Align2::LEFT_CENTER, truncate(name, 14), regular(11.0 * k), pal.text);
    let right = match (up, m.and_then(|m| m.ms)) {
        (Some(false), _) => ("DOWN".to_string(), BAD),
        (_, Some(ms)) => (format!("{ms:.0} ms"), pal.dim),
        _ => ("…".to_string(), pal.dim),
    };
    p.text(pos2(rect.right() - 4.0 * k, cy), Align2::RIGHT_CENTER, right.0, semibold(10.0 * k), right.1);
}

/// Left x of every item in a Minimal / Strip widget.
fn inline_layout(rect: Rect, s: &Settings, sh: &Show) -> Vec<(Item, f32)> {
    let k = s.scale;
    let strip = s.style == Style::Strip;
    let mut x = rect.left() + if strip { 10.0 } else { 12.0 } * k;
    let mut out = Vec::new();
    for it in inline_items(sh) {
        out.push((it, x));
        x += (inline_width(it, sh) + GAP) * k;
        if strip && it == Item::Up {
            x += (W_GRAPH + GAP) * k;
        }
    }
    out
}

/// Tiles of the Card style and where they sit.
fn card_tiles(rect: Rect, s: &Settings, sh: &Show) -> Vec<(Item, Rect)> {
    let k = s.scale;
    let inner = rect.shrink(CARD_PAD * k);
    let mut y = inner.top() + CARD_HEADER * k;
    if sh.net {
        y += (CARD_NUMS + CARD_GRAPH + if s.show_totals { CARD_TOTALS } else { 0.0 } + 12.0) * k;
    }
    let tiles = tile_items(sh);
    let tw = (inner.width() - TILE_GAP * k) / 2.0;
    tiles
        .iter()
        .enumerate()
        .map(|(i, it)| {
            let full = i == tiles.len() - 1 && tiles.len() % 2 == 1;
            let x = inner.left() + (i % 2) as f32 * (tw + TILE_GAP * k);
            let ty = y + (i / 2) as f32 * (TILE_H + TILE_GAP) * k;
            (*it, Rect::from_min_size(pos2(x, ty), vec2(if full { inner.width() } else { tw }, TILE_H * k)))
        })
        .collect()
}

/// Where every item of the widget sits.
fn item_rects(rect: Rect, s: &Settings, sh: &Show) -> Vec<(Item, Rect)> {
    let k = s.scale;
    match s.style {
        Style::Minimal | Style::Strip => inline_layout(rect, s, sh)
            .into_iter()
            .map(|(it, x)| (it, Rect::from_min_max(pos2(x - 4.0 * k, rect.top()), pos2(x + (inline_width(it, sh) + 4.0) * k, rect.bottom()))))
            .collect(),
        Style::Compact => line_items(sh)
            .into_iter()
            .enumerate()
            .map(|(i, it)| {
                let top = rect.top() + 6.0 * k + ROW_H * k * i as f32;
                // Up to the Task Manager button's gutter, which keeps its own hover.
                (it, Rect::from_min_max(pos2(rect.left(), top), pos2(rect.right() - gutter(s) * k, top + ROW_H * k)))
            })
            .collect(),
        Style::Card => card_tiles(rect, s, sh),
    }
}

/// What the pointer can rest on to get a popup with details.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Hover {
    /// Every server, up or down.
    Servers,
    /// The programs using the CPU, the memory or the graphics card most.
    Cpu,
    Ram,
    Gpu,
    /// Every drive, and the read and write speed.
    Disk,
    /// The programs using the network most, and the last speed test.
    Net,
}

impl Hover {
    /// Needs the list of busiest programs.
    pub fn wants_programs(self) -> bool {
        matches!(self, Hover::Cpu | Hover::Ram | Hover::Gpu | Hover::Net)
    }
}

fn hover_of(item: Item, style: Style) -> Option<Hover> {
    match item {
        Item::Cpu => Some(Hover::Cpu),
        Item::Ram => Some(Hover::Ram),
        Item::Gpu | Item::Vram => Some(Hover::Gpu),
        Item::Disk(_) => Some(Hover::Disk),
        Item::Down | Item::Up => Some(Hover::Net),
        // The Card style lists every server already.
        Item::Servers if style != Style::Card => Some(Hover::Servers),
        _ => None,
    }
}

/// The areas of the widget that open a popup.
pub fn hover_areas(rect: Rect, s: &Settings, d: &Data) -> Vec<(Hover, Rect)> {
    let sh = show(s, d);
    let mut v: Vec<(Hover, Rect)> = item_rects(rect, s, &sh).into_iter().filter_map(|(it, r)| hover_of(it, s.style).map(|h| (h, r))).collect();
    if s.style == Style::Card && sh.net {
        let k = s.scale;
        let inner = rect.shrink(CARD_PAD * k);
        let top = inner.top() + CARD_HEADER * k;
        v.push((Hover::Net, Rect::from_min_max(pos2(inner.left(), top), pos2(inner.right(), top + (CARD_NUMS + CARD_GRAPH) * k))));
    }
    v
}

/// The popup for the point under the pointer, and the area it belongs to.
pub fn hover_at(rect: Rect, s: &Settings, d: &Data, pos: Pos2) -> Option<(Hover, Rect)> {
    hover_areas(rect, s, d).into_iter().find(|(_, r)| r.contains(pos))
}

const LIST_W: f32 = 260.0;
const LIST_PAD: f32 = 10.0;
/// Programs listed in a popup (a fixed number of rows keeps its size steady).
const TOP_ROWS: usize = 5;
/// Programs listed in the network popup.
const NET_ROWS: usize = 3;

fn popup_rows(s: &Settings, hover: Hover, sys: &SysSnap) -> usize {
    match hover {
        Hover::Servers => s.monitors.len().max(1),
        Hover::Cpu | Hover::Ram | Hover::Gpu => 1 + TOP_ROWS,
        Hover::Disk => 1 + sys.disks.len().max(1),
        Hover::Net => 2 + NET_ROWS,
    }
}

/// Size of a popup, in points.
pub fn popup_size(s: &Settings, hover: Hover, sys: &SysSnap) -> Vec2 {
    // Download and upload per program need more room than a percentage.
    let w = if hover == Hover::Net { LIST_W + 80.0 } else { LIST_W };
    vec2(w, LIST_PAD * 2.0 + CHIP_H * popup_rows(s, hover, sys) as f32) * s.scale
}

/// "931 GB", "1.82 TB", "512 MB".
pub fn size_str(bytes: u64) -> String {
    let b = bytes as f64;
    if b >= 1024f64.powi(4) {
        format!("{:.2} TB", b / 1024f64.powi(4))
    } else if b >= 10.0 * 1024f64.powi(3) {
        format!("{:.0} GB", b / 1024f64.powi(3))
    } else if b >= 1024f64.powi(3) {
        format!("{:.1} GB", b / 1024f64.powi(3))
    } else {
        format!("{:.0} MB", b / 1024f64.powi(2))
    }
}

/// "charging", "plugged in", "full", "2h 05m", or nothing when Windows has no estimate yet.
pub fn battery_detail(b: &Battery) -> String {
    match (b.charging, b.plugged, b.secs_left) {
        (true, ..) => t("charging", "φορτίζει").into(),
        (_, true, _) if b.pct >= 100 => t("full", "πλήρης").into(),
        (_, true, _) => t("plugged in", "στο ρεύμα").into(),
        (_, false, Some(secs)) => format!("{}h {:02}m", secs / 3600, secs % 3600 / 60),
        (_, false, None) => String::new(),
    }
}

fn popup_row(p: &Painter, r: Rect, left: &str, right: &str, header: bool, pal: &Palette, k: f32) {
    let cy = r.center().y;
    if header {
        p.text(pos2(r.left() + 4.0 * k, cy), Align2::LEFT_CENTER, left, semibold(9.5 * k), with_alpha(pal.down, 0.95));
        p.text(pos2(r.right() - 4.0 * k, cy), Align2::RIGHT_CENTER, right, regular(9.5 * k), pal.dim);
    } else {
        p.text(pos2(r.left() + 4.0 * k, cy), Align2::LEFT_CENTER, truncate(left, 24), regular(11.0 * k), pal.text);
        p.text(pos2(r.right() - 4.0 * k, cy), Align2::RIGHT_CENTER, right, semibold(10.0 * k), pal.dim);
    }
}

/// A popup's content: the servers, the busiest programs, or the drives.
pub fn draw_popup(p: &Painter, rect: Rect, s: &Settings, hover: Hover, sys: &SysSnap, mons: &[MonState]) {
    let pal = s.palette();
    let bg = Settings { opacity: s.opacity.max(0.92), ..s.clone() };
    background(p, rect, &bg, &pal);
    let k = s.scale;
    let row = |i: usize| {
        Rect::from_min_size(
            pos2(rect.left() + LIST_PAD * k, rect.top() + (LIST_PAD + CHIP_H * i as f32) * k),
            vec2(rect.width() - LIST_PAD * 2.0 * k, CHIP_H * k),
        )
    };
    let programs = t("Top programs", "Κορυφαία προγράμματα");
    // One line when there is nothing to list: "…" while waiting, "—" when idle.
    let list = |title: &str, rows: Option<Vec<(String, String)>>| {
        popup_row(p, row(0), title, programs, true, &pal, k);
        match rows {
            None => popup_row(p, row(1), "…", "", false, &pal, k),
            Some(rows) if rows.is_empty() => popup_row(p, row(1), "—", "", false, &pal, k),
            Some(rows) => {
                for (i, (name, value)) in rows.iter().take(TOP_ROWS).enumerate() {
                    popup_row(p, row(i + 1), name, value, false, &pal, k);
                }
            }
        }
    };
    match hover {
        Hover::Servers => {
            for (i, cfg) in s.monitors.iter().enumerate() {
                let state = mons.iter().find(|m| m.target.trim() == cfg.target.trim());
                server_chip(p, row(i), &cfg.name, state, &pal, k);
            }
        }
        Hover::Cpu => list("CPU", sys.top.as_ref().map(|t| t.cpu.iter().map(|(n, c)| (n.clone(), format!("{c:.1}%"))).collect())),
        Hover::Ram => list("RAM", sys.top.as_ref().map(|t| t.ram.iter().map(|(n, m)| (n.clone(), size_str(*m))).collect())),
        Hover::Gpu => list("GPU", sys.top.as_ref().map(|t| t.gpu.iter().map(|(n, g)| (n.clone(), format!("{g:.0}%"))).collect())),
        Hover::Net => {
            let rate = |v: f64| {
                let (n, u) = fmt_rate(v, s.units);
                format!("{n} {u}")
            };
            popup_row(p, row(0), t("NETWORK", "ΔΙΚΤΥΟ"), programs, true, &pal, k);
            let progs = sys.top.as_ref().map(|t| t.net.clone());
            match progs {
                _ if !sys.sensor_live => popup_row(p, row(1), t("Needs Rigvane Sensor", "Χρειάζεται το Rigvane Sensor"), "", false, &pal, k),
                None => popup_row(p, row(1), "…", "", false, &pal, k),
                Some(v) if v.is_empty() => popup_row(p, row(1), "—", "", false, &pal, k),
                Some(v) => {
                    for (i, (name, down, up)) in v.iter().take(NET_ROWS).enumerate() {
                        popup_row(p, row(i + 1), name, &format!("↓ {}  ↑ {}", rate(*down as f64), rate(*up as f64)), false, &pal, k);
                    }
                }
            }
            let last = match s.speed_tests.last() {
                Some(r) => format!("↓ {}  ↑ {}  ·  {:.0} ms", rate(r.down), rate(r.up), r.ping_ms),
                None => t("not run yet", "δεν έχει γίνει").into(),
            };
            popup_row(p, row(1 + NET_ROWS), t("Speed test", "Τεστ ταχύτητας"), &last, false, &pal, k);
        }
        Hover::Disk => {
            let rate = |v: f64| {
                let (n, u) = fmt_rate(v, Units::Bytes);
                format!("{n} {u}")
            };
            let speed = format!("{} {}  ·  {} {}", t("Read", "Ανάγν."), rate(sys.disk_read), t("Write", "Εγγρ."), rate(sys.disk_write));
            popup_row(p, row(0), t("DISKS", "ΔΙΣΚΟΙ"), &speed, true, &pal, k);
            for (i, d) in sys.disks.iter().enumerate() {
                let text = t("{a} free of {b}", "{a} ελεύθερα από {b}").replace("{a}", &size_str(d.free)).replace("{b}", &size_str(d.total));
                popup_row(p, row(i + 1), &d.mount, &text, false, &pal, k);
            }
        }
    }
}

// ------------------------------------------------------------------ main draw

pub fn draw(p: &Painter, rect: Rect, s: &Settings, d: &Data) {
    let pal = s.palette();
    let k = s.scale;
    let sh = show(s, d);
    background(p, rect, s, &pal);

    match s.style {
        Style::Minimal | Style::Strip => {
            let strip = s.style == Style::Strip;
            let cy = rect.center().y;
            let size = if strip { 12.5 } else { 14.0 } * k;
            for (i, (it, x)) in inline_layout(rect, s, &sh).into_iter().enumerate() {
                if i > 0 {
                    sep(p, x - GAP * k / 2.0, rect, &pal, if strip { 4.0 * k } else { 7.0 * k });
                }
                inline_item(p, x, cy, it, d, s, &sh, &pal, size);
                if strip && it == Item::Up {
                    let gx = x + (inline_width(it, &sh) + GAP * 0.5) * k;
                    let g = Rect::from_min_max(pos2(gx, rect.top() + 5.0 * k), pos2(gx + W_GRAPH * k, rect.bottom() - 5.0 * k));
                    graph(p, g, d.net, &pal);
                }
            }
            if strip && sh.net && s.show_totals {
                p.text(
                    pos2(rect.right() - (10.0 + gutter(s)) * k, cy),
                    Align2::RIGHT_CENTER,
                    format!("{} ↓ {}  ↑ {}", t("Total", "Σύνολο"), fmt_total(d.net.session_down), fmt_total(d.net.session_up)),
                    regular(10.0 * k),
                    pal.dim,
                );
            }
        }
        Style::Compact => {
            let pad = 11.0 * k;
            let right = rect.right() - pad - gutter(s) * k;
            for (i, it) in line_items(&sh).iter().enumerate() {
                let cy = rect.top() + 6.0 * k + ROW_H * k * (i as f32 + 0.5);
                match it {
                    Item::Down | Item::Up => {
                        let up = *it == Item::Up;
                        arrow(p, pos2(rect.left() + pad + 3.0 * k, cy), 9.0 * k, up, if up { pal.up } else { pal.down });
                        rate_text(p, pos2(right, cy), Align2::RIGHT_CENTER, if up { d.net.up } else { d.net.down }, s.units, 14.0 * k, &pal);
                    }
                    Item::Ping => {
                        let ms = d.ping.last;
                        p.text(pos2(rect.left() + pad, cy), Align2::LEFT_CENTER, "PING", semibold(10.0 * k), pal.dim);
                        let mut parts = vec![(ping_str(ms, d.ping.resolved), semibold(14.0 * k), ping_color(ms))];
                        if ms.is_some() {
                            parts.push((" ms".into(), regular(10.0 * k), pal.dim));
                        }
                        runs(p, pos2(right, cy), Align2::RIGHT_CENTER, &parts);
                    }
                    Item::Game => {
                        let g = d.sys.game.clone().unwrap_or_default();
                        p.text(pos2(rect.left() + pad, cy), Align2::LEFT_CENTER, "FPS", semibold(10.0 * k), pal.dim);
                        runs(p, pos2(right, cy), Align2::RIGHT_CENTER, &[(format!("1% {:.0}  ", g.low), regular(10.0 * k), pal.dim), (format!("{:.0}", g.fps), semibold(14.0 * k), fps_color(g.fps))]);
                    }
                    Item::Servers => {
                        let sm = servers(d.mons, s.monitors.len());
                        p.text(pos2(rect.left() + pad, cy), Align2::LEFT_CENTER, "SRV", semibold(10.0 * k), pal.dim);
                        let (txt, c) = if sm.down > 0 {
                            (format!("{} DOWN", sm.down), BAD)
                        } else {
                            (format!("{}/{}", sm.up, sm.total), if sm.up == sm.total { GOOD } else { pal.text })
                        };
                        runs(p, pos2(right, cy), Align2::RIGHT_CENTER, &[(txt, semibold(14.0 * k), c)]);
                    }
                    _ => {
                        let v = item_val(*it, d.sys, &pal);
                        p.text(pos2(rect.left() + pad, cy), Align2::LEFT_CENTER, &v.label, semibold(10.0 * k), v.color);
                        let mut parts = vec![
                            (pct_str(v.pct, d.sys.ready), semibold(14.0 * k), pal.text),
                            ("%".to_string(), regular(10.0 * k), pal.dim),
                        ];
                        if sh.temps && matches!(it, Item::Cpu | Item::Gpu) {
                            let (t, c) = match v.temp {
                                Some(t) => (format!("  {:.0}°", t), heat_color(t, &pal)),
                                None => ("  –°".into(), pal.dim),
                            };
                            parts.push((t, semibold(12.0 * k), c));
                        }
                        runs(p, pos2(right, cy), Align2::RIGHT_CENTER, &parts);
                    }
                }
            }
            draw_sound_rows(p, rect, s, &sh, &pal);
        }
        Style::Card => {
            let inner = rect.shrink(CARD_PAD * k);
            p.text(inner.left_top(), Align2::LEFT_TOP, "RIGVANE", semibold(9.5 * k), with_alpha(pal.dim, 0.9));
            let label_right = if s.taskmgr_button == TaskMgrButton::Always { inner.right() - 24.0 * k } else { inner.right() };
            let label = if sh.net { d.net.active_label.clone() } else { d.sys.cpu_name.clone() };
            p.text(pos2(label_right, inner.top()), Align2::RIGHT_TOP, truncate(&label, 28), regular(9.5 * k), with_alpha(pal.dim, 0.75));
            let mut y = inner.top() + CARD_HEADER * k;
            let mut sections = 0;

            if sh.net {
                let cy = y + CARD_NUMS * k / 2.0;
                let col_w = inner.width() / 2.0;
                for (i, (rate, up, col)) in [(d.net.down, false, pal.down), (d.net.up, true, pal.up)].into_iter().enumerate() {
                    let x = inner.left() + col_w * i as f32;
                    arrow(p, pos2(x + 5.0 * k, cy), 10.0 * k, up, col);
                    rate_text(p, pos2(x + 14.0 * k, cy), Align2::LEFT_CENTER, rate, s.units, 19.0 * k, &pal);
                }
                y += CARD_NUMS * k;
                let g = Rect::from_min_max(pos2(inner.left(), y + 4.0 * k), pos2(inner.right(), y + CARD_GRAPH * k - 2.0 * k));
                graph(p, g, d.net, &pal);
                y += CARD_GRAPH * k;
                if s.show_totals {
                    let ty = y + CARD_TOTALS * k / 2.0;
                    p.text(
                        pos2(inner.left(), ty),
                        Align2::LEFT_CENTER,
                        format!("{}  ↓ {}   ↑ {}", t("Total", "Σύνολο"), fmt_total(d.net.session_down), fmt_total(d.net.session_up)),
                        regular(10.0 * k),
                        pal.dim,
                    );
                    let (pk, pu) = fmt_rate(d.net.peak_down, s.units);
                    p.text(pos2(inner.right(), ty), Align2::RIGHT_CENTER, format!("Peak {pk} {pu}"), regular(10.0 * k), pal.dim);
                    y += CARD_TOTALS * k;
                }
                sections += 1;
            }

            let tiles = card_tiles(rect, s, &sh);
            if let Some((_, last)) = tiles.last() {
                for (it, r) in &tiles {
                    tile(p, *r, *it, d, &sh, &pal, k);
                }
                y = last.bottom();
                sections += 1;
            }

            if sh.servers {
                if sections > 0 {
                    y += 12.0 * k;
                }
                let cw = (inner.width() - TILE_GAP * k) / 2.0;
                for (i, cfg) in s.monitors.iter().enumerate() {
                    let state = d.mons.iter().find(|m| m.target.trim() == cfg.target.trim());
                    let col = (i % 2) as f32;
                    let row = (i / 2) as f32;
                    let r = Rect::from_min_size(
                        pos2(inner.left() + col * (cw + TILE_GAP * k), y + row * CHIP_H * k),
                        vec2(cw, CHIP_H * k),
                    );
                    server_chip(p, r, &cfg.name, state, &pal, k);
                }
            }
            draw_sound_rows(p, rect, s, &sh, &pal);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::probe::MonitorCfg;

    fn items(s: &Settings) -> (Vec<Item>, Vec<Item>) {
        let (net, ping) = (NetMonitor::new(), PingState::default());
        let sys = SysSnap { gpu: Some(Default::default()), ..SysSnap::default() };
        let sh = show(s, &Data { net: &net, sys: &sys, ping: &ping, mons: &[], audio: None });
        (line_items(&sh), tile_items(&sh))
    }

    #[test]
    fn watts_never_share_the_corner_with_the_temperature() {
        // Temperatures on: the corner holds the temperature, or "–°C" when it is
        // unknown, so the watts go beside the value in both cases.
        assert_eq!(cell_detail(Item::Cpu, true), Some(DetailAt::Middle));
        assert_eq!(cell_detail(Item::Gpu, true), Some(DetailAt::Middle));
        // Temperatures off: the corner is free.
        assert_eq!(cell_detail(Item::Cpu, false), Some(DetailAt::Corner));
        assert_eq!(cell_detail(Item::Ram, true), Some(DetailAt::Middle));
        assert_eq!(cell_detail(Item::Ping, true), None);
    }
    #[test]
    fn every_drive_gets_its_own_item_unless_hidden() {
        let (net, ping) = (NetMonitor::new(), PingState::default());
        let sys = sys_with_everything(); // C: and D:
        let pal = Settings::default().palette();
        let both = Settings::default();
        let sh = show(&both, &Data { net: &net, sys: &sys, ping: &ping, mons: &[], audio: None });
        let disks = |v: Vec<Item>| v.into_iter().filter(|i| matches!(i, Item::Disk(_))).collect::<Vec<_>>();
        assert!(disks(line_items(&sh)) == [Item::Disk(0), Item::Disk(1)]);
        assert!(disks(tile_items(&sh)) == [Item::Disk(0), Item::Disk(1)]);
        assert_eq!((item_val(Item::Disk(0), &sys, &pal).label, item_val(Item::Disk(1), &sys, &pal).label), ("C:".to_string(), "D:".to_string()));
        assert_eq!(item_val(Item::Disk(1), &sys, &pal).pct.map(|p| p.round()), Some(100.0));
        let one = Settings { hidden_disks: vec!["c:".into()], ..Settings::default() };
        let sh = show(&one, &Data { net: &net, sys: &sys, ping: &ping, mons: &[], audio: None });
        assert!(disks(line_items(&sh)) == [Item::Disk(1)]);
        let none = Settings { hidden_disks: vec!["C:".into(), "D:".into()], ..Settings::default() };
        let sh = show(&none, &Data { net: &net, sys: &sys, ping: &ping, mons: &[], audio: None });
        assert!(disks(line_items(&sh)).is_empty() && disks(tile_items(&sh)).is_empty());
        // a drive that is gone (unplugged) does not break anything
        assert_eq!(item_val(Item::Disk(9), &sys, &pal).pct, None);
    }
    #[test]
    fn built_in_order_is_unchanged() {
        let (line, tiles) = items(&Settings::default());
        assert!(line == [Item::Down, Item::Up, Item::Ping, Item::Cpu, Item::Gpu, Item::Ram]);
        assert!(tiles == [Item::Cpu, Item::Gpu, Item::Ram, Item::Vram, Item::Ping]);
    }
    #[test]
    fn the_users_order_applies_to_rows_and_tiles() {
        let s = Settings { order: vec![Metric::Ram, Metric::Ping, Metric::Net], order_card: vec![Metric::Vram, Metric::Ping], ..Settings::default() };
        let (line, tiles) = items(&s);
        assert!(line == [Item::Ram, Item::Ping, Item::Down, Item::Up, Item::Cpu, Item::Gpu]);
        assert!(tiles == [Item::Vram, Item::Ping, Item::Cpu, Item::Gpu, Item::Ram]);
    }

    fn with_servers(style: Style) -> Settings {
        Settings {
            style,
            show_monitors: true,
            monitors: vec![MonitorCfg { name: "a".into(), target: "example.com".into() }],
            ..Settings::default()
        }
    }

    fn sys_with_everything() -> SysSnap {
        SysSnap {
            gpu: Some(Default::default()),
            disks: vec![crate::sys::DiskSnap { mount: "C:".into(), total: 1000 << 30, free: 250 << 30 }, crate::sys::DiskSnap { mount: "D:".into(), total: 2000 << 30, free: 1 << 30 }],
            battery: Some(Battery { pct: 80, secs_left: Some(7500), ..Battery::default() }),
            ready: true,
            ..SysSnap::default()
        }
    }

    #[test]
    fn hover_areas_sit_inside_the_widget() {
        let (net, sys, ping) = (NetMonitor::new(), sys_with_everything(), PingState::default());
        let d = Data { net: &net, sys: &sys, ping: &ping, mons: &[], audio: None };
        for style in Style::ALL {
            let s = with_servers(style);
            let rect = Rect::from_min_size(Pos2::ZERO, size(&s, &d));
            let areas = hover_areas(rect, &s, &d);
            for want in [Hover::Cpu, Hover::Ram, Hover::Gpu, Hover::Disk] {
                assert!(areas.iter().any(|(h, _)| *h == want), "{style:?}: no {want:?}");
            }
            for (h, r) in &areas {
                assert!(rect.expand(1.0).contains_rect(*r), "{style:?} {h:?}: {r:?} not in {rect:?}");
                assert!(r.width() > 20.0 && r.height() > 10.0);
                assert_eq!(hover_at(rect, &s, &d, r.center()).map(|(h, _)| h), Some(*h), "{style:?}");
            }
        }
    }

    fn mixer_view(playing: usize) -> crate::audio::View {
        use crate::audio::{Program, View, SYSTEM};
        let p = |key: String, playing: bool| Program { name: key.clone(), key, volume: 0.5, muted: false, peak: 0.2, playing };
        let mut programs: Vec<Program> = (0..playing).map(|i| p(format!("app{i}.exe"), true)).collect();
        programs.push(p("quiet.exe".into(), false));
        programs.push(p(SYSTEM.into(), false));
        View { ready: true, device: "Headphones (USB)".into(), master: 0.6, programs, ..View::default() }
    }
    fn with_sound(style: Style) -> Settings {
        Settings { style, show_sound: true, ..Settings::default() }
    }

    #[test]
    fn the_widget_mixer_is_off_unless_turned_on() {
        let (net, sys, ping) = (NetMonitor::new(), SysSnap::default(), PingState::default());
        let view = mixer_view(2);
        let with = Data { net: &net, sys: &sys, ping: &ping, mons: &[], audio: Some(&view) };
        let without = Data { net: &net, sys: &sys, ping: &ping, mons: &[], audio: None };
        for style in Style::ALL {
            let s = Settings { style, ..Settings::default() };
            assert_eq!(size(&s, &with), size(&s, &without), "{style:?}");
            assert!(sound_hits(Rect::from_min_size(Pos2::ZERO, size(&s, &with)), &s, &with).is_empty());
        }
    }

    #[test]
    fn the_mixer_rows_are_the_device_and_the_programs_playing() {
        use crate::audio::Target;
        let (net, sys, ping) = (NetMonitor::new(), SysSnap::default(), PingState::default());
        let view = mixer_view(2);
        let d = Data { net: &net, sys: &sys, ping: &ping, mons: &[], audio: Some(&view) };
        let off = Data { audio: None, ..Data { net: &net, sys: &sys, ping: &ping, mons: &[], audio: None } };
        for style in [Style::Card, Style::Compact] {
            let s = with_sound(style);
            let rect = Rect::from_min_size(Pos2::ZERO, size(&s, &d));
            assert!(rect.height() > size(&s, &off).y, "{style:?}: room for the rows");
            let hits = sound_hits(rect, &s, &d);
            let targets: Vec<Target> = hits.iter().map(|h| h.target.clone()).collect();
            assert_eq!(targets, [Target::Master, Target::Program("app0.exe".into()), Target::Program("app1.exe".into())], "{style:?}");
            assert_eq!((hits[0].volume, hits[1].volume), (0.6, 0.5));
            for h in &hits {
                assert!(rect.expand(1.0).contains_rect(h.row), "{style:?}: {:?} not in {rect:?}", h.row);
                assert!(h.row.contains_rect(h.icon) && h.row.expand(1.0).contains_rect(h.bar), "{style:?}");
                assert!(h.icon.right() <= h.bar.left(), "{style:?}: the speaker comes first");
                assert!(h.bar.width() > 20.0, "{style:?}: a bar to click");
            }
            for w in hits.windows(2) {
                assert!(w[0].row.bottom() <= w[1].row.top() + 0.5, "{style:?}: rows do not overlap");
            }
        }
    }

    #[test]
    fn the_widget_lists_five_programs_at_most() {
        let (net, sys, ping) = (NetMonitor::new(), SysSnap::default(), PingState::default());
        let view = mixer_view(8);
        let d = Data { net: &net, sys: &sys, ping: &ping, mons: &[], audio: Some(&view) };
        let s = with_sound(Style::Card);
        assert_eq!(sound_hits(Rect::from_min_size(Pos2::ZERO, size(&s, &d)), &s, &d).len(), 6);
    }

    #[test]
    fn the_one_line_styles_have_room_only_for_the_device() {
        use crate::audio::Target;
        let (net, sys, ping) = (NetMonitor::new(), SysSnap::default(), PingState::default());
        let view = mixer_view(3);
        let d = Data { net: &net, sys: &sys, ping: &ping, mons: &[], audio: Some(&view) };
        for style in [Style::Minimal, Style::Strip] {
            let s = with_sound(style);
            let rect = Rect::from_min_size(Pos2::ZERO, size(&s, &d));
            assert!(rect.width() > size(&Settings { show_sound: false, ..s.clone() }, &d).x, "{style:?}: wider");
            let hits = sound_hits(rect, &s, &d);
            assert_eq!(hits.len(), 1, "{style:?}");
            assert_eq!(hits[0].target, Target::Master);
            assert!(rect.expand(1.0).contains_rect(hits[0].row), "{style:?}");
            // and it does not open a popup
            assert!(hover_at(rect, &s, &d, hits[0].row.center()).is_none(), "{style:?}");
        }
    }

    #[test]
    fn no_rows_before_the_first_reading_or_without_a_device() {
        let (net, sys, ping) = (NetMonitor::new(), SysSnap::default(), PingState::default());
        for view in [crate::audio::View::default(), crate::audio::View { ready: true, no_device: true, ..crate::audio::View::default() }] {
            let d = Data { net: &net, sys: &sys, ping: &ping, mons: &[], audio: Some(&view) };
            for style in Style::ALL {
                let s = with_sound(style);
                assert!(sound_hits(Rect::from_min_size(Pos2::ZERO, size(&s, &d)), &s, &d).is_empty(), "{style:?}");
            }
        }
    }

    #[test]
    fn servers_popup_only_outside_the_card_style() {
        let (net, sys, ping) = (NetMonitor::new(), SysSnap::default(), PingState::default());
        let d = Data { net: &net, sys: &sys, ping: &ping, mons: &[], audio: None };
        let has = |s: &Settings| {
            let rect = Rect::from_min_size(Pos2::ZERO, size(s, &d));
            hover_areas(rect, s, &d).iter().any(|(h, _)| *h == Hover::Servers)
        };
        assert!(has(&with_servers(Style::Minimal)) && has(&with_servers(Style::Strip)) && has(&with_servers(Style::Compact)));
        assert!(!has(&with_servers(Style::Card)));
        assert!(!has(&Settings { monitors: Vec::new(), ..with_servers(Style::Minimal) }));
    }

    #[test]
    fn disk_and_battery_show_only_when_the_pc_has_them() {
        let (net, ping) = (NetMonitor::new(), PingState::default());
        let (bare, full) = (SysSnap::default(), sys_with_everything());
        let s = Settings::default();
        let rows = |sys: &SysSnap| line_items(&show(&s, &Data { net: &net, sys, ping: &ping, mons: &[], audio: None }));
        assert!(!rows(&bare).iter().any(|i| matches!(i, Item::Disk(_))) && !rows(&bare).contains(&Item::Battery));
        assert!(rows(&full).iter().any(|i| matches!(i, Item::Disk(_))) && rows(&full).contains(&Item::Battery));
        let off = Settings { show_disk: false, show_battery: false, ..Settings::default() };
        let hidden = line_items(&show(&off, &Data { net: &net, sys: &full, ping: &ping, mons: &[], audio: None }));
        assert!(!hidden.iter().any(|i| matches!(i, Item::Disk(_))) && !hidden.contains(&Item::Battery));
    }

    #[test]
    fn disk_and_battery_values() {
        let sys = sys_with_everything();
        let pal = Settings::default().theme.palette();
        let disk = item_val(Item::Disk(0), &sys, &pal);
        assert_eq!(disk.pct, Some(75.0));
        assert!(disk.detail.starts_with("250 GB"), "{}", disk.detail);
        let bat = item_val(Item::Battery, &sys, &pal);
        assert_eq!((bat.pct, bat.detail.as_str()), (Some(80.0), "2h 05m"));
    }

    #[test]
    fn battery_detail_texts() {
        crate::i18n::set(crate::i18n::Lang::En);
        let b = |pct, plugged, charging, secs_left| Battery { pct, plugged, charging, secs_left };
        assert_eq!(battery_detail(&b(100, true, false, None)), "full");
        assert_eq!(battery_detail(&b(40, true, true, None)), "charging");
        assert_eq!(battery_detail(&b(80, true, false, None)), "plugged in");
        assert_eq!(battery_detail(&b(40, false, false, None)), "");
        assert_eq!(battery_detail(&b(40, false, false, Some(59))), "0h 00m");
    }

    #[test]
    fn size_strings() {
        assert_eq!(size_str(512 << 20), "512 MB");
        assert_eq!(size_str(3 << 29), "1.5 GB");
        assert_eq!(size_str(931 << 30), "931 GB");
        assert_eq!(size_str(2 << 40), "2.00 TB");
    }

    #[test]
    fn popup_sizes() {
        let sys = sys_with_everything();
        let one = with_servers(Style::Minimal);
        let mut two = one.clone();
        two.monitors.push(MonitorCfg { name: "b".into(), target: "b.example".into() });
        assert!(popup_size(&two, Hover::Servers, &sys).y > popup_size(&one, Hover::Servers, &sys).y);
        // The list of programs keeps its height whatever is running.
        assert_eq!(popup_size(&one, Hover::Cpu, &sys), popup_size(&one, Hover::Gpu, &SysSnap::default()));
        assert!(popup_size(&one, Hover::Disk, &sys).y > popup_size(&one, Hover::Disk, &SysSnap::default()).y);
        let big = Settings { scale: 2.0, ..one.clone() };
        assert_eq!(popup_size(&big, Hover::Ram, &sys), popup_size(&one, Hover::Ram, &sys) * 2.0);
    }

    /// Where the widget writes text, drawn for real.
    fn text_rects(s: &Settings, d: &Data) -> (Rect, Vec<(String, Rect)>) {
        fn collect(shape: &egui::Shape, out: &mut Vec<(String, Rect)>) {
            match shape {
                egui::Shape::Text(t) => out.push((t.galley.text().to_string(), t.visual_bounding_rect())),
                egui::Shape::Vec(v) => v.iter().for_each(|s| collect(s, out)),
                _ => {}
            }
        }
        let ctx = egui::Context::default();
        crate::install_fonts(&ctx);
        let rect = Rect::from_min_size(pos2(0.0, 0.0), size(s, d));
        let input = egui::RawInput { screen_rect: Some(rect), ..Default::default() };
        let mut frame = ctx.run_ui(input, |ui| draw(ui.painter(), rect, s, d));
        frame.textures_delta.clear();
        let mut out = Vec::new();
        frame.shapes.iter().for_each(|c| collect(&c.shape, &mut out));
        (rect, out)
    }

    /// The button used to appear on hover, on top of the network's name or a value.
    #[test]
    fn the_task_manager_button_covers_no_text() {
        let mut net = NetMonitor::new();
        (net.down, net.up, net.active_label) = (36.6e6, 419e3, "Ethernet".into());
        let (sys, ping) = (sys_with_everything(), PingState::default());
        let d = Data { net: &net, sys: &sys, ping: &ping, mons: &[], audio: None };
        for style in [Style::Minimal, Style::Compact, Style::Card, Style::Strip] {
            for scale in [0.8, 1.0, 1.5] {
                // as saved by 2.1.1, which had it on hover unless changed
                let saved: Settings = ron::from_str("(taskmgr_button:Hover)").unwrap();
                let s = Settings { style, scale, show_totals: true, ..saved };
                let (rect, texts) = text_rects(&s, &d);
                let button = taskmgr_rect(rect, &s).expect("the button shows");
                assert!(rect.contains_rect(button) && texts.len() > 5);
                for (text, r) in texts {
                    assert!(!r.intersects(button), "{style:?} at {scale}: the button covers {text:?}");
                }
            }
        }
    }
}
