#![cfg(target_os = "linux")]
use std::{fs, os::unix::net::UnixDatagram, process::Command, time::Duration};

fn telemetry() -> Vec<u16> {
    use std::io::Read;
    let mut buf = [0; 160];
    let n = fs::File::open("/dev/omen886c")
        .unwrap()
        .read(&mut buf)
        .unwrap();
    let data = std::str::from_utf8(&buf[..n]).unwrap();
    let v: Vec<u16> = data
        .split_whitespace()
        .map(|n| n.parse().unwrap())
        .collect();
    v
}

fn idle() {
    let v = telemetry();
    assert!(
        v[4] < 55 && v[0] < 1550 && v[3] < 2300,
        "test requires idle Omen: {v:?}"
    );
    assert_eq!(v[5..9], [35, 1, 35, 1]);
}

#[test]
#[ignore = "requires idle Omen with the driver loaded and firmware cooling"]
fn idle_low_rpm_used_to_exit_busy_before_ready() {
    idle();
    let path = std::env::temp_dir().join(format!("omen-idle-{}.sock", std::process::id()));
    let socket = UnixDatagram::bind(&path).unwrap();
    socket
        .set_read_timeout(Some(Duration::from_secs(2)))
        .unwrap();
    let mut child = Command::new(env!("CARGO_BIN_EXE_omenctl"))
        .args(["quiet", "continuous"])
        .env("NOTIFY_SOCKET", &path)
        .spawn()
        .unwrap();
    let messages: Vec<_> = (0..3)
        .map(|_| {
            let mut buf = [0; 512];
            socket
                .recv(&mut buf)
                .map(|n| String::from_utf8_lossy(&buf[..n]).into_owned())
        })
        .take_while(Result::is_ok)
        .flatten()
        .collect();
    let exited = child.try_wait().unwrap();
    let _ = child.kill();
    child.wait().unwrap();
    fs::remove_file(path).unwrap();
    assert!(exited.is_none(), "controller exited at idle: {exited:?}");
    assert_eq!(messages.len(), 3);
    assert!(messages[0].contains("READY=1"));
    assert!(messages.iter().all(|m| m.contains("WATCHDOG=1")));
    idle();
}

#[test]
#[ignore = "requires idle Omen with service stopped and rear duty near 32%"]
fn rear_pulse_blocked_telemetry_past_the_service_watchdog() {
    use std::{io::Write, thread, time::Instant};
    idle();
    let mut device = fs::OpenOptions::new()
        .write(true)
        .open("/dev/omen886c")
        .unwrap();
    let pulse = thread::spawn(move || device.write_all(&[2, 35, 2]).unwrap());
    thread::sleep(Duration::from_millis(400));
    let start = Instant::now();
    let output = Command::new(env!("CARGO_BIN_EXE_omenctl"))
        .arg("status")
        .output()
        .unwrap();
    let elapsed = start.elapsed();
    pulse.join().unwrap();
    assert!(output.status.success() && String::from_utf8_lossy(&output.stdout).contains("manual"));
    assert!(elapsed < Duration::from_millis(500), "{elapsed:?}");
    idle();
}

#[test]
#[ignore = "requires idle Omen with the service stopped"]
fn lost_heartbeat_releases_the_pump_and_all_three_fans() {
    use std::{io::Write, thread};
    idle();
    let mut device = fs::OpenOptions::new()
        .write(true)
        .open("/dev/omen886c")
        .unwrap();
    device.write_all(&[5, 12, 36, 21]).unwrap();
    let read = || {
        let output = Command::new(env!("CARGO_BIN_EXE_omenctl"))
            .arg("status")
            .output()
            .unwrap();
        assert!(output.status.success());
        String::from_utf8(output.stdout).unwrap()
    };
    assert_eq!(read().lines().next().unwrap().matches("manual").count(), 4);
    thread::sleep(Duration::from_millis(2400));
    assert_eq!(read().lines().next().unwrap().matches("auto").count(), 4);
    idle();
}

#[test]
#[ignore = "start at idle with omen-fan running, then sustain a 170 W load for 40 seconds"]
fn pump_returned_to_firmware_after_28_seconds_under_load() {
    use std::time::Instant;
    let start = Instant::now();
    let mut takeover = None;
    loop {
        let v = telemetry();
        if v[6] == 17 || takeover.is_some() {
            let since = takeover.get_or_insert_with(Instant::now);
            assert_eq!(
                [v[6], v[8], v[12], v[15]],
                [17; 4],
                "{:?} {v:?}",
                since.elapsed()
            );
            if since.elapsed() >= Duration::from_secs(36) {
                break;
            }
        } else {
            assert!(start.elapsed() < Duration::from_secs(15), "no takeover");
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}
