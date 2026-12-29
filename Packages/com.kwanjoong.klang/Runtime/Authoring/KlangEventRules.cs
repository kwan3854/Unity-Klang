#nullable enable
using System.Collections.Generic;
using UnityEngine;

namespace Klang.Authoring
{
    /// <summary>What makes an event playable. Errors stop a bake; warnings are likely mistakes that still play.</summary>
    internal static class KlangEventRules
    {
        /// <summary>What the engine follows from the root to a sound, both included.</summary>
        internal const int MaxDepth = KlangVoicePath.MaxDepth;
        /// <summary>Walking stops here, long after the graph was too deep, so any asset can be checked safely.</summary>
        private const int MaxRecursion = 64;

        internal static void Check(KlangEventSO asset, KlangReport report)
        {
            report.Range("reverbSendDb", asset.reverbSendDb, -80f, 12f);
            report.Range("cooldownSeconds", asset.cooldownSeconds, 0f, 3600f);
            report.Range("maxInstances", asset.maxInstances, 1, 64);
            report.Range("priority", asset.priority, 0, 255);
            if ((int)asset.bus > 31) report.Error(KlangIssueCode.OutOfRange, "bus", "bus ids run from 0 to 31");
            Spread("gainDb", asset.gainDb, -80f, 12f, report);
            Spread("pitchSemitones", asset.pitchSemitones, -36f, 36f, report);
            report.Range("audibilityCullDb", asset.audibilityCullDb, -144f, 0f);
            report.Range("maxDistance", asset.maxDistance, 0f, 1e6f);
            report.Range("polyphonyGroup", asset.polyphonyGroup, 0, KlangModulationRules.MaxGroups - 1);
            report.Range("hdrLevelDb", asset.hdrLevelDb, -40f, 60f);

            var byId = new Dictionary<int, KlangNode>();
            for (int i = 0; i < asset.nodes.Count; i++)
            {
                KlangNode? node = asset.nodes[i];
                if (node == null) { report.Error(KlangIssueCode.MissingNode, "nodes[" + i + "]", "the node is empty, or its type no longer exists"); continue; }
                if (node.id <= 0) report.Error(KlangIssueCode.OutOfRange, "nodes[" + i + "].id", "node ids start at 1");
                else if (byId.ContainsKey(node.id)) report.Error(KlangIssueCode.DuplicateNodeId, At(node, ""), "two nodes have this id");
                else byId.Add(node.id, node);
            }

            if (asset.nodes.Count == 0) report.Error(KlangIssueCode.EmptyGraph, "nodes", "the event has no nodes, so it cannot make a sound");
            else if (!byId.ContainsKey(asset.rootId)) report.Error(KlangIssueCode.MissingRoot, "rootId", "node " + asset.rootId + " does not exist");

            foreach (KlangNode node in byId.Values) Node(node, byId, report);
            Graph(asset, byId, report);
            for (int i = 0; i < asset.parameters.Count; i++) Curve(asset, i, byId, report);
            KlangModulationRules.Routes(asset, byId, report);
        }

        internal static void Modes(List<KlangModalSynthNode.Mode> modes, string field, KlangReport report)
        {
            if (modes.Count > KlangMaterialPresets.MaxModes) report.Error(KlangIssueCode.CapacityExceeded, field, modes.Count + " modes; the resonator has " + KlangMaterialPresets.MaxModes);
            for (int i = 0; i < modes.Count; i++)
            {
                string at = field + "[" + i + "]";
                report.Range(at + ".frequencyHz", modes[i].frequencyHz, 10f, 20000f);
                report.Range(at + ".relativeGain", modes[i].relativeGain, 0f, 4f);
                report.Range(at + ".t60Seconds", modes[i].t60Seconds, 0.001f, 30f);
            }
        }

        internal static string At(KlangNode node, string field) => "nodes[id " + node.id + "]" + (field.Length == 0 ? "" : "." + field);

        private static void Spread(string field, KlangRange range, float min, float max, KlangReport report)
        {
            if (report.Range(field + ".min", range.min, min, max) & report.Range(field + ".max", range.max, min, max) && range.min > range.max)
                report.Warn(KlangIssueCode.OutOfRange, field, "min is above max; the two are swapped at runtime");
        }

        private static void Count(KlangNode node, int count, string field, KlangReport report)
        {
            if (count != node.children.Count)
                report.Error(KlangIssueCode.CountMismatch, At(node, field), count + " entries for " + node.children.Count + " children");
        }

