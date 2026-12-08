//! The sending end of a transfer of files.
//!
//! `Job` is what to send, kept on disk until it has arrived. `Run` sends it in
//! small steps, so that text and signs of life go out in between.

use std::collections::{BTreeSet, HashSet, VecDeque};
use std::fs::{File, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::wire::{Msg, BLOCK, CHUNK};
use super::{crypto, disk, names};

/// The most files and folders in one transfer.
pub const MOST: usize = 1_000_000;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Item {
    /// Which of `Job::sources` it is in.
    root: usize,
    /// Its path on the other PC, from the folder it arrives in.
    path: Vec<String>,
    dir: bool,
    size: u64,
    mtime: i64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Job {
    pub id: String,
    /// What the user copied.
    sources: Vec<PathBuf>,
    items: Vec<Item>,
    pub bytes: u64,
    /// The other PC has the list of items.
    offered: bool,
    /// Items that could not be read and were not sent.
    #[serde(default)]
    left: BTreeSet<usize>,
    /// It stopped once at a file that could not be read. When the user lets it
    /// go on, such files are left out.
    #[serde(default)]
    failed: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SendError {
    /// Nothing that can be sent: no file, or only links.
    Nothing,
    TooMany,
    /// A name the other PC could not write.
    BadName(String),
    Read { name: String, why: String },
    /// A program writes to it all the time.
    Changing(String),
    Stopped,
}

fn unreadable(p: &Path, e: &io::Error) -> SendError {
    SendError::Read { name: shown(p), why: e.to_string() }
}

fn shown(p: &Path) -> String {
    p.file_name().unwrap_or(p.as_os_str()).to_string_lossy().into_owned()
}

impl Job {
    /// Everything in `paths`, with the contents of folders. Links are left out.
    pub fn collect(paths: &[PathBuf], stop: &AtomicBool) -> Result<Job, SendError> {
        let mut job = Job { id: crypto::hex(&crypto::random::<16>().ok_or(SendError::Nothing)?), sources: Vec::new(), items: Vec::new(), bytes: 0, offered: false, left: BTreeSet::new(), failed: false };
        let mut used = HashSet::new();
        for p in paths {
            let m = p.symlink_metadata().map_err(|e| unreadable(p, &e))?;
            let Some(name) = p.file_name() else { return Err(SendError::BadName(p.display().to_string())) };
            if m.is_symlink() {
                continue;
            }
            // two of the same name, from different folders
            let name = name.to_str().ok_or_else(|| SendError::BadName(shown(p)))?;
            let name = std::iter::once(name.to_string()).chain((2..).map(|i| numbered(name, i))).find(|n| used.insert(n.to_lowercase())).unwrap_or_default();
            let root = job.sources.len();
            job.sources.push(p.clone());
            // depth first, so that a folder's contents stay together
            let mut todo = vec![(p.clone(), vec![name], m)];
            while let Some((from, path, m)) = todo.pop() {
                if stop.load(Ordering::Relaxed) {
                    return Err(SendError::Stopped);
                }
                if job.items.len() >= MOST {
                    return Err(SendError::TooMany);
                }
                if !names::check_path(&path) {
                    return Err(SendError::BadName(shown(&from)));
                }
                if m.is_dir() {
                    let read = std::fs::read_dir(&from).and_then(|d| d.collect::<io::Result<Vec<_>>>()).map_err(|e| unreadable(&from, &e))?;
                    for e in read.into_iter().rev() {
                        let p = e.path();
                        let m = e.metadata().map_err(|e| unreadable(&p, &e))?;
                        if m.is_symlink() {
                            continue;
                        }
                        let mut path = path.clone();
                        path.push(e.file_name().to_str().ok_or_else(|| SendError::BadName(shown(&p)))?.to_string());
                        todo.push((p, path, m));
                    }
                }
                let size = if m.is_dir() { 0 } else { m.len() };
                job.bytes = job.bytes.saturating_add(size);
                job.items.push(Item { root, path, dir: m.is_dir(), size, mtime: disk::mtime(&m) });
            }
        }
        if job.items.is_empty() {
            return Err(SendError::Nothing);
        }
        Ok(job)
    }

    /// The first thing the user copied, and how many more there are.
    pub fn label(&self) -> (String, usize) {
        (self.sources.first().map(|p| shown(p)).unwrap_or_default(), self.sources.len().saturating_sub(1))
    }

    /// The first file that could not be sent, and how many more there are.
    pub fn left_out(&self) -> Option<(String, usize)> {
        let first = self.items.get(*self.left.first()?)?.path.last()?;
        Some((first.clone(), self.left.len() - 1))
    }

    fn file(state: &Path, id: &str) -> PathBuf {
        state.join(format!("out-{id}.json"))
    }

    pub fn save(&self, state: &Path) -> io::Result<()> {
        disk::save(&Self::file(state, &self.id), self)
    }

    pub fn remove(state: &Path, id: &str) {
        let _ = std::fs::remove_file(Self::file(state, id));
    }

    /// The transfers that did not end, oldest first.
    pub fn saved(state: &Path) -> Vec<Job> {
        let mut v: Vec<_> = std::fs::read_dir(state)
            .into_iter()
            .flatten()
            .flatten()
            .filter(|e| e.file_name().to_str().is_some_and(|n| n.starts_with("out-") && n.ends_with(".json")))
            .filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, serde_json::from_slice::<Job>(&std::fs::read(e.path()).ok()?).ok()?)))
            .collect();
        v.sort_by_key(|(t, _)| *t);
        v.into_iter().map(|(_, j)| j).collect()
    }

    fn source(&self, i: &Item) -> PathBuf {
        let mut p = self.sources.get(i.root).cloned().unwrap_or_default();
        // (pushing nothing would add a slash, which makes a file a folder)
        p.extend(i.path.iter().skip(1));
        p
    }
}

