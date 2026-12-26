#nullable enable
using System;
using System.Collections.Generic;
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
    }

    /// <summary>One game parameter: range, default and how fast it may move.</summary>
    [Serializable] public sealed class KlangParameterDef
    {
        public string name = "Velocity";
        public float min, max = 1f, defaultValue;
        [Min(0f), Tooltip("Units per second; 0 jumps")] public float seekUpPerSecond, seekDownPerSecond;
        [Tooltip("Each sound has its own value")] public bool perInstance = true;
    }

    [CreateAssetMenu(menuName = "Klang/Parameters", fileName = "KlangParameters")]
    public sealed class KlangParametersSO : KlangAssetSO
    {
        public List<KlangParameterDef> parameters = new List<KlangParameterDef>();
    }

    /// <summary>Modulator to target, on an event or on one of its nodes.</summary>
    [Serializable] public sealed class KlangModulatorRoute
    {
        public KlangModulatorSO? modulator;
        public KlangRtpcCurve.Target target;
        [Tooltip("Node id, or 0 for the whole event")] public int nodeId;
        public float amount = 1f;
    }
}
