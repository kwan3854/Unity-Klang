# Changelog

[Unity-Klang](README.md) · [Package manifest](Packages/com.kwanjoong.klang/package.json) · [Contributing](CONTRIBUTING.md)

## 0.3 development · Unreleased

- A playing stream gets decoding time before a future music deck. A slow seek keeps the old deck playing while the new one prepares.
- [Emitter direction, natural clip fades, envelope release and snapshot timings](docs/PLAYBACK_SETTINGS.md) follow the authored settings. Explicit durations still take precedence.
- Repeat protection never revives a disabled choice. Studio warns when the requested history changes the odds.
- Moving a player fader to silence keeps it silent under snapshots. Unmuting a bus respects the fader.
- A device-rate change during playback preserves the music clock and active handles on the updated native plug-in. Added optional `KLANG_CAP_OUTPUT_RATE` and `KLANG_CAP_CLIP_END_FADE` with no change to existing C structure layouts.

## 0.2.0 · Unreleased

### Added

- First- and second-order Ambisonic soundfields with shared binaural decoding, direct HRTF voices and an offline SOFA importer for custom heads.
- Room portals, animated door openings, diffraction and transmission. The profiler can show how a sound reaches the listener.
- Event admission by cooldown, polyphony and audibility, an HDR mix window, shuffle containers, RTPC seek speeds, LFOs, envelopes and random modulation.
- Media banks with resident PCM or IMA ADPCM and streamed Vorbis or Opus. Auto keeps PCM when an ADPCM candidate scores below 25 dB SNR. Additional banks load and retire by ticket, with optional Addressables and UniTask support.
- Eight-lane SIMD voice filtering. ABI 1.1 supports up to 256 real voices within 512 voice slots. The default stays at 64 real voices.
- LiveLink monitoring and temporary overrides for development players, with voice, path and stage timing views in Klang Studio.
- A Package Manager entry for Foley Playground, desktop baker packaging and package-local licenses and notices.

### Fixed

- Moved CoreCLR initialization of the voice-state interop call to the ABI probe. Updated the Studio capture tool for Unity 7’s parameterless panel repaint.
- PCM underruns hold the reader at its published boundary. A concurrent refill survives the fade, including across counter wrap and voice handover.
- Restricted Rust asset and feature installation to the engine. Immediate writes cannot overwrite staged commands. Clip readiness and release notifications survive a saturated telemetry inbox.
- Borrowed PCM validation rejects invalid float samples and oversized buffers before analysis. Plugin callbacks reject invalid byte strides and in-place channel expansion. Invalid music loop bounds return an error.

### Upgrade notes

- Update the managed package and native plugin together for ABI 1.1. The 60-second ABI 1.0 compatibility session rendered byte-for-byte identical audio and 5,931 matching events on macOS arm64.
- Rebuild format 2 banks and deploy each `.klangbank` with its matching `.klangmedia`. Use readable mono or stereo sources. Explicit Opus encoding requires 48 kHz.
- Keep borrowed buffers immutable until `CLIP_RELEASED`. Continue polling while banks retire. The 65,536-clip admission limit counts live clips and release events waiting to be polled.
- Unity 6 (6000.3.30f1) and Unity 7 CoreCLR (7000.0.0b2) each passed 675 EditMode cases, including six explicit Studio captures, and 14 PlayMode tests. Spatial and codec quality is not yet confirmed by listening tests. See the [measurement record](docs/benchmarks.json) for timing limits and results.

## 0.1.0 · 2026-12-27

### Added

- Unity 6 package structure and a [6000.3.30f1 test host](unity-test-project/ProjectSettings/ProjectVersion.txt) with a local package reference.
- [C# 9 service contracts](Packages/com.kwanjoong.klang/Runtime/Core/IKlangEngine.cs), explicit results, generational handles, hashed keys, ScriptableObject authoring types and a Burst ray-command builder.
- [Native C ABI](native/klang-ffi/include/klang.h), Rust transport and render infrastructure, a test tone, beat and bar clock events, master true-peak limiting and loudness metering.
- Standalone Rust renderers for modal impacts, friction, fluid and wind, formant reactions, binaural panning, transmission, early reflections, late reverb and proximity voice PCM.
- [Offline audition](docs/QUICKSTART.md), [WAV verification](tools/audio_verify.py) and [Foley Playground](Packages/com.kwanjoong.klang/Samples~/FoleyPlayground/README.md) with 57 CC0 WAVs and examples for foot contacts, material impacts, scraping, room changes and four-stem music.
- One native library, `audioplugin_klang`, with the Unity mixer effect and the whole engine: all 52 exports work, `klang_capabilities()` reports `0xFFFF`, and a universal macOS build is part of the package.
- `KlangEngine` with every service, `KlangRuntimeHost` and `KlangSettings` for projects without a composition root, components for emitters, footsteps, collisions, rooms and voice chat, and an acoustic scanner on Burst jobs.
- Baked `.klangbank` files for players. The Editor compiles the same tables in memory, and both render the same samples.
- Klang Studio: events, material matrix, mixer, music and profiler in one window, with audition through the native engine in Edit Mode.
- `KlangCli` for validation, baking, JSON import and export and the audio-thread audit. `render` and `matrix` are not available yet.
- Gates for allocation, garbage collection and lifecycle in Play Mode and in a macOS player.
- Support for Unity 7 with CoreCLR, checked with 7000.0.0b2.
- English and Korean overviews, [architecture and measurement notes](docs/ARCHITECTURE_OVERVIEW.md), and a [migration guide](docs/MIGRATING_FROM_FMOD_WWISE.md).

### Preview limits

Everything was verified on one Apple M4 Max with macOS. IL2CPP, Windows, Linux and mobile have not been run, and nobody has done listening tests yet. The Foley Playground is a set of WAVs and scripts, not a ready scene. See [SPEC 03](docs/SPEC_03_UNITY_API_EDITOR_BENCH.md) for the release gates and [the measurement record](docs/ARCHITECTURE_OVERVIEW.md) for the results.
