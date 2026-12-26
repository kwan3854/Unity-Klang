# Unity-Klang Engineering Rules (`AGENTS.md`)

> Commercial-grade open-source Unity 6 audio middleware (`com.kwanjoong.klang`, MIT).

## 1. Real-Time Audio Safety (Hard Invariants)
- **Zero heap allocations, zero mutexes, zero syscalls, zero panics on the audio render thread** (`klang-native` render path & Unity `OnAudioFilterRead` / audio callback).
- **Zero GC allocations per frame** on all Unity runtime hot paths (`Klang.Runtime`). Use `struct` handles (`KlangHandle`, `KlangId`, `KlangResult`), fixed pools, `Span<T>`, `NativeArray<T>`, and Burst jobs.
- **Explicit error handling** (inspired by `Unity-NOPE`): never throw exceptions on runtime play/stop/parameter calls; return `KlangResult` / `KlangHandle`.
- **Master true-peak brickwall limiter** (<= -0.3 dBFS) and NaN/Inf/denormal guard on every DSP output buffer so audio can never explode or clip user speakers.

## 2. Repository Layout
- `docs/` — Frozen specifications (`SPEC_01_DSP_AND_ABI.md`, `SPEC_02_PHYSICS_ACOUSTICS_VOICE.md`, `SPEC_03_UNITY_API_EDITOR_BENCH.md`) and benchmark reports.
- `native/` — Rust Cargo workspace (`klang-core`, `klang-synth`, `klang-spatial`, `klang-ffi`, `klang-bench`), C ABI header `native/klang-ffi/include/klang.h`, and build script producing `Packages/com.kwanjoong.klang/Runtime/Plugins/...`.
- `Packages/com.kwanjoong.klang/` — Official Unity 6 UPM package (`package.json`, `Runtime/`, `Editor/`, `Tests/`, `Samples~/`).
- `unity-test-project/` — Minimal Unity 6000.3 host project referencing `file:../Packages/com.kwanjoong.klang` for EditMode/PlayMode verification & demos.

## 3. Code Quality & Verification
- Rust: `cargo test --workspace` + `cargo clippy --workspace -- -D warnings` + real-time zero-alloc test + benchmark suite.
- C# (Unity 6): C# 9.0 compatible, zero `System.Linq` in runtime hot paths, runtime `.cs` files modular (`<= 300` lines preferred), full EditMode & PlayMode NUnit test coverage.
- Audio outputs MUST be verified both quantitatively (RMS, true peak, LUFS, zero NaN/clicks, latency, CPU block time) AND perceptually (actual rendered WAV listening).
