//! The receiving end of a transfer of files. Nothing the other PC says is
//! trusted to fit: names, lengths and order are checked.
//!
//! Each transfer has two files in the state folder: `in-<id>.json`, the list of
//! what will arrive, written once, and `in-<id>.log`, a line for each file that
//! began or ended. After a restart these two say where to go on.

use std::fs::{File, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, SystemTime};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::outgoing::MOST;
use super::wire::{Msg, Why, BLOCK};
use super::{crypto, disk, names};

/// The most text in the names of one transfer.
const MOST_NAMES: usize = 256 << 20;
/// Unfinished transfers are forgotten after this.
pub const KEPT: Duration = Duration::from_secs(7 * 24 * 3600);

#[derive(Clone, Serialize, Deserialize)]
struct Entry {
    path: Vec<String>,
    dir: bool,
    size: u64,
}

#[derive(Serialize, Deserialize)]
struct Record {
    id: String,
    /// The folder it arrives in.
    into: PathBuf,
    entries: Vec<Entry>,
    /// The copied folders, and what they are called here.
    folders: Vec<(String, String)>,
}

#[derive(Serialize, Deserialize)]
enum Line {
    Begin { index: usize, name: String, size: u64, mtime: i64 },
    End { index: usize, name: String },
    Skip { index: usize },
    All,
}

struct Pending {
    id: String,
    files: usize,
    names: usize,
    entries: Vec<Entry>,
    refused: Option<Why>,
}

/// The file that is arriving.
struct Part {
    file: File,
    path: PathBuf,
    /// What it will be called.
    name: String,
    size: u64,
    mtime: i64,
    mark: Option<String>,
    pos: u64,
    hash: Sha256,
    /// The end of the last whole block, to go on from after a break.
    safe: (u64, Sha256),
    /// What is there from an earlier run, until it has been read again.
    old: u64,
}

#[derive(PartialEq)]
enum Expect {
    /// `Offer` or `Again`, after a break.
    Nothing,
    /// The beginning of a file.
    Start,
    /// The contents of a file.
    Data,
    /// The file again from its beginning; what is on its way is skipped.
    Over,
}

