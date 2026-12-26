<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/klang-header-dark.svg" />
  <source media="(prefers-color-scheme: light)" srcset="docs/images/klang-header-light.svg" />
  <img src="docs/images/klang-header-light.svg" alt="klang — Open-source native Rust audio middleware for Unity" width="100%" />
</picture>

<p>
  <a href="https://openupm.com/packages/com.kwanjoong.klang/"><img src="https://img.shields.io/npm/v/com.kwanjoong.klang?label=OpenUPM&registry_uri=https://package.openupm.com&style=flat-square&color=d9381e" alt="OpenUPM" /></a>
  <a href="https://github.com/kwan3854/Unity-Klang/releases"><img src="https://img.shields.io/github/v/release/kwan3854/Unity-Klang?include_prereleases&style=flat-square&color=18181b" alt="GitHub Release" /></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/License-MIT-52525b?style=flat-square" alt="MIT License" /></a>
  <a href="Packages/com.kwanjoong.klang/package.json"><img src="https://img.shields.io/badge/Unity-6%2B%20%7C%207%20CoreCLR%20Ready-18181b?style=flat-square" alt="Unity 6+ & 7 CoreCLR Ready" /></a>
</p>

<p>
  <b>English</b> · <a href="README-KR.md">한국어</a> &nbsp;·&nbsp;
  <a href="#install-openupm--upm">Install</a> ·
  <a href="#klang-studio--built-in-unity-daw">Klang Studio</a> ·
  <a href="#benchmarks">Benchmarks</a> ·
  <a href="#unity-6--unity-7-coreclr-readiness">Unity 7 &amp; CoreCLR</a> ·
  <a href="docs/QUICKSTART.md">Quickstart</a> ·
  <a href="docs/MIGRATING_FROM_FMOD_WWISE.md">From FMOD / Wwise</a>
</p>

---

## Why "Klang"?

In German, ***Klang*** doesn't mean bare noise (*Geräusch*) or a clinical test tone (*Ton*). It means **resonant timbre** — a living sound carrying its overtones, its body, and the room it rings inside.

And in English? Say it out loud: ***"clang!"*** — the unmistakable ring of a wooden mallet whacking an enamel cooking pot.

Klang started while building a chaotic physics co-op game where every object could whack, scrape, splash, or tumble into every other object. We hit the classic Unity audio wall: Unity's built-in audio stutters whenever C# GC breathes, static sample banks turn physics sandboxes into repetitive loop soup, and commercial middleware locks your team into closed-source external desktop apps, binary `.bank` merge conflicts, and revenue-tiered licensing.

So instead of bolting on a tiny Foley hack, we built the **entire audio middleware stack** from the ground up — in **Rust**, wired straight into **Unity** with a built-in DAW, MIT licensed, forever free.

---

## Not Just Foley — A Complete Game Audio Engine

Klang replaces your entire sound stack for indie, AA, and systems-heavy games, while bringing physical synthesis that FMOD and Wwise don't even ship out of the box:

