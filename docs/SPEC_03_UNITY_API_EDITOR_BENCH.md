# SPEC 03: Unity API, Authoring, Klang Studio, Benchmark Gates

Status: **frozen for Phase 2**. Nothing described here is implemented yet except `Runtime/Core/KlangContracts.cs`.

- Every C# block that starts with `// file:` is normative and compiles as C# 9.0 against Unity 6000.3.30f1. Phase 2 extracts these blocks verbatim (section 12) before the tracks fan out.
- `SPEC_01` owns the C ABI, mixer and scheduling. `SPEC_02` owns materials, contact maths, acoustics maths and voice framing. This file owns C#, assets, the Editor and the gates. Ids and enum values here copy theirs; on a conflict the owner wins.
- `SPEC_01` was still a draft (`klang.h` v1.0, not merged) when this was frozen. Section 3.3 lists what to re-check when it lands.

## 1. Decisions

| # | Decision | Why |
|---|---|---|
| D1 | The primary output is a **native Unity audio plug-in effect** (`native/klang-unity-plugin`). `OnAudioFilterRead` is the fallback. | Measured: only the native path survives a garbage collection (section 4). |
| D2 | Klang never runs managed code on the audio thread while the native output is active. | One managed audio callback anywhere in the process brings the dropouts back (section 4). |
| D3 | Every runtime call returns `KlangResult` or `KlangResult<T>` and never throws. | `AGENTS.md` section 1. |
| D4 | `default(KlangResult)` is a failure. | A forgotten assignment must not look like success (same rule as NOPE). |
| D5 | Services are small interfaces, all implemented by `KlangEngine`. `KlangRuntimeHost` is optional. | Works with VContainer and with no setup at all. |
| D6 | Assets are text, one per file, with no view state and no baked data inside. | Clean Git diffs. Baked data goes to `Library/` and to the player build, never to the repository. |
| D7 | Minimum Unity is 6000.0. CI and the host project use 6000.3. | The contracts compile on 6000.0, 6000.3, 6000.7 and 7000.0.0b2; the package with all blocks below imports on 6000.0 and 6000.3. |

## 2. Contracts: `Runtime/Core/KlangContracts.cs` (frozen)

| Type | Size | Rule |
|---|---|---|
| `KlangError` | 4 B | Append-only. `KlangResult.FromNative` maps each `KlangStatus` (0 to -13) by a table; an unknown status becomes `NativeFailure`. |
| `KlangResult`, `KlangResult<T>` | 4 B, `T` + 4 B | `IsOk`, `Error`, `Value`, `TryGetValue`, `ValueOr`, `Match`. `Value` of a failure is `default`; NOPE throws there, Klang must not. |
| `KlangId`, `KlangRtpcId` | 8 B | FNV-1a 64 of the UTF-8 name. 0 means none. Two types, so an event id cannot be passed as a parameter id. |
| `KlangHandle` | 8 B | Bits 0-23 index, 24-47 generation, 48-63 engine token. Generation 0 is never issued. One event may own several native voices, so it is not a `KlangVoiceId`. |
| `KlangMaterialKind` | 1 B | The 16 ids of `SPEC_02`, `WoodSoft` = 0 to `WaterSurface` = 15. There is no "none": an unknown collider is `StoneConcrete`. |
| `KlangBusKind`, `KlangQuantize`, `KlangSpatialMode` | 1 B | The values of `KLANG_BUS_*`, `KLANG_QUANTIZE_*`, `KLANG_SPATIAL_*`. |
| `KlangAcousticProbeSnapshot` | 128 B | Listener-only room estimate. Copied field by field into the native structs, never cast. |

A plain .NET test of this file passes: sizes, published FNV vectors, Korean and emoji names, lone surrogates, every native status through `FromNative`, and 0 B allocated over 100,000 iterations.

Usage (the failure is part of the signature, and `static` lambdas allocate nothing):

```csharp
static readonly KlangId PotHit = KlangId.From("Foley/Pot/Hit");

if (!_klang.Play(new KlangPlayRequest(PotHit).At(transform.position)).TryGetValue(out var voice)) return;
_klang.SetRtpc(voice, KlangRtpcId.Wetness, 0.8f);

string text = _klang.Play(new KlangPlayRequest(PotHit))
    .Match(this, static (h, self) => "playing", static (e, self) => e.ToString());
```

`CooldownActive` and `PolyphonyLimitReached` are normal outcomes, not bugs: gameplay code ignores them, and Klang Studio counts them.

## 3. Runtime API

### 3.1 Values

```csharp
// file: Runtime/Core/KlangRequests.cs
#nullable enable
using System;
using System.Runtime.InteropServices;
using UnityEngine;

namespace Klang
{
    [Flags]
    public enum KlangPlayFlags : byte { None = 0, StartPaused = 1, IgnoreCooldown = 2, Preview = 4 }

    /// <summary>What lies on the surface; the ids of SPEC_02. One per contact, they do not combine.</summary>
    public enum KlangSurfaceModifier : byte { Dry = 0, Wet = 1, Gravel = 2, Snow = 3, Grass = 4, Dust = 5 }

    /// <summary>Voice-chat colour; the ids of SPEC_02.</summary>
    public enum KlangVoiceFx : byte { Clean = 0, WalkieTalkie = 1, TinCan = 2 }

    public enum KlangEngineState : byte { Stopped = 0, Running = 1, Suspended = 2, Faulted = 3 }

    public enum KlangOutputKind : byte { None = 0, NativeMixerEffect = 1, ManagedFilter = 2, Offline = 3 }

    /// <summary>What to play and how. Immutable: every method returns a changed copy, so a base request can be reused.</summary>
    [StructLayout(LayoutKind.Sequential)]
    public struct KlangPlayRequest
    {
        public KlangId Event { get; private set; }
        public Vector3 Position { get; private set; }
        public Vector3 Velocity { get; private set; }
        public float GainDb { get; private set; }
        public float PitchSemitones { get; private set; }
        public uint Seed { get; private set; }
        public bool HasPosition { get; private set; }
        public KlangQuantize Quantize { get; private set; }
        public KlangPlayFlags Flags { get; private set; }

        public KlangPlayRequest(KlangId eventId) : this() => Event = eventId;

        public readonly KlangPlayRequest At(Vector3 position, Vector3 velocity = default)
        { var r = this; r.Position = position; r.Velocity = velocity; r.HasPosition = true; return r; }
        public readonly KlangPlayRequest WithGain(float decibels) { var r = this; r.GainDb = decibels; return r; }
        public readonly KlangPlayRequest WithPitch(float semitones) { var r = this; r.PitchSemitones = semitones; return r; }
        /// <summary>Fixes the random choices, for tests and replays. 0 takes the engine's own sequence.</summary>
        public readonly KlangPlayRequest WithSeed(uint seed) { var r = this; r.Seed = seed; return r; }
        public readonly KlangPlayRequest On(KlangQuantize grid) { var r = this; r.Quantize = grid; return r; }
        public readonly KlangPlayRequest With(KlangPlayFlags flags) { var r = this; r.Flags |= flags; return r; }
    }

    /// <summary>One contact between two materials: the input of the material matrix.</summary>
    [StructLayout(LayoutKind.Sequential)]
    public readonly struct KlangImpact
    {
        public readonly Vector3 Position;
        /// <summary>Closing speed along the contact normal, m/s.</summary>
        public readonly float NormalSpeed;
        /// <summary>Effective mass m1*m2/(m1+m2), kg.</summary>
        public readonly float EffectiveMass;
        /// <summary>0..1. From 0.2 up it selects the Wet overlay, whatever <see cref="Modifier"/> says (SPEC_02).</summary>
        public readonly float Wetness;
        public readonly KlangMaterialKind Striker;
        public readonly KlangMaterialKind Target;
        public readonly KlangSurfaceModifier Modifier;

        public KlangImpact(KlangMaterialKind striker, KlangMaterialKind target, Vector3 position, float normalSpeed,
            float effectiveMass, KlangSurfaceModifier modifier = KlangSurfaceModifier.Dry, float wetness = 0f)
        {
            Striker = striker; Target = target; Position = position;
            NormalSpeed = normalSpeed; EffectiveMass = effectiveMass; Modifier = modifier; Wetness = wetness;
        }
    }

    [StructLayout(LayoutKind.Sequential)]
    public struct KlangListenerPose { public Vector3 Position, Forward, Up, Velocity; }

    /// <summary>Per-voice path to the listener. Occlusion 0 is clear and 1 is blocked; the cutoff applies to what gets through and fades out below an occlusion of 0.25.</summary>
    [StructLayout(LayoutKind.Sequential)]
    public struct KlangObstruction { public float Occlusion, TransmissionLowPassHz; }

    /// <summary>One meter frame of a bus. Peaks and RMS are linear, gain reduction is in dB, 0 or more.</summary>
    [StructLayout(LayoutKind.Sequential)]
    public struct KlangBusMeter { public float PeakL, PeakR, RmsL, RmsR, TruePeakL, TruePeakR, LufsMomentary, LufsShortTerm, LufsIntegrated, GainReductionDb; }

    [StructLayout(LayoutKind.Sequential)]
    public struct KlangEngineStats
    {
        public int RealVoices, VirtualVoices;
        public long VoicesStolen, CommandsRejected, SanitizedSamples, PcmUnderruns;
        public float BlockMicrosLast, BlockMicrosAverage, BlockMicrosPeak, CpuLoad;
        public long NativeBytes, SampleBytes;
        public int SampleRate, BlockFrames;
        public KlangOutputKind Output;
        /// <summary>Whether the audio thread is attached to the scripting runtime, so collections can interrupt it: 0 unknown, 1 no, 2 yes.</summary>
        public byte AudioThreadAttached;
    }

    [StructLayout(LayoutKind.Sequential)]
    public struct KlangVoiceInfo
    {
        public KlangHandle Handle; public KlangId Event; public Vector3 Position;
        public float Audibility, Occlusion; public KlangBusKind Bus; public byte IsVirtual;
    }

    [StructLayout(LayoutKind.Sequential)]
    public struct KlangMusicPosition { public KlangId Segment; public int Bar, Beat; public float BeatPhase, Bpm; public long NextBeatSample, NextBarSample; }

    /// <summary>Live level of a voice-chat stream, for lip sync and head swell. PitchHz is 0 when unvoiced.</summary>
    [StructLayout(LayoutKind.Sequential)]
    public struct KlangVoiceLevel { public float Rms, Peak, PitchHz, PitchConfidence; public byte IsSpeaking; }
}
```

