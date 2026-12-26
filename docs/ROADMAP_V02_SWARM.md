# Roadmap: v0.2 as six parallel tracks (Phase 3B)

How to build [SPEC_04](SPEC_04_COMMERCIAL_UPGRADE.md) with one preparation step, six workers that never touch the same file, and one close-out step. Section numbers without a document name refer to SPEC_04.

```
Phase 2 merged ──► G0 base ──┬─► G1 Soundfield and HRTF ────────┐
                   (one      ├─► G2 Events, HDR, modulation ────┤
                    worker)  ├─► G3 Codecs, streams, loading ───┼─► merge in order ──► G7 close-out
                             ├─► G4 Portals and diffraction ────┤                      (coordinator)
                             ├─► G5 SIMD voice batches ─────────┤
                             └─► G6 LiveLink and Studio ────────┘
```

| Track | Upgrades | Spec | Gates | Size |
|---|---|---|---|---|
| G0 | header, stubs, seams | 1, 8.1 | base checks below | M, blocks everyone |
| G1 | 1 | 2 | N7 | L |
| G2 | 2, 4 | 3, 5 | N8, N11, U8 | L |
| G3 | 3, bank loading of 6 | 4, 8.2, 8.3 | N10, U9 | L |
| G4 | 5 | 6, 8.4 | N12, U10 | M |
| G5 | SIMD part of 6 | 7, 10.1 | N9 | M |
| G6 | 7 | 9 | U11 | L |
| G7 | integration | 10 to 12 | U12, all gates with everything on | M |

## 1. Before the fan-out

Do not start G0 until this holds on `main`:

- [x] The Phase 2 branches for the Rust core, the Unity engine and Studio are merged (`004c7e9`) and work as one engine. The owner list below was checked against the merged files on 2026-12-27.
- [x] `scripts/check-all.sh --fast` and `scripts/check-all.sh --unity --playmode` pass.
- [x] `klang_capabilities()` reports bits 0 to 15: `0xFFFF`, read from the library in the package.
- [x] N1 to N6 have been run once and their output is kept as the baseline, below. They ran on the integration branch; run them again on `main` only if something else was merged in between.

**Baseline for v0.2**, 2026-12-27, Apple M4 Max, macOS arm64, Rust 1.100.1, `cargo test --release -p klang-bench --lib`, 48 kHz, 256 frames:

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

Unity gates on 6000.3.30f1: see the [measurement record](ARCHITECTURE_OVERVIEW.md) and [SPEC_03 section 4.1](SPEC_03_UNITY_API_EDITOR_BENCH.md).

**For the G0 brief:** the p99 of N2 uses 0.461 of its 0.8 ms, and native memory 11.74 of the 12 MiB that `gates.rs` allows. That leaves 0.26 MiB, so every new table or ring needs a budget first. Unity 7 removed the symbol `DEVELOPMENT_BUILD`; the LiveLink code of SPEC_04 section 9 needs `UNITY_ENABLE_CHECKS` beside it, as in `Runtime/Engine/KlangLog.cs`.

## 2. G0: the base (one worker, one branch)

**Built on 2026-12-27.** Section 3 describes the seams as they are in the code; where they differ from the first plan, the code and section 3 are right.

G0 makes every shared edit once, so that no track has to. Everything new compiles, does nothing and returns `NOT_IMPLEMENTED`. Commit in this order:

1. **Reference session.** Add `native/klang-bench/examples/compat_session.rs`: a fixed v1.0 session of 60 s with voices, rack, snapshots, music and PCM streams that writes a WAV and an event list. Tag this commit `v02-abi10`. N7.6 compares against it.
2. **Place for the new C exports**: v0.1 already splits them by subject (`library.rs`, `engine.rs`, `assets.rs`, `voices.rs`, `acoustics.rs`, `mixer.rs`, `music.rs`, `telemetry.rs`) around the engine table in `slots.rs`. Leave these files where they are and add the empty modules of section 3 under `exports/`. Point the signature test at all files. Everything that `klang-ffi` exports also reaches Unity, because `klang-unity-plugin` links it; `scripts/build-native.sh` compares the built library with the header.
3. **ABI 1.1**: insert the block of section 1.2 into `klang.h`, raise `KLANG_ABI_VERSION`, mirror it in `abi.rs`, `defaults.rs`, `valid.rs`. Expect 79 functions and 41 structs. `klang_engine_create` follows rules 7 and 8 of section 1.1.
4. **Crates**: `klang-codec` (features `codec-vorbis`, `codec-opus`) and `klang-bake` with all pinned dependencies of sections 2.7 and 4.5, so `Cargo.lock` changes only here.
5. **Seams**: the empty modules of section 3 below, already called from the right places.
6. **C# contracts**: extract the files of section 8.1 with the script, apply the table of additions, extend `KlangNative`, `KlangNativeStructs`, `KlangBackend` and the silent backend, add the partial classes and the assemblies `Klang.LiveLink`, `Klang.Addressables`, `Klang.UniTask`. Raise the bank format version.
7. Open the host project once in Unity 6000.3.30f1, commit the `.meta` files, tag the merge commit **`v02-base`**.

