#![cfg(target_os = "linux")]
use std::{fs, os::unix::net::UnixDatagram, process::Command, time::Duration};

fn idle() {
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
    assert!(
        v[4] < 55 && v[0] < 1550 && v[3] < 2300,
        "test requires idle Omen: {data}"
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
