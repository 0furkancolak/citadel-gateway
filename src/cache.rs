//! Keeps fresh responses in memory. Every API key has its own copies, because the upstream may
//! know from other headers who is asking, and no key may see what was meant for another one.

use std::collections::HashMap;
use std::pin::Pin;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::task::{Context, Poll, ready};
use std::time::{Duration, Instant};

use http_body_util::{BodyExt, Full};
use hyper::Response;
use hyper::body::{Body, Bytes, Frame, SizeHint};
use hyper::header::{AGE, HeaderMap, HeaderName, HeaderValue};
use hyper::http::request::Parts;

use crate::body::BoxError;
use crate::reply::ReplyBody;
use crate::routes::normalized;

mod policy;
#[cfg(test)]
mod tests;

pub use policy::CacheUse;

const MAX_BODY_BYTES: usize = 1024 * 1024;
/// Rough cost of an entry beyond its texts, so that tiny responses cannot fill the memory.
const ENTRY_OVERHEAD_BYTES: usize = 512;
/// Making more room than needed keeps the search for old entries rare.
const FILL_AFTER_CLEANUP: f64 = 0.9;

pub struct ResponseCache {
    max_bytes: usize,
    entries: Mutex<Entries>,
}

#[derive(Default)]
struct Entries {
    by_key: HashMap<CacheKey, Entry>,
    bytes: usize,
    /// Grows whenever something is invalidated. A response that was requested before that may
    /// already be outdated when it arrives.
    invalidations: u64,
}

#[derive(Clone, PartialEq, Eq, Hash)]
struct CacheKey {
    client: String,
    route: String,
    /// As the client wrote it. Other spellings of the same path get their own entry.
    path_and_query: String,
}

struct Entry {
    headers: HeaderMap,
    body: Bytes,
    /// The request headers that the response depends on, with the values it was made for.
    varies_with: Vec<(HeaderName, Vec<HeaderValue>)>,
    age_when_stored: Duration,
    stored_at: Instant,
    fresh_until: Instant,
    bytes: usize,
}

impl Entry {
    fn answers(&self, request_headers: &HeaderMap, now: Instant) -> bool {
        let has_same_values = |(name, values): &(HeaderName, Vec<HeaderValue>)| {
            request_headers.get_all(name).iter().eq(values.iter())
        };
        now < self.fresh_until && self.varies_with.iter().all(has_same_values)
    }

    fn to_response(&self, now: Instant) -> Response<ReplyBody> {
        let body = Full::from(self.body.clone()).map_err(|never| match never {});
        let mut response = Response::new(body.boxed_unsync());
        *response.headers_mut() = self.headers.clone();
        let age = self.age_when_stored + now.duration_since(self.stored_at);
        response.headers_mut().insert(AGE, age.as_secs().into());
        response
    }
}

impl ResponseCache {
    pub fn new(max_bytes: u64) -> Self {
        let max_bytes = usize::try_from(max_bytes).unwrap_or(usize::MAX);
        Self { max_bytes, entries: Mutex::default() }
    }

    /// The place of a request in the cache, unless it has to go to the upstream unseen.
    pub fn slot(self: &Arc<Self>, client: &str, route: &str, request: &Parts) -> Option<CacheSlot> {
        let request_use = CacheUse::of(request);
        if request_use == CacheUse::None {
            return None;
        }
        let path_and_query = request.uri.path_and_query()?.to_string();
        Some(CacheSlot {
            cache: self.clone(),
            key: CacheKey { client: client.to_owned(), route: route.to_owned(), path_and_query },
            request_headers: request.headers.clone(),
            request_use,
            invalidations: self.entries().invalidations,
        })
    }

    /// Forgets a path for every key after a request that probably changed it.
    pub fn invalidate(&self, route: &str, path: &str) {
        let path = normalized(path);
        let is_same_path = |key: &CacheKey| {
            let path_of_entry = key.path_and_query.split('?').next().map(normalized);
            key.route == route && path_of_entry.as_ref() == Some(&path)
        };
        let mut entries = self.entries();
        entries.invalidations += 1;
        entries.retain(|key, _| !is_same_path(key));
    }

    fn store(&self, key: CacheKey, entry: Entry, invalidations: u64) {
        let mut entries = self.entries();
        if entries.invalidations != invalidations || entry.bytes > self.max_bytes {
            return;
        }
        entries.insert(key, entry);
        if entries.bytes > self.max_bytes {
            entries.make_room(self.max_bytes, Instant::now());
        }
    }

