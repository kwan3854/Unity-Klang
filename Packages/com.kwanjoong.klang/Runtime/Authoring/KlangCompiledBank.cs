#nullable enable
using System;
using UnityEngine;
using Mode = Klang.Authoring.KlangModalSynthNode.Mode;

namespace Klang.Authoring
{
    /// <summary>
    /// A bank as flat tables: what the engine reads while it plays. Made by <see cref="KlangBankCompiler"/> or read from a
    /// baked file. Immutable, and every member is free of allocations, exceptions and calls into Unity.
    /// </summary>
    public sealed partial class KlangCompiledBank
    {
        internal KlangCompiledEvent[] _events = Array.Empty<KlangCompiledEvent>();
        internal KlangCompiledNode[] _nodes = Array.Empty<KlangCompiledNode>();
        internal KlangCompiledSample[] _samples = Array.Empty<KlangCompiledSample>();
        internal KlangCompiledRandom[] _randoms = Array.Empty<KlangCompiledRandom>();
        internal KlangCompiledSequence[] _sequences = Array.Empty<KlangCompiledSequence>();
        internal KlangCompiledSwitch[] _switches = Array.Empty<KlangCompiledSwitch>();
        internal KlangCompiledBlend[] _blends = Array.Empty<KlangCompiledBlend>();
        internal KlangCompiledTimeline[] _timelines = Array.Empty<KlangCompiledTimeline>();
        internal KlangCompiledTimelineClip[] _timelineClips = Array.Empty<KlangCompiledTimelineClip>();
        internal KlangCompiledModal[] _modals = Array.Empty<KlangCompiledModal>();
        internal KlangCompiledContinuous[] _continuous = Array.Empty<KlangCompiledContinuous>();
        internal KlangCompiledRtpc[] _rtpcs = Array.Empty<KlangCompiledRtpc>();
        internal KlangCompiledAttenuation[] _attenuations = Array.Empty<KlangCompiledAttenuation>();
        internal KlangMatrixEntry[] _matrix = Array.Empty<KlangMatrixEntry>();
        internal KlangCompiledBus[] _buses = Array.Empty<KlangCompiledBus>();
        internal KlangCompiledDsp[] _rack = Array.Empty<KlangCompiledDsp>();
        internal KlangCompiledSnapshot[] _snapshots = Array.Empty<KlangCompiledSnapshot>();
        internal KlangCompiledBusOverride[] _overrides = Array.Empty<KlangCompiledBusOverride>();
        internal KlangCompiledTrack[] _tracks = Array.Empty<KlangCompiledTrack>();
        internal KlangCompiledStem[] _stems = Array.Empty<KlangCompiledStem>();
        internal KlangCompiledSegment[] _segments = Array.Empty<KlangCompiledSegment>();
        internal KlangCompiledTransition[] _transitions = Array.Empty<KlangCompiledTransition>();
        internal KlangCompiledStinger[] _stingers = Array.Empty<KlangCompiledStinger>();
        internal KlangCompiledSurface[] _surfaces = Array.Empty<KlangCompiledSurface>();
        internal KlangCompiledShuffle[] _shuffles = Array.Empty<KlangCompiledShuffle>();
        internal KlangCompiledRoute[] _routes = Array.Empty<KlangCompiledRoute>();
        internal KlangCompiledModulator[] _modulators = Array.Empty<KlangCompiledModulator>();
        internal KlangCompiledParameter[] _parameters = Array.Empty<KlangCompiledParameter>();
        internal KlangCompiledHdr[] _hdr = Array.Empty<KlangCompiledHdr>();
        internal KlangCompiledPolyphonyGroup[] _polyphonyGroups = Array.Empty<KlangCompiledPolyphonyGroup>();
        internal KlangCompiledMedia[] _media = Array.Empty<KlangCompiledMedia>();
        internal int[] _links = Array.Empty<int>();
        internal int[] _ints = Array.Empty<int>();
        internal float[] _values = Array.Empty<float>();
        internal KlangId[] _ids = Array.Empty<KlangId>();
        internal Mode[] _modes = Array.Empty<Mode>();
        internal float[] _curvePoints = Array.Empty<float>();
        internal float[] _rolloffPoints = Array.Empty<float>();
        internal KlangBankInfo[] _info = new KlangBankInfo[1];
        internal AudioClip?[] _clips = Array.Empty<AudioClip?>();

