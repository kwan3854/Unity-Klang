#nullable enable
using System;
using System.Collections.Generic;
using Klang.Authoring;
using Klang.Native;

namespace Klang
{
    /// <summary>
    /// Curves, parameters and modulators in the tables of the native engine, and the definition of every event there. All of
    /// it is sent while assets load; per frame only changed parameter values go down.
    /// </summary>
    public sealed unsafe partial class KlangEngine
    {
        /// <summary>The key under which all material strikes share one native event. No event has this id.</summary>
        private const ulong FoleyKey = 0UL;
        private const float NoCullDb = -144f;
        /// <summary>A blend takes at least this long from one child to the next, as in v0.1.</summary>
        private const float BlendSeconds = 0.01f;
        private const float LongestCooldown = 60f, LongFadeMs = 3.6e6f; // what the native engine accepts

        private readonly Dictionary<ulong, int> _eventSlots = new Dictionary<ulong, int>();
        private readonly List<int[]> _curvesOf = new List<int[]>(); // per event slot, the curves of its routes; -1 for none
        private readonly KlangEventCurves _routeCurves = new KlangEventCurves();
        private readonly List<KlangCompiledModulator> _modulators = new List<KlangCompiledModulator>(); // the index is the native id
        private readonly NativeRtpcDesc[] _rtpcs = new NativeRtpcDesc[KlangAbi.KLANG_MAX_RTPCS]; // as sent; size 0 is not sent yet
        private readonly float[] _blendSpeeds = new float[KlangAbi.KLANG_MAX_RTPCS];
        private KlangCompiledBank? _definedBy;
        private KlangCompiledParameter[] _definitions = Array.Empty<KlangCompiledParameter>();
        private ulong[] _closing = Array.Empty<ulong>(); // instances whose end a full queue refused
        private int _closingCount;
        private ulong _shuffleSeed;
        private bool _sharedDirty;

        partial void StartModulation()
        {
            _eventSlots.Clear();
            _curvesOf.Clear();
            _routeCurves.Clear();
            _modulators.Clear();
            Array.Clear(_rtpcs, 0, _rtpcs.Length);
            Array.Clear(_blendSpeeds, 0, _blendSpeeds.Length);
            if (_closing.Length != _instances.Length) _closing = new ulong[_instances.Length];
            _closingCount = 0;
            _foleyRules = null;
            _foleySlot = EventSlot(FoleyKey); // always the first
            _shuffleSeed = _rng;
        }

        partial void UploadModulation()
        {
            // A parameter list that was edited since stays until another bank is loaded.
            if (_definedBy != _tables)
            {
                _definedBy = _tables;
                _definitions = _tables.Parameters.ToArray();
            }

            _parameters.Define(_definitions);
            _sharedDirty = true;
        }

        partial void UpdateModulation()
        {
            if (_sharedDirty) SendSharedParameters();
            for (int i = _closingCount - 1; i >= 0; i--)
            {
                if (_api.InstanceStop(_engine, _closing[i], LongFadeMs) == KlangAbi.KLANG_STATUS_COMMAND_RING_FULL) break;
                _closingCount = i;
            }
        }

        // ---- Events -------------------------------------------------------------------------------------------------

        partial void DefineEvent(KlangEventData data)
        {
            data.Native = -1;
            if (_events.TryGetValue(data.Id.Value, out KlangEventData? old) && old != data) KeepHistory(old, data);
            if (!Has(KlangAbi.KLANG_CAP_EVENT_INSTANCES) || data.Root < 0) return;
            int slot = EventSlot(data.Id.Value);
            if (slot < 0) return;
            if (Has(KlangAbi.KLANG_CAP_MODULATION) && !KlangEventRoutes.Build(data, _parameters))
                KlangLog.Content("event " + data.Id + " has modulators on too many different branches; it plays without them.");

            int[] curves = data.Routes.Length > 0 ? new int[data.Routes.Length] : Array.Empty<int>();
            bool complete = true;
            for (int r = 0; r < curves.Length; r++)
            {
                ref KlangRouteData route = ref data.Routes[r];
                complete &= route.Kind == KlangAbi.KLANG_MOD_SOURCE_RTPC ? DefineParameter(data, route) : ModulatorSlot(data.Modulators[route.Source]) >= 0;
                curves[r] = route.Points != null ? DefineCurve(route.Points) : -1;
                complete &= route.Points == null || curves[r] >= 0;
            }

            if (complete && Send(data, slot, KlangPlayFlags.None, curves)) data.Native = slot;
            else
            {
                KlangLog.Content("event " + data.Id + " does not fit into the native engine; it keeps its limits, but its modulators do not move it.");
                KeepOnThisSide(data);
            }

            // The new routes hold their curves by now, so what both versions use stays where it is.
            foreach (int curve in _curvesOf[slot]) if (curve >= 0) _routeCurves.Release(curve);
            _curvesOf[slot] = curves;
        }