struct Current {
    rec: Record,
    log: File,
    index: usize,
    /// Bytes of the entries before `index`, and of all.
    before: u64,
    bytes: u64,
    part: Option<Part>,
    /// How far an older part is to be read again for its hash.
    check: u64,
    expect: Expect,
    bad: u8,
    /// The copied files (not folders) that are here.
    landed: Vec<PathBuf>,
    /// How many files the other PC left out.
    skipped: usize,
    /// The first thing that was copied, and how many more.
    label: (String, usize),
    over: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Arrived {
    pub id: String,
    /// The files and folders that were copied, where they are now.
    pub roots: Vec<PathBuf>,
    pub files: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Progress {
    pub id: String,
    pub first: String,
    pub more: usize,
    pub done: u64,
    pub bytes: u64,
    pub checking: bool,
    /// False when the other PC has not gone on since a break.
    pub active: bool,
}

pub struct Intake {
    into: PathBuf,
    state: PathBuf,
    pending: Option<Pending>,
    current: Option<Current>,
    arrived: Option<Arrived>,
}

impl Intake {
    pub fn new(into: &Path, state: &Path) -> Intake {
        Intake { into: into.into(), state: state.into(), pending: None, current: None, arrived: None }
    }

    /// The folder for the next transfers.
    pub fn set_folder(&mut self, into: PathBuf) {
        self.into = into;
    }

    /// The connection was lost.
    pub fn disconnected(&mut self) {
        self.pending = None;
        if let Some(c) = &mut self.current {
            c.expect = Expect::Nothing;
            c.check = 0;
        }
    }

    /// What has arrived whole since the last call.
    pub fn arrived(&mut self) -> Option<Arrived> {
        self.arrived.take()
    }

    pub fn progress(&self) -> Option<Progress> {
        let c = self.current.as_ref().filter(|c| !c.over)?;
        let (first, more) = c.label.clone();
        Some(Progress { id: c.rec.id.clone(), first, more, done: c.before.saturating_add(c.part.as_ref().map_or(0, |p| p.pos.max(c.check))), bytes: c.bytes, checking: c.check > 0, active: c.expect != Expect::Nothing })
    }

    /// One message about files; gives the answers to it.
    pub fn on(&mut self, m: Msg) -> Vec<Msg> {
        match m {
            Msg::Offer { id, files, .. } => {
                let files = files as usize;
                let refused = (files == 0 || files > MOST || !good_id(&id)).then_some(Why::BadName);
                self.pending = Some(Pending { id, files, names: 0, entries: Vec::new(), refused });
                vec![]
            }
            Msg::Entry { path, dir, size, .. } => {
                if let Some(p) = self.pending.as_mut().filter(|p| p.refused.is_none()) {
                    p.names += path.iter().map(|n| n.len() + 32).sum::<usize>();
                    if p.entries.len() >= p.files || p.names > MOST_NAMES || !names::check_path(&path) {
                        p.refused = Some(Why::BadName);
                        p.entries = Vec::new();
                    } else {
                        p.entries.push(Entry { path, dir, size: if dir { 0 } else { size } });
                    }
                }
                vec![]
            }
            Msg::OfferEnd => {
                let Some(p) = self.pending.take() else { return vec![] };
                let id = p.id.clone();
                // (the answer to an earlier offer may have been lost)
                if good_id(&id) && self.record(&id).exists() {
                    return self.again(id);
                }
                match self.accept(p) {
                    Ok(c) => {
                        self.current = Some(c);
                        self.go_on()
                    }
                    Err(why) => vec![Msg::Refuse { id, why }],
                }
            }
            Msg::Again { id } => self.again(id),
            Msg::FileStart { index, offset, size, mtime, mark } => self.with(|c| c.start(index as usize, offset, size, mtime, mark)),
            Msg::Data(b) => self.with(|c| c.data(&b)),
            Msg::FileEnd { index, sha256 } => {
                let mut m = self.with(|c| c.end(index as usize, &sha256));
                m.extend(self.finish());
                m
            }
            Msg::Skip { index } => {
                let mut m = self.with(|c| c.skip(index as usize));
                m.extend(self.finish());
                m
            }
            Msg::Pause { id } => {
                if self.current.as_ref().is_some_and(|c| c.rec.id == id) {
                    self.disconnected();
                }
                vec![]
            }
            Msg::Cancel { id } => {
                self.cancel(&id);
                vec![]
            }
            _ => vec![],
        }
    }

    /// Whether `work` has something to do.
    pub fn busy(&self) -> bool {
        self.current.as_ref().is_some_and(|c| c.check > 0)
    }

    /// One small step of reading an older part again.
    pub fn work(&mut self) -> Vec<Msg> {
        self.with(|c| c.check_step())
    }

    fn with(&mut self, f: impl FnOnce(&mut Current) -> Result<Vec<Msg>, Why>) -> Vec<Msg> {
        let Some(c) = &mut self.current else { return vec![] };
        match f(c) {
            Ok(m) => m,
            Err(why) => {
                let id = c.rec.id.clone();
                if why == Why::Damaged {
                    c.drop_part();
                }
                // what is on disk stays, to go on later
                self.current = None;
                vec![Msg::Refuse { id, why }]
            }
        }
    }

    fn accept(&self, p: Pending) -> Result<Current, Why> {
        if let Some(why) = p.refused {
            return Err(why);
        }
        if p.entries.len() != p.files {
            return Err(Why::BadName);
        }
        std::fs::create_dir_all(&self.into).map_err(failed)?;
        let need = p.entries.iter().fold(0u64, |s, e| s.saturating_add(e.size));
        enough(&self.into, need)?;
        // a copied folder gets a name of its own once, for all that is in it
        let mut folders: Vec<(String, String)> = Vec::new();
        let mut seen = std::collections::HashSet::new();
        for e in &p.entries {
            let Some(root) = e.path.first().filter(|_| e.dir || e.path.len() > 1) else { continue };
            if seen.insert(root.clone()) {
                folders.push((root.clone(), new_folder(&self.into, root).map_err(failed)?));
            }
        }
        let rec = Record { id: p.id, into: self.into.clone(), entries: p.entries, folders };
        std::fs::create_dir_all(&self.state).and_then(|_| disk::save(&self.record(&rec.id), &rec)).map_err(failed)?;
        let log = open_log(&self.log(&rec.id)).map_err(failed)?;
        Ok(Current::new(rec, log))
    }

    fn again(&mut self, id: String) -> Vec<Msg> {
        self.pending = None;
        if self.current.as_ref().is_none_or(|c| c.rec.id != id) {
            self.current = None;
            match good_id(&id).then(|| self.load(&id)).flatten() {
                Some(c) => self.current = Some(c),
                None => return vec![Msg::Refuse { id, why: Why::Unknown }],
            }
        }
        self.go_on()
    }

    /// Says where to go on.
    fn go_on(&mut self) -> Vec<Msg> {
        let mut m = self.with(|c| c.go_on());
        m.extend(self.finish());
        m
    }

    fn finish(&mut self) -> Option<Msg> {
        let c = self.current.as_mut().filter(|c| c.index >= c.rec.entries.len())?;
        let id = c.rec.id.clone();
        if !c.over {
            c.over = true;
            c.note(&Line::All);
            let mut roots: Vec<PathBuf> = c.rec.folders.iter().map(|(_, n)| c.rec.into.join(n)).collect();
            roots.append(&mut c.landed);
            self.arrived = Some(Arrived { id: id.clone(), roots, files: c.rec.entries.iter().filter(|e| !e.dir).count().saturating_sub(c.skipped) });
        }
        Some(Msg::Done { id })
    }

    /// Ends a transfer for good. What has arrived whole stays.
    pub fn cancel(&mut self, id: &str) {
        if !good_id(id) {
            return;
        }
        if self.pending.as_ref().is_some_and(|p| p.id == id) {
            self.pending = None;
        }
        let here = self.current.take_if(|c| c.rec.id == id);
        if let Some(mut c) = here.or_else(|| self.load(id)) {
            c.drop_part();
        }
        let _ = std::fs::remove_file(self.record(id));
        let _ = std::fs::remove_file(self.log(id));
    }

    /// Ends the transfers that were left alone for a week, or all of them.
    pub fn clean(&mut self, all: bool) {
        let now = SystemTime::now();
        let old = |p: &Path| p.metadata().and_then(|m| m.modified()).is_ok_and(|t| now.duration_since(t).is_ok_and(|d| d > KEPT));
        let ids: Vec<String> = std::fs::read_dir(&self.state)
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|e| Some(e.file_name().to_str()?.strip_prefix("in-")?.strip_suffix(".json")?.to_string()))
            .filter(|id| good_id(id) && (all || (old(&self.record(id)) && (old(&self.log(id)) || !self.log(id).exists()))))
            .collect();
        for id in ids {
            self.cancel(&id);
        }
    }

    fn record(&self, id: &str) -> PathBuf {
        self.state.join(format!("in-{id}.json"))
    }

    fn log(&self, id: &str) -> PathBuf {
        self.state.join(format!("in-{id}.log"))
    }

    fn load(&self, id: &str) -> Option<Current> {
        let rec: Record = serde_json::from_slice(&std::fs::read(self.record(id)).ok()?).ok()?;
        let text = std::fs::read_to_string(self.log(id)).unwrap_or_default();
        let mut c = Current::new(rec, open_log(&self.log(id)).ok()?);
        // (the last line may have been cut by the break)
        let _ = c.log.write_all(b"\n");
        let mut begun = None;
        for l in text.lines().filter_map(|l| serde_json::from_str(l).ok()) {
            match l {
                Line::Begin { index, name, size, mtime } => begun = Some((index, name, size, mtime)),
                Line::End { index, name } => {
                    begun = None;
                    c.index = index + 1;
                    c.land(index, &name);
                }
                Line::Skip { index } => {
                    begun = None;
                    c.index = index + 1;
                    c.skipped += 1;
                    if let Some(e) = c.rec.entries.get_mut(index) {
                        e.size = 0;
                    }
                }
                Line::All => {
                    c.over = true;
                    c.index = c.rec.entries.len();
                }
            }
        }
        if let Some((index, name, size, mtime)) = begun {
            // (folders have no line of their own)
            c.index = index;
            if let Some(e) = c.rec.entries.get_mut(index) {
                e.size = size;
            }
            c.part = c.old_part(index, name, size, mtime);
        }
        c.count();
        Some(c)
    }
}

fn label(entries: &[Entry]) -> (String, usize) {
    let mut roots = 0;
    let mut last: Option<&String> = None;
    // (what belongs to one root comes in one piece)
    for e in entries {
        let r = e.path.first();
        if r != last {
            roots += 1;
            last = r;
        }
    }
    (entries.first().and_then(|e| e.path.first()).cloned().unwrap_or_default(), usize::max(roots, 1) - 1)
}

impl Current {
    fn new(rec: Record, log: File) -> Current {
        let mut c = Current { label: label(&rec.entries), skipped: 0, rec, log, index: 0, before: 0, bytes: 0, part: None, check: 0, expect: Expect::Nothing, bad: 0, landed: Vec::new(), over: false };
        c.count();
        c
    }

