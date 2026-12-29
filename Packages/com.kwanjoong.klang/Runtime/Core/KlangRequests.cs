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
        public ulong Emitter { get; private set; }
        /// <summary>World emission axis. Zero keeps the authored default (+Z).</summary>
        public Vector3 Forward { get; private set; }

        public KlangPlayRequest(KlangId eventId) : this() => Event = eventId;

        public readonly KlangPlayRequest At(Vector3 position, Vector3 velocity = default)
        { var r = this; r.Position = position; r.Velocity = velocity; r.HasPosition = true; return r; }
        public readonly KlangPlayRequest Facing(Vector3 forward)
        { var r = this; r.Forward = forward; return r; }
        public readonly KlangPlayRequest WithGain(float decibels) { var r = this; r.GainDb = decibels; return r; }
        public readonly KlangPlayRequest WithPitch(float semitones) { var r = this; r.PitchSemitones = semitones; return r; }
        /// <summary>Fixes the random choices, for tests and replays. 0 takes the engine's own sequence.</summary>
        public readonly KlangPlayRequest WithSeed(uint seed) { var r = this; r.Seed = seed; return r; }
        public readonly KlangPlayRequest On(KlangQuantize grid) { var r = this; r.Quantize = grid; return r; }
        public readonly KlangPlayRequest With(KlangPlayFlags flags) { var r = this; r.Flags |= flags; return r; }
        public readonly KlangPlayRequest From(ulong emitter) { var r = this; r.Emitter = emitter; return r; }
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
