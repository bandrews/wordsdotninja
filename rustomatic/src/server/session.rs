//! Resumable search sessions with an LRU cache.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::expr::{compile_with_limits, Limits};
use crate::index::Index;
use crate::search::{ExprFilter, SearchDriver, DEFAULT_RESTART};

#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub struct SessionKey {
    pub dictionary: String,
    pub query: String,
}

/// One result as served to clients.
#[derive(Clone, Debug, serde::Serialize)]
pub struct Hit {
    pub text: String,
    pub score: f64,
    pub rank: usize,
}

/// Why a search stopped producing results (if it did).
#[derive(Clone, Debug, PartialEq)]
pub enum Stop {
    /// The search space is exhausted.
    Exhausted,
    /// The step budget was used up.
    ComputationLimit(u64),
    /// The wall-clock or memory budget was used up.
    ResourceLimit(String),
    /// The expression failed to compile.
    Error(String),
}

/// A search in progress (or finished), owning its driver until it stops.
pub struct Session {
    driver: Option<SearchDriver<ExprFilter>>,
    pub results: Vec<Hit>,
    pub stop: Option<Stop>,
    pub steps: u64,
    /// Total time spent stepping this session.
    pub elapsed: Duration,
}

/// What a request learned from a session.
#[derive(Clone, Debug)]
pub struct SearchOutcome {
    pub results: Vec<Hit>,
    pub total_so_far: usize,
    pub stop: Option<Stop>,
}

impl Session {
    /// Compile the query and set up the driver. Compilation errors become a
    /// stopped session carrying the error.
    pub fn new(index: Arc<Index>, query: &str, limits: &Limits) -> Session {
        // Require a trailing space so matches are complete words.
        match compile_with_limits(&format!("({}) ", query), limits) {
            Ok(dfa) => {
                let filter = ExprFilter::new(&dfa);
                let driver = SearchDriver::new(index, filter, DEFAULT_RESTART);
                Session { driver: Some(driver), results: Vec::new(), stop: None, steps: 0, elapsed: Duration::ZERO }
            }
            Err(e) => Session {
                driver: None,
                results: Vec::new(),
                stop: Some(Stop::Error(format!("can't parse \"{}\": {}", query, e))),
                steps: 0,
                elapsed: Duration::ZERO,
            },
        }
    }

    /// Advance until at least `wanted` results exist, the search stops, the
    /// step budget `max_steps` is reached, or `time_limit` of *this call*
    /// elapses. `max_memory` bounds the driver's working set.
    pub fn advance(&mut self, wanted: usize, max_steps: u64, time_limit: Duration, max_memory: usize) {
        let started = Instant::now();
        let Some(driver) = self.driver.as_mut() else { return };
        const CHUNK: u64 = 20_000;
        let mut next_check = driver.steps() + CHUNK;
        while self.results.len() < wanted && self.stop.is_none() {
            if driver.steps() >= max_steps {
                self.stop = Some(Stop::ComputationLimit(driver.steps()));
                break;
            }
            let target = next_check.min(max_steps);
            match driver.next_within(target) {
                Some(r) => {
                    let text = String::from_utf8_lossy(trim_spaces(r.text)).into_owned();
                    let rank = self.results.len();
                    self.results.push(Hit { text, score: r.score, rank });
                }
                None => {
                    if driver.is_done() {
                        self.stop = Some(Stop::Exhausted);
                        break;
                    }
                }
            }
            // Soft limits are checked every CHUNK steps whether or not
            // results are flowing.
            if driver.steps() >= next_check {
                next_check = driver.steps() + CHUNK;
                if started.elapsed() > time_limit {
                    self.stop = Some(Stop::ResourceLimit("Query timed out (too much CPU time)".into()));
                    break;
                }
                if driver.memory_bytes() > max_memory {
                    self.stop = Some(Stop::ResourceLimit("Query used too much memory".into()));
                    break;
                }
            }
        }
        self.steps = driver.steps();
        self.elapsed += started.elapsed();
        if self.stop.is_some() {
            // Free the (possibly large) search state; results are kept.
            self.driver = None;
        }
    }

    pub fn outcome(&self, offset: usize, limit: usize) -> SearchOutcome {
        let end = (offset + limit).min(self.results.len());
        let results = if offset < end { self.results[offset..end].to_vec() } else { Vec::new() };
        SearchOutcome { results, total_so_far: self.results.len(), stop: self.stop.clone() }
    }

    pub fn memory_bytes(&self) -> usize {
        self.driver.as_ref().map(|d| d.memory_bytes()).unwrap_or(0)
            + self.results.iter().map(|h| h.text.len() + 40).sum::<usize>()
    }
}

fn trim_spaces(text: &[u8]) -> &[u8] {
    let mut end = text.len();
    while end > 0 && text[end - 1] == b' ' {
        end -= 1;
    }
    &text[..end]
}

struct Entry {
    session: Arc<Mutex<Session>>,
    last_used: u64,
}

/// A small LRU cache of sessions keyed by (dictionary, query), bounded both
/// by entry count and by the approximate memory of the sessions it holds.
pub struct SessionCache {
    inner: Mutex<Inner>,
    capacity: usize,
    max_memory: usize,
}

struct Inner {
    entries: HashMap<SessionKey, Entry>,
    tick: u64,
}

impl SessionCache {
    pub fn new(capacity: usize, max_memory: usize) -> SessionCache {
        SessionCache {
            inner: Mutex::new(Inner { entries: HashMap::new(), tick: 0 }),
            capacity: capacity.max(1),
            max_memory,
        }
    }

    /// Fetch the session for `key`, or create it with `make`.
    pub fn get_or_create<F: FnOnce() -> Session>(&self, key: SessionKey, make: F) -> Arc<Mutex<Session>> {
        let mut inner = self.inner.lock().unwrap();
        inner.tick += 1;
        let tick = inner.tick;
        if let Some(entry) = inner.entries.get_mut(&key) {
            entry.last_used = tick;
            return entry.session.clone();
        }
        while inner.entries.len() >= self.capacity {
            let oldest = inner.entries.iter().min_by_key(|(_, e)| e.last_used).map(|(k, _)| k.clone());
            match oldest {
                Some(k) => {
                    inner.entries.remove(&k);
                }
                None => break,
            }
        }
        let session = Arc::new(Mutex::new(make()));
        inner.entries.insert(key, Entry { session: session.clone(), last_used: tick });
        session
    }

    /// Evict least-recently-used sessions until the cache's total memory
    /// fits the budget. `keep` (the session just used) is never evicted.
    pub fn enforce_memory(&self, keep: &SessionKey) {
        let mut inner = self.inner.lock().unwrap();
        loop {
            let total: usize =
                inner.entries.values().map(|e| e.session.try_lock().map(|s| s.memory_bytes()).unwrap_or(0)).sum();
            if total <= self.max_memory {
                return;
            }
            let victim = inner
                .entries
                .iter()
                .filter(|(k, _)| *k != keep)
                .min_by_key(|(_, e)| e.last_used)
                .map(|(k, _)| k.clone());
            match victim {
                Some(k) => {
                    tracing::info!("evicting session {:?} to stay under the memory budget", k);
                    inner.entries.remove(&k);
                }
                None => return,
            }
        }
    }

    /// Approximate total memory held by cached sessions.
    pub fn memory_bytes(&self) -> usize {
        let inner = self.inner.lock().unwrap();
        inner.entries.values().map(|e| e.session.try_lock().map(|s| s.memory_bytes()).unwrap_or(0)).sum()
    }

    pub fn len(&self) -> usize {
        self.inner.lock().unwrap().entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}
