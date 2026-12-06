//! Volume for each program that plays sound. Windows keeps an audio session
//! for every program using the speakers; this reads and sets those sessions
//! on the default output device through Windows' documented Core Audio
//! interfaces, the same ones its own volume mixer uses. The work runs on a
//! thread of its own, and only while the mixer is on screen.

/// One audio session as Windows reports it.
#[derive(Clone, Debug, PartialEq)]
pub struct Session {
    pub pid: u32,
    /// The program's file name, "chrome.exe"; empty when it cannot be read.
    pub exe: String,
    /// The name a program may give its session; often empty.
    pub display: String,
    /// The session Windows plays its own sounds in.
    pub system: bool,
    pub volume: f32,
    pub muted: bool,
    pub peak: f32,
}

/// A program in the mixer: all its sessions together.
#[derive(Clone, Debug, PartialEq)]
pub struct Program {
    /// What commands name it by: `SYSTEM`, the file name in lower case, or "pid:N".
    pub key: String,
    /// Empty for the system sounds, which the interface names in its own language.
    pub name: String,
    pub volume: f32,
    pub muted: bool,
    pub peak: f32,
    /// Heard lately (see `mark_playing`); the widget lists only these.
    pub playing: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct View {
    /// False until the first reading.
    pub ready: bool,
    /// No output device to read: none plugged in, or the sound service is off.
    pub no_device: bool,
    /// The default output device: "Speakers (Realtek(R) Audio)".
    pub device: String,
    pub master: f32,
    pub master_muted: bool,
    pub master_peak: f32,
    pub programs: Vec<Program>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Cmd {
    Master(f32),
    MasterMute(bool),
    Volume(String, f32),
    Mute(String, bool),
}

pub const SYSTEM: &str = "system";

/// What a session is grouped and named by.
pub fn key(s: &Session) -> String {
    if s.system {
        SYSTEM.into()
    } else if !s.exe.is_empty() {
        s.exe.to_lowercase()
    } else {
        format!("pid:{}", s.pid)
    }
}

/// The name shown for a session's program.
pub fn name(s: &Session) -> String {
    if s.system {
        String::new()
    } else if !s.exe.is_empty() {
        let cut = s.exe.len().saturating_sub(4);
        match s.exe.get(cut..) {
            Some(ext) if ext.eq_ignore_ascii_case(".exe") => s.exe[..cut].into(),
            _ => s.exe.clone(),
        }
    } else if !s.display.is_empty() && !s.display.starts_with('@') {
        s.display.clone()
    } else {
        format!("PID {}", s.pid)
    }
}

/// A volume Windows accepts: 0 to 1.
pub fn level(v: f32) -> f32 {
    if v.is_nan() { 0.0 } else { v.clamp(0.0, 1.0) }
}

/// One entry per program, in name order, the system sounds last.
pub fn group(sessions: &[Session]) -> Vec<Program> {
    let mut out: Vec<Program> = Vec::new();
    for s in sessions {
        let k = key(s);
        match out.iter_mut().find(|p| p.key == k) {
            Some(p) => {
                p.volume = p.volume.max(s.volume);
                p.muted &= s.muted;
                p.peak = p.peak.max(s.peak);
            }
            None => out.push(Program { key: k, name: name(s), volume: s.volume, muted: s.muted, peak: s.peak, playing: false }),
        }
    }
    out.sort_by_key(|p| (p.key == SYSTEM, p.name.to_lowercase()));
    out
}

/// A program counts as playing this long after it was last heard.
pub const HEARD_FOR: Duration = Duration::from_secs(10);
/// Volume change for one notch of the mouse wheel, as in Windows.
pub const WHEEL_STEP: f32 = 0.02;

/// Marks the programs heard within `HEARD_FOR`, keeping when each was last
/// heard in `heard`. A muted program that was heard stays marked, so it can
/// be unmuted from the widget. The system sounds never count.
pub fn mark_playing(programs: &mut [Program], heard: &mut std::collections::HashMap<String, Instant>, now: Instant) {
    for p in programs.iter_mut() {
        if p.key == SYSTEM {
            continue;
        }
        if p.peak > 0.001 || (p.muted && heard.contains_key(&p.key)) {
            heard.insert(p.key.clone(), now);
        }
    }
    heard.retain(|_, at| now.saturating_duration_since(*at) < HEARD_FOR);
    for p in programs.iter_mut() {
        p.playing = p.key != SYSTEM && heard.contains_key(&p.key);
    }
}

/// The volume after the mouse wheel turned by `delta` points (up is positive).
pub fn wheel(volume: f32, delta: f32) -> f32 {
    // egui turns one notch into 50 points
    let notches = (delta / 50.0).round();
    let notches = if notches == 0.0 && delta != 0.0 { delta.signum() } else { notches };
    level(volume + notches * WHEEL_STEP)
}

/// "Headphones" for "Headphones (EDIFIER R1280DB)".
pub fn short_device(name: &str) -> &str {
    name.split(" (").next().unwrap_or(name).trim()
}

/// What a row of the widget controls.
#[derive(Clone, Debug, PartialEq)]
pub enum Target {
    Master,
    Program(String),
}

impl Target {
    pub fn volume(&self, v: f32) -> Cmd {
        match self {
            Target::Master => Cmd::Master(v),
            Target::Program(k) => Cmd::Volume(k.clone(), v),
        }
    }
    pub fn mute(&self, m: bool) -> Cmd {
        match self {
            Target::Master => Cmd::MasterMute(m),
            Target::Program(k) => Cmd::Mute(k.clone(), m),
        }
    }
}

impl View {
    /// Shows a change at once, before Windows reports it back.
    pub fn apply(&mut self, cmd: &Cmd) {
        match cmd {
            Cmd::Master(v) => self.master = level(*v),
            Cmd::MasterMute(m) => self.master_muted = *m,
            Cmd::Volume(k, v) => {
                if let Some(p) = self.programs.iter_mut().find(|p| &p.key == k) {
                    p.volume = level(*v);
                }
            }
            Cmd::Mute(k, m) => {
                if let Some(p) = self.programs.iter_mut().find(|p| &p.key == k) {
                    p.muted = *m;
                }
            }
        }
    }
}

use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant};

/// The thread stops reading this long after the mixer was last on screen.
const IDLE_AFTER: Duration = Duration::from_millis(1500);
/// Between readings while the mixer is on screen (the level meters move).
const TICK: Duration = Duration::from_millis(80);
/// Between looks for programs that started or stopped playing.
const RESCAN: Duration = Duration::from_millis(1000);
/// Changes are laid over the readings this long, until Windows reports them back.
const SETTLE: Duration = Duration::from_millis(400);

/// The mixer as the interface sees it: the last reading, and a way to send changes.
pub struct Mixer {
    view: Arc<Mutex<View>>,
    asked: Arc<Mutex<Instant>>,
    tx: Option<mpsc::Sender<Cmd>>,
    /// Changes sent lately: a reading taken just before Windows applied one
    /// would otherwise make a slider jump back while it is dragged.
    recent: Mutex<Vec<(Cmd, Instant)>>,
}

impl Mixer {
    /// Starts the thread that reads and sets the volumes.
    pub fn start() -> Mixer {
        let view = Arc::new(Mutex::new(View::default()));
        let asked = Arc::new(Mutex::new(Instant::now()));
        let (tx, rx) = mpsc::channel();
        let (v, a) = (view.clone(), asked.clone());
        let started = std::thread::Builder::new().name("vitalpane-audio".into()).spawn(move || {
            #[cfg(windows)]
            win::run(&v, &a, &rx);
            #[cfg(not(windows))]
            let _ = (v, a, rx);
        });
        Mixer { view, asked, tx: started.ok().map(|_| tx), recent: Mutex::new(Vec::new()) }
    }

