# Changelog

[Unity-Klang](README.md) · [Package manifest](Packages/com.kwanjoong.klang/package.json) · [Contributing](CONTRIBUTING.md)

## 0.1.0-preview.1 · Unreleased

### Added

- Unity 6 package structure and a [6000.3.30f1 test host](unity-test-project/ProjectSettings/ProjectVersion.txt) with a local package reference.
- [C# 9 service contracts](Packages/com.kwanjoong.klang/Runtime/Core/IKlangEngine.cs), explicit results, generational handles, hashed keys, ScriptableObject authoring types and a Burst ray-command builder.
- [Native C ABI](native/klang-ffi/include/klang.h), Rust transport and render infrastructure, a test tone, beat and bar clock events, master true-peak limiting and loudness metering.
- Standalone Rust renderers for modal impacts, friction, fluid and wind, formant reactions, binaural panning, transmission, early reflections, late reverb and proximity voice PCM.
- [Offline audition](docs/QUICKSTART.md), [WAV verification](tools/audio_verify.py) and [Foley Playground](Packages/com.kwanjoong.klang/Samples~/FoleyPlayground/README.md) with 57 CC0 WAVs and examples for foot contacts, material impacts, scraping, room changes and four-stem music.
- English and Korean overviews, [architecture and measurement notes](docs/ARCHITECTURE_OVERVIEW.md), and a [migration guide](docs/MIGRATING_FROM_FMOD_WWISE.md).

### Preview limits

The Unity examples require a running engine and authored content. The standalone renderers and native output probe have separate verification scopes. Complete Unity playback, Studio integration, player and IL2CPP validation and the full mixer workload remain open in this baseline. See [SPEC 03](docs/SPEC_03_UNITY_API_EDITOR_BENCH.md) for release gates.
