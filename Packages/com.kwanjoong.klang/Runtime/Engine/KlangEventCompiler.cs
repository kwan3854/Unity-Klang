#nullable enable
using System;
using System.Collections.Generic;
using Klang.Authoring;
using Klang.Native;
using UnityEngine;

namespace Klang
{
    /// <summary>Flattens an event asset. Runs while loading, so it may allocate; what it returns never does.</summary>
    internal sealed class KlangEventCompiler
    {
        private readonly KlangClipStore _clips;
        private readonly KlangParameterTable _parameters;
        private readonly List<KlangNodeData> _nodes = new List<KlangNodeData>();
        private readonly List<KlangChildData> _children = new List<KlangChildData>();
        private readonly List<KlangModalData> _modals = new List<KlangModalData>();
        private readonly List<NativeContinuousSynthParams> _continuous = new List<NativeContinuousSynthParams>();
        private readonly List<int> _history = new List<int>(), _used = new List<int>();
        private readonly List<ulong> _groups = new List<ulong>();
        private readonly Dictionary<int, KlangNode> _byId = new Dictionary<int, KlangNode>();
        private readonly Dictionary<int, int> _compiled = new Dictionary<int, int>();
        private readonly HashSet<int> _path = new HashSet<int>();
        private KlangEventSO _asset = null!;

        internal KlangEventCompiler(KlangClipStore clips, KlangParameterTable parameters)
        {
            _clips = clips;
            _parameters = parameters;
        }

        /// <summary>Custom modal bodies in use, null for a free place. The engine creates them and writes the ids into the events.</summary>
        internal readonly List<List<KlangModalSynthNode.Mode>?> Patches = new List<List<KlangModalSynthNode.Mode>?>();
        internal readonly List<KlangMaterialKind> PatchMaterials = new List<KlangMaterialKind>();

        internal KlangEventData Compile(KlangEventSO asset)
        {
            _asset = asset;
            _nodes.Clear(); _children.Clear(); _modals.Clear(); _continuous.Clear(); _history.Clear(); _used.Clear(); _groups.Clear();
            _byId.Clear(); _compiled.Clear(); _path.Clear();
            foreach (KlangNode? node in asset.nodes)
            {
                if (node == null) continue;
                if (!_byId.TryAdd(node.id, node)) Warn("node id " + node.id + " is used twice; the first one wins");
            }

            var data = new KlangEventData
            {
                Id = asset.Id, Key = asset.Key, Bus = asset.bus, Spatial = asset.spatial, Attenuation = asset.attenuation,
                ReverbSendDb = asset.reverbSendDb, GainMinDb = asset.gainDb.min, GainMaxDb = asset.gainDb.max,
                PitchMin = asset.pitchSemitones.min, PitchMax = asset.pitchSemitones.max, Cooldown = asset.cooldownSeconds,
                MaxInstances = Math.Max(1, asset.maxInstances), Priority = Mathf.Clamp(asset.priority, 0, 255), Steal = asset.steal,
                Virtualize = asset.virtualize,
            };
            data.Root = Visit(asset.rootId, 0);
            if (_modals.Count > 0 || _continuous.Count > 0)
            {
                data.Velocity = Use(KlangRtpcId.Velocity);
                data.Mass = Use(KlangRtpcId.Mass);
                data.Wetness = Use(KlangRtpcId.Wetness);
                data.Tension = Use(KlangRtpcId.Tension);
            }

            data.Curves = CompileCurves();
            data.Nodes = _nodes.ToArray();
            data.Children = _children.ToArray();
            data.Modals = _modals.ToArray();
            data.Continuous = _continuous.ToArray();
            data.History = _history.ToArray();
            data.Parameters = _used.ToArray();
            data.Groups = _groups.ToArray();
            return data;
        }

        private void Warn(string problem) => KlangLog.Content("event '" + _asset.Key + "': " + problem + ".", _asset);

        /// <summary>Local index of a parameter in this event, or -1.</summary>
        private int Use(KlangRtpcId id)
        {
            if (!id.IsValid) return -1;
            int global = _parameters.Add(id), local = _used.IndexOf(global);
            if (local >= 0) return local;
            if (_used.Count == KlangEventData.MaxParameters)
            {
                Warn("more than " + KlangEventData.MaxParameters + " parameters; the rest is ignored");
                return -1;
            }

            _used.Add(global);
            return _used.Count - 1;
        }