    fn count(&mut self) {
        let sum = |e: &[Entry]| e.iter().fold(0u64, |s, e| s.saturating_add(e.size));
        self.before = sum(self.rec.entries.get(..self.index).unwrap_or(&self.rec.entries));
        self.bytes = sum(&self.rec.entries);
    }

    fn note(&mut self, l: &Line) {
        if let Ok(mut s) = serde_json::to_string(l) {
            s.push('\n');
            let _ = self.log.write_all(s.as_bytes());
        }
    }

    /// The folder entry `index` goes in, and its name there.
    fn place(&self, index: usize) -> Option<(PathBuf, &str)> {
        let (name, dirs) = self.rec.entries.get(index)?.path.split_last()?;
        let mut p = self.rec.into.clone();
        if let Some((root, rest)) = dirs.split_first() {
            p.push(self.folder(root)?);
            p.extend(rest);
        }
        Some((p, name))
    }

    fn folder(&self, root: &str) -> Option<&str> {
        self.rec.folders.iter().find(|f| f.0 == root).map(|f| f.1.as_str())
    }

    fn land(&mut self, index: usize, name: &str) {
        if self.rec.entries.get(index).is_some_and(|e| e.path.len() == 1) {
            self.landed.push(self.rec.into.join(name));
        }
    }

    /// What is there of a file that was arriving when Rigvane ended.
    fn old_part(&self, index: usize, name: String, size: u64, mtime: i64) -> Option<Part> {
        if !names::check(&name) {
            return None;
        }
        let path = self.place(index)?.0.join(names::part(&name));
        let file = OpenOptions::new().read(true).write(true).open(&path).ok()?;
        let there = file.metadata().ok()?.len().min(size);
        Some(Part { file, path, name, size, mtime, mark: None, pos: 0, hash: Sha256::new(), safe: (0, Sha256::new()), old: there - there % BLOCK })
    }

    fn go_on(&mut self) -> Result<Vec<Msg>, Why> {
        self.folders_here()?;
        self.expect = Expect::Start;
        self.check = 0;
        let id = self.rec.id.clone();
        let there = self.part.as_ref().and_then(|p| p.file.metadata().ok()).map_or(0, |m| m.len());
        enough(&self.rec.into, self.bytes.saturating_sub(self.before).saturating_sub(there))?;
        let mut offset = 0;
        if let Some(p) = &mut self.part {
            if p.old > 0 {
                p.file.seek(SeekFrom::Start(0)).map_err(failed)?;
                (p.pos, p.hash) = (0, Sha256::new());
                self.check = p.old;
                offset = p.old;
            } else {
                p.go_back().map_err(failed)?;
                offset = p.pos;
            }
        }
        let mut m = vec![Msg::Resume { id: id.clone(), index: self.index as u32, offset }];
        if self.check == 0 {
            m.push(Msg::Ready { id });
        }
        Ok(m)
    }

    fn check_step(&mut self) -> Result<Vec<Msg>, Why> {
        let Some(p) = self.part.as_mut().filter(|_| self.check > 0) else { return Ok(vec![]) };
        let mut b = vec![0; BLOCK.min(self.check - p.pos.min(self.check)) as usize];
        p.file.read_exact(&mut b).map_err(failed)?;
        p.hash.update(&b);
        p.pos += b.len() as u64;
        if p.pos < self.check {
            return Ok(vec![]);
        }
        self.check = 0;
        p.old = 0;
        p.safe = (p.pos, p.hash.clone());
        p.go_back().map_err(failed)?;
        Ok(vec![Msg::Ready { id: self.rec.id.clone() }])
    }

    /// Make the folders that come before the next file.
    fn folders_here(&mut self) -> Result<(), Why> {
        while let Some(e) = self.rec.entries.get(self.index).filter(|e| e.dir) {
            let mut p = self.rec.into.clone();
            if let Some((root, rest)) = e.path.split_first() {
                p.push(self.folder(root).ok_or(Why::BadName)?);
                p.extend(rest);
            }
            std::fs::create_dir_all(&p).map_err(failed)?;
            self.index += 1;
        }
        Ok(())
    }

    fn start(&mut self, index: usize, offset: u64, size: u64, mtime: i64, mark: Option<String>) -> Result<Vec<Msg>, Why> {
        match self.expect {
            Expect::Nothing => return Ok(vec![]),
            Expect::Over if index != self.index || offset != 0 => return Ok(vec![]),
            _ => {}
        }
        if index != self.index || self.check > 0 || self.rec.entries.get(index).is_none_or(|e| e.dir) {
            return Err(Why::Damaged);
        }
        if offset > 0 {
            if self.part.as_ref().is_none_or(|p| (p.pos, p.size, p.mtime) != (offset, size, mtime)) {
                // it changed over there since
                self.expect = Expect::Over;
                return Ok(vec![Msg::FileBad { index: index as u32 }]);
            }
        } else {
            self.begin(index, size, mtime)?;
        }
        if let Some(p) = &mut self.part {
            p.mark = mark;
        }
        self.expect = Expect::Data;
        Ok(vec![])
    }

    /// The file does not come.
    fn skip(&mut self, index: usize) -> Result<Vec<Msg>, Why> {
        match self.expect {
            Expect::Nothing => return Ok(vec![]),
            Expect::Over if index != self.index => return Ok(vec![]),
            _ => {}
        }
        let entry = self.rec.entries.get_mut(index).filter(|e| index == self.index && self.check == 0 && !e.dir).ok_or(Why::Damaged)?;
        self.bytes = self.bytes.saturating_sub(std::mem::take(&mut entry.size));
        self.drop_part();
        self.note(&Line::Skip { index });
        self.skipped += 1;
        self.index += 1;
        self.bad = 0;
        self.expect = Expect::Start;
        self.folders_here()?;
        Ok(vec![])
    }

    /// A file from its beginning.
    fn begin(&mut self, index: usize, size: u64, mtime: i64) -> Result<(), Why> {
        if let Some(e) = self.rec.entries.get_mut(index).filter(|e| e.size != size) {
            let more = size > e.size;
            e.size = size;
            self.count();
            if more {
                enough(&self.rec.into, size)?;
            }
        }
        let (file, path, name) = match self.part.take() {
            Some(p) => (p.file, p.path, p.name),
            None => {
                let (dir, name) = self.place(index).ok_or(Why::BadName)?;
                std::fs::create_dir_all(&dir).map_err(failed)?;
                // two PCs may send the same name at once
                static NAMING: Mutex<()> = Mutex::new(());
                let _one = NAMING.lock().unwrap_or_else(|e| e.into_inner());
                let name = names::free(&dir, name).file_name().and_then(|n| n.to_str()).ok_or(Why::BadName)?.to_string();
                let path = dir.join(names::part(&name));
                let file = disk::in_order(OpenOptions::new().read(true).write(true).create_new(true)).open(&path).map_err(failed)?;
                (file, path, name)
            }
        };
        self.note(&Line::Begin { index, name: name.clone(), size, mtime });
        let mut p = Part { file, path, name, size, mtime, mark: None, pos: 0, hash: Sha256::new(), safe: (0, Sha256::new()), old: 0 };
        let back = p.go_back();
        self.part = Some(p);
        back.map_err(failed)
    }