    /// A mixer with made-up programs and no thread, for demo screenshots.
    pub fn demo(view: View) -> Mixer {
        Mixer { view: Arc::new(Mutex::new(view)), asked: Arc::new(Mutex::new(Instant::now())), tx: None, recent: Mutex::new(Vec::new()) }
    }

    /// The last reading. Asking keeps the thread reading for a while.
    pub fn view(&self) -> View {
        if let Ok(mut a) = self.asked.lock() {
            *a = Instant::now();
        }
        let mut v = self.view.lock().map(|v| v.clone()).unwrap_or_default();
        if let Ok(mut recent) = self.recent.lock() {
            recent.retain(|(_, at)| at.elapsed() < SETTLE);
            for (cmd, _) in recent.iter() {
                v.apply(cmd);
            }
        }
        v
    }

    pub fn send(&self, cmd: Cmd) {
        if let Ok(mut v) = self.view.lock() {
            v.apply(&cmd);
        }
        if let Ok(mut recent) = self.recent.lock() {
            recent.push((cmd.clone(), Instant::now()));
        }
        if let Some(tx) = &self.tx {
            let _ = tx.send(cmd);
        }
    }
}

#[cfg(windows)]
mod win {
    use super::*;
    use windows::core::{Interface, PWSTR};
    use windows::Win32::Devices::FunctionDiscovery::PKEY_Device_FriendlyName;
    use windows::Win32::Foundation::{CloseHandle, S_OK};
    use windows::Win32::Media::Audio::Endpoints::{IAudioEndpointVolume, IAudioMeterInformation};
    use windows::Win32::Media::Audio::{
        eMultimedia, eRender, AudioSessionStateExpired, IAudioSessionControl2, IAudioSessionManager2, IMMDevice, IMMDeviceEnumerator, ISimpleAudioVolume, MMDeviceEnumerator,
    };
    use windows::Win32::System::Com::StructuredStorage::PropVariantToStringAlloc;
    use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CoTaskMemFree, CLSCTX_ALL, COINIT_MULTITHREADED, STGM_READ};
    use windows::Win32::System::Threading::{OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION};

