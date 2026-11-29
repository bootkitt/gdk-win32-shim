//! Pipeline states. Both descriptions start as on PC: the root signature,
//! then the shader stages (five for graphics, one for compute); streams
//! carry the rest of the graphics state as subobjects of the standard
//! types.
//!
//! Host pipelines are made on a pipeline's first draw, not at creation:
//! The title creates some 60,000 pipelines in its first 20
//! seconds and draws with a few dozen (decision 0007, step 3). Shader
//! containers are shared by content hash and translated once, on first
//! use (decision 0003).
//!
//! shortcut: only vertex plus pixel pipelines from streams and compute
//! pipelines get host pipelines; mesh, tessellation and geometry stages,
//! and the plain graphics description, keep their containers only. The 32-byte
//! packet after the header stays zero: titles only copy it inline, which
//! our null command-list limits keep from running.
#![allow(clippy::not_unsafe_ptr_arg_deref)]

use std::collections::HashMap;
use std::mem::offset_of;
use std::sync::{Arc, Mutex, OnceLock};

use crate::object::{self, E_INVALIDARG, E_NOTIMPL, HRESULT, Iid, Object, PIPELINE, S_OK, Table, This, guid};
use crate::resource::PAGEABLE_IIDS;

const PIPELINE_IIDS: [Iid; 4] = [
    guid(
        0x765a30f3,
        0xf624,
        0x4c6f,
        [0xa8, 0x28, 0xac, 0xe9, 0x48, 0x62, 0x24, 0x45],
    ),
    PAGEABLE_IIDS[0],
    PAGEABLE_IIDS[1],
    PAGEABLE_IIDS[2],
];

#[repr(C)]
pub(crate) struct Bytecode {
    code: *const u8,
    size: usize,
}

#[repr(C)]
pub(crate) struct GraphicsHead {
    root: This,
    /// Vertex, pixel, domain, hull, geometry.
    stages: [Bytecode; 5],
}

#[repr(C)]
pub(crate) struct ComputeHead {
    root: This,
    stage: Bytecode,
}

/// A shader container a title passed, shared by every pipeline with the
/// same bytes.
pub(crate) struct Shader {
    pub(crate) stage: &'static str,
    /// The first 8 bytes of its BLAKE3, as logged.
    pub(crate) hash: String,
    container: Vec<u8>,
    /// Its part in the stand-in for the indirect light.
    #[cfg(windows)]
    pub(crate) ambient: Option<crate::ambient::Role>,
    #[cfg(windows)]
    translated: OnceLock<Option<Translated>>,
}

impl std::fmt::Debug for Shader {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} {}", self.stage, self.hash)
    }
}

/// Every container seen, by full content hash.
static SHADERS: Mutex<Option<HashMap<[u8; 32], Arc<Shader>>>> = Mutex::new(None);

/// For the memory lines: containers kept and their bytes, translations
/// kept and the bytes of their host code. None of them is ever let go.
static KEPT: [std::sync::atomic::AtomicU64; 4] = [const { std::sync::atomic::AtomicU64::new(0) }; 4];

/// What the shader table and the pipeline library keep in memory:
/// containers and their bytes, translations and their bytes, the bytes of
/// the library's file (kept whole while the library lives) and what its
/// last save wrote.
#[cfg(windows)]
#[cfg_attr(not(feature = "diagnostics"), allow(dead_code))]
pub(crate) fn kept() -> [u64; 7] {
    use std::sync::atomic::Ordering::Relaxed;
    [
        KEPT[0].load(Relaxed),
        KEPT[1].load(Relaxed),
        KEPT[2].load(Relaxed),
        KEPT[3].load(Relaxed),
        library::BLOB.load(Relaxed),
        library::SAVED.load(Relaxed),
        library::TRIMMED_BYTES.load(Relaxed),
    ]
}

/// The shared container for `bytes`.
fn shader(stage: &'static str, bytes: &[u8]) -> Arc<Shader> {
    let full = blake3::hash(bytes);
    let mut shaders = SHADERS.lock().unwrap_or_else(|e| e.into_inner());
    shaders
        .get_or_insert_with(HashMap::new)
        .entry(*full.as_bytes())
        .or_insert_with(|| {
            KEPT[0].fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            KEPT[1].fetch_add(bytes.len() as u64, std::sync::atomic::Ordering::Relaxed);
            Arc::new(Shader {
                stage,
                hash: full.to_hex()[..16].to_owned(),
                container: bytes.to_vec(),
                #[cfg(windows)]
                ambient: (stage == "compute").then(|| crate::ambient::role(bytes)).flatten(),
                #[cfg(windows)]
                translated: OnceLock::new(),
            })
        })
        .clone()
}

/// A translated shader and the console resources its code reads.
#[cfg(windows)]
pub(crate) struct Translated {
    pub(crate) host: victory_shader::emit::HostShader,
    /// A compute program's threads in a group.
    pub(crate) threads: Option<[u32; 3]>,
    pub(crate) used: Vec<victory_shader::UsedResource>,
    pub(crate) tables: crate::draw::TablePlan,
    /// Whether the shader's code can store to buffer memory ([`stores`]);
    /// true when its code is not known.
    pub(crate) stores: bool,
    /// Whether it can store through raw addresses ([`stores_by_address`]).
    pub(crate) stores_by_address: bool,
    /// Whether it stores through a view it picks from the heap by an index,
    /// once asked (`crate::picked`).
    pub(crate) picks: std::sync::atomic::AtomicU8,
}