    fn data(&mut self, b: &[u8]) -> Result<Vec<Msg>, Why> {
        let Some(p) = self.part.as_mut().filter(|_| self.expect == Expect::Data) else { return Ok(vec![]) };
        if b.len() as u64 > p.size - p.pos.min(p.size) {
            return Err(Why::Damaged);
        }
        if let Err(e) = p.file.write_all(b) {
            let need = self.bytes.saturating_sub(self.before).saturating_sub(p.pos);
            return Err(if e.kind() == io::ErrorKind::StorageFull { Why::NoSpace { need, free: disk::free_space(&self.rec.into).unwrap_or(0) } } else { failed(e) });
        }
        p.hash.update(b);
        p.pos += b.len() as u64;
        if p.pos % BLOCK == 0 {
            p.safe = (p.pos, p.hash.clone());
        }
        Ok(vec![])
    }

    fn end(&mut self, index: usize, sha256: &str) -> Result<Vec<Msg>, Why> {
        if self.expect != Expect::Data {
            return Ok(vec![]);
        }
        let Some(p) = self.part.take() else { return Ok(vec![]) };
        let whole = index == self.index && p.pos == p.size && crypto::unhex(sha256) == Some(p.hash.clone().finalize().into());
        if !whole {
            self.part = Some(p);
            self.bad += 1;
            if self.bad > 1 {
                return Err(Why::Damaged);
            }
            self.expect = Expect::Over;
            return Ok(vec![Msg::FileBad { index: self.index as u32 }]);
        }
        let wanted = self.place(index).map(|p| p.1.to_string()).unwrap_or_default();
        let name = p.land(&wanted).map_err(failed)?;
        self.note(&Line::End { index, name: name.clone() });
        self.land(index, &name);
        self.before = self.before.saturating_add(self.rec.entries.get(index).map_or(0, |e| e.size));
        self.index += 1;
        self.bad = 0;
        self.expect = Expect::Start;
        self.folders_here()?;
        Ok(vec![])
    }

    fn drop_part(&mut self) {
        if let Some(p) = self.part.take() {
            drop(p.file);
            let _ = std::fs::remove_file(&p.path);
        }
    }
}

impl Part {
    /// Back to the end of the last whole block.
    fn go_back(&mut self) -> io::Result<()> {
        (self.pos, self.hash) = self.safe.clone();
        self.file.set_len(self.pos)?;
        self.file.seek(SeekFrom::Start(self.pos)).map(|_| ())
    }

    /// The file is whole: give it its name. Gives that name.
    fn land(self, wanted: &str) -> io::Result<String> {
        if let Some(m) = &self.mark {
            disk::set_mark(&self.path, m);
        }
        disk::set_mtime(&self.file, self.mtime);
        drop(self.file);
        let dir = self.path.parent().unwrap_or(Path::new(""));
        let mut name = self.name;
        let mut tries = 0;
        loop {
            match disk::rename_new(&self.path, &dir.join(&name)) {
                Ok(()) => return Ok(name),
                Err(e) if tries >= 20 => return Err(e),
                // something took the name meanwhile
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
                    if let Some(n) = names::free(dir, wanted).file_name().and_then(|n| n.to_str()) {
                        name = n.to_string();
                    }
                }
                // a virus scanner may hold a new file for a moment
                Err(e) if busy(&e) => std::thread::sleep(Duration::from_millis(100)),
                Err(e) => return Err(e),
            }
            tries += 1;
        }
    }
}

/// Access denied, or a sharing or lock violation.
fn busy(e: &io::Error) -> bool {
    matches!(e.raw_os_error(), Some(5 | 32 | 33))
}

fn failed(e: io::Error) -> Why {
    Why::Disk(e.to_string())
}

fn enough(dir: &Path, need: u64) -> Result<(), Why> {
    match disk::free_space(dir) {
        Some(free) if free < need => Err(Why::NoSpace { need, free }),
        _ => Ok(()),
    }
}

/// The id becomes part of a file name.
fn good_id(id: &str) -> bool {
    id.len() == 32 && id.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

fn open_log(p: &Path) -> io::Result<File> {
    OpenOptions::new().create(true).append(true).open(p)
}

fn new_folder(into: &Path, name: &str) -> io::Result<String> {
    for _ in 0..20 {
        let p = names::free(into, name);
        match std::fs::create_dir(&p) {
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e),
            Ok(()) => return Ok(p.file_name().unwrap_or_default().to_string_lossy().into_owned()),
        }
    }
    Err(io::ErrorKind::AlreadyExists.into())
}

#[cfg(test)]
mod tests {
    use super::super::disk::Temp;
    use super::super::outgoing::{Job, Run, SendError, Step};
    use super::*;
    use std::sync::atomic::AtomicBool;

    struct Two {
        t: Temp,
        src: PathBuf,
        into: PathBuf,
        run: Option<Run>,
        intake: Intake,
        /// What the receiver said that was no part of the usual talk.
        said: Vec<Msg>,
    }

    fn noise(n: usize) -> Vec<u8> {
        let mut x = 0x9e37_79b9_u32;
        (0..n)
            .map(|_| {
                x ^= x << 13;
                x ^= x >> 17;
                x ^= x << 5;
                x as u8
            })
            .collect()
    }

    impl Two {
        fn new(name: &str) -> Two {
            let t = Temp::new(name);
            let (src, into) = (t.0.join("src"), t.0.join("into"));
            std::fs::create_dir_all(&src).unwrap();
            let intake = Intake::new(&into, &t.0.join("in-state"));
            std::fs::create_dir_all(t.0.join("out-state")).unwrap();
            Two { t, src, into, run: None, intake, said: vec![] }
        }

        fn put(&self, name: &str, b: &[u8]) -> PathBuf {
            let p = self.src.join(name);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(&p, b).unwrap();
            p
        }

        fn offer(&mut self, paths: &[PathBuf]) {
            let job = Job::collect(paths, &AtomicBool::new(false)).unwrap();
            let out = self.t.0.join("out-state");
            job.save(&out).unwrap();
            self.run = Some(Run::new(job, &out));
        }

