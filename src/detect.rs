use crate::{Result, curve, fan, ram, rgb};
use std::{fs, path::Path};

const SUPPORTED: [&str; 4] = ["HP", "OMEN 30L Desktop GT13-1xxx", "886C", "F.10"];

fn board() -> [String; 4] {
    ["sys_vendor", "product_name", "board_name", "bios_version"].map(|key| {
        fs::read_to_string(format!("/sys/class/dmi/id/{key}"))
            .map(|s| s.trim().to_owned())
            .unwrap_or_else(|_| "unknown".into())
    })
}

fn check(id: &[String; 4]) -> Result<()> {
    if *id != SUPPORTED {
        let [vendor, model, board, bios] = SUPPORTED;
        return Err(format!("requires {vendor} {model}, board {board}, BIOS {bios}").into());
    }
    Ok(())
}
fn cooling() -> Result<()> {
    let id = board();
    println!(
        "System  {} {} · board {} · BIOS {}",
        id[0], id[1], id[2], id[3]
    );
    check(&id)?;
    println!(
        "Fans    Board matches omen886c. Adaptive CPU, rear and front fans with a startup pump ramp."
    );
    if Path::new(fan::DEVICE).exists() {
        match fan::sample() {
            Ok(s) => {
                s.show();
                s.limits();
            }
            Err(e) => println!("  Driver present. Try sudo omenctl status ({e})."),
        }
    } else {
        println!("  Driver device missing. Install fan support or run sudo modprobe omen886c.");
    }
    curve::prerequisites()
        .map_err(|e| format!("quiet mode needs coretemp and 16 CPU throttle counters ({e})"))?;
    println!("  Quiet mode sensors available. See omenctl quiet --help and omenctl fan --help.");
    Ok(())
}

pub fn run(fans_only: bool) -> Result<()> {
    let result = cooling();
    if fans_only {
        return result;
    }
    if let Err(e) = result {
        println!("Fan check failed: {e}")
    }
    println!();
    if let Err(e) = rgb::status() {
        println!("TracerLED unavailable: {e}")
    }
    println!();
    ram::adapters();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn fan_check_requires_all_four_fields() {
        let id = SUPPORTED.map(String::from);
        assert!(check(&id).is_ok());
        for i in 0..4 {
            let mut other = id.clone();
            other[i].push('x');
            assert!(check(&other).is_err());
        }
    }
}