#[cfg(windows)]
impl Shader {
    /// The translation, made on first use; a shader that does not
    /// translate is logged once.
    pub(crate) fn translated(&self) -> Option<&Translated> {
        self.translated
            .get_or_init(|| {
                let done = translate(&self.container);
                // `VICTORY_SHADER_SAVE=<dir>`: each shader as the title gave it (`.cdxil`) and as
                // translated (`.dxil`), by the hash crash reports name it with
                if let Some(dir) = std::env::var_os("VICTORY_SHADER_SAVE") {
                    let dir = std::path::PathBuf::from(dir);
                    let _ = std::fs::create_dir_all(&dir);
                    let stem = format!("{}.{}", self.hash, self.stage);
                    let _ = std::fs::write(dir.join(format!("{stem}.cdxil")), &self.container);
                    if let Ok(t) = &done {
                        let _ = std::fs::write(dir.join(format!("{stem}.dxil")), &t.host.dxil);
                    }
                }
                if let Ok(t) = &done {
                    KEPT[2].fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    KEPT[3].fetch_add(t.host.dxil.len() as u64, std::sync::atomic::Ordering::Relaxed);
                }
                match &done {
                    Ok(t) => tracing::info!(
                        stage = self.stage,
                        hash = %self.hash,
                        user_data = t.host.user_data.len(),
                        samplers = t.host.samplers.len(),
                        "shader translated"
                    ),
                    Err(e) => {
                        if std::env::var_os("VICTORY_SHADER_SAVE").is_none() {
                            let dir = std::env::var_os("LOCALAPPDATA")
                                .map(std::path::PathBuf::from)
                                .map(|p| p.join("victory").join("shader-refused"))
                                .unwrap_or_else(|| std::path::PathBuf::from(".temp/shader-refused"));
                            let _ = std::fs::create_dir_all(&dir);
                            let stem = format!("{}.{}", self.hash, self.stage);
                            let _ = std::fs::write(dir.join(format!("{stem}.cdxil")), &self.container);
                        }
                        tracing::warn!(
                            target: "victory_gpu::faults",
                            stage = self.stage,
                            hash = %self.hash,
                            error = %e,
                            "shader does not translate; its pipelines' draws are dropped"
                        );
                    }
                }
                done.ok()
            })
            .as_ref()
    }
}

#[cfg(windows)]
impl Shader {
    /// The console programs of the container; `None` if they are not known.
    pub(crate) fn programs(&self) -> Option<Vec<victory_shader::NativeProgram>> {
        use victory_shader::{Container, FourCC};
        let c = Container::parse(&self.container).ok()?;
        let part = c.part(FourCC::DXIL).or(c.part(FourCC::ACCC))?;
        victory_shader::native_programs(part.data).ok()
    }
}

#[cfg(windows)]
fn translate(container: &[u8]) -> Result<Translated, String> {
    use victory_shader::{Container, FourCC, HwStage};
    // The translation depends on it (a view index past a capped heap).
    crate::descriptor::host::probe_view_limit();
    let c = Container::parse(container).map_err(|e| e.to_string())?;
    let programs = match c.part(FourCC::DXIL).or(c.part(FourCC::ACCC)) {
        Some(part) => victory_shader::native_programs(part.data).map_err(|e| e.to_string())?,
        None => Vec::new(),
    };
    let host = crate::shader_cache::host_shader(container)?;
    let stores = programs.is_empty() || programs.iter().any(stores);
    let threads = programs.iter().find_map(|p| match &p.io {
        victory_shader::native::StageIo::Cs(cs) if cs.threads.iter().all(|&n| n > 0) => Some(cs.threads),
        _ => None,
    });
    let stores_by_address = programs.is_empty() || programs.iter().any(stores_by_address);
    let used = programs
        .into_iter()
        .find(|p| {
            matches!(
                p.stage,
                HwStage::Vs | HwStage::Ps | HwStage::Ms | HwStage::Cs
            )
        })
        .map(|p| p.used)
        .unwrap_or_default();
    let tables = crate::draw::TablePlan::new(&used, &host.root_indexed_views);
    Ok(Translated {
        host,
        threads,
        used,
        tables,
        stores,
        stores_by_address,
        picks: Default::default(),
    })
}

/// The compute pipelines of the console's ray-tracing structure builder
/// (`XboxBvhBuilder.dll`; its programs are the ones with a spilled
/// user-data table) run **all or none**. Its stages feed each other
/// through memory: a stage that runs on what a dropped stage never wrote
/// computes its store offsets from garbage. The structures lie in plain
/// title memory, between the title's own objects, and a root view has no
/// size, so those stores land on the neighbours (run 98, with 14 of 35
/// stages translated: the title died within a second of the first builder
/// submission, on pointers that had become bounding-box bit patterns).
///
/// So a builder dispatch runs only while every builder pipeline the title
/// has created has a host pipeline; the first builder dispatch makes them
/// all on the spot instead of over the next frames (a stage "still being
/// made" would be a dropped stage). While one cannot be made the builder
/// is off; it is looked at again when the title creates another. A stage
/// that could not be bound stops the stages after it for the rest of that
/// frame and the next ([`builder_rests`]); it turned the builder off for the
/// rest of the run at first.
///
/// Opt-in via `VICTORY_BVH_BUILDER=1` only (`-RayTracing` / F1). Off by
/// default: enabling has hard-hung hosts while the dynamic AS size race is
/// open (`docs/fork-ray-tracing.md`). Nothing useful reads the structures
/// before the programs that walk them translate.
#[cfg(windows)]
struct Builder {
    pipelines: Vec<Arc<make::Pending>>,
    /// Every one of `pipelines` has a host pipeline.
    whole: bool,
    /// One could not be made, of so many (0: none).
    off: usize,
    /// No stage runs before this frame.
    rests: u64,
}

#[cfg(windows)]
static BUILDER: Mutex<Builder> = Mutex::new(Builder {
    pipelines: Vec::new(),
    whole: false,
    off: 0,
    rests: 0,
});

/// Whether `shaders` are a pipeline of the structure builder.
#[cfg(windows)]
fn of_builder(shaders: &[Arc<Shader>]) -> bool {
    use victory_shader::{Container, FourCC};
    let [shader] = shaders else { return false };
    if shader.stage != "compute" {
        return false;
    }
    let Ok(c) = Container::parse(&shader.container) else {
        return false;
    };
    c.part(FourCC::DXIL)
        .and_then(|part| victory_shader::native_programs(part.data).ok())
        .is_some_and(|programs| programs.iter().any(victory_shader::spill::is_spilled))
}

