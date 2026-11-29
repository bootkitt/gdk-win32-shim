//! Buffer views made once and copied after (`VICTORY_VIEW_CACHE=1`; off by
//! default, an A/B switch).
//!
//! Run 152533 (`VICTORY_VIEW_REPEATS=1`, `super::repeats`): of 0.8 to 1.1
//! million host slots made every five seconds, 97 % were made from a view
//! made before, two thirds of them buffer views and constant buffers; one
//! view was made 50,440 times in five seconds, the title writing a few views
//! into its slots over and over. Each was a `Create*View` (two with its raw
//! twin). Here such a descriptor is made once into a heap of ours the card
//! does not see and copied (`CopyDescriptorsSimple`) every time after.
//!
//! The key is what the descriptor is made from, whole: the buffer object and
//! every field of the description. The same key gives the same bytes, so a
//! copy is the descriptor `Create*View` would have made; nothing about the
//! title's view is assumed. An entry holds its buffer, so the buffer's
//! address cannot be another buffer's while the entry lives; entries not
//! used for two seconds, or the oldest when a part of the heap is full, are
//! let go (the buffer through `retire_resource`, as slots let go of theirs).
//! Textures are not kept: holding their host copies would keep them on the
//! card past the residency's own choices.

use std::collections::HashMap;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::time::Instant;

use windows::Win32::Graphics::Direct3D12::*;
use windows::core::Interface;

use crate::host::host;

/// Parts of the cache, each with its own lock and its own slots.
const SHARDS: usize = 16;
/// Slots of one part.
const SLOTS: u32 = 4096;
/// An entry not used for this long is let go when its part is full.
const IDLE_MS: u64 = 2000;

pub(crate) fn on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("VICTORY_VIEW_CACHE").is_some_and(|v| v == "1"))
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
struct Key {
    buffer: usize,
    kind: u8,
    words: [u64; 4],
}

impl Key {
    fn shard(&self) -> usize {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        self.hash(&mut h);
        (h.finish() as usize) % SHARDS
    }
}

struct Entry {
    slot: u32,
    buffer: ID3D12Resource,
    used: u64,
}

struct Shard {
    entries: HashMap<Key, Entry>,
    free: Vec<u32>,
    next: u32,
}

struct Cache {
    _heap: ID3D12DescriptorHeap,
    start: usize,
    step: usize,
    shards: Vec<Mutex<Shard>>,
}

// SAFETY: descriptor heaps are free-threaded; every slot is written and read
// under its part's lock.
unsafe impl Send for Cache {}
// SAFETY: as above.
unsafe impl Sync for Cache {}

fn cache() -> Option<&'static Cache> {
    static CACHE: std::sync::OnceLock<Option<Cache>> = std::sync::OnceLock::new();
    CACHE
        .get_or_init(|| {
            let host = host()?;
            // SAFETY: plain heap creation.
            let heap: ID3D12DescriptorHeap = unsafe {
                host.device.CreateDescriptorHeap(&D3D12_DESCRIPTOR_HEAP_DESC {
                    Type: D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV,
                    NumDescriptors: SLOTS * SHARDS as u32,
                    Flags: D3D12_DESCRIPTOR_HEAP_FLAG_NONE,
                    NodeMask: 0,
                })
            }
            .ok()?;
            // SAFETY: a live heap.
            let start = unsafe { heap.GetCPUDescriptorHandleForHeapStart() }.ptr;
            // SAFETY: a plain query.
            let step = unsafe { host.device.GetDescriptorHandleIncrementSize(D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV) } as usize;
            tracing::info!(slots = SLOTS * SHARDS as u32, "view cache: buffer views made once and copied after (VICTORY_VIEW_CACHE=1)");
            Some(Cache {
                _heap: heap,
                start,
                step,
                shards: (0..SHARDS)
                    .map(|_| Mutex::new(Shard { entries: HashMap::new(), free: Vec::new(), next: 0 }))
                    .collect(),
            })
        })
        .as_ref()
}

/// Hits, makings, entries let go, and the nanoseconds of hits and makings,
/// since the last line.
static COUNTS: [AtomicU64; 5] = [const { AtomicU64::new(0) }; 5];
static LAST_LINE: Mutex<Option<Instant>> = Mutex::new(None);

