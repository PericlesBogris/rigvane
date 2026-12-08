//! Send to PC in the app: starts and stops the link with the setting, sends
//! what is on the clipboard when the shortcut is pressed, and says what happened.

use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use global_hotkey::hotkey::HotKey;
use global_hotkey::GlobalHotKeyManager;

use crate::i18n::t;
use crate::net::{fmt_rate, fmt_total};
use crate::settings::Units;
use crate::share::{clip, Clip, ClipKind, Host, Node, Notice, SendError, ShareSettings, Snapshot, Stop, Transfer, Why};
use crate::{notify, platform};

/// What the user asks for on the page.
pub enum Cmd {
    ShowCode,
    HideCode,
    Look,
    Pair(SocketAddr, String),
    Forget,
    Cancel(String),
    Resume(String),
    PickFolder,
    OpenFolder,
}

/// What the page shows.
#[derive(Clone, Default)]
pub struct View {
    pub snap: Snapshot,
    /// Why it could not start.
    pub error: Option<String>,
    /// Another program has the shortcut.
    pub taken: bool,
    /// Windows has this network as a public one.
    pub public: bool,
}

pub struct ShareApp {
    node: Option<Arc<Node>>,
    /// The port in use, or tried last.
    port: u16,
    /// The port in the settings, and since when: it changes while it is typed.
    wanted: (u16, Instant),
    tried: Option<Instant>,
    hotkey: Option<HotKey>,
    hotkey_tried: Option<(HotKey, Instant)>,
    folder: String,
    full_speed: bool,
    flag: Option<platform::TransferFlag>,
    keys: Arc<Mutex<String>>,
    picked: Arc<Mutex<Option<PathBuf>>>,
    public: Arc<AtomicBool>,
    asked: Option<Instant>,
    pub view: View,
}

const AGAIN: Duration = Duration::from_secs(10);

impl ShareApp {
    pub fn new(view: View) -> ShareApp {
        ShareApp { node: None, port: 0, wanted: (0, Instant::now()), tried: None, hotkey: None, hotkey_tried: None, folder: String::new(), full_speed: false, flag: None, keys: Default::default(), picked: Default::default(), public: Default::default(), asked: None, view }
    }

    /// Follow the settings, and put into them what changed here. `shown`: the
    /// page is open.
    pub fn sync(&mut self, s: &mut ShareSettings, hotkeys: Option<&GlobalHotKeyManager>, shown: bool) {
        if shown && s.on && self.asked.is_none_or(|t| t.elapsed() > Duration::from_secs(5)) {
            self.asked = Some(Instant::now());
            let public = self.public.clone();
            std::thread::spawn(move || public.store(platform::public_network() == Some(true), Ordering::Relaxed));
        }
        self.view.public = self.public.load(Ordering::Relaxed);
        self.sync_node(s);
        self.sync_hotkey(s, hotkeys);
        if let Some(p) = self.picked.lock().ok().and_then(|mut p| p.take()) {
            s.folder = p.display().to_string();
        }
        let Some(node) = &self.node else {
            self.view.snap = Snapshot::default();
            self.flag = None;
            return;
        };
        if let Some(p) = node.take_peer_change() {
            s.set_peer(p);
        }
        if self.folder != s.folder {
            self.folder = s.folder.clone();
            node.set_folder(s.folder());
        }
        if self.full_speed != s.full_speed {
            self.full_speed = s.full_speed;
            node.set_full_speed(s.full_speed);
        }
        self.view.snap = node.snapshot();
        match (node.busy(), self.flag.is_some()) {
            (true, false) => self.flag = Some(platform::TransferFlag::new()),
            (false, true) => self.flag = None,
            _ => {}
        }
    }