        private static void Node(KlangNode node, Dictionary<int, KlangNode> byId, KlangReport report)
        {
            report.Range(At(node, "gainDb"), node.gainDb, -80f, 12f);
            bool leaf = node is KlangSampleNode || node is KlangModalSynthNode || node is KlangContinuousSynthNode;
            if (leaf && node.children.Count > 0) report.Warn(KlangIssueCode.UnreachableNode, At(node, "children"), "a sound source plays no children");
            if (!leaf && node.children.Count == 0) report.Warn(KlangIssueCode.EmptyContainer, At(node, "children"), "the container is empty and stays silent");
            foreach (int child in node.children)
                if (!byId.ContainsKey(child)) report.Error(KlangIssueCode.MissingNode, At(node, "children"), "child " + child + " does not exist");

            switch (node)
            {
                case KlangSampleNode sample:
                    if (sample.clip == null) report.Error(KlangIssueCode.MissingClip, At(node, "clip"), "the clip is missing");
                    report.Range(At(node, "startOffsetSeconds"), sample.startOffsetSeconds, 0f, sample.clip == null ? 86400f : sample.clip.length);
                    report.Range(At(node, "fadeInSeconds"), sample.fadeInSeconds, 0f, 600f);
                    report.Range(At(node, "fadeOutSeconds"), sample.fadeOutSeconds, 0f, 600f);
                    break;
                case KlangRandomNode random: Random(random, report); break;
                case KlangSwitchNode change: Switch(change, report); break;
                case KlangBlendNode blend: Blend(blend, report); break;
                case KlangTimelineNode timeline: Timeline(timeline, report); break;
                case KlangModalSynthNode modal:
                    Material(node, "striker", modal.striker, report);
                    Material(node, "target", modal.target, report);
                    Modes(modal.modes, At(node, "modes"), report);
                    report.Range(At(node, "hardness"), modal.hardness, 0f, 1f);
                    report.Range(At(node, "strikePosition"), modal.strikePosition, 0f, 1f);
                    report.Range(At(node, "sizeScale"), modal.sizeScale, 0.1f, 10f);
                    report.Range(At(node, "dampingScale"), modal.dampingScale, 0.1f, 10f);
                    report.Range(At(node, "brightness"), modal.brightness, 0.1f, 10f);
                    break;
                case KlangContinuousSynthNode synth: Continuous(synth, report); break;
                case KlangShuffleNode shuffle:
                    if (shuffle.children.Count > KlangShuffle.MaxChildren) report.Error(KlangIssueCode.CapacityExceeded, At(node, "children"), shuffle.children.Count + " children; a shuffle deals up to " + KlangShuffle.MaxChildren);
                    report.Range(At(node, "noRepeat"), shuffle.noRepeat, 0, KlangShuffle.MaxNoRepeat);
                    break;
                case KlangSequenceNode _: break;
                default: report.Error(KlangIssueCode.MissingNode, At(node, ""), "Klang cannot play a " + node.GetType().Name); break;
            }
        }

        private static void Material(KlangNode node, string field, KlangMaterialKind kind, KlangReport report)
        {
            if ((int)kind >= KlangMaterialPresets.Count) report.Error(KlangIssueCode.OutOfRange, At(node, field), "unknown material " + (int)kind);
        }

        private static void Random(KlangRandomNode node, KlangReport report)
        {
            if (node.weights.Count > 0) Count(node, node.weights.Count, "weights", report);
            float sum = 0f;
            for (int i = 0; i < node.weights.Count; i++)
                if (report.Range(At(node, "weights[" + i + "]"), node.weights[i], 0f, 1e6f)) sum += node.weights[i];
            if (node.weights.Count > 0 && sum <= 0f) report.Error(KlangIssueCode.OutOfRange, At(node, "weights"), "all weights are 0, so nothing can be picked");
            if (node.avoidRepeats > 0 && node.weights.Count > 1 && sum > 0f)
            {
                int enabled = 0;
                bool unequal = false;
                for (int i = 0; i < node.weights.Count; i++)
                {
                    if (node.weights[i] > 0f) enabled++;
                    unequal |= node.weights[i] != node.weights[0];
                }
                if (unequal || enabled <= node.avoidRepeats)
                    report.Warn(KlangIssueCode.WeightHistory, At(node, "avoidRepeats"),
                        "Repeat protection changes the odds. Zero-weight choices stay disabled. Set Avoid Repeats to 0 for the written proportions.");
            }
            if (node.avoidRepeats < 0) report.Error(KlangIssueCode.OutOfRange, At(node, "avoidRepeats"), "must be 0 or more");
        }

