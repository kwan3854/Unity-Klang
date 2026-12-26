#nullable enable
using System;
using System.Collections.Generic;
using Klang.Authoring;
using Klang.Native;

namespace Klang
{
    /// <summary>One modulation route of an event: what moves what, for which voices.</summary>
    internal struct KlangRouteData
    {
        /// <summary>The node whose voices it moves, and which branch below it. -1 is all of them.</summary>
        internal int Node, Child;
        /// <summary>KLANG_MOD_SOURCE_*, and the index of the parameter or modulator in the event.</summary>
        internal uint Kind;
        internal int Source;
        internal uint Target; // KLANG_MOD_*
        /// <summary>64 points between Min and Max. Null reads the source itself.</summary>
        internal float[]? Points;
        internal float Min, Max, Scale, Offset;
        internal uint Layers;

        internal readonly bool SameShape(in KlangRouteData other)
            => Node == other.Node && Child == other.Child && Kind == other.Kind && Source == other.Source && Target == other.Target && Layers == other.Layers;
    }

    /// <summary>
    /// Writes the blends, parameter curves and modulators of an event as routes of the native engine, which then follows them
    /// on the clock of the audio instead of once per frame. Runs while loading, so it may allocate.
    /// A route holds for layers, up to 32. All voices to which the same routes apply form a layer.
    /// </summary>
    internal static class KlangEventRoutes
    {
        /// <summary>A high-pass that a route moves starts from here, because octaves need something to start from.</summary>
        internal const float HighPassBaseHz = 20f;
        private const int MaxSets = 256;
        private static readonly float[] Line = Sample(static t => t);

        // ---- What the event can play --------------------------------------------------------------------------------

        /// <summary>Collects the leaves with the loudest way to each, and whether the event can go on for ever.</summary>
        internal static void Survey(KlangEventData data)
        {
            if (data.Root < 0) return;
            var loudest = new float[data.Nodes.Length];
            Array.Fill(loudest, float.NegativeInfinity);
            loudest[data.Root] = data.Nodes[data.Root].GainDb;
            var leaves = new List<KlangLeafData>();
            // Children come before their parents in the list, so from the back every way is complete when its node is read.
            for (int i = data.Root; i >= 0; i--)
            {
                if (float.IsNegativeInfinity(loudest[i])) continue;
                ref KlangNodeData n = ref data.Nodes[i];
                for (int c = 0; c < n.ChildCount; c++)
                {
                    int child = data.Children[n.FirstChild + c].Node;
                    loudest[child] = Math.Max(loudest[child], loudest[i] + data.Nodes[child].GainDb);
                }

                data.HasSteps |= n.Kind == KlangNodeKind.Timeline || (n.Kind == KlangNodeKind.Sequence && n.Continuous);
                data.Endless |= n.Kind == KlangNodeKind.Continuous || (n.Kind == KlangNodeKind.Sample && n.Loop) || (n.Kind == KlangNodeKind.Timeline && n.LoopEnd > n.LoopStart);
                if (n.Kind == KlangNodeKind.Sample || n.Kind == KlangNodeKind.Modal || n.Kind == KlangNodeKind.Continuous) leaves.Add(new KlangLeafData { Node = i, GainDb = loudest[i] });
            }

            KlangAssetSO.Sort(leaves, static (a, b) => b.GainDb.CompareTo(a.GainDb));
            data.Leaves = leaves.ToArray();
        }

        // ---- Routes -------------------------------------------------------------------------------------------------

        /// <summary>
        /// Fills in the routes, the layers and who evaluates which curve and blend. When the native engine has no room for all
        /// of an event, its curves and blends stay on this side, which plays them as v0.1 did, and only modulators go down.
        /// </summary>
        /// <returns>False when not even those fit.</returns>
        internal static bool Build(KlangEventData data, KlangParameterTable parameters) => TryBuild(data, parameters, true) || TryBuild(data, parameters, false);

        private static bool TryBuild(KlangEventData data, KlangParameterTable parameters, bool everything)
        {
            var routes = new List<KlangRouteData>();
            for (int i = 0; i < data.Nodes.Length; i++)
            {
                ref KlangNodeData n = ref data.Nodes[i];
                n.InEngine = everything && n.Kind == KlangNodeKind.Blend && n.ChildCount > 1 && Knows(data, n.Parameter);
                if (n.InEngine) Blend(data, i, routes);
            }

            for (int i = 0; i < data.Curves.Length; i++)
            {
                ref KlangCurveData curve = ref data.Curves[i];
                // Without a definition a parameter has no speed of its own, so the smoothing time of the curve decides, as in v0.1.
                curve.InEngine = everything && Knows(data, curve.Parameter) && parameters.Rules[data.Parameters[curve.Parameter]].IsDefined && CanMove(data, curve);
                if (curve.InEngine) routes.Add(Curve(curve));
            }

            foreach (KlangModulatorUse use in data.ModulatorUses) routes.Add(Modulator(use, data.Modulators[use.Modulator].Kind));
            data.Routes = routes.ToArray();
            data.LayerMasks = new[] { 0u };
            data.NativeParameters = 0u;
            data.HighPassInEngine = false;
            if (routes.Count == 0) return true;
            if (routes.Count > KlangAbi.KLANG_MAX_ROUTES || !Layers(data))
            {
                data.Routes = Array.Empty<KlangRouteData>();
                return false;
            }

            foreach (KlangRouteData route in data.Routes)
            {
                if (route.Kind == KlangAbi.KLANG_MOD_SOURCE_RTPC) data.NativeParameters |= 1u << route.Source;
                data.HighPassInEngine |= route.Target == KlangAbi.KLANG_MOD_HIGHPASS_OCTAVES;
            }

            return true;
        }

