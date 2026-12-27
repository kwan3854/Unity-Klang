# Architecture overview

[Home](../README.md) · [Quickstart](QUICKSTART.md) · [Migration guide](MIGRATING_FROM_FMOD_WWISE.md) · [Contributing](../CONTRIBUTING.md)

The main thread decides **what should play**. The audio thread renders **the next block**. A slow frame can delay a new command. It must never force the mixer to wait for a frame, a physics job or a managed callback.

## What is connected

| Layer | Source | State in 0.2 |
|---|---|---|
| Unity | [Value types](../Packages/com.kwanjoong.klang/Runtime/Core/KlangContracts.cs), [services](../Packages/com.kwanjoong.klang/Runtime/Core/IKlangEngine.cs), [asset graphs](../Packages/com.kwanjoong.klang/Runtime/Authoring/KlangNodes.cs), [Burst ray builder](../Packages/com.kwanjoong.klang/Runtime/Acoustics/KlangScanJobs.cs) | Live. [KlangEngine](../Packages/com.kwanjoong.klang/Runtime/Engine/KlangEngine.cs) implements every service. [KlangRuntimeHost](../Packages/com.kwanjoong.klang/Runtime/Engine/KlangRuntimeHost.cs) starts it with the project's settings, or your composition root creates one. |
| Control and render | [Rust core](../native/klang-core/src/lib.rs), [C header](../native/klang-ffi/include/klang.h) and [exports](../native/klang-ffi/src/lib.rs) | Live. The desktop ABI 1.1 declares 79 C functions. The universal macOS build reports `0x07ffffff` from `klang_capabilities()` on arm64. |
| Synthesis and spatial audio | [Synth](../native/klang-synth/src/lib.rs), [spatial](../native/klang-spatial/src/lib.rs) and [listening scenes](../native/klang-bench/src/foley.rs) | Live. The core plays its synthesis voices and places its spatial voices with these crates. The scenes render through the C ABI without Unity. |
| Authoring and output | [Studio and output specification](SPEC_03_UNITY_API_EDITOR_BENCH.md), [native imports](../Packages/com.kwanjoong.klang/Runtime/Native/KlangNative.cs) and [fallback](../Packages/com.kwanjoong.klang/Runtime/Output/KlangFilterOutput.cs) | Live on macOS: the package contains a universal `libaudioplugin_klang.dylib`, and Klang Studio auditions edits through it. The [desktop workflow](OPENUPM_RELEASE.md) also builds Windows and Linux pairs. |

## Data flow

```text
Authoring                       Unity main thread
Text ScriptableObjects ──load──► keys → KlangId → requests → KlangResult
                                        │                 ↖ handles / meters
                 Discrete commands ─────┤                         ▲
        Latest pose and room values ────┤                         │
                                        ▼                         │
 ┌────────── audioplugin_klang · one process library ─────────────┴──┐
 │ Unity C++ mixer thread → native effect → Rust render via C ABI    │
 │                                                                   │
 │ clips / modal / friction / voice PCM → propagation → transmission │
 │                                                    ├─ direct HRTF │
 │                                                    └─ early taps  │
 │                    bus mix ◄──── direct + taps + shared FDN-8     │
 │                       └──► master true-peak limiter → Unity       │
 └───────────────────────────────────────────────────────────────────┘
```

The diagram shows the signal path. A decoded voice stream has one producer per stream. It feeds a bounded PCM ring without entering Unity's mixer callback.

For media banks, the audio thread decodes resident IMA ADPCM in fixed blocks. A separate worker decodes Vorbis and Opus into bounded stereo rings. Live PCM uses a different ring. During a dry fade its read cursor stops at the published end. The reader retains interpolation history and releases only the frames no voice or fading lane still needs. ABI 1.0 uses a bounded private fade buffer for end-of-stream compatibility.

### Main thread and ownership

