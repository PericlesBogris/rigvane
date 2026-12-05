//! Frames and network bytes per program, counted from Windows events between
//! two sensor ticks. Times are performance-counter ticks.

use std::collections::{HashMap, VecDeque};
use vitalpane_proto::{Fps, NetUse, MAX_FPS, MAX_NET};

/// Which event marked a frame. A program can show up in more than one (a
/// DirectX game also passes through the kernel); its rate is the busiest one,
/// never the sum.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    Dxgi = 0,
    D3d9 = 1,
    KernelPresent = 2,
    KernelHistory = 3,
}
const SOURCES: usize = 4;

/// Frames older than this no longer count.
pub const WINDOW_SECS: f64 = 2.0;
/// Most frames kept per program and source (2 s at 2000 fps).
const MAX_FRAMES: usize = 4096;

#[derive(Default)]
pub struct Activity {
    frames: HashMap<u32, [VecDeque<i64>; SOURCES]>,
    net: HashMap<u32, (u64, u64)>,
    since: Option<i64>,
}

impl Activity {
    pub fn present(&mut self, pid: u32, src: Source, t: i64) {
        let q = &mut self.frames.entry(pid).or_default()[src as usize];
        if q.len() >= MAX_FRAMES {
            q.pop_front();
        }
        q.push_back(t);
    }

    pub fn traffic(&mut self, pid: u32, bytes: u32, down: bool) {
        let e = self.net.entry(pid).or_default();
        if down {
            e.0 += bytes as u64;
        } else {
            e.1 += bytes as u64;
        }
    }

    /// Frame rates over the last `WINDOW_SECS`, and network use since the
    /// previous call (none on the first). `freq` = ticks per second.
    pub fn take(&mut self, now: i64, freq: i64) -> (Vec<Fps>, Vec<NetUse>) {
        let freq = freq.max(1);
        let from = now - (WINDOW_SECS * freq as f64) as i64;
        let mut fps = Vec::new();
        self.frames.retain(|&pid, sources| {
            for q in sources.iter_mut() {
                q.retain(|&t| t >= from && t <= now);
            }
            let busiest = sources.iter().max_by_key(|q| q.len()).expect("SOURCES > 0");
            if let Some((rate, low)) = frame_rate(busiest.iter().copied().collect(), freq) {
                fps.push(Fps { pid, fps: rate, low });
            }
            sources.iter().any(|q| !q.is_empty())
        });
        fps.sort_by(|a, b| b.fps.total_cmp(&a.fps));
        fps.truncate(MAX_FPS);

        let mut net = Vec::new();
        if let Some(since) = self.since.filter(|&s| now > s) {
            let secs = (now - since) as f64 / freq as f64;
            net = self.net.iter().map(|(&pid, &(d, u))| NetUse { pid, down: (d as f64 / secs) as f32, up: (u as f64 / secs) as f32 }).collect();
            net.sort_by(|a, b| (b.down + b.up).total_cmp(&(a.down + a.up)));
            net.truncate(MAX_NET);
        }
        self.net.clear();
        self.since = Some(now);
        (fps, net)
    }
}

/// (frames per second, 1% low) from frame times. "1% low" is the average rate
/// of the slowest 1% of frames; `None` for fewer than two frames.
fn frame_rate(mut times: Vec<i64>, freq: i64) -> Option<(f32, f32)> {
    if times.len() < 2 {
        return None;
    }
    // Events from different CPUs can arrive slightly out of order.
    times.sort_unstable();
    let span = times[times.len() - 1] - times[0];
    if span <= 0 {
        return None;
    }
    let rate = (times.len() - 1) as f64 * freq as f64 / span as f64;
    let mut gaps: Vec<i64> = times.windows(2).map(|w| w[1] - w[0]).collect();
    gaps.sort_unstable_by(|a, b| b.cmp(a));
    // The slowest 1% of frames (at least one), averaged.
    let worst = gaps.len().div_ceil(100);
    let slow = (gaps[..worst].iter().sum::<i64>() as f64 / worst as f64).max(1.0);
    Some((rate as f32, (freq as f64 / slow) as f32))
}

#[cfg(test)]
mod tests {
    use super::*;
    const F: i64 = 10_000_000;

    /// Frames at `fps` from `start` for `secs`.
    fn frames(a: &mut Activity, pid: u32, src: Source, fps: i64, start: i64, secs: f64) {
        let n = (fps as f64 * secs) as i64;
        for i in 0..n {
            a.present(pid, src, start + i * F / fps);
        }
    }

