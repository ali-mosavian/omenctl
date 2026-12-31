use crate::{
    Result,
    fan::{DEVICE, Sample, sample},
};
use std::{
    fs::{self, File},
    io::Write,
    os::unix::net::UnixDatagram,
    path::{Path, PathBuf},
    thread,
    time::{Duration, Instant},
};

fn number(path: &Path) -> Result<u64> {
    Ok(fs::read_to_string(path)?.trim().parse()?)
}
struct Sensors {
    temps: Vec<PathBuf>,
    counters: Vec<(PathBuf, u64)>,
}
impl Sensors {
    fn new() -> Result<Self> {
        let mut temps = vec![];
        for item in fs::read_dir("/sys/class/hwmon")? {
            let path = item?.path();
            if fs::read_to_string(path.join("name"))?.trim() == "coretemp" {
                for i in 1..=9 {
                    if number(&path.join(format!("temp{i}_crit")))? != 100000 {
                        return Err("unexpected TjMax".into());
                    }
                    temps.push(path.join(format!("temp{i}_input")));
                }
            }
        }
        if temps.len() != 9 {
            return Err("expected one package and eight cores".into());
        }
        let mut counters = vec![];
        for cpu in 0..16 {
            for kind in ["core", "package"] {
                let p = PathBuf::from(format!(
                    "/sys/devices/system/cpu/cpu{cpu}/thermal_throttle/{kind}_throttle_count"
                ));
                counters.push((p.clone(), number(&p)?));
            }
        }
        Ok(Self { temps, counters })
    }
    fn hottest(&self) -> Result<Option<u16>> {
        for (p, n) in &self.counters {
            if number(p)? != *n {
                return Err(format!("thermal throttle counter changed at {}", p.display()).into());
            }
        }
        let mut max = 0;
        for path in &self.temps {
            let t = number(path)?;
            if t == 0 {
                return Ok(None);
            }
            if !(15000..93000).contains(&t) {
                return Err(format!("temperature guard at {t} m°C").into());
            }
            max = max.max(t);
        }
        Ok(Some(max.div_ceil(1000) as u16))
    }
}
pub fn prerequisites() -> Result<()> {
    Sensors::new().map(|_| ())
}
mod budget;
mod power;
mod ramp;
use ramp::Ramp;
#[cfg(test)]
use ramp::target;
fn wants_override(s: &Sample, peak: u16, idle: Option<&mut u8>) -> bool {
    let [_, _, _, _, ec, _, _, _, _, cpu, rear, ..] = s.0;
    if let Some(ticks) = idle {
        // The EC can still be cooling down when the CPU starts the next batch.
        *ticks = if ec.max(peak) <= 60 { *ticks + 1 } else { 0 };
        !s.restored() && *ticks < 7 && (ec.max(peak) > 60 || s.0[3] >= 2450)
    } else {
        ec >= 70
            && peak >= 60
            && s.restored()
            && cpu <= ramp::BOOST[0].into()
            && rear <= ramp::BOOST[1].into()
    }
}

struct Override {
    device: File,
    ramp: Ramp,
    intake: ramp::Intake,
    idle: u8,
}
fn command(op: u8, mut send: impl FnMut() -> std::io::Result<usize>) -> std::io::Result<usize> {
    // A renewal can collide with the watchdog at mutex_trylock before any register write.
    match send() {
        Err(e) if op == 4 && e.kind() == std::io::ErrorKind::ResourceBusy => {
            thread::sleep(Duration::from_millis(2));
            send()
        }
        result => result,
    }
}

#[test]
fn busy_renewal_dropped_all_fans_and_restarted_the_pump_ramp() {
    use std::io::ErrorKind::{ResourceBusy, TimedOut};
    for (op, error, retry) in [
        (4, ResourceBusy, true),
        (5, ResourceBusy, false),
        (4, TimedOut, false),
    ] {
        let mut results = [Err(error.into()), Ok(4)].into_iter();
        let result = command(op, || results.next().unwrap());
        assert_eq!(
            result.map_err(|e| e.kind()),
            if retry { Ok(4) } else { Err(error) }
        );
    }
    let mut calls = 0;
    assert!(
        command(4, || {
            calls += 1;
            Err(ResourceBusy.into())
        })
        .is_err()
    );
    assert_eq!(calls, 2);
}

