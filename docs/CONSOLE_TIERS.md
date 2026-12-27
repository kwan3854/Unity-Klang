# Native capability tiers

The host chooses a tier at startup or on a power, dock or thermal event. All three use one Klang engine, the same sample rate and the same master limiter. The host keeps responsibility for the device and platform policy. No tier opens another device or starts a Unity AudioSource.

| Tier | Real voices with the default pool | Spatial processing | Bus processing | Control modulation at 48 kHz |
|---|---:|---|---|---:|
| Full | 64 | Authored filters, HRTFs, optional soundfield convolution and early reflections | Authored racks and stereo eight-line FDN | 64 frames |
| HandheldLite | 32 | Full through 12 m. Farther sources use mono panning and a one-pole low-pass | Stereo four-line FDN with a Householder matrix | 128 frames |
| UltraCompact | 24 | Mono panning and one-pole low-pass on the spatial path | Dry bus graph, silent delay and reverb returns | 256 frames |

Full uses the configured real voice capacity. HandheldLite uses half that capacity, rounded down and capped at 40. UltraCompact uses 24. Storage for a return to Full stays allocated in every tier. Switching reduces steady-state processing and leaves the heap size unchanged.

## Host contract

ABI 1.2 assigns the first previously reserved word of the 96-byte `KlangEngineConfig` to `tier`. Its offset is 64. Use the unsigned 32-bit wire values in [klang.h](../native/klang-ffi/include/klang.h). The remaining seven words must be zero. Version 1.0 and 1.1 hosts retain eight zero words and start in Full. The managed runtime requires a native library of ABI 1.2 or newer within major 1. Check `KLANG_CAP_TIERS` before using the new export.

```c
KlangStatus change_budget(KlangEngineHandle engine, int docked) {
    if ((klang_capabilities() & KLANG_CAP_TIERS) == 0)
        return KLANG_STATUS_NOT_IMPLEMENTED;
    return klang_engine_set_tier(engine,
        docked ? KLANG_TIER_FULL : KLANG_TIER_HANDHELD_LITE);
}
```

In C#, set `KlangEngineConfig.tier` before creation. On the main thread, call `engine.SetTier(KlangCapabilityTier.HandheldLite)` and inspect the returned `KlangResult`. The `Tier` property tracks the last accepted request and survives native engine recreation. Rust callers use `Controller::set_tier` with `klang_core::KlangCapabilityTier`.

- An accepted request takes effect at the next render boundary. Repeating it costs no command slot. A full command ring leaves the old setting intact.
- `NEVER_VIRTUAL` reservations include pending sounds. A downgrade with more reservations than lanes returns `VOICE_LIMIT` and leaves those sounds playing. Reserve no more than 24 when all tiers must be available.
- The constrained tiers rank Foley bus and modal voices ahead of ordinary ambience, then use priority and audibility within each group. Surplus voices keep their playheads and lifecycle events. The real voice cap still limits simultaneous audible sounds. Existing admission, cooldown and capacity rules apply.
- Steals in constrained tiers use an 8 ms equal-power edge. A rapid reversal can reclaim the fading lane of a matching clip. Existing sample-accurate starts, release edges, pitch, audio-rate gain and portal smoothing continue independently of the modulation interval.
- Racks, returns and spatial paths glide over 40 ms, rounded up to a 64-frame quantum. Both reverb networks run during a Full-to-Lite crossfade. Allow for this temporary CPU cost. Muted histories are cleared before reuse. The dry path retains bus gains, mute, solo and the master safety stage.

## Portable core

Disable default features on `klang-core` in the target dependency graph. The console host supplies an allocator and a render callback. Build the engine on the control thread, feed PCM or in-memory ADPCM and render into a caller-owned slice. Drop both halves off the audio thread. File-backed Vorbis and Opus require the optional desktop host. The normal FFI package enables that host. Its platform services live in `klang-desktop`. Hardware timing is zero where no usable counter or calibration exists.

Run from `native/` with the bare-metal Rust target installed for the second command.

```sh
cargo check --locked -p klang-core --no-default-features
cargo check --locked -p klang-core --no-default-features --target aarch64-unknown-none
cargo test --locked -p klang-core --no-default-features
cargo test --locked --workspace
cargo test --locked --release -p klang-bench --test tiers --test tier_cycles -- --test-threads=1 --nocapture
```

The tier tests write `target/tiers/transitions.wav` and `target/tiers/footfalls.wav`. The cycle test alternates warmed-up Full and HandheldLite runs on the same 64-source workload. It prints per-block wall times and, where available on macOS, process CPU cycles. Measure device deadlines and memory with a platform host before shipping.
