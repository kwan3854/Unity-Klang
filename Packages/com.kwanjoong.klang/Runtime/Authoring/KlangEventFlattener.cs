#nullable enable
using System;
using System.Collections.Generic;
using UnityEngine;

namespace Klang.Authoring
{
    /// <summary>Flattens event graphs. Only sees events without structural errors, so ids resolve and graphs have no cycles.</summary>
    internal sealed class KlangEventFlattener
    {
        private readonly KlangTableBuilder _tables;
        private readonly Dictionary<KlangAttenuationSO, int> _attenuations;
        private readonly Dictionary<KlangModulatorSO, int> _modulators;
        private readonly List<KlangCompiledNode> _nodes = new List<KlangCompiledNode>();
        private readonly List<KlangCompiledSample> _samples = new List<KlangCompiledSample>();
        private readonly List<KlangCompiledRandom> _randoms = new List<KlangCompiledRandom>();
        private readonly List<KlangCompiledSequence> _sequences = new List<KlangCompiledSequence>();
        private readonly List<KlangCompiledSwitch> _switches = new List<KlangCompiledSwitch>();
        private readonly List<KlangCompiledBlend> _blends = new List<KlangCompiledBlend>();
        private readonly List<KlangCompiledTimeline> _timelines = new List<KlangCompiledTimeline>();
        private readonly List<KlangCompiledTimelineClip> _timelineClips = new List<KlangCompiledTimelineClip>();
        private readonly List<KlangCompiledModal> _modals = new List<KlangCompiledModal>();
        private readonly List<KlangCompiledContinuous> _continuous = new List<KlangCompiledContinuous>();
        private readonly List<KlangCompiledRtpc> _rtpcs = new List<KlangCompiledRtpc>();
        private readonly List<KlangCompiledShuffle> _shuffles = new List<KlangCompiledShuffle>();
        private readonly List<KlangCompiledRoute> _routes = new List<KlangCompiledRoute>();
        /// <summary>Node id to row, for the event being compiled.</summary>
        private readonly Dictionary<int, int> _rows = new Dictionary<int, int>();

        internal KlangEventFlattener(KlangTableBuilder tables, Dictionary<KlangAttenuationSO, int> attenuations, Dictionary<KlangModulatorSO, int> modulators)
        {
            _tables = tables;
            _attenuations = attenuations;
            _modulators = modulators;
        }

        internal void Compile(List<KlangEventSO> events, KlangCompiledBank result)
        {
            result._events = new KlangCompiledEvent[events.Count];
            for (int i = 0; i < events.Count; i++) result._events[i] = Event(events[i]);
            result._nodes = _nodes.ToArray();
            result._samples = _samples.ToArray();
            result._randoms = _randoms.ToArray();
            result._sequences = _sequences.ToArray();
            result._switches = _switches.ToArray();
            result._blends = _blends.ToArray();
            result._timelines = _timelines.ToArray();
            result._timelineClips = _timelineClips.ToArray();
            result._modals = _modals.ToArray();
            result._continuous = _continuous.ToArray();
            result._rtpcs = _rtpcs.ToArray();
            result._shuffles = _shuffles.ToArray();
            result._routes = _routes.ToArray();
        }

        private KlangCompiledEvent Event(KlangEventSO asset)
        {
            _rows.Clear();
            int firstNode = _nodes.Count, firstRtpc = _rtpcs.Count, firstRoute = _routes.Count;
            Node(asset, asset.FindNode(asset.rootId)!);
            Rtpcs(asset);
            Routes(asset);
            int attenuation = -1;
            if (asset.attenuation != null && _attenuations.TryGetValue(asset.attenuation, out int row)) attenuation = row;
            return new KlangCompiledEvent
            {
                Id = asset.Id,
                Nodes = KlangTableBuilder.Slice(firstNode, _nodes.Count), Rtpcs = KlangTableBuilder.Slice(firstRtpc, _rtpcs.Count),
                Routes = KlangTableBuilder.Slice(firstRoute, _routes.Count),
                Attenuation = attenuation, Bus = asset.bus, Spatial = asset.spatial, Steal = asset.steal, Virtualize = Flag(asset.virtualize),
                Priority = asset.priority, MaxInstances = asset.maxInstances,
                ReverbSend = KlangUnits.Gain(asset.reverbSendDb), CooldownSeconds = asset.cooldownSeconds,
                GainDbMin = Math.Min(asset.gainDb.min, asset.gainDb.max), GainDbMax = Math.Max(asset.gainDb.min, asset.gainDb.max),
                PitchSemitonesMin = Math.Min(asset.pitchSemitones.min, asset.pitchSemitones.max), PitchSemitonesMax = Math.Max(asset.pitchSemitones.min, asset.pitchSemitones.max),
                AudibilityCullDb = asset.audibilityCullDb, MaxDistance = asset.maxDistance, HdrLevelDb = asset.hdrLevelDb,
                LimitPerEmitter = Flag(asset.limitPerEmitter), PolyphonyGroup = asset.polyphonyGroup,
            };
        }

