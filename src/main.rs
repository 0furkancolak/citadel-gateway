//! A small HTTP gateway: routes by path prefix, checks API keys and limits request rates.

mod addresses;
mod body;
mod breaker;
mod cache;
mod calendar;
mod client_stream;
mod config;
mod connections;
mod cors;
mod failed_keys;
mod file_watch;
mod fixed_reply;
mod forward;
mod header_rules;
mod headers;
mod health;
mod hosts;
mod inspect;
mod keys;
mod limits;
mod live;
mod log;
mod metrics;
mod metrics_server;
mod monitor;
mod new_key;
mod open_files;
mod peer;
mod proxy;
mod quota;
mod rate_limit;
mod reply;
mod request_id;
mod routes;
mod server;
mod signals;
mod targets;
mod tls;
mod upstream_client;
mod websocket;

use std::io::{self, Write};
use std::path::Path;
use std::process::ExitCode;

const COMMANDS: &str = "\
Usage:
  citadel-gateway <config.toml>          start the gateway
  citadel-gateway check <config.toml>    explain what is wrong with a config, without starting
  citadel-gateway routes <config.toml>   show which path goes where, most specific first
  citadel-gateway new-key <name>         make a random API key and its config entry
  citadel-gateway hash-key               read an API key from stdin, print its SHA-256 for the config
  citadel-gateway monitor <address>      watch a running gateway through its `metrics_listen` address
  citadel-gateway --version              print the version
  citadel-gateway --help                 print this text";

#[cfg(unix)]
const SIGNALS: &str = "\
Signals of a running gateway:
  SIGHUP                                 reread the config; a broken one changes nothing
  SIGINT, SIGTERM                        finish running requests and stop; again: stop at once";
#[cfg(windows)]
const SIGNALS: &str = "\
Keys of a running gateway:
  Ctrl+C, Ctrl+Break                     finish running requests and stop; again: stop at once
Windows has no signal for rereading the config; `watch_config = true` does it when the file changes";

const VERSION: &str = concat!(env!("CARGO_PKG_NAME"), " ", env!("CARGO_PKG_VERSION"));

const USAGE_ERROR: u8 = 2;

/// A forgotten argument must not turn these into the name of a config.
const COMMANDS_WITH_ARGUMENT: [&str; 4] = ["check", "routes", "new-key", "monitor"];

fn main() -> ExitCode {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let arguments: Vec<&str> = arguments.iter().map(String::as_str).collect();
    match arguments.as_slice() {
        ["--help" | "-h"] => show(&usage()),
        ["--version" | "-V"] => show(VERSION),
        ["hash-key"] => show_outcome(keys::hash_of_stdin_key()),
        ["new-key", name] => show_outcome(new_key::create(name)),
        ["check", path] => show_outcome(inspect::check(Path::new(path))),
        ["routes", path] => show_outcome(inspect::routes(Path::new(path))),
        ["monitor", address] => report(monitor::run(address)),
        [path] if is_config_path(path) => report(server::run(Path::new(path))),
        _ => {
            log::problem(&usage());
            ExitCode::from(USAGE_ERROR)
        }
    }
}

fn usage() -> String {
    format!("{COMMANDS}\n\n{SIGNALS}")
}

fn is_config_path(argument: &str) -> bool {
    !argument.starts_with('-') && !COMMANDS_WITH_ARGUMENT.contains(&argument)
}

fn show_outcome(outcome: Result<String, String>) -> ExitCode {
    match outcome {
        Ok(text) => show(&text),
        Err(message) => report(Err(message)),
    }
}

fn show(text: &str) -> ExitCode {
    match writeln!(io::stdout(), "{text}") {
        // The reader has seen enough, as `head` does.
        Err(error) if error.kind() == io::ErrorKind::BrokenPipe => ExitCode::SUCCESS,
        outcome => report(outcome.map_err(|error| format!("cannot write the output: {error}"))),
    }
}

fn report(outcome: Result<(), String>) -> ExitCode {
    match outcome {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            log::problem(&message);
            ExitCode::FAILURE
        }
    }
}