    fn sync_node(&mut self, s: &mut ShareSettings) {
        if self.wanted.0 != s.port {
            self.wanted = (s.port, Instant::now());
        }
        let new_port = s.port != self.port && self.wanted.1.elapsed() > Duration::from_secs(1);
        if !s.on || (self.node.is_some() && new_port) {
            if let Some(n) = self.node.take() {
                // (a pairing of the last moment)
                if let Some(p) = n.take_peer_change() {
                    s.set_peer(p);
                }
                n.stop();
            }
            self.view.error = None;
            self.tried = None;
        }
        let due = self.tried.is_none_or(|t| t.elapsed() > AGAIN || new_port);
        if !s.on || self.node.is_some() || !due {
            return;
        }
        self.tried = Some(Instant::now());
        self.port = s.port;
        self.folder = s.folder.clone();
        self.full_speed = s.full_speed;
        let host = Arc::new(AppHost { keys: self.keys.clone() });
        let started = s.config().ok_or_else(|| "BCryptGenRandom".to_string()).and_then(|c| Node::start(c, host).map_err(|e| e.to_string()));
        match started {
            Ok(n) => {
                self.node = Some(Arc::new(n));
                self.view.error = None;
            }
            Err(e) => self.view.error = Some(e),
        }
    }

    fn sync_hotkey(&mut self, s: &ShareSettings, hotkeys: Option<&GlobalHotKeyManager>) {
        let Some(m) = hotkeys else { return };
        let want = s.shortcut.hotkey().filter(|_| s.on);
        if self.hotkey != want {
            if let Some(old) = self.hotkey.take() {
                let _ = m.unregister(old);
            }
            match want {
                // another program may have it, and may let it go
                Some(k) if self.hotkey_tried.is_none_or(|(x, t)| x != k || t.elapsed() > AGAIN) => {
                    self.hotkey_tried = Some((k, Instant::now()));
                    self.hotkey = m.register(k).is_ok().then_some(k);
                }
                Some(_) => {}
                None => self.hotkey_tried = None,
            }
            if let Ok(mut k) = self.keys.lock() {
                *k = s.shortcut.parts().join("+");
            }
        }
        self.view.taken = want.is_some() && self.hotkey.is_none();
    }

    /// Whether this is the shortcut.
    pub fn is_hotkey(&self, id: u32) -> bool {
        self.hotkey.is_some_and(|k| k.id() == id)
    }

    /// Send what is on the clipboard.
    pub fn send(&self) {
        let Some(node) = self.node.clone() else {
            let why = self.view.error.clone().unwrap_or_default();
            return notify::toast(t("Send to PC could not start", "Η αποστολή σε PC δεν μπόρεσε να ξεκινήσει"), &why);
        };
        // (the program that has the contents may take its time)
        std::thread::spawn(move || match clip::read() {
            Some(clip::Content::Files(f)) => node.send_files(f),
            Some(clip::Content::Clip(c)) => node.send_clip(c),
            Some(clip::Content::TooBig) => toast(&Notice::TooBig, ""),
            None => notify::toast(t("Nothing to send", "Δεν υπάρχει κάτι για αποστολή"), t("Copy text, a picture or files first.", "Αντίγραψε πρώτα κείμενο, εικόνα ή αρχεία.")),
        });
    }

    pub fn act(&self, c: Cmd, s: &ShareSettings) {
        match (c, &self.node) {
            (Cmd::PickFolder, _) => {
                let (picked, now) = (self.picked.clone(), s.folder());
                let owner = platform::own_window(t("Rigvane · Settings", "Rigvane · Ρυθμίσεις"));
                std::thread::spawn(move || {
                    if let Some(p) = platform::pick_folder(&now, owner) {
                        if let Ok(mut slot) = picked.lock() {
                            *slot = Some(p);
                        }
                    }
                });
            }
            (Cmd::OpenFolder, _) => {
                let p = s.folder();
                let _ = std::fs::create_dir_all(&p);
                platform::open_folder(&p);
            }
            (_, None) => {}
            (Cmd::ShowCode, Some(n)) => n.show_code(),
            (Cmd::HideCode, Some(n)) => n.hide_code(),
            (Cmd::Look, Some(n)) => n.look(),
            (Cmd::Pair(a, code), Some(n)) => n.pair_with(a, &code),
            (Cmd::Forget, Some(n)) => n.forget(),
            (Cmd::Cancel(id), Some(n)) => n.cancel(&id),
            (Cmd::Resume(id), Some(n)) => n.resume(&id),
        }
    }

    /// Files are on their way.
    pub fn busy(&self) -> bool {
        self.node.as_ref().is_some_and(|n| n.busy())
    }

    /// The end of the program: everything is on disk to go on later.
    pub fn stop(&mut self) {
        if let Some(n) = self.node.take() {
            n.stop();
        }
    }