| Pillar | What Klang Gives Your Game | Status |
|---|---|---|
| **Event & Voice Engine** | **512 virtual / 64–128 real voices**, priority-based voice stealing, anti-aliased resampling, deterministic 64-frame quantum rendering, explicit `KlangResult<T>` zero-alloc `readonly struct` API | **v0.1.0 Live** (`v0.2.0`: Shuffle/Switch/Blend, Cooldown, HDR Audio) |
| **Hierarchical Mixer & FX Rack** | Unlimited bus trees, sends/returns, sidechain ducking, smooth snapshot interpolation, RTPC parameter automation, **10 built-in DSP effects** (Parametric EQ, Compressor, FDN-8 Reverb, Delay, Tape Saturator, Radio, 8× True-Peak Limiter) | **v0.1.0 Live** |
| **Interactive Music Engine** | Sample-accurate beat/bar/marker clock (**0 samples drift over 1 hour**), multi-stem mixing, quantized transitions (next beat/bar/marker), bridge segments, stingers | **v0.1.0 Live** (`v0.2.0`: Opus / Vorbis / ADPCM disk streaming) |
| **Raytraced 3D Spatial Audio** | Binaural HRTF panning, Doppler, **Burst 61-ray scene scanner (`22.1 µs` p95)**, live occlusion & transmission, 6 early reflections, automatic room-size reverb | **v0.1.0 Live** (`v0.2.0`: Ambisonics soundfield & Room/Portal diffraction) |
| **Physical Procedural Foley** | **16 × 16 material-pair modal resonator matrix** × 6 surface modifiers (dry, wet, gravel, grass, snow, dust), continuous scrape/creak friction, fluid/wind synths, formant gibberish speech, IK footsteps | **v0.1.0 Live** |
| **Proximity Voice Chat DSP** | Lock-free SPSC mono PCM stream ingestion, clean/radio/tin-can FX with squelch, pitch telemetry, routed through the exact same 3D acoustic world | **v0.1.0 Live** |
| **Klang Studio (In-Editor DAW)** | 5-tab UI Toolkit studio right inside Unity (`Window → Klang → Klang Studio`) + live 3D Scene View acoustic overlay. Assets live as **Git-diffable ScriptableObjects** baked cleanly to `.klangbank` | **v0.1.0 Live** (`v0.2.0`: LiveLink player remote profiler) |

---

## Architecture

Unity's managed runtime never touches the real-time audio callback. C# sends lock-free value-type commands over a flat C ABI; Rust renders everything on the native C++ mixer thread with **zero allocations** and a **linker-verified panic-free binary**.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/arch-dark.svg" />
  <source media="(prefers-color-scheme: light)" srcset="docs/images/arch-light.svg" />
  <img src="docs/images/arch-light.svg" alt="Unity-Klang Full-Stack Architecture" width="100%" />
</picture>

---

## Klang Studio — Built-in Unity DAW

No external desktop app. No switching windows to export opaque `.bank` blobs. Open `Window → Klang → Klang Studio` and author events, sculpt physical materials, mix buses, arrange interactive music, and inspect live 3D sound rays without leaving Unity.

<table>
  <tr>
    <td width="50%">
      <img src="docs/images/studio-events.png" alt="Klang Studio — Events Editor" width="100%" /><br />
      <b>1. Event Graph &amp; Live Parameters</b> — Blend/Random/Timeline layers, per-layer gain/pitch/probability, instant A/B loudness-matched audition.
    </td>
    <td width="50%">
      <img src="docs/images/studio-materials.png" alt="Klang Studio — 16x16 Physical Material Matrix" width="100%" /><br />
      <b>2. 16×16 Material Foley Matrix</b> — Click any striker × target cell across 6 surfaces to audition; hold <code>S</code> to scrape; sculpt modal peaks live.
    </td>
  </tr>
  <tr>
    <td width="50%">
      <img src="docs/images/studio-mixer.png" alt="Klang Studio — Mixer &amp; FX Rack" width="100%" /><br />
      <b>3. Hierarchical Mixer, Snapshots &amp; Ducking</b> — Peak/RMS/LUFS meters, visual EQ &amp; compressor curves, sidechain ducking rules, live snapshot blending.
    </td>
    <td width="50%">
      <img src="docs/images/studio-music.png" alt="Klang Studio — Interactive Music" width="100%" /><br />
      <b>4. Sample-Accurate Interactive Music</b> — Multi-stem waveforms, BPM/bar clock, quantized transition rules with bridges and stingers.
    </td>
  </tr>
  <tr>
    <td width="50%">
      <img src="docs/images/studio-profiler.png" alt="Klang Studio — Real-Time Profiler" width="100%" /><br />
      <b>5. Real-Time DSP Profiler</b> — Block timing p50/p95/p99 against the 800 µs budget, voice table with Pick-in-Scene, GC-safe indicator, 60 s JSON capture.
    </td>
    <td width="50%">
      <img src="docs/images/studio-scene-overlay.png" alt="Klang Studio — 3D Acoustic Scene Overlay" width="100%" /><br />
      <b>6. 3D Acoustic Scene View Overlay</b> — Live occlusion paths (clear/partial/blocked), 6 room-estimation rays, and acoustic zone wireframes right in the Scene view.
    </td>
  </tr>