        /// Both programs end and start again.
        fn restart(&mut self) {
            let out = self.t.0.join("out-state");
            self.run = Job::saved(&out).pop().map(|j| Run::new(j, &out));
            self.intake = Intake::new(&self.into, &self.t.0.join("in-state"));
        }

        fn answer(&mut self, m: Vec<Msg>) -> bool {
            let run = self.run.as_mut().unwrap();
            for m in m {
                match m {
                    Msg::Resume { index, offset, .. } => run.resume(index, offset),
                    Msg::Ready { .. } => run.ready(),
                    Msg::FileBad { index } => {
                        run.bad(index);
                        self.said.push(Msg::FileBad { index });
                    }
                    Msg::Done { .. } => return true,
                    m => {
                        self.said.push(m);
                        return true;
                    }
                }
            }
            false
        }

        /// Connect and move up to `most` messages; whether it came to an end.
        fn go(&mut self, most: usize) -> bool {
            self.go_with(most, |_, m| m)
        }

        fn go_with(&mut self, most: usize, mut on_the_way: impl FnMut(usize, Msg) -> Msg) -> bool {
            self.run.as_mut().unwrap().connected();
            let mut sent = 0;
            loop {
                let step = self.run.as_mut().unwrap().next().unwrap();
                let back = match step {
                    Step::Send(_) if sent == most => break,
                    Step::Send(m) => {
                        sent += 1;
                        self.intake.on(on_the_way(sent, m))
                    }
                    Step::Working => vec![],
                    Step::Wait => {
                        assert!(self.intake.busy(), "both wait");
                        self.intake.work()
                    }
                };
                if self.answer(back) {
                    return true;
                }
            }
            self.run.as_mut().unwrap().disconnected();
            self.intake.disconnected();
            false
        }

        fn whole(&mut self, paths: &[PathBuf]) -> Arrived {
            self.offer(paths);
            assert!(self.go(usize::MAX));
            assert_eq!(self.said, []);
            self.intake.arrived().unwrap()
        }

        fn parts(&self) -> usize {
            fn count(p: &Path) -> usize {
                let d = std::fs::read_dir(p).into_iter().flatten().flatten();
                d.map(|e| if e.path().is_dir() { count(&e.path()) } else { e.file_name().to_string_lossy().ends_with(".rigvane-part") as usize }).sum()
            }
            count(&self.into)
        }
    }

    const ID: &str = "00112233445566778899aabbccddeeff";

    #[test]
    fn a_file_arrives_the_same() {
        let mut t = Two::new("same");
        let b = noise(3 * 1024 * 1024 + 500_000);
        let p = t.put("Διακοπές.mp4", &b);
        disk::set_mtime(&OpenOptions::new().write(true).open(&p).unwrap(), 12_345_678_901_234_567);
        let a = t.whole(&[p]);
        let got = t.into.join("Διακοπές.mp4");
        assert_eq!((a.roots, a.files), (vec![got.clone()], 1));
        assert!(std::fs::read(&got).unwrap() == b);
        assert_eq!(disk::mtime(&got.metadata().unwrap()), 12_345_678_901_234_567);
        assert_eq!(t.parts(), 0);
    }

    #[test]
    fn a_folder_arrives_whole() {
        let mut t = Two::new("folder");
        for i in 0..2000 {
            t.put(&format!("φάκελος/{}/{i}.txt", i % 7), format!("{i}").as_bytes());
        }
        t.put("φάκελος/empty.txt", b"");
        std::fs::create_dir_all(t.src.join("φάκελος/nothing/here")).unwrap();
        let single = t.put("z.txt", b"z");
        let a = t.whole(&[t.src.join("φάκελος"), single]);
        assert_eq!((a.roots, a.files), (vec![t.into.join("φάκελος"), t.into.join("z.txt")], 2002));
        for i in 0..2000 {
            assert_eq!(std::fs::read_to_string(t.into.join(format!("φάκελος/{}/{i}.txt", i % 7))).unwrap(), format!("{i}"));
        }
        assert_eq!(t.into.join("φάκελος/empty.txt").metadata().unwrap().len(), 0);
        assert!(t.into.join("φάκελος/nothing/here").is_dir());
        // only folders
        std::fs::create_dir_all(t.src.join("e/f")).unwrap();
        assert_eq!(t.whole(&[t.src.join("e")]).files, 0);
        assert!(t.into.join("e/f").is_dir());
    }

    #[test]
    fn nothing_is_replaced() {
        let mut t = Two::new("replace");
        let p = t.put("a.txt", b"new");
        let d = t.put("d/x.txt", b"x").parent().unwrap().to_path_buf();
        t.whole(&[p.clone(), d.clone()]);
        std::fs::write(t.into.join("a.txt"), "mine").unwrap();
        let a = t.whole(&[p.clone(), d]);
        assert_eq!(a.roots, [t.into.join("d (2)"), t.into.join("a (2).txt")]);
        assert_eq!(std::fs::read(t.into.join("a.txt")).unwrap(), b"mine");
        // a name that is taken while the file is on its way
        t.offer(std::slice::from_ref(&p));
        let into = t.into.clone();
        assert!(t.go_with(usize::MAX, |_, m| {
            if matches!(m, Msg::FileEnd { .. }) {
                std::fs::write(into.join("a (3).txt"), "also mine").unwrap();
            }
            m
        }));
        assert_eq!(std::fs::read(t.into.join("a (3).txt")).unwrap(), b"also mine");
        assert_eq!(t.intake.arrived().unwrap().roots, [t.into.join("a (4).txt")]);
        // two of the same name from different folders
        let q = t.put("other/A.txt", b"q");
        t.into = t.t.0.join("into2");
        t.intake.set_folder(t.into.clone());
        assert_eq!(t.whole(&[p, q]).roots, [t.into.join("a.txt"), t.into.join("A (2).txt")]);
    }

    #[test]
    fn it_goes_on_from_every_break() {
        let b = noise(3 * 1024 * 1024 + 500_000);
        let mut cut = 0;
        for restart in [false, true] {
            for step in [1, 7] {
                // cut after `cut` messages, then go on
                cut = step;
                loop {
                    let mut t = Two::new("break");
                    let (p, q) = (t.put("big.bin", &b), t.put("d/small.txt", b"small"));
                    t.offer(&[p, q.parent().unwrap().into()]);
                    let over = t.go(cut);
                    if !over {
                        if restart {
                            t.restart();
                        }
                        let mut data = 0;
                        let ended = t.go_with(usize::MAX, |_, m| {
                            if let Msg::Data(d) = &m {
                                data += d.len();
                            }
                            m
                        });
                        assert!(ended && t.said.is_empty(), "cut {cut}: {:?}", t.said);
                        // no more than one block is sent twice
                        let before = cut.saturating_sub(6) * super::super::wire::CHUNK;
                        assert!(data <= b.len() + 5 + (1 << 20) - before.min(b.len()) + (1 << 20), "cut {cut}: {data} again");
                    }
                    assert!(std::fs::read(t.into.join("big.bin")).unwrap() == b, "cut {cut}");
                    assert_eq!(std::fs::read(t.into.join("d/small.txt")).unwrap(), b"small");
                    assert_eq!(t.intake.arrived().unwrap().roots.len(), 2);
                    assert_eq!((t.parts(), std::fs::read_dir(&t.into).unwrap().count()), (0, 2), "cut {cut}");
                    if over {
                        break;
                    }
                    cut += step * 2;
                }
            }
        }
        assert!(cut > 60);
    }

