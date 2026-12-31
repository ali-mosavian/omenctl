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
fn target(ec: u16, peak: u16) -> Result<[u8; 2]> {
    if !(15..89).contains(&ec) || !(15..93).contains(&peak) {
        return Err("temperature outside curve".into());
    }
    Ok(match ec.max(peak.saturating_sub(3)) {
        ..=83 => [30, 48],
        84 => [30, 49],
        85 => [31, 51],
        86 => [32, 54],
        87 => [35, 59],
        88 => [39, 66],
        _ => [43, 72],
    })
}
fn step(prev: [u8; 2], goal: [u8; 2], down: bool) -> [u8; 2] {
    std::array::from_fn(|i| goal[i].max(prev[i].saturating_sub(if down { [1, 2][i] } else { 0 })))
}
fn wants_override(s: &Sample, active: bool) -> bool {
    let [_, _, _, _, ec, _, _, _, _, cpu, rear] = s.0;
    if active {
        ec > 60 && !s.restored()
    } else {
        ec >= 70 && s.restored() && cpu <= 43 && rear <= 72
    }
}

struct Override {
    device: File,
    duty: [u8; 2],
    changed: Instant,
}
fn tick(active: &mut Option<Override>, s: &Sample, peak: Option<u16>) -> Result<()> {
    let goal = peak.map(|t| target(s.0[4], t)).transpose()?;
    let Some(goal) = goal.filter(|_| wants_override(s, active.is_some())) else {
        // Closing the owner's descriptor releases both channels in the driver.
        if active.take().is_some() && !sample()?.restored() {
            return Err("automatic control could not be verified".into());
        }
        return Ok(());
    };
    let (op, mut state) = if let Some(state) = active.take() {
        if s.0[6] != 17 || s.0[8] != 17 {
            return Err("unexpected override state".into());
        }
        (4, state)
    } else {
        (
            3,
            Override {
                device: File::options().write(true).open(DEVICE)?,
                duty: [goal[0].max(s.0[9] as u8), goal[1].max(s.0[10] as u8)],
                changed: Instant::now(),
            },
        )
    };
    let next = step(
        state.duty,
        goal,
        state.changed.elapsed() >= Duration::from_secs(3),
    );
    match state.device.write(&[op, next[0], next[1]]) {
        Ok(3) => (),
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
    if next != state.duty {
        state.changed = Instant::now();
        state.duty = next;
    }
    *active = Some(state);
    Ok(())
}

fn control(sensors: &Sensors, duration: Duration, service: Option<&UnixDatagram>) -> Result<()> {
    let start = Instant::now();
    let mut active = None;
    let mut reported = None;
    while start.elapsed() < duration {
        let s = sample()?;
        let peak = sensors.hottest()?;
        tick(&mut active, &s, peak)?;
        let mode = if peak.is_none() {
            "Waiting for valid CPU sensor readings"
        } else if active.is_some() {
            "Adaptive fan curve"
        } else if s.restored() {
            "Firmware cooling, monitoring"
        } else {
            "Fan control unavailable, monitoring"
        };
        if let Some(socket) = service {
            if reported != Some(mode) {
                let ready = if reported.is_none() { "READY=1\n" } else { "" };
                socket.send(format!("{ready}WATCHDOG=1\nSTATUS={mode}").as_bytes())?;
                reported = Some(mode);
            } else {
                socket.send(b"WATCHDOG=1")?;
            }
        } else {
            let peak = peak.map_or_else(|| "unknown".into(), |t| format!("{t}°C"));
            println!("{:.1}s peak {peak} {mode}", start.elapsed().as_secs_f32());
            s.show();
        }
        thread::sleep(Duration::from_millis(500).min(duration.saturating_sub(start.elapsed())));
    }
    Ok(())
}
pub fn run(arg: &str) -> Result<()> {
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
        let idle = Sample([562, 898, 571, 1595, 39, 35, 1, 35, 1, 0, 32]);
        let mut active = None;
        tick(&mut active, &idle, Some(38)).unwrap();
        assert!(active.is_none());
        let mut s = Sample([2317, 1958, 568, 2997, 81, 35, 1, 35, 1, 34, 52]);
        assert!(wants_override(&s, false));
        s.0[4] = 65;
        assert!(!wants_override(&s, false));
        s.0[6] = 17;
        s.0[8] = 17;
        assert!(wants_override(&s, true));
        s.0[4] = 60;
        assert!(!wants_override(&s, true));
        assert!(tick(&mut active, &idle, Some(93)).is_err());
    }
    #[test]
    fn rises_immediately_slows_in_steps() {
        assert_eq!(step([34, 59], [30, 48], false), [34, 59]);
        assert_eq!(step([34, 59], [30, 48], true), [33, 57]);
        assert_eq!(step([30, 48], [39, 66], false), [39, 66]);
    }
    #[test]
    fn monotone_and_bounded() {
        for peak in 15..93 {
            let mut last = [0, 0];
            for ec in 15..89 {
                let d = target(ec, peak).unwrap();
                for i in 0..2 {
                    assert!(d[i] >= last[i] && d[i] >= [30, 48][i] && d[i] <= [43, 72][i]);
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
        assert_eq!(target(81, 92).unwrap(), [43, 72]);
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
