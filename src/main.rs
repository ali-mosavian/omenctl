mod curve;
mod detect;
mod fan;
mod ram;
mod rgb;
use std::{io, process::ExitCode};
type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

const HELP: &str = "omenctl — Linux cooling and lighting controls

Start with   omenctl detect          Check hardware without changing settings
             omenctl help COMMAND    Show options and examples

Cooling      status                  Read temperatures and fan speeds
             quiet SECONDS           Monitor and apply the adaptive curve
             fan FAN PERCENT SECONDS Request a temporary CPU or rear fan speed

Lighting     rgb status              Check TracerLED support and zone names
             rgb ZONE EFFECT ...     Control case lighting
             ram status              Identify ENE memory and read its settings
             ram EFFECT ...          Change RAM colours or animation

Use sudo for hardware access if required. Help and detection work without sudo.";

fn help(topic: &str) -> Result<()> {
    let text = match topic {
        "detect" => {
            "omenctl detect [--fans]
Check fan compatibility, USB lighting and host SMBus adapters without probing RAM.
--fans checks only cooling prerequisites and fails if they are missing."
        }
        "status" => {
            "omenctl status
Read the controller temperature, CPU, rear and front RPM, duty and control mode,
and pump RPM, duty and control mode. Requires the omen886c driver."
        }
        "fan" => {
            "omenctl fan cpu|rear PERCENT SECONDS
Request 35–100% duty for 1–30 seconds. The front fan and pump have no manual pulse command.
Check omenctl status first. Stop omen-fan.service before manual tests.
Reductions require under 70°C and at most five points below current duty.
    sudo omenctl fan cpu 40 3"
        }
        "quiet" => {
            "omenctl quiet SECONDS
Run in the foreground for 1–86400 seconds. Ctrl-C releases the fans.
Firmware handles idle. Adaptive control responds to CPU package power from 140 W or HP temperature from 70°C.
A power-triggered takeover ramps the pump and holds it until fan control ends.
For boot use the packaged omen-fan.service. Do not start a second controller.
    sudo omenctl quiet 300"
        }
        "rgb" => {
            "omenctl rgb status
omenctl rgb ZONE off|cycle
omenctl rgb ZONE solid|breathe|blink RRGGBB BRIGHTNESS
Choose all, front, bar, fan or cpu. Choose brightness 25, 50, 75 or 100.
    sudo omenctl rgb bar solid 0077FF 25"
        }
        "ram" => {
            "omenctl ram status
omenctl ram off|rainbow|cycle|wave
omenctl ram led INDEX RRGGBB
omenctl ram solid|breathe|chase RRGGBB [more colours]
Use one colour or one per LED. Indices start at 1. Animations accept
--speed 1 (slow) through 5 (fast). Omit it to keep the current speed.
The default is bus 0 at 0x77. Only use a known ENE lighting endpoint.
    sudo omenctl ram --bus 0 --address 0x77 status
    sudo omenctl ram breathe 002244 --speed 2"
        }
        _ => return Err(format!("unknown command '{topic}'").into()),
    };
    println!("{text}");
    Ok(())
}

fn run(args: &[&str]) -> Result<()> {
    match args {
        [] | ["help" | "--help" | "-h"] => {
            println!("{HELP}");
            Ok(())
        }
        ["--version" | "-V"] => {
            println!("omenctl {}", env!("CARGO_PKG_VERSION"));
            Ok(())
        }
        ["help", topic] | [topic, "--help" | "-h"] => help(topic),
        [topic @ ("ram" | "rgb" | "quiet" | "fan")] => help(topic),
        ["detect"] => detect::run(false),
        ["detect", "--fans"] => detect::run(true),
        ["quiet", seconds] => curve::run(seconds),
        ["status"] | ["fan", ..] => fan::run(args),
        ["ram", tail @ ..] => ram::run(tail),
        ["rgb", "status"] => rgb::status(),
        ["rgb", tail @ ..] => rgb::run(tail),
        _ => Err("unknown command or incorrect number of arguments".into()),
    }
}

fn main() -> ExitCode {
    let args: Vec<_> = std::env::args().skip(1).collect();
    let args: Vec<_> = args.iter().map(String::as_str).collect();
    if let Err(e) = run(&args) {
        eprintln!("omenctl: {e}");
        let topic = args.first().copied().unwrap_or("");
        if let Some(err) = e.downcast_ref::<io::Error>() {
            match err.kind() {
                io::ErrorKind::PermissionDenied => eprintln!("Try sudo for hardware access."),
                io::ErrorKind::NotFound if matches!(topic, "status" | "quiet" | "fan") => {
                    eprintln!(
                        "Run omenctl detect --fans and check the driver with sudo modprobe omen886c."
                    )
                }
                io::ErrorKind::ResourceBusy => {
                    eprintln!("Check fan safety limits or another controller using this device.")
                }
                _ => (),
            }
        }
        match topic {
            "ram" | "rgb" | "quiet" | "fan" | "status" | "detect" => {
                eprintln!("Try omenctl {topic} --help")
            }
            _ => eprintln!("Try omenctl --help"),
        }
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}