        /// <summary>Adds a node and everything below it, parents first, and returns its row. A shared node is added once.</summary>
        private int Node(KlangEventSO asset, KlangNode node)
        {
            if (_rows.TryGetValue(node.id, out int row)) return row;
            row = _nodes.Count;
            _rows.Add(node.id, row);
            _nodes.Add(default);

            int[] order = IsLeaf(node) ? Array.Empty<int>() : ChildOrder(node);
            var children = new int[order.Length];
            for (int i = 0; i < order.Length; i++) children[i] = Node(asset, asset.FindNode(node.children[order[i]])!);

            int first = _tables.Links.Count;
            _tables.Links.AddRange(children);
            (KlangCompiledNodeKind kind, int payload) = Payload(node, order);
            _nodes[row] = new KlangCompiledNode
            {
                SourceId = node.id, Kind = kind, Payload = payload, Gain = KlangUnits.Gain(node.gainDb), Children = KlangTableBuilder.Slice(first, _tables.Links.Count),
            };
            return row;
        }

        /// <summary>Visits samples in the order in which <see cref="Node"/> adds their clips.</summary>
        internal static void CollectClips(KlangEventSO asset, KlangNode node, KlangTableBuilder tables, HashSet<int> seen)
        {
            if (!seen.Add(node.id)) return;
            if (node is KlangSampleNode sample) { tables.AddClip(sample.clip); return; }
            if (IsLeaf(node)) return;
            foreach (int i in ChildOrder(node))
            {
                KlangNode? child = asset.FindNode(node.children[i]);
                if (child != null) CollectClips(asset, child, tables, seen);
            }
        }

        private static bool IsLeaf(KlangNode node) => node is KlangSampleNode || node is KlangModalSynthNode || node is KlangContinuousSynthNode;

        /// <summary>Authored order, except for a blend, whose children are sorted by position.</summary>
        private static int[] ChildOrder(KlangNode node)
        {
            var order = new int[node.children.Count];
            for (int i = 0; i < order.Length; i++) order[i] = i;
            if (node is KlangBlendNode blend) Array.Sort(order, (a, b) => blend.positions[a].CompareTo(blend.positions[b])); // positions differ, so the order is unique
            return order;
        }

        private (KlangCompiledNodeKind, int) Payload(KlangNode node, int[] order)
        {
            switch (node)
            {
                case KlangSampleNode sample:
                    return (KlangCompiledNodeKind.Sample, Add(_samples, new KlangCompiledSample
                    {
                        Clip = _tables.AddClip(sample.clip), Loop = Flag(sample.loop),
                        StartOffsetSeconds = sample.startOffsetSeconds, FadeInSeconds = sample.fadeInSeconds, FadeOutSeconds = sample.fadeOutSeconds,
                    }));
                case KlangRandomNode random:
                    return (KlangCompiledNodeKind.Random, Add(_randoms, new KlangCompiledRandom
                    {
                        Weights = Weights(random), AvoidRepeats = Mathf.Clamp(random.avoidRepeats, 0, Math.Max(0, random.children.Count - 1)),
                    }));
                case KlangSequenceNode sequence:
                    return (KlangCompiledNodeKind.Sequence, Add(_sequences, new KlangCompiledSequence
                    {
                        Continuous = Flag(sequence.advance == KlangSequenceNode.Advance.Continuous), RestartOnStop = Flag(sequence.restartOnStop),
                    }));
                case KlangSwitchNode change:
                    int firstId = _tables.Ids.Count;
                    foreach (string value in change.values) _tables.Ids.Add(KlangId.From(value));
                    return (KlangCompiledNodeKind.Switch, Add(_switches, new KlangCompiledSwitch
                    {
                        Group = KlangId.From(change.group), Values = KlangTableBuilder.Slice(firstId, _tables.Ids.Count), CrossfadeSeconds = change.crossfadeSeconds,
                    }));
                case KlangBlendNode blend:
                    int firstPosition = _tables.Values.Count;
                    foreach (int i in order) _tables.Values.Add(blend.positions[i]);
                    return (KlangCompiledNodeKind.Blend, Add(_blends, new KlangCompiledBlend
                    {
                        Parameter = KlangRtpcId.From(blend.parameter), Positions = KlangTableBuilder.Slice(firstPosition, _tables.Values.Count), Linear = Flag(blend.linear),
                    }));
                case KlangTimelineNode timeline:
                    int firstClip = _timelineClips.Count;
                    foreach (KlangTimelineNode.Clip clip in timeline.clips)
                    {
                        _timelineClips.Add(new KlangCompiledTimelineClip
                        {
                            Node = _rows[clip.nodeId], StartSeconds = clip.startSeconds, DurationSeconds = clip.durationSeconds,
                            FadeInSeconds = clip.fadeInSeconds, FadeOutSeconds = clip.fadeOutSeconds,
                        });
                    }

                    return (KlangCompiledNodeKind.Timeline, Add(_timelines, new KlangCompiledTimeline
                    {
                        Clips = KlangTableBuilder.Slice(firstClip, _timelineClips.Count), LoopStartSeconds = timeline.loopStartSeconds, LoopEndSeconds = timeline.loopEndSeconds,
                    }));
                case KlangShuffleNode shuffle:
                    return (KlangCompiledNodeKind.Shuffle, Add(_shuffles, new KlangCompiledShuffle
                    {
                        NoRepeat = Mathf.Clamp(shuffle.noRepeat, 0, Math.Max(0, shuffle.children.Count - 1)), SharedByAllEmitters = Flag(shuffle.sharedByAllEmitters),
                    }));
                case KlangModalSynthNode modal: return (KlangCompiledNodeKind.ModalSynth, Add(_modals, Modal(modal)));
                default: return (KlangCompiledNodeKind.ContinuousSynth, Add(_continuous, Synth((KlangContinuousSynthNode)node)));
            }
        }

