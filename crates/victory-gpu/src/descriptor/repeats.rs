//! How often a host slot is made from a view that was made before
//! (`VICTORY_VIEW_REPEATS=1`; off by default: nothing is counted).
//!
//! Of the heaps' round, "making" was 54 of 63 ms a frame in a heavy world
//! scene (run 140541, 11:40): 11,299 records a frame mirrored. Whether a
//! cache of made host descriptors (copied with `CopyDescriptorsSimple`
//! instead of made again) would save that time depends on how often the
//! same view comes back. Counted here, each time a slot is made from a
//! record other than the one it showed:
//! - by key: the same view object of ours (index and generation) made
//!   before, into this slot or another;
//! - by content: a view of the same description (resource, words) made
//!   before, whatever its object (a title that makes a new view each frame
//!   for the same texture);
//!
//! each in the last five seconds and since the start, with the time those
//! makings took on all threads. A line every five seconds.

use std::collections::{HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use super::View;

/// Past this many distinct keys or contents the sets since the start are
/// emptied (counted as such in the line), so a long run stays bounded.
const MOST_EVER: usize = 4_000_000;

/// Whether the counting is on.
pub(crate) fn on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("VICTORY_VIEW_REPEATS").is_some_and(|v| v == "1"))
}

/// The view's kind, for the line: 0 textures (views of resources or of
/// placed memory that read textures), 1 buffers and constants, 2 unordered
/// access, 3 samplers.
fn kind(view: &View) -> usize {
    match view {
        View::Shader(..) => {
            if super::host::is_texture_view(view) {
                0
            } else {
                1
            }
        }
        View::Placed(false, ..) => {
            if super::host::is_texture_view(view) {
                0
            } else {
                1
            }
        }
        View::Constant(..) => 1,
        View::Unordered(..) | View::Placed(true, ..) => 2,
        View::Sampler(..) | View::ConsoleSampler(..) => 3,
    }
}

fn content(view: &View) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    view.hash(&mut h);
    h.finish()
}

#[derive(Default)]
struct Window {
    /// Makings by kind.
    made: [u64; 4],
    /// Of them, a key or a content already made in this window, by kind.
    key_again: [u64; 4],
    content_again: [u64; 4],
    /// Of them, a key or a content made at any time before.
    key_ever: [u64; 4],
    content_ever: [u64; 4],
    /// Nanoseconds, all makings and those whose content was made before.
    ns: u64,
    ns_content_ever: u64,
}

#[derive(Default)]
struct State {
    keys: HashSet<u64>,
    contents: HashSet<u64>,
    window_keys: HashSet<u64>,
    window_contents: HashMap<u64, u32>,
    window: Window,
    since: Option<Instant>,
    emptied: u64,
}

static STATE: Mutex<Option<State>> = Mutex::new(None);

/// Counts one making when dropped: from [`probe`] to the end of the making.
pub(crate) struct Probe {
    key: u64,
    content: u64,
    kind: usize,
    began: Instant,
}

/// A probe for a slot being made from `view` (object `key`), when counting
/// is on.
pub(crate) fn probe(key: u64, view: &View) -> Option<Probe> {
    on().then(|| Probe { key, content: content(view), kind: kind(view), began: Instant::now() })
}

impl Drop for Probe {
    fn drop(&mut self) {
        let ns = self.began.elapsed().as_nanos() as u64;
        let mut guard = STATE.lock().unwrap_or_else(|e| e.into_inner());
        let state = guard.get_or_insert_with(State::default);
        let since = *state.since.get_or_insert_with(Instant::now);
        let k = self.kind;
        let w = &mut state.window;
        w.made[k] += 1;
        w.ns += ns;
        if !state.window_keys.insert(self.key) {
            w.key_again[k] += 1;
        }
        let seen = state.window_contents.entry(self.content).or_insert(0);
        if *seen > 0 {
            w.content_again[k] += 1;
        }
        *seen += 1;
        if !state.keys.insert(self.key) {
            w.key_ever[k] += 1;
        }
        if !state.contents.insert(self.content) {
            w.content_ever[k] += 1;
            w.ns_content_ever += ns;
        }
        if state.keys.len() > MOST_EVER || state.contents.len() > MOST_EVER {
            state.keys.clear();
            state.contents.clear();
            state.emptied += 1;
        }
        let elapsed = since.elapsed();
        if elapsed >= Duration::from_secs(5) {
            let w = std::mem::take(&mut state.window);
            let distinct = state.window_contents.len();
            let busiest = state.window_contents.values().copied().max().unwrap_or(0);
            state.window_keys.clear();
            state.window_contents.clear();
            state.since = None;
            let emptied = state.emptied;
            drop(guard);
            log(&w, elapsed, distinct, busiest, emptied);
        }
    }
}

fn log(w: &Window, elapsed: Duration, distinct: usize, busiest: u32, emptied: u64) {
    let secs = elapsed.as_secs_f64();
    let made: u64 = w.made.iter().sum();
    let pct = |n: u64| if made == 0 { 0.0 } else { 100.0 * n as f64 / made as f64 };
    let sum = |a: &[u64; 4]| a.iter().sum::<u64>();
    tracing::info!(
        "view repeats (VICTORY_VIEW_REPEATS=1), last {secs:.1} s: {made} slots made ({:.0}/s; textures {}, buffers {}, unordered {}, samplers {}) \
         in {:.1} ms on all threads; {distinct} distinct contents, the most made {busiest} times; \
         made again in these seconds: by key {} ({:.1}%), by content {} ({:.1}%; textures {}, buffers {}); \
         made at any time before: by key {} ({:.1}%), by content {} ({:.1}%; textures {}, buffers {}) taking {:.1} ms of the making; \
         sets since the start emptied {emptied} times",
        made as f64 / secs,
        w.made[0],
        w.made[1],
        w.made[2],
        w.made[3],
        w.ns as f64 / 1e6,
        sum(&w.key_again),
        pct(sum(&w.key_again)),
        sum(&w.content_again),
        pct(sum(&w.content_again)),
        w.content_again[0],
        w.content_again[1],
        sum(&w.key_ever),
        pct(sum(&w.key_ever)),
        sum(&w.content_ever),
        pct(sum(&w.content_ever)),
        w.content_ever[0],
        w.content_ever[1],
        w.ns_content_ever as f64 / 1e6,
    );
}
