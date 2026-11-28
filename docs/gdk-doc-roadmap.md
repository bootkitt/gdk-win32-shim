# GDK docs ↔ victory-gpu roadmap (FPS-focused)

Source of truth for Microsoft GDK markdown
(`C:\Users\megao\Desktop\2026.10-GDKX-MarkdownDocsOnly`) against
`crates/victory-gpu`. Goal: make the shim markdown-compatible where that
cuts frame time or fixes coherency (eyes / window panes / prepare wall).

**Coverage (2026-11-28):** `features/graphics` ≈ **97 md — all touched**
(scanned / partial / elsewhere; no blank unscanned rows).
`gc/reference/graphics` ≈ 1229 md — **P4 inventoried** (vtable sample), not
per-method implemented. Headers: `.tmp-gdk-headers/d3d12_xs.h`, `d3d12_x.h`.

**Out of scope here:** warm restart (removed by request). BVH / RT for this
title is **documented and opt-in** — see [P3](#p3--features--partial-title-rt--xdxr)
(not the GDK XDXR Batched2 path).

```mermaid
flowchart LR
  A[P0 Sync/Present] --> B[P1 Memory/Copies]
  B --> C[P2 PSO/Shaders]
  C --> D[P3 Features]
  D --> E[P4 Reference sweep]
```

Status legend: **done** · **partial** · **open** · **unscanned** · **elsewhere**

---

## Repo `docs/` — tam liste × roadmap

| Dosya | Konu | Roadmap ilişkisi | Temas / kalan |
|---|---|---|---|
| `gdk-doc-roadmap.md` | GDK ↔ victory-gpu tarama + FPS sırası | Bu dosya | **aktif** |
| `fork-ray-tracing.md` | Title BVH ≠ XDXR; size race; ambient | P3 | **temas** — size race mitigated; overlap retest **kalan** |
| `findings.md` | RX 7900 prepare wall ölçümü | P1 semptom kaynağı | **yan** — ölçüm güncel; prepare hâlâ #1 |
| `README-foxhound.md` | Launcher / FPS / DLSS / RT opt-in | Ürün notu | **yan** — env foxhound parity |
| `architecture.md` | Crate haritası | Roadmap dışı | **elsewhere** |
| `dlss.md` | Streamline / FrameGen | Roadmap dışı | **elsewhere** |
| `asset-policy.md` | Oyun dosyası yasağı | Roadmap dışı | **elsewhere** |
| `replay.md` | Frame record/replay | Diag | **elsewhere** |

---

## FPS öncelik sırası (iş + kalan)

Ölçüm: P0 sonrası GPU ~9–18 ms; frame wall hâlâ **prepare CPU** (~28–56 ms) + land/COPY BACK + texture backlog.

| # | Hedef | Durum | Bu pass’te | Kalan |
|---|---|---|---|---|
| 1 | Prepare wall (refresh / write-watch / hash) | **partial** | Wired + playtest logs: `JOIN_COPIES`/`JOIN_PARTS` 8 default; light `nothing_new` + `card_send_needed` (frame line: **clean ranges skipped**); `submit_split_line` | **Re-measure** `preparing per frame` ms under load |
| 2 | COPY BACK / land | **partial** | Wired + playtest logs: `LAND_SKIP`/`WIDE_MERGE` default on; `heap_sync_first` + `HEAP_SYNC_FIRST` counts; empty `hand_back` skip | **Re-measure** `landing per frame` + COPY BACK ms; `WC_NO_BACK` foxhound-only |
| 3 | Texture backlog + layouts/DCC | **partial** | Catch-up; same-frame due; VAR placement; slice `mapped_bytes`; DCC/bank gate | Bank `_X` tables; DCC decode; DS tear |
| 4 | XG / XMem / residency docs | **scanned** | Object types + `VICTORY_D3D_XMEM_TYPES`; 96 MiB; `CreatePlacedResourceX1` stub | DMA DCC / component-placed |
| 5 | EB gerçek filter | **partial** (conservative) | Docs scanned; `VICTORY_BARRIER_TEST=groups` diag | Do **not** drain-only until UAV→SRV shapes proven |
| 6 | P2 PSO hitch | **partial** | Deserialize/`Load*` → `promote_host_compile` (`make::want`); `PrefetchPipelineStateX`; guest `CreatePipelineLibrary` (empty token; Xbox blob once-warn); host disk cache unchanged (`library.rs`) | **Re-measure** compile wall / `making` waits at load |
| 7 | BVH size race | **partial** (mitigated) | Poison + `small` GPU writeback + post-list `defer_size_pull`; `ValueWait::holds` fails closed on small buffers when builder on; `VICTORY_BVH_SIZES_WAIT` whole-submission settle | Overlap count unplaytested; WC copies; title read before land |

### Layout / DCC mismatches (skim 2026-11-28)

Source: `features/graphics/scarlett-tex-layouts.md`, `directx/color-and-depth-compression.md`.

1. **partial** — layout 0 + 64 KiB alignment → `SW_64KB_D` (`resource.rs` / `xg.rs`); ordinary textures still default `4KB_S`.
2. **partial** — `VAR_*` (12–15): `Layout::new` uses `VICTORY_VAR_BLOCK_LOG2` (default 19 = 512 KiB Anaconda); detile approximate vs addrlib VAR tails; `VAR_*_X` still `Unsupported`.
3. **partial** — `_T` uses base-mode patterns; `_X` / `VAR_*_X` non-addressable — Mesa `GFX10_SW_*_X_PATINFO` is Navi pipe-count; Scarlett `HwlComputePipeBankXor` / Anaconda vs Lockhart not wired; once refuse via `title_texel_upload_block`.
4. **partial** — `slice_bytes_from` for **mapped** length only; staging tiled `read` must stay `bytes_from` (all array slices) — using `slice_bytes_from` there caused `TooSmall` detile → white present (fixed 2026-11-28). On-demand `held_levels` still single-slice.
5. **partial** — `title_texel_upload_block` refuses DCC/HTile/FMask-likely and MSAA fills (no blind detile); no DCC/HTILE/CMask decode on upload path (residual corruption class on RT paths).

---

## Live symptoms

| Symptom | Gap | Now |
|---|---|---|
| ~12–17 fps, prepare ~28–56 ms | Prepare refresh/hash | Light skip + join_copies; **re-measure** |
| SUBMIT / COPY BACK ~10–20 ms | Land merge | LAND_SKIP + wide merge; **re-measure** |
| textures waiting 10k+ | Streaming | Catch-up + same-frame due; backlog may remain |
| Orange eyes | Zero-hash / DS tear | Mitigated; DCC/XOR still open |
| Muddy textures | HELD_LEVELS | Default **whole** |
| Window panes | Layouts / coherency | Layout mismatches open; EB stay conservative |

---

## P0 · Sync / Present — mostly **done**

| Doc / API | Status | Repo | Notes |
|---|---|---|---|
| `overviews/gpu-synchronization-scarlett.md` + `D3D12XBOX_SYNC_FLAGS` | **done** | `list::sync` | GCR → UAV (faces) |
| `Wait32BitValueX` / `Wait64BitValueX` | **done** | `wait_value*` | |
| `Write*BottomOfPipeX` flush | **done** | `write32`/`write64` | |
| `Write*BottomOfPipe2X` | **done** | vtable 135–136 | |
| `ResourceBarrierX` | **done** | vtable 138 | |
| `PrefetchMemoryX` / `PrefetchPipelineStateX` | **done** | no-op / `pipeline::prefetch` | |
| Queue `Signal` / `Wait` / `Signal2X` | **done** | `queue.rs` | |
| `directx/frame-scheduling-and-presentation.md` | **partial** (scanned 2026-11-28) | `queue::present`, `frame::{set_interval,wait,statistics}` | Maps swap chain → `PresentX` + `SetFrameIntervalX`/`WaitForFrameEventX`; **gaps**: pipeline token on submit (`ExecuteCommandLists2X` wired, token ignored), `ScheduleFrameEventX` no-op, no multi-plane/HDR/VRR, no adaptive phase shift |
| `overviews/enhanced-barriers.md` | **partial** (scanned 2026-11-28) | `barrier_groups` | EB Sync→drain/block table scanned; host **UAVs every non-empty call** — **drain-only filter must stay off** (torn face SRVs when re-filtered); `VICTORY_BARRIER_TEST=groups` logs `would_skip_drain_only` only |
| `GetFrameStatisticsX` | **partial** | `frame::statistics` @ device 0x288 | Honest: `FRAME_INTERVAL` from clock+period, `PRESENT` QPC+`QueuedFrameCount`, 17-frame history rules; **not** DISPLAY/INPUT/RENDER-busy/adaptive schedule (would lie) |
| Queue `SignalX` / `WaitX` | **partial** | slots **0xc8 / 0x128** (25 / 37) | `d3d12_xs.h` `D3D12CommandQueue_Function_Table` indices 17/29 +8 child; delegate to `Signal`/`Wait`, flush/sync ignored; once-warn |

---

## P1 · Memory / prepare / copies / textures — **active**

### Docs

| Doc | Status | Why / kalan |
|---|---|---|
| `graphics-memory-overview.md` | **partial** | Onion/garlic vs hash vs place_copy — still profile |
| `scarlett-tex-layouts.md` | **partial** (skimmed) | 5 mismatches above — **code fix kalan** |
| `directx/color-and-depth-compression.md` | **partial** (skimmed) | DCC blind detile — **code fix kalan** |
| CopyMemoryToMemoryX (+ DMA) | **partial** | Flags ignored |
| `d3d12xbox_copy_flags_xs.md` | **partial** (verified enums) | vs `.tmp-gdk-headers/d3d12_xs.h` | Numeric match GDK md; **note**: `FORCE_PROPAGATE_COLOR_CLEAR` and `INVALIDATE_HTILE` both **0x400** (md + header) |
| `d3d12xbox_cmdlist_driver_hint.md` | **partial** (verified) | `list::driver_hint` | DONT_SYNC ordinals **2–4** match header; host tracks bits only, no driver RAW sync yet |
| DriverHint `DONT_SYNC_*` | **partial** | Mode bits only; no FPS yet |
| `d3d12x/xg-memory-overview.md` | **scanned** | 64 KiB page grain ↔ `memory`/`tiles`; no XG engine |
| `d3d12x/d3d12x-xmemalloc-objecttypes.md` | **scanned** | `resource_attributes` object type + `VICTORY_D3D_XMEM_TYPES` |
| `directx/native-resource-management.md` | **scanned** | XG swizzle/DCC offline; placed + component-placed; DMA copy list — host has placed path, not XG engine/DMA DCC |
| `whitepapers/caches-and-coherency-on-xbox-one-gpu.md` | **skimmed** | DX12 explicit barriers ↔ existing `list.rs` sync |
| `whitepapers/how-do-vmem-instructions-work.md` | **skimmed** | PIX shader opt; no shim VMEM hooks |
| `d3d12xbox_copy_flags_xs.md` | **partial** (verified) | vs header; see P1 |

### Code gaps

| Gap | Status | Kalan |
|---|---|---|
| Prepare wall | **partial** | Re-measure prepare ms under load |
| COPY BACK / land | **partial** | Re-measure COPY BACK; WC_NO_BACK not global default |
| Texture streaming / eyes | **partial** | Layout/XOR/DCC; DS tear |
| Levels waiting / on-demand | **partial** | Same-frame + 500 ms; SFS scanned (no MinMip APIs) |
| EB groups → always UAV | **partial** | Keep conservative; diag only |
| EB layouts / DCC | **partial** | Mismatches 1–5 partially coded; decode residual |

### Do **not** do in P1

- Warm restart.
- Aggressive EB drain-only without proven shapes.
- XDXR `Build*Batched2X` / `DispatchRaysX` for this title.

---

## P2 · PSO / shaders — **scanned** (FPS #6)

| Doc | Status | API → file | Gap / ok |
|---|---|---|---|
| `graphics-pso-overview.md` | **scanned** | Create*/Deserialize*/Derived → `pipeline.rs` | Serialize offline-only; host still compiles deserialized blobs |
| xdd2024 shader compiler talk | **scanned** | Title native containers → `victory_shader` + `make` | **ok** — host compile is the cost |
| xdd2024 PIX shader explorer talk | **scanned** | PIX tooling → `tracing` / `VICTORY_SKIP_PIPELINES` | **elsewhere** |
| Deserialize / library PSOs | **partial** | `create_wrapped_stream` + `promote_host_compile`; `guest_library` + host `pipeline/library.rs` | Compile wall still title-bound; re-measure |
| `newfeatures/ms/` (7 md) | **scanned** | `DispatchMesh` → `draw::dispatch_mesh` | Indirect `DispatchMeshX` once-warn; meshlet collect leave-out |

---

## P3 · Features — **partial**; title RT ≠ XDXR

| Piece | Status | Kalan |
|---|---|---|
| `newfeatures/raytracing/` (9 md) | **scanned** | Title ≠ XDXR |
| Builder / DispatchX / ambient / XDXR stubs | **done** | |
| Dynamic AS size race | **partial** (mitigated) | Overlap retest; ~20 ms settle |
| SFS (5 md) | **scanned** | No MinMip feedback APIs; `tiles`/`levels_waiting` stand-in |
| VRS (4 md) | **scanned** | Rate APIs missing / OPTIONS6 E_NOTIMPL — title unused |
| XBTC (4 md) | **scanned** | Offline tool elsewhere; runtime BCPack/DS **ok** |
| HDR / 120 Hz overviews | **scanned** | HDR HLE/elsewhere; 120 Hz via `VICTORY_FRAME_INTERVAL_US` |

---

## P4 · Reference sweep — **inventoried** (~1229 md; iface sample 2026-11-28)

`gc/reference/graphics/{d3d12,d3d12_x,d3d12_xs}` — cannot implement all APIs; this pass **samples** Scarlett
`ID3D12GraphicsCommandList*`, `ID3D12CommandQueue`, `ID3D12Device*` vtables vs `crates/victory-gpu` (`tools/p4-inventory.py`).

### Counts (vtable method name ↔ wired slot `f[N]` / `METHODS`)

| Interface | Methods in `d3d12_xs.h` chain | Wired (slot hit) | Stub / partial | Missing |
|---|---:|---:|---:|---:|
| `ID3D12CommandQueue` | 30 | 18 (slots hit) | 8 stubs (`SignalX`/`WaitX` forward; clock/suspend/resume/kickoff) | 12 |
| `ID3D12GraphicsCommandList` (+1…+8) | 140 | 40 | 4 (XDXR Batched2/DispatchRays, prefetch no-ops) | 96 |
| `ID3D12Device` (+1…+11) | 128 | ~35 of 160 slots | `schedule`/`CreatePlacedResourceX1` stub; `statistics` partial | ~93 |

Legend: **wired** = real handler; **stub** = safe no-op/forward; **missing** = `object::missing` (logs once).

### Top ~30 hot Scarlett APIs (FPS / bring-up)

| Priority | API | Where | Status |
|---:|---|---|---|
| 1 | `ExecuteCommandLists` / `ExecuteCommandLists2X` | queue | wired (token ignored on 2X) |
| 2 | `PresentX` | queue | wired (single-plane host window) |
| 3 | `WaitForFrameEventX` / `SetFrameIntervalX` | device/frame | wired (shortcut clock; env overrides) |
| 4 | `GetFrameStatisticsX` | device/frame | **partial** (honest subset) |
| 5 | `BarrierGroups` (enhanced) | list | wired (conservative UAV) |
| 6 | `SyncTopOfPipeX` / `SyncBottomOfPipeX` | list | wired |
| 7 | `ResourceBarrierX` | list | wired |
| 8 | `Write*BottomOfPipe2X` | list | wired |
| 9 | `Signal2X` / `Signal` / `Wait` | queue | wired |
| 10 | `SignalX` / `WaitX` | queue | **stub** (0xc8/0x128) |
| 11 | `CopyTextureRegionX` / `CopyResourceX` | list | wired (copy flags ignored) |
| 12 | `CopyMemoryToMemoryX` / fills | list | wired (flags ignored) |
| 13 | `DispatchX` / `DispatchMesh` | list | wired |
| 14 | `CreateGraphicsX` / `CreateComputeX` | device | wired |
| 15 | `CreateCommittedResource` / `3` / `X` | device | wired (DCC fields ignored) |
| 16 | `CreatePlacedResourceX1` | device | **stub** (slot 130 → `create_at_address`; DMA DCC open) |
| 17 | `CopyPageMappingsBatchX` | queue | wired |
| 18 | `ResetX` | list | wired |
| 19 | `DriverHintX` | list | partial (DONT_SYNC bits) |
| 20 | `PrefetchMemoryX` / `PrefetchPipelineStateX` | list | stub |
| 21 | `BuildRaytracingAccelerationStructureBatched2X` | list | stub (title uses BVH CS) |
| 22 | `DispatchRaysX` | list | stub |
| 23 | `SuspendX` / `ResumeX` | queue | **stub** (slots 23/24; no-op) |
| 24 | `GetClockCalibration` | queue | **stub** (slot 19; host queue or QPC) |
| 25 | `SetHDRToneMapperX` | queue | **unwired** — `d3d12_xs.h` slot 33 = `ExecuteCommandLists2X` here |
| 26 | `KickoffX` | queue | **stub** (slot 27); list DMA `KickoffX` still missing |
| 27 | `EnableLiveDebuggingX` | queue/device | missing (slot 36+ beyond queue table) |
| 28 | `CreateSampler2` | device11 | missing |
| 29 | `ScheduleFrameEventX` | device | stub (once-warn; pacing via `WaitForFrameEventX`) |
| 30 | `DrawInstanced` / `Dispatch` (PC inline path) | list | missing at vtable (host replay path) |

**Still unscanned:** bulk of `gc/reference/graphics/d3d12*` per-method md (1100+), DMA command lists, debug interfaces, video buckets.

---

## Inventory: `features/graphics` (disk counts)

| Folder | md | Scan state |
|---|---|---|
| `overviews/` core (no presentation) | 8 | all **scanned** / **partial** / **elsewhere** (tables below) |
| `overviews/presentations/**` | 28 | bulk **elsewhere**; frame pacing + perf tips **partial** |
| `d3d12x/` | 5 | all **scanned** / **partial** / **elsewhere** |
| `directx/` | 7 | all **scanned** / **partial** / **elsewhere** |
| `newfeatures/raytracing/` | 9 | **scanned** (P3) |
| `newfeatures/ms/` | 7 | **scanned** (P2) |
| `newfeatures/sfs/` | 5 | **scanned** (P3 gap vs MinMip) |
| `newfeatures/vrs/` | 4 | **scanned** (APIs missing) |
| `newfeatures/xbtc/` | 4 | **scanned** (runtime DS/BCPack) |
| `whitepapers/` | 11 | **scanned** / **elsewhere** (Gen9 shim N/A) |
| root `*.md` | 9 | all **scanned** / **partial** / **elsewhere** |

### `whitepapers/` (11) — skim 2026-11-28

| File | Skim note | Status |
|---|---|---|
| `caches-and-coherency-on-xbox-one-gpu.md` | GPU pipeline coherency ↔ explicit D3D12 barriers | **scanned** (prior pass) |
| `how-do-vmem-instructions-work.md` | PIX shader VMEM ops; tuning not emulation | **scanned** (prior pass) |
| `automatic-shader-modification-for-checkerboard-rendering.md` | Compiler auto-patches PS for CBR | **elsewhere** |
| `checkerboard-rendering-on-xbox-one.md` | EQAA + temporal resolve half-pixel shading | **elsewhere** |
| `series-s-optimizations.md` | Gen9 dev tips: DRS/VRS/async/Lockhart RAM | **elsewhere** |
| `xbox-one-dynamic-resolution.md` | DRS APIs and scene budgeting on Xbox One | **elsewhere** |
| `xbox-one-esram-manager.md` | 32 MB ESRAM pool manager (pre-Scarlett) | **elsewhere** |
| `xbox-one-gpu-compute-units.md` | CU/SIMD/wave/register occupancy deep dive | **elsewhere** |
| `xbox-one-gpu-memory-access.md` | ONION/GARLIC/ESRAM/cache hierarchy | **elsewhere** (onion names echo `graphics-memory-overview`) |
| `xbox-one-gpu-overview.md` | Xbox One GPU block diagram primer | **elsewhere** |
| `xbox-one-occupancy-quick-reference.md` | LDS/VGPR occupancy cheat sheets | **elsewhere** |

### `overviews/presentations/**` (28) — FPS shim relevance

| File | FPS shim? | Status |
|---|---|---|
| `gc-graphics-presentations.md` | no | **elsewhere** (index) |
| `xfest2019/gr01` GPU overview | no | **elsewhere** → `gpu-overview.md` |
| `xfest2019/gr04` Responsive gaming | no | **elsewhere** |
| `xfest2019/gr08` VRS sparse lighting | no | **elsewhere** → P3 VRS |
| `xfest2022/gr01` PIX Checklist | no | **elsewhere** |
| `xfest2022/gr02` HDR display HW | no | **elsewhere** |
| `xfest2022/gr03` Frame pacing/latency | **yes** | **partial** → P0 `PresentX`/`WaitForFrameEventX`/`SetFrameIntervalX` gaps |
| `xfest2022/gr06` Common gfx problems | marginal | **elsewhere** (title tuning) |
| `xfest2022/gr07` PIX improvements | no | **elsewhere** |
| `xfest2022/gr09` RT best practices | no | **elsewhere** → P3 RT |
| `xdd2024/gr01`–`gr13` (13 decks) | mostly no | **elsewhere** (case studies / RT / mesh / VS+AI) |
| `getting-the-most-from-xbox-shader-compiler.md` | marginal (hitch) | **elsewhere** → P2 |
| `gpu-debugging-tips-and-tricks.md` | no | **elsewhere** |
| `gpu-performance-tips-and-tricks.md` | **yes** | **partial** (EB legacy→EB, swizzle API, param cache — not shim code) |
| `optimizing-shader-performance-with-pix-shader-explorer.md` | no | **elsewhere** → P2 |
| `whats-new-in-pix-2024.md` | no | **elsewhere** |

### Root `features/graphics/*.md` (9)

| File | Status |
|---|---|
| `graphics-memory-overview.md` | **partial** (P1 onion/XMem/page flags) |
| `scarlett-tex-layouts.md` | **partial** (P1 layouts 1–5) |
| `graphics-pso-overview.md` | **scanned** (P2 serialized/derived PSO — not wired) |
| `directx-specs.md` | **elsewhere** (GitHub pointer) |
| `dolby-vision-for-gaming.md` | **elsewhere** |
| `gc-graphics-toc.md` | **elsewhere** |
| `graphics-newfeatures-toc.md` | **elsewhere** |
| `graphics-samples.md` | **elsewhere** |
| `image-processing-overview.md` | **elsewhere** (WIC on GDK) |

### `directx/` (7)

| File | Status |
|---|---|
| `frame-scheduling-and-presentation.md` | **partial** (P0 scanned 2026-11-28) |
| `color-and-depth-compression.md` | **partial** (P1 DCC skim) |
| `native-resource-management.md` | **scanned** (XG placed/component/DMA; host placed only) |
| `creation-flags.md` | **elsewhere** (swap formats, no WARP — win32 differs) |
| `hardware-overlays.md` | **elsewhere** (multi-plane; host single-plane) |
| `offchip-tesselation.md` | **elsewhere** |
| `suspend-and-resume.md` | **elsewhere** (`SuspendX`/`ResumeX` no-op stubs P4) |

### `d3d12x/` (5)

| File | Status |
|---|---|
| `xg-memory-overview.md` | **scanned** (64 KiB grain ↔ tiles) |
| `d3d12x-xmemalloc-objecttypes.md` | **scanned** (`VICTORY_D3D_XMEM_TYPES`) |
| `d3d12x-overview.md` | **scanned** (D3D12.x scope + headers) |
| `d3d12x-differences-from-pc.md` | **partial** (PSO serialize, queues not thread-safe, DMA list, BEGIN/END barriers → P0/P1/P2) |
| `atoc-d3d12x.md` | **elsewhere** (TOC only) |

### `overviews/` core (8, no presentations)

| File | Status |
|---|---|
| `gpu-synchronization-scarlett.md` | **scanned** (P0 done) |
| `enhanced-barriers.md` | **partial** (P0 conservative UAV) |
| `gpu-overview.md` | **partial** (Scarlett HW: DCC/HTile/SFS context for P1) |
| `cmask-decoding.md` | **partial** (fast-clear metadata; ties layout/DCC backlog) |
| `graphics.md` | **elsewhere** (Xbox One whitepaper index) |
| `hdr-support.md` | **scanned** → HLE / present elsewhere |
| `one-twenty-hz-support.md` | **scanned** → `frame::set_interval` / env |
| `screen-areas.md` | **elsewhere** |

---

## Code fixes landed (roadmap passes)

| Change | File | Effect |
|---|---|---|
| Sync filter + GCR; Wait/Write2X; BarrierX; Prefetch*; EB conservative | `list.rs` | P0 GPU ms down |
| Texture zero-hash + double digest | `texture.rs` | Eyes orange mitigated |
| Catch-up 64; queued/away; AWAY Later; catch-up floor under pressure | `draw.rs` | Texture backlog |
| Same-frame remap/short/waiting; levels 500 ms | `descriptor/host.rs` | Sooner upload |
| `HELD_LEVELS` default whole | `resource.rs` | Muddy default fixed |
| `CARD_REHASH_RUNS` + `WIDE_MERGE` + `JOIN_COPIES` default on; `JOIN_PARTS` 8; `card_send_needed`; light `nothing_new` skips | `host.rs` / `shadow.rs` | Prepare / merge |
| `heap_sync_first` default with `late` | `host.rs` | Prepare overlap |
| `LAND_SKIP` default on; empty `hand_back` skip | `land.rs` / `host.rs` | COPY BACK |
| Pressure staging 96 MiB | `residency.rs` | Texture under pressure |
| Size poison + 8B pull + `ValueWait` small-buffer | `memory.rs` / `host.rs` / `list.rs` | BVH size race |
| Queue clock/suspend/resume/kickoff stubs | `queue.rs` | P4 slots 19/23/24/27 |
| `CreatePlacedResourceX1` → `create_at_address` | `resource.rs` / `device.rs` | P4 slot 130 |
| `DriverHintX` DONT_SYNC bits | `list.rs` | Doc mode; no FPS yet |
| `GetFrameStatisticsX` honest subset | `frame.rs` | INTERVAL/PRESENT from clock+QPC |
| `SignalX` / `WaitX` stubs | `queue.rs` | vtable 25/37; flush/sync ignored |
| EB diag `would_skip_drain_only` | `list.rs` | `VICTORY_BARRIER_TEST=groups` |
| 64KB_D / VAR place / `_T` XOR / slice cap / upload gate | `resource.rs` / `victory-formats` / `texture.rs` | Layout mismatches 1–5 partial |
| XMem object types + optional log | `resource.rs` / `xmem.rs` | GDK xmemalloc parity |
| Deserialize → `promote_host_compile` | `pipeline.rs` | Earlier host PSO compile |
| Guest `CreatePipelineLibrary` + `Load*` | `pipeline/guest_library.rs` | Title library API; Xbox blob not loaded |
| `PrefetchPipelineStateX` → `make::prefetch` | `list.rs` / `pipeline.rs` | Promote compile before draw |

---

## Kalan checklist (FPS sırasıyla)

**Temas durumu (features/graphics ≈ 97 md: hepsi scanned/partial/elsewhere)**

1. [x] Prepare temas — wiring verified; frame lines for clean-skip / join — **kalan:** playtest re-measure prepare ms
2. [x] Land temas — wiring verified; `landing per frame` + HAD/SKIP — **kalan:** re-measure COPY BACK; WC_NO_BACK foxhound-only
3. [x] Texture/layouts temas — 1–5 partial — **kalan:** bank `_X` wire, DCC/HTile decode, DS tear
4. [x] XG/XMem scan+wire
5. [x] SFS scan (gap documented)
6. [x] EB docs + diag — **bilinçli:** drain-only **kapalı**
7. [x] P2 PSO — deserialize/prefetch/guest library wired — **kalan:** compile wall re-measure at load
8. [x] BVH size race mitigated (code + docs) — **kalan:** overlap count; no playtest
9. [x] P4 inventoried + hot stubs (`SuspendX`/`ResumeX`/`KickoffX`/`GetClockCalibration`/`CreatePlacedResourceX1`/`ScheduleFrameEventX`) — **kalan:** 1100+ per-method md; `SetHDRToneMapperX` slot collision; list DMA Kickoff; `CreateSampler2`
10. [x] Whitepapers / presentations / root / directx / d3d12x / overviews core — inventory tables above

### Gerçek kalan (kod; playtest veya büyük tasarım)

| Kalan | Neden açık |
|---|---|
| Prepare / land ms re-measure | Oyunda log (`preparing per frame`, `landing per frame`, clean-skip) |
| Bank `_X` / `VAR_*_X` detile | Scarlett pipe/bank XOR tabloları yok |
| DCC/HTile/CMask decode | Refuse-only; decode yok |
| PSO compile wall ölçümü | Guest library + `make::want` var; load hitch playtest |
| BVH overlap count | `-RayTracing` playtest |
| P4 bulk md + birkaç missing API | Inventoried; hot stubs done |

**Bilinçli erteleme (temas edildi, uygulanmadı)**

- Warm restart — removed
- EB drain-only — faces tear (`VICTORY_BARRIER_TEST` only)
- XDXR Batched2 — stub; title unused
- Fake GetFrameStatistics DISPLAY/adaptive — would lie
- Global `WC_NO_BACK` — ocean height maps
- Full P4 1229 method implement — inventoried + hot stubs only
- `SetHDRToneMapperX` — header slot collides with `ExecuteCommandLists2X`
- `architecture` / `dlss` / `asset-policy` / `replay` — roadmap dışı (**elsewhere**)

---

## How to update this file

When a doc is scanned or a FPS item closes, flip status and check a box above.
Prefer one high-confidence mismatch per pass; large host redesigns stay **open** with pointers.