### 3.2 Services

```csharp
// file: Runtime/Core/IKlangEngine.cs
#nullable enable
using System;
using UnityEngine;

namespace Klang
{
    /// <summary>
    /// Playback. Main thread only. Calls queue commands for the audio thread; they never allocate or throw, and a full
    /// queue returns <see cref="KlangError.CommandQueueFull"/>. Parameter curves are evaluated here, not in native code.
    /// </summary>
    public interface IKlangEngine
    {
        KlangEngineState State { get; }
        KlangResult<KlangHandle> Play(in KlangPlayRequest request);
        KlangResult Stop(KlangHandle handle, float fadeSeconds = 0.02f);
        KlangResult SetPaused(KlangHandle handle, bool paused);
        KlangResult SetMotion(KlangHandle handle, Vector3 position, Vector3 velocity);
        KlangResult SetObstruction(KlangHandle handle, in KlangObstruction obstruction);
        KlangResult SetRtpc(KlangHandle handle, KlangRtpcId parameter, float value);
        KlangResult SetGlobalRtpc(KlangRtpcId parameter, float value);
        KlangResult SetSwitch(KlangHandle handle, KlangId group, KlangId value);
        KlangResult SetListener(in KlangListenerPose pose);
        KlangResult SetRoom(in KlangAcousticProbeSnapshot room);
        bool IsPlaying(KlangHandle handle);
    }

    /// <summary>Material-pair Foley: matrix lookup, sample layers and modal or stick-slip synthesis in one call.</summary>
    public interface IKlangFoley
    {
        KlangResult<KlangHandle> Strike(in KlangImpact impact);
        KlangResult<KlangHandle> BeginScrape(in KlangImpact contact);
        KlangResult UpdateScrape(KlangHandle scrape, Vector3 position, float tangentialSpeed, float normalForce);
    }

    public interface IKlangMixer
    {
        KlangResult SetBusGain(KlangBusKind bus, float decibels, float fadeSeconds = 0.05f);
        KlangResult SetBusMute(KlangBusKind bus, bool muted);
        KlangResult SetSnapshot(KlangId snapshot, float weight, float fadeSeconds = 0.5f);
        bool TryReadMeter(KlangBusKind bus, out KlangBusMeter meter);
    }

    public interface IKlangMusic
    {
        KlangResult<KlangHandle> PlayTrack(KlangId track, KlangQuantize at = KlangQuantize.Immediate);
        KlangResult TransitionTo(KlangId segment, KlangQuantize at = KlangQuantize.NextBar);
        KlangResult SetStemGain(KlangId stem, float decibels, float fadeSeconds = 0.5f);
        KlangResult PlayStinger(KlangId stinger, KlangQuantize at = KlangQuantize.NextBeat);
        KlangResult StopTrack(float fadeSeconds = 1f, KlangQuantize at = KlangQuantize.Immediate);
        bool TryReadPosition(out KlangMusicPosition position);
    }

    /// <summary>
    /// Voice-chat streams: ordered mono PCM at 16, 24 or 48 kHz. <c>Write</c> may run on one thread per stream and returns
    /// how many frames fitted; the rest is dropped by the caller. Jitter buffering, codec and echo cancellation are upstream.
    /// </summary>
    public interface IKlangVoiceChat
    {
        KlangResult<KlangHandle> OpenStream(int sampleRate, KlangSpatialMode mode, KlangVoiceFx fx = KlangVoiceFx.Clean);
        KlangResult<int> Write(KlangHandle stream, ReadOnlySpan<float> mono);
        bool TryReadLevel(KlangHandle stream, out KlangVoiceLevel level);
        KlangResult CloseStream(KlangHandle stream);
    }

    public interface IKlangTelemetry
    {
        bool TryReadStats(out KlangEngineStats stats);
        /// <summary>Fills the span with the most audible voices first and returns how many it wrote.</summary>
        int CopyVoices(Span<KlangVoiceInfo> destination);
    }
}
```

`KlangEngine : IKlangEngine, IKlangFoley, IKlangMixer, IKlangMusic, IKlangVoiceChat, IKlangTelemetry, IDisposable`. Its factory is `static KlangResult<KlangEngine> Create(in KlangEngineConfig config, KlangBankSO bank)`. `Create`, bank loading and `Dispose` may allocate; nothing else may. Track A defines `KlangEngineConfig` and `KlangSettings`.

```csharp
// VContainer: one engine, injected as the interfaces a class needs.
builder.RegisterInstance(engine).AsImplementedInterfaces();
sealed class PotView { public PotView(IKlangFoley foley) { /* ... */ } }

// No setup: the first component that needs an engine starts the host with the project's KlangSettings.
KlangRuntimeHost.Engine.Play(new KlangPlayRequest(PotHit));
```

Host rules:
- `KlangRuntimeHost` starts nothing when an engine already exists, so DI projects and components share one engine.
- Without an engine, `KlangRuntimeHost.Engine` is a null object that returns `EngineNotRunning`. It is never `null`.
- Statics reset in `[RuntimeInitializeOnLoadMethod(SubsystemRegistration)]`, so "Enter Play Mode without domain reload" works.
- The engine is stopped in `AssemblyReloadEvents.beforeAssemblyReload` and on quit. The native library must accept a new start after that.

### 3.3 Native binding

`klang.h` (`SPEC_01`) is the source of truth. Track A writes the full binding from it. These are the calls this spec itself depends on:

```csharp
// file: Runtime/Native/KlangNative.cs
#nullable enable
using System.Runtime.InteropServices;

namespace Klang.Native
{
    /// <summary>Raw C ABI. Read every status with <see cref="KlangResult.FromNative"/>. Engine handles are generational, 0 is none.</summary>
    internal static unsafe partial class KlangNative
    {
#if UNITY_IOS && !UNITY_EDITOR
        internal const string Lib = "__Internal";
#else
        // One library: klang-ffi is linked into the Unity plug-in, whose file name must start with "audioplugin".
        internal const string Lib = "audioplugin_klang";
#endif
        [DllImport(Lib)] internal static extern uint klang_abi_version();
        [DllImport(Lib)] internal static extern uint klang_struct_size(uint index);
        /// <summary>Audio thread. Fills the buffer with silence on every error, a stale handle included.</summary>
        [DllImport(Lib)] internal static extern int klang_engine_render_interleaved_f32(ulong engine, float* output, uint frames, uint channels);
        [DllImport(Lib)] internal static extern int klang_pcm_stream_write_f32(ulong engine, ulong stream, float* pcm, uint frames, out uint written);
        /// <summary>Connects the engine to the mixer effect and returns a token, or 0.</summary>
        [DllImport(Lib)] internal static extern ulong klang_unity_plugin_bind_engine(ulong engine);
        /// <summary>Negative: a render call is still running, so keep the engine alive and call again.</summary>
        [DllImport(Lib)] internal static extern int klang_unity_plugin_unbind_callback(ulong token);
    }
}
```