fn tick(
    active: &mut Option<Override>,
    s: &Sample,
    peak: Option<u16>,
    watts: Option<u16>,
    managed: bool,
) -> Result<()> {
    let mut request = peak.map(|t| ramp::Request::new(s.0[4], t)).transpose()?;
    if let Some(req) = &mut request {
        req.watts = watts;
        req.pump_rpm = s.0[3];
        req.managed = managed;
    }
    let Some(request) = request.filter(|req| {
        if req.predictive() && s.restored() {
            return active.is_none();
        }
        if req.ended() && (s.0[9] < 30 || s.0[10] < 48) {
            return false;
        }
        wants_override(s, req.peak, active.as_mut().map(|state| &mut state.idle))
    }) else {
        // Closing the owner's descriptor releases all three fans and any active pump ramp.
        if active.take().is_some() && !sample()?.restored() {
            return Err("automatic control could not be verified".into());
        }
        return Ok(());
    };
    let (op, mut state) = if let Some(state) = active.take() {
        if s.0[6] != 17 || s.0[8] != 17 || s.0[12] != 17 {
            return Err("unexpected override state".into());
        }
        (4, state)
    } else {
        let Some(ramp) = Ramp::start([s.0[9] as u8, s.0[10] as u8], request) else {
            return Ok(());
        };
        let Some(intake) = ramp::Intake::start(s.0[13]) else {
            return Ok(());
        };
        (
            if request.predictive() { 5 } else { 3 },
            Override {
                device: File::options().write(true).open(DEVICE)?,
                ramp,
                intake,
                idle: 0,
            },
        )
    };
    let next = state.ramp.advance(request);
    let front = state.intake.advance(request, s.0[4]);
    match command(op, || state.device.write(&[op, next[0], next[1], front])) {
        Ok(4) => (),
        Ok(_) => return Err("short fan command".into()),
        // Firmware can still be ramping the pump when the CPU warms up.
        Err(e) if e.kind() == std::io::ErrorKind::ResourceBusy => {
            drop(state);
            if sample()?.restored() {
                return Ok(());
            }
            return Err(e.into());
        }
        Err(e) => return Err(e.into()),
    }
    *active = Some(state);
    Ok(())
}