        private static void Switch(KlangSwitchNode node, KlangReport report)
        {
            Count(node, node.values.Count, "values", report);
            if (string.IsNullOrEmpty(node.group)) report.Error(KlangIssueCode.InvalidName, At(node, "group"), "the switch group has no name");
            var seen = new HashSet<string>();
            foreach (string value in node.values)
            {
                if (string.IsNullOrEmpty(value)) report.Error(KlangIssueCode.InvalidName, At(node, "values"), "a switch value has no name");
                else if (!seen.Add(value)) report.Error(KlangIssueCode.DuplicateEntry, At(node, "values"), "'" + value + "' is listed twice");
            }

            report.Range(At(node, "crossfadeSeconds"), node.crossfadeSeconds, 0f, 60f);
        }

        private static void Blend(KlangBlendNode node, KlangReport report)
        {
            Count(node, node.positions.Count, "positions", report);
            if (string.IsNullOrEmpty(node.parameter)) report.Error(KlangIssueCode.InvalidName, At(node, "parameter"), "the blend has no parameter");
            var seen = new HashSet<float>();
            for (int i = 0; i < node.positions.Count; i++)
                if (report.Range(At(node, "positions[" + i + "]"), node.positions[i], -1e6f, 1e6f) && !seen.Add(node.positions[i]))
                    report.Error(KlangIssueCode.DuplicateEntry, At(node, "positions"), "two children sit at " + node.positions[i]);
        }

        private static void Timeline(KlangTimelineNode node, KlangReport report)
        {
            for (int i = 0; i < node.clips.Count; i++)
            {
                KlangTimelineNode.Clip clip = node.clips[i];
                string at = "clips[" + i + "]";
                if (!node.children.Contains(clip.nodeId)) report.Error(KlangIssueCode.MissingNode, At(node, at), "node " + clip.nodeId + " is not a child of this timeline");
                report.Range(At(node, at + ".startSeconds"), clip.startSeconds, 0f, 86400f);
                report.Range(At(node, at + ".durationSeconds"), clip.durationSeconds, 0.001f, 86400f);
                report.Range(At(node, at + ".fadeInSeconds"), clip.fadeInSeconds, 0f, 86400f);
                report.Range(At(node, at + ".fadeOutSeconds"), clip.fadeOutSeconds, 0f, 86400f);
            }

            bool finite = report.Range(At(node, "loopStartSeconds"), node.loopStartSeconds, 0f, 86400f) & report.Range(At(node, "loopEndSeconds"), node.loopEndSeconds, 0f, 86400f);
            if (finite && node.loopEndSeconds > 0f && node.loopEndSeconds <= node.loopStartSeconds)
                report.Error(KlangIssueCode.OutOfRange, At(node, "loopEndSeconds"), "the loop ends before it starts");
        }

        private static void Continuous(KlangContinuousSynthNode node, KlangReport report)
        {
            Material(node, "body", node.body, report);
            Material(node, "surface", node.surface, report);
            if ((int)node.model > (int)KlangContinuousSynthNode.Model.Gibberish) report.Error(KlangIssueCode.OutOfRange, At(node, "model"), "unknown model " + (int)node.model);
            report.Range(At(node, "roughness"), node.roughness, 0f, 1f);
            report.Range(At(node, "tension"), node.tension, 0f, 1f);
            report.Range(At(node, "turbulence"), node.turbulence, 0f, 1f);
            report.Range(At(node, "flowLitresPerSecond"), node.flowLitresPerSecond, 0f, 1000f);
            report.Range(At(node, "nozzlePressureKpa"), node.nozzlePressureKpa, 0f, 10000f);
            report.Range(At(node, "pitchHz"), node.pitchHz, 20f, 2000f);
            report.Range(At(node, "syllablesPerSecond"), node.syllablesPerSecond, 0.1f, 50f);
            report.Range(At(node, "formantShift"), node.formantShift, 0.25f, 4f);
            report.Range(At(node, "breathiness"), node.breathiness, 0f, 1f);
        }

