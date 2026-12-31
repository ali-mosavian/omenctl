use crate::Result;

const FLOOR: [u8; 2] = [30, 48];
pub(super) const MAX: [u8; 2] = [51, 80];
const SUSTAINED: [u8; 2] = [43, 72];
pub(super) const BOOST: [u8; 2] = [60, 90];

const SETPOINT: u16 = 81;
const BIAS: [u8; 2] = [39, 68];
const KP: f64 = 3.2;
const KI: f64 = 0.025;

fn output(temp: u16, correction: f64) -> [u8; 2] {
    match temp {
        ..=75 => FLOOR,
        76 => [31, 51],
        77 => [32, 54],
        78 => [32, 56],
        79 => [32, 58],
        86.. => MAX,
        _ => std::array::from_fn(|i| {
            (f64::from(BIAS[i]) + correction)
                .round()
                .clamp(f64::from([36, 63][i]), f64::from(MAX[i])) as u8
        }),
    }
}

#[derive(Clone, Copy)]
pub(super) struct Request {
    ec: u16,
    pub(super) temp: u16,
    pub(super) watts: Option<u16>,
    pub(super) peak: u16,
    pub(super) pump_rpm: u16,
    pub(super) managed: bool,
}
impl Request {
    pub(super) fn new(ec: u16, peak: u16) -> Result<Self> {
        if !(15..89).contains(&ec) || !(15..93).contains(&peak) {
            return Err("temperature outside curve".into());
        }
        Ok(Self {
            ec,
            temp: ec.max(peak),
            watts: None,
            pump_rpm: 0,
            managed: false,
            peak,
        })
    }

    pub(super) fn predictive(self) -> bool {
        self.watts.is_some_and(|w| w >= 140)
    }
    pub(super) fn ended(self) -> bool {
        self.peak < 60 && self.temp < 80 && self.watts.is_some_and(|w| w < 65)
    }
    fn quiet(self) -> bool {
        self.managed && (2900..=3300).contains(&self.pump_rpm)
    }

    fn minimum(self) -> [u8; 2] {
        match self.watts {
            Some(140..) if self.quiet() => BIAS,
            Some(181..) => BOOST,
            Some(165..=175) if self.temp < SETPOINT && (2900..=3300).contains(&self.pump_rpm) => {
                BIAS
            }
            Some(165..) => SUSTAINED,
            Some(140..) => BIAS,
            _ => FLOOR,
        }
    }

    fn error(self) -> f64 {
        f64::from(self.temp)
            - f64::from(if self.quiet() {
                super::budget::TARGET
            } else {
                SETPOINT
            })
    }
}

#[cfg(test)]
pub(super) fn target(ec: u16, peak: u16) -> Result<[u8; 2]> {
    let req = Request::new(ec, peak)?;
    Ok(output(req.temp, KP * req.error()))
}

// At 32% the intake measured about 1 dB above idle. Keep it steady across batches.
pub(super) struct Intake(u8);

impl Intake {
    pub(super) fn start(actual: u16) -> Option<Self> {
        (15..=40)
            .contains(&actual)
            .then(|| Self(actual.max(18) as u8))
    }
    pub(super) fn advance(&mut self, req: Request, ec: u16) -> u8 {
        let goal = match req.temp {
            _ if req.ended() => 18,
            _ if req.managed && req.predictive() => 40,
            _ if req.watts.is_some_and(|w| w >= 165) => 40,
            82.. => 40,
            _ if req.predictive() => self.0.max(32),
            _ if ec <= 73 && req.temp < 78 => 18,
            _ if self.0 > 32 && req.temp >= 81 => self.0,
            _ => 32,
        };
        self.0 = goal.clamp(self.0 - 1, self.0 + 1);
        self.0
    }
}

pub(super) struct Ramp {
    duty: [u8; 2],
    streak: [i8; 2],
    filtered: f64,
    integral: f64,
    cool_ticks: u8,
    boosting: bool,
}

