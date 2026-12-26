# Architecture overview

[Home](../README.md) · [Quickstart](QUICKSTART.md) · [Migration guide](MIGRATING_FROM_FMOD_WWISE.md) · [Contributing](../CONTRIBUTING.md)

The main thread decides **what should play**. The audio thread renders **the next block**. A slow frame can delay a new command. It must never force the mixer to wait for a frame, a physics job or a managed callback.

## What is connected

| Layer | Evidence in this source preview | Integration boundary |
|---|---|---|
| Unity | [Value types](../Packages/com.kwanjoong.klang/Runtime/Core/KlangContracts.cs), [services](../Packages/com.kwanjoong.klang/Runtime/Core/IKlangEngine.cs), [asset graphs](../Packages/com.kwanjoong.klang/Runtime/Authoring/KlangNodes.cs), [Burst ray builder](../Packages/com.kwanjoong.klang/Runtime/Acoustics/KlangScanJobs.cs) | Contracts and serializable data are available. A project still needs a service implementation, loaded bank, renderer and output. |
| Control and render | [Rust core](../native/klang-core/src/lib.rs), [C header](../native/klang-ffi/include/klang.h) and [exports](../native/klang-ffi/src/lib.rs) | Lifecycle, render, queues, test tone, music clock and master processing are in the baseline. Check `klang_capabilities()`. Exports can return `KLANG_STATUS_NOT_IMPLEMENTED`. |
| Synthesis and spatial audio | [Synth](../native/klang-synth/src/lib.rs), [spatial](../native/klang-spatial/src/lib.rs) and [offline example](../native/klang-spatial/examples/audition.rs) | The example drives these crates directly. This proves the DSP can render offline, independently of Unity and the C ABI. |
| Authoring and output | [Studio and output specification](SPEC_03_UNITY_API_EDITOR_BENCH.md), [native imports](../Packages/com.kwanjoong.klang/Runtime/Native/KlangNative.cs) and [fallback](../Packages/com.kwanjoong.klang/Runtime/Output/KlangFilterOutput.cs) | The Studio DAW and integrated native mixer path below are the intended deployment. Installing source alone does not enable them. |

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

The diagram shows the target signal path. A decoded voice stream has one producer per stream. It feeds a bounded PCM ring without entering Unity's mixer callback.

### Main thread and ownership

- Hash stable, case-sensitive asset keys once with `KlangId.From`. A `KlangRtpcId` addresses a parameter. A `KlangHandle` identifies a playing instance by slot, generation and engine token. Multiple native voices may belong to one instance.
- Check `TryGetValue` or `IsOk`. The default result is a failure. A rejected call returns a typed error, including cooldown, capacity and stale-handle cases. Resolve `KlangStatus` through `KlangResult.FromNative`.
- Allocate at creation or bank load. Discrete starts and stops use a bounded single-producer/single-consumer queue. The design uses latest-value mailboxes for continuous poses and acoustic state, so old positions cannot crowd out stops.
- The control side drains telemetry and retires memory. Keep borrowed sample memory alive until the corresponding release event. Stop producers before destroying an engine. Unbind the mixer callback first and respect an in-flight render.

### Native mixer thread

