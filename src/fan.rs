use super::Result;
use std::{
    fs::File,
    io::{Read, Write},
    thread,
    time::Duration,
};
pub(crate) const DEVICE: &str = "/dev/omen886c";
pub(crate) struct Sample(pub(crate) [u16; 17]);
impl Sample {
    fn parse(s: &str) -> Result<Self> {
        let v = s
            .split_whitespace()
            .map(str::parse)
            .collect::<std::result::Result<Vec<u16>, _>>()?;
        Ok(Self(v.try_into().map_err(|_| "invalid telemetry length")?))
    }
    pub(crate) fn restored(&self) -> bool {
        self.0[5..9] == [35, 1, 35, 1] && self.0[11..13] == [30, 1] && self.0[14..16] == [100, 1]
    }
    fn pulse_range(&self, duty: u16) -> Option<u16> {
        let [cpu, rear, front, pump, temp, ..] = self.0;
        if !self.restored()
            || !(15..88).contains(&temp)
            || !(10..=100).contains(&duty)
            || [cpu, rear, front, pump]
                .iter()
                .any(|rpm| !(300..=6500).contains(rpm))
        {
            return None;
        }
        Some(35.max(if temp < 70 { duty - 5 } else { duty }))
    }
    pub(crate) fn limits(&self) {
        let range = |d| {
            self.pulse_range(d)
                .map_or_else(|| "unavailable".into(), |low| format!("{low}–100%"))
        };
        println!(
            "Manual pulse limits from current readings (1–30 s): CPU {}, rear {}.",
            range(self.0[9]),
            range(self.0[10])
        );
        println!(
            "Stop omen-fan.service before manual tests. The driver rechecks limits on each request."
        );
    }
    pub(crate) fn show(&self) {
        let [
            cpu,
            rear,
            front,
            pump,
            temp,
            _,
            c,
            _,
            r,
            d1,
            d2,
            _,
            f,
            d3,
            _,
            p,
            d4,
        ] = self.0;
        let mode = |m: u16| if m & 16 == 0 { "auto" } else { "manual" };
        println!(
            "{temp}°C  CPU {cpu} RPM {d1}% {}  rear {rear} RPM {d2}% {}  front {front} RPM {d3}% {}  pump {pump} RPM {d4}% {}",
            mode(c),
            mode(r),
            mode(f),
            mode(p)
        );
    }
}
pub(crate) fn sample() -> Result<Sample> {
    let mut buf = [0; 160];
    let n = File::open(DEVICE)?.read(&mut buf)?;
    Sample::parse(std::str::from_utf8(&buf[..n])?)
}
fn request(channel: &str, duty: &str, seconds: &str) -> Result<[u8; 3]> {
    let id = match channel {
        "cpu" => 1,
        "rear" => 2,
        _ => return Err("select cpu or rear".into()),
    };
    let d = duty.parse().map_err(|_| "expected 35–100 percent")?;
    let t = seconds.parse().map_err(|_| "expected 1–30 seconds")?;
    if !(35..=100).contains(&d) || !(1..=30).contains(&t) {
        return Err("expected 35–100 percent, 1–30 seconds".into());
    }
    Ok([id, d, t])
}
pub fn run(args: &[&str]) -> Result<()> {
    let cmd = match args {
        ["status"] => {
            let s = sample()?;
            s.show();
            s.limits();
            return Ok(());
        }
        ["fan", fan, duty, secs] => request(fan, duty, secs)?,
        _ => return Err("expected status or fan cpu|rear PERCENT SECONDS".into()),
    };
    let before = sample()?;
    before.show();
    if !before.restored() {
        return Err(
            "fans are under manual control. Stop the active controller before testing".into(),
        );
    }
    let mut device = File::options().write(true).open(DEVICE)?;
    let writer = thread::spawn(move || device.write(&cmd));
    while !writer.is_finished() {
        thread::sleep(Duration::from_millis(500));
        if let Ok(s) = sample() {
            s.show();
        }
    }
    let done = writer.join().map_err(|_| "writer failed")?;
    if !sample()?.restored() {
        return Err("automatic control could not be verified".into());
    }
    println!("Automatic control verified.");
    if done? != cmd.len() {
        return Err("incomplete command".into());
    }
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn pulse_hints_follow_idle_and_temperature_guards() {
        let mut s = Sample([
            562, 898, 571, 1595, 39, 35, 1, 35, 1, 0, 32, 30, 1, 18, 100, 1, 38,
        ]);
        assert_eq!(s.pulse_range(0), None);
        assert_eq!(s.pulse_range(32), Some(35));
        assert_eq!(s.pulse_range(60), Some(55));
        s.0[4] = 70;
        assert_eq!(s.pulse_range(60), Some(60));
        s.0[4] = 88;
        assert_eq!(s.pulse_range(60), None);
    }
    #[test]
    fn bounds() {
        assert_eq!(request("cpu", "35", "1").unwrap(), [1, 35, 1]);
        assert_eq!(request("rear", "100", "30").unwrap(), [2, 100, 30]);
        for (f, d, t) in [
            ("cpu", "34", "1"),
            ("cpu", "101", "1"),
            ("pump", "80", "1"),
            ("rear", "45", "0"),
            ("rear", "50", "31"),
        ] {
            assert!(request(f, d, t).is_err())
        }
    }
    #[test]
    fn actual_readings_detect_active_override() {
        assert!(
            Sample::parse("2317 1958 568 2997 81 35 1 35 1 34 52 30 1 18 100 1 38")
                .unwrap()
                .restored()
        );
        assert!(
            !Sample::parse("2312 3825 581 2992 81 35 1 100 17 34 99 30 1 18 100 1 38")
                .unwrap()
                .restored()
        );
        assert!(
            !Sample::parse("2343 2675 574 3011 80 100 17 35 1 99 66 30 1 18 100 1 38")
                .unwrap()
                .restored()
        );
        assert!(Sample::parse("2312 3825").is_err());
    }
}

#[test]
fn firmware_handoff_requires_pump_release_even_if_all_fans_are_auto() {
    let mut s = Sample::parse("571 883 574 1941 42 35 1 35 1 0 31 30 1 18 47 17 47").unwrap();
    assert!(!s.restored());
    s.0[14..16].copy_from_slice(&[100, 1]);
    assert!(s.restored());
}