/// `VICTORY_BVH_QUARANTINE=1`: what the structure builder's stages store
/// stays in the host's copies and is not copied back into title memory. A
/// check for a first run of the whole builder: a stage that stores where
/// it should not can then not reach the title's own objects (run 98), and
/// the programs that walk the structures read the host's copies anyway.
/// shortcut: not a way to run: the title also reads results back (sizes,
/// counters) and gets none, and a copy's pages are overwritten from title
/// memory when the title writes them.
#[cfg(windows)]
pub(crate) fn builder_quarantined(this: This) -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    is_builder(this) && *ON.get_or_init(|| std::env::var_os("VICTORY_BVH_QUARANTINE").is_some_and(|v| v == "1"))
}

/// Whether the title's pipeline `this` is one of the structure builder's.
#[cfg(windows)]
pub(crate) fn is_builder(this: This) -> bool {
    !this.is_null() && pipeline(this).builder
}

/// A stage of the builder was dropped after all: none runs for the rest of
/// this frame and the next (what it fed is not there).
#[cfg(windows)]
pub(crate) fn builder_rests(why: &'static str) {
    let mut b = BUILDER.lock().unwrap_or_else(|e| e.into_inner());
    b.rests = crate::frame::current() + 2;
    static SAID: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    if SAID.fetch_add(1, std::sync::atomic::Ordering::Relaxed) < 20 {
        tracing::warn!(why, "the ray-tracing structure builder rests for this frame and the next: its stages run all or none");
    }
}

/// Whether `VICTORY_BVH_BUILDER=1` asked for the structure builder (read once).
#[cfg(windows)]
pub(crate) fn builder_allowed() -> bool {
    static ALLOWED: OnceLock<bool> = OnceLock::new();
    *ALLOWED.get_or_init(|| {
        let on = std::env::var_os("VICTORY_BVH_BUILDER").is_some_and(|v| v == "1");
        if on {
            tracing::info!(
                "VICTORY_BVH_BUILDER=1: the title's ray-tracing structure builder is allowed (stages run all or none once every builder program has a host pipeline)"
            );
        }
        on
    })
}

/// `VICTORY_BVH_STATIC_ONLY=1`: hybrid mode in which the dynamic structure
/// builder is allowed to run during the opening (so the static world's packed
/// BVH structures can be rehydrated in-place by the builder's decompression
/// stages) and is then suppressed once
/// [`static_only_frames`] frames have elapsed.
///
/// After suppression the traversal programs (`CS_RaytracingResolve` etc.)
/// continue to find hits in the static world BVH; dynamic structures have
/// no acceleration structure and their rays miss. The `VICTORY_AMBIENT`
/// fallback is not injected in this mode — traversal results are used as
/// they are.
///
/// Requires `VICTORY_BVH_BUILDER=1`. Tune the window with
/// `VICTORY_BVH_STATIC_ONLY_FRAMES=<n>` (default 600, roughly 10 s at 60 fps;
/// must cover the opening's dehydration work).
#[cfg(windows)]
pub(crate) fn static_only_requested() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let on = std::env::var_os("VICTORY_BVH_STATIC_ONLY").is_some_and(|v| v == "1");
        if on {
            tracing::info!(
                frames = static_only_frames(),
                "VICTORY_BVH_STATIC_ONLY=1: builder runs for the opening, then static world BVH only"
            );
        }
        on
    })
}

/// The frame at which [`static_only_requested`] suppresses the builder
/// (`VICTORY_BVH_STATIC_ONLY_FRAMES`, default 600).
#[cfg(windows)]
fn static_only_frames() -> u64 {
    static N: OnceLock<u64> = OnceLock::new();
    *N.get_or_init(|| {
        std::env::var("VICTORY_BVH_STATIC_ONLY_FRAMES")
            .ok()
            .and_then(|v| v.trim().parse().ok())
            .unwrap_or(600)
    })
}

/// Whether static-only mode is both requested and past its opening window:
/// the dynamic builder is suppressed and the ambient stand-in should stay off.
#[cfg(windows)]
pub(crate) fn static_only_active() -> bool {
    static_only_requested() && crate::frame::current() >= static_only_frames()
}

/// At a dispatch of a builder pipeline: whether the builder runs (see
/// [`Builder`]).
#[cfg(windows)]
pub(crate) fn builder_runs() -> bool {
    if !builder_allowed() {
        return false;
    }
    // Static-only mode: allow builder during the opening rehydration window,
    // then suppress it so the static world BVH remains in place without
    // per-frame dynamic rebuild pressure.
    if static_only_active() {
        static SAID: std::sync::atomic::AtomicBool =
            std::sync::atomic::AtomicBool::new(false);
        if !SAID.swap(true, std::sync::atomic::Ordering::Relaxed) {
            tracing::info!(
                frame = crate::frame::current(),
                "VICTORY_BVH_STATIC_ONLY=1: opening window elapsed; \
                 dynamic builder suppressed — static world BVH in place, \
                 dynamic structures will miss"
            );
        }
        return false;
    }
    let mut b = BUILDER.lock().unwrap_or_else(|e| e.into_inner());
    // Empty set: no builder PSO created yet (ambient stand-in stays on).
    if b.pipelines.is_empty() {
        return false;
    }
    // Bind failure parks stages for this frame and the next (`builder_rests`).
    if crate::frame::current() < b.rests {
        return false;
    }
    if b.whole {
        return true;
    }
    let mut missing = Vec::new();
    for p in &b.pipelines {
        if !make::now(p) {
            make::want(p);
            missing.push(make::hashes(p));
        }
    }
    if !missing.is_empty() {
        static SAID: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        if SAID.fetch_add(1, std::sync::atomic::Ordering::Relaxed) < 8 {
            tracing::info!(
                missing = missing.len(),
                of = b.pipelines.len(),
                which = ?missing,
                "the ray-tracing structure builder waits: host pipelines still compiling (all-or-none)"
            );
        }
        return false;
    }
    b.off = 0;
    tracing::info!(
        pipelines = b.pipelines.len(),
        "the ray-tracing structure builder runs: all of its programs have host pipelines"
    );
    b.whole = true;
    true
}