        private static void Graph(KlangEventSO asset, Dictionary<int, KlangNode> byId, KlangReport report)
        {
            if (!byId.TryGetValue(asset.rootId, out KlangNode? root)) return;
            var parents = new Dictionary<int, int>();
            var heights = new Dictionary<int, int>(); // nodes on the longest way down, for every node that was visited
            var path = new HashSet<int>();
            int depth = Walk(root);
            if (depth > MaxDepth) report.Error(KlangIssueCode.CapacityExceeded, "nodes", "the longest way from the root to a sound has " + (depth >= MaxRecursion ? "too many" : depth.ToString()) + " nodes; the engine follows " + MaxDepth);
            foreach (KlangNode node in byId.Values)
                if (!heights.ContainsKey(node.id)) report.Warn(KlangIssueCode.UnreachableNode, At(node, ""), "no path leads here from the root, so it never plays");
            Inputs(asset, byId, heights, report);

            int Walk(KlangNode node)
            {
                if (path.Count >= MaxRecursion) return MaxRecursion;
                int below = 0;
                path.Add(node.id);
                foreach (int id in node.children)
                {
                    if (!byId.TryGetValue(id, out KlangNode? child)) continue;
                    if (path.Contains(id)) { report.Error(KlangIssueCode.GraphCycle, At(node, "children"), "node " + id + " contains itself"); continue; }
                    if (parents.TryGetValue(id, out int other)) report.Warn(KlangIssueCode.SharedNode, At(child, ""), "used by nodes " + other + " and " + node.id + ", which share its play state");
                    else parents.Add(id, node.id);
                    below = System.Math.Max(below, heights.TryGetValue(id, out int known) ? known : Walk(child));
                }

                path.Remove(node.id);
                return heights[node.id] = below + 1;
            }
        }

        /// <summary>An instance has a fixed number of parameters and switch groups, so a frame of the game never allocates.</summary>
        private static void Inputs(KlangEventSO asset, Dictionary<int, KlangNode> byId, Dictionary<int, int> reachable, KlangReport report)
        {
            var parameters = new HashSet<ulong>();
            var groups = new HashSet<ulong>();
            foreach (KlangRtpcCurve? curve in asset.parameters)
                if (curve != null && !string.IsNullOrEmpty(curve.parameter)) parameters.Add(KlangRtpcId.From(curve.parameter).Value);
            foreach (KlangNode node in byId.Values)
            {
                if (!reachable.ContainsKey(node.id)) continue;
                if (node is KlangBlendNode blend && !string.IsNullOrEmpty(blend.parameter)) parameters.Add(KlangRtpcId.From(blend.parameter).Value);
                if (node is KlangSwitchNode change && !string.IsNullOrEmpty(change.group)) groups.Add(KlangId.From(change.group).Value);
                if (!(node is KlangModalSynthNode) && !(node is KlangContinuousSynthNode)) continue;
                parameters.Add(KlangRtpcId.Velocity.Value);
                parameters.Add(KlangRtpcId.Mass.Value);
                parameters.Add(KlangRtpcId.Wetness.Value);
                parameters.Add(KlangRtpcId.Tension.Value);
            }

            if (parameters.Count > KlangEventData.MaxParameters) report.Error(KlangIssueCode.CapacityExceeded, "parameters", parameters.Count + " parameters, those of its synths included; an event has room for " + KlangEventData.MaxParameters);
            if (groups.Count > KlangEventData.MaxGroups) report.Error(KlangIssueCode.CapacityExceeded, "nodes", groups.Count + " switch groups; an event has room for " + KlangEventData.MaxGroups);
        }

        private static void Curve(KlangEventSO asset, int index, Dictionary<int, KlangNode> byId, KlangReport report)
        {
            KlangRtpcCurve? curve = asset.parameters[index];
            string at = "parameters[" + index + "]";
            if (curve == null) { report.Error(KlangIssueCode.MissingReference, at, "the curve is empty"); return; }
            if (string.IsNullOrEmpty(curve.parameter)) report.Error(KlangIssueCode.InvalidName, at + ".parameter", "the parameter has no name");
            if (curve.nodeId != 0 && !byId.ContainsKey(curve.nodeId)) report.Error(KlangIssueCode.MissingNode, at + ".nodeId", "node " + curve.nodeId + " does not exist");
            if (curve.nodeId == 0 && curve.target == KlangRtpcCurve.Target.NodeWeight) report.Error(KlangIssueCode.MissingNode, at + ".nodeId", "a node weight needs a node");
            report.Range(at + ".smoothingSeconds", curve.smoothingSeconds, 0f, 60f);
            if (curve.curve == null || curve.curve.length == 0) { report.Error(KlangIssueCode.InvalidCurve, at + ".curve", "the curve has no keys"); return; }
            if (Repeats(curve.curve.preWrapMode) || Repeats(curve.curve.postWrapMode))
                report.Warn(KlangIssueCode.InvalidCurve, at + ".curve", "loop and ping-pong are not baked; the curve holds its end values");
            for (int other = 0; other < index; other++)
                if (KlangRtpcCurve.Compare(asset.parameters[other], curve) == 0) report.Warn(KlangIssueCode.DuplicateEntry, at, "another curve maps the same parameter to the same target; both apply");
        }

        private static bool Repeats(WrapMode mode) => mode == WrapMode.Loop || mode == WrapMode.PingPong;
    }
}