- Hash stable, case-sensitive asset keys once with `KlangId.From`. A `KlangRtpcId` addresses a parameter. A `KlangHandle` identifies a playing instance by slot, generation and engine token. Multiple native voices may belong to one instance.
- Check `TryGetValue` or `IsOk`. The default result is a failure. A rejected call returns a typed error, including cooldown, capacity and stale-handle cases. Resolve `KlangStatus` through `KlangResult.FromNative`.
- Allocate at creation or bank load. Discrete starts and stops use a bounded single-producer/single-consumer queue. The design uses latest-value mailboxes for continuous poses and acoustic state, so old positions cannot crowd out stops.
- The control side drains telemetry and retires memory. It reserves space for clip lifecycle notifications on admission and alternates pending lifecycle events with ordinary telemetry under load. Keep borrowed sample memory alive until the corresponding release event. Stop producers before destroying an engine. Unbind the mixer callback first and respect an in-flight render.

### Native mixer thread

Use one library for the plug-in and the C API. The [C# binding](../Packages/com.kwanjoong.klang/Runtime/Native/KlangNative.cs) imports `audioplugin_klang` on desktop, typically `libaudioplugin_klang` on Unix-like systems. Loading a second standalone `klang_ffi` creates a different engine table. Handles cannot cross that boundary.

The primary output places one **Klang Master Output** effect on a Unity mixer group, kept active by a silent looping source. The callback renders into Unity's interleaved buffer. The managed filter is an explicit fallback. Only one backend owns rendering at a time. See the [GC checklist](MIGRATING_FROM_FMOD_WWISE.md) before measuring.

Render work is bounded. No heap activity, locks, waits, system calls, panics, logging or managed calls. Guard against NaN, infinities and denormals. Rust kernels use fixed-width lanes suitable for SIMD vectorization. The render clock subdivides the stream on 64-frame boundaries. A callback can contain multiple quanta.

The [master limiter](SPEC_01_DSP_AND_ABI.md) uses an 8×, 32-tap detector and a delayed audio path. At 48 kHz its latency is 90 frames (1.875 ms). This is one stage. Unity buffering, sample-rate conversion, device latency and stream prefill contribute separately. Take the mix rate from Unity and rebuild rate-dependent state when the configuration changes.

### A contact, a room and a voice

1. **Contact.** Look up `(modifier × 16 + striker) × 16 + target`. Wetness at or above 0.2 selects the wet overlay. In the [matrix contract](../Packages/com.kwanjoong.klang/Runtime/Authoring/KlangMaterialMatrixSO.cs), resolution falls back from an exact cell to the dry pair with a procedural overlay, then to material defaults. The transient, resonator and surface share a start time. A sustained scrape keeps one handle until release.
2. **Room.** The ray builder emits six world-axis rays and five direct rays for each selected emitter. The scanner consumes the last completed batch without waiting. Keep the raw hit data. The 128-byte Unity listener snapshot cannot reconstruct individual rays or source-dependent taps. Convert fields explicitly into the 136-byte spatial probe and 160-byte ABI acoustic state. Convert seconds to milliseconds where the header requires it.
3. **Spatial mix.** Work in listener space, +X right, +Y up and +Z forward. Apply distance, air loss and transmission once. Split the mono signal for direct HRTF or speaker panning, six early taps and a send to a shared eight-line feedback delay network (FDN-8). Disable the duplicate late path if the host provides one.
4. **Proximity voice.** The [voice pipe](../native/klang-spatial/src/voice_pipe.rs) accepts ordered mono PCM at 16, 24 or 48 kHz. It primes at 30 ms and fades on starvation. The caller counts and discards an unwritten tail. A codec, network jitter buffer, permissions and acoustic echo cancellation belong upstream.

The engine supports one listener, a built-in head or a converted SOFA table, and first-order reflections. Authored room portals support path search and diffraction at openings. Arbitrary obstacle diffraction remains outside the model. The material and room presets are tuning choices. See [SPEC 02](SPEC_02_PHYSICS_ACOUSTICS_VOICE.md) for units, defaults and the doorway blend.

## Measurement record

Keep fixtures separate. The Unity callback probe measures gaps. The Rust fixtures measure elapsed block time without the Unity host. The scanner figure covers job construction and raycasts. Adding those numbers would give a misleading frame budget.

### Integrated 0.2 release candidate

See the [machine-readable results](benchmarks.json) and [memory and CPU methodology](SPEC_04_COMMERCIAL_UPGRADE.md#10-budgets). The reference ABI 1.0 session has identical audio and events. The 128-voice N9.3 scene measured 490 µs p99. Both moving filter cutoffs reached 4.65× speedup against the 5× target. The first delayed-read run had one underrun and the repeat had zero. The extended decoder fuzz tests also encountered wall-time pauses above 100 ms. These shared-host results need a quiet-machine repeat.

### The 0.1 baseline

These gates of [SPEC 03 section 9](SPEC_03_UNITY_API_EDITOR_BENCH.md) ran on 2026-12-27 on an Apple M4 Max, macOS arm64, Rust 1.100.1, 48 kHz and 256 frames, with the live synthesis and spatial code behind every voice. Other applications were open.

| Gate | Limit | Result |
|---|---|---|
| N1 allocation, everything running | 0 | **0** heap operations in 10,000 callbacks, and 0 in 3,001 callbacks beside a busy control thread |
| N2 block time, 512 virtual and 64 real voices, 20,000 blocks | p99 < 800 µs | p50 371.3, p95 429.5, **p99 460.6**, max 5,509.7 µs by the clock; p99 450.6, max 1,043.1 µs on the processor |
| N3 block sizes 1, 64, 255, 256, 1,024 and 4,096 | identical | **Identical** over 4,833,280 frames |
| N4 hostile input | no NaN, no panic | **0** in 60,000 blocks with 331,659 hostile calls |
| N5 true peak, 32x meter | ≤ −0.3 dBTP | Whole scene **−0.905 dBTP**; worst test signal (white noise) −0.38 dBTP |
| N6 clicks | 1.5x at 1 kHz, 2x at 100 Hz | At most **1.41x** (seek) and **1.85x** (stop) the steady step |
| Memory without samples | < 12 MiB | **11.74 MiB** with 64 real voices; 13.44 MiB with 128 |
| Music clock | on the sample | **0** of 1,028 loop passes off in one hour |

| Gate | Limit | 6000.3.30f1 Editor, Mono | 6000.3.30f1 macOS player, Mono |
|---|---|---|---|
| U1 garbage, 1,000 frames | 0 added | **0**, with 64 real voices | **0**, with 64 real voices |
| U2 main thread without the scanner | p95 < 0.5 ms | p50 0.085, **p95 0.121**, p99 0.529, max 16.9 ms | p50 0.158, **p95 0.243**, p99 0.299, max 0.393 ms |
| U3 scanner on the main thread, 61 rays | p95 < 0.15 ms | p50 0.014, **p95 0.023**, p99 0.040, max 0.104 ms | not run |
| U4 ten forced collections, native output | no gap above 10.67 ms | **0 of 10**, longest 5.84 ms | **0 of 10**, longest 5.83 ms |
| U4 ten forced collections, managed fallback | none | 10 of 10 lost up to 81.1 ms | 10 of 10 lost up to 85.9 ms |
| U5 lifecycle | clean | 50 scenes, 50 device changes, 50 Play Mode cycles each with and without a domain reload | 50 scenes, 50 device changes |
| U6 assets, U7 contracts | identical | Passed | not applicable |
| One mixer block in the U1 scene | 5.33 ms available | p50 0.399, p99 0.459 ms | p50 0.432, p99 0.501 ms |

The EditMode suite has 385 passing tests. Two more only write pictures for a visual review and skip themselves. On Unity 7000.0.0b2 with CoreCLR the same 385 tests, U1 and U4 pass; on 6000.0.85f2, the oldest supported line, the 385 tests pass. The longest U2 frame varies with what else the machine does: an earlier run of the same code had 0.324 ms, this one ran beside other Unity editors.

Not run: IL2CPP, Windows, Linux, mobile, incremental collections, and listening by a person.

### Native synthesis and spatial rendering

The Phase 2 synth/spatial report for `63df898` records the [speed fixture](../native/klang-spatial/tests/speed.rs) on an Apple M4 Max, macOS arm64, Rust 1.100.1, release build. Each run discards 20 warm-up blocks and times 2,000 blocks of 256 frames at 48 kHz. The audio period is 5.333 ms.

All 32 voices stay active, with eight modes each, staggered re-strikes, wall filtering, changing headphone direction, six taps per voice, stereo summation and one shared FDN-8. Source velocities and room geometry stay fixed. Moving Doppler and changing probes are covered separately by the [allocation fixture](../native/klang-spatial/tests/rt.rs).

| Wall time per block in ms | Mean | p50 | p95 | p99 | Max |
|---|---:|---:|---:|---:|---:|
| Recorded release suite, `63df898` | 0.4371 | 0.4328 | 0.4603 | 0.4826 | 0.6895 |
| Documentation verification, `3e41532`, same host and fixture | 0.8243 | 0.8143 | 0.9018 | 1.0047 | 1.9276 |
| Integrated engine, 2026-12-27, same host and fixture | 0.1297 | 0.1275 | 0.1442 | 0.1515 | 0.1709 |

The original report also observed maxima up to 48.7 ms in follow-up runs under contention. Process scheduling matters. These elapsed times do not guarantee a deadline. The larger scene with 64 real voices is gate N2 above.

### What the safety checks cover

| Check | Scope and result |
|---|---|
| Heap | The isolated Rust renderer test counted 0 bytes allocated and 0 frees over 10,000 callbacks, 256 frames at 48 kHz, after initialization. The [FFI test](../native/klang-bench/src/lib.rs) separately counts heap operations for test-tone render, clock changes and event polling. |
| Panic | The optimized `verify-no-panic` link succeeded for the FFI render entry. A reachable panic causes a link failure in this build. The proof covers code reachable from the instrumented entry point. |
| Peak | [SPEC 01 section 5.9](SPEC_01_DSP_AND_ABI.md) reports −0.50 dBTP on +12 dB white noise at 48 kHz with a −0.3 dBTP ceiling, checked by an independent 32×, 128-tap meter. This is a test result for that stimulus. |
| Unity GC | [SPEC 03 section 4.1](SPEC_03_UNITY_API_EDITOR_BENCH.md) records 0/10 dropouts with the whole engine on the native effect, in the Mono Editor, a Mono player and the CoreCLR Editor of the Unity 7 beta. One unrelated managed callback brought 9/10 back. IL2CPP coverage remains pending. |
| Raycasts | [SPEC 03 section 6.2](SPEC_03_UNITY_API_EDITOR_BENCH.md) records 46/68/87 µs p50/p95/p99 waiting for 61 rays with four hits each, 200 box and 50 mesh colliders on M4 Max in the Editor. Schedule-only p50 was 4 µs. No reducer was timed. |

### Reproduce the native checks

From the repository root, run the release fixtures on an otherwise idle machine and record the compiler, target, load and every percentile.

```sh
cd native
cargo test --locked --release -p klang-spatial --test speed -- --nocapture
cargo test --locked --release -p klang-spatial --test rt -- --test-threads=1
cargo test --locked --release -p klang-bench render_never_allocates -- --test-threads=1
cargo rustc --locked --release -p klang-ffi --crate-type cdylib --features verify-no-panic --config 'profile.release.panic="unwind"'
```

See the [quickstart](QUICKSTART.md) for offline audio and [contributing guide](../CONTRIBUTING.md) for the remaining checks.
