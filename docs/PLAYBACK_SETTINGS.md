# Playback settings in the 0.3 development build

These changes are local to the development package. Use the managed code and plug-in together. The package version and release tags are unchanged.

## Turning a source

A `KlangEmitter` follows the forward axis of its Transform even if its position stays fixed. For code-driven playback, pass a world direction with `request.Facing(axis)`. To turn a running event use `KlangEngine.SetMotion(handle, position, velocity, axis)`. The three-argument overload keeps the current axis. A zero axis restores the default world +Z. Non-finite vectors return `NotFinite`. Cone angles and outer gain come from the event's attenuation asset.

## Fades and silence

- A one-shot sample with an authored fade out tapers against its source cursor. Pausing, seeking and changing pitch move its remaining fade with the sample. Timeline stop scheduling and looping samples retain their existing rules. The native feature bit is `KLANG_CAP_CLIP_END_FADE`. Without it a library retains its previous natural ending.
- `Stop(handle)` allows at least 20 ms and the longest envelope release on the event. Pass a duration explicitly to shorten it. A new emitter's Stop Fade defaults to −1 for the authored release. Existing serialized numbers remain explicit overrides.
- `SetSnapshot(id, weight)` uses the snapshot's fade in as weight rises and fade out as it falls. A third argument, including zero, overrides the time. Where two snapshots address the same bus, the higher priority takes its share first.
- The default duration sentinel is −1 on both interfaces and concrete methods. Recompile calling assemblies to pick up changed optional arguments. Code passing −1 to force a short fade should pass 0 instead.
- A player bus gain at or below −80 dB closes the mute gate after snapshot blending. An explicit bus mute stays independent. Other fader values retain the existing snapshot blending rules.

## Weighted random choices

Weights describe the odds among eligible children. Set Avoid Repeats to 0 for independent draws. With a nonzero history two enabled choices must alternate, even with weights of 3 and 1. Zero-weight children stay excluded. If history covers every enabled choice, the oldest exclusion expires first. Fixed seeds still replay the same draw without reading or updating shared history.

## Changing headphones

The engine keeps its mix rate and sample clock during active playback. `OutputSampleRate` reports the device rate. `OutputChanged` reports the rebind, including a same-rate reset. Do not replay the track on this event. A full bank reload, an idle restart or an older plug-in may still raise `Restarted` and invalidate old handles.

Native hosts can check `KLANG_CAP_OUTPUT_RATE` and call `klang_engine_set_output_rate` on the control thread after detaching the output. The call accepts 8,000 to 192,000 Hz, reports `RenderBusy` during a callback, and returns to direct output when the requested rate equals the mix rate. Calls to render now request device frames. Schedule events in mix frames. The reported latency, including the converter and additional limiter, is in mix frames.

A 32-tap windowed sinc interpolates adjacent filter phases at an integer rate ratio. The control thread prepares coefficients and a device-rate true-peak limiter. The first samples fade in over 5 ms after priming. Device replacement can introduce a short gap while the platform reconnects. It does not restart the song on a supported active engine.

[Managed regression cases](../Packages/com.kwanjoong.klang/Tests/EditMode/KlangPlaybackSettingsTests.cs) and [native tests](../native/klang-core/src/engine_tests.rs) cover these behaviours offline. A physical device switch in Unity is a separate platform check.