Use one library for the plug-in and the C API. The [C# binding](../Packages/com.kwanjoong.klang/Runtime/Native/KlangNative.cs) imports `audioplugin_klang` on desktop, typically `libaudioplugin_klang` on Unix-like systems. Loading a second standalone `klang_ffi` creates a different engine table. Handles cannot cross that boundary.

The primary design places one **Klang Master Output** effect on a Unity mixer group, kept active by a silent looping source. The callback renders into Unity's interleaved buffer. The managed filter is an explicit fallback. Only one backend owns rendering at a time. See the [GC checklist](MIGRATING_FROM_FMOD_WWISE.md) before measuring.

Render work is bounded. No heap activity, locks, waits, system calls, panics, logging or managed calls. Guard against NaN, infinities and denormals. Rust kernels use fixed-width lanes suitable for SIMD vectorization. The render clock subdivides the stream on 64-frame boundaries. A callback can contain multiple quanta.

The [master limiter](SPEC_01_DSP_AND_ABI.md) uses an 8×, 32-tap detector and a delayed audio path. At 48 kHz its latency is 90 frames (1.875 ms). This is one stage. Unity buffering, sample-rate conversion, device latency and stream prefill contribute separately. Take the mix rate from Unity and rebuild rate-dependent state when the configuration changes.

### A contact, a room and a voice

1. **Contact.** Look up `(modifier × 16 + striker) × 16 + target`. Wetness at or above 0.2 selects the wet overlay. In the [matrix contract](../Packages/com.kwanjoong.klang/Runtime/Authoring/KlangMaterialMatrixSO.cs), resolution falls back from an exact cell to the dry pair with a procedural overlay, then to material defaults. The transient, resonator and surface share a start time. A sustained scrape keeps one handle until release.
2. **Room.** The ray builder emits six world-axis rays and five direct rays for each selected emitter. The scanner design consumes the last completed batch without waiting. Keep the raw hit data. The 128-byte Unity listener snapshot cannot reconstruct individual rays or source-dependent taps. Convert fields explicitly into the 136-byte spatial probe and 160-byte ABI acoustic state. Convert seconds to milliseconds where the header requires it.
3. **Spatial mix.** Work in listener space, +X right, +Y up and +Z forward. Apply distance, air loss and transmission once. Split the mono signal for direct HRTF or speaker panning, six early taps and a send to a shared eight-line feedback delay network (FDN-8). Disable the duplicate late path if the host provides one.
4. **Proximity voice.** The [voice pipe](../native/klang-spatial/src/voice_pipe.rs) accepts ordered mono PCM at 16, 24 or 48 kHz. It primes at 30 ms and fades on starvation. The caller counts and discards an unwritten tail. A codec, network jitter buffer, permissions and acoustic echo cancellation belong upstream.

The design supports one listener, a generic head model and first-order reflections. There is no diffraction or path search around corners. The material and room presets are tuning choices. See [SPEC 02](SPEC_02_PHYSICS_ACOUSTICS_VOICE.md) for units, defaults and the doorway blend.

## Measurement record

Keep fixtures separate. The Unity callback probe measures gaps. The Rust fixture measures elapsed block time without the Unity host. The scanner figure covers job construction and raycasts. Adding those numbers would give a misleading frame budget.

### Native synthesis and spatial rendering

The Phase 2 synth/spatial report for `63df898` records the [speed fixture](../native/klang-spatial/tests/speed.rs) on an Apple M4 Max, macOS arm64, Rust 1.100.1, release build. Each run discards 20 warm-up blocks and times 2,000 blocks of 256 frames at 48 kHz. The audio period is 5.333 ms.

All 32 voices stay active, with eight modes each, staggered re-strikes, wall filtering, changing headphone direction, six taps per voice, stereo summation and one shared FDN-8. Source velocities and room geometry stay fixed. Moving Doppler and changing probes are covered separately by the [allocation fixture](../native/klang-spatial/tests/rt.rs).

| Wall time per block in ms | Mean | p50 | p95 | p99 | Max |
|---|---:|---:|---:|---:|---:|
| Recorded release suite, `63df898` | 0.4371 | 0.4328 | 0.4603 | 0.4826 | 0.6895 |
| Documentation verification, `3e41532`, same host and fixture | 0.8243 | 0.8143 | 0.9018 | 1.0047 | 1.9276 |

The original report also observed maxima up to 48.7 ms in follow-up runs under contention. Process scheduling matters. These elapsed times neither guarantee a deadline nor validate the larger 64-active-voice mixer gate in [SPEC 03 section 9](SPEC_03_UNITY_API_EDITOR_BENCH.md).

### What the safety checks cover

| Check | Scope and result |
|---|---|
| Heap | The isolated Rust renderer test counted 0 bytes allocated and 0 frees over 10,000 callbacks, 256 frames at 48 kHz, after initialization. The [FFI test](../native/klang-bench/src/lib.rs) separately counts heap operations for test-tone render, clock changes and event polling. |
| Panic | The optimized `verify-no-panic` link succeeded for the FFI render entry. A reachable panic causes a link failure in this build. The proof covers code reachable from the instrumented entry point. |
| Peak | [SPEC 01 section 5.9](SPEC_01_DSP_AND_ABI.md) reports −0.50 dBTP on +12 dB white noise at 48 kHz with a −0.3 dBTP ceiling, checked by an independent 32×, 128-tap meter. This is a test result for that stimulus. |
| Unity GC | [SPEC 03 section 4.1](SPEC_03_UNITY_API_EDITOR_BENCH.md) records 0/10 gaps over 12 ms with a native-only effect in the Mono Editor. The unrelated managed callback case returned to 9/10. Native player and IL2CPP coverage for this comparison remain pending. |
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
