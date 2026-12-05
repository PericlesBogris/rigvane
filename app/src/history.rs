//! What the widget measured since it started, kept in memory for the History
//! page: one averaged sample every few seconds, for up to a day.

use std::collections::VecDeque;

/// Seconds averaged into one stored sample.
pub const BUCKET_S: f64 = 5.0;
/// A day of samples.
pub const KEEP: usize = (24.0 * 3600.0 / BUCKET_S) as usize;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Series {
    Down,
    Up,
    Cpu,
    Ram,
    Gpu,
    CpuTemp,
    GpuTemp,
    Ping,
    CpuPower,
    /// Frame rate of the game in front.
    Fps,
}

pub const N: usize = 10;

/// One reading of every series; `None` where there was nothing to read.
pub type Values = [Option<f32>; N];

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sample {
    /// Seconds since the app started, at the start of the bucket.
    pub t: f64,
    pub v: Values,
}

#[derive(Default)]
pub struct History {
    samples: VecDeque<Sample>,
    bucket: Option<u64>,
    sum: [f64; N],
    count: [u32; N],
}

impl History {
    /// Add a reading taken `t` seconds after the app started.
    pub fn push(&mut self, t: f64, v: Values) {
        let b = (t / BUCKET_S).max(0.0) as u64;
        if self.bucket.is_some_and(|cur| cur != b) {
            self.flush();
        }
        self.bucket = Some(b);
        for i in 0..N {
            if let Some(x) = v[i].filter(|x| x.is_finite()) {
                self.sum[i] += x as f64;
                self.count[i] += 1;
            }
        }
    }

    fn flush(&mut self) {
        let Some(b) = self.bucket.take() else { return };
        let mut v = [None; N];
        for i in 0..N {
            if self.count[i] > 0 {
                v[i] = Some((self.sum[i] / self.count[i] as f64) as f32);
            }
        }
        (self.sum, self.count) = ([0.0; N], [0; N]);
        self.samples.push_back(Sample { t: b as f64 * BUCKET_S, v });
        while self.samples.len() > KEEP {
            self.samples.pop_front();
        }
    }

    pub fn len(&self) -> usize {
        self.samples.len()
    }

    /// An hour of made-up readings, for the demo mode.
    pub fn sample_hour() -> Self {
        let mut h = Self::default();
        let mut t = 0.0;
        while t <= 3600.0 {
            let w = |period: f64, phase: f64| ((t / period + phase).sin() * 0.5 + 0.5) as f32;
            let busy = w(260.0, 0.0) * w(47.0, 1.0);
            h.push(
                t,
                [
                    Some(busy * 42e6 + w(13.0, 0.0) * 2e6),
                    Some(w(90.0, 2.0) * w(31.0, 0.5) * 6e6),
                    Some(8.0 + busy * 55.0 + w(9.0, 0.3) * 6.0),
                    Some(48.0 + w(900.0, 1.0) * 14.0),
                    Some(12.0 + w(400.0, 2.5) * w(60.0, 0.0) * 70.0),
                    Some(46.0 + busy * 22.0),
                    Some(41.0 + w(400.0, 2.5) * 24.0),
                    Some(14.0 + w(21.0, 0.0) * 5.0 + if w(700.0, 4.0) > 0.97 { 60.0 } else { 0.0 }),
                    Some(18.0 + busy * 70.0),
                    (w(1800.0, 0.5) > 0.6).then(|| 120.0 + w(17.0, 0.0) * 25.0),
                ],
            );
            t += BUCKET_S;
        }
        h
    }

    /// The series over the last `range` seconds before `now`, as `n` columns
    /// from oldest to newest. A column with no reading is `None`. The last
    /// column holds the bucket still being filled, so the graph reaches "now";
    /// columns are counted in whole buckets back from it, so a sample never
    /// jumps between two columns from one frame to the next.
    pub fn columns(&self, s: Series, now: f64, range: f64, n: usize) -> Vec<Option<f32>> {
        let mut sum = vec![0.0f64; n];
        let mut count = vec![0u32; n];
        if n == 0 || !(range > 0.0) {
            return vec![None; n];
        }
        let newest = (now / BUCKET_S).max(0.0) as u64;
        let per_col = range / n as f64;
        let mut add = |bucket: u64, x: f32| {
            let back = (newest.saturating_sub(bucket) as f64 * BUCKET_S / per_col) as usize;
            if bucket <= newest && back < n {
                sum[n - 1 - back] += x as f64;
                count[n - 1 - back] += 1;
            }
            back < n
        };
        let i = s as usize;
        if let Some(b) = self.bucket.filter(|_| self.count[i] > 0) {
            add(b, (self.sum[i] / self.count[i] as f64) as f32);
        }
        for smp in self.samples.iter().rev() {
            let bucket = (smp.t / BUCKET_S).round() as u64;
            match smp.v[i] {
                Some(x) => {
                    if !add(bucket, x) {
                        break;
                    }
                }
                None if newest.saturating_sub(bucket) as f64 * BUCKET_S >= range => break,
                None => {}
            }
        }
        (0..n).map(|i| (count[i] > 0).then(|| (sum[i] / count[i] as f64) as f32)).collect()
    }
}

