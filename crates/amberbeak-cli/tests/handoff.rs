//! Keep the launch fixture in its own process. On Linux a concurrent fork
//! can briefly inherit a descriptor opened by fs::copy or fs::write and
//! block execution of that file with ETXTBSY even after the writer closes.

#![cfg(unix)]

mod support;
use std::{fs, process::Command};
use support::{Sandbox, IAM};

#[test]
fn desktop_handoff_survives_an_agent_shell_process_group() {
    use std::os::unix::fs::PermissionsExt;
    use std::time::{Duration, Instant};

    let s = Sandbox::new();
    s.fixtures();
    s.run(&[IAM, &["--only", "Shop Reader", "--apply"]].concat(), true);
    assert!(s.json_file().is_file());
    let cli = s.dir().join("amberbeak-cli");
    let desktop = s.dir().join("amberbeak");
    fs::copy(env!("CARGO_BIN_EXE_amberbeak-cli"), &cli).unwrap();
    // Stand in for the desktop. A path and a table with spaces both stay
    // single arguments, and the new process must lead its own process group.
    fs::write(
        &desktop,
        r#"#!/bin/sh
set -eu
pgid="$(ps -o pgid= -p "$$" | tr -d ' ')"
printf '%s\n' "$$" "$pgid" "$@" > launch.tmp
mv launch.tmp launch.txt
"#,
    )
    .unwrap();
    fs::set_permissions(&desktop, fs::Permissions::from_mode(0o700)).unwrap();
    let launch = Command::new(cli)
        .current_dir(s.dir())
        .env("AMBERBEAK_CONFIG_DIR", s.dir().join("profile"))
        .args([
            "open",
            "Shop Reader",
            "--schema",
            "order schema",
            "--table",
            "order items",
            "--json",
        ])
        .output()
        .unwrap();
    assert!(launch.status.success(), "{launch:?}");
    let report = s.dir().join("launch.txt");
    let start = Instant::now();
    while !report.is_file() && start.elapsed() < Duration::from_secs(5) {
        std::thread::sleep(Duration::from_millis(10));
    }
    let data = fs::read_to_string(report).unwrap();
    let fields = data.lines().collect::<Vec<_>>();
    assert_eq!(fields[0], fields[1]);
    assert_eq!(fields[2], "--open-id");
    assert!(fields[3].parse::<u64>().unwrap() > 0);
    assert_eq!(
        &fields[4..],
        ["--schema", "order schema", "--table", "order items"]
    );
}
