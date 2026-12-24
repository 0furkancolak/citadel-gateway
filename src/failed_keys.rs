//! Slows down guessing: each client address may present only so many wrong keys.

use std::collections::HashMap;
use std::net::{IpAddr, Ipv6Addr};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use crate::rate_limit::{RateLimit, TokenBucket};

#[cfg(test)]
mod tests;

/// Bounds the memory that an attacker with many addresses can claim.
const MAX_TRACKED_ADDRESSES: usize = 10_000;

/// One IPv6 customer usually controls a whole /64 network.
const IPV6_NETWORK_MASK: u128 = !(u64::MAX as u128);

pub struct FailedKeys(Mutex<Attempts>);

struct Attempts {
    limit: RateLimit,
    buckets: HashMap<IpAddr, TokenBucket>,
}

impl FailedKeys {
    pub fn new(limit: RateLimit) -> Self {
        Self(Mutex::new(Attempts { limit, buckets: HashMap::new() }))
    }

    pub fn limit(&self) -> RateLimit {
        self.attempts().limit
    }

    pub fn change_limit(&self, limit: RateLimit, now: Instant) {
        let mut attempts = self.attempts();
        attempts.limit = limit;
        attempts.buckets.values().for_each(|bucket| bucket.change_limit(limit, now));
    }

    /// Fails while the address has used up its wrong attempts.
    pub fn check(&self, address: IpAddr, now: Instant) -> Result<(), Duration> {
        match self.attempts().buckets.get(&network_of(address)) {
            Some(bucket) => bucket.check(now),
            None => Ok(()),
        }
    }

    pub fn record(&self, address: IpAddr, now: Instant) {
        let network = network_of(address);
        let mut attempts = self.attempts();
        let Attempts { limit, buckets } = &mut *attempts;
        if !buckets.contains_key(&network) && buckets.len() >= MAX_TRACKED_ADDRESSES {
            make_room(buckets, now);
        }
        let bucket = buckets.entry(network).or_insert_with(|| TokenBucket::new(*limit));
        // An empty bucket needs no further punishment.
        let _ = bucket.take(now);
    }

    fn attempts(&self) -> MutexGuard<'_, Attempts> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// Forgets every address that has recovered, or else the one closest to it.
fn make_room(buckets: &mut HashMap<IpAddr, TokenBucket>, now: Instant) {
    buckets.retain(|_, bucket| bucket.fill_ratio(now) < 1.0);
    if buckets.len() < MAX_TRACKED_ADDRESSES {
        return;
    }
    let fullest =
        buckets.iter().max_by(|(_, left), (_, right)| left.fill_ratio(now).total_cmp(&right.fill_ratio(now)));
    if let Some(address) = fullest.map(|(address, _)| *address) {
        buckets.remove(&address);
    }
}

fn network_of(address: IpAddr) -> IpAddr {
    match address.to_canonical() {
        IpAddr::V6(address) => Ipv6Addr::from_bits(address.to_bits() & IPV6_NETWORK_MASK).into(),
        address => address,
    }
}