fn numbered(name: &str, i: u32) -> String {
    match name.rfind('.') {
        Some(d) if d > 0 => format!("{} ({i}){}", &name[..d], &name[d..]),
        _ => format!("{name} ({i})"),
    }
}

#[derive(Debug, PartialEq)]
pub enum Step {
    Send(Msg),
    /// Did something that needs no message; call again.
    Working,
    /// Nothing to do until the other PC says something.
    Wait,
}

enum Phase {
    /// Before the first message, and after the connection was lost.
    Idle,
    /// Number of the next message of the offer.
    Offer(usize),
    Again,
    Files,
}

struct Open {
    file: File,
    size: u64,
    mtime: i64,
    pos: u64,
    hash: Sha256,
    /// What the other PC has: read here only for the hash.
    has: u64,
    started: bool,
}

/// So many blocks back the hash is remembered. What was on its way when a
/// connection broke is less than that.
const REMEMBERED: usize = 256;

pub struct Run {
    pub job: Job,
    state: PathBuf,
    phase: Phase,
    ready: bool,
    index: usize,
    offset: u64,
    /// Bytes of the items before `index`.
    before: u64,
    open: Option<Open>,
    hashes: VecDeque<(usize, u64, Sha256)>,
    changed: u8,
    buf: Vec<u8>,
}

impl Run {
    pub fn new(job: Job, state: &Path) -> Run {
        Run { job, state: state.into(), phase: Phase::Idle, ready: false, index: 0, offset: 0, before: 0, open: None, hashes: VecDeque::new(), changed: 0, buf: Vec::new() }
    }

    /// A new connection: offer it, or go on.
    pub fn connected(&mut self) {
        self.open = None;
        self.ready = false;
        self.phase = if self.job.offered { Phase::Again } else { Phase::Offer(0) };
    }

    #[cfg(test)]
    pub fn disconnected(&mut self) {
        self.open = None;
        self.phase = Phase::Idle;
    }

    /// Bytes the other PC has, as far as known here.
    pub fn done(&self) -> u64 {
        self.before + self.open.as_ref().map_or(self.offset, |o| o.pos.max(o.has))
    }

    /// Reading again what was sent before a break.
    pub fn checking(&self) -> bool {
        matches!(self.phase, Phase::Files) && self.index < self.job.items.len() && (!self.ready || self.open.as_ref().is_some_and(|o| o.pos < o.has))
    }

    /// The other PC asks to go on from here.
    pub fn resume(&mut self, index: u32, offset: u64) {
        self.job.offered = true;
        let _ = self.job.save(&self.state);
        self.ready = false;
        self.changed = 0;
        self.go_to(index as usize, offset);
    }

    pub fn ready(&mut self) {
        self.ready = true;
    }

    /// File `index` did not arrive as it was sent.
    pub fn bad(&mut self, index: u32) {
        self.go_to(index as usize, 0);
    }

    fn go_to(&mut self, index: usize, offset: u64) {
        self.index = index.min(self.job.items.len());
        self.before = self.job.items.iter().take(self.index).map(|i| i.size).fold(0, u64::saturating_add);
        self.offset = self.job.items.get(self.index).map_or(0, |i| offset.min(i.size));
        self.open = None;
        self.phase = Phase::Files;
    }

    pub fn next(&mut self) -> Result<Step, SendError> {
        match self.phase {
            Phase::Idle => Ok(Step::Wait),
            Phase::Again => {
                self.phase = Phase::Idle;
                Ok(Step::Send(Msg::Again { id: self.job.id.clone() }))
            }
            Phase::Offer(0) => {
                self.phase = Phase::Offer(1);
                Ok(Step::Send(Msg::Offer { id: self.job.id.clone(), files: self.job.items.len() as u32, bytes: self.job.bytes }))
            }
            Phase::Offer(n) => Ok(Step::Send(match self.job.items.get(n - 1) {
                Some(i) => {
                    self.phase = Phase::Offer(n + 1);
                    Msg::Entry { path: i.path.clone(), dir: i.dir, size: i.size, mtime: i.mtime }
                }
                None => {
                    self.phase = Phase::Idle;
                    Msg::OfferEnd
                }
            })),
            Phase::Files => self.file_step(),
        }
    }

