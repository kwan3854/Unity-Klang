# Unity-Klang

**Physical Foley and spatial audio for Unity 6** · [MIT](LICENSE) · `com.kwanjoong.klang` · `0.1.0-preview.1`

**English** · [한국어](README-KR.md) | [Quickstart](docs/QUICKSTART.md) · [Foley Playground](Packages/com.kwanjoong.klang/Samples~/FoleyPlayground/README.md) · [From FMOD or Wwise](docs/MIGRATING_FROM_FMOD_WWISE.md) · [Architecture](docs/ARCHITECTURE_OVERVIEW.md)

Strike an [enamel pot](Packages/com.kwanjoong.klang/Samples~/FoleyPlayground/Audio/hit_enamel_pot_01.wav), then a [hard hat](Packages/com.kwanjoong.klang/Samples~/FoleyPlayground/Audio/hit_hard_hat_01.wav). Keep the mallet and the swing. Change the target material and Klang changes the attack, pitch and decay. Walk through a doorway and the same sound picks up a different room.

Klang pairs a real-time Rust SIMD core with Unity assets you can review in Git. Its native mixer design keeps audio rendering off the managed runtime during GC. No proprietary desktop app to build `.bank` files, no revenue cap and no Klang royalties.

> **Source preview.** Try the [offline renderer](docs/QUICKSTART.md) today or listen to the [57 CC0 WAVs](Packages/com.kwanjoong.klang/Samples~/FoleyPlayground/Audio/CORPUS_MANIFEST.json) generated for the playground. The preview includes C# contracts and asset types. A complete Unity playback host, integrated mixer plug-in and Klang Studio DAW are still in development.

## What makes a sound

| Input | What Klang does |
|---|---|
| Two materials and a contact | A transient excites a modal resonator. A surface layer adds grit, leaves or water. The ordered matrix covers 16 strikers × 16 targets × 6 modifiers. Sustained motion drives friction and rope creaks. |
| A listener and a moving source | The ray-based acoustics design combines six room rays with five direct rays per selected emitter. Rust renders transmission, generic headphone HRTF, six early reflections and shared FDN-8 reverb. |
| A teammate's decoded audio | The proximity voice processor buffers mono PCM, shapes it for clean, radio or tin-can playback and shares the spatial path. Your game provides the network, codec and echo cancellation. |
| A score and a mix | ScriptableObjects describe events, mixer buses, snapshots and music segments. The Unity 6 Studio design keeps edits in the project and baked data out of Git. |

## Install the Unity package

In **Window → Package Manager → + → Install package from git URL**, paste

```text
https://github.com/kwan3854/Unity-Klang.git?path=/Packages/com.kwanjoong.klang
```

Unity 6000.0 or newer. The [test host](unity-test-project/Packages/manifest.json) uses 6000.3.30f1. The Git URL follows the repository default branch. For native builds and the audition, use a full checkout.

### Play an event in ten lines

Pass a running engine with `Foley/Pot/Hit` in its bank. This main-thread call uses a cached ID and value types. As in Unity-NOPE, errors are explicit. Keep the handle only when the result succeeds.

```csharp
using Klang;
public static class Pot
{
    private static readonly KlangId Hit = KlangId.From("Foley/Pot/Hit");
    public static KlangResult Play(IKlangEngine engine, UnityEngine.Vector3 point, out KlangHandle voice)
    {
        var result = engine.Play(new KlangPlayRequest(Hit).At(point));
        return result.TryGetValue(out voice) ? KlangResult.Ok : KlangResult.Fail(result.Error);
    }
}
```

[Requests](Packages/com.kwanjoong.klang/Runtime/Core/KlangRequests.cs) · [Service interfaces](Packages/com.kwanjoong.klang/Runtime/Core/IKlangEngine.cs) · [Errors and handles](Packages/com.kwanjoong.klang/Runtime/Core/KlangContracts.cs)

## Why the mixer stays native

The intended output path keeps Unity's mixer thread out of the scripting runtime so a full managed collection can leave playback running.

```text
Unity C#  ·  main thread  ·  allocation-free commands
    │  IDs, handles, poses and parameter values
    ▼
libaudioplugin_klang  ·  Unity C++ mixer thread  ·  native callback
    │  same binary, C ABI
    ▼
Rust SIMD DSP  →  modal voices  →  spatial mix  →  true-peak limiter
```

### Forced full collections in Unity

[Unity 6000.3.30f1, SPEC 03 section 4.1](docs/SPEC_03_UNITY_API_EDITOR_BENCH.md) · macOS, Apple M4 Max, Mono Editor in batch mode, 256 frames. A dropout here means a callback gap over 12 ms. Normal spacing was 5.8 ms.

| Output under test | Dropouts during 10 collections | Longest gap |
|---|---:|---:|
| `OnAudioFilterRead` | 9/10 | 110 ms |
| `IAudioGenerator` + Burst | 10/10 | 99 ms |
| **Klang native mixer plug-in path (effect probe)** | **0/10** | **5.9 ms** |
| Native effect + one unrelated `OnAudioFilterRead` | 9/10 | 87 ms |

**Check every scene and package.** One managed audio callback can compromise the entire mixer. Both idle and 80 ms main-thread spin controls had zero gaps. Native player and IL2CPP validation for this benchmark is pending. Ordinary incremental GC was outside the test.

### Native and acoustic measurements

Apple M4 Max. These are separate tests. [Run conditions, repeats and commands](docs/ARCHITECTURE_OVERVIEW.md)

| Test | Recorded result |
|---|---:|
| [Rust renderers](native/klang-spatial/tests/rt.rs) · 10,000 callbacks, 256 frames at 48 kHz, setup excluded | **0 bytes allocated, 0 frees** |
| [32 active voices](native/klang-spatial/tests/speed.rs) · 8 modes each, propagation, moving HRTF, 6 taps, shared FDN-8 · 2,000 release blocks, 256 frames at 48 kHz | **0.437 ms mean / 0.483 ms p99** wall time |
| [Master limiter](docs/SPEC_01_DSP_AND_ABI.md) · 8× detector, −0.3 dBTP ceiling, +12 dB white noise at 48 kHz, independent 32× meter | **−0.50 dBTP** |
| [Optimized FFI render entry](native/klang-ffi/src/lib.rs) · `verify-no-panic` link check | **Passed** |
| [Unity Editor scanner](docs/SPEC_03_UNITY_API_EDITOR_BENCH.md) · 61 rays, 4 hits each, 200 box + 50 mesh colliders, wait included, reducer excluded | **68 µs p95** |

The voice figure is one recorded run. A repeat reached 1.005 ms p99. Neither measures the full Unity mixer or establishes a deadline under load.

## Explore the project

- [Quickstart](docs/QUICKSTART.md) walks through two offline WAVs and the first Unity event.
- [Migration guide](docs/MIGRATING_FROM_FMOD_WWISE.md) maps events, banks and mixes and includes the GC checklist.
- [Architecture](docs/ARCHITECTURE_OVERVIEW.md) separates the implemented renderers from the integration contracts. [Competitive matrix](docs/COMPETITIVE_MATRIX.md) covers trade-offs.
- [Contributing](CONTRIBUTING.md) · [Changelog](CHANGELOG.md) · [Third-party notices](Third-Party%20Notices.txt)

Code and tools are [MIT licensed](LICENSE). The original Foley Playground WAVs are [CC0-1.0](Packages/com.kwanjoong.klang/Samples~/FoleyPlayground/Audio/CORPUS_MANIFEST.json).
