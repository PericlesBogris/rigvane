//! The results of a server's checks over the last day: response times for the
//! graph on the Servers page, and the share of checks that answered.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

/// How far back the log reaches.
pub const KEEP: Duration = Duration::from_secs(24 * 3600);

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Check {
    pub at: Instant,
    pub ok: bool,
    /// Response time; `None` when there was no answer.
    pub ms: Option<f32>,
}

#[derive(Clone, Debug, Default)]
pub struct Log {
    checks: VecDeque<Check>,
}

impl Log {
    pub fn push(&mut self, at: Instant, ok: bool, ms: Option<f32>) {
        self.checks.push_back(Check { at, ok, ms });
        while self.checks.front().is_some_and(|c| at.saturating_duration_since(c.at) > KEEP) {
            self.checks.pop_front();
        }
    }

    /// Checks of the last `window` before `now`, oldest first.
    pub fn recent(&self, now: Instant, window: Duration) -> impl Iterator<Item = &Check> {
        self.checks.iter().filter(move |c| now.saturating_duration_since(c.at) <= window)
    }

    /// Percent of the checks in `window` that answered; `None` without checks.
    pub fn uptime(&self, now: Instant, window: Duration) -> Option<f32> {
        let (mut n, mut ok) = (0u32, 0u32);
        for c in self.recent(now, window) {
            n += 1;
            ok += c.ok as u32;
        }
        (n > 0).then(|| ok as f32 / n as f32 * 100.0)
    }

    /// Average response time of the answered checks in `window`.
    pub fn avg_ms(&self, now: Instant, window: Duration) -> Option<f32> {
        let v: Vec<f32> = self.recent(now, window).filter(|c| c.ok).filter_map(|c| c.ms).collect();
        (!v.is_empty()).then(|| v.iter().sum::<f32>() / v.len() as f32)
    }

    pub fn len(&self) -> usize {
        self.checks.len()
    }
}

/// "99.8%", "100%", "0%": one decimal only when it says something. Rounded
/// down, so anything short of every check answering stays below 100%.
pub fn pct_text(p: f32) -> String {
    let tenths = (p.clamp(0.0, 100.0) * 10.0 + 1e-3).floor();
    if p >= 10.0 && tenths % 10.0 != 0.0 {
        format!("{:.1}%", tenths / 10.0)
    } else {
        format!("{:.0}%", (tenths / 10.0).floor())
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Grade {
    Good,
    Warn,
    Bad,
}

/// How an uptime percent reads: 99% and up is good, 90% and up a warning.
pub fn grade(p: f32) -> Grade {
    if p >= 99.0 {
        Grade::Good
    } else if p >= 90.0 {
        Grade::Warn
    } else {
        Grade::Bad
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uptime_and_average_count_only_the_window() {
        let t0 = Instant::now();
        let mut l = Log::default();
        l.push(t0, true, Some(100.0));
        l.push(t0 + Duration::from_secs(60), false, None);
        l.push(t0 + Duration::from_secs(120), true, Some(300.0));
        l.push(t0 + Duration::from_secs(180), true, Some(200.0));
        let now = t0 + Duration::from_secs(180);
        assert_eq!(l.uptime(now, KEEP), Some(75.0));
        assert_eq!(l.avg_ms(now, KEEP), Some(200.0));
        // under two minutes back: only the 300 and 200 ms checks (the failure, 2 min ago, is outside)
        assert_eq!(l.uptime(now, Duration::from_secs(119)), Some(100.0));
        assert_eq!(l.avg_ms(now, Duration::from_secs(119)), Some(250.0));
        assert_eq!(Log::default().uptime(now, KEEP), None);
        assert_eq!(Log::default().avg_ms(now, KEEP), None);
    }

    #[test]
    fn keeps_one_day() {
        let t0 = Instant::now();
        let mut l = Log::default();
        for i in 0..(24 * 60 + 30) {
            l.push(t0 + Duration::from_secs(i * 60), true, Some(1.0));
        }
        assert_eq!(l.len(), 24 * 60 + 1);
    }

    #[test]
    fn percent_texts() {
        assert_eq!(pct_text(100.0), "100%");
        // One failed check in a day never reads as a perfect 100%.
        assert_eq!(pct_text(99.98), "99.9%");
        assert_eq!(pct_text(99.8), "99.8%");
        assert_eq!(pct_text(50.0), "50%");
        assert_eq!(pct_text(3.3), "3%");
    }

    #[test]
    fn uptime_grades_use_percent() {
        assert_eq!(grade(100.0), Grade::Good);
        assert_eq!(grade(99.0), Grade::Good);
        assert_eq!(grade(98.9), Grade::Warn);
        assert_eq!(grade(90.0), Grade::Warn);
        assert_eq!(grade(89.9), Grade::Bad);
        assert_eq!(grade(1.0), Grade::Bad);
    }
}
