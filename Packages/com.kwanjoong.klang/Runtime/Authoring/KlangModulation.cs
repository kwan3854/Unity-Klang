#nullable enable
using System;
using UnityEngine;

namespace Klang.Authoring
{
    /// <summary>LFO, random offset or envelope, shared by any number of events.</summary>
    [CreateAssetMenu(menuName = "Klang/Modulator", fileName = "KlangModulator")]
    public sealed class KlangModulatorSO : KlangAssetSO
    {
        /// <summary>The values of KLANG_MODULATOR_*.</summary>
        public enum Kind : byte { Lfo = 1, Random = 2, Envelope = 3 }
        /// <summary>The values of KLANG_LFO_*.</summary>
        public enum Wave : byte { Sine = 0, Triangle = 1, Square = 2, Saw = 3, SampleHold = 4, SmoothRandom = 5 }
        public Kind kind = Kind.Lfo;
        public Wave wave;
        [Range(0.001f, 200f)] public float rateHz = 1f;
        public float depth = 1f;
        [Range(0f, 1f)] public float phase;
        [Range(0.01f, 0.99f)] public float pulseWidth = 0.5f;
        [Min(0f)] public float delayMs, attackMs, holdMs, decayMs, releaseMs;
        [Range(0f, 1f)] public float sustain = 1f;
        [Tooltip("Phase follows the engine clock instead of the start of the sound")] public bool freeRun;
        [Tooltip("Tremolo above 20 Hz. Gain only")] public bool audioRate;

        protected override void CollectIssues(KlangReport report) => KlangModulationRules.Check(this, report);

        internal KlangCompiledModulator Compile() => new KlangCompiledModulator
        {
            Id = Id, Kind = kind, Wave = wave, FreeRun = freeRun ? (byte)1 : (byte)0, AudioRate = audioRate ? (byte)1 : (byte)0,
            RateHz = rateHz, Depth = depth, Phase = phase, PulseWidth = pulseWidth,
            DelayMs = delayMs, AttackMs = attackMs, HoldMs = holdMs, DecayMs = decayMs, Sustain = sustain, ReleaseMs = releaseMs,
        };
    }

    /// <summary>Modulator to target, on an event or on one of its nodes.</summary>
    [Serializable] public sealed class KlangModulatorRoute
    {
        public KlangModulatorSO? modulator;
        public KlangRtpcCurve.Target target;
        [Tooltip("Node id, or 0 for the whole event")] public int nodeId;
        [Tooltip("How far a modulator with depth 1 moves the target: dB, semitones, octaves for the two filters, or 0 to 1 for a node weight")] public float amount = 1f;

        internal static int Compare(KlangModulatorRoute? a, KlangModulatorRoute? b)
        {
            if (a == null || b == null) return (a == null ? 1 : 0) - (b == null ? 1 : 0);
            int order = KlangAssetSO.ByKey(a.modulator, b.modulator);
            if (order == 0) order = a.target.CompareTo(b.target);
            if (order == 0) order = a.nodeId.CompareTo(b.nodeId);
            return order != 0 ? order : a.amount.CompareTo(b.amount);
        }
    }
}