/// Whether a console program can store to buffer memory: it has a buffer,
/// typed-buffer, scalar-memory, flat or global store or atomic, or code
/// that is not all known (an instruction of those kinds outside our table,
/// an indirect jump, code that does not decode). Stores to textures
/// (image instructions) and to the program's own scratch memory do not
/// count: neither reaches a buffer's host copy. After upstream #413,
/// which leaves scalar-memory stores out and counts image stores.
#[cfg(windows)]
fn stores(program: &victory_shader::NativeProgram) -> bool {
    use victory_shader::gfx10::{Encoding, decode};
    let Ok(code) = decode(&program.code) else {
        return true;
    };
    code.iter().any(|i| {
        let name = i.name();
        match i.encoding {
            Encoding::Mubuf
            | Encoding::Mtbuf
            | Encoding::Smem
            | Encoding::Flat
            | Encoding::Global => name.is_none_or(|n| {
                (n.contains("store") || n.contains("atomic")) && !n.contains("scratch")
            }),
            Encoding::Sop1 => name.is_none_or(|n| matches!(n, "s_setpc_b64" | "s_swappc_b64")),
            _ => false,
        }
    })
}

/// Whether a console program can store to memory through raw addresses
/// (`crate::memory`): a flat or global store or atomic, or code that does
/// not decode. The programs that only walk ray-tracing structures do not,
/// whatever they store through views.
#[cfg(windows)]
fn stores_by_address(program: &victory_shader::NativeProgram) -> bool {
    use victory_shader::gfx10::{Encoding, decode};
    let Ok(code) = decode(&program.code) else {
        return true;
    };
    code.iter().any(|i| {
        matches!(i.encoding, Encoding::Flat | Encoding::Global)
            && i.name()
                .is_none_or(|n| (n.contains("store") || n.contains("atomic")) && !n.contains("scratch"))
    })
}

#[repr(C)]
struct Pipeline {
    object: Object,
    packet: [u32; 8],
    /// Each used stage's container.
    shaders: Vec<Arc<Shader>>,
    /// Whether a list has bound it yet (its shaders are logged then).
    bound: std::sync::atomic::AtomicBool,
    /// What its host pipeline is made from, and the host pipeline once made
    /// (by a worker: the title may release the pipeline meanwhile).
    #[cfg(windows)]
    host: Arc<make::Pending>,
    /// One of the ray-tracing structure builder's ([`Builder`]).
    #[cfg(windows)]
    builder: bool,
}
const _: () = assert!(offset_of!(Pipeline, packet) == 0x10);

/// Stage names, in description order.
const GRAPHICS_STAGES: [&str; 5] = ["vertex", "pixel", "domain", "hull", "geometry"];

fn pipeline<'a>(this: This) -> &'a Pipeline {
    // SAFETY: the title passes one of our pipelines.
    unsafe { &*this.cast::<Pipeline>() }
}

/// After `Load*` or deserialize: start host compile without waiting for first draw.
#[cfg(windows)]
pub(crate) fn promote_host_compile(out: *mut This) {
    if out.is_null() {
        return;
    }
    let p = unsafe { *out };
    if !p.is_null() {
        make::want(&pipeline(p).host);
    }
}

/// List method: logs each pipeline's shaders the first time a list binds
/// it, so a run lists the shaders its frames need first.
pub(crate) fn bound(this: This) {
    if this.is_null() {
        return;
    }
    let p = pipeline(this);
    if p.bound.swap(true, std::sync::atomic::Ordering::Relaxed) {
        return;
    }
    let frame = crate::frame::current();
    for shader in &p.shaders {
        tracing::info!(pipeline = ?this, frame, stage = shader.stage, size = shader.container.len(), hash = %shader.hash, "first bind");
    }
}

/// The host pipeline of a title pipeline; `None` if one of its shaders does
/// not translate, the host refuses it, or it is still being made (its first
/// use starts that, see [`make`]).
#[cfg(windows)]
pub(crate) fn host_pipeline<'a>(this: This) -> Option<&'a host::HostPipeline> {
    if this.is_null() {
        return None;
    }
    make::ready(&pipeline(this).host)
}

/// Host pipelines queued and not made yet.
#[cfg(windows)]
pub(crate) fn making() -> u64 {
    make::waiting()
}

/// Draws and dispatches asked of pipelines left out on purpose since the last
/// call (builder off, meshlet collect leave-out, etc.).
#[cfg(windows)]
pub(crate) fn take_left_out() -> u64 {
    make::take_left_out()
}

/// Whether `this` is `CS_CollectTriangles_Meshlets` left out on a 32-lane host.
#[cfg(windows)]
pub(crate) fn is_meshlet_collect_left_out(this: This) -> bool {
    !this.is_null() && make::is_meshlet_collect_left_out(&pipeline(this).host)
}

/// Whether `this` was left out on purpose at pipeline creation.
#[cfg(windows)]
pub(crate) fn is_left_out(this: This) -> bool {
    !this.is_null() && make::is_left_out(&pipeline(this).host)
}

/// Whether `this` is still being made (queued / compiling; no refuse yet).
#[cfg(windows)]
pub(crate) fn is_still_making(this: This) -> bool {
    !this.is_null() && make::is_still_making(&pipeline(this).host)
}

/// Counts one intentional leave-out ask (builder off, etc.).
#[cfg(windows)]
pub(crate) fn count_left_out() {
    make::count_left_out();
}

/// Draws and dispatches dropped since the last [`take_drops`], by reason.
#[cfg(windows)]
static DROPS: Mutex<Option<HashMap<String, u64>>> = Mutex::new(None);

/// Shader hashes as printed in the pipeline diagnostics.
#[cfg(all(windows, feature = "diagnostics"))]
fn parse_skip_hashes(value: &str) -> Vec<String> {
    value
        .split(',')
        .map(str::trim)
        .filter(|hash| !hash.is_empty())
        .filter_map(|hash| {
            if hash.len() == 16 && hash.bytes().all(|byte| byte.is_ascii_hexdigit()) {
                Some(hash.to_ascii_lowercase())
            } else {
                tracing::warn!(
                    hash,
                    "VICTORY_SKIP_PIPELINES expects 16-digit shader hashes"
                );
                None
            }
        })
        .collect()
}

