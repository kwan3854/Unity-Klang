#nullable enable
using System;
using System.Collections.Generic;
using Klang.Authoring;
using UnityEditor;
using UnityEngine;

namespace Klang.Editor.Studio
{
    /// <summary>
    /// Reads and edits the flat node list of an event. Structural edits keep the per-child lists of a container (weights,
    /// values, positions, clips) in step with its children, and each is one Undo step.
    /// </summary>
    internal static class EventGraph
    {
        public static readonly Type[] NodeTypes =
        {
            typeof(KlangSampleNode), typeof(KlangRandomNode), typeof(KlangShuffleNode), typeof(KlangSequenceNode), typeof(KlangSwitchNode),
            typeof(KlangBlendNode), typeof(KlangTimelineNode), typeof(KlangModalSynthNode), typeof(KlangContinuousSynthNode),
        };

        public static string KindName(Type type)
        {
            if (type == typeof(KlangModalSynthNode)) return "Modal Synth";
            if (type == typeof(KlangContinuousSynthNode)) return "Continuous Synth";
            return type.Name.Replace("Klang", "").Replace("Node", "");
        }

        public static bool IsContainer(KlangNode node) => !(node is KlangSampleNode || node is KlangModalSynthNode || node is KlangContinuousSynthNode);

        public static KlangNode? Find(KlangEventSO asset, int id)
        {
            foreach (KlangNode? node in asset.nodes) if (node != null && node.id == id) return node;
            return null;
        }

        public static KlangNode? ParentOf(KlangEventSO asset, int id, out int index)
        {
            foreach (KlangNode? node in asset.nodes)
            {
                index = node?.children.IndexOf(id) ?? -1;
                if (index >= 0) return node;
            }
            index = -1;
            return null;
        }

        public readonly struct Row
        {
            public readonly KlangNode Node; public readonly KlangNode? Parent; public readonly int Index, Depth;
            public Row(KlangNode node, KlangNode? parent, int index, int depth) { Node = node; Parent = parent; Index = index; Depth = depth; }
        }

        /// <summary>Depth-first rows from the root. A node reached twice, or a cycle, is shown once.</summary>
        public static List<Row> Rows(KlangEventSO asset)
        {
            var rows = new List<Row>();
            var seen = new HashSet<int>();
            if (Find(asset, asset.rootId) is { } root) Visit(root, null, 0, 0);
            return rows;

            void Visit(KlangNode node, KlangNode? parent, int index, int depth)
            {
                if (!seen.Add(node.id)) return;
                rows.Add(new Row(node, parent, index, depth));
                for (int i = 0; i < node.children.Count; i++)
                    if (Find(asset, node.children[i]) is { } child) Visit(child, node, i, depth + 1);
            }
        }

        /// <summary>Weight of one blend child at a parameter value: equal power, or a straight line. Each child peaks at its position.</summary>
        public static float BlendWeight(KlangBlendNode blend, int child, float value)
        {
            if (child >= blend.positions.Count) return 1f;
            float own = blend.positions[child], lower = float.NegativeInfinity, upper = float.PositiveInfinity;
            for (int i = 0; i < blend.positions.Count; i++)
            {
                float p = blend.positions[i];
                if (i == child) continue;
                if (p < own || p == own && i < child) lower = Mathf.Max(lower, p); else upper = Mathf.Min(upper, p);
            }
            float t = 1f;
            if (value < own && !float.IsInfinity(lower)) t = own > lower ? Mathf.Clamp01((value - lower) / (own - lower)) : 0f;
            else if (value > own && !float.IsInfinity(upper)) t = upper > own ? Mathf.Clamp01((upper - value) / (upper - own)) : 0f;
            return blend.linear ? t : Mathf.Sin(t * Mathf.PI * 0.5f);
        }

        // ---- editing ----

        public static void Edit(UnityEngine.Object asset, string undoName, Action edit)
        {
            Undo.RegisterCompleteObjectUndo(asset, undoName);
            edit();
            EditorUtility.SetDirty(asset);
        }

        public static int NextId(KlangEventSO asset)
        {
            int highest = 0;
            foreach (KlangNode? node in asset.nodes) if (node != null) highest = Mathf.Max(highest, node.id);
            foreach (KlangRtpcCurve curve in asset.parameters) highest = Mathf.Max(highest, curve.nodeId);
            foreach (KlangModulatorRoute? route in asset.modulators) if (route != null) highest = Mathf.Max(highest, route.nodeId);
            return highest + 1;
        }

