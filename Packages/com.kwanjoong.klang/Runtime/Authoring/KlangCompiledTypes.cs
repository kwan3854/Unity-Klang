#nullable enable
using System.Runtime.InteropServices;

namespace Klang.Authoring
{
    // The rows of a compiled bank: blittable, without references and without implicit padding, so a table can be written to
    // disk and read back as raw bytes. Gains are linear unless the name says Db. Indices are absolute in their table.
    // A test checks that no struct here has padding. A change of any layout must raise KlangCompiledBank.FormatVersion.

    /// <summary>A range of rows in another table.</summary>
    [StructLayout(LayoutKind.Sequential)]
    public struct KlangSlice
    {
        public int First, Count;
        public KlangSlice(int first, int count) { First = first; Count = count; }
        public readonly int End => First + Count;
    }

    [StructLayout(LayoutKind.Sequential)]
    public struct KlangCompiledEvent
    {
        public KlangId Id;
        /// <summary>The nodes that can be reached from the root, root first.</summary>
        public KlangSlice Nodes;
        public KlangSlice Rtpcs;
        /// <summary>Modulators on the event and its nodes.</summary>
        public KlangSlice Routes;
        /// <summary>Row in Attenuations, or -1 for the native default.</summary>
        public int Attenuation;
        public KlangBusKind Bus;
        public KlangSpatialMode Spatial;
        public KlangEventSO.Steal Steal;
        /// <summary>1 keeps the event playing silently when it is inaudible, 0 ends it.</summary>
        public byte Virtualize;
        public int Priority, MaxInstances;
        public float ReverbSend, CooldownSeconds;
        public float GainDbMin, GainDbMax, PitchSemitonesMin, PitchSemitonesMax;
        /// <summary>One-shots predicted below this level do not start; -144 is off.</summary>
        public float AudibilityCullDb;
        /// <summary>One-shots further away do not start; 0 is off.</summary>
        public float MaxDistance;
        public float HdrLevelDb;
        /// <summary>1 counts MaxInstances and the cooldown per emitter.</summary>
        public int LimitPerEmitter;
        /// <summary>Id of a row in PolyphonyGroups, 0 for none.</summary>
        public int PolyphonyGroup;
        public int Reserved;
    }

    public enum KlangCompiledNodeKind { Sample = 0, Random = 1, Sequence = 2, Switch = 3, Blend = 4, Timeline = 5, ModalSynth = 6, ContinuousSynth = 7, Shuffle = 8 }

    [StructLayout(LayoutKind.Sequential)]
    public struct KlangCompiledNode
    {
        /// <summary>The id from the asset, for telemetry and Klang Studio.</summary>
        public int SourceId;
        public KlangCompiledNodeKind Kind;
        /// <summary>Row in the table of this kind: Samples, Randoms, Sequences, Switches, Blends, Timelines, Modals, Continuous or Shuffles.</summary>
        public int Payload;
        public float Gain;
        /// <summary>Rows in Links; each link is a row in Nodes.</summary>
        public KlangSlice Children;
    }

    [StructLayout(LayoutKind.Sequential)]
    public struct KlangCompiledSample
    {
        /// <summary>Row in Clips, or -1 when the clip is missing: play silence.</summary>
        public int Clip;
        public int Loop;
        public float StartOffsetSeconds, FadeInSeconds, FadeOutSeconds;
    }

    [StructLayout(LayoutKind.Sequential)]
    public struct KlangCompiledRandom
    {
        /// <summary>Rows in Values, one weight per child. They add up to 1.</summary>
        public KlangSlice Weights;
        /// <summary>Always lower than the number of children, so one pick is always left.</summary>
        public int AvoidRepeats;
    }

    [StructLayout(LayoutKind.Sequential)]
    public struct KlangCompiledSequence { public int Continuous, RestartOnStop; }

    [StructLayout(LayoutKind.Sequential)]
    public struct KlangCompiledSwitch
    {
        public KlangId Group;
        /// <summary>Rows in Ids, one value per child.</summary>
        public KlangSlice Values;
        public float CrossfadeSeconds;
        public int Reserved;
    }

    [StructLayout(LayoutKind.Sequential)]
    public struct KlangCompiledBlend
    {
        public KlangRtpcId Parameter;
        /// <summary>Rows in Values, one position per child, rising.</summary>
        public KlangSlice Positions;
        /// <summary>1 crossfades in a straight line, 0 at equal power.</summary>
        public int Linear;
        public int Reserved;
    }