```bash
python3 - <<'PY'
import pathlib, re
spec = pathlib.Path("docs/SPEC_04_COMMERCIAL_UPGRADE.md").read_text(encoding="utf-8")
for path, body in re.findall(r"```csharp\n// file: (\S+)\n(.*?)```", spec, re.S):
    out = pathlib.Path("Packages/com.kwanjoong.klang", path)
    out.parent.mkdir(parents=True, exist_ok=True)
    out.write_text(body, encoding="utf-8")
header = re.search(r"```c\n(.*?)```", spec, re.S).group(1)
pathlib.Path("native/target").mkdir(exist_ok=True)
pathlib.Path("native/target/klang_v11_additions.h").write_text(header, encoding="utf-8")
PY
```

**Done when**

```sh
scripts/check-all.sh --fast
scripts/check-all.sh --unity --playmode
(cd native && cargo rustc --release -p klang-ffi --crate-type cdylib --features verify-no-panic --config 'profile.release.panic="unwind"')
(cd native && cargo test -p klang-ffi)                                                       # 79 signatures, 41 struct sizes
# Render once at tag v02-abi10 to target/compat_abi10.wav, then here:
(cd native && cargo run --release -p klang-bench --example compat_session -- target/compat_base.wav && cmp target/compat_abi10.wav target/compat_base.wav)
```

## 3. Seams

Shared files call these. A track fills in its own module and never edits the caller. The shapes are fixed by G0; `Block` is `[f32; 64]`.

### 3.1 Native

A feature has two halves. The **audio half** sits in a `Seat` of `Parts` and is empty until the feature is used: an empty seat costs one branch per call and no memory. The **control half** is a field of `Features`. Both halves talk through `Desk` and through a message type that the track defines (`enum Message`).

| Module (new) | Owner | Audio side | Control side |
|---|---|---|---|
| `klang-core/src/field.rs` | G1 | `Field::add(bus, &Block, from: &[f32; 9], to: &[f32; 9])`, `settle(bus, &Route, &Params) -> Settled`, `decode(bus, &Rotation, &mut Stereo)`, `rank(voices: impl Iterator<Item = Ranked>)`, `Rotation::of(&Listener)` | `Soundfield::configure`, `set_table`, `latency_frames` |
| `klang-core/src/instances.rs` | G2 | none | `Instances::define_event`, `define_group`, `begin(&KlangInstanceDesc, Option<&KlangSpatialParams>, …) -> (u64, KlangAdmission)`, `stop`, `set_rtpcs`; called by the engine: `admit(&mut KlangVoiceCommand)` before a voice starts, `joined(member, voice)` after it, `observe(&KlangEvent)`, `update` |
| `klang-core/src/modulation.rs` | G2 | `Modulation::tick(now, &Params)`, `evaluate(slot, member, &Heard)`, `of(slot) -> VoiceMod`, `moved(slot, &KlangSpatialParams)`, `shape(voice, now, &mut [Block])` for audio-rate gain, `user_data(member)` | `Definitions::define_curve`, `define_rtpc`, `define_modulator` |
| `klang-core/src/hdr.rs` | G2 | `Window::observe(level_db)`, `step()`, `gain(hdr_db, level_db) -> (gain_db, knee)`, `follow(&Params)`, `covers(bus)`, `is_on()` | `Hdr::configure` |
| `klang-core/src/encoded.rs` | G3 | `Media::begin`, `feed(…) -> EncodedFeed` (a `resample::Feed` for voices and for music stems), `finish(now, &mut Outbox)` | `CODECS`: the codecs that are compiled in |
| `klang-core/src/worker.rs` | G3 | none | `Worker::spawn(&KlangStreamingConfig)`, `request`, `stop`; `Streaming::configure`, `create(…, Bytes)`, `hold(clip)` for clips whose bytes something still reads |
| `klang-core/src/paths.rs` | G4 | `PathStage::place`, `split(lane, voice, &mut Block) -> Option<Branch>`, `pan(lane, &Branch, &mut Stereo)`, `reset(lane)` | `Paths::update_portals`, `set_openness`, `set_voice_rooms`, `set_listener_room`, `paths_of(voice)`, `room_of(position, named)` |
| `klang-core/src/batch.rs`, `kernels.rs` | G5 | `Group::filters(&Kernels)`, `Lane8`, `Block8`, `FilterState8` | `Kernels::detect()`, once in `klang_engine_create` |
| `klang-core/src/live.rs` | G6 | `Recorder::start`, `lap(Stage)`, `record(&Pool, &Window, now, …)`; `voices(&Pool, &mut [KlangVoiceRecord]) -> usize` | `Live::configure`, `engine_stats`, `read_voices`; `stats(&Stats) -> KlangEngineStats` |
| `klang-core/src/seat.rs`, `parts.rs`, `stats.rs` | frozen | `Seat`, `Parts` (`install`, `apply`, `begin`, `finish`, `record`, `lap`), counters with one group per track | `Desk`: `post(messages)`, `install(…)`, `end_voice`, `living`, `slot`, `bus_chain`, `all_stats` |
| `klang-ffi/src/exports/<name>.rs` | see section 4 | | the 27 new functions, one file per header section; arguments are checked already |
| `klang-codec`, `klang-bake` | G3; `hrtf.rs` in `klang-bake` is G1's | | every dependency of all tracks is declared and locked |

- **Switching a feature on:** each module except `worker.rs` has `pub const CAPABILITIES: u32 = 0`. Raise your bits there. `klang_capabilities()`, the test in `klang-ffi` and the C# side follow.
- `KLANG_CAP_CODEC_*` come from `encoded::CODECS`, so a build without a codec does not claim it.
- `use x as _;` lines in `klang-codec` and `klang-bake` only keep unused dependencies from being reported. Remove each one when you use the crate.
- The panic proof cannot look through function pointers. That is why `Kernels` is an enum that is matched, not a table of pointers.

### 3.2 Unity

`KlangEngine.Features.cs` (frozen) declares hooks as `partial void`. Implement the ones you need in your own file; a call without a body is compiled away.

| File | Owner | Hooks and stubs |
|---|---|---|
| `KlangEngine.Soundfield.cs` | G1 | `StartSoundfield`, `UpdateSoundfield`, `StopSoundfield`; reads `KlangEngineConfig.soundfieldOrder` |
| `KlangEngine.Hdr.cs` | G2 | `StartHdr`, `UpdateHdr`, `StopHdr`; `IKlangHdr` |
| `KlangEngine.Modulation.cs` | G2 | `StartModulation`, `UploadModulation` (before the events), `DefineEvent(data)` (after loading and after each live edit), `UpdateModulation`, `StopModulation`, `OnInstanceEnded`; `LoadModulator`, `LoadParameters` for live edits |
| `KlangEngine.Media.cs` | G3 | `StartMedia` (before the first clip), `UpdateMedia`, `StopMedia`, `OnClipReady`, `OnClipReleased`, `OnStreamUnderrun`; reads `KlangEngineConfig.maxMediaStreams` |
| `KlangEngine.Portals.cs` | G4 | `StartPortals`, `UpdatePortals`, `StopPortals`, `OnInstanceAllocated(index)`, `OnVoiceStarted(slot)`; `IKlangPortals`; `RoomOf(index)`, which G2 puts into `NativeInstanceDesc.room` |
| `KlangEngine.Live.cs` | G6 | `StartLive`, `UpdateLive` (at the end of a frame), `StopLive`; the mode is `KlangSettings.liveLink` |
| `KlangSilentBackend.<Name>.cs` in `Runtime/Native/` | see section 4 | what the silent backend answers; raise the `…Capabilities` constant of the file if it makes good on a feature |
| `Editor/Baking/Media/KlangMediaBaker.cs` | G3 | `Bake(bank, compiled, folder, report)`, called between compiling a bank and writing it |

- `engine.Has(KlangAbi.KLANG_CAP_…)` tells whether the library has a feature. Without it, do what v0.1 did.
- `KlangCompiledBank.FormatVersion` is 2 for all of v0.2. Its new tables (`Shuffles`, `Routes`, `Modulators`, `Parameters`, `Hdr`, `PolyphonyGroups`, `Media`) are declared, written and read, but empty: G2 and G3 fill them. The limits of an event and `KlangBlendNode.linear` are compiled already. Do not raise the version again unless v0.2 has shipped.
- `KlangEventRules` refuses a `KlangShuffleNode` with "Klang cannot play a KlangShuffleNode" until G2 supports it.
- Unity writes every serialized field, so an asset of v0.1 gains the new lines **when it is next saved**. Opening and playing it changes nothing. "Saves without a diff" in 8.1 can only hold from the second save on.

### 3.3 Memory

The base with nothing switched on takes **12,333,654 bytes** (11.76 MiB) with 64 real voices, 27,896 more than v0.1. The gate for a v1.0 host is 12 MiB = 12,582,912 bytes, so **249,258 bytes** are left for everything that cannot wait for its first use:

| | Always there, at most | On first use, at most |
|---|---:|---:|
| G1 | 0 | 479,232: accumulators 73,728, decoder histories 368,640, two tables 36,864 |
| G2 | 65,536 for new entries in the parameter table | 1,376,256: rules and routes 786,432, curves 65,536, instances 524,288 |
| G3 | 0 | rings: see below; worker 131,072 |
| G4 | 0 | 147,456 |
| G5 | 65,536: 96 lanes × 512 = 49,152 at 64 real voices, plus alignment | 98,304 more at 256 real voices |
| G6 | 0 | 131,072 |
| Reserve for the merge | 118,186 | |

"First use" is the first `_define`, `_set_*` or `_update` call of the feature. Allocate there, on the control thread, and hand the block over with `Desk::install`.

**Open question for the coordinator.** SPEC_04 10.3 adds the new blocks to 7.2 MiB, but the base really takes 11.76 MiB. With everything on, 16 rings of 262,144 bytes and 64 real voices, the sum is 18,842,198 bytes (17.97 MiB), over the gate of 16 MiB. Either the gate moves to 18.5 MiB, or the default ring shrinks to 2^14 frames, which still covers the 15,135 frames of 4.3 and gives 16,745,046 bytes (15.97 MiB, 32,170 bytes to spare).

If a seam is too narrow: **stop, ask the coordinator with the exact signature you need, and go on with something else.** The coordinator changes it on `main` and tells all tracks. Do not work around it in someone else's file.

## 4. Who owns what

This list is the authority; the prose is not. `*` also matches `/`. **The longest matching pattern wins.** A `.meta` file belongs to whoever owns the file it describes. A file that no pattern matches, or that belongs to `G0`, is frozen: only the coordinator edits it.

```owners
G0 native/klang-spatial/Cargo.toml
G0 native/klang-codec/Cargo.toml
G0 native/klang-bake/src/main.rs
G0 native/klang-bake/src/lib.rs