        public KlangId Id => _info[0].Id;
        /// <summary>Bus and instance limit of all material contacts.</summary>
        public KlangBusKind FoleyBus => (KlangBusKind)_info[0].FoleyBus;
        public int FoleyMaxInstances => _info[0].FoleyMaxInstances;

        /// <summary>Sorted by id. Snapshots and tracks are sorted the same way.</summary>
        public ReadOnlySpan<KlangCompiledEvent> Events => _events;
        public ReadOnlySpan<KlangCompiledNode> Nodes => _nodes;
        public ReadOnlySpan<KlangCompiledSample> Samples => _samples;
        public ReadOnlySpan<KlangCompiledRandom> Randoms => _randoms;
        public ReadOnlySpan<KlangCompiledSequence> Sequences => _sequences;
        public ReadOnlySpan<KlangCompiledSwitch> Switches => _switches;
        public ReadOnlySpan<KlangCompiledBlend> Blends => _blends;
        public ReadOnlySpan<KlangCompiledTimeline> Timelines => _timelines;
        public ReadOnlySpan<KlangCompiledTimelineClip> TimelineClips => _timelineClips;
        public ReadOnlySpan<KlangCompiledModal> Modals => _modals;
        public ReadOnlySpan<KlangCompiledContinuous> Continuous => _continuous;
        public ReadOnlySpan<KlangCompiledRtpc> Rtpcs => _rtpcs;
        public ReadOnlySpan<KlangCompiledAttenuation> Attenuations => _attenuations;
        /// <summary>Parents before children; always contains the 8 built-in buses.</summary>
        public ReadOnlySpan<KlangCompiledBus> Buses => _buses;
        public ReadOnlySpan<KlangCompiledDsp> Rack => _rack;
        public ReadOnlySpan<KlangCompiledSnapshot> Snapshots => _snapshots;
        public ReadOnlySpan<KlangCompiledBusOverride> Overrides => _overrides;
        public ReadOnlySpan<KlangCompiledTrack> Tracks => _tracks;
        public ReadOnlySpan<KlangCompiledStem> Stems => _stems;
        public ReadOnlySpan<KlangCompiledSegment> Segments => _segments;
        public ReadOnlySpan<KlangCompiledTransition> Transitions => _transitions;
        public ReadOnlySpan<KlangCompiledStinger> Stingers => _stingers;
        public ReadOnlySpan<KlangCompiledSurface> Surfaces => _surfaces;
        public ReadOnlySpan<KlangCompiledShuffle> Shuffles => _shuffles;
        public ReadOnlySpan<KlangCompiledRoute> Routes => _routes;
        public ReadOnlySpan<KlangCompiledModulator> Modulators => _modulators;
        public ReadOnlySpan<KlangCompiledParameter> Parameters => _parameters;
        public ReadOnlySpan<KlangCompiledHdr> Hdr => _hdr;
        public ReadOnlySpan<KlangCompiledPolyphonyGroup> PolyphonyGroups => _polyphonyGroups;
        /// <summary>One row per clip in <see cref="Clips"/>, or empty when every clip stays a Unity asset.</summary>
        public ReadOnlySpan<KlangCompiledMedia> Media => _media;
        public ReadOnlySpan<int> Links => _links;
        public ReadOnlySpan<int> Ints => _ints;
        public ReadOnlySpan<float> Values => _values;
        public ReadOnlySpan<KlangId> Ids => _ids;
        public ReadOnlySpan<Mode> Modes => _modes;
        /// <summary>Every clip the bank uses. A null entry is a clip that is missing in this build.</summary>
        public ReadOnlySpan<AudioClip?> Clips => _clips;

        /// <summary>The 1,536 material contacts.</summary>
        public KlangMatrixTable Materials => _materials!;
        private KlangMatrixTable? _materials;

        public AudioClip? Clip(int row) => (uint)row < (uint)_clips.Length ? _clips[row] : null;

        /// <summary>Binary search over the ids, or -1.</summary>
        public int FindEvent(KlangId id)
        {
            int low = 0, high = _events.Length - 1;
            while (low <= high)
            {
                int middle = (low + high) >> 1;
                ulong value = _events[middle].Id.Value;
                if (value == id.Value) return middle;
                if (value < id.Value) low = middle + 1; else high = middle - 1;
            }

            return -1;
        }