    /// A line for the tray.
    pub fn tooltip(&self) -> Option<String> {
        let s = &self.view.snap;
        let (arrow, tr) = s.sending.as_ref().map(|x| ("→", x)).or(s.receiving.as_ref().map(|x| ("←", x)))?;
        let name = short(&tr.first, 24);
        let (v, u) = fmt_rate(tr.speed, Units::Bytes);
        Some(format!("{arrow} {name} {:.0}% · {v} {u}", percent(tr) * 100.0))
    }
}

/// The question before Rigvane ends during a transfer.
pub fn quit_question() -> &'static str {
    t("Files are on their way to or from your other PC. Quit anyway? They can go on later.", "Μεταφέρονται αρχεία από ή προς το άλλο σου PC. Να κλείσει έτσι κι αλλιώς; Θα μπορούν να συνεχίσουν αργότερα.")
}

// ------------------------------------------------------------------ texts

/// How much of it is done, from 0 to 1.
pub fn percent(tr: &Transfer) -> f32 {
    if tr.bytes == 0 {
        return 0.0;
    }
    (tr.done as f64 / tr.bytes as f64).clamp(0.0, 1.0) as f32
}

/// A long name without its middle: the end tells what kind of file it is.
pub fn short(name: &str, most: usize) -> String {
    let n = name.chars().count();
    if n <= most {
        return name.into();
    }
    let end = most / 3;
    let head: String = name.chars().take(most - end - 1).collect();
    format!("{}…{}", head.trim_end(), name.chars().skip(n - end).collect::<String>())
}

/// "holiday.mp4 and 2 more".
pub fn label(first: &str, more: usize) -> String {
    match more {
        0 => first.to_string(),
        n => t("{file} and {n} more", "{file} και {n} ακόμα").replace("{n}", &n.to_string()).replace("{file}", first),
    }
}

/// "12.40 GB of 50.10 GB · 108 MB/s · 6 min left".
pub fn progress(tr: &Transfer, linked: bool) -> String {
    let mut s = t("{done} of {all}", "{done} από {all}").replace("{done}", &fmt_total(tr.done)).replace("{all}", &fmt_total(tr.bytes));
    let more = if !linked {
        t("waiting for the connection", "αναμονή για τη σύνδεση").to_string()
    } else if tr.checking {
        t("checking what is already there", "έλεγχος όσων υπάρχουν ήδη").to_string()
    } else if tr.speed >= 1.0 {
        let (v, u) = fmt_rate(tr.speed, Units::Bytes);
        format!("{v} {u} · {}", time_left(tr.bytes.saturating_sub(tr.done) as f64 / tr.speed))
    } else {
        return s;
    };
    s += " · ";
    s + &more
}

fn time_left(secs: f64) -> String {
    let s = secs.clamp(1.0, 1e7).ceil() as u64;
    if s < 60 {
        t("{n} s left", "απομένουν {n} δ.").replace("{n}", &s.to_string())
    } else if s < 3600 {
        t("{n} min left", "απομένουν {n} λεπτά").replace("{n}", &s.div_ceil(60).to_string())
    } else {
        t("{h} h {m} min left", "απομένουν {h} ώρ. {m} λεπτά").replace("{h}", &(s / 3600).to_string()).replace("{m}", &(s % 3600 / 60).to_string())
    }
}

fn send_error(e: &SendError) -> String {
    match e {
        SendError::Nothing => t("Only links were copied, and links are not sent.", "Αντιγράφηκαν μόνο σύνδεσμοι, και οι σύνδεσμοι δεν στέλνονται.").into(),
        SendError::TooMany => t("More than a million files.", "Πάνω από ένα εκατομμύριο αρχεία.").into(),
        SendError::BadName(n) => t("This name cannot be sent: {file}", "Αυτό το όνομα δεν μπορεί να σταλεί: {file}").replace("{file}", n),
        SendError::Read { name, why } => t("{file} could not be read: {why}", "Το {file} δεν μπόρεσε να διαβαστεί: {why}").replace("{why}", why).replace("{file}", name),
        SendError::Changing(n) => t("{file} keeps changing. Close the program that writes to it.", "Το {file} αλλάζει συνεχώς. Κλείσε το πρόγραμμα που γράφει σε αυτό.").replace("{file}", n),
        SendError::Stopped => String::new(),
    }
}