G1 native/klang-spatial/*
G1 native/klang-core/src/field.rs
G1 native/klang-core/src/spatial_stage.rs
G1 native/klang-core/src/mixer.rs
G1 native/klang-ffi/src/exports/soundfield.rs
G1 native/klang-bake/src/hrtf*
G1 native/klang-bench/tests/n07_*
G1 Packages/com.kwanjoong.klang/Runtime/Engine/KlangEngine.Soundfield.cs
G1 Packages/com.kwanjoong.klang/Runtime/Native/KlangSilentBackend.Soundfield.cs
G1 Packages/com.kwanjoong.klang/Editor/Hrtf/*
G1 Packages/com.kwanjoong.klang/Tests/*/KlangV02Soundfield*

G2 native/klang-core/src/instances.rs
G2 native/klang-core/src/modulation.rs
G2 native/klang-core/src/hdr.rs
G2 native/klang-core/src/snapshots.rs
G2 native/klang-ffi/src/exports/admission.rs
G2 native/klang-ffi/src/exports/modulation.rs
G2 native/klang-bench/tests/n08_*
G2 native/klang-bench/tests/n11_*
G2 Packages/com.kwanjoong.klang/Runtime/Authoring/*
G2 Packages/com.kwanjoong.klang/Runtime/Engine/KlangEngine.Instances.cs
G2 Packages/com.kwanjoong.klang/Runtime/Engine/KlangEngine.Programs.cs
G2 Packages/com.kwanjoong.klang/Runtime/Engine/KlangEngine.Playback.cs
G2 Packages/com.kwanjoong.klang/Runtime/Engine/KlangEngine.Graph.cs
G2 Packages/com.kwanjoong.klang/Runtime/Engine/KlangEngine.Flush.cs
G2 Packages/com.kwanjoong.klang/Runtime/Engine/KlangEngine.Foley.cs
G2 Packages/com.kwanjoong.klang/Runtime/Engine/KlangEngine.Mixer.cs
G2 Packages/com.kwanjoong.klang/Runtime/Engine/KlangEngine.Hdr.cs
G2 Packages/com.kwanjoong.klang/Runtime/Engine/KlangEngine.Modulation.cs
G2 Packages/com.kwanjoong.klang/Runtime/Engine/KlangEvent*.cs
G2 Packages/com.kwanjoong.klang/Runtime/Engine/KlangInstance.cs
G2 Packages/com.kwanjoong.klang/Runtime/Engine/KlangMixerData.cs
G2 Packages/com.kwanjoong.klang/Runtime/Native/KlangSilentBackend.Admission.cs
G2 Packages/com.kwanjoong.klang/Editor/Baking/*
G2 Packages/com.kwanjoong.klang/Editor/Cli/*
G2 Packages/com.kwanjoong.klang/Tests/EditMode/KlangAuthoringTests.cs
G2 Packages/com.kwanjoong.klang/Tests/EditMode/KlangBankPlaybackTests.cs
G2 Packages/com.kwanjoong.klang/Tests/EditMode/KlangEngineLifecycleTests.cs
G2 Packages/com.kwanjoong.klang/Tests/*/KlangV02Events*