        public int FindSnapshot(KlangId id)
        {
            for (int i = 0; i < _snapshots.Length; i++) if (_snapshots[i].Id == id) return i;
            return -1;
        }

        public int FindTrack(KlangId id)
        {
            for (int i = 0; i < _tracks.Length; i++) if (_tracks[i].Id == id) return i;
            return -1;
        }

        /// <summary>The number of a segment inside its track, by the hash of its name, or -1.</summary>
        public int FindSegment(in KlangCompiledTrack track, KlangId name)
        {
            for (int i = 0; i < track.Segments.Count; i++) if (_segments[track.Segments.First + i].Id == name) return i;
            return -1;
        }

        /// <summary>
        /// The rule for going from one segment to another; <paramref name="from"/> is -1 when nothing plays. A rule that names
        /// both segments beats one that names only the target, then only the source, then neither.
        /// </summary>
        public bool TryGetTransition(in KlangCompiledTrack track, int from, int to, out KlangCompiledTransition transition)
        {
            transition = default;
            int count = track.Segments.Count;
            if ((uint)to >= (uint)count || from >= count) return false;
            int row = _ints[track.TransitionTable + (from < 0 ? count : from) * count + to];
            if (row < 0) return false;
            transition = _transitions[row];
            return true;
        }

        /// <summary>The 64 points of a parameter curve, evenly spaced from its Min to its Max.</summary>
        public ReadOnlySpan<float> CurvePoints(in KlangCompiledRtpc rtpc) => new ReadOnlySpan<float>(_curvePoints, rtpc.Table * KlangCurveTable.RtpcPoints, KlangCurveTable.RtpcPoints);

        /// <summary>The value of a parameter curve, by linear interpolation in its 64 points.</summary>
        public float Evaluate(in KlangCompiledRtpc rtpc, float value) => KlangCurveTable.Sample(CurvePoints(rtpc), rtpc.Min, rtpc.Max, value);

        /// <summary>The 32 gains for <c>klang_engine_set_rolloff_curve</c>. Empty when the model has no curve.</summary>
        public ReadOnlySpan<float> RolloffCurve(in KlangCompiledAttenuation attenuation)
            => attenuation.Curve < 0 ? default : new ReadOnlySpan<float>(_rolloffPoints, attenuation.Curve * KlangCurveTable.RolloffPoints, KlangCurveTable.RolloffPoints);

        /// <summary>Distance gain with the formulas of SPEC_02. The native engine computes its own; this is for culling and graphs.</summary>
        public float DistanceGain(in KlangCompiledAttenuation attenuation, float distance)
        {
            float near = attenuation.MinDistance, range = attenuation.MaxDistance - near;
            float d = KlangUnits.Clamp(distance, near, attenuation.MaxDistance, near), u = (d - near) / range;
            switch (attenuation.Model)
            {
                case KlangAttenuationSO.Model.InverseSquare: return near / d * Mathf.Clamp01((1f - u) * 20f);
                case KlangAttenuationSO.Model.Log: return Mathf.Clamp01(1f - Mathf.Log(d / near) / Mathf.Log(attenuation.MaxDistance / near));
                case KlangAttenuationSO.Model.Curve: return KlangCurveTable.Sample(RolloffCurve(attenuation), 0f, 1f, u);
                default: return 1f - u;
            }
        }

        /// <summary>Call once after all tables are set.</summary>
        internal KlangCompiledBank Seal()
        {
            _materials = new KlangMatrixTable(_matrix, _links, _modes, _clips);
            return this;
        }
    }

    [System.Runtime.InteropServices.StructLayout(System.Runtime.InteropServices.LayoutKind.Sequential)]
    internal struct KlangBankInfo
    {
        public KlangId Id;
        public int FoleyBus, FoleyMaxInstances;
        /// <summary>A <see cref="KlangEventSO.Steal"/>.</summary>
        public int FoleySteal;
        public float FoleyCooldownSeconds, FoleyCullDb, FoleyMaxDistance, FoleyHdrLevelDb;
        public int Reserved;
    }
}
