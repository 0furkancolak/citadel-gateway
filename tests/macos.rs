//! Behaviour that differs between macOS and Linux.
#![cfg(target_os = "macos")]

#[allow(dead_code, reason = "each test binary uses a different part of the helpers")]
mod support;

use std::process::{Command, Stdio};

use support::*;

/// Runs the gateway with a terminal of its own, which closes when the returned process dies.
fn gateway_in_a_terminal() -> Gateway {
    let mut terminal = Command::new("/usr/bin/script");
    terminal.args(["-q", "/dev/null", env!("CARGO_BIN_EXE_citadel-gateway")]).stdin(Stdio::piped());
    Gateway::start_through(terminal, &Settings::default().to_toml(echo_upstream()))
}

fn kill(signal: &str, pid: &str) -> bool {
    Command::new("/bin/kill").args([signal, pid]).stderr(Stdio::null()).status().unwrap().success()
}

#[test]
fn a_closed_terminal_window_stops_the_gateway_but_a_reload_request_does_not() {
    let gateway = gateway_in_a_terminal();
    let children = Command::new("/usr/bin/pgrep").args(["-P", &gateway.process_id()]).output().unwrap();
    let pid = String::from_utf8(children.stdout).unwrap().trim().to_owned();
    assert!(kill("-HUP", &pid));
    gateway.wait_for_output("config reloaded");
    assert_eq!(gateway.get("/up", KEY).status, 200);

    gateway.signal("-KILL");
    let stopped = is_true_in_time(|| !kill("-0", &pid));
    if !stopped {
        kill("-KILL", &pid);
    }
    assert!(stopped, "the gateway lives on without its terminal");
}

#[test]
fn a_low_limit_of_open_files_does_not_break_connections() {
    let mut shell = Command::new("/bin/sh");
    shell.args(["-c", "ulimit -Sn 40 && exec \"$0\" \"$1\"", env!("CARGO_BIN_EXE_citadel-gateway")]);
    let gateway = Gateway::start_through(shell, &Settings::default().to_toml(echo_upstream()));
    let _idle: Vec<_> = (0..60).map(|_| gateway.connect()).collect();
    assert_eq!(gateway.get("/up", KEY).status, 200, "{}", gateway.output());
    assert!(!gateway.output().contains("cannot accept"), "{}", gateway.output());
}
