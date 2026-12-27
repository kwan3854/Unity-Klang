# Moving from FMOD Studio or Wwise

[Home](../README.md) · [Quickstart](QUICKSTART.md) · [Architecture](ARCHITECTURE_OVERVIEW.md) · [Comparison and limits](COMPETITIVE_MATRIX.md)

Start with one scene you can play back the same way twice. A good first pass has a footstep, a moving loop, a door and a music cue. Capture the original mix before changing any routing.

The [Klang 0.2 measurements](benchmarks.json) cover macOS arm64. There is no FMOD project, Wwise project or compiled bank importer. Use source WAVs and settings you can reuse. Keep the existing integration available until you have verified the replacement on your target player. The mappings below describe the [public contracts](../Packages/com.kwanjoong.klang/Runtime/Core/IKlangEngine.cs) and asset model. Check the capabilities of your build before depending on a feature.

## Map by behavior

| FMOD Studio | Wwise | Klang destination | First check |
|---|---|---|---|
| Event, event instance | Event, playing ID | [KlangEventSO](../Packages/com.kwanjoong.klang/Runtime/Authoring/KlangEventSO.cs), `Play` → `KlangHandle` | Give each event a stable key. Keep the handle for the instance you intend to stop. |
| Bank | SoundBank | [KlangBankSO](../Packages/com.kwanjoong.klang/Runtime/Authoring/KlangBankSO.cs) | Rebuild from source and keep each .klangbank with its matching .klangmedia. Use one KlangDirectBankLoader per independently released bank. |
| Local or global parameter | Game Parameter, RTPC | `KlangRtpcId`, `SetRtpc` or `SetGlobalRtpc`, [KlangRtpcCurve](../Packages/com.kwanjoong.klang/Runtime/Authoring/KlangAssetSO.cs) | Write down input units, min/max, initial value, curve target and smoothing. Test both extremes and one middle value. |
| Labeled parameter, parameter conditions | Switch, State, Switch Container | [KlangSwitchNode](../Packages/com.kwanjoong.klang/Runtime/Authoring/KlangNodes.cs), `SetSwitch` | Define group and value keys. Reapply shared game state when creating new instances. |
| Multi instrument, playlist | Random or Sequence Container | `KlangRandomNode`, `KlangSequenceNode`, `KlangShuffleNode` | Verify weights, repeat avoidance, order and restart behavior. Use a fixed `WithSeed` for tests. |
| Snapshot | State-driven mix or bus overrides | [KlangSnapshotSO](../Packages/com.kwanjoong.klang/Runtime/Authoring/KlangSnapshotSO.cs), `SetSnapshot` | Recreate gain, low-pass and send overrides. Test priorities and fade both into and out of the mix. |
| Bus, return, send | Audio Bus, Auxiliary Bus | [KlangMixerSO](../Packages/com.kwanjoong.klang/Runtime/Authoring/KlangMixerSO.cs), `IKlangMixer` | Recreate the bus tree, duck rules and return levels. Apply each reverb send once. |
| Surface parameters, instrument variants | Material switches and impact events | [KlangMaterialMatrixSO](../Packages/com.kwanjoong.klang/Runtime/Authoring/KlangMaterialMatrixSO.cs), `IKlangFoley` | Preserve the order of striker and target. Vary closing speed, effective mass and surface independently. |
| 3D event, distance curve | Positioning, Attenuation ShareSet | `KlangSpatialMode`, [KlangAttenuationSO](../Packages/com.kwanjoong.klang/Runtime/Authoring/KlangAttenuationSO.cs), `SetMotion` | Confirm metres, velocity in m/s, rolloff and speaker mode. Avoid duplicate distance attenuation. |
| Occlusion parameter or geometry | Obstruction, occlusion, rooms and portals | `SetObstruction` per voice, `SetRoom` per listener, [acoustic materials](../Packages/com.kwanjoong.klang/Runtime/Authoring/KlangAcousticMaterialSO.cs) | Test open, partly blocked and shut. Connect adjacent `KlangRoomZone` volumes with a `KlangPortal` and check the hinge angle, transmission and diffracted path in Studio. |
| Timeline, transition regions, quantized instruments | Interactive Music, segments, transitions, stingers | [KlangMusicTrackSO](../Packages/com.kwanjoong.klang/Runtime/Authoring/KlangMusicTrackSO.cs), `IKlangMusic` | Match tempo, bar lengths and exit points. Use `TransitionTo` for quantized changes. `SetStemGain` starts a fade. |