pub fn stop_reason(s: &Stop) -> String {
    match s {
        Stop::Here(e) => send_error(e),
        Stop::There(Why::NoSpace { need, free }) => {
            t("Not enough space on the other PC: {need} needed, {free} free.", "Δεν φτάνει ο χώρος στο άλλο PC: χρειάζονται {need}, ελεύθερα {free}.").replace("{need}", &fmt_total(*need)).replace("{free}", &fmt_total(*free))
        }
        Stop::There(Why::BadName) => t("The other PC cannot take one of the names.", "Το άλλο PC δεν δέχεται ένα από τα ονόματα.").into(),
        Stop::There(Why::Unknown) => t("The other PC no longer has the first part. Copy and send it again.", "Το άλλο PC δεν έχει πια το πρώτο κομμάτι. Αντίγραψέ το και στείλ' το ξανά.").into(),
        Stop::There(Why::Damaged) => t("It did not arrive intact.", "Δεν έφτασε ακέραιο.").into(),
        Stop::There(Why::Disk(e)) => t("The other PC could not write it: {why}", "Το άλλο PC δεν μπόρεσε να το γράψει: {why}").replace("{why}", e),
    }
}

fn toast(n: &Notice, keys: &str) {
    let (title, body) = texts(n, keys);
    notify::toast(&title, &body);
}

/// Title and text of a notification.
fn texts(n: &Notice, keys: &str) -> (String, String) {
    let to = |s: &str, peer: &str| s.replace("{pc}", peer);
    match n {
        Notice::NoPeer => (t("No PC is connected yet", "Δεν έχει συνδεθεί ακόμα άλλο PC").into(), t("Open Settings → Send to PC.", "Άνοιξε τις Ρυθμίσεις → Αποστολή σε PC.").into()),
        Notice::NotFound { peer } => (to(t("{pc} was not found", "Το {pc} δεν βρέθηκε"), peer), t("Is it on, with Rigvane running, on the same network?", "Είναι ανοιχτό, με το Rigvane να τρέχει, στο ίδιο δίκτυο;").into()),
        Notice::TooBig => (t("This is too big to paste", "Είναι πολύ μεγάλο για επικόλληση").into(), t("Save it as a file, then copy and send the file.", "Αποθήκευσέ το σε αρχείο και μετά αντίγραψε και στείλε το αρχείο.").into()),
        Notice::TooManyWaiting => (t("Too many files are waiting", "Περιμένουν πολλά αρχεία").into(), t("Try again when some have been sent.", "Δοκίμασε ξανά όταν σταλούν μερικά.").into()),
        Notice::ClipSent { peer, kind } => {
            let title = match kind {
                ClipKind::Text => t("Text sent to {pc}", "Το κείμενο στάλθηκε στο {pc}"),
                ClipKind::Picture => t("Picture sent to {pc}", "Η εικόνα στάλθηκε στο {pc}"),
            };
            (to(title, peer), t("It is ready to paste there.", "Είναι έτοιμο για επικόλληση εκεί.").into())
        }
        Notice::ClipFailed { peer } => (to(t("{pc} could not take it", "Το {pc} δεν μπόρεσε να το πάρει"), peer), t("Another program is using its clipboard. Try again.", "Ένα άλλο πρόγραμμα χρησιμοποιεί το πρόχειρό του. Δοκίμασε ξανά.").into()),
        Notice::ClipIn { peer, kind } => {
            let title = match kind {
                ClipKind::Text => t("Text from {pc}", "Κείμενο από το {pc}"),
                ClipKind::Picture => t("Picture from {pc}", "Εικόνα από το {pc}"),
            };
            (to(title, peer), t("Ready to paste.", "Έτοιμο για επικόλληση.").into())
        }
        Notice::Sending { peer, first, more } => (to(t("Sending to {pc}", "Αποστολή στο {pc}"), peer), label(first, *more)),
        Notice::FilesSent { peer, first, more, left } => {
            let mut body = label(first, *more);
            if let Some((file, n)) = left {
                body += "\n";
                body += &t("Left out, could not be read: {file}", "Έμεινε έξω, δεν διαβάζεται: {file}").replace("{file}", &label(file, *n));
            }
            (to(t("Sent to {pc}", "Στάλθηκε στο {pc}"), peer), body)
        }
        Notice::FilesIn { peer, roots, clipboard, .. } => {
            let first = roots.first().map(|p| p.as_path()).unwrap_or(Path::new(""));
            let name = label(&first.file_name().unwrap_or_default().to_string_lossy(), roots.len().saturating_sub(1));
            let folder = first.parent().map(|p| p.display().to_string()).unwrap_or_default();
            let place = if *clipboard { t("Ready to paste, and in {folder}", "Έτοιμα για επικόλληση, και στον φάκελο {folder}") } else { t("In {folder}", "Στον φάκελο {folder}") };
            (to(t("Files from {pc}", "Αρχεία από το {pc}"), peer), format!("{name}\n{}", place.replace("{folder}", &folder)))
        }
        Notice::CouldNotSend(e) => (t("Could not send", "Δεν στάλθηκε").into(), send_error(e)),
        Notice::Stopped { first, more, why } => (t("Sending stopped", "Η αποστολή σταμάτησε").into(), format!("{}\n{}", label(first, *more), stop_reason(why))),
        Notice::Cancelled { peer, first, more } => (to(t("Cancelled on {pc}", "Ακυρώθηκε στο {pc}"), peer), label(first, *more)),
        Notice::Paired { peer } => (to(t("Connected to {pc}", "Συνδέθηκε με το {pc}"), peer), t("Copy something and press {keys}.", "Αντίγραψε κάτι και πάτα {keys}.").replace("{keys}", keys)),
        Notice::Forgotten { peer } => (to(t("{pc} is no longer connected", "Το {pc} δεν είναι πια συνδεδεμένο"), peer), t("This PC was removed there.", "Αυτό το PC αφαιρέθηκε από εκεί.").into()),
    }
}

