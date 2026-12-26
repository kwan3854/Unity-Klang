#nullable enable
using System;
using System.Collections.Generic;
using Klang.Authoring;
using Klang.Native;
using UnityEngine;

namespace Klang
{
    /// <summary>
    /// Turns the rows of a compiled bank into the data an event plays from. A baked file and a bank that was compiled a
    /// moment ago take the same way, so they sound the same. Runs while loading, so it may allocate; its results never do.
    /// </summary>
    internal sealed class KlangEventCompiler
    {
        private readonly KlangClipStore _clips;
        private readonly KlangParameterTable _parameters;
        private readonly List<KlangNodeData> _nodes = new List<KlangNodeData>();
        private readonly List<int> _heights = new List<int>(); // nodes on the longest way down, one per node
        private readonly List<KlangChildData> _children = new List<KlangChildData>();
        private readonly List<KlangModalData> _modals = new List<KlangModalData>();
        private readonly List<NativeContinuousSynthParams> _continuous = new List<NativeContinuousSynthParams>();
        private readonly List<int> _history = new List<int>(), _used = new List<int>();
        private readonly List<ulong> _groups = new List<ulong>();
        private readonly List<KlangShuffleData> _bags = new List<KlangShuffleData>();
        /// <summary>Row in the bank to index in the event. -1 while the row is being read.</summary>
        private readonly Dictionary<int, int> _read = new Dictionary<int, int>();
        private KlangCompiledBank _bank = null!;
        private int[] _clipOfRow = Array.Empty<int>();

        internal KlangEventCompiler(KlangClipStore clips, KlangParameterTable parameters)
        {
            _clips = clips;
            _parameters = parameters;
        }

        /// <summary>Custom modal bodies in use, null for a free place. The engine creates them and writes the ids into the events.</summary>
        internal readonly List<KlangModalSynthNode.Mode[]?> Patches = new List<KlangModalSynthNode.Mode[]?>();
        internal readonly List<KlangMaterialKind> PatchMaterials = new List<KlangMaterialKind>();

        /// <summary>The bank that the next calls of <see cref="Read"/> are about.</summary>
        internal void Open(KlangCompiledBank bank)
        {
            _bank = bank;
            _clipOfRow = _clips.AddAll(bank);
        }

        internal KlangEventData Read(int row)
        {
            _nodes.Clear(); _heights.Clear(); _children.Clear(); _modals.Clear(); _continuous.Clear(); _history.Clear(); _used.Clear(); _groups.Clear(); _bags.Clear(); _read.Clear();
            KlangCompiledEvent from = _bank.Events[row];
            var data = new KlangEventData
            {
                Id = from.Id, Bus = from.Bus, Spatial = from.Spatial, ReverbSendDb = KlangMath.GainToFaderDb(from.ReverbSend),
                GainMinDb = from.GainDbMin, GainMaxDb = from.GainDbMax, PitchMin = from.PitchSemitonesMin, PitchMax = from.PitchSemitonesMax,
                Cooldown = from.CooldownSeconds, MaxInstances = Math.Max(1, from.MaxInstances), Priority = Mathf.Clamp(from.Priority, 0, 255),
                Steal = from.Steal, Virtualize = from.Virtualize != 0, CullDb = from.AudibilityCullDb, MaxDistance = from.MaxDistance, HdrLevelDb = from.HdrLevelDb,
                PerEmitter = from.LimitPerEmitter != 0, PolyphonyGroup = from.PolyphonyGroup,
            };
            if (data.PerEmitter) data.LastPlays = new KlangEmitterTable<double>(double.NegativeInfinity);
            if (from.Attenuation >= 0)
            {
                data.Attenuation = _bank.Attenuations[from.Attenuation];
                data.Rolloff = _bank.RolloffCurve(data.Attenuation.Value).ToArray();
            }

            data.Root = from.Nodes.Count > 0 ? Visit(from.Nodes.First) : -1;
            // The path of a voice has room for this many; the asset rules refuse such an event before it gets here.
            if (data.Root >= 0 && _heights[data.Root] > KlangVoicePath.MaxDepth) data.Root = -1;
            if (_modals.Count > 0 || _continuous.Count > 0)
            {
                data.Velocity = Use(KlangRtpcId.Velocity);
                data.Mass = Use(KlangRtpcId.Mass);
                data.Wetness = Use(KlangRtpcId.Wetness);
                data.Tension = Use(KlangRtpcId.Tension);
            }

            data.Curves = Curves(from.Rtpcs);
            data.Nodes = _nodes.ToArray();
            data.Children = _children.ToArray();
            data.Modals = _modals.ToArray();
            data.Continuous = _continuous.ToArray();
            data.History = _history.ToArray();
            data.Parameters = _used.ToArray();
            data.Groups = _groups.ToArray();
            data.Bags = _bags.ToArray();
            foreach (KlangShuffleData bag in data.Bags) bag.Salt ^= data.Id.Value;
            Modulators(from.Routes, data);
            KlangEventRoutes.Survey(data);
            return data;
        }