        private static bool Knows(KlangEventData data, int parameter) => parameter >= 0 && data.Parameters[parameter] < KlangAbi.KLANG_MAX_RTPCS;

        private static bool CanMove(KlangEventData data, in KlangCurveData curve)
        {
            if (curve.Target >= KlangRtpcCurve.Target.SynthBrightness) return false; // read when the synth is struck
            if (curve.Target != KlangRtpcCurve.Target.LowPassHz && curve.Target != KlangRtpcCurve.Target.HighPassHz) return true;
            // Of several filter curves the strictest wins, while routes add up. So several stay on this side.
            int same = 0;
            foreach (KlangCurveData other in data.Curves) if (other.Target == curve.Target) same++;
            return same == 1;
        }

        private static uint TargetOf(KlangRtpcCurve.Target target) => target switch
        {
            KlangRtpcCurve.Target.GainDb => KlangAbi.KLANG_MOD_GAIN_DB,
            KlangRtpcCurve.Target.PitchSemitones => KlangAbi.KLANG_MOD_PITCH_SEMITONES,
            KlangRtpcCurve.Target.LowPassHz => KlangAbi.KLANG_MOD_LOWPASS_OCTAVES,
            KlangRtpcCurve.Target.HighPassHz => KlangAbi.KLANG_MOD_HIGHPASS_OCTAVES,
            KlangRtpcCurve.Target.ReverbSendDb => KlangAbi.KLANG_MOD_REVERB_SEND_DB,
            _ => KlangAbi.KLANG_MOD_WEIGHT,
        };

        private static KlangRouteData Curve(in KlangCurveData curve)
        {
            var points = new float[curve.Table.Length];
            for (int i = 0; i < points.Length; i++)
            {
                float value = curve.Table[i];
                points[i] = curve.Target switch
                {
                    KlangRtpcCurve.Target.GainDb => value <= KlangMath.SilenceDb ? -144f : value, // the end of a fader is silence
                    KlangRtpcCurve.Target.LowPassHz => Octaves(value, KlangUnits.OpenLowPassHz),
                    KlangRtpcCurve.Target.HighPassHz => Octaves(value, HighPassBaseHz),
                    KlangRtpcCurve.Target.NodeWeight => Math.Min(Math.Max(value, 0f), 1f),
                    _ => value,
                };
            }

            return new KlangRouteData
            {
                Node = curve.Node, Child = -1, Kind = KlangAbi.KLANG_MOD_SOURCE_RTPC, Source = curve.Parameter, Target = TargetOf(curve.Target),
                // A curve with a single key has no width; the engine needs some.
                Points = points, Min = curve.MinX, Max = curve.MaxX > curve.MinX ? curve.MaxX : curve.MinX + 1f, Scale = 1f,
            };
        }

        /// <summary>10 Hz and below is no high-pass, 20 kHz and above no low-pass.</summary>
        private static float Octaves(float hertz, float from) => MathF.Log(Math.Min(Math.Max(hertz, 10f), KlangUnits.OpenLowPassHz) / from, 2f);

        private static KlangRouteData Modulator(in KlangModulatorUse use, KlangModulatorSO.Kind kind)
        {
            var route = new KlangRouteData
            {
                Node = use.Node, Child = -1, Kind = KlangAbi.KLANG_MOD_SOURCE_MODULATOR, Source = use.Modulator, Target = TargetOf(use.Target), Max = 1f, Scale = use.Amount,
            };
            if (use.Target == KlangRtpcCurve.Target.NodeWeight)
            {
                // At depth 1 the weight moves between 1 - amount and 1. An envelope gives 0 to 1, everything else -1 to 1.
                route.Scale = kind == KlangModulatorSO.Kind.Envelope ? use.Amount : use.Amount * 0.5f;
                route.Offset = 1f - route.Scale;
            }

            return route;
        }

        // ---- Blends -------------------------------------------------------------------------------------------------

