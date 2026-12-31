use crate::Result;

const FLOOR: [u8; 2] = [30, 48];

pub(super) fn target(ec: u16, peak: u16) -> Result<[u8; 2]> {
    if !(15..89).contains(&ec) || !(15..93).contains(&peak) {
        return Err("temperature outside curve".into());
    }
    Ok(match ec.max(peak.saturating_sub(3)) {
        ..=83 => FLOOR,
        84 => [30, 49],
        85 => [31, 51],
        86 => [32, 54],
        87 => [35, 59],
        88 => [39, 66],
        _ => [43, 72],
    })
}
#[derive(Clone, Copy)]
pub(super) struct Request {
    duty: [u8; 2],
    urgent: bool,
}
impl Request {
    pub(super) fn new(ec: u16, peak: u16) -> Result<Self> {
        Ok(Self {
            duty: target(ec, peak)?,
            urgent: ec >= 87 || peak >= 90,
        })
    }
}

pub(super) struct Ramp {
    duty: [u8; 2],
    // Consecutive samples asking for more (+) or less (-) cooling.
    streak: [i8; 2],
}
impl Ramp {
    pub(super) fn start(current: [u8; 2], request: Request) -> Option<Self> {
        // Don't jump from low firmware speeds to the driver's minimum.
        if !request.urgent && (0..2).any(|i| current[i] + 1 < FLOOR[i]) {
            return None;
        }
        Some(Self {
            duty: std::array::from_fn(|i| current[i].max(FLOOR[i])),
            streak: [0; 2],
        })
    }

    pub(super) fn advance(&mut self, req: Request) -> [u8; 2] {
        for i in 0..2 {
            let goal = req.duty[i];
            let duty = &mut self.duty[i];
            let n = &mut self.streak[i];
            if req.urgent && goal > *duty {
                *duty = goal;
                *n = 0;
                continue;
            }
            // At 500 ms per sample, wait 1 s up or 3 s down, then step once per second.
            if goal > *duty {
                *n = (*n).max(0) + 1;
                if *n == 3 {
                    *duty += 1;
                    *n = 1;
                }
            } else if goal < *duty {
                *n = (*n).min(0) - 1;
                if *n == -7 {
                    *duty -= 1;
                    *n = -5;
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
        Request::new(82, peak).unwrap()
    }

    #[test]
    fn single_89c_sample_used_to_raise_rear_six_points() {
        let mut ramp = Ramp::start(FLOOR, request(84)).unwrap();
        for t in [89, 84, 89, 89, 84] {
            assert_eq!(ramp.advance(request(t)), FLOOR)
        }
    }
    #[test]
    fn evenly_spaced_steps_both_ways() {
        let mut ramp = Ramp::start(FLOOR, request(89)).unwrap();
        let up: Vec<_> = (0..13).map(|_| ramp.advance(request(89))[1]).collect();
        assert_eq!(up, [48, 48, 49, 49, 50, 50, 51, 51, 52, 52, 53, 53, 54]);
        let down: Vec<_> = (0..17).map(|_| ramp.advance(request(84))[1]).collect();
        assert_eq!(
            down,
            [
                54, 54, 54, 54, 54, 54, 53, 53, 52, 52, 51, 51, 50, 50, 49, 49, 48
            ]
        );
        assert_eq!(ramp.duty, FLOOR);
    }
    #[test]
    fn handoff_tracks_firmware_unless_hot() {
        assert!(Ramp::start([26, 38], request(84)).is_none());
        let mut ramp = Ramp::start([29, 47], request(89)).unwrap();
        assert_eq!(ramp.advance(request(89)), FLOOR);
        for (ec, peak) in [(87, 80), (82, 90), (88, 92)] {
            let req = Request::new(ec, peak).unwrap();
            let mut r = Ramp::start([26, 38], req).unwrap();
            assert_eq!(r.advance(req), req.duty);
        }
    }
    #[test]
    fn cooling_reversal_cancels_pending_decrease() {
        let mut ramp = Ramp::start([32, 54], request(84)).unwrap();
        for _ in 0..6 {
            ramp.advance(request(84));
        }
        assert_eq!(ramp.advance(request(89)), [32, 54]);
        assert_eq!(ramp.advance(request(84)), [32, 54]);
    }
}