        /// <summary>Local index of a parameter in this event, or -1.</summary>
        private int Use(KlangRtpcId id)
        {
            if (!id.IsValid) return -1;
            int global = _parameters.Add(id), local = _used.IndexOf(global);
            if (local >= 0) return local;
            if (_used.Count == KlangEventData.MaxParameters) return -1;
            _used.Add(global);
            return _used.Count - 1;
        }

        private int Group(KlangId id)
        {
            int index = _groups.IndexOf(id.Value);
            if (index >= 0) return index;
            if (_groups.Count == KlangEventData.MaxGroups) return -1;
            _groups.Add(id.Value);
            return _groups.Count - 1;
        }

        /// <summary>Reads a node after its children and returns its index, or -1 for a node that contains itself.</summary>
        private int Visit(int row)
        {
            if (_read.TryGetValue(row, out int done)) return done;
            _read[row] = -1;
            KlangCompiledNode from = _bank.Nodes[row];
            var data = new KlangNodeData { AuthoredId = from.SourceId, GainDb = KlangMath.GainToFaderDb(from.Gain), Clip = -1, Group = -1, Parameter = -1 };
            var children = new List<KlangChildData>();
            int height = 0;
            foreach (KlangChildData child in Describe(from, ref data))
            {
                KlangChildData read = child;
                read.Node = Visit(child.Node);
                if (read.Node < 0) continue;
                height = Math.Max(height, _heights[read.Node]);
                children.Add(read);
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

            _nodes.Add(data);
            _heights.Add(height + 1);
            return _read[row] = _nodes.Count - 1;
        }

        /// <summary>Fills in what the kind needs and returns the children, still as rows of the bank.</summary>
        private KlangChildData[] Describe(in KlangCompiledNode from, ref KlangNodeData data)
        {
            var children = new KlangChildData[from.Children.Count];
            for (int i = 0; i < children.Length; i++) children[i] = new KlangChildData { Node = _bank.Links[from.Children.First + i], Weight = 1f };
            switch (from.Kind)
            {
                case KlangCompiledNodeKind.Sample:
                    KlangCompiledSample sample = _bank.Samples[from.Payload];
                    data.Kind = KlangNodeKind.Sample;
                    data.Clip = sample.Clip >= 0 ? _clipOfRow[sample.Clip] : -1;
                    data.Loop = sample.Loop != 0;
                    data.StartOffset = sample.StartOffsetSeconds;
                    data.FadeIn = sample.FadeInSeconds;
                    data.FadeOut = sample.FadeOutSeconds;
                    break;
                case KlangCompiledNodeKind.Random:
                    KlangCompiledRandom random = _bank.Randoms[from.Payload];
                    data.Kind = KlangNodeKind.Random;
                    data.AvoidRepeats = random.AvoidRepeats;
                    for (int i = 0; i < children.Length; i++) children[i].Weight = _bank.Values[random.Weights.First + i];
                    break;
                case KlangCompiledNodeKind.Sequence:
                    KlangCompiledSequence sequence = _bank.Sequences[from.Payload];
                    data.Kind = KlangNodeKind.Sequence;
                    data.Continuous = sequence.Continuous != 0;
                    data.RestartOnStop = sequence.RestartOnStop != 0;
                    break;
                case KlangCompiledNodeKind.Switch:
                    KlangCompiledSwitch choice = _bank.Switches[from.Payload];
                    data.Kind = KlangNodeKind.Switch;
                    data.Group = Group(choice.Group);
                    data.Crossfade = choice.CrossfadeSeconds;
                    for (int i = 0; i < children.Length; i++) children[i].SwitchValue = _bank.Ids[choice.Values.First + i].Value;
                    break;
                case KlangCompiledNodeKind.Blend:
                    KlangCompiledBlend blend = _bank.Blends[from.Payload];
                    data.Kind = KlangNodeKind.Blend;
                    data.Parameter = Use(blend.Parameter);
                    data.Linear = blend.Linear != 0;
                    for (int i = 0; i < children.Length; i++) children[i].Position = _bank.Values[blend.Positions.First + i];
                    break;
                case KlangCompiledNodeKind.Timeline:
                    KlangCompiledTimeline timeline = _bank.Timelines[from.Payload];
                    data.Kind = KlangNodeKind.Timeline;
                    data.LoopStart = timeline.LoopStartSeconds;
                    data.LoopEnd = timeline.LoopEndSeconds;
                    children = new KlangChildData[timeline.Clips.Count]; // a timeline names its children in its clips
                    for (int i = 0; i < children.Length; i++)
                    {
                        KlangCompiledTimelineClip clip = _bank.TimelineClips[timeline.Clips.First + i];
                        children[i] = new KlangChildData { Node = clip.Node, Start = clip.StartSeconds, Duration = clip.DurationSeconds, FadeIn = clip.FadeInSeconds, FadeOut = clip.FadeOutSeconds };
                    }

                    // Array.Sort may swap clips that start together, which would change what a seed plays.
                    for (int i = 1; i < children.Length; i++)
                        for (int j = i; j > 0 && children[j].Start < children[j - 1].Start; j--) (children[j], children[j - 1]) = (children[j - 1], children[j]);
                    break;
                case KlangCompiledNodeKind.Shuffle:
                    KlangCompiledShuffle shuffle = _bank.Shuffles[from.Payload];
                    data.Kind = KlangNodeKind.Shuffle;
                    data.NoRepeat = shuffle.NoRepeat;
                    data.Bag = _bags.Count;
                    _bags.Add(new KlangShuffleData
                    {
                        Salt = KlangShuffle.SplitMix((ulong)from.SourceId), PerEmitter = shuffle.SharedByAllEmitters != 0 ? null : new KlangEmitterTable<KlangShuffleBag>(default),
                    });
                    break;
                case KlangCompiledNodeKind.ModalSynth:
                    KlangCompiledModal modal = _bank.Modals[from.Payload];
                    data.Kind = KlangNodeKind.Modal;
                    data.Synth = _modals.Count;
                    _modals.Add(KlangSynthTemplates.Modal(modal, AddPatch(_bank, modal.BuiltInPatch, modal.Modes, (KlangMaterialKind)modal.Target)));
                    break;
                case KlangCompiledNodeKind.ContinuousSynth:
                    data.Kind = KlangNodeKind.Continuous;
                    data.Synth = _continuous.Count;
                    _continuous.Add(KlangSynthTemplates.Continuous(_bank.Continuous[from.Payload]));
                    break;
            }

            return children;
        }

        /// <summary>The event keeps a copy of its modulators, because a live edit brings its own small bank.</summary>
        private void Modulators(in KlangSlice rows, KlangEventData data)
        {
            var uses = new List<KlangModulatorUse>();
            var modulators = new List<KlangCompiledModulator>();
            for (int row = rows.First; row < rows.End; row++)
            {
                KlangCompiledRoute from = _bank.Routes[row];
                int node = -1;
                if (from.Node >= 0 && !_read.TryGetValue(from.Node, out node)) continue;
                KlangCompiledModulator modulator = _bank.Modulators[from.Modulator];
                int index = modulators.FindIndex(other => other.Id == modulator.Id);
                if (index < 0)
                {
                    index = modulators.Count;
                    modulators.Add(modulator);
                }

                uses.Add(new KlangModulatorUse { Modulator = index, Node = node, Target = from.Target, Amount = from.Amount });
            }

            data.ModulatorUses = uses.ToArray();
            data.Modulators = modulators.ToArray();
        }

        /// <summary>-1 for the built-in body of the material. Equal bodies share one patch.</summary>
        internal int AddPatch(KlangCompiledBank bank, int builtIn, in KlangSlice slice, KlangMaterialKind material)
        {
            if (builtIn != 0) return -1;
            KlangModalSynthNode.Mode[] modes = bank.Modes.Slice(slice.First, slice.Count).ToArray();
            int free = -1;
            for (int i = 0; i < Patches.Count; i++)
            {
                if (!(Patches[i] is { } other)) free = i;
                else if (PatchMaterials[i] == material && AreEqual(other, modes)) return i;
            }

            if (free < 0)
            {
                free = Patches.Count;
                Patches.Add(null);
                PatchMaterials.Add(material);
            }

            Patches[free] = modes;
            PatchMaterials[free] = material;
            return free;
        }

        private static bool AreEqual(KlangModalSynthNode.Mode[] a, KlangModalSynthNode.Mode[] b)
        {
            if (a.Length != b.Length) return false;
            for (int i = 0; i < a.Length; i++)
            {
                if (a[i].frequencyHz != b[i].frequencyHz || a[i].relativeGain != b[i].relativeGain || a[i].t60Seconds != b[i].t60Seconds) return false;
            }

            return true;
        }

        private KlangCurveData[] Curves(in KlangSlice rows)
        {
            var curves = new List<KlangCurveData>();
            for (int row = rows.First; row < rows.End; row++)
            {
                KlangCompiledRtpc from = _bank.Rtpcs[row];
                int node = -1, parameter = Use(from.Parameter);
                if (parameter < 0 || (from.Node >= 0 && !_read.TryGetValue(from.Node, out node))) continue;
                curves.Add(new KlangCurveData
                {
                    Parameter = parameter, Target = from.Target, Node = node, MinX = from.Min, MaxX = from.Max, ScaleX = (KlangCurveData.Points - 1) / Math.Max(from.Max - from.Min, 1e-6f),
                    SmoothingMs = from.SmoothingSeconds * 1000f, Table = _bank.CurvePoints(from).ToArray(),
                });
            }

            return curves.ToArray();
        }
    }
}