fn control(sensors: &Sensors, duration: Duration, service: Option<&UnixDatagram>) -> Result<()> {
    let start = Instant::now();
    let mut active = None;
    let mut reported = None;
    let mut cooldown = None;
    let mut power = power::Power::default();
    let mut budget = budget::Budget::new(service.is_some());
    while start.elapsed() < duration {
        let cycle = (|| -> Result<_> {
            let s = sample()?;
            let peak = sensors.hottest()?;
            let guarded = cooldown.is_some_and(|until| Instant::now() < until);
            if !guarded {
                let watts = power.sample();
                tick(&mut active, &s, peak, watts, budget.active())?;
                budget.update(
                    active
                        .as_ref()
                        .and(peak.zip(watts))
                        .map(|(cpu, w)| (cpu.max(s.0[4]), w, s.0[3])),
                );
                cooldown = None;
            }
            Ok((s, peak, guarded))
        })();
        let mode = match cycle {
            Err(e) if service.is_some() => {
                // Release before reporting. Never hold an override on stale telemetry.
                drop(active.take());
                budget.update(None);
                if cooldown.is_none() || cooldown.is_some_and(|until| Instant::now() >= until) {
                    eprintln!("Cooling guard: {e}");
                }
                cooldown = Some(Instant::now() + Duration::from_secs(10));
                "Cooling guard, monitoring"
            }
            Err(e) => return Err(e),
            Ok((s, peak, guarded)) => {
                let mode = if guarded {
                    "Cooling guard, monitoring"
                } else if peak.is_none() {
                    "Waiting for valid CPU sensor readings"
                } else if active.is_some() {
                    "Adaptive fan curve"
                } else if s.restored() {
                    "Firmware cooling, monitoring"
                } else {
                    "Fan control unavailable, monitoring"
                };
                if service.is_none() {
                    let peak = peak.map_or_else(|| "unknown".into(), |t| format!("{t}°C"));
                    println!("{:.1}s peak {peak} {mode}", start.elapsed().as_secs_f32());
                    s.show();
                }
                mode
            }
        };
        if let Some(socket) = service {
            if reported != Some(mode) {
                let ready = if reported.is_none() { "READY=1\n" } else { "" };
                socket.send(format!("{ready}WATCHDOG=1\nSTATUS={mode}").as_bytes())?;
                eprintln!("{mode}");
                reported = Some(mode);
            } else {
                socket.send(b"WATCHDOG=1")?;
            }
        }
        thread::sleep(Duration::from_millis(500).min(duration.saturating_sub(start.elapsed())));
    }
    Ok(())
}
pub fn run(arg: &str) -> Result<()> {
    if arg == "restore-power" && std::env::var("OMENCTL_ADAPTIVE_POWER").as_deref() == Ok("1") {
        return budget::restore();
    }
    let (duration, service) = if arg == "continuous" {
        let socket = UnixDatagram::unbound()?;
        socket.connect(
            std::env::var_os("NOTIFY_SOCKET").ok_or("continuous mode requires systemd")?,
        )?;
        socket.set_nonblocking(true)?;
        (Duration::MAX, Some(socket))
    } else {
        let seconds = arg.parse::<u64>().map_err(|_| "expected 1–86400 seconds")?;
        if !(1..=86400).contains(&seconds) {
            return Err("expected 1–86400 seconds".into());
        }
        (Duration::from_secs(seconds), None)
    };
    let sensors = Sensors::new()?;
    let result = control(&sensors, duration, service.as_ref());
    if !sample()?.restored() {
        return Err("automatic control could not be verified".into());
    }
    println!("Automatic control verified.");
    result?;
    sensors.hottest()?;
    println!("No new core or package thermal throttle events.");
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn idle_waits_for_load_and_releases_on_cooldown() {
        let idle = Sample([
            562, 898, 571, 1595, 39, 35, 1, 35, 1, 0, 32, 30, 1, 18, 100, 1, 38,
        ]);
        let mut active = None;
        tick(&mut active, &idle, Some(38), None, false).unwrap();
        assert!(active.is_none());
        let mut s = Sample([
            2317, 1958, 568, 2997, 81, 35, 1, 35, 1, 34, 52, 30, 1, 18, 100, 1, 38,
        ]);
        assert!(wants_override(&s, 80, None));
        s.0[4] = 65;
        assert!(!wants_override(&s, 80, None));
        s.0[6] = 17;
        s.0[8] = 17;
        let mut ticks = 0;
        assert!(wants_override(&s, 65, Some(&mut ticks)));
        s.0[4] = 60;
        for _ in 0..6 {
            assert!(wants_override(&s, 55, Some(&mut ticks)));
        }
        assert!(!wants_override(&s, 55, Some(&mut ticks)));
        assert!(tick(&mut active, &idle, Some(93), None, false).is_err());
    }
    #[test]
    fn brief_batch_gap_released_both_fans_just_as_load_resumed() {
        let s = Sample([
            2870, 2813, 575, 3019, 60, 43, 17, 72, 17, 43, 72, 30, 1, 18, 100, 1, 38,
        ]);
        let mut ticks = 0;
        for peak in [49, 60, 60, 68, 77, 81, 81, 83, 83] {
            assert!(wants_override(&s, peak, Some(&mut ticks)));
        }
        assert_eq!(ticks, 0);
        let mut slow = s;
        slow.0[3] = 2400;
        assert!(!wants_override(&slow, 55, Some(&mut ticks)));
    }
    #[test]
    fn monotone_and_bounded() {
        for peak in 15..93 {
            let mut last = [0, 0];
            for ec in 15..89 {
                let d = target(ec, peak).unwrap();
                for i in 0..2 {
                    assert!(d[i] >= last[i] && d[i] >= [30, 48][i] && d[i] <= ramp::MAX[i]);
                }
                last = d;
            }
        }
    }
    #[test]
    fn sensor_guards() {
        for (a, b) in [(0, 80), (80, 0), (89, 85), (84, 93)] {
            assert!(target(a, b).is_err());
        }
        assert_eq!(target(81, 92).unwrap(), ramp::MAX);
    }

    #[test]
    fn idle_zero_sensor_used_to_exit_before_next_valid_reading() {
        let path = std::env::temp_dir().join(format!("omenctl-zero-{}", std::process::id()));
        fs::create_dir(&path).unwrap();
        let temp = path.join("temp1_input");
        let sensors = Sensors {
            temps: vec![temp.clone()],
            counters: vec![],
        };
        fs::write(&temp, "0\n").unwrap();
        let zero = sensors.hottest();
        fs::write(&temp, "38000\n").unwrap();
        let valid = sensors.hottest();
        fs::remove_file(temp).unwrap();
        fs::remove_dir(path).unwrap();
        assert_eq!(zero.unwrap(), None);
        assert_eq!(valid.unwrap(), Some(38));
    }
    #[test]
    fn changed_counter_or_missing_sensor_aborts() {
        let path = std::env::temp_dir().join(format!("omenctl-telemetry-{}", std::process::id()));
        fs::create_dir(&path).unwrap();
        let temp = path.join("temp1_input");
        let counter = path.join("package_throttle_count");
        fs::write(&temp, "85000\n").unwrap();
        fs::write(&counter, "1894\n").unwrap();
        let mut sensors = Sensors {
            temps: vec![temp.clone()],
            counters: vec![(counter.clone(), 1894)],
        };
        assert_eq!(sensors.hottest().unwrap(), Some(85));
        sensors.counters[0].1 -= 1;
        assert!(
            sensors
                .hottest()
                .unwrap_err()
                .to_string()
                .contains("throttle")
        );
        sensors.counters[0].1 += 1;
        fs::remove_file(temp).unwrap();
        assert!(sensors.hottest().is_err());
        fs::remove_file(counter).unwrap();
        fs::remove_dir(path).unwrap();
    }
}