fn now_ms() -> u64 {
    static START: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
    START.get_or_init(Instant::now).elapsed().as_millis() as u64
}

/// Puts the descriptor of `key` at `at`: copied from the cache, or made by
/// `make` into a slot of the cache first. Without the cache, `make` at `at`.
fn put(key: Key, buffer: &ID3D12Resource, at: D3D12_CPU_DESCRIPTOR_HANDLE, make: impl FnOnce(D3D12_CPU_DESCRIPTOR_HANDLE)) {
    let (Some(cache), Some(host)) = (cache(), host()) else {
        return make(at);
    };
    let began = Instant::now();
    let now = now_ms();
    let shard = &cache.shards[key.shard()];
    let mut part = shard.lock().unwrap_or_else(|e| e.into_inner());
    let base = key.shard() as u32 * SLOTS;
    let handle = |slot: u32| D3D12_CPU_DESCRIPTOR_HANDLE { ptr: cache.start + (base + slot) as usize * cache.step };
    let hit = if let Some(entry) = part.entries.get_mut(&key) {
        entry.used = now;
        Some(entry.slot)
    } else {
        None
    };
    let slot = match hit {
        Some(slot) => slot,
        None => {
            let slot = match part.free.pop() {
                Some(slot) => slot,
                None if part.next < SLOTS => {
                    part.next += 1;
                    part.next - 1
                }
                None => match let_go(&mut part, now) {
                    Some(slot) => slot,
                    // (Nothing to let go: cannot happen with SLOTS > 0.)
                    None => {
                        drop(part);
                        return make(at);
                    }
                },
            };
            make(handle(slot));
            part.entries.insert(key, Entry { slot, buffer: buffer.clone(), used: now });
            slot
        }
    };
    // SAFETY: a slot of our heap the card does not see, written under this
    // lock, to a slot of the caller's.
    unsafe { host.device.CopyDescriptorsSimple(1, at, handle(slot), D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV) };
    drop(part);
    let ns = began.elapsed().as_nanos() as u64;
    if hit.is_some() {
        COUNTS[0].fetch_add(1, Relaxed);
        COUNTS[3].fetch_add(ns, Relaxed);
    } else {
        COUNTS[1].fetch_add(1, Relaxed);
        COUNTS[4].fetch_add(ns, Relaxed);
    }
    line();
}

/// Lets go of the entries of `part` idle for [`IDLE_MS`], or of its oldest
/// if none is; returns a slot that is free now.
fn let_go(part: &mut Shard, now: u64) -> Option<u32> {
    let idle: Vec<Key> = part
        .entries
        .iter()
        .filter(|(_, e)| now.saturating_sub(e.used) >= IDLE_MS)
        .map(|(k, _)| *k)
        .collect();
    let gone = if idle.is_empty() {
        part.entries.iter().min_by_key(|(_, e)| e.used).map(|(k, _)| vec![*k]).unwrap_or_default()
    } else {
        idle
    };
    for key in gone {
        if let Some(entry) = part.entries.remove(&key) {
            part.free.push(entry.slot);
            crate::host::retire_resource(entry.buffer);
            COUNTS[2].fetch_add(1, Relaxed);
        }
    }
    part.free.pop()
}

fn line() {
    let mut last = LAST_LINE.lock().unwrap_or_else(|e| e.into_inner());
    let since = *last.get_or_insert_with(Instant::now);
    let elapsed = since.elapsed();
    if elapsed.as_secs() < 5 {
        return;
    }
    *last = Some(Instant::now());
    drop(last);
    let [hits, made, gone, hit_ns, made_ns] = [0, 1, 2, 3, 4].map(|i| COUNTS[i].swap(0, Relaxed));
    let kept: usize = cache()
        .map(|c| c.shards.iter().map(|s| s.lock().unwrap_or_else(|e| e.into_inner()).entries.len()).sum())
        .unwrap_or(0);
    let avg = |ns: u64, n: u64| if n == 0 { 0.0 } else { ns as f64 / n as f64 / 1000.0 };
    let all = hits + made;
    tracing::info!(
        "view cache (VICTORY_VIEW_CACHE=1), last {:.1} s: {hits} copied ({:.1}%, {:.2} us each, {:.1} ms in all), \
         {made} made ({:.2} us each, {:.1} ms in all), {gone} let go, {kept} kept",
        elapsed.as_secs_f64(),
        if all == 0 { 0.0 } else { 100.0 * hits as f64 / all as f64 },
        avg(hit_ns, hits),
        hit_ns as f64 / 1e6,
        avg(made_ns, made),
        made_ns as f64 / 1e6,
    );
}