impl Ramp {
    pub(super) fn start(current: [u8; 2], request: Request) -> Option<Self> {
        if (!request.predictive() && (current[0] < 18 || current[1] < 36))
            || current[0] > BOOST[0]
            || current[1] > BOOST[1]
        {
            return None;
        }
        Some(Self {
            boosting: false,
            duty: [current[0].max(10), current[1].max(31)],
            streak: [0; 2],
            filtered: request.error().clamp(-4.0, 0.0),
            integral: 0.0,
            cool_ticks: if request.temp < 80 { 21 } else { 0 },
        })
    }

    fn goals(&mut self, req: Request) -> [u8; 2] {
        // Preserve the learned duty through brief gaps between batches.
        if req.temp < 80 {
            self.cool_ticks = self.cool_ticks.saturating_add(1);
            if self.cool_ticks <= 20 {
                // Don't reset a pending cooldown above bias on every batch boundary.
                return std::array::from_fn(|i| self.duty[i].min(BIAS[i]));
            }
        } else {
            self.cool_ticks = 0;
        }
        if req.temp < 80 || req.temp > 85 {
            self.filtered = 0.0;
            self.integral = 0.0;
            return output(req.temp, 0.0);
        }

        // Smooth whole-degree readings over roughly four seconds. The hot override is raw.
        self.filtered += (req.error() - self.filtered) / 8.0;
        let p = KP * self.filtered;
        let next = self.integral + KI * 0.5 * req.error();
        // Both channels reach the upper limit twelve points above bias.
        if (p + next < 12.0 || req.error() < 0.0) && (p + next > -5.0 || req.error() > 0.0) {
            self.integral = next.clamp(-4.0, 12.0);
        }
        output(req.temp, p + self.integral)
    }

