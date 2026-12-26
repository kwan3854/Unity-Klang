# Contributing to Unity-Klang

A good change is small enough to review and easy to reproduce. For a sound change, let reviewers hear it. For a performance change, give them the command, the workload and the unrounded results.

## Find the contract first

| Changing | Read | Start in |
|---|---|---|
| DSP, scheduling, lifecycle, ABI | [SPEC 01](docs/SPEC_01_DSP_AND_ABI.md) | [C header](native/klang-ffi/include/klang.h), [core](native/klang-core/src/lib.rs) |
| Contacts, spatial audio, proximity voice | [SPEC 02](docs/SPEC_02_PHYSICS_ACOUSTICS_VOICE.md) | [synth](native/klang-synth/src/lib.rs), [spatial](native/klang-spatial/src/lib.rs) |
| Unity API, Studio, assets, verification | [SPEC 03](docs/SPEC_03_UNITY_API_EDITOR_BENCH.md) | [contracts](Packages/com.kwanjoong.klang/Runtime/Core/KlangContracts.cs), [test host](unity-test-project/Packages/manifest.json) |
| Examples or audio | [Foley Playground](Packages/com.kwanjoong.klang/Samples~/FoleyPlayground/README.md) | [manifest](Packages/com.kwanjoong.klang/Samples~/FoleyPlayground/Audio/CORPUS_MANIFEST.json), [offline verifier](tools/audio_verify.py) |

Read the [engineering rules](AGENTS.md). The specifications are frozen interfaces. Call out incompatible changes before implementation. Preserve enum numbers, field order, units, error mapping and serialized keys. Include migration and compatibility tests for a contract change.

## Local setup

Use Rust 1.90+ with Clippy and rustfmt, Python 3.10+ for WAV verification and Unity 6000.3.30f1 for the reference host. The [package](Packages/com.kwanjoong.klang/package.json) targets Unity 6000.0+ and C# 9. Open `unity-test-project` to work against the local UPM source.

From the repository root in Bash, run the checks that cover your change.

```sh
scripts/check-all.sh --package
scripts/check-all.sh --fast
python3 tools/audio_verify.py Packages/com.kwanjoong.klang/Samples~/FoleyPlayground/Audio
```

- `--package` checks JSON, Unity GUIDs and the local host dependency. Unity ignores `Samples~` until import. Copy the sample into a test project's `Assets` and compile it separately.
- `--fast` runs workspace Clippy with warnings denied, Rust tests and serialized release allocation tests. For DSP work, also run the [benchmarks and panic link](docs/ARCHITECTURE_OVERVIEW.md).
- `scripts/check-all.sh --full` also stages native desktop libraries under the package and checks the corpus. Review the resulting file changes before committing.
- `scripts/check-all.sh --unity --playmode` runs the EditMode and PlayMode suites through the `unity test` CLI and builds native libraries first. In the Editor, use **Window → General → Test Runner**. Check the actual test count. A missing or empty suite is unverified.

## Protect the audio path

- **Render thread** — Preallocate state. No heap operations, locks, waiting, syscalls, panics or managed callbacks. Bound work for every input, including malformed values and exhausted pools. Sanitize each DSP output and preserve the master true-peak ceiling of −0.3 dBTP.
- **Unity main thread** — Keep hot paths allocation-free. Cache IDs and buffers. Use `KlangResult` for expected failures. Avoid LINQ, capturing lambdas, boxing, string building, allocating collision queries and exception-based flow. Keep runtime files focused, preferably under 300 lines.
- **Output** — Use the native mixer path and review the [managed callback checklist](docs/MIGRATING_FROM_FMOD_WWISE.md). Test device changes, shutdown and stale handles.
- **Assets** — Force Text serialization, stable node IDs and one reviewable asset per file. Include Unity metadata for imported assets. Keep baked tables, editor layout, local paths and generated caches out of Git.

## Show the evidence

1. Give the smallest reproduction, expected behavior and before/after result. For a regression, include a test that fails on the old code.
2. For native work, run `cargo test --workspace` and `cargo clippy --workspace -- -D warnings` in `native/`, plus the release allocation checks. Report CPU, OS, compiler, sample rate, buffer length, active voices, effects, warm-up and measured block count. Separate wall time from process CPU. Keep outliers.
3. For Unity changes, add EditMode and PlayMode NUnit coverage where applicable. Measure GC after warm-up against the same scene with Klang disabled. Report the Editor and player separately with their scripting backends.
4. For audio output, render comparable WAVs and report RMS, true peak, LUFS, invalid samples, discontinuities, latency and CPU block time. Use the [offline audition](docs/QUICKSTART.md). Listen on headphones and speakers and note what changes at specific timestamps. Mark missing listening or platform checks explicitly.
5. Keep [English](README.md) and [Korean](README-KR.md) claims in sync. Link each figure to its test and identify pending gates. Check relative links and compile C# examples against `Klang.Runtime`.

## Submitting a change

Describe the problem, implementation, commands run, remaining risks and any user-visible changes. Update the [changelog](CHANGELOG.md) for user-facing work. Attach reports or short before/after clips to the review without checking build products into the source tree.

Code and tools use the [MIT license](LICENSE). The playground WAVs are CC0-1.0. Include provenance for new assets, update the manifest and [notices](Third-Party%20Notices.txt) as needed, and keep private game recordings and proprietary banks out of submissions.
