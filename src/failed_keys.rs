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

pub struct FailedKeys {
    limit: RateLimit,
    buckets: Mutex<HashMap<IpAddr, TokenBucket>>,
}

impl FailedKeys {
    pub fn new(limit: RateLimit) -> Self {
        Self { limit, buckets: Mutex::default() }
    }

    /// Fails while the address has used up its wrong attempts.
    pub fn check(&self, address: IpAddr, now: Instant) -> Result<(), Duration> {
        match self.buckets().get(&network_of(address)) {
            Some(bucket) => bucket.check(now),
            None => Ok(()),
        }
    }

    pub fn record(&self, address: IpAddr, now: Instant) {
        let network = network_of(address);
        let mut buckets = self.buckets();
        if !buckets.contains_key(&network) && buckets.len() >= MAX_TRACKED_ADDRESSES {
            make_room(&mut buckets, now);
        }
        let bucket = buckets.entry(network).or_insert_with(|| TokenBucket::new(self.limit));
        // An empty bucket needs no further punishment.
        let _ = bucket.take(now);
    }

    fn buckets(&self) -> MutexGuard<'_, HashMap<IpAddr, TokenBucket>> {
        self.buckets.lock().unwrap_or_else(PoisonError::into_inner)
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
