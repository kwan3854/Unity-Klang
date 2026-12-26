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
        [Range(-144f, 0f), Tooltip("A one-shot that would arrive below this level does not start; -144 is off")] public float audibilityCullDb = -144f;
        [Min(0f), Tooltip("A one-shot further away than this many metres does not start; 0 is off")] public float maxDistance;
        [Tooltip("Count the limit and the cooldown per emitter instead of over all of them")] public bool limitPerEmitter;
        [Range(0, 63), Tooltip("Limit shared with other events, see the mixer; 0 is none")] public int polyphonyGroup;
        [Range(-40f, 60f), Tooltip("How loud the sound is in the world, beyond what speakers can play. Needs HDR in the mixer")] public float hdrLevelDb;

        [Header("Graph")] public int rootId = 1;
        [SerializeReference] public List<KlangNode> nodes = new List<KlangNode>();
        public List<KlangRtpcCurve> parameters = new List<KlangRtpcCurve>();
        public List<KlangModulatorRoute> modulators = new List<KlangModulatorRoute>();

        // Saved, so that the id of a deleted node is not handed out again.
        [SerializeField, HideInInspector] private int _nextNodeId = 1;

        /// <summary>A node id that this event has never used.</summary>
        public int AllocateNodeId()
        {
            int id = Math.Max(_nextNodeId, HighestNodeId() + 1);
            _nextNodeId = id + 1;
            return id;
        }

        public KlangNode? FindNode(int id)
        {
            foreach (KlangNode? node in nodes)
                if (node != null && node.id == id) return node;
            return null;
        }

        /// <summary>
        /// Gives the node an id and adds it to the graph: under <paramref name="parent"/>, or as the root when that is null.
        /// Lists with one entry per child get a neutral entry (weight 1, an empty switch value, the next blend position).
        /// </summary>
        public T AddNode<T>(T node, KlangNode? parent = null) where T : KlangNode
        {
            node.id = AllocateNodeId();
            nodes.Add(node);
            if (parent == null) { rootId = node.id; return node; }

            parent.children.Add(node.id);
            switch (parent)
            {
                case KlangRandomNode random when random.weights.Count > 0: random.weights.Add(1f); break;
                case KlangSwitchNode change: change.values.Add(node.label); break;
                case KlangBlendNode blend: blend.positions.Add(blend.positions.Count == 0 ? 0f : blend.positions[blend.positions.Count - 1] + 1f); break;
            }

            return node;
        }

        public override bool Canonicalize()
        {
            bool changed = base.Canonicalize();
            int next = Math.Max(_nextNodeId, HighestNodeId() + 1);
            changed |= next != _nextNodeId;
            _nextNodeId = next;
            changed |= Sort(nodes, static (a, b) => (a?.id ?? int.MaxValue).CompareTo(b?.id ?? int.MaxValue));
            changed |= Sort(modulators, KlangModulatorRoute.Compare);
            return Sort(parameters, KlangRtpcCurve.Compare) || changed;
        }

        protected override void CollectIssues(KlangReport report) => KlangEventRules.Check(this, report);

        private int HighestNodeId()
        {
            int highest = 0;
            foreach (KlangNode? node in nodes)
                if (node != null) highest = Math.Max(highest, node.id);
            return highest;
        }
    }
}
