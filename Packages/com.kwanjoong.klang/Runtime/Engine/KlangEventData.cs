#nullable enable
using System;
using Klang.Authoring;
using Klang.Native;

namespace Klang
{
    internal enum KlangNodeKind : byte { Sample, Random, Sequence, Switch, Blend, Timeline, Modal, Continuous }

    /// <summary>A child of a container. Which fields count depends on the parent.</summary>
    internal struct KlangChildData
    {
        internal int Node;
        internal float Weight;       // Random
        internal ulong SwitchValue;  // Switch
        internal float Position;     // Blend
        internal float Start, Duration, FadeIn, FadeOut; // Timeline, seconds
    }

    internal struct KlangNodeData
    {
        internal KlangNodeKind Kind;
        internal int AuthoredId;
        internal float GainDb;
        internal int FirstChild, ChildCount;

        // Sample
        internal int Clip;
        internal bool Loop;
        internal float StartOffset, FadeIn, FadeOut;

        // Random: the last picks live in History. Sequence: the next child is in Cursor.
        internal int FirstHistory, AvoidRepeats, Cursor;
        internal bool Continuous, RestartOnStop;

        internal int Group;          // Switch: index into KlangEventData.Groups
        internal float Crossfade;    // Switch, seconds
        internal int Parameter;      // Blend: index into KlangEventData.Parameters
        internal float LoopStart, LoopEnd; // Timeline, seconds

        internal int Synth;          // Modal or Continuous: index into the template arrays
    }

    internal struct KlangCurveData
    {
        internal const int Points = KlangCurveTable.RtpcPoints;
        internal int Parameter; // index into KlangEventData.Parameters
        internal KlangRtpcCurve.Target Target;
        internal int Node;      // -1 is the whole event
        internal float MinX, ScaleX, SmoothingMs;
        internal float[] Table;

        internal readonly float Evaluate(float x)
        {
            float position = Math.Min(Math.Max((x - MinX) * ScaleX, 0f), Points - 1);
            int index = Math.Min((int)position, Points - 2);
            return Table[index] + (Table[index + 1] - Table[index]) * (position - index);
        }
    }

    internal struct KlangModalData { internal ulong Patch; internal int CustomPatch; internal NativeModalTrigger Trigger; }

    /// <summary>One event of a compiled bank, ready to play, plus the little state an event carries between plays.</summary>
    internal sealed class KlangEventData
    {
        internal const int MaxParameters = 16, MaxGroups = 4;

        internal KlangId Id;
        internal KlangBusKind Bus;
        internal KlangSpatialMode Spatial;
        internal NativeSpatialParams SpatialTemplate;
        /// <summary>Null for the falloff of the library.</summary>
        internal KlangCompiledAttenuation? Attenuation;
        /// <summary>The points of its own distance curve, or empty.</summary>
        internal float[] Rolloff = Array.Empty<float>();
        internal float ReverbSendDb, GainMinDb, GainMaxDb, PitchMin, PitchMax, Cooldown;
        internal int MaxInstances, Priority;
        /// <summary>-1 for an event that cannot play: it has a structural error, or no nodes.</summary>
        internal int Root = -1;
        internal KlangEventSO.Steal Steal;
        internal bool Virtualize;

        internal KlangNodeData[] Nodes = Array.Empty<KlangNodeData>();
        internal KlangChildData[] Children = Array.Empty<KlangChildData>();
        internal KlangCurveData[] Curves = Array.Empty<KlangCurveData>();
        internal KlangModalData[] Modals = Array.Empty<KlangModalData>();
        internal NativeContinuousSynthParams[] Continuous = Array.Empty<NativeContinuousSynthParams>();
        internal int[] History = Array.Empty<int>();
        /// <summary>Indices into the engine's parameter table.</summary>
        internal int[] Parameters = Array.Empty<int>();
        internal ulong[] Groups = Array.Empty<ulong>();
        /// <summary>Local parameter indices of the built-in inputs of synth nodes, -1 when no node needs them.</summary>
        internal int Velocity = -1, Mass = -1, Wetness = -1, Tension = -1;

        internal int Active, FirstInstance = -1, LastInstance = -1; // oldest to newest
        internal double LastPlay = double.NegativeInfinity;

        internal bool SameShape(KlangEventData other)
        {
            if (Nodes.Length != other.Nodes.Length || Parameters.Length != other.Parameters.Length || Groups.Length != other.Groups.Length) return false;
            for (int i = 0; i < Nodes.Length; i++)
            {
                if (Nodes[i].Kind != other.Nodes[i].Kind || Nodes[i].AuthoredId != other.Nodes[i].AuthoredId || Nodes[i].ChildCount != other.Nodes[i].ChildCount) return false;
            }

            for (int i = 0; i < Parameters.Length; i++) if (Parameters[i] != other.Parameters[i]) return false;
            return true;
        }
    }

    /// <summary>Global parameter values. The set only grows while assets load, so playback never allocates.</summary>
    internal sealed class KlangParameterTable
    {
        private readonly System.Collections.Generic.Dictionary<ulong, int> _index = new System.Collections.Generic.Dictionary<ulong, int>(64);
        internal float[] Values = new float[64];
        internal bool[] IsSet = new bool[64];

        internal KlangParameterTable()
        {
            // The built-in ones always exist, so setting them early is not an error.
            Add(KlangRtpcId.Velocity);
            Add(KlangRtpcId.Mass);
            Add(KlangRtpcId.Wetness);
            Add(KlangRtpcId.Tension);
            Add(KlangRtpcId.RoomSize);
        }

        internal int Find(KlangRtpcId id) => _index.TryGetValue(id.Value, out int index) ? index : -1;

        internal int Add(KlangRtpcId id)
        {
            if (_index.TryGetValue(id.Value, out int index)) return index;
            index = _index.Count;
            if (index == Values.Length)
            {
                Array.Resize(ref Values, index * 2);
                Array.Resize(ref IsSet, index * 2);
            }

            _index.Add(id.Value, index);
            return index;
        }
    }
}
