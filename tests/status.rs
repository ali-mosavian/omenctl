#[test]
#[ignore = "requires loaded 886C driver and read permission"]
fn telemetry_over_32_bytes_is_read_in_one_call() {
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_omenctl"))
        .arg("status")
        .output()
        .unwrap();
    assert!(output.status.success(), "{:?}", output.stderr);
    assert_eq!(
        String::from_utf8(output.stdout)
            .unwrap()
            .matches("RPM")
            .count(),
        4
    );
}
