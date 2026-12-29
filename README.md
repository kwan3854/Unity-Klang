<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/klang-header-dark.svg" />
  <img src="docs/images/klang-header-light.svg" alt="Klang · Native Rust audio middleware for Unity" width="100%" />
</picture>

**English** · [한국어](README-KR.md) · [Install](#install) · [First sound](#first-sound) · [Klang Studio](#klang-studio) · [Measurements](#measurements)

**Klang 0.2.0** is an MIT-licensed audio engine for Unity. Author events, mix buses and score a scene in the Unity Editor. The C# API sends commands to a Rust mixer through a C ABI. The native mixer effect renders on Unity’s audio thread.

The [unreleased playback notes](docs/PLAYBACK_SETTINGS.md) cover directional emitters, clip fades, snapshot timing, weighted choices and switching audio devices during music.

## What changes in 0.2.0

Imagine a crate of bottles tipping over in the next room. The first collision needs a sharp attack. The next fifty shouldn’t drown out a line of dialogue. As the door opens, the listener should hear where the noise is coming from.

| Task | Controls |
|---|---|
| Shape the impact | Combine a recording with a resonator from the 16 × 16 material matrix. Vary the strike speed, effective mass and surface. Add rolling, scraping or water sounds as contact continues. |
| Limit a burst of events | Set cooldowns, polyphony groups and the quietest level worth playing. Event admission runs before the layers start. The HDR window controls how much of the quieter mix stays audible. |
| Vary repeated sounds | Shuffle clips with a repeat window, blend layers or switch by game state. Route RTPCs, LFOs, envelopes and random values to gain, pitch or filters. |
| Connect two rooms | Put a `KlangPortal` in the doorway and assign both room zones. Link the hinge or animate `openness`. The solver accounts for transmission and diffraction around the opening. |
| Place a crowd on headphones | Set `soundfieldOrder` to 1 for first-order Ambisonics (FOA) or 2 for second-order HOA. Share a binaural decode across sources and keep direct HRTFs for selected voices. Import a SimpleFreeFieldHRIR SOFA file to use a custom head. |
| Mix and inspect | Process voice filters in eight-lane SIMD batches. Use Klang Studio’s LiveLink profiler to inspect active voices, portal paths and stage timings in a development player. |

The mixer supports 32 buses, sends, sidechain ducking, snapshots and a master true-peak limiter. Interactive music supports eight stems, beat and bar transitions, markers, bridge segments and stingers. A live PCM input can carry proximity voice audio supplied by your transport.

<details>
<summary>How Unity and the native mixer share the work</summary>

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/arch-dark.svg" />
  <img src="docs/images/arch-light.svg" alt="How Unity and the native mixer share the work" width="100%" />
</picture>
</details>

For the unreleased ABI 1.2 changes, see [Native capability tiers](docs/CONSOLE_TIERS.md) for the portable Rust build and live budget changes.

## Install

For desktop builds, choose the **`com.kwanjoong.klang-0.2.0.tgz`** asset from [GitHub Releases](https://github.com/kwan3854/Unity-Klang/releases) when published. In Package Manager, choose **Install package from tarball**. The release workflow assembles the native plugin and `klang-bake` for macOS universal, Windows x64 and Linux x64.

The Git package includes the macOS pair. For a local source build, run `bash scripts/build-native.sh --tools` on the target desktop and choose **Install package from disk** with [package.json](Packages/com.kwanjoong.klang/package.json). See the [release guide](docs/OPENUPM_RELEASE.md) for OpenUPM tracking and verification.

**Upgrading from 0.1** · Update the C# package and native plugin together for ABI 1.1. Rebuild media banks in format 2. Deploy each `.klangbank` with the `.klangmedia` produced by the same bake.

## First sound

1. Open **Klang Audio → Samples → Foley Playground** in Package Manager and import the sample. It contains [57 CC0 recordings and three examples](Packages/com.kwanjoong.klang/Samples~/FoleyPlayground/README.md) for your own scene.
2. Follow the [quickstart](docs/QUICKSTART.md) to add a listener, set the bank in `Resources/KlangSettings` and author an event called `Foley/Pot/Hit`. You can substitute an existing event key.
3. Reference `Klang.Runtime` from your assembly and call `KitchenAudio.Hit` in Play Mode.

```csharp
using Klang;
using UnityEngine;

public static class KitchenAudio
{
    private static readonly KlangId PotHit = KlangId.From("Foley/Pot/Hit");

    public static KlangResult<KlangHandle> Hit(Vector3 point)
        => KlangRuntimeHost.Engine.Play(new KlangPlayRequest(PotHit).At(point));
}
```

Use `TryGetValue(out var handle)` on the result. If it returns false, inspect `Error` to distinguish a cooldown or polyphony limit from a missing event. Access the other services through `IKlangFoley` and `IKlangMusic` on the same engine.

## Media banks

Import readable mono or stereo clips. Auto evaluates duration at the source rate and scores the entire clip across all channels.

| Duration | Auto storage |
|---|---|
| Up to 0.5 s | PCM in memory |
| Over 0.5 s through 10 s | IMA ADPCM in memory. Below 25 dB SNR the baker warns and stores the original PCM. |
| Over 10 s | Vorbis stream |

High-quality resampling and pitch mips keep clips in PCM. Explicit Opus streaming requires 48 kHz. Use one `KlangDirectBankLoader` per additional bank. Keep the ticket from `Begin`, call `Poll` each frame, and call `Release` when done. Continue updating the engine until the ticket reaches `Released`. Addressables and UniTask integrations are optional.

## Klang Studio

Open **Window → Klang → Klang Studio**. Audition layers, edit material pairs, inspect the mixer and set music transitions. Enable LiveLink in a development build to audition overrides on a device before writing changes back to assets. Use a trusted network for remote sessions.

<table>
  <tr>
    <td width="50%"><img src="docs/images/studio-events.png" alt="Event graph and parameters" width="100%" /><br />Event graph and parameters</td>
    <td width="50%"><img src="docs/images/studio-materials.png" alt="Material pairs" width="100%" /><br />Material pairs</td>
  </tr>
  <tr>
    <td width="50%"><img src="docs/images/studio-mixer.png" alt="Mixer and effects" width="100%" /><br />Mixer and effects</td>
    <td width="50%"><img src="docs/images/studio-music.png" alt="Music transitions and stems" width="100%" /><br />Music transitions and stems</td>
  </tr>
  <tr>
    <td width="50%"><img src="docs/images/studio-profiler.png" alt="LiveLink profiler" width="100%" /><br />LiveLink profiler</td>
    <td width="50%"><img src="docs/images/studio-scene-overlay.png" alt="Acoustic paths in the Scene view" width="100%" /><br />Acoustic paths in the Scene view</td>
  </tr>
</table>

## Measurements

On an Apple M4 Max running macOS arm64, the release build mixed 128 real voices in **490 µs at p99**. The test used 512 slots, an order-2 soundfield, eight direct HRTFs and reflections on 64 voices. The combined memory test used **15.75 MiB** with all features enabled, 64 real voices and sixteen 16,384-frame rings. This excludes source clips and stream heads.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/bench-cpu-dark.svg" />
  <img src="docs/images/bench-cpu-light.svg" alt="Elapsed render time by real voice count" width="100%" />
</picture>

Unity 6 (6000.3.30f1) and Unity 7 CoreCLR (7000.0.0b2) each passed 675 EditMode cases, including six explicit Studio captures, and 14 PlayMode tests. These Editor results come from one Mac. Test each player backend separately. The native 60-second ABI 1.0 comparison also matched the archived WAV byte for byte and reproduced all 5,931 events in order.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/bench-gc-dark.svg" />
  <img src="docs/images/bench-gc-light.svg" alt="Lost audio time during ten forced collections" width="100%" />
</picture>

**Timing limits** · Moving both filter cutoffs measured 4.65× against a 5× target. Sixteen delayed streams had one underrun on the first run and zero on repeat. Extended ADPCM and Opus fuzz runs exceeded the 100 ms elapsed-time limit on this shared host.

The default is 64 real voices in 512 total slots. ABI 1.1 accepts up to 256 real voices. Profile your mix on each target before raising the limit. Klang’s native callback runs outside C#, but other managed callbacks in the project can still affect the mixer. Spatial and codec quality is **not yet confirmed by listening tests**.

[Benchmark data](docs/benchmarks.json) · [Architecture](docs/ARCHITECTURE_OVERVIEW.md) · [Acceptance tests](docs/SPEC_04_COMMERCIAL_UPGRADE.md) · [Migration from FMOD or Wwise](docs/MIGRATING_FROM_FMOD_WWISE.md) · [Comparison](docs/COMPETITIVE_MATRIX.md)

## License

[MIT](LICENSE) covers Klang code and tools. [CC0](Packages/com.kwanjoong.klang/Samples~/FoleyPlayground/Audio/CORPUS_MANIFEST.json) covers the sample recordings. See [third-party notices](Third-Party%20Notices.txt), the [changelog](CHANGELOG.md) and [contributing guide](CONTRIBUTING.md).