    fn file_step(&mut self) -> Result<Step, SendError> {
        let Some(item) = self.job.items.get(self.index) else { return Ok(Step::Wait) };
        if item.dir {
            self.index += 1;
            self.offset = 0;
            return Ok(Step::Working);
        }
        let from = self.job.source(item);
        let Some(o) = &mut self.open else {
            return match self.open_file(&from) {
                Ok(o) => {
                    self.open = Some(o);
                    self.job.left.remove(&self.index);
                    Ok(Step::Working)
                }
                Err(e) => self.give_up(e.kind() == io::ErrorKind::NotFound, unreadable(&from, &e)),
            };
        };
        if !o.started && o.pos >= o.has {
            if !self.ready {
                return Ok(Step::Wait);
            }
            o.started = true;
            return Ok(Step::Send(Msg::FileStart { index: self.index as u32, offset: o.pos, size: o.size, mtime: o.mtime, mark: disk::mark(&from) }));
        }
        if o.pos >= o.size {
            let m = o.file.metadata().map_err(|e| unreadable(&from, &e))?;
            if (m.len(), disk::mtime(&m)) != (o.size, o.mtime) {
                return self.start_over(&from);
            }
            let sha256 = crypto::hex(&o.hash.finalize_reset());
            let index = self.index as u32;
            self.before = self.before.saturating_add(o.size);
            self.index += 1;
            self.offset = 0;
            self.changed = 0;
            self.open = None;
            return Ok(Step::Send(Msg::FileEnd { index, sha256 }));
        }
        // up to the end of the block, so that the hash is known there
        let sending = o.started;
        let most = if sending { CHUNK as u64 } else { BLOCK };
        let n = most.min(BLOCK - o.pos % BLOCK).min(o.size - o.pos) as usize;
        self.buf.resize(n, 0);
        match o.file.read_exact(&mut self.buf) {
            Ok(()) => {}
            // it became shorter
            Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => return self.start_over(&from),
            Err(e) => return Err(unreadable(&from, &e)),
        }
        o.hash.update(&self.buf);
        o.pos += n as u64;
        if o.pos % BLOCK == 0 {
            if self.hashes.len() >= REMEMBERED {
                self.hashes.pop_front();
            }
            self.hashes.push_back((self.index, o.pos, o.hash.clone()));
        }
        Ok(if sending { Step::Send(Msg::Data(std::mem::take(&mut self.buf))) } else { Step::Working })
    }

    /// The file was written to while it was sent: what went is a mix.
    fn start_over(&mut self, from: &Path) -> Result<Step, SendError> {
        self.open = None;
        self.offset = 0;
        self.hashes.clear();
        self.changed += 1;
        if self.changed > 2 {
            return self.give_up(false, SendError::Changing(shown(from)));
        }
        Ok(Step::Working)
    }

    /// The file cannot be sent: leave it out, or stop with `why`.
    fn give_up(&mut self, gone: bool, why: SendError) -> Result<Step, SendError> {
        let index = self.index;
        let many = self.job.items.len() > 1;
        let Some(item) = self.job.items.get_mut(index) else { return Err(why) };
        // (all files are gone when their drive is)
        let drive = self.job.sources.get(item.root).and_then(|s| s.parent()).is_some_and(|p| p.symlink_metadata().is_ok());
        if !(many && drive && (gone || self.job.failed)) {
            self.job.failed = true;
            let _ = self.job.save(&self.state);
            return Err(why);
        }
        if !self.ready {
            return Ok(Step::Wait);
        }
        self.job.bytes = self.job.bytes.saturating_sub(item.size);
        item.size = 0;
        self.job.left.insert(index);
        // (the list may be long, and so may this be)
        if self.job.left.len() < 100 {
            let _ = self.job.save(&self.state);
        }
        self.index += 1;
        self.offset = 0;
        self.changed = 0;
        self.open = None;
        Ok(Step::Send(Msg::Skip { index: index as u32 }))
    }

    fn open_file(&mut self, from: &Path) -> io::Result<Open> {
        let mut file = disk::in_order(OpenOptions::new().read(true)).open(from)?;
        let m = file.metadata()?;
        let (size, mtime) = (m.len(), disk::mtime(&m));
        let index = self.index;
        if let Some(i) = self.job.items.get_mut(index) {
            if (i.size, i.mtime) != (size, mtime) {
                self.job.bytes = self.job.bytes.saturating_sub(i.size).saturating_add(size);
                (i.size, i.mtime) = (size, mtime);
                self.offset = 0;
                self.hashes.retain(|h| h.0 != index);
                let _ = self.job.save(&self.state);
            }
        }
        let known = self.hashes.iter().rev().find(|h| (h.0, h.1) == (index, self.offset)).map(|h| h.2.clone());
        let pos = if known.is_some() { self.offset } else { 0 };
        file.seek(SeekFrom::Start(pos))?;
        Ok(Open { file, size, mtime, pos, hash: known.unwrap_or_default(), has: self.offset, started: false })
    }
}
