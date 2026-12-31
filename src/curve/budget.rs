use super::{number, power::PACKAGE};
use crate::Result;
use std::{fs, path::Path};

pub(super) const TARGET: u16 = 82;
const BASE: u16 = 170;
const LOW: u16 = 150;
const HIGH: u16 = 195;
const LIMIT: &str = "constraint_0_power_limit_uw";
const WINDOW: &str = "constraint_0_time_window_us";
const MARKER: &str = "/run/omen-fan/power-active";
const STOCK_US: u64 = 55_967_744;
const ACTIVE_US: u64 = STOCK_US / 8;

struct Policy {
    watts: u16,
    average: f64,
    hot: u8,
    cool: u8,
}

impl Default for Policy {
    fn default() -> Self {
        Self {
            watts: BASE,
            average: TARGET.into(),
            hot: 0,
            cool: 0,
        }
    }
}

impl Policy {
    fn step(&mut self, temp: u16, draw: u16, pump: u16) -> u16 {
        self.average += (f64::from(temp) - self.average) / 8.0;
        let error = self.average - f64::from(TARGET);
        if temp >= 86 || error >= 0.7 {
            self.cool = 0;
            self.hot += 1;
            if self.hot >= if temp >= 86 { 2 } else { 6 } {
                self.hot = 0;
                let cut = if temp >= 86 {
                    3
                } else if error >= 1.5 {
                    2
                } else {
                    1
                };
                self.watts = LOW.max(self.watts - cut);
            }
        } else {
            self.hot = 0;
            if error < -1.0
                && temp <= TARGET
                && draw >= self.watts - 5
                && (2900..=3300).contains(&pump)
            {
                self.cool += 1;
                if self.cool >= 20 {
                    self.cool = 0;
                    self.watts = HIGH.min(self.watts + 1);
                }
            } else {
                self.cool = 0;
            }
        }
        self.watts
    }
}

fn set(root: &Path, file: &str, value: u64) -> Result<()> {
    let path = root.join(file);
    fs::write(&path, value.to_string())?;
    if number(&path)? != value {
        return Err(format!("unexpected readback on {file}").into());
    }
    Ok(())
}

fn reset(root: &Path, marker: &Path) -> Result<()> {
    if !marker.try_exists()? {
        return Ok(());
    }
    set(root, LIMIT, u64::from(BASE) * 1_000_000)?;
    set(root, WINDOW, STOCK_US)?;
    fs::remove_file(marker)?;
    Ok(())
}

pub(super) fn restore() -> Result<()> {
    reset(Path::new(PACKAGE), Path::new(MARKER))
}

pub(super) struct Budget {
    enabled: bool,
    active: bool,
    policy: Policy,
}

impl Budget {
    pub(super) fn new(service: bool) -> Self {
        Self {
            enabled: service && std::env::var("OMENCTL_ADAPTIVE_POWER").as_deref() == Ok("1"),
            active: false,
            policy: Policy::default(),
        }
    }

    pub(super) fn active(&self) -> bool {
        self.active && self.enabled
    }

    pub(super) fn update(&mut self, input: Option<(u16, u16, u16)>) {
        if !self.enabled {
            return;
        }
        if let Err(e) = self.apply(Path::new(PACKAGE), Path::new(MARKER), input) {
            eprintln!("Adaptive power disabled: {e}");
            self.enabled = false;
            if self.active {
                if let Err(e) = restore() {
                    eprintln!("Power restore failed: {e}");
                }
            }
        }
    }

    fn apply(&mut self, root: &Path, marker: &Path, input: Option<(u16, u16, u16)>) -> Result<()> {
        let Some((temp, draw, pump)) = input else {
            if self.active {
                reset(root, marker)?;
                self.active = false;
                self.policy = Policy::default();
            }
            return Ok(());
        };
        if !self.active {
            if draw < 140 {
                return Ok(());
            }
            if fs::read_to_string(root.join("name"))?.trim() != "package-0"
                || fs::read_to_string(root.join("constraint_0_name"))?.trim() != "long_term"
                || number(&root.join(LIMIT))? != u64::from(BASE) * 1_000_000
                || number(&root.join(WINDOW))? != STOCK_US
                || number(&root.join("constraint_1_power_limit_uw"))? != 250_000_000
            {
                return Err("unexpected RAPL configuration".into());
            }
            fs::File::create_new(marker)?;
            self.active = true;
            // The stock 56 s window allowed 195 W for 114 s even at a 170 W limit.
            set(root, WINDOW, ACTIVE_US)?;
        }
        let old = self.policy.watts;
        let target = self.policy.step(temp, draw, pump);
        if target != old {
            set(root, LIMIT, u64::from(target) * 1_000_000)?;
        }
        Ok(())
    }
}

#[test]
fn short_spikes_do_not_cut_power_and_recovery_needs_sustained_headroom() {
    let mut p = Policy::default();
    assert_eq!(p.step(87, 195, 3000), BASE);
    for _ in 0..600 {
        p.step(85, 180, 3000);
    }
    assert_eq!(p.watts, LOW);
    for _ in 0..600 {
        p.step(75, 130, 3000);
    }
    for _ in 0..600 {
        p.step(75, 195, 2000);
    }
    assert_eq!(p.watts, LOW);
    for _ in 0..19 {
        p.step(79, 195, 3000);
    }
    assert_eq!(p.watts, LOW);
    assert_eq!(p.step(79, 195, 3000), LOW + 1);
    for _ in 0..1200 {
        p.step(79, 195, 3000);
    }
    assert_eq!(p.watts, HIGH);
}

#[test]
fn idle_and_stop_restore_long_term_settings_without_touching_boost() -> Result<()> {
    let dir = std::env::temp_dir().join(format!("omenctl-rapl-{}", std::process::id()));
    fs::create_dir(&dir)?;
    let marker = dir.join("power-active");
    let boost = "constraint_1_power_limit_uw";
    for (name, value) in [
        ("name", "package-0"),
        ("constraint_0_name", "long_term"),
        (LIMIT, "170000000"),
        (WINDOW, "55967744"),
        (boost, "250000000"),
    ] {
        fs::write(dir.join(name), value)?;
    }
    let mut budget = Budget {
        enabled: true,
        active: false,
        policy: Policy::default(),
    };
    for _ in 0..40 {
        budget.apply(&dir, &marker, Some((84, 190, 3000)))?;
    }
    assert!(number(&dir.join(LIMIT))? < 170000000);
    assert_eq!(number(&dir.join(WINDOW))?, ACTIVE_US);
    budget.apply(&dir, &marker, None)?;
    assert_eq!(number(&dir.join(LIMIT))?, 170000000);
    assert_eq!(number(&dir.join(WINDOW))?, STOCK_US);
    for _ in 0..40 {
        budget.apply(&dir, &marker, Some((78, 190, 3000)))?;
    }
    assert!(number(&dir.join(LIMIT))? > 170000000);
    reset(&dir, &marker)?;
    assert_eq!(number(&dir.join(LIMIT))?, 170000000);
    assert_eq!(number(&dir.join(WINDOW))?, STOCK_US);
    assert_eq!(number(&dir.join(boost))?, 250000000);
    assert!(!marker.exists());
    fs::remove_dir_all(dir)?;
    Ok(())
}
