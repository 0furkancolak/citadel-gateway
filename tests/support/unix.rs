//! Talks to the running gateway with signals.

use std::process::Command;

pub fn prepare(_command: &mut Command) {}

pub fn reloadable(toml: &str) -> String {
    toml.to_owned()
}

pub fn signal(process: u32, signal: &str) {
    assert!(Command::new("kill").args([signal, &process.to_string()]).status().unwrap().success());
}

pub fn terminate(process: u32) {
    signal(process, "-TERM");
}

pub fn ask_for_reload(process: u32) {
    signal(process, "-HUP");
}