- **`klang_unity_plugin_bind_engine` is a request to `native/klang-unity-plugin`; its draft has only `klang_unity_plugin_bind_callback(render_fn, user_data)`.** C# cannot supply `render_fn` safely: Unity offers no way to read the address of a native export, and a delegate made from the `DllImport` method is a managed callback, which attaches the mixer thread and undoes D1.
- At start C# compares `klang_abi_version` and every `klang_struct_size` with its own structs. A mismatch returns `AbiVersionMismatch` and Klang stays silent; it never guesses.
- Emitter positions go down once per frame through one `klang_voice_set_spatial` array call, not one call per emitter.
- `klang_engine_update` runs once per frame, before events, meters and envelopes are read.
- When `SPEC_01` merges, check these against the final header: status numbers, bus ids, quantize and spatial values, and the two render rules above.

## 4. Output backends

### 4.1 What was measured

Setup: Unity 6000.3.30f1, macOS, Apple M4 Max, Mono, batch mode, 256-frame buffer, 10 stimuli per case. A gap counts when two audio callbacks are more than 12 ms apart; the normal spacing is 5.8 ms. The spin case blocks the main thread for 80 ms without a collection, which rules out main-thread pumping as the cause.

| Path | Idle | Main thread spins 80 ms | `GC.Collect` | Longest gap |
|---|---|---|---|---|
| `OnAudioFilterRead`, Editor (107 ms GC) | 0 gaps | 0 | **9 of 10** | 110 ms |
| `OnAudioFilterRead`, Mono player (29 ms GC) | 0 | 0 | **10 of 10** | 35 ms |
| `IAudioGenerator` + Burst, Editor (97 ms GC) | 0 | 0 | **10 of 10** | 99 ms |
| **Native mixer effect, Editor (94 ms GC)** | 0 | 0 | **0 of 10** | 5.9 ms |
| Native effect plus one unrelated `OnAudioFilterRead` (94 ms GC) | 0 | 0 | **9 of 10** | 87 ms |

