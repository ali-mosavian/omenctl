use std::{
    path::Path,
    time::{Duration, Instant},
};

use super::number;

pub(super) const PACKAGE: &str = "/sys/class/powercap/intel-rapl:0";

#[derive(Default)]
pub(super) struct Power {
    last: Option<(u64, Instant)>,
    range: Option<u64>,
}

fn watts(previous: u64, now: u64, range: u64, elapsed: Duration) -> Option<u16> {
    if previous >= range || now >= range || !(0.25..=1.5).contains(&elapsed.as_secs_f64()) {
        return None;
    }
    let energy = if now >= previous {
        now - previous
    } else {
        range - previous + now
    };
    let w = energy as f64 / elapsed.as_secs_f64() / 1e6;
    (1.0..=350.0).contains(&w).then(|| w.round() as u16)
}

impl Power {
    pub(super) fn sample(&mut self) -> Option<u16> {
        let previous = self.last.take();
        let package = Path::new(PACKAGE);
        let range = *self.range.get_or_insert_with(|| {
            number(&package.join("max_energy_range_uj")).unwrap_or_default()
        });
        if range == 0 {
            self.range = None;
            return None;
        }
        let energy = number(&package.join("energy_uj")).ok()?;
        let t = Instant::now();
        self.last = Some((energy, t));
        let (old, start) = previous?;
        watts(old, energy, range, t - start)
    }
}

#[test]
fn package_energy_wrap_preserves_a_190w_burst_but_resets_and_pauses_are_ignored() {
    let interval = Duration::from_millis(500);
    let range = 262143328850;
    assert_eq!(
        watts(range - 50000000, 45000000, range, interval),
        Some(190)
    );
    assert_eq!(watts(1000000000, 1, range, interval), None);
    assert_eq!(watts(0, 85000000, range, interval), Some(170));
    assert_eq!(watts(0, 85000000, range, Duration::from_secs(3)), None);
}
