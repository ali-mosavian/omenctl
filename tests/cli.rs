use std::process::Command;

fn cli(args: &[&str], ok: bool) -> String {
    let out = Command::new(env!("CARGO_BIN_EXE_omenctl"))
        .args(args)
        .output()
        .unwrap();
    assert_eq!(out.status.success(), ok, "{args:?} {out:?}");
    String::from_utf8(if ok { out.stdout } else { out.stderr }).unwrap()
}

#[test]
fn topic_help_never_requires_devices() {
    for (topic, word) in [
        ("ram", "--speed"),
        ("rgb", "brightness"),
        ("fan", "rear"),
        ("quiet", "seconds"),
        ("detect", "SMBus"),
        ("status", "RPM"),
    ] {
        let text = cli(&[topic, "--help"], true);
        assert!(text.contains(word));
        assert_eq!(text, cli(&["help", topic], true));
    }
}
#[test]
fn detection_reports_partial_support_without_root() {
    let text = cli(&["detect"], true);
    for label in ["Fan", "TracerLED", "RAM"] {
        assert!(text.contains(label), "{text}")
    }
}
#[test]
fn invalid_options_explain_the_range_before_opening_devices() {
    for (args, hint) in [
        (&["ram", "rainbow", "--speed", "9"][..], "1 (slow)"),
        (&["fan", "cpu", "20", "2"], "35"),
        (&["rgb", "bar", "solid", "111111", "55"], "25"),
        (&["ram", "led", "0", "123456"], "LED"),
        (&["quiet", "0"], "86400"),
    ] {
        let text = cli(args, false);
        assert!(text.contains(hint) && text.contains("--help"), "{text}");
    }
}