    #[test]
    fn many_breaks_in_a_row() {
        let mut t = Two::new("breaks");
        let b = noise(5 << 20);
        let p = t.put("big.bin", &b);
        t.offer(&[p]);
        let mut n = 0;
        while !t.go(25) {
            n += 1;
            assert!(n < 50);
            if n % 3 == 0 {
                t.restart();
            }
        }
        assert!(n > 3 && std::fs::read(t.into.join("big.bin")).unwrap() == b);
    }

    #[test]
    fn finished_files_are_not_sent_again_after_a_restart() {
        let mut t = Two::new("skip");
        let v: Vec<_> = (0..4).map(|i| t.put(&format!("{i}.txt"), b"abc")).collect();
        t.offer(&v);
        // offer (6), then two files of three messages
        assert!(!t.go(12));
        std::fs::remove_file(t.into.join("0.txt")).unwrap();
        t.restart();
        assert!(t.go(usize::MAX));
        assert!(!t.into.join("0.txt").exists() && t.into.join("3.txt").exists() && !t.into.join("1 (2).txt").exists());
    }

    #[test]
    fn a_lost_last_word_is_said_again() {
        let mut t = Two::new("last");
        let p = t.put("a.txt", b"a");
        t.offer(&[p]);
        assert!(t.go(usize::MAX));
        assert!(t.intake.arrived().is_some());
        for restart in [false, true] {
            if restart {
                t.restart();
            }
            assert!(t.go(usize::MAX));
            assert_eq!((t.intake.arrived(), &t.said[..]), (None, &[][..]));
        }
        assert_eq!(std::fs::read_dir(&t.into).unwrap().count(), 1);
    }

    #[test]
    fn a_changed_source_starts_over() {
        for restart in [false, true] {
            let mut t = Two::new("changed");
            let p = t.put("a.bin", &noise(3 << 20));
            t.offer(std::slice::from_ref(&p));
            assert!(!t.go(40));
            let new: Vec<u8> = noise(2 << 20).into_iter().rev().collect();
            std::fs::write(&p, &new).unwrap();
            if restart {
                t.restart();
            }
            assert!(t.go(usize::MAX));
            assert!(t.said.is_empty() && std::fs::read(t.into.join("a.bin")).unwrap() == new);
            assert_eq!(t.parts(), 0);
        }
    }

    #[test]
    fn a_change_the_receiver_never_heard_of() {
        let mut t = Two::new("unheard");
        let p = t.put("a.bin", &noise(3 << 20));
        t.offer(std::slice::from_ref(&p));
        assert!(!t.go(40));
        let new: Vec<u8> = noise(3 << 20).into_iter().rev().collect();
        std::fs::write(&p, &new).unwrap();
        // the message that says so gets lost
        assert!(!t.go(1));
        assert!(t.go(usize::MAX));
        assert!(std::fs::read(t.into.join("a.bin")).unwrap() == new);
    }

    #[test]
    fn a_source_that_shrinks_while_it_is_sent() {
        let mut t = Two::new("shrinks");
        let p = t.put("a.bin", &noise(3 << 20));
        t.offer(std::slice::from_ref(&p));
        assert!(t.go_with(usize::MAX, |n, m| {
            if n == 10 {
                OpenOptions::new().write(true).open(&p).unwrap().set_len(1 << 20).unwrap();
            }
            m
        }));
        assert_eq!(t.said, []);
        assert!(std::fs::read(t.into.join("a.bin")).unwrap() == noise(1 << 20));
    }

    #[test]
    fn a_damaged_part_is_sent_again() {
        let mut t = Two::new("damaged");
        let b = noise(3 << 20);
        let p = t.put("a.bin", &b);
        t.offer(&[p]);
        assert!(!t.go(40));
        t.restart();
        let part = t.into.join("a.bin.rigvane-part");
        let mut had = std::fs::read(&part).unwrap();
        had[1000] ^= 1;
        std::fs::write(&part, had).unwrap();
        assert!(t.go(usize::MAX));
        assert_eq!(t.said, [Msg::FileBad { index: 0 }]);
        assert!(std::fs::read(t.into.join("a.bin")).unwrap() == b);
    }

    #[test]
    fn a_break_while_an_old_part_is_read_again() {
        let mut t = Two::new("reread");
        let b = noise(5 << 20);
        let p = t.put("a.bin", &b);
        t.offer(&[p]);
        assert!(!t.go(70));
        t.restart();
        let id = t.run.as_ref().unwrap().job.id.clone();
        assert_eq!(t.intake.on(Msg::Again { id }).len(), 1);
        assert_eq!(t.intake.work(), []);
        t.intake.disconnected();
        assert!(t.go(usize::MAX));
        assert_eq!(t.said, []);
        assert!(std::fs::read(t.into.join("a.bin")).unwrap() == b);
    }

    #[test]
    fn damaged_twice_ends_it() {
        let mut t = Two::new("twice");
        let p = t.put("a.bin", &noise(100_000));
        t.offer(&[p]);
        assert!(t.go_with(usize::MAX, |_, m| match m {
            Msg::Data(mut b) => {
                b[0] ^= 1;
                Msg::Data(b)
            }
            m => m,
        }));
        assert!(matches!(&t.said[..], [Msg::FileBad { index: 0 }, Msg::Refuse { why: Why::Damaged, .. }]), "{:?}", t.said);
        assert_eq!((t.parts(), std::fs::read_dir(&t.into).unwrap().count()), (0, 0));
    }

    fn entry(path: &[&str], size: u64) -> Msg {
        Msg::Entry { path: path.iter().map(|s| s.to_string()).collect(), dir: false, size, mtime: 0 }
    }

    fn offered(t: &mut Two, id: &str, entries: Vec<Msg>) -> Vec<Msg> {
        let files = entries.len() as u32;
        assert_eq!(t.intake.on(Msg::Offer { id: id.into(), files, bytes: 0 }), []);
        for e in entries {
            assert_eq!(t.intake.on(e), []);
        }
        t.intake.on(Msg::OfferEnd)
    }