        private int Group(string name)
        {
            ulong id = KlangId.From(name).Value;
            int index = _groups.IndexOf(id);
            if (index >= 0) return index;
            if (_groups.Count == KlangEventData.MaxGroups)
            {
                Warn("more than " + KlangEventData.MaxGroups + " switch groups; '" + name + "' stays at its first value");
                return -1;
            }

            _groups.Add(id);
            return _groups.Count - 1;
        }

        private int Visit(int id, int depth)
        {
            if (_compiled.TryGetValue(id, out int done)) return done;
            if (!_byId.TryGetValue(id, out KlangNode? node))
            {
                Warn("node " + id + " does not exist");
                return -1;
            }

            if (depth >= KlangVoicePath.MaxDepth || !_path.Add(id))
            {
                Warn(depth >= KlangVoicePath.MaxDepth ? "deeper than " + KlangVoicePath.MaxDepth + " levels" : "node " + id + " contains itself");
                return -1;
            }

            var data = new KlangNodeData { AuthoredId = id, GainDb = node.gainDb, Clip = -1, Group = -1, Parameter = -1 };
            KlangChildData[] described = Describe(node, ref data);
            var children = new List<KlangChildData>(described.Length);
            foreach (KlangChildData child in described)
            {
                KlangChildData compiled = child;
                compiled.Node = Visit(child.Node, depth + 1);
                if (compiled.Node >= 0) children.Add(compiled);
            }

            data.FirstChild = _children.Count;
            data.ChildCount = children.Count;
            _children.AddRange(children);
            if (data.Kind == KlangNodeKind.Random)
            {
                data.FirstHistory = _history.Count;
                data.AvoidRepeats = Mathf.Clamp(data.AvoidRepeats, 0, Math.Max(0, data.ChildCount - 1));
                for (int i = 0; i < data.AvoidRepeats; i++) _history.Add(-1);
            }

            _path.Remove(id);
            _nodes.Add(data);
            return _compiled[id] = _nodes.Count - 1;
        }

        /// <summary>Fills in what the kind needs and returns the children, still under their authored ids.</summary>
        private KlangChildData[] Describe(KlangNode node, ref KlangNodeData data)
        {
            var children = new KlangChildData[node.children.Count];
            for (int i = 0; i < children.Length; i++) children[i] = new KlangChildData { Node = node.children[i], Weight = 1f };
            switch (node)
            {
                case KlangSampleNode sample:
                    data.Kind = KlangNodeKind.Sample;
                    data.Clip = sample.clip != null ? _clips.Add(sample.clip) : -1;
                    if (data.Clip < 0) Warn("sample node " + node.id + " has no clip");
                    data.Loop = sample.loop;
                    data.StartOffset = Mathf.Max(0f, sample.startOffsetSeconds);
                    data.FadeIn = Mathf.Max(0f, sample.fadeInSeconds);
                    data.FadeOut = Mathf.Max(0f, sample.fadeOutSeconds);
                    break;
                case KlangRandomNode random:
                    data.Kind = KlangNodeKind.Random;
                    data.AvoidRepeats = random.avoidRepeats;
                    for (int i = 0; i < children.Length && i < random.weights.Count; i++) children[i].Weight = Mathf.Max(0f, random.weights[i]);
                    break;
                case KlangSequenceNode sequence:
                    data.Kind = KlangNodeKind.Sequence;
                    data.Continuous = sequence.advance == KlangSequenceNode.Advance.Continuous;
                    data.RestartOnStop = sequence.restartOnStop;
                    break;
                case KlangSwitchNode choice:
                    data.Kind = KlangNodeKind.Switch;
                    data.Group = Group(choice.group);
                    data.Crossfade = Mathf.Max(0f, choice.crossfadeSeconds);
                    for (int i = 0; i < children.Length && i < choice.values.Count; i++) children[i].SwitchValue = KlangId.From(choice.values[i]).Value;
                    break;
                case KlangBlendNode blend:
                    data.Kind = KlangNodeKind.Blend;
                    data.Parameter = Use(KlangRtpcId.From(blend.parameter));
                    for (int i = 0; i < children.Length; i++) children[i].Position = i < blend.positions.Count ? blend.positions[i] : i;
                    Array.Sort(children, (a, b) => a.Position.CompareTo(b.Position));
                    break;
                case KlangTimelineNode timeline:
                    data.Kind = KlangNodeKind.Timeline;
                    data.LoopStart = Mathf.Max(0f, timeline.loopStartSeconds);
                    data.LoopEnd = timeline.loopEndSeconds;
                    children = new KlangChildData[timeline.clips.Count]; // a timeline names its children in its clips
                    for (int i = 0; i < children.Length; i++)
                    {
                        KlangTimelineNode.Clip clip = timeline.clips[i];
                        children[i] = new KlangChildData
                        {
                            Node = clip.nodeId, Start = Mathf.Max(0f, clip.startSeconds), Duration = Mathf.Max(0f, clip.durationSeconds),
                            FadeIn = Mathf.Max(0f, clip.fadeInSeconds), FadeOut = Mathf.Max(0f, clip.fadeOutSeconds),
                        };
                    }

                    Array.Sort(children, (a, b) => a.Start.CompareTo(b.Start));
                    break;
                case KlangModalSynthNode modal:
                    data.Kind = KlangNodeKind.Modal;
                    data.Synth = _modals.Count;
                    _modals.Add(KlangSynthTemplates.Modal(modal, AddPatch(modal.modes, modal.target)));
                    break;
                case KlangContinuousSynthNode continuous:
                    data.Kind = KlangNodeKind.Continuous;
                    data.Synth = _continuous.Count;
                    _continuous.Add(KlangSynthTemplates.Continuous(continuous));
                    break;
            }

            return children;
        }