        private KlangSlice Weights(KlangRandomNode node)
        {
            int first = _tables.Values.Count, count = node.children.Count;
            float sum = 0f;
            foreach (float weight in node.weights) sum += weight;
            for (int i = 0; i < count; i++) _tables.Values.Add(node.weights.Count == 0 ? 1f / count : node.weights[i] / sum);
            return KlangTableBuilder.Slice(first, _tables.Values.Count);
        }

        private KlangCompiledModal Modal(KlangModalSynthNode node)
        {
            bool custom = node.modes.Count > 0;
            return new KlangCompiledModal
            {
                Striker = (int)node.striker, Target = (int)node.target,
                BuiltInPatch = custom ? 0 : KlangMaterialPresets.BuiltInPatchBase + (int)node.target,
                Modes = custom ? _tables.AddModes(node.modes) : _tables.AddModes(KlangMaterialPresets.Modes(node.target)),
                StrikerHardness = node.hardness, StrikePosition = node.strikePosition,
                SizeScale = node.sizeScale, DampingScale = node.dampingScale, Brightness = node.brightness,
            };
        }

        private static KlangCompiledContinuous Synth(KlangContinuousSynthNode node) => new KlangCompiledContinuous
        {
            Model = (int)node.model, Body = (int)node.body, Surface = (int)node.surface,
            Roughness = node.roughness, Tension = node.tension, Turbulence = node.turbulence,
            FlowLitresPerSecond = node.flowLitresPerSecond, NozzlePressureKpa = node.nozzlePressureKpa,
            PitchHz = node.pitchHz, SyllablesPerSecond = node.syllablesPerSecond, FormantShift = node.formantShift, Breathiness = node.breathiness,
        };

        private void Rtpcs(KlangEventSO asset)
        {
            var curves = new List<KlangRtpcCurve>(asset.parameters);
            KlangAssetSO.Sort(curves, KlangRtpcCurve.Compare);
            Span<float> points = stackalloc float[KlangCurveTable.RtpcPoints];
            foreach (KlangRtpcCurve curve in curves)
            {
                // A curve on a node that the root does not reach has nothing to move.
                int node = -1;
                if (curve.nodeId != 0 && !_rows.TryGetValue(curve.nodeId, out node)) continue;
                KlangCurveTable.Bake(curve.curve, points, KlangRtpcCurve.Neutral(curve.target), out float min, out float max);
                _rtpcs.Add(new KlangCompiledRtpc
                {
                    Parameter = KlangRtpcId.From(curve.parameter), Target = curve.target, Node = node,
                    Table = _tables.CurvePoints.Count / KlangCurveTable.RtpcPoints, Min = min, Max = max, SmoothingSeconds = curve.smoothingSeconds,
                });
                foreach (float point in points) _tables.CurvePoints.Add(point);
            }
        }

        private void Routes(KlangEventSO asset)
        {
            var routes = new List<KlangModulatorRoute>(asset.modulators);
            KlangAssetSO.Sort(routes, KlangModulatorRoute.Compare);
            foreach (KlangModulatorRoute route in routes)
            {
                // A modulator with an error of its own is reported there; the event plays on without it.
                if (route.modulator == null || !_modulators.TryGetValue(route.modulator, out int modulator)) continue;
                int node = -1;
                if (route.nodeId != 0 && !_rows.TryGetValue(route.nodeId, out node)) continue;
                _routes.Add(new KlangCompiledRoute { Modulator = modulator, Target = route.target, Node = node, Amount = route.amount });
            }
        }

        private static byte Flag(bool value) => value ? (byte)1 : (byte)0;

        private static int Add<T>(List<T> list, T item)
        {
            list.Add(item);
            return list.Count - 1;
        }
    }
}