A Unity staff comment gives the reason for the first two rows: the audio thread [gets attached to the scripting thread](https://issuetracker.unity3d.com/issues/audio-stuttering-occurs-when-heavy-processing-is-performed-while-onaudiofilterread-is-in-use) and is then open to GC interrupts.

**Gate U4 repeats this with the whole engine** (`Tests/PlayMode/KlangCollectionTests.cs`): 64 moving emitters, contacts, a voice stream and music play while the managed heap holds millions of objects. The mixer thread times its own callbacks with `klang_unity_plugin_take_longest_gap_us`, and the sample clock shows how much audio is missing against the wall clock. Buffer period 5.33 ms, limit two periods (10.67 ms):

| Where | Output | `GC.Collect` | Dropouts | Longest gap | Most audio lost |
|---|---|---|---|---|---|
| 6000.3.30f1 Editor, Mono | **Native effect** | 83 to 238 ms | **0 of 10** | 5.84 ms | 6.9 ms |
| | Managed filter | 74 to 80 ms | 10 of 10 | | 81.1 ms |
| 6000.3.30f1 macOS player, Mono | **Native effect** | 75 to 92 ms | **0 of 10** | 5.83 ms | 2.7 ms |
| | Managed filter | 72 to 89 ms | 10 of 10 | | 85.9 ms |
| 7000.0.0b2 Editor, CoreCLR | **Native effect** | 39 to 138 ms | **0 of 10** | 5.84 ms | 5.7 ms |
| | Managed filter | 40 to 44 ms | 10 of 10 | | 40.5 ms |

The clock advances in whole buffers and is read from the main thread, so a loss below two periods is granularity, not a dropout. Idle rounds and rounds with an 80 ms spin had 0 of 10 dropouts in every row.

Not measured: IL2CPP, Windows, Linux, mobile, the generator in a player build, and ordinary incremental collections (the test forces full ones). Nobody should claim GC immunity for a platform before U4 has run on it.

### 4.2 Primary: native mixer effect

1. `audioplugin_klang` (crate `native/klang-unity-plugin`) exports `UnityGetAudioEffectDefinitions` with the effect "Klang Master Output". Its importer has *Load on startup* enabled.
2. The package ships `KlangOutput.mixer` with that effect on one group.
3. A hidden `AudioSource` (`HideAndDontSave`) loops one second of silence into the group. This keeps the group from being suspended when it is quiet. The same setup ran in Edit Mode in the probe, so Klang Studio auditions through the same path as the game.
4. The effect callback renders straight from the bound engine. With no engine bound it writes silence.

Source settings: `priority = 0`, `spatialBlend = 0`, `loop = true`, `ignoreListenerPause = true` (Klang has its own pause). `AudioListener.volume` still applies.

### 4.3 Fallback: `OnAudioFilterRead`

Used only when the native effect is unavailable, or when the project asks for it. The engine never runs both.

```csharp
// file: Runtime/Output/KlangFilterOutput.cs
#nullable enable
using System;
using System.Threading;
using Klang.Native;
using UnityEngine;

namespace Klang.Output
{
    /// <summary>
    /// Fallback output on a hidden AudioSource. It attaches the audio thread to the scripting runtime, so a garbage
    /// collection can interrupt all sound in the process: use the native output wherever it exists.
    /// </summary>
    [ExecuteAlways, AddComponentMenu(""), RequireComponent(typeof(AudioSource))]
    internal sealed class KlangFilterOutput : MonoBehaviour
    {
        private long _engine;

        /// <summary>
        /// 0 disconnects. A callback that still holds the old handle is safe: destroying an engine waits for its render,
        /// and a stale handle renders silence.
        /// </summary>
        internal void Bind(ulong engine) => Volatile.Write(ref _engine, unchecked((long)engine));

        private unsafe void OnAudioFilterRead(float[] data, int channels)
        {
            ulong engine = unchecked((ulong)Volatile.Read(ref _engine));
            if (engine == 0UL)
            {
                Array.Clear(data, 0, data.Length);
                return;
            }

            fixed (float* output = data)
            {
                KlangNative.klang_engine_render_interleaved_f32(engine, output, (uint)(data.Length / channels), (uint)channels);
            }
        }
    }
}
```

`fixed` is enough, and no `GCHandle` is needed: the pointer lives only for the call. Unity also passed the same `float[]` on every call in the probe.

### 4.4 Rules for all backends

- Take the sample rate from `AudioSettings.outputSampleRate`; never assume 48 kHz. Rebuild rate-dependent state on `OnAudioConfigurationChanged`.
- A new project used 1024-frame buffers in the probe (21.3 ms at 48 kHz); "Best Latency" is 256 (5.33 ms). The Klang setup page offers 256 or 512 but never changes the project silently.
- When the device rate differs from Unity's rate, the OS may ask for two blocks back to back. The probe machine showed this: 48 kHz mix, 44.1 kHz device. The block budget must therefore leave room for two blocks.
- Unity renders the project's speaker mode. The native render call takes the channel count (up to 8) and owns the layout.
- [Web does not support `OnAudioFilterRead`](https://docs.unity.com/en-us/engine/6000.3/script-reference/unityengine/monobehaviour/onaudiofilterread) and Klang ships no Web library, so `Create` returns `PlatformNotSupported` there.

### 4.5 Klang Doctor

A check in Klang Studio and in the CLI. It warns when:
- project or package code implements `OnAudioFilterRead`, uses a PCM reader callback, or implements `IAudioGenerator` (this removes the GC immunity of D1);
- "Disable Unity Audio" is on, the Editor's *Mute Audio* is on, or the native plug-in is missing for the build target.

`KlangEngineStats.AudioThreadAttached` reports the same at runtime where the native side can find out, and 0 (unknown) elsewhere. The Profiler shows "GC-safe" only for a definite no.

### 4.6 Roadmap: `IAudioGenerator`

The scriptable audio pipeline exists in 6000.3. It is **not** the way around garbage collection there (table above), so it is not on the critical path. Look at it again when Unity ships scriptable mixer effects, or a generator path that does not attach the audio thread. Whoever does must rerun gate U4 first.

## 5. Authoring assets

Rules that keep diffs clean:
- Force Text serialization, one asset per event, track, mixer, snapshot and material.
- Assets are addressed by a readable key such as `Foley/Pot/Hit`; its hash is the `KlangId`. Import fails on a duplicate key or on a hash collision, and names both assets.
- Lists that have no meaningful order (matrix cells, curves) are sorted on save. Node ids are stable and never reused.
- Window layout, zoom and selection live in `UserSettings/`. Peaks, baked curves and native tables live in `Library/`.

```csharp
// file: Runtime/Authoring/KlangAssetSO.cs
#nullable enable
using System;
using UnityEngine;

namespace Klang.Authoring
{
    /// <summary>Base of every Klang asset: a readable key whose hash is the runtime id.</summary>
    public abstract class KlangAssetSO : ScriptableObject
    {
        [SerializeField, Tooltip("Unique, readable, stable: Foley/Pot/Hit")] private string _key = "";
        [NonSerialized] private KlangId _id;

        public string Key => _key;
        public KlangId Id => _id.IsValid ? _id : _id = KlangId.From(_key);
        protected virtual void OnValidate() => _id = default;
    }

    [Serializable] public struct KlangRange
    {
        public float min, max;
        public KlangRange(float min, float max) { this.min = min; this.max = max; }
    }

    /// <summary>Maps one parameter to one target. Baked to a 64-point table, so no AnimationCurve runs at runtime.</summary>
    [Serializable] public sealed class KlangRtpcCurve
    {
        public enum Target : byte { GainDb, PitchSemitones, LowPassHz, HighPassHz, ReverbSendDb, NodeWeight, SynthBrightness, SynthDamping }
        public string parameter = "Velocity";
        public Target target;
        [Tooltip("Node id, or 0 for the whole event")] public int nodeId;
        public AnimationCurve curve = AnimationCurve.Linear(0f, 0f, 1f, 1f);
        [Min(0f)] public float smoothingSeconds = 0.02f;
    }
}
```

```csharp
// file: Runtime/Authoring/KlangNodes.cs
#nullable enable
using System;
using System.Collections.Generic;
using UnityEngine;

namespace Klang.Authoring
{
    /// <summary>One node of an event graph. The graph is a flat list; children are ids, so moving a branch is a one-line diff.</summary>
    [Serializable] public abstract class KlangNode
    {
        public int id;
        public string label = "";
        public float gainDb;
        public List<int> children = new List<int>();
    }

    [Serializable] public sealed class KlangSampleNode : KlangNode
    {
        public AudioClip? clip;
        public bool loop;
        [Min(0f)] public float startOffsetSeconds, fadeInSeconds, fadeOutSeconds;
    }

    [Serializable] public sealed class KlangRandomNode : KlangNode
    {
        [Tooltip("One weight per child")] public List<float> weights = new List<float>();
        [Min(0), Tooltip("Do not repeat the last N picks")] public int avoidRepeats = 1;
    }

    [Serializable] public sealed class KlangSequenceNode : KlangNode
    {
        public enum Advance : byte { PerPlay, Continuous }
        public Advance advance;
        public bool restartOnStop = true;
    }

    [Serializable] public sealed class KlangSwitchNode : KlangNode
    {
        public string group = "Surface";
        [Tooltip("One value per child")] public List<string> values = new List<string>();
        [Min(0f)] public float crossfadeSeconds = 0.05f;
    }

    [Serializable] public sealed class KlangBlendNode : KlangNode
    {
        public string parameter = "Velocity";
        [Tooltip("Parameter position of each child; neighbours crossfade at equal power")] public List<float> positions = new List<float>();
    }

    [Serializable] public sealed class KlangTimelineNode : KlangNode
    {
        [Serializable] public struct Clip { public int nodeId; public float startSeconds, durationSeconds, fadeInSeconds, fadeOutSeconds; }
        public List<Clip> clips = new List<Clip>();
        [Min(0f)] public float loopStartSeconds, loopEndSeconds;
    }

    /// <summary>Struck resonator bank. SPEC_01 and SPEC_02 own the maths.</summary>
    [Serializable] public sealed class KlangModalSynthNode : KlangNode
    {
        [Serializable] public struct Mode { public float frequencyHz, relativeGain, t60Seconds; }
        public KlangMaterialKind striker = KlangMaterialKind.WoodHard, target = KlangMaterialKind.EnamelPot;
        [Tooltip("Empty: the target's 8 built-in modes. Up to 16")] public List<Mode> modes = new List<Mode>();
        [Range(0f, 1f)] public float hardness = 0.5f, strikePosition = 0.3f;
        [Min(0.1f)] public float sizeScale = 1f, dampingScale = 1f, brightness = 1f;
    }

    /// <summary>Continuous source: scrape (friction), rope, water, wind, air jet or character gibberish.</summary>
    [Serializable] public sealed class KlangContinuousSynthNode : KlangNode
    {
        /// <summary>The values of KLANG_CONTINUOUS_*.</summary>
        public enum Model : byte { Friction = 0, RopeCreak = 1, Water = 2, Wind = 3, AirJet = 4, Gibberish = 5 }
        public Model model;
        public KlangMaterialKind body = KlangMaterialKind.HollowPlank, surface = KlangMaterialKind.StoneConcrete;
        [Range(0f, 1f)] public float roughness = 0.5f, tension = 0.3f, turbulence = 0.3f;
        [Min(0f)] public float flowLitresPerSecond = 0.5f, nozzlePressureKpa = 20f;
        [Header("Gibberish")] public float pitchHz = 180f, syllablesPerSecond = 4f, formantShift = 1f;
        [Range(0f, 1f)] public float breathiness = 0.2f;
    }
}
```

```csharp
// file: Runtime/Authoring/KlangEventSO.cs
#nullable enable
using System;
using System.Collections.Generic;
using UnityEngine;

namespace Klang.Authoring
{
    [CreateAssetMenu(menuName = "Klang/Event", fileName = "KlangEvent")]
    public sealed class KlangEventSO : KlangAssetSO
    {
        public enum Steal : byte { RejectNew, Oldest, Quietest, Farthest }

        [Header("Routing")] public KlangBusKind bus = KlangBusKind.Sfx;
        public KlangSpatialMode spatial = KlangSpatialMode.Hrtf;
        [Range(-80f, 12f), Tooltip("Room reverb send; -80 is off")] public float reverbSendDb = -12f;
        public KlangAttenuationSO? attenuation;

        [Header("Variance, picked per play")] public KlangRange gainDb = new KlangRange(-1.5f, 0f);
        public KlangRange pitchSemitones = new KlangRange(-0.5f, 0.5f);

        [Header("Limits")] [Min(0f)] public float cooldownSeconds;
        [Range(1, 64)] public int maxInstances = 8;
        public Steal steal = Steal.Quietest;
        [Range(0, 255), Tooltip("Higher survives longer when voices run out")] public int priority = 128;
        [Tooltip("Keep playing silently when inaudible, instead of ending")] public bool virtualize = true;

        [Header("Graph")] public int rootId = 1;
        [SerializeReference] public List<KlangNode> nodes = new List<KlangNode>();
        public List<KlangRtpcCurve> parameters = new List<KlangRtpcCurve>();
    }
}
```

```csharp
// file: Runtime/Authoring/KlangAttenuationSO.cs
#nullable enable
using UnityEngine;

namespace Klang.Authoring
{
    [CreateAssetMenu(menuName = "Klang/Attenuation", fileName = "KlangAttenuation")]
    public sealed class KlangAttenuationSO : KlangAssetSO
    {
        /// <summary>The values of KLANG_ROLLOFF_*. A curve is baked to 32 points; one engine holds 16 different curves.</summary>
        public enum Model : byte { InverseSquare = 0, Log = 1, Linear = 2, Curve = 3 }
        public Model model = Model.InverseSquare;
        [Min(0.01f)] public float minDistance = 1f, maxDistance = 60f;
        public AnimationCurve gainByDistance = AnimationCurve.EaseInOut(0f, 1f, 1f, 0f);
        [Range(0f, 360f)] public float innerCone = 360f, outerCone = 360f;
        public float outerConeGainDb = -12f;
        [Range(0f, 1f)] public float airAbsorption = 1f, doppler = 1f;
    }
}
```

```csharp
// file: Runtime/Authoring/KlangMaterialMatrixSO.cs
#nullable enable
using System;
using System.Collections.Generic;
using UnityEngine;

namespace Klang.Authoring
{
    /// <summary>
    /// Striker x target x surface modifier, ordered: mallet on pot is not pot on mallet. Only authored cells are stored.
    /// At load it becomes the fixed 1,536-entry table of SPEC_02: exact cell, then the Dry cell plus the procedural
    /// modifier, then the procedural default of the pair. So an empty matrix already makes a sound for every pair.
    /// </summary>
    [CreateAssetMenu(menuName = "Klang/Material Matrix", fileName = "KlangMaterialMatrix")]
    public sealed class KlangMaterialMatrixSO : KlangAssetSO
    {
        [Serializable] public sealed class Cell
        {
            public KlangMaterialKind striker, target;
            public KlangSurfaceModifier modifier = KlangSurfaceModifier.Dry;

            [Header("Layers: transient, body, surface")]
            [Tooltip("Empty: filtered impulse")] public List<AudioClip?> transients = new List<AudioClip?>();
            [Tooltip("Empty: the target's 8 built-in modes. Up to 16")] public List<KlangModalSynthNode.Mode> modes = new List<KlangModalSynthNode.Mode>();
            [Tooltip("Optional sample tail under the modes")] public List<AudioClip?> tails = new List<AudioClip?>();
            [Tooltip("Empty: procedural splash, grit, crunch, rustle or puff")] public List<AudioClip?> surface = new List<AudioClip?>();
            public Vector3 layerGainDb;

            [Header("Tuning, 1 is unchanged")] [Min(0.1f)] public float sizeScale = 1f;
            [Min(0.1f)] public float dampingScale = 1f, brightness = 1f;
            [Min(0f), Tooltip("m/s; slower contacts are silent")] public float minSpeed = 0.15f;
            [Header("Scrape")] [Range(0f, 1f)] public float roughness = 0.5f, tension = 0.3f;
        }

        public KlangBusKind bus = KlangBusKind.Foley;
        [Range(1, 64)] public int maxInstances = 16;
        public List<Cell> cells = new List<Cell>();
    }
}
```

```csharp
// file: Runtime/Authoring/KlangMixerSO.cs
#nullable enable
using System;
using System.Collections.Generic;
using UnityEngine;

namespace Klang.Authoring
{
    [Serializable] public abstract class KlangDsp { public bool bypass; }
    [Serializable] public sealed class KlangEqDsp : KlangDsp
    {
        public enum Shape : byte { LowShelf, Peak, HighShelf, LowPass, HighPass }
        [Serializable] public struct Band { public Shape shape; public float frequencyHz, gainDb, q; }
        [Tooltip("Up to 4 bands")] public List<Band> bands = new List<Band>();
    }
    [Serializable] public sealed class KlangCompressorDsp : KlangDsp
    { public float thresholdDb = -18f, ratio = 3f, attackMs = 10f, releaseMs = 120f, kneeDb = 6f, makeupDb; }
    [Serializable] public sealed class KlangReverbDsp : KlangDsp
    { public float decaySeconds = 1.2f, preDelayMs = 12f, damping = 0.5f, wetDb = -12f; [Tooltip("Follow the acoustic scanner")] public bool followRoom = true; }
    [Serializable] public sealed class KlangDelayDsp : KlangDsp
    { public float timeMs = 250f, feedback = 0.3f, wetDb = -14f; public bool syncToMusic; }
    [Serializable] public sealed class KlangSaturatorDsp : KlangDsp
    { public float driveDb = 6f, toneHz = 12000f, outputDb; }
    [Serializable] public sealed class KlangRadioDsp : KlangDsp
    { public float lowCutHz = 350f, highCutHz = 3200f, drive = 0.4f, noiseDb = -48f; }

    /// <summary>Bus tree with one effect rack per bus. The Master bus always ends in the -0.3 dBTP limiter; it cannot be removed.</summary>
    [CreateAssetMenu(menuName = "Klang/Mixer", fileName = "KlangMixer")]
    public sealed class KlangMixerSO : KlangAssetSO
    {
        [Serializable] public sealed class Bus
        {
            public string name = "";
            public KlangBusKind id, parent;
            [Range(-80f, 12f)] public float gainDb, reverbSendDb = -80f;
            [Tooltip("Up to 8 slots"), SerializeReference] public List<KlangDsp> rack = new List<KlangDsp>();
        }

        /// <summary>Sidechain: while <see cref="trigger"/> is loud, <see cref="target"/> goes down.</summary>
        [Serializable] public sealed class DuckRule
        {
            public KlangBusKind trigger = KlangBusKind.Voice, target = KlangBusKind.Music;
            public float thresholdDb = -30f, depthDb = -9f;
            [Min(0f)] public float attackMs = 40f, holdMs = 200f, releaseMs = 400f;
        }

        public List<Bus> buses = new List<Bus>();
        public List<DuckRule> ducking = new List<DuckRule>();
    }
}
```

```csharp
// file: Runtime/Authoring/KlangSnapshotSO.cs
#nullable enable
using System;
using System.Collections.Generic;
using UnityEngine;

namespace Klang.Authoring
{
    /// <summary>Overrides on top of the mixer, blended by weight. Buses that are not listed keep their value.</summary>
    [CreateAssetMenu(menuName = "Klang/Snapshot", fileName = "KlangSnapshot")]
    public sealed class KlangSnapshotSO : KlangAssetSO
    {
        [Serializable] public struct BusOverride { public KlangBusKind bus; public float gainDb, lowPassHz, reverbSendDb; }
        [Range(0, 255), Tooltip("Higher wins when two snapshots set the same bus")] public int priority = 100;
        [Min(0f)] public float fadeInSeconds = 0.5f, fadeOutSeconds = 0.8f;
        public List<BusOverride> overrides = new List<BusOverride>();
    }
}
```

```csharp
// file: Runtime/Authoring/KlangMusicTrackSO.cs
#nullable enable
using System;
using System.Collections.Generic;
using UnityEngine;

namespace Klang.Authoring
{
    [CreateAssetMenu(menuName = "Klang/Music Track", fileName = "KlangMusicTrack")]
    public sealed class KlangMusicTrackSO : KlangAssetSO
    {
        [Serializable] public struct Stem { public string name; public float gainDb; [Tooltip("Optional: parameter that fades this stem")] public string parameter; }
        [Serializable] public sealed class Segment
        {
            public string name = "Intro";
            [Min(1)] public int bars = 8;
            public bool loop = true;
            [Tooltip("One clip per stem, same order and length")] public List<AudioClip?> clips = new List<AudioClip?>();
            [Tooltip("Bars where a NextMarker transition may leave")] public List<int> exitBars = new List<int>();
        }
        [Serializable] public struct Transition { public string from, to; public KlangQuantize at; public float fadeSeconds; [Tooltip("Optional bridge segment: runs as two transitions")] public string via; [Tooltip("Enter at the same bar and beat")] public bool keepPosition; }
        [Serializable] public struct Stinger { public string name; public AudioClip? clip; public KlangQuantize at; public float duckDb; }

        [Range(20f, 400f)] public float bpm = 120f;
        [Range(1, 16)] public int beatsPerBar = 4;
        [Tooltip("2, 4, 8 or 16")] public int beatUnit = 4;
        [Tooltip("Up to 8")] public List<Stem> stems = new List<Stem>();
        public List<Segment> segments = new List<Segment>();
        [Tooltip("An empty 'from' or 'to' matches any segment; the most specific rule wins")] public List<Transition> transitions = new List<Transition>();
        public List<Stinger> stingers = new List<Stinger>();
    }
}
```

```csharp
// file: Runtime/Authoring/KlangAcousticMaterialSO.cs
#nullable enable
using System.Collections.Generic;
using UnityEngine;

namespace Klang.Authoring
{
    /// <summary>
    /// Which material a surface is, and how it absorbs and transmits sound. Resolved per collider: component override,
    /// then PhysicsMaterial, then layer, then StoneConcrete.
    /// </summary>
    [CreateAssetMenu(menuName = "Klang/Acoustic Material", fileName = "KlangAcousticMaterial")]
    public sealed class KlangAcousticMaterialSO : KlangAssetSO
    {
        public KlangMaterialKind material = KlangMaterialKind.StoneConcrete;
        public KlangSurfaceModifier modifier = KlangSurfaceModifier.Dry;
        [Tooltip("Off: use the SPEC_02 table for this material")] public bool overrideAcoustics;
        [Header("At 1 kHz and 4 kHz")] [Range(0f, 1f)] public float absorption1k = 0.03f, absorption4k = 0.045f;
        [Range(0f, 80f), Tooltip("dB")] public float transmissionLoss1k = 48f, transmissionLoss4k = 56f;
        [Range(0f, 1f)] public float scattering = 0.26f;
        [Header("Applies to")] public List<PhysicsMaterial> physicsMaterials = new List<PhysicsMaterial>();
        public LayerMask layers;
    }
}
```

```csharp
// file: Runtime/Authoring/KlangBankSO.cs
#nullable enable
using System.Collections.Generic;
using UnityEngine;

namespace Klang.Authoring
{
    /// <summary>
    /// A text list of what loads together. It holds references only: the native data is baked into Library/ and into the
    /// player build, never into the repository.
    /// </summary>
    [CreateAssetMenu(menuName = "Klang/Bank", fileName = "KlangBank")]
    public sealed class KlangBankSO : KlangAssetSO
    {
        public KlangMixerSO? mixer;
        public KlangMaterialMatrixSO? materials;
        public List<KlangEventSO> events = new List<KlangEventSO>();
        public List<KlangMusicTrackSO> music = new List<KlangMusicTrackSO>();
        public List<KlangSnapshotSO> snapshots = new List<KlangSnapshotSO>();
        public List<KlangAcousticMaterialSO> acousticMaterials = new List<KlangAcousticMaterialSO>();
    }
}
```

**For scripts and AI agents.** The same operations the window offers are available without it: `Unity -batchmode -projectPath <p> -executeMethod Klang.Editor.KlangCli.Run -klang <command>`.

| Command | Result |
|---|---|
| `validate` | JSON list of problems: duplicate keys, missing clips, empty graphs, Doctor warnings. Exit code 1 on errors. |
| `export <asset>`, `import <file.json>` | Stable, sorted JSON of one asset, by key instead of GUID, so an agent can write it without knowing Unity YAML. |
| `render <event> --rtpc Velocity=0.8 --seconds 2 --out hit.wav` | WAV through the same engine, plus JSON: true peak, RMS, LUFS, NaN count, largest sample jump, spectral centroid. |
| `matrix --render <folder>` | One WAV per authored cell. |

## 6. Drop-in components

| Component | Fields | Behaviour |
|---|---|---|
| `KlangEmitter` | event, play on enable, stop fade, RTPC defaults | Tracks its transform. Registered in a fixed array; motion goes down in one batch in `LateUpdate`. |
| `KlangListener` | optional head transform | One active listener. A second one warns once and stays idle. |
| `KlangPhysicsImpact` | acoustic material, min impulse, max impacts per frame | Impact and scrape bridge (6.1). |
| `KlangFootstepDriver` | heel and toe transforms, shoe, ground mask, carried mass | The heel-strike and toe-off state machine of `SPEC_02` section 1, run after IK in `LateUpdate`: a 12 cm cast per point, armed above 35 mm, sample-accurate through the crossing fraction. Without heel and toe bones it falls back to one foot transform plus stride length, or to animation events. |
| `KlangAcousticScanner` | rays per frame, layers, max distance, update rate | Room estimate and occlusion (6.2). |
| `KlangVoiceEmitter` | source (microphone or script), voice FX, spatial mode | Proximity voice (6.3). |

All of them use `KlangRuntimeHost.Engine` unless `Construct(IKlangEngine, ...)` injected one.

### 6.1 `KlangPhysicsImpact`

```csharp
// file: Runtime/Components/KlangContactMath.cs
#nullable enable
using UnityEngine;

namespace Klang.Components
{
    /// <summary>Turns a Collision into Klang inputs. Reads single contacts, never the allocating Collision.contacts.</summary>
    public static class KlangContactMath
    {
        /// <summary>False when there is no contact point or the closing speed is below <paramref name="minSpeed"/>.</summary>
        public static bool TryGetImpact(Collision collision, float ownMass, float minSpeed, out Vector3 point, out float normalSpeed, out float effectiveMass)
        {
            point = default; normalSpeed = 0f; effectiveMass = 0f;
            if (collision.contactCount == 0) return false;
            ContactPoint contact = collision.GetContact(0);
            point = contact.point;
            normalSpeed = Mathf.Abs(Vector3.Dot(collision.relativeVelocity, contact.normal));
            Rigidbody other = collision.rigidbody;
            effectiveMass = other != null && !other.isKinematic ? ownMass * other.mass / (ownMass + other.mass) : ownMass;
            return normalSpeed >= minSpeed;
        }

        /// <summary>Sliding speed (m/s) and normal force (N) for the scrape synth.</summary>
        public static void GetSlide(Collision collision, float fixedDeltaTime, out Vector3 point, out float tangentialSpeed, out float normalForce)
        {
            ContactPoint contact = collision.GetContact(0);
            point = contact.point;
            Vector3 normal = contact.normal;
            Vector3 v = collision.relativeVelocity;
            tangentialSpeed = (v - normal * Vector3.Dot(v, normal)).magnitude;
            normalForce = Mathf.Abs(Vector3.Dot(collision.impulse, normal)) / fixedDeltaTime;
        }
    }
}
```

- `OnCollisionEnter` calls `Strike`. When both bodies have the component, the one with the lower instance id plays, so one collision makes one sound.
- `OnCollisionStay` starts a scrape above 0.05 m/s, updates it, and stops it after 80 ms below 0.03 m/s or on exit. The two thresholds stop it from chattering.
- `Physics.reuseCollisionCallbacks` must be on, or Unity allocates per callback. Doctor checks it.

### 6.2 `KlangAcousticScanner`

`SPEC_02` section 3 owns ray layout, room and occlusion maths. This is the Unity side:

| Rays | Direction | Use |
|---|---|---|
| 0 to 5 | listener to world +X, -X, +Y, -Y, +Z, -Z, 40 m | Room box, RT60, early-reflection taps |
| 6 + 5e to 10 + 5e | listener to emitter `e`: centre, then ±0.12 m on two axes across the path | Occlusion and transmission |

A budget of 61 rays per frame covers the room and 11 emitters. Others wait their turn: active voice chat first, then loud moving emitters, then the oldest value.

```csharp
// file: Runtime/Acoustics/KlangScanJobs.cs
#nullable enable
using Unity.Burst;
using Unity.Collections;
using Unity.Jobs;
using Unity.Mathematics;
using UnityEngine;

namespace Klang.Acoustics
{
    /// <summary>Ray layout of one scan. The reducer reads hits with the same indices.</summary>
    public static class KlangScanLayout
    {
        public const int AxisRays = 6, RaysPerEmitter = 5, MaxHitsPerRay = 4;
        public const float AxisDistance = 40f, ShoulderOffset = 0.12f;
        public static int RayCount(int emitters) => AxisRays + emitters * RaysPerEmitter;
    }

    /// <summary>Writes all commands of one scan. Schedule it, then RaycastCommand.ScheduleBatch with MaxHitsPerRay hits.</summary>
    [BurstCompile]
    public struct KlangBuildScanJob : IJobParallelFor
    {
        [ReadOnly] public NativeArray<float3> Emitters;
        public float3 Listener;
        public QueryParameters Query;
        [WriteOnly] public NativeArray<RaycastCommand> Commands;

        public void Execute(int i)
        {
            if (i < KlangScanLayout.AxisRays)
            {
                float3 axis = default;
                axis[i >> 1] = (i & 1) == 0 ? 1f : -1f;
                Commands[i] = new RaycastCommand(Listener, axis, Query, KlangScanLayout.AxisDistance);
                return;
            }

            int ray = (i - KlangScanLayout.AxisRays) % KlangScanLayout.RaysPerEmitter;
            float3 path = Emitters[(i - KlangScanLayout.AxisRays) / KlangScanLayout.RaysPerEmitter] - Listener;
            float distance = math.length(path);
            // An emitter on the listener is clear: a zero-length ray hits nothing.
            float3 forward = distance > 1e-3f ? path / distance : new float3(0f, 0f, 1f);
            float3 side = math.normalize(math.cross(forward, math.abs(forward.y) > 0.99f ? new float3(1f, 0f, 0f) : new float3(0f, 1f, 0f)));
            float3 up = math.cross(side, forward);
            float3 offset = ray == 0 ? default : (ray <= 2 ? side : up) * ((ray & 1) == 0 ? -KlangScanLayout.ShoulderOffset : KlangScanLayout.ShoulderOffset);
            float3 toPoint = path + offset;
            float length = distance > 1e-3f ? math.length(toPoint) : 0f;
            Commands[i] = new RaycastCommand(Listener, math.normalizesafe(toPoint, forward), Query, length);
        }
    }
}
```

- Two preallocated buffers: each frame reads the newest finished scan without waiting, then schedules the next. Results are one frame old.
- The reducer is a Burst port of `ProbeInput::estimate` and `Occlusion::from_rays`. A parity test feeds the same inputs to the Rust functions and requires equal results within 1e-4 relative.
- Colliders resolve to materials through a cache; misses are resolved on the main thread, at most 4 per frame.
- Measured cost of build plus raycasts (Editor, M4 Max, 61 rays with 4 hits each, 200 box and 50 mesh colliders): 46 µs p50, 68 µs p95, 87 µs p99 when the main thread waits for the result, and 4 µs p50 to schedule only. The reducer is not included. Budget: **under 0.15 ms of main thread per frame** (gate U3).

### 6.3 `KlangVoiceEmitter`

- Microphone: `Microphone.Start` into a looping clip, read on the main thread with `AudioClip.GetData` into a preallocated buffer, then `IKlangVoiceChat.Write`. No PCM callback, because of D2.
- Network: call `Write` with decoded mono PCM from one thread per stream, 10 ms at a time (160, 240 or 480 frames). It returns how many frames fitted.
- `SPEC_02` section 4 owns buffering (30 ms start level), drift correction, FX and metering. The stream then takes the normal spatial path with occlusion and room.
- `TryReadLevel` gives RMS, peak, pitch and a speaking flag. Mouth opening is `sat(6 * RMS)` and head scale `1 + 0.18 * sat(4 * peak)`, with 25 ms attack and 100 ms release.
- Klang does not transport voice, and does not cancel echo. The component's inspector says so.

## 7. Klang Studio (`Window > Klang > Klang Studio`)

One UI Toolkit window with five tabs, usable from 720 px wide. Editing an asset during playback changes the running sound within one block.

### 7.1 Shell

```text
┌ Klang Studio ──────────────────────────────────────────────────────────────────────────────┐
│ ▶ ■ ⟳  │ Events │ Materials │ Mixer │ Music │ Profiler │   🔍 Search assets   ● Native 48k/256 │
├──────────────┬──────────────────────────────────────────────────────────┬──────────────────┤
│ Browser      │  Tab content                                             │ Inspector        │
│ ▾ Foley      │                                                          │                  │
│   Pot/Hit    │                                                          │                  │
├──────────────┴──────────────────────────────────────────────────────────┴──────────────────┤
│ ⚠ PlayerVoice.cs uses OnAudioFilterRead: GC can interrupt sound  [Show]   CPU 6 %  Voices 12 │
└────────────────────────────────────────────────────────────────────────────────────────────┘
```

- The status bar always shows the output backend, CPU share, voice count and the most important Doctor warning.
- Keys: `Space` play or stop, `L` loop, `Ctrl/Cmd+1..5` tabs, `Ctrl/Cmd+F` search, arrows move in lists and in the matrix. Every control can be reached by keyboard and has a tooltip.
- Every edit goes through `SerializedObject`, so Undo, prefab overrides and multi-edit work.
- Preview runs on its own `KlangEngine` with `KlangPlayFlags.Preview`. In Play Mode the window attaches to the game's engine instead.

### 7.2 Visual language

Panels use Unity's own `--unity-colors-*` variables, so light and dark themes both follow the Editor. Klang adds only these:

| Token | Dark | Light | Use |
|---|---|---|---|
| `--klang-accent` | `#4CC2B0` | `#0B7A6B` | selection, playhead, primary button |
| `--klang-safe` | `#5BBF73` | `#2E7D46` | meter below -18 dBFS |
| `--klang-warm` | `#E0A93B` | `#8F6200` | meter from -18 to -6 dBFS, warnings |
| `--klang-hot` | `#E5604D` | `#B3321F` | meter above -6 dBFS, errors |
| `--klang-virtual` | `#8C93A1` | `#5F6675` | virtual voices, disabled |

- These colours reach at least 3:1 against the Editor backgrounds (`#383838`, `#C8C8C8`): enough for meters, lines and icons, not for text. Text keeps Unity's own text colours.
- 4 px spacing grid, 22 px rows, 4 px corners. Numbers use tabular figures and a fixed width, so they do not jitter.
- Colour never carries meaning alone: a clipped meter also shows `CLIP`, an overridden cell also has a dot, a virtual voice also has a hollow icon.
- Empty states say what to do: "No events yet. Drop audio clips here to create one."

### 7.3 Events

```text
┌ Foley/Pot/Hit ───────────────────────────────── ▶ Play  ⟳ Loop  ↻ Reroll  A|B ┐
│ Blend: Velocity                 0.0        0.3        0.6        1.0           │
│  ├ Random  Soft hits (4)   ████████▓▓▓░░░                                       │
│  ├ Random  Hard hits (5)           ░░░▓▓▓██████████████                         │
│  └ Modal   Enamel ring     ▁▂▃▅▇ 6 modes ───────────────────                    │
├─────────────────────────────────────────────────────────────────────────────────┤
│ Velocity ──────●────── 0.62   Mass ───●───── 1.2 kg   Wetness ●───────── 0.00   │
│ Tension  ●──────────── 0.00   RoomSize ────●── 35 m²   Distance ──●───── 4 m    │
└─────────────────────────────────────────────────────────────────────────────────┘
```

- Container view (tree with waveforms, blend regions and modes) and timeline view (clips, fades, loop region) edit the same nodes.
- Sliders send RTPCs to the live instance on every change; a sweep is audible without a restart. Double-click resets; dragging with `Shift` moves in small steps.
- `Reroll` plays the next random result. `A|B` switches between the saved and the edited version at matched loudness, so louder does not win by itself.
- Drop clips on empty space to create a Random node, or on a node to add children.

### 7.4 Materials

```text
             target →  WoodS WoodH Plank Pot   Tin   Steel Plast Rubbr Clay  Wool  ...
striker ↓   ┌─────┬─────┬─────┬─────┬─────┬─────┬─────┬─────┬─────┬─────┐
WoodHard    │ ▤▤  │ ▤▤  │ ▒▒  │ ▓▓● │ ██  │ ▓▓  │ ▒▒  │ ░░  │ ░░● │ ··  │   WoodHard × EnamelPot
HeavySteel  │ ▒▒  │ ▒▒  │ ▒▒  │ ██  │ ██  │ ██  │ ▓▓  │ ░░  │ ░░  │ ··  │   3 clips + 8 modes
Rubber      │ ░░  │ ░░  │ ░░  │ ▒▒  │ ▒▒  │ ░░  │ ░░  │ ░░  │ ░░  │ ··  │   Speed ──●── 3.2 m/s
            └─────┴─────┴─────┴─────┴─────┴─────┴─────┴─────┴─────┴─────┘   Mass ─●─── 0.4 kg
  dull ░▒▓█ bright     ● authored     Surface: (•) Dry ( ) Wet ( ) Gravel ( ) Snow ( ) Grass ( ) Dust
```

- **One click plays the exact runtime result** for the cell through `Strike`: transient, modal body and surface layer, starting on the same sample. Try `WoodHard × EnamelPot` against `WoodHard × ClaySkinSlap`: the same mallet clangs on one and slaps on the other. The horizontal position in the cell sets the speed, soft at the left and hard at the right. Drag across cells to compare them.
- Every cell makes a sound from the start, because pairs without clips use the procedural defaults of `SPEC_02`. A dot marks the cells that someone authored.
- Cell colour is one lightness ramp from dull to bright, computed from the rendered sound's spectral centroid, so the grid shows how materials relate.
- `Enter` edits, `Ctrl/Cmd+C/V` copies cells, `M` copies a cell to its mirrored pair (the table is ordered). The counter shows how many of the 256 dry pairs are authored.
- `Hold S` scrapes instead: vertical mouse movement sets force and horizontal movement sets speed.

### 7.5 Mixer

```text
┌ Music ─┐┌ Voice ─┐┌ Foley ─┐┌ Sfx ───┐ ║ ┌ Master ┐   Snapshots
│EQ  ●   ││EQ  ●   ││Comp ●  ││Verb ●  │ ║ │Limiter │   [ Default ] 100 %
│Comp ●  ││Radio ○ ││        ││        │ ║ │-0.3 TP │   [ Cave    ] ──●── 40 %
│▌▌ ┃    ││▌▌ ┃    ││▌▌  ┃   ││▌▌ ┃    │ ║ │▌▌  ┃   │   [ Paused  ]
│▌▌ ┃-6.0││▌▌ ┃ 0.0││▌▌  ┃-3 ││▌▌ ┃-2.0│ ║ │▌▌  ┃0.0│   Ducking
│▌▌ ┃    ││▌▌ ┃    ││▌▌  ┃   ││▌▌ ┃    │ ║ │-16.2 LU│   Voice → Music  -9 dB ▂▅▇
│ S  M   ││ S  M   ││ S  M   ││ S  M   │ ║ │        │
└────────┘└────────┘└────────┘└────────┘ ║ └────────┘
```

- Meters redraw at 60 Hz: RMS bar, peak line with 1.5 s hold, momentary LUFS as text, gain reduction from the top. One `generateVisualContent` element draws all strips; the data comes from one `klang_engine_read_meters` call per redraw, which returns all frames since the last one, so no peak is lost. When the Editor window has no focus the redraw may drop to 10 Hz.
- Solo and mute here are for listening only. They are not saved and not in the build.
- Clicking a snapshot blends to it; dragging sets its weight. Active ducking shows its curve moving.

### 7.6 Music

```text
 96 BPM 4/4 │ 1 . . . 2 . . . 3 . . . 4 . . . │ Next: Combat at next bar in 2.1 beats [Cancel]
 Explore ▶  │ Drums  ▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓│ ──●── -4 │ Explore ──bar──▶ Combat
 Combat  ◌  │ Bass   ▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓▓│ ───●─ -2 │ Combat ──bar (via Fill)──▶ Explore
 Boss       │ Pads   ▓▓▓▓▓▓▓▓        │ ─●─── -9 │ Any ──immediately──▶ Dead
```

- Click a segment to queue it with its rule. The queued segment pulses on each beat until it starts, and `Esc` cancels it.
- The grid checks clip lengths against bars and tempo and shows the difference in samples, because a clip that is 200 samples short clicks at the loop.
- Stem faders and stingers work during playback.

### 7.7 Profiler

```text
 Block CPU, µs of 5333                    Voices                    Memory
 p50 212  p95 268  p99 301  peak 455      ████████ 41 real          Native  12.4 MB
 ▁▁▂▁▁▃▁▁▁▂▁▁▇▁▁▁▂▁▁▁ ─ budget 800        ░░░░░░░░ 187 virtual      Samples 63.0 MB
 Sanitized 0   GC-safe ✔   Stolen 3   Rejected 0   PCM underruns 0
 ──────────────────────────────────────────────────────────────────────────────
 Voice list: event · bus · audibility · occlusion · distance · state   [Pick in scene]
```

(The figures above are placeholders for layout.) Percentiles come from the last block's time, sampled 60 times a second, so a rare spike may appear only in `peak`. Gate N2 measures every block.

- Scene view overlay, only while the tab is open: green line for a clear path, amber for partly blocked, red with the hit point for blocked; the six listener axes with distance labels and wall normals; the estimated room as a wire box.
- "Record" keeps 60 s of statistics and commands and writes a JSON file for bug reports.
- The tab connects to a development player through `PlayerConnection`, read-only.

## 8. Zero-allocation rules

- No `System.Linq`, `foreach` over interfaces, boxing, capturing lambdas, `params`, string building or `UnityEvent` in per-frame code. `ToString` of the contract types allocates and is for logs only.
- All pools are sized in `KlangEngineConfig` and allocated in `Create`. When a pool is full the call returns an error; no pool grows at runtime.
- Failures are counted natively and logged at most once per second per error code, in the Editor and development builds only.
- An EditMode test scans the runtime sources and fails if any file other than `KlangFilterOutput.cs` contains `OnAudioFilterRead`, a PCM reader callback or `IAudioGenerator`.

## 9. Acceptance gates

A gate is passed only with the command output attached to the report. A gate that was not run is reported as "not run", never as passed.

### Native (run from `native/`)

| Gate | Test | Pass |
|---|---|---|
| N1 allocation | Counting global allocator around 10,000 blocks of 256 frames (53.3 s of audio) with voices starting, stopping, being stolen, and every DSP type active | 0 allocations, 0 frees, 0 bytes |
| N2 speed | 512 virtual + 64 active binaural voices + FDN-8 + 4-band EQ + limiter, 48 kHz, 256 frames, release build, Apple Silicon, at least 20,000 blocks after warm-up | p99 < 0.8 ms (15 % of 5.33 ms); report p50, p95, p99, max and CPU model |
| N3 blocks | Same scene rendered in 1, 64, 255, 256, 1024 and 4096-frame calls | Sample-identical output |
| N4 safety | Fuzz: NaN, infinity and denormal inputs, extreme parameters, stale and forged handles | 0 NaN or infinite samples out, no panic, no crash |
| N5 level | All test renders plus 64 full-scale voices at once, 4x oversampled true peak | ≤ -0.3 dBTP (0.966 linear) |
| N6 clicks | Start, stop, steal, pause, RTPC jump, snapshot, seek on a 1 kHz sine at -12 dBFS. Steady state has a largest sample step of 0.0329 | Step during the change ≤ 1.5x the steady-state step |

### Unity (host project, 6000.3; U1 and U4 also in a player build)

| Gate | Test | Pass |
|---|---|---|
| U1 GC | `GC.Alloc` events of the player loop on the main thread (the "GC Allocated In Frame" counter stays 0 in batch mode) over 1,000 frames after a 120-frame warm-up: 64 emitters moving, 8 RTPCs per frame, collisions, footsteps, scanner, voice stream, music | 0 B in every frame that Klang causes, against the same scene with Klang disabled |
| U2 main thread | `ProfilerMarker` for all Klang components in the U1 scene | p95 < 0.5 ms, scanner excluded |
| U3 scanner | 61 rays per frame with 4 hits each, scene with 200 box and 50 mesh colliders | p95 < 0.15 ms main thread; parity with the Rust maths |
| U4 collections | Section 4 method: 10 forced full collections during playback, plus the 80 ms spin control | Native output: no callback gap above 2 buffer periods. Fallback: measured and reported, no threshold |
| U5 lifecycle | 50 cycles each of Play Mode without domain reload, domain reload, device change and scene load | No crash, no leaked native engine, no stuck voice, stale handles return `StaleHandle` or `ForeignHandle` |
| U6 clean assets | Save every asset type twice; export then import as JSON | Second save has no diff; round trip is identical |
| U7 contracts | Compile `KlangContracts.cs` as C# 9.0 with warnings as errors on every supported Editor; compare enum values, status mapping and struct sizes with `klang.h` | Identical |

### Listening

Meters cannot tell whether a pot sounds like a pot. The suite renders at least: 10 material pairs at 3 speeds each (the hero contacts of `SPEC_02` included), walking on dry and wet ground, a scrape speed sweep, wet against dry, an occlusion pass behind a wall, a full circle around the head, 3 room sizes, a quantized music transition, a duck, and a voice stream.

- A person listens on headphones and on speakers and writes one line per file: accept or reject, and why.
- An agent may attach spectrograms and the metrics from `KlangCli render`, but its report says "metrics only, not listened to". It must not claim a listening result.

## 10. Targets still to confirm

| Target | Value | Confirmed by |
|---|---|---|
| Native memory without samples, 512 virtual / 64 active | ≤ 32 MB | N2 run with allocator totals |
| Handle call from C# (`SetRtpc`) | < 100 ns p50, IL2CPP | U2 |
| Added latency from Klang itself | Only the limiter look-ahead, as reported by `KlangEngineInfo.latency_frames` | N3 |

Total latency also includes Unity's own buffering: buffer length x buffer count / sample rate. With 4 buffers of 256 frames at 48 kHz that is 21.3 ms. Klang cannot go below it.

## 11. Known limits

- Consoles are not covered. Their toolchains and audio APIs are under NDA, and no build exists.
- No diffraction or propagation paths around corners. Occlusion is direct rays plus transmission.
- One listener. Split screen needs a second listener path in the native mixer.
- The GC result holds for macOS on Apple silicon (Mono in the Editor and in a player, CoreCLR in the Unity 7 beta Editor) until U4 has run on the other platforms and with IL2CPP.

## 12. Phase 2 tracks

Step 0, before the fan-out: extract the normative blocks, compile, commit, and let Unity 6000.3 import the package once. Unity then writes the `.meta` files; commit them, because Unity ignores package files without a `.meta` when the package is installed from Git.

```bash
python3 - <<'PY'
import pathlib, re
spec = pathlib.Path("docs/SPEC_03_UNITY_API_EDITOR_BENCH.md").read_text(encoding="utf-8")
for path, body in re.findall(r"```csharp\n// file: (\S+)\n(.*?)```", spec, re.S):
    out = pathlib.Path("Packages/com.kwanjoong.klang", path)
    out.parent.mkdir(parents=True, exist_ok=True)
    out.write_text(body, encoding="utf-8")
PY
```

| Track | Owns, exclusively | Gates |
|---|---|---|
| A Engine and output | `Runtime/Engine/`, `Runtime/Native/`, `Runtime/Output/`, `Runtime/Plugins/` import settings, `KlangOutput.mixer` | U1, U4, U5 |
| B Assets and baking | `Runtime/Authoring/`, `Editor/Baking/`, `Editor/Cli/` | U6 |
| C Components and acoustics | `Runtime/Components/`, `Runtime/Acoustics/` | U2, U3 |
| D Studio | `Editor/Studio/` (one folder per tab) | keyboard and theme check, screenshots of all tabs in both themes |
| E Tests and host | `Tests/`, `unity-test-project/`, `Samples~/` and the `samples` list in `package.json` | runs U1 to U7 |

`Runtime/Core/` belongs to nobody after step 0: changes go through the coordinator. B and D can start against the interfaces with a fake engine that records calls; E provides it first.
