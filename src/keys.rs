//! API keys. Only SHA-256 digests are stored; the key itself is never kept or printed.

use std::fmt;
use std::io::{self, Read};
use std::sync::Arc;
use std::time::{Instant, SystemTime};

use hyper::header::{HeaderMap, HeaderName};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use subtle::{Choice, ConditionallySelectable, ConstantTimeEq};

use crate::calendar::Date;
use crate::config::KeyConfig;
use crate::quota::Quota;
use crate::rate_limit::{RateLimit, TokenBucket};
use crate::routes::{PathPrefix, has_dot_segment};

#[cfg(test)]
mod tests;

pub const API_KEY_HEADER: HeaderName = HeaderName::from_static("x-api-key");

pub const HASH_RULE: &str = "sha256 must be the 64 hex digits of a SHA-256 digest, not the key itself";

const HASH_BYTES: usize = 32;
/// An unsalted digest protects only keys that cannot be guessed.
const MIN_KEY_CHARS: usize = 24;
const MAX_KEY_BYTES: usize = 1024;

#[derive(Clone, PartialEq, Eq, Hash, Deserialize)]
#[serde(try_from = "String")]
pub struct KeyHash([u8; HASH_BYTES]);

impl KeyHash {
    pub fn of(key: &[u8]) -> Self {
        Self(Sha256::digest(key).into())
    }
}

impl TryFrom<String> for KeyHash {
    type Error = &'static str;

    fn try_from(text: String) -> Result<Self, Self::Error> {
        decode_hash(&text).map(Self).ok_or(HASH_RULE)
    }
}

impl fmt::Display for KeyHash {
    fn fmt(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
        self.0.iter().try_for_each(|byte| write!(formatter, "{byte:02x}"))
    }
}

impl fmt::Debug for KeyHash {
    fn fmt(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
        formatter.write_str("KeyHash(..)")
    }
}

fn decode_hash(text: &str) -> Option<[u8; HASH_BYTES]> {
    let is_hex = text.bytes().all(|byte| byte.is_ascii_hexdigit());
    if text.len() != HASH_BYTES * 2 || !is_hex {
        return None;
    }
    let mut hash = [0; HASH_BYTES];
    for (index, byte) in hash.iter_mut().enumerate() {
        let start = index * 2;
        *byte = u8::from_str_radix(&text[start..start + 2], 16).ok()?;
    }
    Some(hash)
}

/// A caller known by its key, together with its own rate limit state.
pub struct Client {
    pub name: String,
    pub bucket: Arc<TokenBucket>,
    hash: KeyHash,
    allowed_prefixes: Option<Vec<PathPrefix>>,
    valid_until: Option<Date>,
    pub quota: Option<Quota>,
}

impl Client {
    pub fn is_expired(&self, now: SystemTime) -> bool {
        self.valid_until.is_some_and(|last_day| last_day.has_passed(now))
    }

    /// Dot segments are refused here too: an upstream may resolve them to another path.
    pub fn may_access(&self, path: &str) -> bool {
        match &self.allowed_prefixes {
            None => true,
            Some(prefixes) => !has_dot_segment(path) && prefixes.iter().any(|prefix| prefix.covers(path)),
        }
    }
}

pub struct KeyRing(Vec<Client>);

impl KeyRing {
    pub fn new(keys: Vec<KeyConfig>, default_limit: RateLimit) -> Self {
        let clients = keys.into_iter().map(|key| Client {
            name: key.name,
            bucket: Arc::new(TokenBucket::new(key.rate_limit.unwrap_or(default_limit))),
            hash: key.sha256,
            allowed_prefixes: key.allowed_prefixes,
            valid_until: key.valid_until,
            quota: key.quota,
        });
        Self(clients.collect())
    }

    /// Like `new`, but keys that existed before keep their rate limit state.
    pub fn succeeded_by(&self, keys: Vec<KeyConfig>, default_limit: RateLimit) -> Self {
        let now = Instant::now();
        let limits: Vec<RateLimit> = keys.iter().map(|key| key.rate_limit.unwrap_or(default_limit)).collect();
        let mut successor = Self::new(keys, default_limit);
        for (client, limit) in successor.0.iter_mut().zip(limits) {
            if let Some(known) = self.0.iter().find(|known| known.hash == client.hash) {
                known.bucket.change_limit(limit, now);
                client.bucket = known.bucket.clone();
            }
        }
        successor
    }

    /// Finds the caller. A request with several key headers is ambiguous and matches nobody.
    pub fn identify(&self, headers: &HeaderMap) -> Option<&Client> {
        let mut values = headers.get_all(API_KEY_HEADER).iter();
        let key = values.next()?;
        if values.next().is_some() {
            return None;
        }
        self.find(&KeyHash::of(key.as_bytes()))
    }

    /// Compares with every stored hash, so timing reveals neither a partial nor a full match.
    fn find(&self, presented: &KeyHash) -> Option<&Client> {
        let not_found = self.0.len() as u64;
        let mut position = not_found;
        for (index, client) in (0u64..).zip(&self.0) {
            let matches: Choice = client.hash.0.ct_eq(&presented.0);
            position.conditional_assign(&index, matches);
        }
        self.0.get(usize::try_from(position).ok()?)
    }
}

/// Reads from stdin so that the key stays out of the process list and shell history.
pub fn print_hash_of_stdin_key() -> Result<(), String> {
    let mut input = Vec::new();
    io::stdin()
        .take(MAX_KEY_BYTES as u64 + 1)
        .read_to_end(&mut input)
        .map_err(|error| format!("cannot read the key from stdin: {error}"))?;
    println!("{}", hash_new_key(&input)?);
    Ok(())
}

fn hash_new_key(input: &[u8]) -> Result<KeyHash, String> {
    let key = input.strip_suffix(b"\n").unwrap_or(input);
    let key = key.strip_suffix(b"\r").unwrap_or(key);
    if key.len() < MIN_KEY_CHARS {
        return Err(format!("the key is too short: use at least {MIN_KEY_CHARS} random characters"));
    }
    if key.len() > MAX_KEY_BYTES {
        return Err(format!("the key is longer than {MAX_KEY_BYTES} bytes"));
    }
    if !key.iter().all(u8::is_ascii_graphic) {
        return Err("the key must be a single line of ASCII without spaces".to_owned());
    }
    Ok(KeyHash::of(key))
}