/// `CreateShaderResourceView` of a buffer view of `buffer`, through the cache.
pub(crate) fn srv(buffer: &ID3D12Resource, desc: &D3D12_SHADER_RESOURCE_VIEW_DESC, at: D3D12_CPU_DESCRIPTOR_HANDLE) {
    let create = |to: D3D12_CPU_DESCRIPTOR_HANDLE| {
        if let Some(host) = host() {
            // SAFETY: a live buffer and a slot of ours (the caller's or the cache's).
            unsafe { host.device.CreateShaderResourceView(buffer, Some(desc), to) };
        }
    };
    if !on() || desc.ViewDimension != D3D12_SRV_DIMENSION_BUFFER {
        return create(at);
    }
    // SAFETY: a buffer view's union member.
    let b = unsafe { desc.Anonymous.Buffer };
    let key = Key {
        buffer: buffer.as_raw() as usize,
        kind: 1,
        words: [
            u64::from(desc.Format.0 as u32) | u64::from(desc.Shader4ComponentMapping) << 32,
            b.FirstElement,
            u64::from(b.NumElements) | u64::from(b.StructureByteStride) << 32,
            u64::from(b.Flags.0 as u32),
        ],
    };
    put(key, buffer, at, create);
}

/// `CreateUnorderedAccessView` of a buffer view of `buffer` (no counter),
/// through the cache.
pub(crate) fn uav(buffer: &ID3D12Resource, desc: &D3D12_UNORDERED_ACCESS_VIEW_DESC, at: D3D12_CPU_DESCRIPTOR_HANDLE) {
    let create = |to: D3D12_CPU_DESCRIPTOR_HANDLE| {
        if let Some(host) = host() {
            // SAFETY: a live buffer and a slot of ours.
            unsafe { host.device.CreateUnorderedAccessView(buffer, None::<&ID3D12Resource>, Some(desc), to) };
        }
    };
    if !on() || desc.ViewDimension != D3D12_UAV_DIMENSION_BUFFER {
        return create(at);
    }
    // SAFETY: a buffer view's union member.
    let b = unsafe { desc.Anonymous.Buffer };
    let key = Key {
        buffer: buffer.as_raw() as usize,
        kind: 2,
        words: [
            u64::from(desc.Format.0 as u32),
            b.FirstElement,
            u64::from(b.NumElements) | u64::from(b.StructureByteStride) << 32,
            b.CounterOffsetInBytes | u64::from(b.Flags.0 as u32) << 32,
        ],
    };
    put(key, buffer, at, create);
}

/// `CreateConstantBufferView` of `desc`, whose memory `buffer` holds,
/// through the cache.
pub(crate) fn cbv(buffer: &ID3D12Resource, desc: &D3D12_CONSTANT_BUFFER_VIEW_DESC, at: D3D12_CPU_DESCRIPTOR_HANDLE) {
    let create = |to: D3D12_CPU_DESCRIPTOR_HANDLE| {
        if let Some(host) = host() {
            // SAFETY: memory of a live buffer and a slot of ours.
            unsafe { host.device.CreateConstantBufferView(Some(desc), to) };
        }
    };
    if !on() {
        return create(at);
    }
    let key = Key {
        buffer: buffer.as_raw() as usize,
        kind: 3,
        words: [desc.BufferLocation, u64::from(desc.SizeInBytes), 0, 0],
    };
    put(key, buffer, at, create);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_differ_by_every_field() {
        let a = Key { buffer: 1, kind: 1, words: [1, 2, 3, 4] };
        let mut b = a;
        b.words[3] = 5;
        assert_ne!(a, b);
        let mut c = a;
        c.kind = 2;
        assert_ne!(a, c);
        assert!(a.shard() < SHARDS);
        assert_eq!(a.shard(), Key { buffer: 1, kind: 1, words: [1, 2, 3, 4] }.shard());
    }
}