</table>

---

## Benchmarks

Every number below is measured by automated release-mode test harnesses (`klang-bench` & Unity PlayMode gates) on Apple M4 Max at **48 kHz / 256-frame buffers (5.33 ms real-time period)**.

### 1. Immune to Unity C# GC Pauses (0 / 10 Dropouts)

Attach *even one* managed `OnAudioFilterRead` component anywhere in a Unity project and Unity's mixer thread joins the managed runtime — freezing audio whenever a full GC fires. Klang renders entirely inside a preloaded native mixer plug-in (`libaudioplugin_klang`), keeping audio uninterrupted even across a **2.59-second stop-the-world GC pause**.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/bench-gc-dark.svg" />
  <source media="(prefers-color-scheme: light)" srcset="docs/images/bench-gc-light.svg" />
  <img src="docs/images/bench-gc-light.svg" alt="Unity GC Immunity Benchmark" width="100%" />
</picture>

### 2. Rust SIMD Core — 7% of One Core for 512 Voices

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/bench-cpu-dark.svg" />
  <source media="(prefers-color-scheme: light)" srcset="docs/images/bench-cpu-light.svg" />
  <img src="docs/images/bench-cpu-light.svg" alt="Rust DSP Core CPU and Memory Benchmarks" width="100%" />
</picture>

<details>
<summary><b>Verification Gates &amp; Reproducibility (N1–N6, U1–U7)</b></summary>

- **N1 Zero-Alloc**: `0` heap allocations across `10,000` render callbacks with `1,706` voice steals active (`cargo test --release -p klang-bench n1_`).
- **N2 Latency**: `512` logical / `64` real voices + 8 EQs + FDN-8 reverb + master limiter → **p50 `371 µs`**, **p99 `451 µs` CPU (`461 µs` wall)** with the live synths and spatial audio (`cargo test --release -p klang-bench n2_ -- --nocapture`).
- **N3 Quantum Determinism**: Bit-identical output over `4,833,280` frames across block sizes `1, 64, 255, 256, 1024, 4096`.
- **N4 Hostile Fuzzing**: `331,659` hostile C ABI calls + `792,000` debug-overflow calls → `0` panics, `0` NaNs.
- **N5 True-Peak Ceiling**: `-0.379 dBTP` worst case (64× full-scale white noise), verified by an independent 32× sinc oversampler.
- **N6 Click-Free Edits**: Zero zipper/discontinuity clicks across abrupt starts, stops, steals, seeks, snapshots, and EQ sweeps.
- **No-Panic Link Proof**: `cargo rustc --release -p klang-ffi --crate-type cdylib --features verify-no-panic` links with exit `0` — mathematically proving zero panic branches remain in the compiled DSP binary.

</details>

---

## Unity 6 & Unity 7 (CoreCLR) Readiness

Klang is designed for **modern Unity today and tomorrow** — not bolted onto deprecated Mono hacks:

- **Pure Blittable C ABI (`klang.h`)**: Every struct across the managed↔native boundary is sequential value-type data (`#[repr(C)]` ↔ `[StructLayout(LayoutKind.Sequential)]`) with zero GC-pinned managed objects, zero Mono internals, and zero managed audio callbacks.
- **CoreCLR Ready (Unity 7)**: As Unity migrates from Mono/IL2CPP to **CoreCLR (.NET)**, blittable P/Invoke gets *faster* (and opens zero-overhead `[SuppressGCTransition]` / `[LibraryImport]` paths). More importantly, while CoreCLR's GC drastically lowers pause times, Gen2/LOH stop-the-world pauses still exist — so Klang's native mixer thread stays out of the collector's reach. Gate U4 measured **`0/10` dropouts on Mono (Editor and player) and on CoreCLR (Unity 7000.0.0b2 Editor)**; IL2CPP uses the same path and has not been measured yet.
- **Forward-Looking Editor & Jobs Stack**: `Klang Studio` is 100% **UI Toolkit** (zero legacy IMGUI), telemetry uses `ProfilerRecorder` (identical across Mono/IL2CPP/CoreCLR), and output drivers sit behind a clean native render interface (`klang_engine_render_interleaved_f32`) for effortless future Unity Audio backend adoption.

---

## Install (OpenUPM & UPM)

> **Tested so far:** macOS on Apple silicon, in the Editor and in a Mono player. Windows, Linux, mobile and IL2CPP have not been run yet.

Unity **6000.0+** (Unity 6 & future Unity 7 CoreCLR). Releases follow strict **Semantic Versioning (`vMAJOR.MINOR.PATCH`)** with signed Git tags and automated GitHub Release tarballs.

### Option 1: OpenUPM CLI *(Recommended)*

```bash
openupm add com.kwanjoong.klang
```

<details>
<summary>Or add OpenUPM directly to <code>Packages/manifest.json</code></summary>

```json
{
  "scopedRegistries": [
    {
      "name": "package.openupm.com",
      "url": "https://package.openupm.com",
      "scopes": ["com.kwanjoong.klang"]
    }
  ],
  "dependencies": {
    "com.kwanjoong.klang": "0.1.0"
  }
}
```

</details>

### Option 2: Unity Package Manager (Git URL — Pinned Release Tag)

In **Window → Package Manager → `+` → Add package from git URL**:

```text
https://github.com/kwan3854/Unity-Klang.git?path=/Packages/com.kwanjoong.klang#v0.1.0
```

> **Tip:** Always pin a release tag (`#v0.1.0`) in production projects so upgrades are explicit and reproducible. See [OpenUPM & Release Guide](docs/OPENUPM_RELEASE.md) for registry publishing details.

---

## Quickstart (Zero-Alloc C#)

Klang uses pre-hashed value-type `KlangId` keys and its own zero-alloc `readonly struct KlangResult<T>` (zero collision with `NOPE` / `Result<T>`) — **zero string lookups, zero exceptions, zero GC allocations** on your gameplay hot path. `KlangRuntimeHost.Engine` starts the engine and implements all three interfaces below; the [Quickstart](docs/QUICKSTART.md) sets up its bank.

```csharp
using Klang;
using UnityEngine;

public sealed class KitchenAudio
{
    private static readonly KlangId PotHit     = KlangId.From("Foley/Pot/Hit");
    private static readonly KlangId MusicFight = KlangId.From("Music/Combat");

    // 1. Play any authored event in 3D space (0 B managed allocation)
    public KlangResult PlayEvent(IKlangEngine engine, Vector3 worldPos, out KlangHandle voice)
    {
        var res = engine.Play(new KlangPlayRequest(PotHit).At(worldPos));
        return res.TryGetValue(out voice) ? KlangResult.Ok : KlangResult.Fail(res.Error);
    }

    // 2. Or trigger physics-driven material resonance directly (no sample needed!)
    public void OnMalletBonkPot(IKlangFoley foley, Vector3 hitPos, float speed)
    {
        foley.Strike(new KlangImpact(
            striker: KlangMaterialKind.WoodHard,
            target:  KlangMaterialKind.EnamelPot,
            position: hitPos,
            normalSpeed: speed,
            effectiveMass: 0.5f,
            modifier: KlangSurfaceModifier.Dry));
    }

    // 3. Queue a beat-synced interactive music transition (0-sample drift)
    public void EnterCombat(IKlangMusic music)
    {
        music.TransitionTo(MusicFight, KlangQuantize.NextBar);
    }
}
```