#[cfg(all(windows, feature = "diagnostics"))]
fn skipped_shader(p: &Pipeline) -> Option<&str> {
    static HASHES: OnceLock<Vec<String>> = OnceLock::new();
    let hashes = HASHES.get_or_init(|| {
        let value = std::env::var("VICTORY_SKIP_PIPELINES").unwrap_or_default();
        parse_skip_hashes(&value)
    });
    if hashes.is_empty() {
        return None;
    }
    p.shaders
        .iter()
        .find(|shader| hashes.contains(&shader.hash))
        .map(|shader| shader.hash.as_str())
}

#[cfg(all(windows, feature = "diagnostics"))]
pub(crate) fn is_skipped(this: This) -> bool {
    !this.is_null() && skipped_shader(pipeline(this)).is_some()
}

/// Counts a draw or dispatch of `this` intentionally skipped or dropped
/// for want of a host pipeline.
#[cfg(windows)]
pub(crate) fn note_drop(this: This) {
    let why = if this.is_null() {
        Some("no pipeline set".to_owned())
    } else {
        let p = pipeline(this);
        #[cfg(feature = "diagnostics")]
        let skipped = skipped_shader(p).map(|hash| format!("skipped shader {hash}"));
        #[cfg(not(feature = "diagnostics"))]
        let skipped = None;
        skipped.or_else(|| make::missing(&p.host))
    };
    if let Some(why) = why {
        note_why(why);
    } else {
        // Host pipeline exists but the draw still failed further down
        // (bind / tables): callers should prefer [`note_why`].
        note_why("host pipeline ok; drop reason not tagged".to_owned());
    }
}

/// Counts a draw or dispatch dropped for `why`.
#[cfg(windows)]
pub(crate) fn note_why(why: String) {
    #[cfg(feature = "diagnostics")]
    crate::capture::op(0, || format!("DROPPED {why}"));
    let mut drops = DROPS.lock().unwrap_or_else(|e| e.into_inner());
    *drops.get_or_insert_with(HashMap::new).entry(why).or_default() += 1;
}

/// The drops counted since the last call, most first.
#[cfg(windows)]
pub(crate) fn take_drops() -> Vec<(String, u64)> {
    let drops = DROPS.lock().unwrap_or_else(|e| e.into_inner()).take();
    let mut drops: Vec<(String, u64)> = drops.into_iter().flatten().collect();
    // Frame reports only show the first 40 reasons. Keep ties ordered so
    // a HashMap iteration order change cannot change which reasons appear.
    drops.sort_unstable_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    drops
}

/// The stage's container, if it has one.
fn copy(stage: &'static str, code: &Bytecode) -> Option<Arc<Shader>> {
    if code.code.is_null() || code.size == 0 {
        return None;
    }
    // SAFETY: the title passes `size` bytes of shader code.
    Some(shader(stage, unsafe {
        std::slice::from_raw_parts(code.code, code.size)
    }))
}

fn hand_out(
    shaders: Vec<Arc<Shader>>,
    #[cfg(windows)] graphics: Option<Box<host::GraphicsState>>,
    iid: *const Iid,
    out: *mut This,
) -> HRESULT {
    tracing::trace!(?shaders, "pipeline state");
    #[cfg(windows)]
    let host = Arc::new(make::Pending::new(shaders.clone(), graphics));
    #[cfg(windows)]
    known::note(host.key(), &shaders, host.graphics.as_deref());
    #[cfg(windows)]
    make::early(&host);
    #[cfg(windows)]
    let builder = of_builder(&shaders);
    #[cfg(windows)]
    if builder {
        // Another stage: the group is looked at again at its next dispatch.
        // Clear a prior permanent-off latch so a later-created stage can
        // reopen the all-or-none gate (title creates ~53 builder PSOs over time).
        let allowed = builder_allowed();
        {
            let mut b = BUILDER.lock().unwrap_or_else(|e| e.into_inner());
            b.pipelines.push(host.clone());
            b.whole = false;
            b.off = 0;
        }
        // With the builder allowed, compile each stage as soon as the title
        // creates it so the first builder dispatch does not stall on all 50+.
        if allowed {
            make::want(&host);
        }
    }
    let pipeline = Box::new(Pipeline {
        object: Object::new(&FUNCTIONS),
        packet: {
            let mut pkt = [0u32; 8];
            // Fill the inline descriptor the title reads at object+0x10:
            // bit 0 = IsWave32, bit 1 = HW GS present, bit 2 = HW HS present,
            // bit 3 = Mesh stage present. Derived from each shader's native programs.
            #[cfg(windows)]
            {
                use victory_shader::HwStage;
                let mut flags = 0u32;
                for shader in &shaders {
                    if let Some(programs) = shader.programs() {
                        for p in &programs {
                            if !p.wave64 {
                                flags |= 1; // IsWave32
                            }
                            match p.stage {
                                HwStage::Gs => flags |= 1 << 1,
                                HwStage::Hs => flags |= 1 << 2,
                                HwStage::Ms => flags |= 1 << 3,
                                _ => {}
                            }
                        }
                    }
                }
                pkt[0] = flags;
            }
            pkt
        },
        #[cfg(windows)]
        host,
        #[cfg(windows)]
        builder,
        shaders,
        bound: std::sync::atomic::AtomicBool::new(false),
    });
    object::hand_out(PIPELINE, pipeline, iid, &PIPELINE_IIDS, out)
}

/// Device method.
pub(crate) extern "system" fn create_graphics(
    _: This,
    desc: *const GraphicsHead,
    iid: *const Iid,
    out: *mut This,
) -> HRESULT {
    // SAFETY: the title passes a description (null is tolerated).
    let Some(desc) = (unsafe { desc.as_ref() }) else {
        return E_INVALIDARG;
    };
    let stages = GRAPHICS_STAGES.iter().zip(&desc.stages);
    let shaders = stages.filter_map(|(s, c)| copy(s, c)).collect();
    hand_out(
        shaders,
        #[cfg(windows)]
        None,
        iid,
        out,
    )
}

