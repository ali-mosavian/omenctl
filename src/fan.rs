use super::Result;
use std::{
    fs::File,
    io::{Read, Write},
    thread,
    time::Duration,
};
pub(crate) const DEVICE: &str = "/dev/omen886c";
pub(crate) struct Sample(pub(crate) [u16; 11]);
impl Sample {
    fn parse(s: &str) -> Result<Self> {
        let v = s
            .split_whitespace()
            .map(str::parse)
            .collect::<std::result::Result<Vec<u16>, _>>()?;
        Ok(Self(v.try_into().map_err(|_| "invalid telemetry length")?))
    }
    pub(crate) fn restored(&self) -> bool {
        self.0[5..9] == [35, 1, 35, 1]
    }
    pub(crate) fn show(&self) {
        let [cpu, rear, front, pump, temp, _, c, _, r, d1, d2] = self.0;
        let mode = |m: u16| if m & 16 == 0 { "auto" } else { "manual" };
        println!(
            "{temp}°C  CPU {cpu} RPM {d1}% {}  rear {rear} RPM {d2}% {}  front {front} RPM  pump {pump} RPM",
            mode(c),
            mode(r)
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
    let d = duty.parse()?;
    let t = seconds.parse()?;
    if !(35..=100).contains(&d) || !(1..=30).contains(&t) {
        return Err("expected 35–100 percent, 1–30 seconds".into());
    }
    Ok([id, d, t])
}
pub fn run(args: &[&str]) -> Result<()> {
    let cmd = match args {
        ["status"] => {
            sample()?.show();
            return Ok(());
        }
        ["fan", fan, duty, secs] => request(fan, duty, secs)?,
        _ => return Err("expected status or fan cpu|rear PERCENT SECONDS".into()),
    };
    let before = sample()?;
    before.show();
    if !before.restored() {
        return Err("unexpected fan state".into());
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
            Sample::parse("2317 1958 568 2997 81 35 1 35 1 34 52")
                .unwrap()
                .restored()
        );
        assert!(
            !Sample::parse("2312 3825 581 2992 81 35 1 100 17 34 99")
                .unwrap()
                .restored()
        );
        assert!(
            !Sample::parse("2343 2675 574 3011 80 100 17 35 1 99 66")
                .unwrap()
                .restored()
        );
        assert!(Sample::parse("2312 3825").is_err());
    }
}