        /// <summary>An edited event goes on with its shuffles and cooldowns where the old version was.</summary>
        private static void KeepHistory(KlangEventData old, KlangEventData data)
        {
            if (data.PerEmitter && old.LastPlays != null) data.LastPlays = old.LastPlays;
            for (int i = 0; i < data.Bags.Length; i++)
                foreach (KlangShuffleData bag in old.Bags) if (bag.Salt == data.Bags[i].Salt && (bag.PerEmitter == null) == (data.Bags[i].PerEmitter == null)) data.Bags[i] = bag;
        }

        /// <summary>-1 when the native engine has no more room.</summary>
        private int EventSlot(ulong id)
        {
            if (_eventSlots.TryGetValue(id, out int slot)) return slot;
            slot = _eventSlots.Count;
            if (slot == KlangAbi.KLANG_MAX_EVENTS) return -1;
            _eventSlots.Add(id, slot);
            _curvesOf.Add(Array.Empty<int>());
            return slot;
        }

        /// <summary>Without its routes an event plays as v0.1 did, on this side.</summary>
        private static void KeepOnThisSide(KlangEventData data)
        {
            for (int i = 0; i < data.Nodes.Length; i++) data.Nodes[i].InEngine = false;
            for (int i = 0; i < data.Curves.Length; i++) data.Curves[i].InEngine = false;
            data.Routes = Array.Empty<KlangRouteData>();
            data.LayerMasks = new[] { 0u };
            data.NativeParameters = 0u;
            data.HighPassInEngine = false;
        }

        /// <summary>Sends rules and routes. Does not allocate, because a play request may lift some rules for a moment.</summary>
        private bool Send(KlangEventData data, int slot, KlangPlayFlags lift, int[] curves)
        {
            NativeEventRules rules = Rules(data.Priority, data.MaxInstances, data.Steal, data.Cooldown, data.CullDb, data.MaxDistance, data.HdrLevelDb);
            rules.scope = data.PerEmitter ? KlangAbi.KLANG_SCOPE_EMITTER : KlangAbi.KLANG_SCOPE_GLOBAL;
            rules.group = (uint)data.PolyphonyGroup;
            if (data.HasSteps) rules.flags |= KlangAbi.KLANG_RULE_FLAG_KEEP_OPEN;
            if (lift != KlangPlayFlags.None) rules.cooldown_ms = 0f;
            if ((lift & KlangPlayFlags.Preview) != 0)
            {
                rules.audibility_cull_db = NoCullDb;
                rules.max_distance_m = 0f;
            }

            NativeModRoute* routes = stackalloc NativeModRoute[(int)KlangAbi.KLANG_MAX_ROUTES];
            for (int r = 0; r < data.Routes.Length; r++)
            {
                ref KlangRouteData route = ref data.Routes[r];
                int source = route.Kind == KlangAbi.KLANG_MOD_SOURCE_RTPC ? data.Parameters[route.Source] : FindModulator(data.Modulators[route.Source].Id);
                routes[r] = new NativeModRoute
                {
                    source = KlangAbi.ModSource(route.Kind, (uint)source), target = route.Target, layer_mask = route.Layers,
                    curve = curves[r] >= 0 ? (uint)curves[r] : KlangAbi.KLANG_CURVE_LINEAR, curve_min = route.Min, curve_max = route.Max, scale = route.Scale, offset = route.Offset,
                };
            }

            return Accept(_api.EventDefine(_engine, (uint)slot, &rules, routes, (uint)data.Routes.Length), "the limits and modulation of an event");
        }

        private NativeEventRules Rules(int priority, int most, KlangEventSO.Steal steal, float cooldownSeconds, float cullDb, float maxDistance, float hdrLevelDb)
        {
            NativeEventRules rules;
            _api.RulesDefault(&rules);
            rules.priority = (uint)priority;
            rules.max_polyphony = (uint)most;
            rules.steal_policy = (uint)steal; // the enum has the values of KLANG_STEAL_*
            rules.cooldown_ms = Math.Min(cooldownSeconds, LongestCooldown) * 1000f;
            rules.audibility_cull_db = cullDb;
            rules.max_distance_m = maxDistance;
            rules.hdr_level_db = hdrLevelDb;
            rules.steal_fade_ms = StealFadeMs;
            return rules;
        }