G3 native/klang-codec/*
G3 native/klang-bake/src/encode*
G3 native/klang-core/src/encoded.rs
G3 native/klang-core/src/worker.rs
G3 native/klang-core/src/clip.rs
G3 native/klang-core/src/store.rs
G3 native/klang-core/src/stream.rs
G3 native/klang-core/src/music_player.rs
G3 native/klang-ffi/src/exports/media.rs
G3 native/klang-bench/tests/n10_*
G3 Packages/com.kwanjoong.klang/Runtime/Loading/*
G3 Packages/com.kwanjoong.klang/Runtime/Authoring/KlangMedia*
G3 Packages/com.kwanjoong.klang/Runtime/Engine/KlangClipStore.cs
G3 Packages/com.kwanjoong.klang/Runtime/Engine/KlangEngine.Loading.cs
G3 Packages/com.kwanjoong.klang/Runtime/Engine/KlangEngine.Media.cs
G3 Packages/com.kwanjoong.klang/Runtime/Native/KlangSilentBackend.Media.cs
G3 Packages/com.kwanjoong.klang/Runtime.Addressables/*
G3 Packages/com.kwanjoong.klang/Runtime.UniTask/*
G3 Packages/com.kwanjoong.klang/Editor/Baking/Media/*
G3 Packages/com.kwanjoong.klang/Editor/Baking/KlangBankBuildProcessor.cs
G3 Packages/com.kwanjoong.klang/Editor/Tools~/*
G3 Packages/com.kwanjoong.klang/Tests/*/KlangV02Media*

