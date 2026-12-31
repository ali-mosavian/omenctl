use super::Result;
use std::{
    fs,
    io::{self, Write},
    os::unix::fs::{FileTypeExt, MetadataExt, OpenOptionsExt},
    path::PathBuf,
    thread::sleep,
    time::Duration,
};

fn matches_device(device: &std::path::Path) -> bool {
    fs::read_to_string(device.join("uevent"))
        .is_ok_and(|s| s.lines().any(|l| l == "HID_ID=0003:0000103C:000084FD"))
        && fs::read(device.join("report_descriptor"))
            .is_ok_and(|d| d == include_bytes!("tracerled.hid"))
}

pub fn status() -> Result<()> {
    let path = find()?;
    println!(
        "TracerLED 103c:84fd detected ({})",
        path.file_name().unwrap().to_string_lossy()
    );
    println!("  Try all, front, bar, fan or cpu. Wiring varies by model.");
    println!(
        "  Use off, cycle, solid, breathe or blink. Brightness levels are 25, 50, 75 and 100."
    );
    println!("  Current colours and physical zone presence cannot be read back.");
    Ok(())
}

fn find() -> Result<PathBuf> {
    let mut found = None;
    for entry in fs::read_dir("/sys/class/hidraw").map_err(|_| "no hidraw devices available")? {
        let entry = entry?;
        if matches_device(&entry.path().join("device")) && found.replace(entry.path()).is_some() {
            return Err("multiple TracerLED devices".into());
        }
    }
    found.ok_or("no matching TracerLED".into())
}

fn reports(args: &[&str]) -> Result<Vec<[u8; 58]>> {
    let (zones, tail) = match args {
        ["front", rest @ ..] => (&[1][..], rest),
        ["bar", rest @ ..] => (&[2][..], rest),
        ["cpu", rest @ ..] => (&[4][..], rest),
        ["fan", rest @ ..] => (&[3][..], rest),
        ["all", rest @ ..] => (&[1, 2, 4, 3, 5, 6, 7, 8, 10, 12, 15, 16, 32, 255][..], rest),
        _ => return Err("select front, bar, fan, cpu or all".into()),
    };
    let mut b = [0; 58];
    b[2] = 0x12;
    b[4..6].fill(1);
    b[48] = 100;
    b[49] = 10;
    b[55..].copy_from_slice(&[1, 1, 2]);
    match tail {
        ["off"] => b[3] = 5,
        ["cycle"] => b[3] = 7,
        [mode @ ("solid" | "breathe" | "blink"), color, pct] => {
            b[3] = match *mode {
                "solid" => 1,
                "breathe" => 6,
                _ => 8,
            };
            let color = color.strip_prefix('#').unwrap_or(color);
            if color.len() != 6 || !color.bytes().all(|c| c.is_ascii_hexdigit()) {
                return Err("expected RRGGBB".into());
            }
            b[8..11].copy_from_slice(&u32::from_str_radix(color, 16)?.to_be_bytes()[1..]);
            b[48] = pct.parse().map_err(|_| "brightness must be 25/50/75/100")?;
            if !matches!(b[48], 25 | 50 | 75 | 100) {
                return Err("brightness must be 25/50/75/100".into());
            }
        }
        _ => return Err("invalid RGB arguments".into()),
    }
    Ok(zones
        .iter()
        .map(|&z| {
            b[54] = z;
            b
        })
        .collect())
}

fn send(w: &mut impl Write, b: &[u8; 58]) -> io::Result<()> {
    // A second write starts a new HID report.
    if w.write(b)? != 58 {
        return Err(io::Error::from(io::ErrorKind::WriteZero));
    }
    Ok(())
}

pub fn run(args: &[&str]) -> Result<()> {
    let packets = reports(args)?;
    let path = find()?;
    let mut f = fs::OpenOptions::new()
        .write(true)
        .custom_flags(0o400000)
        .open(PathBuf::from("/dev").join(path.file_name().unwrap()))?;
    f.try_lock()?;
    let meta = f.metadata()?;
    if !meta.file_type().is_char_device()
        || fs::read_to_string(path.join("dev"))?.trim()
            != format!("{}:{}", meta.rdev() >> 8, meta.rdev() & 255)
        || !matches_device(&path.join("device"))
    {
        return Err("device changed".into());
    }
    for b in &packets {
        send(&mut f, b)?;
        sleep(Duration::from_millis(40));
    }
    println!(
        "Sent {} TracerLED reports. No visual readback.",
        packets.len()
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn off_header_and_zone() {
        let b = reports(&["fan", "off"]).unwrap()[0];
        assert_eq!(&b[..6], &[0, 0, 18, 5, 1, 1]);
        assert!(b[6..48].iter().all(|&x| x == 0));
        assert_eq!(&b[48..], &[100, 10, 0, 0, 0, 0, 3, 1, 1, 2]);
    }
    #[test]
    fn solid_color() {
        let b = reports(&["bar", "solid", "00aBff", "25"]).unwrap()[0];
        assert_eq!(&b[8..11], &[0, 171, 255]);
        assert_eq!((b[3], b[48], b[54]), (1, 25, 2));
    }
    #[test]
    fn invalid_color_or_brightness() {
        for (c, p) in [("0000é", "50"), ("fffff", "25"), ("abcdef", "10")] {
            assert!(reports(&["all", "solid", c, p]).is_err());
        }
    }
    #[test]
    fn truncated_write_is_fatal() {
        assert!(send(&mut &mut [0u8; 57][..], &[0; 58]).is_err())
    }
}