        /// <summary>Adds a node under a parent. Without a graph it becomes the root; under a leaf it becomes its sibling.</summary>
        public static KlangNode Add(KlangEventSO asset, int parentId, Type type, Action<KlangNode>? setup = null)
        {
            var node = (KlangNode)Activator.CreateInstance(type)!;
            Edit(asset, "Add " + KindName(type), () =>
            {
                node.id = NextId(asset);
                node.label = KindName(type);
                setup?.Invoke(node);
                KlangNode? root = Find(asset, asset.rootId), parent = Find(asset, parentId) ?? root;
                asset.nodes.Add(node);
                if (root == null) { asset.rootId = node.id; return; }
                if (parent != null && !IsContainer(parent)) parent = ParentOf(asset, parent.id, out _);
                if (parent == null)
                {
                    // A lone leaf is the root: put a Blend above it, so both layers sound together.
                    parent = new KlangBlendNode { id = NextId(asset), label = "Layers" };
                    asset.nodes.Add(parent);
                    AttachChild(parent, root.id);
                    asset.rootId = parent.id;
                }
                AttachChild(parent, node.id);
            });
            return node;
        }

        private static void AttachChild(KlangNode parent, int childId, int at = -1)
        {
            if (at < 0 || at > parent.children.Count) at = parent.children.Count;
            parent.children.Insert(at, childId);
            switch (parent)
            {
                case KlangRandomNode r: Pad(r.weights, at, 1f); r.weights.Insert(at, 1f); break;
                case KlangSwitchNode s: Pad(s.values, at, ""); s.values.Insert(at, "Value " + parent.children.Count); break;
                case KlangTimelineNode t: t.clips.Add(new KlangTimelineNode.Clip { nodeId = childId, durationSeconds = 0f }); break;
                // A blend without positions plays every child at full level, which is what "layers" means.
                case KlangBlendNode b when b.positions.Count > 0:
                    Pad(b.positions, at, 1f);
                    b.positions.Insert(at, at > 0 ? Mathf.Min(1f, b.positions[at - 1] + 0.25f) : 0f);
                    break;
            }
        }

        private static void Pad<T>(List<T> list, int count, T value) { while (list.Count < count) list.Add(value); }

        private static void DetachChild(KlangNode parent, int index)
        {
            int id = parent.children[index];
            parent.children.RemoveAt(index);
            switch (parent)
            {
                case KlangRandomNode r when index < r.weights.Count: r.weights.RemoveAt(index); break;
                case KlangSwitchNode s when index < s.values.Count: s.values.RemoveAt(index); break;
                case KlangBlendNode b when index < b.positions.Count: b.positions.RemoveAt(index); break;
                case KlangTimelineNode t: t.clips.RemoveAll(c => c.nodeId == id); break;
            }
        }

        /// <summary>Removes a node with everything below it, and the curves and modulators that pointed at those nodes.</summary>
        public static void Remove(KlangEventSO asset, int id) => Edit(asset, "Delete Layer", () =>
        {
            var doomed = new HashSet<int>();
            Collect(id);
            if (ParentOf(asset, id, out int index) is { } parent) DetachChild(parent, index);
            asset.nodes.RemoveAll(n => n == null || doomed.Contains(n.id));
            asset.parameters.RemoveAll(c => c.nodeId != 0 && doomed.Contains(c.nodeId));
            asset.modulators.RemoveAll(r => r != null && r.nodeId != 0 && doomed.Contains(r.nodeId));

            void Collect(int node)
            {
                if (!doomed.Add(node) || !(Find(asset, node) is { } found)) return;
                foreach (int child in found.children) Collect(child);
            }
        });

        public static bool Move(KlangEventSO asset, int id, int by)
        {
            KlangNode? parent = ParentOf(asset, id, out int from);
            int to = from + by;
            if (parent == null || to < 0 || to >= parent.children.Count) return false;
            Edit(asset, "Move Layer", () =>
            {
                Swap(parent.children, from, to);
                if (parent is KlangRandomNode r) Swap(r.weights, from, to);
                if (parent is KlangSwitchNode s) Swap(s.values, from, to);
                // Blend positions stay in place: moving a child up moves it to the lower region.
            });
            return true;
        }

        private static void Swap<T>(List<T> list, int a, int b)
        {
            if (Mathf.Max(a, b) < list.Count) (list[a], list[b]) = (list[b], list[a]);
        }