G4 native/klang-spatial/src/portals.rs
G4 native/klang-spatial/src/propagation.rs
G4 native/klang-spatial/tests/portals.rs
G4 native/klang-core/src/paths.rs
G4 native/klang-ffi/src/exports/portals.rs
G4 native/klang-bench/tests/n12_*
G4 Packages/com.kwanjoong.klang/Runtime/Acoustics/*
G4 Packages/com.kwanjoong.klang/Runtime/Components/*
G4 Packages/com.kwanjoong.klang/Runtime/Engine/KlangEngine.Acoustics.cs
G4 Packages/com.kwanjoong.klang/Runtime/Engine/KlangEngine.Portals.cs
G4 Packages/com.kwanjoong.klang/Runtime/Native/KlangSilentBackend.Portals.cs
G4 Packages/com.kwanjoong.klang/Editor/Portals/*
G4 Packages/com.kwanjoong.klang/Tests/EditMode/KlangAcousticsAndComponentsTests.cs
G4 Packages/com.kwanjoong.klang/Tests/*/KlangV02Portal*

G5 native/klang-core/src/batch.rs
G5 native/klang-core/src/kernels.rs
G5 native/klang-core/src/lane.rs
G5 native/klang-core/src/pool.rs
G5 native/klang-core/src/voice.rs
G5 native/klang-core/src/resample.rs
G5 native/klang-core/src/source.rs
G5 native/klang-bench/src/*
G5 native/klang-bench/tests/n09_*
G5 Packages/com.kwanjoong.klang/Runtime/Engine/KlangEngineConfig.cs
G5 Packages/com.kwanjoong.klang/Tests/*/KlangV02Voices*