    #[test]
    fn a_steady_game_shows_its_frame_rate() {
        let mut a = Activity::default();
        frames(&mut a, 10, Source::Dxgi, 60, 0, 2.0);
        let (fps, _) = a.take(2 * F, F);
        assert_eq!(fps.len(), 1);
        assert_eq!(fps[0].pid, 10);
        assert!((fps[0].fps - 60.0).abs() < 0.5, "{:?}", fps[0]);
        assert!((fps[0].low - 60.0).abs() < 0.5, "{:?}", fps[0]);
    }
    #[test]
    fn a_stutter_shows_in_the_one_percent_low() {
        let mut a = Activity::default();
        frames(&mut a, 10, Source::Dxgi, 100, 0, 1.0);
        // one 100 ms hitch, then 100 fps again
        frames(&mut a, 10, Source::Dxgi, 100, F + F / 10, 0.89);
        let (fps, _) = a.take(2 * F, F);
        assert!(fps[0].fps > 90.0 && fps[0].fps < 100.0, "{:?}", fps[0]);
        // about 200 frames: the slowest 1% are the hitch (0.99 s to 1.10 s) and one 10 ms frame: 60 ms
        assert!((fps[0].low - 16.67).abs() < 0.2, "{:?}", fps[0]);
    }
    #[test]
    fn one_frame_seen_twice_counts_once() {
        let mut a = Activity::default();
        frames(&mut a, 10, Source::Dxgi, 60, 0, 2.0);
        frames(&mut a, 10, Source::KernelHistory, 60, 5, 2.0);
        frames(&mut a, 20, Source::KernelPresent, 30, 0, 2.0);
        let (fps, _) = a.take(2 * F, F);
        assert_eq!(fps.iter().map(|f| (f.pid, f.fps.round() as i32)).collect::<Vec<_>>(), vec![(10, 60), (20, 30)]);
    }
    #[test]
    fn a_program_that_stopped_drawing_disappears() {
        let mut a = Activity::default();
        frames(&mut a, 10, Source::D3d9, 60, 0, 1.0);
        assert_eq!(a.take(2 * F, F).0.len(), 1);
        assert!(a.take(4 * F, F).0.is_empty());
        assert!(a.frames.is_empty());
    }
    #[test]
    fn out_of_order_frames_are_sorted() {
        let mut a = Activity::default();
        for t in [3, 1, 2, 0, 5, 4] {
            a.present(1, Source::Dxgi, t * F / 10);
        }
        let (fps, _) = a.take(F, F);
        assert!((fps[0].fps - 10.0).abs() < 0.01 && (fps[0].low - 10.0).abs() < 0.01, "{:?}", fps[0]);
    }
    #[test]
    fn network_use_is_bytes_per_second_since_the_last_tick() {
        let mut a = Activity::default();
        a.traffic(1, 999, true);
        // the first tick has no period to divide by
        assert!(a.take(0, F).1.is_empty());
        a.traffic(1, 1_000_000, true);
        a.traffic(1, 4_000, false);
        a.traffic(2, 6_000_000, false);
        let (_, net) = a.take(2 * F, F);
        assert_eq!(net, vec![NetUse { pid: 2, down: 0.0, up: 3_000_000.0 }, NetUse { pid: 1, down: 500_000.0, up: 2_000.0 }]);
        // counted once
        assert!(a.take(4 * F, F).1.is_empty());
    }
    #[test]
    fn lists_are_capped() {
        let mut a = Activity::default();
        a.take(0, F);
        for pid in 0..50 {
            frames(&mut a, pid, Source::Dxgi, 30 + pid as i64, 0, 1.0);
            a.traffic(pid, 1000 + pid, true);
        }
        let (fps, net) = a.take(F, F);
        assert_eq!((fps.len(), net.len()), (MAX_FPS, MAX_NET));
        assert_eq!(fps[0].pid, 49);
        assert_eq!(net[0].pid, 49);
    }
    #[test]
    fn a_flood_of_frames_is_bounded() {
        let mut a = Activity::default();
        for i in 0..(MAX_FRAMES as i64 * 3) {
            a.present(1, Source::Dxgi, i);
        }
        assert_eq!(a.frames[&1][0].len(), MAX_FRAMES);
    }
}