#[cfg(test)]
#[test]
#[ignore = "requires idle Omen for telemetry only"]
fn guard_at_93c_used_to_exit_without_watchdog_heartbeat() {
    let path = std::env::temp_dir().join(format!("omenctl-hot-{}", std::process::id()));
    fs::write(&path, "93000\n").unwrap();
    let sensors = Sensors {
        temps: vec![path.clone()],
        counters: vec![],
    };
    let (a, b) = UnixDatagram::pair().unwrap();
    let result = control(&sensors, Duration::from_millis(750), Some(&a));
    fs::remove_file(path).unwrap();
    result.unwrap();
    b.set_nonblocking(true).unwrap();
    for _ in 0..2 {
        let mut buf = [0; 512];
        let n = b.recv(&mut buf).unwrap();
        assert!(String::from_utf8_lossy(&buf[..n]).contains("WATCHDOG=1"));
    }
}

#[test]
fn stale_ec_reading_started_the_fans_after_a_burst_ended() {
    let s = Sample([
        1434, 1152, 564, 3000, 74, 35, 1, 35, 1, 21, 36, 30, 1, 18, 100, 1, 38,
    ]);
    assert!(!wants_override(&s, 48, None));
}

#[test]
fn cold_pump_released_the_override_every_other_tick_under_load() {
    let s = Sample([
        569, 910, 573, 1616, 48, 12, 17, 36, 17, 0, 33, 19, 17, 18, 100, 1, 38,
    ]);
    assert!(wants_override(&s, 70, Some(&mut 0)));
}
