//! A small HTTP gateway: routes by path prefix, checks API keys and limits request rates.

mod body;
mod client_stream;
mod config;
mod cors;
mod failed_keys;
mod headers;
mod keys;
mod log;
mod proxy;
mod rate_limit;
mod reply;
mod routes;
mod server;
mod targets;

use std::path::Path;
use std::process::ExitCode;

const USAGE: &str = "\
Usage:
  citadel-gateway <config.toml>   start the gateway
  citadel-gateway hash-key        read an API key from stdin, print its SHA-256 for the config
  citadel-gateway --version       print the version";

const VERSION: &str = concat!(env!("CARGO_PKG_NAME"), " ", env!("CARGO_PKG_VERSION"));

const USAGE_ERROR: u8 = 2;

fn main() -> ExitCode {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let arguments: Vec<&str> = arguments.iter().map(String::as_str).collect();
    match arguments.as_slice() {
        ["--help" | "-h"] => print(USAGE),
        ["--version" | "-V"] => print(VERSION),
        ["hash-key"] => report(keys::print_hash_of_stdin_key()),
        [path] if !path.starts_with('-') => report(serve(Path::new(path))),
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

fn serve(config_path: &Path) -> Result<(), String> {
    let config = config::load(config_path)?;
    server::run(config)
}