        public static KlangNode? Duplicate(KlangEventSO asset, int id)
        {
            KlangNode? parent = ParentOf(asset, id, out int index), source = Find(asset, id);
            if (parent == null || source == null) return null;
            KlangNode? copy = null;
            Edit(asset, "Duplicate Layer", () => { copy = Clone(source); AttachChild(parent, copy.id, index + 1); });
            return copy;

            KlangNode Clone(KlangNode original)
            {
                var clone = (KlangNode)JsonUtility.FromJson(JsonUtility.ToJson(original), original.GetType());
                clone.id = NextId(asset);
                asset.nodes.Add(clone);
                for (int i = 0; i < clone.children.Count; i++)
                {
                    int oldId = clone.children[i];
                    if (!(Find(asset, oldId) is { } child)) continue;
                    clone.children[i] = Clone(child).id;
                    if (!(clone is KlangTimelineNode timeline)) continue;
                    for (int c = 0; c < timeline.clips.Count; c++)
                        if (timeline.clips[c].nodeId == oldId) { KlangTimelineNode.Clip clip = timeline.clips[c]; clip.nodeId = clone.children[i]; timeline.clips[c] = clip; }
                }
                return clone;
            }
        }

        // ---- pitch and delay: two layer controls the node type has no field for ----

        /// <summary>
        /// A layer's pitch offset. It is stored as a flat Velocity curve on PitchSemitones for the node, which the asset
        /// format already supports, so it bakes like every other curve.
        /// </summary>
        public static float PitchOf(KlangEventSO asset, int nodeId) => FlatPitchCurve(asset, nodeId)?.curve[0].value ?? 0f;

        private static KlangRtpcCurve? FlatPitchCurve(KlangEventSO asset, int nodeId)
        {
            foreach (KlangRtpcCurve c in asset.parameters)
                if (c.nodeId == nodeId && c.target == KlangRtpcCurve.Target.PitchSemitones && c.curve.length == 1) return c;
            return null;
        }

        public static void SetPitch(KlangEventSO asset, int nodeId, float semitones) => Edit(asset, "Layer Pitch", () =>
        {
            KlangRtpcCurve? curve = FlatPitchCurve(asset, nodeId);
            if (Mathf.Abs(semitones) < 0.005f) { if (curve != null) asset.parameters.Remove(curve); return; }
            if (curve == null) asset.parameters.Add(curve = new KlangRtpcCurve { nodeId = nodeId, target = KlangRtpcCurve.Target.PitchSemitones });
            curve.curve = new AnimationCurve(new Keyframe(0f, semitones));
        });

        /// <summary>Start time of a layer. Only a Timeline can delay its children.</summary>
        public static bool TryGetDelay(KlangEventSO asset, int nodeId, out float seconds)
        {
            seconds = 0f;
            if (!(ParentOf(asset, nodeId, out _) is KlangTimelineNode timeline)) return false;
            foreach (KlangTimelineNode.Clip clip in timeline.clips) if (clip.nodeId == nodeId) seconds = clip.startSeconds;
            return true;
        }

        /// <summary>Sets the start time, and puts the layer into a Timeline first when it is not in one.</summary>
        public static void SetDelay(KlangEventSO asset, int nodeId, float seconds)
        {
            KlangNode? parent = ParentOf(asset, nodeId, out int index);
            Edit(asset, "Layer Delay", () =>
            {
                if (!(parent is KlangTimelineNode timeline))
                {
                    timeline = new KlangTimelineNode { id = NextId(asset), label = "Delayed" };
                    asset.nodes.Add(timeline);
                    if (parent != null) parent.children[index] = timeline.id; else asset.rootId = timeline.id;
                    AttachChild(timeline, nodeId);
                }
                int found = timeline.clips.FindIndex(c => c.nodeId == nodeId);
                KlangTimelineNode.Clip clip = found >= 0 ? timeline.clips[found] : new KlangTimelineNode.Clip { nodeId = nodeId };
                clip.startSeconds = Mathf.Max(0f, seconds);
                if (found >= 0) timeline.clips[found] = clip; else timeline.clips.Add(clip);
            });
        }

        /// <summary>Parameter names this event reacts to: curves and blends.</summary>
        public static HashSet<string> UsedParameters(KlangEventSO asset)
        {
            var names = new HashSet<string>(StringComparer.Ordinal);
            foreach (KlangRtpcCurve curve in asset.parameters) if (!(curve.curve.length == 1 && curve.nodeId != 0)) names.Add(curve.parameter);
            foreach (KlangNode? node in asset.nodes)
            {
                if (node is KlangBlendNode blend && blend.positions.Count > 0) names.Add(blend.parameter);
                if (node is KlangModalSynthNode) { names.Add("Velocity"); names.Add("Mass"); names.Add("Wetness"); }
                if (node is KlangContinuousSynthNode synth)
                {
                    names.Add("Velocity");
                    if (synth.model <= KlangContinuousSynthNode.Model.RopeCreak) { names.Add("Mass"); names.Add("Tension"); }
                }
            }
            return names;
        }
    }
}