    fn entries(&self) -> MutexGuard<'_, Entries> {
        self.entries.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl Entries {
    fn insert(&mut self, key: CacheKey, entry: Entry) {
        self.bytes += entry.bytes;
        if let Some(replaced) = self.by_key.insert(key, entry) {
            self.bytes -= replaced.bytes;
        }
    }

    fn retain(&mut self, mut is_kept: impl FnMut(&CacheKey, &Entry) -> bool) {
        self.by_key.retain(|key, entry| is_kept(key, entry));
        self.bytes = self.by_key.values().map(|entry| entry.bytes).sum();
    }

    /// Drops what is no longer fresh, then what would stop being fresh first.
    fn make_room(&mut self, max_bytes: usize, now: Instant) {
        self.retain(|_, entry| now < entry.fresh_until);
        let mut by_freshness: Vec<(Instant, CacheKey)> =
            self.by_key.iter().map(|(key, entry)| (entry.fresh_until, key.clone())).collect();
        by_freshness.sort_by_key(|(fresh_until, _)| *fresh_until);
        let wanted_bytes = max_bytes as f64 * FILL_AFTER_CLEANUP;
        for (_, key) in by_freshness {
            if self.bytes as f64 <= wanted_bytes {
                break;
            }
            if let Some(removed) = self.by_key.remove(&key) {
                self.bytes -= removed.bytes;
            }
        }
    }
}

pub struct CacheSlot {
    cache: Arc<ResponseCache>,
    key: CacheKey,
    request_headers: HeaderMap,
    request_use: CacheUse,
    invalidations: u64,
}

impl CacheSlot {
    pub fn stored_response(&self) -> Option<Response<ReplyBody>> {
        if self.request_use != CacheUse::ReadAndStore {
            return None;
        }
        let now = Instant::now();
        let entries = self.cache.entries();
        let entry = entries.by_key.get(&self.key)?;
        entry.answers(&self.request_headers, now).then(|| entry.to_response(now))
    }

    /// Passes the response on and stores it once it is complete, if its headers allow that.
    pub fn keep(self, response: Response<ReplyBody>) -> Response<ReplyBody> {
        let Some(freshness) = policy::freshness(response.status(), response.headers()) else {
            return response;
        };
        let Some(varies_with) = policy::varying_headers(response.headers(), &self.request_headers) else {
            return response;
        };
        let received_at = Instant::now();
        let (head, body) = response.into_parts();
        let recording = Recording {
            entry_headers: head.headers.clone(),
            collected: Vec::new(),
            varies_with,
            age: freshness.age,
            received_at,
            fresh_until: received_at + freshness.remaining,
            slot: self,
        };
        let mut body = RecordingBody { inner: body, recording: Some(recording) };
        body.finish_if_complete();
        Response::from_parts(head, body.boxed_unsync())
    }
}

struct Recording {
    slot: CacheSlot,
    entry_headers: HeaderMap,
    collected: Vec<u8>,
    varies_with: Vec<(HeaderName, Vec<HeaderValue>)>,
    age: Duration,
    received_at: Instant,
    fresh_until: Instant,
}

impl Recording {
    fn store(self) {
        let headers = &self.entry_headers;
        let header_bytes: usize = headers.iter().map(|(name, value)| name.as_str().len() + value.len()).sum();
        let bytes =
            ENTRY_OVERHEAD_BYTES + self.collected.len() + header_bytes + self.slot.key.path_and_query.len();
        let entry = Entry {
            headers: self.entry_headers,
            body: self.collected.into(),
            varies_with: self.varies_with,
            age_when_stored: self.age,
            stored_at: self.received_at,
            fresh_until: self.fresh_until,
            bytes,
        };
        self.slot.cache.store(self.slot.key, entry, self.slot.invalidations);
    }
}

/// Copies a body while it streams to the client. An incomplete body is never stored.
struct RecordingBody {
    inner: ReplyBody,
    recording: Option<Recording>,
}

impl RecordingBody {
    fn record(&mut self, frame: &Frame<Bytes>) {
        let Some(recording) = &mut self.recording else {
            return;
        };
        match frame.data_ref() {
            Some(data) if recording.collected.len() + data.len() <= MAX_BODY_BYTES => {
                recording.collected.extend_from_slice(data);
            }
            _ => self.recording = None,
        }
    }

    fn finish_if_complete(&mut self) {
        if self.inner.is_end_stream() {
            self.finish();
        }
    }

    fn finish(&mut self) {
        if let Some(recording) = self.recording.take() {
            recording.store();
        }
    }
}

impl Body for RecordingBody {
    type Data = Bytes;
    type Error = BoxError;

    fn poll_frame(
        mut self: Pin<&mut Self>,
        context: &mut Context,
    ) -> Poll<Option<Result<Frame<Bytes>, BoxError>>> {
        let frame = ready!(Pin::new(&mut self.inner).poll_frame(context));
        match &frame {
            Some(Ok(frame)) => {
                self.record(frame);
                // The end may never be asked for once the last byte is known to be sent.
                self.finish_if_complete();
            }
            Some(Err(_)) => self.recording = None,
            None => self.finish(),
        }
        Poll::Ready(frame)
    }

    fn is_end_stream(&self) -> bool {
        self.inner.is_end_stream()
    }

    fn size_hint(&self) -> SizeHint {
        self.inner.size_hint()
    }
}
