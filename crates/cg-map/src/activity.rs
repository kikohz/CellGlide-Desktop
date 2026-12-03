//! What is moving now, from running totals per place: the map refreshes every couple of seconds
//! and compares with the totals about [`WINDOW`] earlier. Ported from CellProxy MapTypes.swift
//! (`MapActivity`).

use crate::places::Place;
use std::collections::HashMap;
use std::time::{Duration, Instant};

/// How far back "now" reaches: a place idle this long loses its arc.
pub const WINDOW: Duration = Duration::from_secs(6);
/// The shortest span a rate is computed over, so two refreshes in a row cannot divide by ~0.
const MIN_SPAN: f64 = 0.5;

/// Running (uploaded, downloaded) byte totals per place id.
pub type Totals = HashMap<String, (u64, u64)>;

#[derive(Debug, Clone)]
pub(crate) struct Sample {
    pub(crate) time: Instant,
    pub(crate) totals: Totals,
}

/// Recent totals per place, to tell what is moving now from what moved earlier.
#[derive(Debug, Default)]
pub struct Activity {
    samples: Vec<Sample>,
}

impl Activity {
    pub fn new() -> Self {
        Self::default()
    }

    /// Rates for `current`, then keeps it: the newest sample at least a window old stays as the
    /// baseline, with everything after it.
    pub fn record(&mut self, current: &Totals, now: Instant) -> HashMap<String, (f64, f64)> {
        let rates = rates(current, &self.samples, now);
        self.samples.push(Sample {
            time: now,
            totals: current.clone(),
        });
        if let Some(baseline) = self
            .samples
            .iter()
            .rposition(|s| now.saturating_duration_since(s.time) >= WINDOW)
        {
            self.samples.drain(..baseline);
        }
        rates
    }

    /// Markers grow with the log of the traffic, so small places stay visible.
    pub fn weighted(mut places: Vec<Place>) -> Vec<Place> {
        let logs: Vec<f64> = places
            .iter()
            .map(|p| (p.bytes.max(1) as f64).log10())
            .collect();
        let top = logs.iter().copied().fold(f64::NEG_INFINITY, f64::max);
        let bottom = logs.iter().copied().fold(f64::INFINITY, f64::min);
        for (place, value) in places.iter_mut().zip(logs) {
            place.weight = if top > bottom {
                (value - bottom) / (top - bottom)
            } else {
                1.0
            };
        }
        places
    }
}

/// Bytes a second for each place since the oldest kept sample (about a window ago). A place
/// missing from that sample started since, so all of its bytes count. Nothing before the first
/// sample is known, so the first refresh shows no activity.
pub(crate) fn rates(
    current: &Totals,
    samples: &[Sample],
    now: Instant,
) -> HashMap<String, (f64, f64)> {
    let Some(baseline) = samples.first() else {
        return HashMap::new();
    };
    let seconds = now
        .saturating_duration_since(baseline.time)
        .as_secs_f64()
        .max(MIN_SPAN);
    current
        .iter()
        .map(|(id, &(up, down))| {
            let (up_before, down_before) = baseline.totals.get(id).copied().unwrap_or((0, 0));
            // Totals only fall when sharing restarts; that is no traffic, not negative traffic.
            let up = up.saturating_sub(up_before);
            let down = down.saturating_sub(down_before);
            (id.clone(), (up as f64 / seconds, down as f64 / seconds))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::places::{Path, Place};

    fn totals(entries: &[(&str, u64, u64)]) -> Totals {
        entries
            .iter()
            .map(|&(id, up, down)| (id.to_string(), (up, down)))
            .collect()
    }

    fn secs(n: u64) -> Duration {
        Duration::from_secs(n)
    }

    fn place(id: &str, bytes: i64) -> Place {
        Place {
            id: id.into(),
            service: id.into(),
            site: String::new(),
            location: "X".into(),
            lat: 0.0,
            lon: 0.0,
            bytes,
            upload_rate: 0.0,
            download_rate: 0.0,
            path: Path::Phone,
            address: String::new(),
            addresses: 0,
            weight: 0.0,
        }
    }

    #[test]
    fn first_record_has_no_rates() {
        let mut activity = Activity::new();
        assert!(
            activity
                .record(&totals(&[("a", 10, 100)]), Instant::now())
                .is_empty()
        );
    }

    #[test]
    fn rates_since_the_oldest_kept_sample() {
        let start = Instant::now();
        let mut activity = Activity::new();
        activity.record(&totals(&[("a", 0, 1000)]), start);
        let rates = activity.record(&totals(&[("a", 600, 7000), ("b", 0, 50)]), start + secs(2));
        assert_eq!(rates["a"], (300.0, 3000.0));
        // A place missing from the baseline started since: all of its bytes count.
        assert_eq!(rates["b"], (0.0, 25.0));
    }

    #[test]
    fn rates_never_negative_when_totals_drop() {
        let start = Instant::now();
        let samples = [Sample {
            time: start,
            totals: totals(&[("a", 500, 500)]),
        }];
        let rates = rates(&totals(&[("a", 100, 900)]), &samples, start + secs(2));
        assert_eq!(rates["a"], (0.0, 200.0));
    }

    #[test]
    fn two_refreshes_in_a_row_do_not_divide_by_almost_nothing() {
        let start = Instant::now();
        let mut activity = Activity::new();
        activity.record(&totals(&[("a", 0, 0)]), start);
        let rates = activity.record(&totals(&[("a", 0, 100)]), start + Duration::from_millis(10));
        assert_eq!(rates["a"], (0.0, 200.0));
    }

    #[test]
    fn baseline_moves_forward_once_a_window_old() {
        let start = Instant::now();
        let mut activity = Activity::new();
        // Every 2 s, 600 bytes a second until 8 s, then nothing.
        for second in (0..=8).step_by(2) {
            activity.record(&totals(&[("a", 0, second * 600)]), start + secs(second));
        }
        // Baseline is now the 2 s sample (newest at least 6 s old): (4800 - 1200) / 8 at 10 s.
        let at10 = activity.record(&totals(&[("a", 0, 4800)]), start + secs(10));
        assert!((at10["a"].1 - (4800.0 - 1200.0) / 8.0).abs() < 0.001);
        activity.record(&totals(&[("a", 0, 4800)]), start + secs(12));
        activity.record(&totals(&[("a", 0, 4800)]), start + secs(14));
        let at16 = activity.record(&totals(&[("a", 0, 4800)]), start + secs(16));
        assert_eq!(at16["a"].1, 0.0, "quiet for a whole window: no activity");
    }

    #[test]
    fn weights_follow_the_log_of_the_bytes() {
        let weighted = Activity::weighted(vec![
            place("a", 1_000_000),
            place("b", 1_000),
            place("c", 1),
        ]);
        let weights: Vec<f64> = weighted.iter().map(|p| p.weight).collect();
        assert_eq!(weights, [1.0, 0.5, 0.0]);
        assert_eq!(Activity::weighted(vec![place("a", 5)])[0].weight, 1.0);
        assert!(Activity::weighted(Vec::new()).is_empty());
    }

    #[test]
    fn weight_is_one_when_all_equal() {
        let weighted = Activity::weighted(vec![place("a", 700), place("b", 700), place("c", 700)]);
        assert!(weighted.iter().all(|p| p.weight == 1.0));
    }
}