One Klang handle may own several layers. Save the asset key in a replay or save file and resolve it in the new session. A handle includes an engine token and a generation and expires with the instance.

In 0.2, set per-event and group limits before enabling HDR. Check the admission result when several objects strike together. Once the dry mix is stable, add modulation routes and use LiveLink to compare the same bus levels in a development player.

## Port a small scene

1. **Write a cue sheet.** For each trigger, record the old path, new key, start and stop conditions, bus, priority, cooldown, simultaneous instance limit and expected failure behavior. Capture isolated dry audio and a full mix at the same listener positions.
2. **Prove the routing.** Start with one uncompressed mono clip on the Foley bus. Disable variation. Check the dry level and both ears before restoring distance, sends, snapshots and ducking. Keep the old and new outputs mutually exclusive during comparisons.
3. **Replace variant logic.** For a pot hit, use `WoodHard` as striker and `EnamelPot` as target. Hold the speed fixed and change the target to `PlasticHard`. Then vary speed and wetness. At wetness ≥ 0.2, Wet overrides the chosen surface modifier. A scrape uses `BeginScrape` once, `UpdateScrape` while moving, then `Stop` on release.
4. **Rebuild the score.** Align stems to the same sample zero and loop length. Recreate transition rules and test a change requested just before and just after a bar. Check `TryReadPosition` before applying a new segment's stem mix. The [four-room tour](../Packages/com.kwanjoong.klang/Samples~/FoleyPlayground/README.md) demonstrates this with actual clips.
5. **Test failure and recovery.** Reject stale handles, count command saturation and retain pending stops. Test burst collisions, voice stealing, scene unload, device change, pause and domain reload. Keep the existing integration if a required feature or target is unsupported.

## Protect the Unity mixer from managed GC

**Check the whole running project.** In [SPEC 03 section 4.1](SPEC_03_UNITY_API_EDITOR_BENCH.md), the native effect alone had 0/10 gaps over 12 ms during forced full collections. Adding a single unrelated `OnAudioFilterRead` produced 9/10. An allocation-free managed callback can still attach the mixer thread to the scripting runtime.

- [ ] Select the native mixer output. Load the integrated `audioplugin_klang` for the target and use exactly one **Klang Master Output** effect. Keep its mixer group active. Disable the managed fallback for this test.
- [ ] Remove active `OnAudioFilterRead` components **everywhere**, including additive scenes, persistent objects, diagnostic tools and third-party voice packages. Check streamed clip PCM callbacks and `IAudioGenerator` implementations, even when Burst compiled.
- [ ] Audit installed packages as well as project scripts. From a Unity project root, start with the search below. Inspect matches and precompiled plug-ins manually. The package contains a deliberate fallback definition, which must stay inactive.
- [ ] Start a fresh audio session after changes. Check that Unity Audio is enabled and the Editor is unmuted. Confirm `KlangEngineStats.Output` is `NativeMixerEffect` when telemetry is available. `AudioThreadAttached` uses **0 unknown, 1 detached, 2 attached**. Treat unknown as unverified.
- [ ] Run the idle and 80 ms spin controls, then ten forced full collections during playback in a test build. Record callback gaps, sample rate, buffer length, Unity version, scripting backend, CPU and platform. Use native instrumentation that does not attach the mixer thread.
- [ ] Repeat in the target player, including IL2CPP where applicable. Gate U4 has passed in the Mono Editor and in a Mono player on macOS with a limit of **two actual buffer periods**. It has not run on any other platform or with IL2CPP. Measure incremental GC separately.

```sh
rg -n -g '*.cs' 'OnAudioFilterRead|PCMReaderCallback|PCMSetPositionCallback|IAudioGenerator|AudioClip\.Create' Assets Packages Library/PackageCache
```

## Decide when to switch over

Compare level-matched captures on headphones and speakers. Record RMS, LUFS, true peak, invalid samples, clicks, onset latency and block-time percentiles. Check managed allocations over a warmed scene separately from GC dropout testing. A zero-allocation frame and uninterrupted mixer callbacks answer different questions.

Use the [acceptance gates](SPEC_03_UNITY_API_EDITOR_BENCH.md) for the actual decision. Keep a reversible scene or routing switch until the replacement is verified. One listener, generic HRTF, desktop integration status and unsupported console targets can affect whether an entire project can move.