    #[test]
    fn a_bad_name_refuses_the_whole_transfer() {
        let mut t = Two::new("badname");
        for bad in [&["..", "x"][..], &["a", "..", "..", "x"], &["C:", "x"], &["a/b"], &["a:b"], &["CON"], &[]] {
            let a = offered(&mut t, ID, vec![entry(&["good.txt"], 1), entry(bad, 1)]);
            assert_eq!(a, [Msg::Refuse { id: ID.into(), why: Why::BadName }], "{bad:?}");
        }
        for id in ["", "../../x", &ID[1..], &ID.to_uppercase()] {
            assert!(matches!(&offered(&mut t, id, vec![entry(&["a"], 1)])[..], [Msg::Refuse { why: Why::BadName, .. }]));
            assert!(matches!(&t.intake.on(Msg::Again { id: id.into() })[..], [Msg::Refuse { why: Why::Unknown, .. }]));
            t.intake.on(Msg::Cancel { id: id.into() });
        }
        assert!(!t.into.exists());
    }

    #[test]
    fn too_little_space_is_said_before_the_first_byte() {
        let mut t = Two::new("space");
        let a = offered(&mut t, ID, vec![entry(&["a"], 1 << 60), entry(&["b"], u64::MAX)]);
        assert!(matches!(&a[..], [Msg::Refuse { why: Why::NoSpace { need: u64::MAX, free: 1.. }, .. }]), "{a:?}");
        assert_eq!(std::fs::read_dir(&t.into).unwrap().count(), 0);
    }

    #[test]
    fn more_bytes_than_promised_are_refused() {
        let mut t = Two::new("more");
        assert_eq!(offered(&mut t, ID, vec![entry(&["a"], 3)]).len(), 2);
        assert_eq!(t.intake.on(Msg::FileStart { index: 0, offset: 0, size: 3, mtime: 0, mark: None }), []);
        assert_eq!(t.intake.on(Msg::Data(vec![1; 4])), [Msg::Refuse { id: ID.into(), why: Why::Damaged }]);
        assert_eq!(t.parts(), 0);
        // and nothing more is taken
        assert_eq!(t.intake.on(Msg::Data(vec![1; 4])), []);
        assert_eq!(t.intake.on(Msg::FileEnd { index: 0, sha256: "x".into() }), []);
    }

    #[test]
    fn messages_out_of_order_do_no_harm() {
        let start = |index, offset| Msg::FileStart { index, offset, size: 3, mtime: 0, mark: None };
        for m in [start(1, 0), start(7, 0), start(u32::MAX, u64::MAX), start(0, 5), Msg::Data(vec![1]), Msg::FileEnd { index: 9, sha256: String::new() }, Msg::OfferEnd, entry(&["x"], 1)] {
            let mut t = Two::new("order");
            assert_eq!(t.intake.on(m.clone()), []);
            offered(&mut t, ID, vec![entry(&["a"], 3), entry(&["b"], 3)]);
            t.intake.on(m.clone());
            t.intake.on(start(0, 0));
            t.intake.on(m);
            t.intake.on(Msg::Data(vec![1; 3]));
            assert_eq!(t.intake.arrived(), None);
        }
    }

    #[test]
    fn a_link_is_not_followed() {
        let mut t = Two::new("link");
        t.put("outside/secret.txt", b"s");
        t.put("d/a.txt", b"a");
        let made = std::process::Command::new("cmd").args(["/c", "mklink", "/J"]).arg(t.src.join("d").join("j")).arg(t.src.join("outside")).output().unwrap();
        assert!(made.status.success());
        t.whole(&[t.src.join("d")]);
        assert!(t.into.join("d/a.txt").exists() && !t.into.join("d/j").exists());
        assert_eq!(Job::collect(&[t.src.join("d/j")], &AtomicBool::new(false)).err(), Some(SendError::Nothing));
    }

    #[test]
    fn the_internet_mark_is_kept() {
        let mut t = Two::new("mark");
        let (p, q) = (t.put("setup.exe", b"x"), t.put("own.exe", b"y"));
        disk::set_mark(&p, "[ZoneTransfer]\r\nZoneId=3\r\nHostUrl=https://example.com/\r\n");
        disk::set_mtime(&OpenOptions::new().write(true).open(&p).unwrap(), 1_000_000_000_000);
        t.whole(&[p, q]);
        let got = t.into.join("setup.exe");
        assert_eq!(disk::mark(&got).as_deref(), Some("[ZoneTransfer]\r\nZoneId=3\r\nHostUrl=https://example.com/\r\n"));
        assert_eq!(disk::mtime(&got.metadata().unwrap()), 1_000_000_000_000);
        assert_eq!(disk::mark(&t.into.join("own.exe")), None);
    }

    #[test]
    fn cancel_removes_the_part() {
        for restart in [false, true] {
            let mut t = Two::new("cancel");
            let (a, b) = (t.put("a.txt", b"a"), t.put("b.bin", &noise(3 << 20)));
            t.offer(&[a, b]);
            assert!(!t.go(30));
            assert_eq!(t.parts(), 1);
            if restart {
                t.restart();
            }
            let id = t.run.as_ref().unwrap().job.id.clone();
            t.intake.on(Msg::Cancel { id: id.clone() });
            assert_eq!(t.parts(), 0);
            assert!(t.into.join("a.txt").exists());
            assert_eq!(std::fs::read_dir(t.t.0.join("in-state")).unwrap().count(), 0);
            assert_eq!(t.intake.on(Msg::Again { id: id.clone() }), [Msg::Refuse { id, why: Why::Unknown }]);
        }
    }

    #[test]
    fn old_transfers_are_forgotten() {
        let mut t = Two::new("old");
        let p = t.put("b.bin", &noise(3 << 20));
        t.offer(&[p]);
        assert!(!t.go(30));
        t.restart();
        t.intake.clean(false);
        assert_eq!(t.parts(), 1);
        for e in std::fs::read_dir(t.t.0.join("in-state")).unwrap() {
            let f = OpenOptions::new().write(true).open(e.unwrap().path()).unwrap();
            f.set_modified(SystemTime::now() - KEPT - Duration::from_secs(60)).unwrap();
        }
        t.intake.clean(false);
        assert_eq!((t.parts(), std::fs::read_dir(t.t.0.join("in-state")).unwrap().count()), (0, 0));
    }