/// (average, highest) of the columns that have a reading.
pub fn stats(cols: &[Option<f32>]) -> Option<(f32, f32)> {
    let vals: Vec<f32> = cols.iter().flatten().copied().collect();
    if vals.is_empty() {
        return None;
    }
    Some((vals.iter().sum::<f32>() / vals.len() as f32, vals.iter().copied().fold(f32::MIN, f32::max)))
}

/// A round upper bound for a graph whose highest value is `max`: 1, 2 or 5 times a power of ten.
pub fn nice_ceiling(max: f32) -> f32 {
    if !(max > 0.0) {
        return 1.0;
    }
    let pow = 10f32.powf(max.log10().floor());
    [1.0, 2.0, 5.0, 10.0].into_iter().map(|m| m * pow).find(|c| *c >= max).unwrap_or(10.0 * pow)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn only(s: Series, x: f32) -> Values {
        let mut v = [None; N];
        v[s as usize] = Some(x);
        v
    }

    #[test]
    fn readings_in_one_bucket_are_averaged() {
        let mut h = History::default();
        h.push(0.0, only(Series::Cpu, 10.0));
        h.push(1.0, only(Series::Cpu, 30.0));
        assert_eq!(h.len(), 0); // the bucket is still open
        h.push(5.0, only(Series::Cpu, 50.0));
        assert_eq!(h.len(), 1);
        assert_eq!(h.columns(Series::Cpu, 5.0, 10.0, 2), vec![Some(20.0), Some(50.0)]);
    }

    #[test]
    fn the_bucket_still_being_filled_is_the_last_column() {
        let mut h = History::default();
        h.push(0.0, only(Series::Cpu, 10.0));
        h.push(2.0, only(Series::Cpu, 30.0));
        assert_eq!(h.columns(Series::Cpu, 3.0, 300.0, 60).last(), Some(&Some(20.0)));
    }

    #[test]
    fn at_five_minutes_every_stored_sample_has_its_own_column() {
        let mut h = History::default();
        for i in 0..200 {
            h.push(i as f64 * BUCKET_S + 0.3, only(Series::Ram, i as f32));
        }
        // whatever the moment inside the bucket, no column is empty and none holds two samples
        for late in [0.31, 1.7, 4.99] {
            let cols = h.columns(Series::Ram, 199.0 * BUCKET_S + late, 300.0, 60);
            let want: Vec<Option<f32>> = (140..200).map(|i| Some(i as f32)).collect();
            assert_eq!(cols, want);
        }
    }

    #[test]
    fn a_missing_reading_does_not_count_as_zero() {
        let mut h = History::default();
        h.push(0.0, only(Series::Ping, 40.0));
        h.push(1.0, [None; N]);
        h.push(2.0, only(Series::Ping, f32::NAN));
        h.push(6.0, [None; N]);
        h.push(11.0, [None; N]);
        assert_eq!(h.columns(Series::Ping, 11.0, 15.0, 3), vec![Some(40.0), None, None]);
        assert_eq!(h.columns(Series::CpuTemp, 11.0, 15.0, 3), vec![None, None, None]);
    }

    #[test]
    fn keeps_at_most_a_day() {
        let mut h = History::default();
        for i in 0..(KEEP + 50) {
            h.push(i as f64 * BUCKET_S, only(Series::Ram, 1.0));
        }
        assert_eq!(h.len(), KEEP);
    }

    #[test]
    fn columns_cover_only_the_asked_range_oldest_first() {
        let mut h = History::default();
        for i in 0..=20 {
            h.push(i as f64 * BUCKET_S, only(Series::Down, i as f32));
        }
        // buckets 0..=20 hold the values 0..=20 (the last one still open); 20 s is the newest four
        assert_eq!(h.columns(Series::Down, 100.0, 20.0, 4), vec![Some(17.0), Some(18.0), Some(19.0), Some(20.0)]);
        assert_eq!(h.columns(Series::Down, 100.0, 20.0, 2), vec![Some(17.5), Some(19.5)]);
        assert!(h.columns(Series::Down, 100.0, 20.0, 0).is_empty());
        assert_eq!(h.columns(Series::Down, 100.0, 0.0, 2), vec![None, None]);
    }

    #[test]
    fn stats_skip_empty_columns() {
        assert_eq!(stats(&[None, Some(2.0), Some(4.0)]), Some((3.0, 4.0)));
        assert_eq!(stats(&[None, None]), None);
    }

    #[test]
    fn ceilings_are_round() {
        assert_eq!(nice_ceiling(0.0), 1.0);
        assert_eq!(nice_ceiling(37.0), 50.0);
        assert_eq!(nice_ceiling(100.0), 100.0);
        assert_eq!(nice_ceiling(1300.0), 2000.0);
        assert_eq!(nice_ceiling(0.3), 0.5);
    }
}
