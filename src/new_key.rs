//! `new-key`: makes a random API key and the config entry for it.

use tokio_rustls::rustls::crypto::{GetRandomFailed, aws_lc_rs};

use crate::config::is_printable_name;
use crate::keys::KeyHash;

#[cfg(test)]
mod tests;

/// Lets people and secret scanners recognise a leaked key.
const PREFIX: &str = "cgw_";
const RANDOM_BYTES: usize = 32;

/// The only text of the program that ever contains a key.
pub fn create(name: &str) -> Result<String, String> {
    if !is_printable_name(name) {
        return Err("the name must be non-empty printable text".to_owned());
    }
    let key = random_key().map_err(|_| "the system gives no random numbers".to_owned())?;
    let entry = config_entry(name, &key);
    Ok(format!("API key, shown only this once:\n\n{key}\n\nEntry for the config:\n\n{entry}"))
}

fn random_key() -> Result<String, GetRandomFailed> {
    let mut bytes = [0; RANDOM_BYTES];
    aws_lc_rs::default_provider().secure_random.fill(&mut bytes)?;
    let digits: String = bytes.iter().map(|byte| format!("{byte:02x}")).collect();
    Ok(format!("{PREFIX}{digits}"))
}

fn config_entry(name: &str, key: &str) -> String {
    let name = toml::Value::from(name);
    format!("[[keys]]\nname = {name}\nsha256 = \"{}\"", KeyHash::of(key.as_bytes()))
}