        /// <summary>-1 for the built-in body of the material. Equal bodies share one patch.</summary>
        internal int AddPatch(List<KlangModalSynthNode.Mode> modes, KlangMaterialKind material)
        {
            if (modes.Count == 0) return -1;
            int free = -1;
            for (int i = 0; i < Patches.Count; i++)
            {
                List<KlangModalSynthNode.Mode>? other = Patches[i];
                if (other == null) free = i;
                else if (PatchMaterials[i] == material && AreEqual(other, modes)) return i;
            }

            // A copy: the list belongs to the asset, and live editing changes it.
            var copy = new List<KlangModalSynthNode.Mode>(modes);
            if (free >= 0)
            {
                Patches[free] = copy;
                PatchMaterials[free] = material;
                return free;
            }

            Patches.Add(copy);
            PatchMaterials.Add(material);
            return Patches.Count - 1;
        }

        private static bool AreEqual(List<KlangModalSynthNode.Mode> a, List<KlangModalSynthNode.Mode> b)
        {
            if (a.Count != b.Count) return false;
            for (int i = 0; i < a.Count; i++)
            {
                if (a[i].frequencyHz != b[i].frequencyHz || a[i].relativeGain != b[i].relativeGain || a[i].t60Seconds != b[i].t60Seconds) return false;
            }

            return true;
        }

        private KlangCurveData[] CompileCurves()
        {
            var curves = new List<KlangCurveData>();
            foreach (KlangRtpcCurve authored in _asset.parameters)
            {
                int node = -1;
                if (authored.nodeId != 0 && !_compiled.TryGetValue(authored.nodeId, out node))
                {
                    Warn("curve for '" + authored.parameter + "' points to the unknown node " + authored.nodeId);
                    continue;
                }

                int parameter = Use(KlangRtpcId.From(authored.parameter));
                Keyframe[] keys = authored.curve.keys;
                if (parameter < 0 || keys.Length == 0) continue;
                float min = keys[0].time, range = Mathf.Max(keys[keys.Length - 1].time - min, 1e-6f);
                var table = new float[KlangCurveData.Points];
                for (int i = 0; i < table.Length; i++) table[i] = authored.curve.Evaluate(min + range * i / (table.Length - 1));
                curves.Add(new KlangCurveData
                {
                    Parameter = parameter, Target = authored.target, Node = node, MinX = min, ScaleX = (table.Length - 1) / range,
                    SmoothingMs = Mathf.Max(0f, authored.smoothingSeconds) * 1000f, Table = table,
                });
            }

            return curves.ToArray();
        }
    }
}