/// Device method.
pub(crate) extern "system" fn create_compute(
    _: This,
    desc: *const ComputeHead,
    iid: *const Iid,
    out: *mut This,
) -> HRESULT {
    // SAFETY: the title passes a description (null is tolerated).
    let Some(desc) = (unsafe { desc.as_ref() }) else {
        return E_INVALIDARG;
    };
    hand_out(
        copy("compute", &desc.stage).into_iter().collect(),
        #[cfg(windows)]
        None,
        iid,
        out,
    )
}

/// Device method 0x1f0: the plain compute description plus console
/// extensions `(desc, extension count, extensions, iid, out)`.
/// shortcut: the extensions (console shader settings) are ignored, as is
/// the rest of the description.
pub(crate) extern "system" fn create_compute_x(
    this: This,
    desc: *const ComputeHead,
    _extensions: u32,
    _extended: *const u8,
    iid: *const Iid,
    out: *mut This,
) -> HRESULT {
    create_compute(this, desc, iid, out)
}

/// Device method 0x1e0 (`CreateGraphicsPipelineStateX`): base graphics
/// description plus Xbox extended descs. Extensions are console-only.
pub(crate) extern "system" fn create_graphics_x(
    this: This,
    desc: *const GraphicsHead,
    _extensions: u32,
    _extended: *const u8,
    iid: *const Iid,
    out: *mut This,
) -> HRESULT {
    create_graphics(this, desc, iid, out)
}

/// `D3D12XBOX_DERIVED_GRAPHICS_STATE_DESC` array stride (Type + BlendDesc union).
const DERIVED_GRAPHICS_STRIDE: usize = 332;

/// Device method 0x1b8 (`CreateDerivedGraphicsPipelineStateX`): clone the
/// source PSO's shaders and patch blend / rasterizer / depth / sample mask.
pub(crate) extern "system" fn create_derived_graphics(
    _: This,
    src: This,
    num: u32,
    descs: *const u8,
    iid: *const Iid,
    out: *mut This,
) -> HRESULT {
    if src.is_null() || (num > 0 && descs.is_null()) {
        return E_INVALIDARG;
    }
    let src = pipeline(src);
    let shaders = src.shaders.clone();
    // `CreateGraphics*` stores no `GraphicsState` (None): inventing
    // `Default` here forced an empty input layout onto vertex PSOs and
    // exploded character heads/faces while mesh/environment draws looked fine.
    // Only patch when the source already carried host graphics (stream path).
    #[cfg(windows)]
    let graphics = match src.host.graphics.as_deref().cloned() {
        Some(mut g) => {
            for i in 0..num as usize {
                // SAFETY: `num` title descs of DERIVED_GRAPHICS_STRIDE each.
                let at = unsafe { descs.add(i * DERIVED_GRAPHICS_STRIDE) };
                // SAFETY: Type is the first DWORD; union payload at +4.
                let kind = unsafe { at.cast::<u32>().read_unaligned() };
                unsafe { g.apply_derived(kind, at.add(4)) };
            }
            Some(Box::new(g))
        }
        None => None,
    };
    hand_out(
        shaders,
        #[cfg(windows)]
        graphics,
        iid,
        out,
    )
}

/// Device method 0x1f8 (`CreateDerivedComputePipelineStateX`): clone the
/// source compute PSO; Xbox shader-limit patches are ignored on the host.
pub(crate) extern "system" fn create_derived_compute(
    _: This,
    src: This,
    _num: u32,
    _descs: *const u8,
    iid: *const Iid,
    out: *mut This,
) -> HRESULT {
    if src.is_null() {
        return E_INVALIDARG;
    }
    hand_out(
        pipeline(src).shaders.clone(),
        #[cfg(windows)]
        None,
        iid,
        out,
    )
}

/// List method `PrefetchPipelineStateX`: promote host compile for `pipeline`.
pub(crate) fn prefetch(this: This) {
    #[cfg(windows)]
    if !this.is_null() {
        make::prefetch(&pipeline(this).host);
    }
}

/// A pipeline described as a stream: its size and the subobjects, each a
/// type then its data, padded to 8 bytes.
#[repr(C)]
pub(crate) struct StreamDesc {
    size: usize,
    stream: *const u8,
}

/// A subobject type's size (type included), and the stage it is if it is a
/// shader. Scarlett `d3d12_xs.h`: AS=23, MS=24, Xbox options 25–29, then
/// DEPTH_STENCIL2/RASTERIZER1/RASTERIZER2 at 100–102 (PC keeps AS/MS at 24/25).
fn subobject(kind: u32) -> Option<(usize, Option<&'static str>)> {
    let stage = |name| Some((24, Some(name)));
    match kind {
        1 => stage("vertex"),
        2 => stage("pixel"),
        3 => stage("domain"),
        4 => stage("hull"),
        5 => stage("geometry"),
        6 => stage("compute"),
        23 => stage("amplification"),
        24 => stage("mesh"),
        0 => Some((16, None)),
        12 | 19 => Some((24, None)),
        7 | 15 => Some((40, None)),
        8 => Some((336, None)),
        10 => Some((48, None)),
        11 => Some((56, None)),
        17 => Some((16, None)),
        21 => Some((64, None)),
        22 => Some((32, None)),
        // D3D12XBOX_* stream chunks (alignas(void*) over the option structs).
        25 => Some((40, None)), // PIXEL_SHADER_OPTIONS
        26 => Some((32, None)), // DEPTH_STENCIL_OPTIONS
        27 => Some((64, None)), // GRAPHICS_SHADER_LIMITS
        28 => Some((16, None)), // TESSELLATION_PARAMETERS
        29 => Some((32, None)), // COMPUTE_SHADER_LIMITS
        100 => Some((64, None)), // DEPTH_STENCIL2
        101 | 102 => Some((48, None)), // RASTERIZER1 / RASTERIZER2
        9 | 13 | 14 | 16 | 18 | 20 => Some((8, None)),
        _ => None,
    }
}

