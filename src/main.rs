//! A small HTTP gateway: routes by path prefix, checks API keys and limits request rates.

mod body;
mod client_stream;
mod config;
mod headers;
mod keys;
mod log;
mod proxy;
mod rate_limit;
mod reply;
mod routes;
mod server;

use std::path::Path;
use std::process::ExitCode;

const USAGE: &str = "\
Usage:
  citadel-gateway <config.toml>   start the gateway
  citadel-gateway hash-key        read an API key from stdin, print its SHA-256 for the config";

fn main() -> ExitCode {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let outcome = match arguments.as_slice() {
        [flag] if flag == "--help" || flag == "-h" => {
            println!("{USAGE}");
            Ok(())
        }
        [command] if command == "hash-key" => keys::print_hash_of_stdin_key(),
        [path] if !path.starts_with('-') => serve(Path::new(path)),
        _ => Err(USAGE.to_owned()),
    };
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
    server::run(config).map_err(|error| format!("gateway failed: {error}"))
}
