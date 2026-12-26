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
        [Tooltip("Crossfade in a straight line: for loops of the same recording, which add up at full level")] public bool linear;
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