    /// 5 GB that take no room here; by hand, as it writes them on the other side.
    #[test]
    #[ignore]
    fn a_file_over_4_gb() {
        let mut t = Two::new("huge");
        let p = t.put("huge.bin", b"");
        let made = std::process::Command::new("fsutil").args(["sparse", "setflag"]).arg(&p).output().unwrap();
        assert!(made.status.success());
        let mut f = OpenOptions::new().write(true).open(&p).unwrap();
        f.set_len(5 << 30).unwrap();
        f.seek(SeekFrom::Start((4 << 30) + 77)).unwrap();
        f.write_all(b"beyond").unwrap();
        drop(f);
        t.offer(&[p]);
        assert!(!t.go(75_000));
        t.restart();
        assert!(t.go(usize::MAX));
        let got = t.into.join("huge.bin");
        assert_eq!(got.metadata().unwrap().len(), 5 << 30);
        let mut f = File::open(got).unwrap();
        let mut b = [0; 6];
        f.seek(SeekFrom::Start((4 << 30) + 77)).unwrap();
        f.read_exact(&mut b).unwrap();
        assert_eq!(&b, b"beyond");
    }

    #[test]
    fn a_file_that_is_gone_is_left_out() {
        let mut t = Two::new("gone");
        for n in ["1.txt", "2.txt", "3.txt"] {
            t.put(&format!("d/{n}"), n.as_bytes());
        }
        t.offer(&[t.src.join("d")]);
        std::fs::remove_file(t.src.join("d/2.txt")).unwrap();
        assert!(t.go(usize::MAX));
        assert_eq!(t.said, []);
        assert!(t.into.join("d/1.txt").exists() && !t.into.join("d/2.txt").exists() && t.into.join("d/3.txt").exists());
        assert_eq!(t.run.as_ref().unwrap().job.left_out(), Some(("2.txt".into(), 0)));
        assert_eq!(t.parts(), 0);
        assert!(t.intake.progress().is_none());
    }

    #[test]
    fn a_half_sent_file_that_is_gone_is_left_out() {
        let mut t = Two::new("half-gone");
        t.put("d/1.bin", &noise(5 << 20));
        t.put("d/2.txt", b"two");
        t.offer(&[t.src.join("d")]);
        assert!(!t.go(60));
        assert_eq!(t.parts(), 1);
        std::fs::remove_file(t.src.join("d/1.bin")).unwrap();
        // both PCs were off
        t.restart();
        assert!(!t.go(2), "the second message leaves it out");
        t.restart();
        assert!(t.go(usize::MAX));
        assert_eq!((t.parts(), t.said.len()), (0, 0));
        assert!(!t.into.join("d/1.bin").exists() && t.into.join("d/2.txt").exists());
        assert_eq!(t.run.as_ref().unwrap().job.left_out(), Some(("1.bin".into(), 0)));
    }

    #[test]
    fn a_drive_that_is_gone_stops_the_transfer() {
        let mut t = Two::new("drive");
        t.put("d/1.txt", b"1");
        t.put("d/2.txt", b"2");
        t.offer(&[t.src.join("d")]);
        std::fs::rename(&t.src, t.t.0.join("unplugged")).unwrap();
        let run = t.run.as_mut().unwrap();
        run.resume(0, 0);
        run.ready();
        let end = std::iter::repeat_with(|| run.next()).find(|s| !matches!(s, Ok(Step::Working)));
        assert!(matches!(end, Some(Err(SendError::Read { .. }))), "{end:?}");
        assert_eq!(run.job.left_out(), None);
    }

    /// Sends a file that a program writes to `times` while it is sent.
    fn written_meanwhile(t: &mut Two, p: &Path, times: u8) -> Result<(), SendError> {
        t.run.as_mut().unwrap().connected();
        let (mut sent, mut written) = (0, 0);
        loop {
            let m = match t.run.as_mut().unwrap().next()? {
                Step::Send(m) => m,
                Step::Working => continue,
                Step::Wait => {
                    assert!(t.intake.busy(), "both wait");
                    let a = t.intake.work();
                    t.answer(a);
                    continue;
                }
            };
            match &m {
                Msg::FileStart { .. } => sent = 0,
                Msg::Data(_) => sent += 1,
                _ => {}
            }
            if sent == 30 && written < times {
                sent += 1;
                written += 1;
                std::thread::sleep(Duration::from_millis(20));
                OpenOptions::new().write(true).open(p).unwrap().write_all(&vec![b'A' + written; 4 << 20]).unwrap();
            }
            let a = t.intake.on(m);
            if t.answer(a) {
                return Ok(());
            }
        }
    }

    #[test]
    fn a_source_written_while_it_is_sent_starts_over() {
        let mut t = Two::new("torn");
        let p = t.put("a.bin", &vec![b'A'; 4 << 20]);
        t.offer(&[p.clone()]);
        assert_eq!(written_meanwhile(&mut t, &p, 1), Ok(()));
        let got = std::fs::read(t.into.join("a.bin")).unwrap();
        assert!(got.len() == 4 << 20 && got.iter().all(|b| *b == b'B'), "a mix that never existed");
    }

    #[test]
    fn a_source_that_never_rests_is_not_sent() {
        // alone it stops the transfer
        let mut t = Two::new("restless");
        let p = t.put("a.bin", &vec![b'A'; 4 << 20]);
        t.offer(&[p.clone()]);
        assert_eq!(written_meanwhile(&mut t, &p, 20), Err(SendError::Changing("a.bin".into())));
        assert!(!t.into.join("a.bin").exists());
        // among others it is left out
        let mut t = Two::new("restless-2");
        let p = t.put("d/a.bin", &vec![b'A'; 4 << 20]);
        t.put("d/b.txt", b"b");
        t.offer(&[t.src.join("d")]);
        assert_eq!(written_meanwhile(&mut t, &p, 20), Err(SendError::Changing("a.bin".into())));
        // the user lets it go on all the same
        t.intake.disconnected();
        t.restart();
        assert_eq!(written_meanwhile(&mut t, &p, 20), Ok(()));
        assert_eq!(t.run.as_ref().unwrap().job.left_out(), Some(("a.bin".into(), 0)));
        assert!(!t.into.join("d/a.bin").exists() && t.into.join("d/b.txt").exists() && t.parts() == 0);
    }

    #[test]
    fn progress_costs_the_same_with_many_files() {
        let t = Temp::new("many");
        let entries = (0..200_000).map(|i| Entry { path: vec!["d".into(), format!("{i}.txt")], dir: false, size: 1 }).collect();
        let rec = Record { id: "0".repeat(32), into: t.0.clone(), entries, folders: vec![("d".into(), "d".into())] };
        let mut k = Intake::new(&t.0, &t.0);
        k.current = Some(Current::new(rec, open_log(&t.0.join("log")).unwrap()));
        let start = std::time::Instant::now();
        for _ in 0..2_000 {
            assert_eq!(k.progress().unwrap().first, "d");
        }
        assert!(start.elapsed() < Duration::from_secs(1), "{:?}", start.elapsed());
    }
}