G6 native/klang-core/src/live.rs
G6 native/klang-ffi/src/exports/live.rs
G6 Packages/com.kwanjoong.klang/Runtime/LiveLink/*
G6 Packages/com.kwanjoong.klang/Runtime/Engine/KlangEngine.Telemetry.cs
G6 Packages/com.kwanjoong.klang/Runtime/Engine/KlangEngine.Live.cs
G6 Packages/com.kwanjoong.klang/Runtime/Engine/KlangTelemetryTypes.cs
G6 Packages/com.kwanjoong.klang/Runtime/Native/KlangSilentBackend.Live.cs
G6 Packages/com.kwanjoong.klang/Editor/Studio/*
G6 Packages/com.kwanjoong.klang/Tests/EditMode/KlangStudioEditorTests.cs
G6 Packages/com.kwanjoong.klang/Tests/*/KlangV02Live*
G6 Packages/com.kwanjoong.klang/Tests/*/KlangV02Studio*
```

**Frozen after G0**, among others: `klang.h`, `abi.rs`, `defaults.rs`, `valid.rs`, `engine.rs`, `control.rs`, `master.rs`, `graph.rs`, `events.rs`, `stats.rs`, `parts.rs`, `seat.rs`, `dsp.rs`, `sync.rs`, `rt.rs`, `engine_tests.rs`, the v1.0 exports and `tests.rs` in `klang-ffi/src/`, `klang-ffi/src/exports/mod.rs`, `klang-unity-plugin`, every `Cargo.toml` and `Cargo.lock`, `Runtime/Core/`, `Runtime/Native/`, `Runtime/Output/`, `Runtime/Plugins/`, the files of `Runtime/Engine/` that the list does not name (such as `KlangEngine.Features.cs` with the hooks and `KlangEngine.Editing.cs`, which Studio uses for live edits), the shared Play Mode gates in `Tests/PlayMode/`, `Tests/EditMode/KlangPlayModeCycleTests.cs`, `Tests/EditMode/KlangV02BaseTests.cs`, every `.asmdef` file (the test assemblies already refer to LiveLink, Addressables and UniTask), `package.json`, `unity-test-project/`, `scripts/`, `docs/`, `README*`, `CHANGELOG.md`, `Third-Party Notices.txt`.

Check a branch, from its root (replace `G1`):

```bash
python3 - G1 <<'PY'
import fnmatch, pathlib, re, subprocess, sys
track = sys.argv[1]
text = pathlib.Path("docs/ROADMAP_V02_SWARM.md").read_text(encoding="utf-8")
rules = [line.split(maxsplit=1) for line in re.search(r"```owners\n(.*?)```", text, re.S).group(1).splitlines() if line.strip()]
def owner(path):
    path = path.removesuffix(".meta")
    hits = [(len(p), t) for t, p in rules if fnmatch.fnmatchcase(path, p) or p == path + "/*"]
    return max(hits)[1] if hits else "frozen"
git = lambda *a: subprocess.run(["git", *a], check=True, capture_output=True, text=True).stdout.split("\0")
base = git("merge-base", "main", "HEAD")[0].strip()
files = {f for f in git("diff", "-z", "--name-only", base) + git("ls-files", "-z", "-o", "--exclude-standard") if f}
bad = sorted(f"{owner(f):7} {f}" for f in files if owner(f) != track)
print("\n".join(bad) or f"{track}: {len(files)} files, all owned")
sys.exit(bool(bad))
PY
```

## 5. Tracks

Each brief lists what to build, in order, and what must be true at the end. All of section 6 applies as well.

### G1 Soundfield and HRTF

1. `klang-spatial`: harmonics, encoder, rotation, both table builders, decoder (2.1 to 2.4). No engine code yet; N7.1 and N7.2 can pass here.
2. `field.rs`: accumulators, late decoding along the bus graph, one-quantum forwarding rules (2.5).
3. `spatial_stage.rs`: routing, the 8 direct voices with matched delay, the 20 ms crossfade, 3D reflections.
4. `klang-bake hrtf` and `Editor/Hrtf/` import (2.7).
5. Render the listening files of 11.3: circle, elevation, head turn, crossfade, both orders, against direct HRTF.

```sh
cd native
cargo test --release -p klang-spatial
cargo test --release -p klang-bench --test n07_soundfield -- --nocapture --test-threads=1
```

Watch for: the mirror signs in 2.1, the delay `D₀` in *both* paths, and rotation of the world (transpose) instead of the head.

### G2 Events, HDR, modulation

1. `instances.rs` with the decision table and the four steal policies (3.2). Table-driven tests first.
2. `hdr.rs` (3.4) and the HDR parameters in `snapshots.rs`.
3. `modulation.rs`: curves, RTPC seek, LFO, random, envelope, routes (5.4 to 5.7).
4. C#: `Play` goes through `klang_instance_begin`, falls back to the C# rules without the capability bit, and maps refusals to `KlangError` (8.1).
5. Authoring: Shuffle, modulators, parameters, limits, HDR; compiler, JSON, validator, CLI. Old assets must save without a diff.

```sh
(cd native && cargo test --release -p klang-bench --test n08_admission --test n11_modulation -- --nocapture --test-threads=1)
scripts/check-all.sh --unity --playmode
```

Watch for: refusals must not start the cooldown; loops are never culled; pitch routes run for virtual voices every quantum.

### G3 Codecs, streams, loading

1. `klang-codec`: ADPCM encoder and decoder, Vorbis and Opus wrappers with seek and pre-roll, fuzz targets (4.2, 4.5).
2. `worker.rs`, `encoded.rs`: rings, head cache, loops, seek, virtual return, underrun (4.3, 4.4). Music stems use the same feed.
3. `klang-bake encode`, `Editor/Baking/Media/`: per-clip storage, `Auto` with the 25 dB check, one blob per bank (4.1, 8.2).
4. `Runtime/Loading/`, Addressables and UniTask assemblies (8.3).

```sh
(cd native && cargo test --release -p klang-codec)
(cd native && cargo test --release -p klang-bench --test n10_streams -- --nocapture --test-threads=1)
scripts/check-all.sh --unity --playmode
# U9.3: copy unity-test-project to a temporary folder four times (none, Addressables, UniTask, both) and compile each.
# scripts/build-native.sh --tools also builds klang-bake into Editor/Tools~/<platform>/.
# Do not edit unity-test-project/Packages/manifest.json in the branch.
```

Watch for: the audio thread never wakes the worker; borrowed `TextAsset` bytes live until `CLIP_RELEASED`; Opus pre-roll after every seek.

### G4 Portals and diffraction

1. `portals.rs`: Dijkstra, taut string, Fresnel losses, openness, shelf fit (6.2 to 6.4). Port the numbers of the spec into tests.
2. `paths.rs`: rooms per voice, two paths, doorway blend and room switch, apparent source, state for `klang_voice_get_paths` (6.5).
3. Unity: `KlangPortal`, room ids, `KlangRoomTracker`, `Editor/Portals/` handles and gizmos (8.4).
4. Render door walks and an opening door for the listeners.

```sh
(cd native && cargo test --release -p klang-spatial --test portals)
(cd native && cargo test --release -p klang-bench --test n12_portals -- --nocapture --test-threads=1)
scripts/check-all.sh --unity --playmode
```

Watch for: the room must switch exactly at the plane of the door (6.5), the illuminated branch of A(N), portals with openness 0 in the graph, and jumps when the best route changes.

### G5 SIMD voice batches

1. A benchmark scene for N9.3 in `klang-bench`, and today's numbers from it.
2. `batch.rs`, `kernels.rs`: `Lane8`, pack, filters, shelf, unpack, dispatch (7).
3. Move `lane.rs` and `pool.rs` onto groups. Keep the scalar path for 1 or 2 lanes and as the reference.
4. Raise the limit to 256 real voices for minor ≥ 1. Leave the default at 64.
5. Run N9.4 on an x86-64 machine if there is one, else report "not run".

```sh
(cd native && cargo test --release -p klang-bench --test n09_simd -- --nocapture --test-threads=1)
for simd in scalar portable; do (cd native && KLANG_SIMD=$simd cargo test --release -p klang-core); done
(cd native && cargo test --release -p klang-core --target x86_64-apple-darwin)   # bit identity under Rosetta, not speed
```

Watch for: denormals in idle lanes, no `mul_add`, and a voice that changes group in the middle of a fade.

### G6 LiveLink and Studio

1. `live.rs`: stage times and voice records behind the flags (9.3).
2. `Runtime/LiveLink/`: server, handshake, frames, overrides, revert timer, beacon (9.1 to 9.4). Test it against a loopback client in EditMode, before any other track is ready: the silent backend supplies data.
3. Studio: device picker, remote source for profiler, mixer and events, override list with *Write to assets* (9.5).
4. Studio editors for the new authoring types of 8.1: Shuffle, modulators, parameters, limits, HDR card, media rules. Use the types only; their compilation belongs to G2 and G3.
5. Screenshots of all tabs in both themes.

```sh
scripts/check-all.sh --unity --playmode
# U11 in a development player, then the same search on a release player:
grep -rl "Klang.LiveLink" <release build folder> && echo "FAIL: LiveLink is in the release build"
```

Watch for: comparing the secret in constant time, length checks before reading, and nothing written to assets without the click.

## 6. Rules for every track

1. Branch from tag `v02-base`, one worktree per track. **Never push**; the coordinator merges.
2. Stay inside your list. Run the ownership check before every commit and paste its last line into the report.
3. The real-time rules of `SPEC_01` 1.1 hold for all code the render call can reach. New features are off until configured.
4. Before reporting: the track's gates, plus

   ```sh
   scripts/check-all.sh --fast
   (cd native && cargo rustc --release -p klang-ffi --crate-type cdylib --features verify-no-panic --config 'profile.release.panic="unwind"')
   git diff --check v02-base
   ```

5. **Timing gates and shared machines.** Six workers compile at the same time, and times measured then are not reliable: the prototypes for SPEC_04 saw a load average of 57 to 69. Workers report ratios from interleaved runs plus the load average. The binding run of every limit in µs happens in G7, on an idle machine, one test at a time.
6. Report per gate: passed with output, failed with output, or **not run** with the reason. An agent never claims a listening result.
7. New dependencies, licence notices, documentation and changelog lines go into the report as text. The coordinator applies them.

### Dispatch text

```
Build track <G?> of docs/ROADMAP_V02_SWARM.md in this worktree, branched from tag v02-base.
Read: AGENTS.md, SPEC_04 sections <from the table>, ROADMAP sections 3 to 6.
You own exactly the files listed for <G?> in the owners block. Everything else is read-only.
Definition of done: gates <from the table>, the commands of your track, the rules in section 6.
If a seam is too narrow or the spec is wrong: ask, with the exact change you need. Do not work around it.
Commit locally, do not push. Report every gate as passed, failed or not run, with output.
```

## 7. Merge order

| Order | Track | Why here |
|---|---|---|
| 1 | G4 | Mostly new files; adds the per-path state the others read |
| 2 | G3 | New sources behind the existing `Feed` trait |
| 3 | G2 | Changes how events start; needs G3's levels for encoded clips |
| 4 | G1 | Moves spatial output from stereo to the field |
| 5 | G5 | Restructures the render loop. Last in native code, so that it is tuned against the final set of stages |
| 6 | G6 | Shows what the others produce |

The order limits risk, it is not a dependency: every track builds and tests alone on `v02-base`. After each merge, run `--fast`, the panic proof, and the gate tests of all tracks merged so far. A failure goes back to the track that was merged last. If a branch is late, skip it; only G5 and G6 should wait for G1.

## 8. G7: close-out (coordinator or one worker)

- [ ] N1 to N12 with every feature on, idle machine, one after the other. Then U1 to U12.
- [ ] N7.6: `compat_session` at `v02-abi10` against the merged build.
- [ ] CPU table of 10.1 replaced by measured values. If 128 voices miss 800 µs, the default stays at 64 real voices and the documents say so. The gate does not move.
- [ ] Decide the default number of real voices from the measurements, and order 1 or 2 on mobile and `direct_voices` from the listening results.
- [ ] Notices for `unsafe-libopus`, `ogg`, `lewton`, `sofar`, `vorbis_rs`; versions 0.2.0-preview.1; changelog; samples for portals, HDR and streaming.
- [ ] `COMPETITIVE_MATRIX.md` section 5, `MIGRATING_FROM_FMOD_WWISE.md` and both READMEs: only what a passed gate supports.
- [ ] Listening session (11.3) with people. Until then the sentence "not yet confirmed by listening tests" stays in the release notes.