// ------------------------------------------------------------------ what the link needs

struct AppHost {
    /// The shortcut, as text.
    keys: Arc<Mutex<String>>,
}

impl Host for AppHost {
    fn put_clip(&self, c: Clip) -> bool {
        clip::write(&c)
    }
    fn put_files(&self, files: &[PathBuf]) -> bool {
        clip::write_files(files)
    }
    fn clip_stamp(&self) -> u32 {
        clip::stamp()
    }
    fn full_screen(&self) -> bool {
        platform::full_screen_app().is_some()
    }
    fn keep_awake(&self, on: bool) {
        platform::keep_awake(on);
    }
    fn notice(&self, n: Notice) {
        toast(&n, &self.keys.lock().map(|k| k.clone()).unwrap_or_default());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn progress_in_words() {
        let mut tr = Transfer { first: "a.mp4".into(), done: 1 << 30, bytes: 4 << 30, speed: (100 << 20) as f64, ..Default::default() };
        assert_eq!(progress(&tr, true), "1.00 GB of 4.00 GB · 100 MB/s · 31 s left");
        assert_eq!(progress(&tr, false), "1.00 GB of 4.00 GB · waiting for the connection");
        tr.checking = true;
        assert_eq!(progress(&tr, true), "1.00 GB of 4.00 GB · checking what is already there");
        assert_eq!((percent(&tr), percent(&Transfer::default())), (0.25, 0.0));
        assert_eq!((time_left(61.0), time_left(3700.0)), ("2 min left".into(), "1 h 1 min left".into()));
        assert_eq!((short("ταινία.mp4", 10), short("η μεγάλη ταινία.mp4", 12)), ("ταινία.mp4".into(), "η μεγάλ….mp4".into()));
        assert_eq!((label("a", 0), label("a", 2)), ("a".into(), "a and 2 more".into()));
    }

    #[test]
    fn a_notification_says_where_the_files_are() {
        let n = Notice::FilesIn { peer: "DESKTOP".into(), files: 5, roots: [r"D:\In\a.mp4", r"D:\In\b"].map(PathBuf::from).into(), clipboard: true };
        assert_eq!(texts(&n, ""), ("Files from DESKTOP".into(), "a.mp4 and 1 more\nReady to paste, and in D:\\In".into()));
        let n = Notice::Paired { peer: "LAPTOP".into() };
        assert_eq!(texts(&n, "Win+Alt+C"), ("Connected to LAPTOP".into(), "Copy something and press Win+Alt+C.".into()));
    }
}