/// Reads one guest qword; false if the address is not readable.
fn read_guest_u64(at: usize) -> Option<u64> {
    let mut bytes = [0u8; 8];
    (at != 0 && crate::host::read_into(at as *const u8, &mut bytes)).then(|| u64::from_le_bytes(bytes))
}

/// The stream half of a pipeline description: the title keeps it on an inner
/// object (vtable at +0, stream byte count at +0x10, stream at +0x18). Both
/// device slots 0x1c8 and 0x218 pass that wrapper (title+0x2477578 and
/// title+0x24800d5).
fn wrapped_stream(desc: *const u8) -> Option<StreamDesc> {
    let head = read_guest_u64(desc.addr())?;
    let size = read_guest_u64(head as usize + 0x10)?;
    let stream = read_guest_u64(head as usize + 0x18)?;
    let size = usize::try_from(size).ok()?;
    if size == 0 || size > 1 << 22 || stream == 0 {
        return None;
    }
    let mut kind = [0u8; 4];
    if !crate::host::read_into(stream as *const u8, &mut kind) {
        return None;
    }
    subobject(u32::from_le_bytes(kind))?;
    Some(StreamDesc {
        size,
        stream: stream as *const u8,
    })
}

/// Device methods 0x1c8 / 0x218 (`Deserialize*PipelineStateX` in
/// `d3d12_xs.h`): GTA packs a stream behind the wrapper layout above.
/// On failure, returns `E_NOTIMPL` so the title goes without the pipeline.
/// Console blobs skip driver compile (`graphics-pso-overview`); the host
/// still translates, so promote compile at load like a prefetch hit.
pub(crate) extern "system" fn create_wrapped_stream(
    _: This,
    desc: *const u8,
    iid: *const Iid,
    out: *mut This,
) -> HRESULT {
    let Some(stream_desc) = wrapped_stream(desc) else {
        return E_NOTIMPL;
    };
    let hr = create_stream(std::ptr::null(), &stream_desc, iid, out);
    #[cfg(windows)]
    if hr == S_OK {
        promote_host_compile(out);
    }
    hr
}

/// Device method: a pipeline from a stream; the shaders are kept, and the
/// graphics state for the host pipeline.
pub(crate) extern "system" fn create_stream(
    _: This,
    desc: *const StreamDesc,
    iid: *const Iid,
    out: *mut This,
) -> HRESULT {
    // SAFETY: the title passes a description (null is tolerated).
    let Some(desc) = (unsafe { desc.as_ref() }) else {
        return E_INVALIDARG;
    };
    if desc.stream.is_null() {
        return E_INVALIDARG;
    }
    let mut shaders = Vec::new();
    #[cfg(windows)]
    let mut graphics = host::GraphicsState::default();
    let mut at = 0;
    while at + 8 <= desc.size {
        // SAFETY: inside the stream the title passes.
        let kind = unsafe { desc.stream.add(at).cast::<u32>().read_unaligned() };
        let Some((size, stage)) = subobject(kind) else {
            tracing::warn!(
                kind,
                at,
                "pipeline subobject of unknown size; the rest is ignored"
            );
            break;
        };
        if let Some(stage) = stage {
            // SAFETY: a shader subobject has its bytecode at +8.
            let code = unsafe { &*desc.stream.add(at + 8).cast::<Bytecode>() };
            shaders.extend(copy(stage, code));
        }
        #[cfg(windows)]
        // SAFETY: a whole subobject of this kind lies at `at`.
        unsafe {
            graphics.read(kind, desc.stream.add(at))
        };
        at += size;
    }
    hand_out(
        shaders,
        #[cfg(windows)]
        Some(Box::new(graphics)),
        iid,
        out,
    )
}

extern "system" fn query(this: This, iid: *const Iid, out: *mut This) -> HRESULT {
    let found = object::is(iid, &PIPELINE_IIDS).then_some(this);
    object::answer(PIPELINE, iid, found, out)
}
extern "system" fn release(this: This) -> u32 {
    object::release_boxed::<Pipeline>(this)
}

/// IUnknown 3, object 4, device child 1, pipeline 3.
static FUNCTIONS: Table<24> = {
    let mut f = object::d3d12_object(object::missing_table::<PIPELINE, 24>());
    f[0] = query as *const ();
    f[2] = release as *const ();
    f[7] = object::parent_device as *const (); // 0x38
    Table(f)
};

#[cfg(windows)]
pub(crate) mod host;
#[cfg(windows)]
pub mod known;
#[cfg(windows)]
pub(crate) mod guest_library;
#[cfg(windows)]
mod library;
#[cfg(windows)]
mod make;

/// Lets the pipeline library's mapped file go from memory when no pipeline
/// has loaded for a while (`library::trim`); called by the host's sweep.
#[cfg(windows)]
pub(crate) fn trim_library() {
    library::trim();
}

/// The pipeline library's part of the report when the host device is
/// removed (`library::removal_note`).
#[cfg(windows)]
pub(crate) fn library_removal_note() -> String {
    library::removal_note()
}

/// Keeps compiled host pipelines, and the list of title pipelines to start
/// early, in `dir` (a folder of the cache) across runs.
#[cfg(windows)]
pub fn use_pipeline_cache(dir: std::path::PathBuf) {
    library::use_pipeline_cache(dir);
}

/// Saves the pipeline cache now if anything was added (at the end of a run).
#[cfg(windows)]
pub fn save_pipeline_cache() {
    library::save(true);
}

#[cfg(test)]
mod tests {
    #[cfg(all(windows, feature = "diagnostics"))]
    #[test]
    fn skip_hashes_accepts_full_hashes_only() {
        assert!(super::parse_skip_hashes(" , ").is_empty());
        assert_eq!(
            super::parse_skip_hashes(" 0123456789ABCDEF, 0123456789abcde, xyz, 0011223344556677,"),
            ["0123456789abcdef", "0011223344556677"]
        );
    }

    use super::*;
    use crate::object::{S_OK, slot};

    fn shaders(p: This) -> Vec<(&'static str, Vec<u8>)> {
        pipeline(p)
            .shaders
            .iter()
            .map(|s| (s.stage, s.container.clone()))
            .collect()
    }