        /// <summary>
        /// SPEC_04 section 5.4: each child has its own curve from its neighbour below to its neighbour above. 64 points
        /// describe an equal-power bell to 0.001 dB, but miss the tip of a triangle, so a linear blend uses its two sides.
        /// </summary>
        private static void Blend(KlangEventData data, int node, List<KlangRouteData> routes)
        {
            KlangNodeData n = data.Nodes[node];
            for (int child = 0; child < n.ChildCount; child++)
            {
                float here = Position(child), below = child > 0 ? Position(child - 1) : here, above = child < n.ChildCount - 1 ? Position(child + 1) : here;
                var route = new KlangRouteData
                {
                    Node = node, Child = child, Kind = KlangAbi.KLANG_MOD_SOURCE_RTPC, Source = n.Parameter, Target = KlangAbi.KLANG_MOD_WEIGHT, Points = Line, Min = below, Max = above, Scale = 1f,
                };
                if (!n.Linear)
                {
                    route.Points = Sample(t => EqualPower(below, here, above, below + (above - below) * t));
                    routes.Add(route);
                    continue;
                }

                if (child > 0)
                {
                    route.Max = here;
                    routes.Add(route);
                }

                if (child == n.ChildCount - 1) continue;
                (route.Min, route.Max, route.Scale, route.Offset) = (here, above, -1f, 1f);
                routes.Add(route);
            }

            float Position(int child) => data.Children[n.FirstChild + child].Position;
        }

        private static float EqualPower(float below, float here, float above, float x)
        {
            if (x < here) return MathF.Sin(Math.Max(0f, (x - below) / (here - below)) * MathF.PI * 0.5f);
            return above > here ? MathF.Max(0f, MathF.Cos(Math.Min(1f, (x - here) / (above - here)) * MathF.PI * 0.5f)) : 1f;
        }

        private static float[] Sample(Func<float, float> shape)
        {
            var points = new float[KlangCurveTable.RtpcPoints];
            for (int i = 0; i < points.Length; i++) points[i] = shape(i / (float)(points.Length - 1));
            return points;
        }

        // ---- Layers -------------------------------------------------------------------------------------------------

        /// <summary>Finds every set of routes that a way from the root to a sound can collect, and makes each a layer.</summary>
        private static bool Layers(KlangEventData data)
        {
            if (data.Root < 0) return true;
            uint whole = 0u;
            for (int r = 0; r < data.Routes.Length; r++) if (data.Routes[r].Node < 0) whole |= 1u << r;
            var arriving = new List<uint>?[data.Nodes.Length];
            arriving[data.Root] = new List<uint> { whole };
            var layers = new List<uint>();
            // Children come before their parents, so from the back every way is known when its node is read.
            for (int i = data.Root; i >= 0; i--)
            {
                if (!(arriving[i] is { } sets)) continue;
                if (sets.Count > MaxSets) return false;
                ref KlangNodeData n = ref data.Nodes[i];
                uint own = RoutesAt(data, i, -1);
                if (n.ChildCount == 0) { foreach (uint set in sets) Add(layers, set | own); continue; }
                for (int c = 0; c < n.ChildCount; c++)
                {
                    List<uint> next = arriving[data.Children[n.FirstChild + c].Node] ??= new List<uint>();
                    uint branch = own | RoutesAt(data, i, c);
                    foreach (uint set in sets) Add(next, set | branch);
                }
            }

            if (layers.Count > KlangAbi.KLANG_MAX_LAYERS) return false;
            if (layers.Count > 0) data.LayerMasks = layers.ToArray();
            for (int r = 0; r < data.Routes.Length; r++)
                for (int layer = 0; layer < layers.Count; layer++) if ((layers[layer] & (1u << r)) != 0) data.Routes[r].Layers |= 1u << layer;
            return true;
        }

        private static void Add(List<uint> sets, uint set) { if (!sets.Contains(set)) sets.Add(set); }

        private static uint RoutesAt(KlangEventData data, int node, int child)
        {
            uint mask = 0u;
            for (int r = 0; r < data.Routes.Length; r++) if (data.Routes[r].Node == node && data.Routes[r].Child == child) mask |= 1u << r;
            return mask;
        }

        /// <summary>The layer of a voice that was reached on this path. No allocation.</summary>
        internal static uint LayerOf(KlangEventData data, ref KlangVoicePath path)
        {
            if (data.Routes.Length == 0) return 0u;
            uint mask = 0u;
            for (int r = 0; r < data.Routes.Length; r++)
            {
                ref KlangRouteData route = ref data.Routes[r];
                int at = route.Node < 0 ? 0 : path.Find(route.Node);
                if (at >= 0 && (route.Child < 0 || PathChild(ref path, at) == route.Child)) mask |= 1u << r;
            }

            int layer = Array.IndexOf(data.LayerMasks, mask);
            return layer < 0 ? 0u : (uint)layer;
        }

        private static unsafe int PathChild(ref KlangVoicePath path, int at) => path.Child[at];
    }
}