    struct Live {
        /// Who the session belongs to; the volume fields are not used.
        who: Session,
        volume: ISimpleAudioVolume,
        meter: Option<IAudioMeterInformation>,
    }

    struct Device {
        name: String,
        endpoint: IAudioEndpointVolume,
        meter: Option<IAudioMeterInformation>,
        sessions: Vec<Live>,
    }

    pub fn run(view: &Mutex<View>, asked: &Mutex<Instant>, rx: &mpsc::Receiver<Cmd>) {
        // SAFETY: this thread is only for audio; COM stays set up until it ends.
        let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        let devices: Option<IMMDeviceEnumerator> = unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) }.ok();
        let mut device: Option<Device> = None;
        let mut scanned: Option<Instant> = None;
        let mut heard = std::collections::HashMap::new();
        loop {
            let active = asked.lock().map(|a| a.elapsed() < IDLE_AFTER).unwrap_or(false);
            match rx.recv_timeout(if active { TICK } else { IDLE_AFTER }) {
                Ok(cmd) => {
                    if let Some(d) = &device {
                        apply(d, &cmd);
                    }
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
            }
            if !asked.lock().map(|a| a.elapsed() < IDLE_AFTER).unwrap_or(false) {
                // off screen: let go of the device until the mixer is shown again
                device = None;
                scanned = None;
                continue;
            }
            if scanned.is_none_or(|at| at.elapsed() >= RESCAN) {
                device = devices.as_ref().and_then(|e| unsafe { scan(e) }.ok());
                scanned = Some(Instant::now());
            }
            let mut reading = match &device {
                Some(d) => read(d),
                None => View { ready: true, no_device: true, ..View::default() },
            };
            mark_playing(&mut reading.programs, &mut heard, Instant::now());
            if let Ok(mut v) = view.lock() {
                *v = reading;
            }
        }
    }

    fn apply(d: &Device, cmd: &Cmd) {
        let none = std::ptr::null();
        // SAFETY: COM calls on interfaces this thread created.
        unsafe {
            let _ = match cmd {
                Cmd::Master(v) => d.endpoint.SetMasterVolumeLevelScalar(level(*v), none),
                Cmd::MasterMute(m) => d.endpoint.SetMute(*m, none),
                Cmd::Volume(k, v) => {
                    for l in d.sessions.iter().filter(|l| &key(&l.who) == k) {
                        let _ = l.volume.SetMasterVolume(level(*v), none);
                    }
                    Ok(())
                }
                Cmd::Mute(k, m) => {
                    for l in d.sessions.iter().filter(|l| &key(&l.who) == k) {
                        let _ = l.volume.SetMute(*m, none);
                    }
                    Ok(())
                }
            };
        }
    }

    fn read(d: &Device) -> View {
        // SAFETY: COM calls on interfaces this thread created.
        unsafe {
            let peak = |m: &Option<IAudioMeterInformation>| m.as_ref().and_then(|m| m.GetPeakValue().ok()).unwrap_or(0.0);
            let sessions: Vec<Session> = d
                .sessions
                .iter()
                .map(|l| Session {
                    volume: l.volume.GetMasterVolume().unwrap_or(0.0),
                    muted: l.volume.GetMute().map(|b| b.as_bool()).unwrap_or(false),
                    peak: peak(&l.meter),
                    ..l.who.clone()
                })
                .collect();
            View {
                ready: true,
                no_device: false,
                device: d.name.clone(),
                master: d.endpoint.GetMasterVolumeLevelScalar().unwrap_or(0.0),
                master_muted: d.endpoint.GetMute().map(|b| b.as_bool()).unwrap_or(false),
                master_peak: peak(&d.meter),
                programs: group(&sessions),
            }
        }
    }

    /// The default output device and the sessions playing on it.
    unsafe fn scan(devices: &IMMDeviceEnumerator) -> windows::core::Result<Device> {
        unsafe {
            let device = devices.GetDefaultAudioEndpoint(eRender, eMultimedia)?;
            let endpoint: IAudioEndpointVolume = device.Activate(CLSCTX_ALL, None)?;
            let meter: Option<IAudioMeterInformation> = device.Activate(CLSCTX_ALL, None).ok();
            let manager: IAudioSessionManager2 = device.Activate(CLSCTX_ALL, None)?;
            let list = manager.GetSessionEnumerator()?;
            let mut sessions = Vec::new();
            for i in 0..list.GetCount()? {
                let Ok(control) = list.GetSession(i) else { continue };
                if control.GetState().is_ok_and(|s| s == AudioSessionStateExpired) {
                    continue;
                }
                let (Ok(control2), Ok(volume)) = (control.cast::<IAudioSessionControl2>(), control.cast::<ISimpleAudioVolume>()) else { continue };
                let pid = control2.GetProcessId().unwrap_or(0);
                let system = control2.IsSystemSoundsSession() == S_OK;
                let who = Session {
                    pid,
                    exe: if system { String::new() } else { exe_name(pid) },
                    display: control.GetDisplayName().map(|p| take(p)).unwrap_or_default(),
                    system,
                    volume: 0.0,
                    muted: false,
                    peak: 0.0,
                };
                sessions.push(Live { who, volume, meter: control.cast::<IAudioMeterInformation>().ok() });
            }
            Ok(Device { name: device_name(&device).unwrap_or_default(), endpoint, meter, sessions })
        }
    }

    /// "Speakers (Realtek(R) Audio)".
    unsafe fn device_name(device: &IMMDevice) -> Option<String> {
        unsafe {
            let store = device.OpenPropertyStore(STGM_READ).ok()?;
            let value = store.GetValue(&PKEY_Device_FriendlyName).ok()?;
            PropVariantToStringAlloc(&value).ok().map(|p| take(p))
        }
    }

    /// A string COM allocated, read and freed.
    unsafe fn take(p: PWSTR) -> String {
        if p.is_null() {
            return String::new();
        }
        unsafe {
            let s = p.to_string().unwrap_or_default();
            CoTaskMemFree(Some(p.0 as _));
            s
        }
    }

    /// "chrome.exe" for a process id; empty when the process cannot be opened.
    unsafe fn exe_name(pid: u32) -> String {
        if pid == 0 {
            return String::new();
        }
        unsafe {
            let Ok(h) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else { return String::new() };
            let mut buf = [0u16; 1024];
            let mut len = buf.len() as u32;
            let ok = QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut len).is_ok();
            let _ = CloseHandle(h);
            if !ok {
                return String::new();
            }
            let path = String::from_utf16_lossy(&buf[..len as usize]);
            path.rsplit('\\').next().unwrap_or_default().to_string()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn session(pid: u32, exe: &str, volume: f32) -> Session {
        Session { pid, exe: exe.into(), display: String::new(), system: false, volume, muted: false, peak: 0.0 }
    }

    #[test]
    fn a_program_is_named_by_its_file_without_the_extension() {
        assert_eq!(name(&session(1, "Discord.exe", 1.0)), "Discord");
        assert_eq!(name(&session(1, "player.EXE", 1.0)), "player");
        assert_eq!(key(&session(1, "Discord.exe", 1.0)), "discord.exe");
    }

    #[test]
    fn without_a_file_name_the_session_name_or_the_process_id_is_used() {
        let mut s = session(42, "", 1.0);
        s.display = "Game audio".into();
        assert_eq!(name(&s), "Game audio");
        // names like "@%SystemRoot%\System32\AudioSrv.Dll,-202" point into a resource file
        s.display = "@%SystemRoot%\\System32\\AudioSrv.Dll,-202".into();
        assert_eq!(name(&s), "PID 42");
        assert_eq!(key(&s), "pid:42");
    }

    #[test]
    fn the_system_sounds_have_their_own_key_and_no_name() {
        let mut s = session(0, "", 1.0);
        s.system = true;
        assert_eq!(key(&s), SYSTEM);
        assert_eq!(name(&s), "");
    }

    #[test]
    fn sessions_of_one_program_become_one_entry() {
        // a browser plays from several processes and sessions
        let mut a = session(10, "chrome.exe", 0.5);
        a.peak = 0.2;
        let mut b = session(11, "chrome.exe", 0.8);
        b.peak = 0.6;
        let v = group(&[a, b]);
        assert_eq!(v.len(), 1);
        assert_eq!(v[0].name, "chrome");
        assert_eq!(v[0].volume, 0.8);
        assert_eq!(v[0].peak, 0.6);
    }

    #[test]
    fn a_program_is_muted_only_when_every_session_is() {
        let mut a = session(10, "chrome.exe", 1.0);
        a.muted = true;
        let b = session(11, "chrome.exe", 1.0);
        assert!(!group(&[a.clone(), b])[0].muted);
        assert!(group(&[a])[0].muted);
    }

    #[test]
    fn programs_are_in_name_order_with_the_system_sounds_last() {
        let mut sys = session(0, "", 1.0);
        sys.system = true;
        let v = group(&[sys, session(1, "zoom.exe", 1.0), session(2, "Discord.exe", 1.0), session(3, "chrome.exe", 1.0)]);
        let keys: Vec<&str> = v.iter().map(|p| p.key.as_str()).collect();
        assert_eq!(keys, ["chrome.exe", "discord.exe", "zoom.exe", SYSTEM]);
    }

    fn program(key: &str, peak: f32, muted: bool) -> Program {
        Program { key: key.into(), name: key.into(), volume: 1.0, muted, peak, playing: false }
    }

    #[test]
    fn a_program_counts_as_playing_for_a_while_after_it_was_heard() {
        let mut heard = std::collections::HashMap::new();
        let t0 = Instant::now();
        let mut v = [program("chrome.exe", 0.3, false), program("discord.exe", 0.0, false)];
        mark_playing(&mut v, &mut heard, t0);
        assert!(v[0].playing && !v[1].playing);
        // quiet now, but heard 5 s ago
        let mut v = [program("chrome.exe", 0.0, false)];
        mark_playing(&mut v, &mut heard, t0 + Duration::from_secs(5));
        assert!(v[0].playing);
        mark_playing(&mut v, &mut heard, t0 + HEARD_FOR + Duration::from_secs(1));
        assert!(!v[0].playing);
        assert!(heard.is_empty(), "forgotten once it no longer counts");
    }

    #[test]
    fn a_muted_program_that_was_heard_stays_listed() {
        let mut heard = std::collections::HashMap::new();
        let t0 = Instant::now();
        mark_playing(&mut [program("game.exe", 0.4, false)], &mut heard, t0);
        let mut v = [program("game.exe", 0.0, true)];
        mark_playing(&mut v, &mut heard, t0 + HEARD_FOR * 3);
        assert!(v[0].playing);
        // muted but never heard: not listed
        let mut v = [program("other.exe", 0.0, true)];
        mark_playing(&mut v, &mut heard, t0);
        assert!(!v[0].playing);
    }

    #[test]
    fn the_system_sounds_never_count_as_playing() {
        let mut v = [program(SYSTEM, 0.9, false)];
        mark_playing(&mut v, &mut std::collections::HashMap::new(), Instant::now());
        assert!(!v[0].playing);
    }

    #[test]
    fn a_wheel_notch_moves_the_volume_two_percent() {
        // a notch is 50 points in egui; a touchpad sends small amounts
        assert!((wheel(0.5, 50.0) - 0.52).abs() < 1e-6);
        assert!((wheel(0.5, -50.0) - 0.48).abs() < 1e-6);
        assert!((wheel(0.5, -150.0) - 0.44).abs() < 1e-6);
        assert!((wheel(0.5, 3.0) - 0.52).abs() < 1e-6);
        assert_eq!(wheel(0.5, 0.0), 0.5);
        assert_eq!(wheel(0.99, 50.0), 1.0);
        assert_eq!(wheel(0.01, -50.0), 0.0);
    }

    #[test]
    fn a_device_is_called_by_the_first_part_of_its_name() {
        assert_eq!(short_device("Headphones (EDIFIER R1280DB)"), "Headphones");
        assert_eq!(short_device("Speakers"), "Speakers");
        assert_eq!(short_device(""), "");
    }

    #[test]
    fn a_row_sends_the_change_for_what_it_controls() {
        assert_eq!(Target::Master.volume(0.3), Cmd::Master(0.3));
        assert_eq!(Target::Master.mute(true), Cmd::MasterMute(true));
        let p = Target::Program("chrome.exe".into());
        assert_eq!(p.volume(0.3), Cmd::Volume("chrome.exe".into(), 0.3));
        assert_eq!(p.mute(false), Cmd::Mute("chrome.exe".into(), false));
    }

    #[test]
    fn volumes_stay_between_silent_and_full() {
        assert_eq!(level(1.5), 1.0);
        assert_eq!(level(-0.2), 0.0);
        assert_eq!(level(f32::NAN), 0.0);
        assert_eq!(level(0.3), 0.3);
    }

    #[test]
    fn a_reading_taken_before_a_change_does_not_undo_it_on_screen() {
        let before = || View { ready: true, programs: group(&[session(1, "chrome.exe", 0.5)]), ..View::default() };
        let m = Mixer::demo(before());
        m.send(Cmd::Volume("chrome.exe".into(), 0.9));
        // the thread read the volume just before it set it, and wrote that reading
        *m.view.lock().unwrap() = before();
        assert_eq!(m.view().programs[0].volume, 0.9);
    }

    #[test]
    fn a_change_shows_before_windows_reports_it() {
        let mut v = View { master: 0.5, programs: group(&[session(1, "chrome.exe", 0.5)]), ..View::default() };
        v.apply(&Cmd::Volume("chrome.exe".into(), 0.9));
        v.apply(&Cmd::Mute("chrome.exe".into(), true));
        v.apply(&Cmd::Master(2.0));
        v.apply(&Cmd::MasterMute(true));
        assert_eq!(v.programs[0].volume, 0.9);
        assert!(v.programs[0].muted);
        assert_eq!(v.master, 1.0);
        assert!(v.master_muted);
        // a program that has gone is ignored
        v.apply(&Cmd::Volume("gone.exe".into(), 0.1));
        assert_eq!(v.programs.len(), 1);
    }
}

/// `cargo test -p vitalpane real_mixer -- --ignored --nocapture` prints what
/// this PC is playing. It only reads.
#[cfg(test)]
#[test]
#[ignore]
fn real_mixer() {
    let m = Mixer::start();
    let mut v = m.view();
    for _ in 0..30 {
        std::thread::sleep(Duration::from_millis(100));
        v = m.view();
        if v.ready {
            break;
        }
    }
    println!("device {:?} master {:.2} muted {} peak {:.2} no_device {}", v.device, v.master, v.master_muted, v.master_peak, v.no_device);
    for p in &v.programs {
        println!("  {:<24} {:<24} vol {:.2} muted {} peak {:.2}", p.key, p.name, p.volume, p.muted, p.peak);
    }
    assert!(v.ready);
}