    [StructLayout(LayoutKind.Sequential)]
    public struct KlangCompiledShuffle { public int NoRepeat, SharedByAllEmitters; }

    [StructLayout(LayoutKind.Sequential)]
    public struct KlangCompiledTimeline
    {
        public KlangSlice Clips;
        /// <summary>No loop when the end is not after the start.</summary>
        public float LoopStartSeconds, LoopEndSeconds;
    }

    [StructLayout(LayoutKind.Sequential)]
    public struct KlangCompiledTimelineClip { public int Node; public float StartSeconds, DurationSeconds, FadeInSeconds, FadeOutSeconds; }

    [StructLayout(LayoutKind.Sequential)]
    public struct KlangCompiledModal
    {
        public int Striker, Target;
        /// <summary>The native patch (0x100 + material) when the node has no modes of its own, otherwise 0.</summary>
        public int BuiltInPatch;
        public KlangSlice Modes;
        public float StrikerHardness, StrikePosition, SizeScale, DampingScale, Brightness;
    }

    /// <summary>The authored part of <c>KlangContinuousSynthParams</c>.</summary>
    [StructLayout(LayoutKind.Sequential)]
    public struct KlangCompiledContinuous
    {
        public int Model, Body, Surface;
        public float Roughness, Tension, Turbulence, FlowLitresPerSecond, NozzlePressureKpa;
        public float PitchHz, SyllablesPerSecond, FormantShift, Breathiness;
    }

    [StructLayout(LayoutKind.Sequential)]
    public struct KlangCompiledRtpc
    {
        public KlangRtpcId Parameter;
        public KlangRtpcCurve.Target Target;
        public byte Reserved0, Reserved1, Reserved2;
        /// <summary>Row in Nodes, or -1 for the whole event.</summary>
        public int Node;
        /// <summary>Which block of 64 points in CurvePoints.</summary>
        public int Table;
        public float Min, Max, SmoothingSeconds;
    }

    /// <summary>What a modulator moves. The curves of game parameters are in Rtpcs.</summary>
    [StructLayout(LayoutKind.Sequential)]
    public struct KlangCompiledRoute
    {
        /// <summary>Row in Modulators.</summary>
        public int Modulator;
        public KlangRtpcCurve.Target Target;
        public byte Reserved0, Reserved1, Reserved2;
        /// <summary>Row in Nodes, or -1 for the whole event.</summary>
        public int Node;
        public float Amount;
    }

    /// <summary>The authored part of <c>KlangModulatorDesc</c>.</summary>
    [StructLayout(LayoutKind.Sequential)]
    public struct KlangCompiledModulator
    {
        public KlangId Id;
        public KlangModulatorSO.Kind Kind;
        public KlangModulatorSO.Wave Wave;
        public byte FreeRun, AudioRate;
        public float RateHz, Depth, Phase, PulseWidth;
        public float DelayMs, AttackMs, HoldMs, DecayMs, Sustain, ReleaseMs;
        public int Reserved;
    }

    /// <summary>The definition of a game parameter.</summary>
    [StructLayout(LayoutKind.Sequential)]
    public struct KlangCompiledParameter
    {
        public KlangRtpcId Id;
        public float Min, Max, Default, SeekUpPerSecond, SeekDownPerSecond;
        /// <summary>1 when each sound has its own value.</summary>
        public int PerInstance;
    }

    [StructLayout(LayoutKind.Sequential)]
    public struct KlangCompiledAttenuation
    {
        public KlangId Id;
        public KlangAttenuationSO.Model Model;
        public byte Reserved0, Reserved1, Reserved2;
        /// <summary>Native curve slot 0 to 15 and block of 32 points in RolloffPoints, or -1.</summary>
        public int Curve;
        public float MinDistance, MaxDistance, InnerConeDegrees, OuterConeDegrees, OuterConeGain, AirAbsorption, Doppler;
        public int Reserved3;
    }

    [StructLayout(LayoutKind.Sequential)]
    public struct KlangCompiledBus
    {
        public int Id;
        /// <summary>-1 for Master. A parent always comes before its children.</summary>
        public int Parent;
        public float Gain, ReverbSend;
        /// <summary>
        /// Multiply it into every gain of this bus, those of snapshots included. 1, except on the reverb and delay returns:
        /// their effect runs fully wet, so its wet level moves here.
        /// </summary>
        public float ReturnGain;
        /// <summary>Rows in Rack, in slot order. Duck rules follow the authored slots.</summary>
        public KlangSlice Rack;
    }

