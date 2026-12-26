# Changelog

[Unity-Klang](README.md) · [Package manifest](Packages/com.kwanjoong.klang/package.json) · [Contributing](CONTRIBUTING.md)

## 0.1.0-preview.1 · Unreleased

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
