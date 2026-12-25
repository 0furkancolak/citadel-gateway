//! Behaviour that differs between macOS and Linux.
#![cfg(target_os = "macos")]

#[allow(dead_code, reason = "each test binary uses a different part of the helpers")]
mod support;

use std::fs;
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

/// The `tail` that runs in the window ends with it.
fn tail_count(log: &str) -> usize {
    let found = Command::new("/usr/bin/pgrep").args(["-f", &format!("^tail -f {log}$")]).output().unwrap();
    String::from_utf8(found.stdout).unwrap().lines().count()
}

/// `nohup` of macOS leaves the input on the terminal. Its output goes to a file, which `tail` shows.
const WITH_NOHUP: &str = r#"exec 3<&0; : > "$1.log"; nohup "$0" "$1" <&3 > "$1.log" 2>&1 &
echo "started $! $1.log"; exec tail -f "$1.log""#;

#[test]
fn a_gateway_started_with_nohup_outlives_its_terminal_window() {
    let mut terminal = Command::new("/usr/bin/script");
    terminal.args(["-q", "/dev/null", "/bin/sh", "-c", WITH_NOHUP, env!("CARGO_BIN_EXE_citadel-gateway")]);
    terminal.stdin(Stdio::piped());
    let window = Gateway::start_through(terminal, &Settings::default().to_toml(echo_upstream()));
    let output = window.output();
    let mut started = output.split_whitespace().skip_while(|word| *word != "started").skip(1);
    let (pid, log) = (started.next().unwrap(), started.next().unwrap());

    window.signal("-KILL");
    let is_dead = || tail_count(log) == 0;
    assert!(is_true_in_time(is_dead), "the window is still open");
    // An interactive shell passes this on to its jobs when its window closes.
    kill("-HUP", pid);
    let reloaded =
        is_true_in_time(|| fs::read_to_string(log).unwrap().contains("config reloaded") || !kill("-0", pid))
            && kill("-0", pid);
    kill("-KILL", pid);
    let _ = fs::remove_file(log);
    assert!(reloaded, "closing the window stopped the gateway");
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