    /// <summary>Same layout as <c>KlangDspParams</c> in klang.h, so a row can go to <c>klang_bus_set_dsp</c> as it is.</summary>
    [StructLayout(LayoutKind.Sequential)]
    public unsafe struct KlangCompiledDsp
    {
        public uint Kind, Flags, Mode, KeyBus;
        public float Wet, RampMs;
        public fixed float P[16];
        public readonly float Get(int index) => (uint)index < 16u ? P[index] : 0f;
    }

    [StructLayout(LayoutKind.Sequential)]
    public struct KlangCompiledSnapshot
    {
        public KlangId Id;
        public KlangSlice Overrides;
        public int Priority;
        public float FadeInSeconds, FadeOutSeconds;
        public int Reserved;
    }

    /// <summary>The HDR window. A bank has one row, or none for the defaults of the library.</summary>
    [StructLayout(LayoutKind.Sequential)]
    public struct KlangCompiledHdr
    {
        public int Enabled;
        public float WindowTopDb, WindowSizeDb, MaxTopDb, Strength, AttackMs, HoldMs, ReleaseDbPerSecond, KneeDb;
    }

    [StructLayout(LayoutKind.Sequential)]
    public struct KlangCompiledPolyphonyGroup
    {
        public int Id, MaxInstances;
        public KlangEventSO.Steal Steal;
        public byte Reserved0, Reserved1, Reserved2;
    }

    /// <summary>Levels stay in dB and the cutoff in Hz, because snapshots blend in those units.</summary>
    [StructLayout(LayoutKind.Sequential)]
    public struct KlangCompiledBusOverride { public int Bus; public float GainDb, LowPassHz, ReverbSendDb; }

    [StructLayout(LayoutKind.Sequential)]
    public struct KlangCompiledTrack
    {
        public KlangId Id;
        /// <summary>Quarter notes per minute.</summary>
        public float Bpm;
        public int BeatsPerBar, BeatUnit;
        /// <summary>First row in Ints of the (segments + 1) x segments transition table; the last line is "nothing plays".</summary>
        public int TransitionTable;
        public KlangSlice Stems, Segments, Transitions, Stingers;
        public readonly double SecondsPerBar => BeatsPerBar * (4.0 / BeatUnit) * 60.0 / Bpm;
    }

    [StructLayout(LayoutKind.Sequential)]
    public struct KlangCompiledStem { public KlangId Id; public KlangRtpcId Parameter; public float Gain; public int Reserved; }

    [StructLayout(LayoutKind.Sequential)]
    public struct KlangCompiledSegment
    {
        public KlangId Id;
        public int Bars, Loop;
        /// <summary>Rows in Ints, one clip row per stem, -1 for silence.</summary>
        public KlangSlice Clips;
        /// <summary>Rows in Ints, rising.</summary>
        public KlangSlice ExitBars;
    }

    [StructLayout(LayoutKind.Sequential)]
    public struct KlangCompiledTransition
    {
        /// <summary>Segment number inside the track; -1 matches any segment, and for <see cref="Via"/> means no bridge.</summary>
        public int From, To, Via;
        public KlangQuantize At;
        public byte KeepPosition, Reserved0, Reserved1;
        public float FadeSeconds;
    }

    [StructLayout(LayoutKind.Sequential)]
    public struct KlangCompiledStinger
    {
        public KlangId Id;
        public int Clip;
        public KlangQuantize At;
        public byte Reserved0, Reserved1, Reserved2;
        public float DuckDb;
        public int Reserved3;
    }

    /// <summary>How a surface treats sound, at 1 kHz and 4 kHz (SPEC_02).</summary>
    [StructLayout(LayoutKind.Sequential)]
    public struct KlangSurfaceAcoustics
    {
        /// <summary>Absorbed share of the energy, 0 to 1.</summary>
        public float Absorption1k, Absorption4k;
        public float TransmissionLossDb1k, TransmissionLossDb4k;
        /// <summary>Diffuse share of the reflected energy, 0 to 1.</summary>
        public float Scattering;
    }

    [StructLayout(LayoutKind.Sequential)]
    public struct KlangCompiledSurface
    {
        public KlangId Id;
        public KlangMaterialKind Material;
        public KlangSurfaceModifier Modifier;
        public byte Reserved0, Reserved1;
        public int LayerMask;
        public KlangSurfaceAcoustics Acoustics;
        public int Reserved2;
    }
}
