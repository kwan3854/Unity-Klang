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

        /// <summary>One limit for several events, which name it by its id in <see cref="KlangEventSO.polyphonyGroup"/>.</summary>
        [Serializable] public sealed class PolyphonyGroup
        {
            [Range(1, 63)] public int id = 1;
            public string name = "";
            [Range(1, 1024)] public int maxInstances = 16;
            public KlangEventSO.Steal steal = KlangEventSO.Steal.Quietest;
        }

        public List<Bus> buses = new List<Bus>();
        public List<DuckRule> ducking = new List<DuckRule>();
        public KlangHdrSettings hdr = KlangHdrSettings.Default;
        public List<PolyphonyGroup> polyphonyGroups = new List<PolyphonyGroup>();

        /// <summary>Duck rules and polyphony groups have no order. Buses keep theirs: it is the order of the strips.</summary>
        public override bool Canonicalize()
        {
            bool changed = base.Canonicalize();
            changed |= Sort(polyphonyGroups, static (a, b) => (a?.id ?? int.MaxValue).CompareTo(b?.id ?? int.MaxValue));
            return Sort(ducking, static (a, b) => Order(a).CompareTo(Order(b))) || changed;
        }

        private static int Order(DuckRule? rule) => rule == null ? int.MaxValue : ((int)rule.trigger << 8) | (int)rule.target;

        protected override void CollectIssues(KlangReport report) => KlangMixerRules.Check(this, report);
    }
}