    pub(super) fn advance(&mut self, req: Request) -> [u8; 2] {
        // Start ramping immediately, but confirm a boost before exceeding the 170 W speeds.
        let boost = !req.quiet() && req.watts.is_some_and(|w| w >= 181);
        let minimum = if boost && !self.boosting {
            SUSTAINED
        } else {
            req.minimum()
        };
        self.boosting = boost;
        for (i, goal) in self.goals(req).into_iter().enumerate() {
            let goal = goal.max(minimum[i]);
            let duty = &mut self.duty[i];
            let n = &mut self.streak[i];
            if req.ended() {
                *n = 0;
                if *duty > FLOOR[i] {
                    *duty -= 1;
                }
                continue;
            }
            // While the radiator is cool, a short CPU spike can precede pump spin-up.
            let cold_boost = req.managed
                && req.predictive()
                && req.ec < 75
                && req.peak < 89
                && req.pump_rpm >= 1400;
            if req.temp > 85 && !cold_boost {
                // Keep emergency cooling available, including headroom above the PI ceiling.
                *duty = (*duty + [2, 3][i]).clamp(MAX[i], BOOST[i]);
                *n = 0;
                continue;
            }
            if req.predictive()
                && goal > *duty
                && (!req.quiet() || *duty < BIAS[i] || req.temp >= 85)
            {
                let step = if req.managed {
                    [2, 3][i]
                } else if boost && *duty < MAX[i] {
                    [3, 4][i]
                } else {
                    [2, 3][i]
                };
                *duty = goal.min(*duty + step);
                *n = 0;
                continue;
            }
            if *duty < FLOOR[i] && req.temp <= 85 {
                *duty = FLOOR[i].min(*duty + if req.temp >= 84 { [1, 2][i] } else { 1 });
                continue;
            }
            if req.temp <= 73 && self.cool_ticks > 20 && goal < *duty {
                *duty -= 1;
                *n = 0;
                continue;
            }
            if req.temp == 85 && goal < *duty {
                *n = 0;
                continue;
            }
            if req.temp >= 80 && *duty < BIAS[i] && goal > *duty {
                // Rear duty has a wider range. Reach both nominal speeds together.
                *duty = goal.min(*duty + if req.temp >= 83 { [1, 2][i] } else { 1 });
                *n = 0;
                continue;
            }
            // At 500 ms per tick, increase once per second and ease down every four.
            if goal > *duty {
                *n = (*n).max(0) + 1;
                if *n == 3 {
                    *duty += 1;
                    *n = 1;
                }
            } else if goal < *duty {
                *n = (*n).min(0) - 1;
                if *n == -25 {
                    *duty -= 1;
                    *n = -17;
                }
            } else {
                *n = 0;
            }
        }
        self.duty
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn request(peak: u16) -> Request {
        Request::new(74, peak).unwrap()
    }

    #[test]
    fn short_load_gaps_used_to_cycle_cpu_fan_by_190_rpm() {
        let mut r = Ramp::start(BIAS, request(81)).unwrap();
        for t in [81, 81, 81, 81, 79, 78, 77, 76, 77, 78, 79, 79]
            .into_iter()
            .cycle()
            .take(240)
        {
            assert_eq!(r.advance(request(t)), BIAS);
        }
    }

    #[test]
    fn pi_holds_at_setpoint_instead_of_searching_down_to_the_limit() {
        let mut r = Ramp::start([39, 68], request(81)).unwrap();
        for _ in 0..600 {
            assert_eq!(r.advance(request(81)), [39, 68]);
        }
    }

    #[test]
    fn sustained_error_moves_duty_both_ways_and_recovers_after_saturation() {
        let mut r = Ramp::start(BIAS, request(81)).unwrap();
        for _ in 0..1200 {
            r.advance(request(85));
        }
        assert_eq!(r.duty, MAX);
        for _ in 0..600 {
            r.advance(request(80));
        }
        assert!(r.duty[0] < BIAS[0] && r.duty[1] < BIAS[1]);
        for _ in 0..240 {
            r.advance(request(85));
        }
        assert!(r.duty[0] >= BIAS[0] && r.duty[1] >= BIAS[1]);
    }

    #[test]
    fn short_spikes_do_not_reverse_the_ramp_but_either_sensor_can_force_max() {
        let mut r = Ramp::start(BIAS, request(81)).unwrap();
        for t in [82, 81, 80, 81].into_iter().cycle().take(120) {
            assert_eq!(r.advance(request(t)), BIAS);
        }
        for (ec, peak) in [(86, 80), (80, 86)] {
            let mut r = Ramp::start(FLOOR, request(80)).unwrap();
            assert_eq!(r.advance(Request::new(ec, peak).unwrap()), MAX);
        }
    }

    #[test]
    fn reaching_85c_cancels_pending_fan_drop() {
        let mut r = Ramp::start(MAX, request(83)).unwrap();
        for _ in 0..24 {
            r.advance(request(83));
        }
        assert_eq!(r.advance(request(85)), MAX);
    }

    #[test]
    fn hot_handoff_used_to_spike_rear_by_630_rpm_in_a_second() {
        let mut r = Ramp::start([31, 44], request(85)).unwrap();
        assert_eq!(r.advance(request(85)), [32, 46]);
        let mut last = [32, 46];
        for _ in 0..20 {
            let next = r.advance(request(85));
            assert!(next[0].abs_diff(last[0]) <= 1 && next[1].abs_diff(last[1]) <= 2);
            last = next;
        }
        assert!(last[0] >= BIAS[0] && last[1] >= BIAS[1]);
    }

    #[test]
    fn short_gaps_used_to_pin_both_fans_at_max_after_a_hot_spike() {
        let mut r = Ramp::start(MAX, request(86)).unwrap();
        for t in [81, 81, 81, 77, 77, 77].into_iter().cycle().take(120) {
            r.advance(request(t));
        }
        assert_eq!(r.duty, BIAS);
    }

    #[test]
    fn old_curve_left_fans_near_floor_at_85c() {
        for (ec, peak) in [(85, 78), (78, 85)] {
            let req = Request::new(ec, peak).unwrap();
            let mut r = Ramp::start([29, 47], req).unwrap();
            for _ in 0..10 {
                r.advance(req);
            }
            assert!(r.duty[0] >= 37 && r.duty[1] >= 66);
            r.advance(req);
            assert!(r.duty[0] >= BIAS[0] && r.duty[1] >= BIAS[1]);
        }
    }

    #[test]
    fn single_77c_sample_used_to_raise_rear_six_points() {
        let mut ramp = Ramp::start(FLOOR, request(75)).unwrap();
        for t in [77, 75, 77, 77, 75] {
            assert_eq!(ramp.advance(request(t)), FLOOR)
        }
    }
    #[test]
    fn evenly_spaced_steps_both_ways() {
        let mut ramp = Ramp::start(FLOOR, request(77)).unwrap();
        let up: Vec<_> = (0..13).map(|_| ramp.advance(request(77))[1]).collect();
        assert_eq!(up, [48, 48, 49, 49, 50, 50, 51, 51, 52, 52, 53, 53, 54]);
        for tick in 1u8..=65 {
            let down = ramp.advance(request(75));
            assert_eq!(down[1], 54 - tick.saturating_sub(17) / 8);
        }
        assert_eq!(ramp.duty, FLOOR);
    }
    #[test]
    fn handoff_tracks_firmware_unless_hot() {
        assert!(Ramp::start([17, 35], request(75)).is_none());
        let mut ramp = Ramp::start([29, 47], request(77)).unwrap();
        assert_eq!(ramp.advance(request(77)), FLOOR);
        for (ec, peak) in [(87, 80), (82, 90), (88, 92)] {
            let req = Request::new(ec, peak).unwrap();
            let mut r = Ramp::start([26, 38], req).unwrap();
            assert_eq!(r.advance(req), MAX);
        }
    }
    #[test]
    fn cooling_reversal_cancels_pending_decrease() {
        let mut ramp = Ramp::start([32, 54], request(75)).unwrap();
        for _ in 0..24 {
            ramp.advance(request(75));
        }
        assert_eq!(ramp.advance(request(77)), [32, 54]);
        assert_eq!(ramp.advance(request(75)), [32, 54]);
    }
}

#[cfg(test)]
#[test]
fn prolonged_82c_load_parked_fans_on_39hz_hum() {
    let req = Request::new(82, 82).unwrap();
    let mut ramp = Ramp::start(BIAS, req).unwrap();
    for _ in 0..600 {
        let [cpu, rear] = ramp.advance(req);
        assert!(cpu >= 36 && rear >= 63, "{cpu} {rear}");
    }
}

#[cfg(test)]
#[test]
fn intake_slews_through_load_and_cooldown_without_tracking_single_degree_jitter() {
    let mut fan = Intake::start(18).unwrap();
    let mut prev = 18;
    for temp in (0..24).map(|_| 84).chain([82, 84, 83, 82]).chain([55; 24]) {
        let next = fan.advance(Request::new(temp, temp).unwrap(), temp);
        assert!(next.abs_diff(prev) <= 1);
        if matches!(temp, 82 | 83) {
            assert_eq!(next, 40);
        }
        prev = next;
    }
    assert_eq!(prev, 18);
    assert!(Intake::start(41).is_none());
}

#[cfg(test)]
#[test]
fn waiting_for_rear_at_47_percent_allowed_87c_before_handoff() {
    let req = Request::new(77, 78).unwrap();
    let mut last = [24, 36];
    let mut ramp = Ramp::start(last, req).expect("start at measured firmware speeds");
    for _ in 0..14 {
        let next = ramp.advance(req);
        for i in 0..2 {
            assert!((last[i]..=last[i] + 1).contains(&next[i]));
        }
        last = next;
    }
    assert!(last[0] >= 30 && last[1] >= 48);
}

#[cfg(test)]
#[test]
fn ramp_to_170w_reached_86c_before_fans_left_the_acoustic_floor() {
    let mut r = Ramp::start([36, 63], Request::new(80, 80).unwrap()).unwrap();
    let mut f = Intake::start(32).unwrap();
    for temp in [81, 82, 83, 84] {
        for _ in 0..8 {
            let req = Request::new(temp, temp).unwrap();
            r.advance(req);
            f.advance(req, temp);
        }
    }
    assert!(
        r.duty[0] >= 41 && r.duty[1] >= 70 && f.0 == 40,
        "{:?} {}",
        r.duty,
        f.0
    );
}

#[cfg(test)]
#[test]
fn old_fan_ceiling_allowed_86c_at_168w() {
    let req = Request::new(84, 84).unwrap();
    let mut r = Ramp::start([43, 72], req).unwrap();
    for _ in 0..24 {
        let last = r.duty;
        let next = r.advance(req);
        assert!(next[0].abs_diff(last[0]) <= 1 && next[1].abs_diff(last[1]) <= 1);
    }
    assert!(r.duty[0] >= 47 && r.duty[1] >= 76);
}

#[test]
fn burst_from_idle_had_no_ramp_until_the_cpu_hit_87c() {
    let mut cold = Request::new(50, 81).unwrap();
    cold.watts = Some(186);
    let mut r = Ramp::start([0, 31], cold).expect("start at idle");
    let mut last = [10, 31];
    for _ in 0..18 {
        let next = r.advance(cold);
        assert!(next[0].abs_diff(last[0]) <= 3 && next[1].abs_diff(last[1]) <= 4);
        last = next;
    }
    assert!(last[0] >= 36 && last[1] >= 63);
}

#[test]
fn boost_reached_87c_with_both_fans_already_at_51_and_80_percent() {
    let mut hot = Request::new(81, 83).unwrap();
    hot.watts = Some(195);
    let mut r = Ramp::start([51, 80], hot).unwrap();
    for _ in 0..15 {
        let last = r.duty;
        let next = r.advance(hot);
        assert!(next[0] <= last[0] + 2 && next[1] <= last[1] + 3);
    }
    assert!(r.duty[0] >= 58 && r.duty[1] >= 88);
}

#[test]
fn power_jitter_drove_intake_up_and_down_every_half_second() {
    let mut fan = Intake::start(40).unwrap();
    let mut req = Request::new(76, 78).unwrap();
    for w in [164, 166, 164, 166] {
        req.watts = Some(w);
        assert_eq!(fan.advance(req, 76), 40);
    }
}

#[test]
fn one_182w_sample_used_to_raise_both_fans_during_a_steady_170w_run() {
    let mut req = Request::new(77, 75).unwrap();
    let mut ramp = Ramp::start([43, 72], req).unwrap();
    for w in [171, 170, 182, 169, 170] {
        req.watts = Some(w);
        assert_eq!(ramp.advance(req), [43, 72]);
    }
}

#[test]
fn full_pump_at_170w_still_drove_both_fans_four_points_above_baseline() {
    let mut req = Request::new(75, 76).unwrap();
    req.watts = Some(171);
    req.pump_rpm = 3020;
    let mut ramp = Ramp::start(BIAS, req).unwrap();
    for _ in 0..50 {
        assert_eq!(ramp.advance(req), BIAS);
    }
}

#[test]
fn warm_cpu_or_slow_pump_restores_normal_fan_minimums() {
    for (rpm, temp, w) in [
        (0, 75, 170),
        (2800, 75, 170),
        (3010, 81, 170),
        (3000, 75, 179),
    ] {
        let mut req = Request::new(75, temp).unwrap();
        req.watts = Some(w);
        req.pump_rpm = rpm;
        let mut ramp = Ramp::start(BIAS, req).unwrap();
        for _ in 0..4 {
            ramp.advance(req);
        }
        assert!(ramp.duty[0] >= 43 && ramp.duty[1] >= 72);
    }
}

#[test]
fn sustained_boost_pinned_both_fans_at_max_even_with_a_cool_radiator() {
    let mut req = Request::new(78, 80).unwrap();
    req.managed = true;
    req.watts = Some(194);
    req.pump_rpm = 3000;
    let mut ramp = Ramp::start(BIAS, req).unwrap();
    for _ in 0..60 {
        ramp.advance(req);
    }
    assert_eq!(ramp.duty, BIAS);
}

#[test]
fn cold_boost_at_86c_jumped_rear_duty_from_42_to_80_in_one_tick() {
    let mut req = Request::new(47, 86).unwrap();
    req.managed = true;
    req.watts = Some(194);
    req.pump_rpm = 1657;
    let mut r = Ramp::start([17, 42], req).unwrap();
    for _ in 0..6 {
        let last = r.duty;
        let next = r.advance(req);
        assert!(
            next[0] <= last[0] + 2 && next[1] <= last[1] + 3,
            "{last:?} to {next:?}"
        );
    }
    for (ec, peak) in [(47, 89), (86, 86)] {
        let mut hot = Request::new(ec, peak).unwrap();
        hot.managed = true;
        hot.watts = Some(194);
        let mut r = Ramp::start([17, 42], hot).unwrap();
        assert_eq!(r.advance(hot), MAX);
    }
}
