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

use std::path::Path;
use std::process::ExitCode;

const USAGE: &str = "\
Usage:
  citadel-gateway <config.toml>          start the gateway
  citadel-gateway check <config.toml>    explain what is wrong with a config, without starting
  citadel-gateway routes <config.toml>   show which path goes where, most specific first
  citadel-gateway new-key <name>         make a random API key and its config entry
  citadel-gateway hash-key               read an API key from stdin, print its SHA-256 for the config
  citadel-gateway monitor <address>      watch a running gateway through its `metrics_listen` address
  citadel-gateway --version              print the version
  citadel-gateway --help                 print this text

Signals of a running gateway:
  SIGHUP                                 reread the config; a broken one changes nothing
  SIGINT, SIGTERM                        finish running requests and stop; again: stop at once";

const VERSION: &str = concat!(env!("CARGO_PKG_NAME"), " ", env!("CARGO_PKG_VERSION"));

const USAGE_ERROR: u8 = 2;

fn main() -> ExitCode {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let arguments: Vec<&str> = arguments.iter().map(String::as_str).collect();
    match arguments.as_slice() {
        ["--help" | "-h"] => print(USAGE),
        ["--version" | "-V"] => print(VERSION),
        ["hash-key"] => report(keys::print_hash_of_stdin_key()),
        ["new-key", name] => report(new_key::print(name)),
        ["check", path] => report(inspect::check(Path::new(path))),
        ["routes", path] => report(inspect::print_routes(Path::new(path))),
        ["monitor", address] => report(monitor::run(address)),
        [path] if !path.starts_with('-') => report(server::run(Path::new(path))),
        _ => {
            eprintln!("{USAGE}");
            ExitCode::from(USAGE_ERROR)
        }
    }
}

fn print(text: &str) -> ExitCode {
    println!("{text}");
    ExitCode::SUCCESS
}

fn report(outcome: Result<(), String>) -> ExitCode {
    match outcome {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("{message}");
            ExitCode::FAILURE
        }
    }
}
