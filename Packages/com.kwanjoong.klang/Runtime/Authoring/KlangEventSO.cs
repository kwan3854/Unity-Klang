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
