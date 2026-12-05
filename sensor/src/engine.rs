//! Owns the hardware handles and produces one `Reading` per tick.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use vitalpane_proto::{tdie_offset, ErrorCode, Reading, Status};

use vitalpane_proto::cpu::{cpu_identity, cpu_kind, CpuKind};
use crate::pawnio::{pawnio_dll_path, PawnIo};
use crate::pci_mutex::PciMutex;
use crate::{decode_family_model, held_reading, sample, sample_intel, MsrReader, Sample, SmnReader};

const RETRY: Duration = Duration::from_secs(30);

pub struct Engine {
    module: PathBuf,
    kind: Option<CpuKind>,
    offset: f32,
    lock: Option<PciMutex>,
    io: Option<PawnIo>,
    no_backend: Status,
    detail: String,
    code: Option<ErrorCode>,
    last_try: Option<Instant>,
    /// Last published sample and when it was taken (not repeated holds).
    last: Option<(Reading, Instant)>,
    power: Option<crate::PowerMeter>,
    activity: Option<crate::etw::Shared>,
}

impl Engine {
    /// `module` is the path of the PawnIO module for this CPU.
    pub fn new(module: PathBuf) -> Self {
        let (vendor, brand, eax) = cpu_identity();
        let (family, _) = decode_family_model(eax);
        Self {
            module,
            kind: cpu_kind(&vendor, family),
            offset: tdie_offset(&brand),
            lock: PciMutex::new(),
            io: None,
            no_backend: Status::NoPawnio,
            detail: String::new(),
            code: None,
            last_try: None,
            last: None,
            power: cpu_kind(&vendor, family).map(crate::PowerMeter::new),
            activity: crate::etw::start(),
        }
    }

    fn connect(&mut self) {
        if self.io.is_some() || self.last_try.is_some_and(|t| t.elapsed() < RETRY) {
            return;
        }
        self.last_try = Some(Instant::now());
        let Some(dll) = pawnio_dll_path() else {
            self.no_backend = Status::NoPawnio;
            self.detail = "PawnIO is not installed.".into();
            self.code = Some(ErrorCode::PawnioMissing);
            return;
        };
        let module = match std::fs::read(&self.module) {
            Ok(m) => m,
            Err(e) => {
                self.no_backend = Status::Error;
                self.detail = format!("{}: {e}", self.module.display());
                self.code = Some(ErrorCode::ModuleUnreadable);
                return;
            }
        };
        match PawnIo::open(&dll, &module) {
            Ok(io) => {
                self.io = Some(io);
                self.no_backend = Status::NoPawnio;
                self.detail.clear();
                self.code = None;
            }
            Err(e) => {
                // PawnIO is installed but could not be used (e.g. not elevated).
                self.no_backend = Status::Error;
                self.detail = e;
                self.code = Some(ErrorCode::PawnioUnusable);
            }
        }
    }

    /// The reading to publish now, with the frame rates and network use of the last period.
    pub fn tick(&mut self) -> Reading {
        let mut r = self.temperature();
        if let Some(a) = &self.activity {
            (r.fps, r.net) = crate::etw::take(a);
        }
        r
    }

    /// The temperature reading (the previous one when the bus was busy).
    fn temperature(&mut self) -> Reading {
        let version = env!("CARGO_PKG_VERSION").to_string();
        let Some(kind) = self.kind else {
            return Reading { version, status: Status::Unsupported, cpu_c: None, detail: "This CPU is not supported.".into(), code: Some(ErrorCode::CpuUnsupported), ..Default::default() };
        };
        if kind == CpuKind::Intel {
            // MSRs are read on the CPU itself: no PCI bus lock is involved.
            self.connect();
            let mut r = sample_intel(self.io.as_mut().map(|io| io as &mut dyn MsrReader), self.no_backend.clone());
            if self.io.is_none() {
                r.detail = self.detail.clone();
                r.code = self.code;
            }
            return self.publish(r);
        }
        if self.lock.is_none() {
            // Another tool may have created it with rights we lack; try again each tick.
            self.lock = PciMutex::new();
        }
        if self.lock.is_none() {
            return Reading { version, status: Status::Error, cpu_c: None, detail: "Global\\Access_PCI".into(), code: Some(ErrorCode::PciLock), ..Default::default() };
        }
        self.connect();
        let lock = self.lock.as_ref().expect("checked above");
        let reader = self.io.as_mut().map(|io| io as &mut dyn SmnReader);
        let r = match sample(reader, lock, self.offset, self.no_backend.clone()) {
            Sample::Skip => return held_reading(self.last.as_ref().map(|(r, at)| (r.clone(), at.elapsed()))),
            Sample::Reading(mut r) => {
                if self.io.is_none() {
                    r.detail = self.detail.clone();
                    r.code = self.code;
                }
                r
            }
        };
        self.publish(r)
    }

    /// Remember the reading; a failing driver gets reopened on the next retry.
    fn publish(&mut self, mut r: Reading) -> Reading {
        if r.status == Status::Ok {
            if let (Some(meter), Some(io)) = (self.power.as_mut(), self.io.as_mut()) {
                r.cpu_w = meter.sample(io, Instant::now());
            }
        }
        if r.status == Status::Error && self.io.is_some() {
            self.io = None;
            self.last_try = Some(Instant::now());
            // Until the retry, report this error, not "PawnIO missing".
            self.no_backend = Status::Error;
            self.detail = r.detail.clone();
            self.code = r.code;
        }
        self.last = Some((r.clone(), Instant::now()));
        r
    }
}
