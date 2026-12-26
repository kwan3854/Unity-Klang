#nullable enable
using System;
using Klang.Authoring;
using Klang.Native;

namespace Klang
{
    internal enum KlangNodeKind : byte { Sample, Random, Sequence, Switch, Blend, Timeline, Modal, Continuous, Shuffle }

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
        internal bool Linear;        // Blend: a straight crossfade
        internal bool InEngine;      // Blend: routes of the native engine do the crossfade
        internal int NoRepeat, Bag;  // Shuffle: index into KlangEventData.Bags

        internal int Synth;          // Modal or Continuous: index into the template arrays
    }

    internal struct KlangCurveData
    {
        internal const int Points = KlangCurveTable.RtpcPoints;
        internal int Parameter; // index into KlangEventData.Parameters
        internal KlangRtpcCurve.Target Target;
        internal int Node;      // -1 is the whole event
        internal float MinX, MaxX, ScaleX, SmoothingMs;
        internal float[] Table;
        internal bool InEngine; // a route of the native engine evaluates it

        internal readonly float Evaluate(float x)
        {
            float position = Math.Min(Math.Max((x - MinX) * ScaleX, 0f), Points - 1);
            int index = Math.Min((int)position, Points - 2);
            return Table[index] + (Table[index + 1] - Table[index]) * (position - index);
        }
    }

    internal struct KlangModalData { internal ulong Patch; internal int CustomPatch; internal NativeModalTrigger Trigger; }

    /// <summary>A clip or synth node and the most its way down from the root adds, for the level the engine predicts.</summary>
    internal struct KlangLeafData { internal int Node; internal float GainDb; }

    /// <summary>The bags of one shuffle node: one for everybody, or one per emitter.</summary>
    internal sealed class KlangShuffleData
    {
        internal KlangShuffleBag Shared;
        internal KlangEmitterTable<KlangShuffleBag>? PerEmitter;
        internal ulong Salt;
    }

    /// <summary>A modulator as an event uses it.</summary>
    internal struct KlangModulatorUse { internal int Modulator, Node; internal KlangRtpcCurve.Target Target; internal float Amount; }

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
        internal float CullDb = -144f, MaxDistance, HdrLevelDb;
        internal bool PerEmitter;
        internal int PolyphonyGroup;
        /// <summary>It may play for ever, so it is never culled. Or it has steps, so it can be alive without a voice.</summary>
        internal bool Endless, HasSteps;
        /// <summary>Loudest first.</summary>
        internal KlangLeafData[] Leaves = Array.Empty<KlangLeafData>();

        internal KlangNodeData[] Nodes = Array.Empty<KlangNodeData>();
        internal KlangChildData[] Children = Array.Empty<KlangChildData>();
        internal KlangCurveData[] Curves = Array.Empty<KlangCurveData>();
        internal KlangModalData[] Modals = Array.Empty<KlangModalData>();
        internal NativeContinuousSynthParams[] Continuous = Array.Empty<NativeContinuousSynthParams>();
        internal int[] History = Array.Empty<int>();
        internal KlangShuffleData[] Bags = Array.Empty<KlangShuffleData>();
        internal KlangModulatorUse[] ModulatorUses = Array.Empty<KlangModulatorUse>();
        /// <summary>The modulators named in <see cref="ModulatorUses"/>, as the bank defines them.</summary>
        internal KlangCompiledModulator[] Modulators = Array.Empty<KlangCompiledModulator>();
        /// <summary>Indices into the engine's parameter table.</summary>
        internal int[] Parameters = Array.Empty<int>();
        internal ulong[] Groups = Array.Empty<ulong>();
        /// <summary>Local parameter indices of the built-in inputs of synth nodes, -1 when no node needs them.</summary>
        internal int Velocity = -1, Mass = -1, Wetness = -1, Tension = -1;

        internal int Active, FirstInstance = -1, LastInstance = -1; // oldest to newest
        internal double LastPlay = double.NegativeInfinity;
        /// <summary>For an event that counts per emitter, where the native engine does not.</summary>
        internal KlangEmitterTable<double>? LastPlays;

        /// <summary>The number of the event in the native engine, or -1 when this side has to keep its limits.</summary>
        internal int Native = -1;
        /// <summary>What the native engine moves, and which of it applies to each layer. See KlangEventRoutes.</summary>
        internal KlangRouteData[] Routes = Array.Empty<KlangRouteData>();
        internal uint[] LayerMasks = { 0u };
        /// <summary>Bit n: the native engine needs the value of parameter n.</summary>
        internal uint NativeParameters;
        internal bool HighPassInEngine;

        internal bool SameShape(KlangEventData other)
        {
            if (Nodes.Length != other.Nodes.Length || Parameters.Length != other.Parameters.Length || Groups.Length != other.Groups.Length) return false;
            for (int i = 0; i < Nodes.Length; i++)
            {
                if (Nodes[i].Kind != other.Nodes[i].Kind || Nodes[i].AuthoredId != other.Nodes[i].AuthoredId || Nodes[i].ChildCount != other.Nodes[i].ChildCount) return false;
            }

            for (int i = 0; i < Parameters.Length; i++) if (Parameters[i] != other.Parameters[i]) return false;
            return SameRoutes(other.Routes, other.Modulators);
        }

        /// <summary>A playing sound follows new numbers in its routes, but not another set of them.</summary>
        internal bool SameRoutes(KlangRouteData[] other, KlangCompiledModulator[] modulators)
        {
            if (Routes.Length != other.Length) return false;
            for (int i = 0; i < Routes.Length; i++)
            {
                if (!Routes[i].SameShape(other[i])) return false;
                if (Routes[i].Kind == KlangAbi.KLANG_MOD_SOURCE_MODULATOR && Modulators[Routes[i].Source].Id != modulators[other[i].Source].Id) return false;
            }

            return true;
        }
    }

    /// <summary>
    /// Game parameters: values for sounds without their own, and definitions. The set only grows while assets load, so
    /// playback never allocates. The index of a parameter is its id in the native engine, as far as that has room.
    /// </summary>
    internal sealed class KlangParameterTable
    {
        private readonly System.Collections.Generic.Dictionary<ulong, int> _index = new System.Collections.Generic.Dictionary<ulong, int>(64);
        internal float[] Values = new float[64];
        internal bool[] IsSet = new bool[64];
        internal KlangParameterRule[] Rules = new KlangParameterRule[64];

        internal KlangParameterTable()
        {
            Array.Fill(Rules, KlangParameterRule.None);
            // The built-in ones always exist, so setting them early is not an error.
            Add(KlangRtpcId.Velocity);
            Add(KlangRtpcId.Mass);
            Add(KlangRtpcId.Wetness);
            Add(KlangRtpcId.Tension);
            Add(KlangRtpcId.RoomSize);
        }

        internal int Count => _index.Count;

        internal int Find(KlangRtpcId id) => _index.TryGetValue(id.Value, out int index) ? index : -1;

        internal int Add(KlangRtpcId id)
        {
            if (_index.TryGetValue(id.Value, out int index)) return index;
            index = _index.Count;
            if (index == Values.Length)
            {
                Array.Resize(ref Values, index * 2);
                Array.Resize(ref IsSet, index * 2);
                Array.Resize(ref Rules, index * 2);
                Array.Fill(Rules, KlangParameterRule.None, index, index);
            }

            _index.Add(id.Value, index);
            return index;
        }

        /// <summary>Replaces all definitions.</summary>
        internal void Define(ReadOnlySpan<KlangCompiledParameter> rows)
        {
            Array.Fill(Rules, KlangParameterRule.None);
            foreach (KlangCompiledParameter row in rows)
            {
                Rules[Add(row.Id)] = new KlangParameterRule
                {
                    IsDefined = true, IsShared = row.PerInstance == 0, Min = row.Min, Max = row.Max, Default = row.Default,
                    SeekUp = row.SeekUpPerSecond, SeekDown = row.SeekDownPerSecond,
                };
            }
        }

        /// <summary>What every sound without its own value hears.</summary>
        internal float Shared(int index) => Rules[index].Limit(IsSet[index] ? Values[index] : Rules[index].Default);
    }

    /// <summary>Range, default and speed of a game parameter. A parameter that nobody defined takes any value at once.</summary>
    internal struct KlangParameterRule
    {
        internal bool IsDefined, IsShared;
        internal float Min, Max, Default, SeekUp, SeekDown;

        internal static readonly KlangParameterRule None = new KlangParameterRule { Min = float.NegativeInfinity, Max = float.PositiveInfinity };
        internal readonly float Limit(float value) => Math.Min(Math.Max(value, Min), Max);
    }
}