    #[test]
    fn pipelines_keep_their_shaders() {
        let (vs, ps) = ([1u8, 2, 3], [4u8; 5]);
        let none = || Bytecode {
            code: std::ptr::null(),
            size: 0,
        };
        let desc = GraphicsHead {
            root: std::ptr::null(),
            stages: [
                Bytecode {
                    code: vs.as_ptr(),
                    size: vs.len(),
                },
                Bytecode {
                    code: ps.as_ptr(),
                    size: ps.len(),
                },
                none(),
                none(),
                none(),
            ],
        };
        let mut p = std::ptr::null();
        assert_eq!(
            create_graphics(std::ptr::null(), &desc, &PIPELINE_IIDS[0], &mut p),
            S_OK
        );
        assert_eq!(
            shaders(p),
            [("vertex", vs.to_vec()), ("pixel", ps.to_vec())]
        );
        // A second pipeline with the same pixel shader shares its container.
        let mut q = std::ptr::null();
        create_graphics(std::ptr::null(), &desc, &PIPELINE_IIDS[0], &mut q);
        assert!(Arc::ptr_eq(
            &pipeline(p).shaders[1],
            &pipeline(q).shaders[1]
        ));
        assert_eq!(slot::<extern "system" fn(This) -> u32>(p, 0x10)(p), 0);
    }

    /// The stream layout the title builds (title+0x86f090): root
    /// signature, five shader slots (the first a mesh shader), blend, sample
    /// mask, rasterizer, depth-stencil 1, sample description, input layout,
    /// topology, render target and depth formats: 0x2b0 bytes.
    #[test]
    fn scarlett_xbox_subobjects_are_sized() {
        assert_eq!(subobject(23).unwrap().1, Some("amplification"));
        assert_eq!(subobject(24).unwrap().1, Some("mesh"));
        assert_eq!(subobject(25).map(|(n, _)| n), Some(40));
        assert_eq!(subobject(26).map(|(n, _)| n), Some(32));
        assert_eq!(subobject(27).map(|(n, _)| n), Some(64));
        assert_eq!(subobject(28).map(|(n, _)| n), Some(16));
        assert_eq!(subobject(29).map(|(n, _)| n), Some(32));
        assert_eq!(subobject(100).map(|(n, _)| n), Some(64));
        assert_eq!(subobject(101).map(|(n, _)| n), Some(48));
        assert_eq!(subobject(102).map(|(n, _)| n), Some(48));
    }

    #[test]
    fn derived_graphics_keeps_source_shaders() {
        let (vs, ps) = ([1u8, 2, 3], [4u8; 5]);
        let none = || Bytecode {
            code: std::ptr::null(),
            size: 0,
        };
        let desc = GraphicsHead {
            root: std::ptr::null(),
            stages: [
                Bytecode {
                    code: vs.as_ptr(),
                    size: vs.len(),
                },
                Bytecode {
                    code: ps.as_ptr(),
                    size: ps.len(),
                },
                none(),
                none(),
                none(),
            ],
        };
        let mut src = std::ptr::null();
        assert_eq!(
            create_graphics(std::ptr::null(), &desc, &PIPELINE_IIDS[0], &mut src),
            S_OK
        );
        // SAMPLE_MASK patch only (type 3, value 0x0f).
        let mut patch = vec![0u8; DERIVED_GRAPHICS_STRIDE];
        patch[..4].copy_from_slice(&3u32.to_le_bytes());
        patch[4..8].copy_from_slice(&0x0fu32.to_le_bytes());
        let mut out = std::ptr::null();
        assert_eq!(
            create_derived_graphics(
                std::ptr::null(),
                src,
                1,
                patch.as_ptr(),
                &PIPELINE_IIDS[0],
                &mut out
            ),
            S_OK
        );
        assert_eq!(
            shaders(out),
            [("vertex", vs.to_vec()), ("pixel", ps.to_vec())]
        );
        assert!(Arc::ptr_eq(
            &pipeline(src).shaders[0],
            &pipeline(out).shaders[0]
        ));
        // create_graphics leaves graphics unset; derived must not invent a
        // Default layout (that broke skinned meshes). Patches apply only when
        // the source already carried host graphics.
        #[cfg(windows)]
        assert!(pipeline(out).host.graphics.is_none());
    }

    #[test]
    fn streams_yield_their_shaders() {
        let (ms, ps) = ([9u8; 7], [4u8; 5]);
        let mut stream = vec![0u8; 0x2b0];
        let mut put = |at: usize, v: u64| stream[at..at + 8].copy_from_slice(&v.to_le_bytes());
        for (at, kind) in [
            (0x10, 24),
            (0x28, 2),
            (0x40, 3),
            (0x58, 4),
            (0x70, 5),
            (0x88, 8),
            (0x1d8, 9),
            (0x1e0, 10),
            (0x210, 21),
            (0x250, 17),
            (0x260, 12),
            (0x278, 14),
            (0x280, 15),
            (0x2a8, 16),
        ] {
            put(at, kind);
        }
        put(0x18, ms.as_ptr() as u64);
        put(0x20, ms.len() as u64);
        put(0x30, ps.as_ptr() as u64);
        put(0x38, ps.len() as u64);
        // Topology type 3 (triangles), one render target of format 28.
        put(0x278, 14 | 3 << 32);
        put(0x280, 15 | 28 << 32);
        put(0x2a0, 1 << 32);
        let desc = StreamDesc {
            size: stream.len(),
            stream: stream.as_ptr(),
        };
        let mut p = std::ptr::null();
        let hr = create_stream(std::ptr::null(), &desc, &PIPELINE_IIDS[0], &mut p);
        assert_eq!(hr, S_OK);
        assert_eq!(shaders(p), [("mesh", ms.to_vec()), ("pixel", ps.to_vec())]);
        #[cfg(windows)]
        {
            let g = pipeline(p).host.graphics.as_deref().unwrap();
            assert_eq!(g.topology.0, 3);
            assert_eq!(
                (g.targets.NumRenderTargets, g.targets.RTFormats[0].0),
                (1, 28)
            );
        }
    }
}