        private int DefineCurve(float[] points)
        {
            int slot = _routeCurves.Take(points, out bool isNew);
            if (slot < 0 && DropCurvesOfMissingEvents()) slot = _routeCurves.Take(points, out isNew);
            if (!isNew) return slot;
            fixed (float* first = points) if (Accept(_api.CurveDefine(_engine, (uint)slot, first, (uint)points.Length), "a modulation curve")) return slot;
            _routeCurves.Forget(slot);
            return -1;
        }

        /// <summary>Banks that were loaded on top of the first one come and go, and their events leave curves behind.</summary>
        private bool DropCurvesOfMissingEvents()
        {
            bool any = false;
            foreach (KeyValuePair<ulong, int> known in _eventSlots)
            {
                int[] curves = _curvesOf[known.Value];
                if (curves.Length == 0 || _events.ContainsKey(known.Key)) continue;
                foreach (int curve in curves) if (curve >= 0) _routeCurves.Release(curve);
                _curvesOf[known.Value] = Array.Empty<int>();
                any = true;
            }

            return any;
        }

        // ---- Modulators ---------------------------------------------------------------------------------------------

        private int FindModulator(KlangId id)
        {
            for (int i = 0; i < _modulators.Count; i++) if (_modulators[i].Id == id) return i;
            return -1;
        }

        /// <summary>Defines the modulator if it is new or changed. -1 when there is no room.</summary>
        private int ModulatorSlot(in KlangCompiledModulator from)
        {
            int slot = FindModulator(from.Id);
            if (slot >= 0 && AreEqual(_modulators[slot], from)) return slot;
            if (slot < 0 && _modulators.Count == KlangAbi.KLANG_MAX_MODULATORS) return -1;
            NativeModulatorDesc desc;
            _api.ModulatorDefault((uint)from.Kind, &desc);
            desc.waveform = (uint)from.Wave;
            desc.flags = (from.FreeRun != 0 ? KlangAbi.KLANG_MODULATOR_FLAG_FREE_RUN : 0u) | (from.AudioRate != 0 ? KlangAbi.KLANG_MODULATOR_FLAG_AUDIO_RATE : 0u);
            desc.rate_hz = from.RateHz;
            desc.depth = from.Depth;
            desc.phase = from.Phase;
            desc.pulse_width = from.PulseWidth;
            (desc.delay_ms, desc.attack_ms, desc.hold_ms) = (from.DelayMs, from.AttackMs, from.HoldMs);
            (desc.decay_ms, desc.sustain, desc.release_ms) = (from.DecayMs, from.Sustain, from.ReleaseMs);
            desc.seed = (uint)(from.Id.Value ^ (from.Id.Value >> 32)); // two random modulators of one sound must not move together
            if (!Accept(_api.ModulatorDefine(_engine, (uint)(slot < 0 ? _modulators.Count : slot), &desc), "a modulator")) return -1;
            if (slot >= 0) _modulators[slot] = from;
            else _modulators.Add(from);
            return slot < 0 ? _modulators.Count - 1 : slot;
        }

        private static bool AreEqual(KlangCompiledModulator a, KlangCompiledModulator b)
            => new ReadOnlySpan<byte>(&a, sizeof(KlangCompiledModulator)).SequenceEqual(new ReadOnlySpan<byte>(&b, sizeof(KlangCompiledModulator)));

        /// <summary>Sounds that already play follow the new values.</summary>
        private KlangResult LoadModulator(KlangModulatorSO asset)
        {
            KlangError error = CompileOne(asset, out KlangCompiledBank tables);
            if (error != KlangError.None) return error;
            if (!Has(KlangAbi.KLANG_CAP_MODULATION)) return KlangError.NotImplemented;
            KlangCompiledModulator modulator = tables.Modulators[0];
            // For the next native engine, and for events that change their weights with the kind of the modulator.
            foreach (KlangEventData data in _events.Values)
            {
                int index = Array.FindIndex(data.Modulators, known => known.Id == modulator.Id);
                if (index < 0) continue;
                bool redefine = data.Modulators[index].Kind != modulator.Kind;
                data.Modulators[index] = modulator;
                if (redefine) Redefine(data);
            }

            // An event that uses it later brings it along.
            return FindModulator(modulator.Id) < 0 || ModulatorSlot(modulator) >= 0 ? KlangResult.Ok : KlangError.CapacityExceeded;
        }

        // ---- Parameters ---------------------------------------------------------------------------------------------