---

## How Klang Compares

| Feature | Unity Audio | FMOD Studio | Wwise | **Unity-Klang** |
|---|:---:|:---:|:---:|:---:|
| License & Royalties | Bundled | Commercial tiers | Commercial tiers | **MIT · Free forever** |
| External Desktop Authoring App | None | Required | Required | **Built into Unity (UI Toolkit)** |
| Git-Friendly Text Assets | Partial | Binary banks | XML + Binary | **Native ScriptableObjects** |
| GC-Immune Audio Thread | Managed hooks stall | Yes | Yes | **Yes (`0/10` dropouts)** |
| Built-in Physical Foley & Modal Synth | No | No | Plug-in / Paid | **Built-in (16×16 Matrix)** |
| Raytraced 3D Acoustics + Occlusion | 3rd-party | 3rd-party | Reflect (Paid) | **Built-in (Burst 61-ray)** |
| Interactive Multi-Stem Music | Manual | Yes | Yes | **Built-in (0-sample drift)** |

Full trade-off breakdown → [Competitive Matrix](docs/COMPETITIVE_MATRIX.md) · [Migrating from FMOD / Wwise](docs/MIGRATING_FROM_FMOD_WWISE.md)

---

## Roadmap

- **`v0.1.0` (Current Release Integration)**: Complete 52-export Rust DSP core, live modal/friction/fluid/gibberish synths, HRTF + early reflections, unified preloaded `libaudioplugin_klang`, 5-tab `Klang Studio` DAW, Burst 61-ray acoustic scanner, `.klangbank` baking & CLI, 57 CC0 Foley Playground WAVs.
- **`v0.2.0` (Commercial-Grade Upgrade — [SPEC 04](docs/SPEC_04_COMMERCIAL_UPGRADE.md))**:
  1. **Ambisonics 3D Soundfield Bus** → single shared HRTF decode (`7.9×` less CPU on 64 spatial voices, `128` real voices in `0.8 ms`)
  2. **Event Polyphony, Cooldowns & HDR Audio** (dynamic priority windowing)
  3. **Opus / Vorbis / ADPCM Async Disk Streaming** (`unsafe-libopus` `390×` real-time)
  4. **Shuffle / Switch / Blend Containers + RTPC Seek & LFO Modulation**
  5. **Room & Portal Acoustic Diffraction** (sound bends around doorways cleanly)
  6. **SIMD SoA Voice Batching + Addressables / UniTask Bank Loading**
  7. **LiveLink Remote Profiler** (connect Klang Studio directly to built standalone & mobile players)

---

## Documentation

- [Quickstart Guide](docs/QUICKSTART.md) — First sound, offline WAV rendering, and Unity setup
- [Architecture Overview](docs/ARCHITECTURE_OVERVIEW.md) — Threading model, memory budget, and native ABI
- [Migrating from FMOD or Wwise](docs/MIGRATING_FROM_FMOD_WWISE.md) — Concept map & GC audio-thread audit checklist
- [OpenUPM & Semantic Release Guide](docs/OPENUPM_RELEASE.md) — Versioning, tagging, and package publishing
- [Foley Playground Sample](Packages/com.kwanjoong.klang/Samples~/FoleyPlayground/README.md) — Interactive demo scripts & 57 CC0 WAVs
- [Changelog](CHANGELOG.md) · [Contributing](CONTRIBUTING.md) · [Third-Party Notices](Third-Party%20Notices.txt)

---

## License

Code, shaders, and Studio tools are licensed under the **[MIT License](LICENSE)**.  
Original Foley Playground audio files are dedicated to the public domain under **[CC0-1.0](Packages/com.kwanjoong.klang/Samples~/FoleyPlayground/Audio/CORPUS_MANIFEST.json)**.
