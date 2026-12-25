//! `new-key`: makes a random API key and the config entry for it.

use std::fs::File;
use std::io::{self, Read};

use crate::config::is_printable_name;
use crate::keys::KeyHash;

#[cfg(test)]
mod tests;

/// Lets people and secret scanners recognise a leaked key.
const PREFIX: &str = "cgw_";
const RANDOM_BYTES: usize = 32;
/// The random numbers of the operating system, on Linux as well as on macOS.
const RANDOM_SOURCE: &str = "/dev/urandom";

/// The only place where the program ever shows a key.
pub fn print(name: &str) -> Result<(), String> {
    if !is_printable_name(name) {
        return Err("the name must be non-empty printable text".to_owned());
    }
    let key = random_key().map_err(|error| format!("cannot read random numbers: {error}"))?;
    println!(
        "API key, shown only this once:\n\n{key}\n\nEntry for the config:\n\n{}",
        config_entry(name, &key)
    );
    Ok(())
}

fn random_key() -> io::Result<String> {
    let mut bytes = [0; RANDOM_BYTES];
    File::open(RANDOM_SOURCE)?.read_exact(&mut bytes)?;
    let digits: String = bytes.iter().map(|byte| format!("{byte:02x}")).collect();
    Ok(format!("{PREFIX}{digits}"))
}

fn config_entry(name: &str, key: &str) -> String {
    let name = toml::Value::from(name);
    format!("[[keys]]\nname = {name}\nsha256 = \"{}\"", KeyHash::of(key.as_bytes()))
}