        private bool DefineParameter(KlangEventData data, in KlangRouteData route)
        {
            int index = data.Parameters[route.Source];
            KlangParameterRule rule = _parameters.Rules[index];
            var desc = new NativeRtpcDesc { struct_size = (uint)sizeof(NativeRtpcDesc), flags = rule.IsShared ? 0u : KlangAbi.KLANG_RTPC_FLAG_INSTANCE, default_value = rule.Default };
            if (rule.IsDefined) (desc.min_value, desc.max_value, desc.seek_up_per_s, desc.seek_down_per_s) = (rule.Min, rule.Max, rule.SeekUp, rule.SeekDown);
            else
            {
                // Only blends follow a parameter without a definition. The one with the widest gap sets the speed.
                KlangNodeData blend = data.Nodes[route.Node];
                for (int i = blend.FirstChild + 1; i < blend.FirstChild + blend.ChildCount; i++)
                    _blendSpeeds[index] = Math.Max(_blendSpeeds[index], (data.Children[i].Position - data.Children[i - 1].Position) / BlendSeconds);
                (desc.min_value, desc.max_value) = (-1e9f, 1e9f);
                desc.seek_up_per_s = desc.seek_down_per_s = _blendSpeeds[index];
            }

            ref NativeRtpcDesc sent = ref _rtpcs[index];
            if (sent.struct_size != 0 && sent.flags == desc.flags && sent.min_value == desc.min_value && sent.max_value == desc.max_value && sent.default_value == desc.default_value
                && sent.seek_up_per_s == desc.seek_up_per_s && sent.seek_down_per_s == desc.seek_down_per_s) return true;
            if (!Accept(_api.RtpcDefine(_engine, (uint)index, &desc), "a game parameter")) return false;
            sent = desc;
            _sharedDirty |= rule.IsShared;
            return true;
        }

        /// <summary>Replaces the ranges, defaults and speeds of all parameters.</summary>
        private KlangResult LoadParameters(KlangParametersSO asset)
        {
            KlangError error = CompileOne(asset, out KlangCompiledBank tables);
            if (error != KlangError.None) return error;
            _definitions = tables.Parameters.ToArray();
            _parameters.Define(_definitions);
            _sharedDirty = true;
            foreach (KlangEventData data in _events.Values) Redefine(data);
            _stemsDirty = true;
            return KlangResult.Ok;
        }

        /// <summary>Playing sounds follow, unless the event is made of other routes now: then they fade out, as after an edit of its graph.</summary>
        private void Redefine(KlangEventData data)
        {
            KlangRouteData[] before = data.Routes;
            DefineEvent(data);
            bool same = data.SameRoutes(before, data.Modulators);
            for (int i = _activeCount - 1; i >= 0; i--)
            {
                ref KlangInstance instance = ref _instances[_active[i]];
                if (instance.Event != data || instance.Stopping) continue;
                if (same) instance.ParametersDirty = true;
                else StopInstance(_active[i], 20f);
            }
        }

        /// <summary>The values that move an instance: sent as soon as it exists, and after every change.</summary>
        private void SendParameters(int index, KlangEventData data)
        {
            NativeParamValue* values = stackalloc NativeParamValue[KlangEventData.MaxParameters];
            uint count = 0;
            for (int local = 0; local < data.Parameters.Length; local++)
            {
                if ((data.NativeParameters & (1u << local)) == 0 || _parameters.Rules[data.Parameters[local]].IsShared) continue;
                values[count++] = new NativeParamValue { param = (uint)data.Parameters[local], value = ReadParameter(index, data, local) };
            }

            if (count == 0) return;
            if (_api.InstanceRtpcs(_engine, _instances[index].Native, values, count) == KlangAbi.KLANG_STATUS_COMMAND_RING_FULL) _instances[index].ParametersDirty = true;
        }

        /// <summary>One value for all sounds, for the parameters that are defined that way.</summary>
        private void SendSharedParameters()
        {
            _sharedDirty = false;
            const int most = 32;
            NativeParamValue* values = stackalloc NativeParamValue[most];
            uint count = 0;
            for (int i = 0; i < _parameters.Count; i++)
            {
                if (i < _rtpcs.Length && _rtpcs[i].struct_size != 0 && _parameters.Rules[i].IsShared)
                    values[count++] = new NativeParamValue { param = KlangAbi.Param(KlangAbi.KLANG_TARGET_RTPC, 0, 0, (uint)i), value = _parameters.Shared(i) };
                if (count < most && (i < _parameters.Count - 1 || count == 0)) continue;
                _sharedDirty |= _api.SetParams(_engine, values, count, 0f) == KlangAbi.KLANG_STATUS_COMMAND_RING_FULL;
                count = 0;
            }
        }
    }
}
