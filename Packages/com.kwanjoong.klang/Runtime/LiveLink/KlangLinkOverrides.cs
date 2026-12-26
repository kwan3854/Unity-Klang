#nullable enable
#pragma warning disable UAC0009 // Unity 7 has no DEVELOPMENT_BUILD: there UNITY_ENABLE_CHECKS decides
#if DEVELOPMENT_BUILD || UNITY_ENABLE_CHECKS || UNITY_EDITOR
using System;
using System.Collections.Generic;
using System.Runtime.InteropServices;
using Klang.Native;

namespace Klang.LiveLink
{
    /// <summary>
    /// What Klang Studio has changed in the running engine. The engine goes on knowing what the game wants, so everything
    /// can go back. While an override is there it wins: when the game moves the same fader, or starts over on another
    /// device, it is sent again. All memory is allocated once.
    /// </summary>
    internal sealed unsafe class KlangLinkOverrides
    {
        /// <summary>In one message, and in all.</summary>
        internal const int MaxParams = 1024;
        private const int Buses = (int)KlangAbi.KLANG_MAX_BUSES, Slots = (int)KlangAbi.KLANG_MAX_DSP_SLOTS;
        private const float RevertMs = 50f, RepeatMs = 20f;

        private struct Parameter { public KlangRtpcId Id; public bool IsNamed, HasValue, GameSet; public float Value, GameValue; }
        private struct Snapshot { public KlangId Id; public bool HasValue; public float Weight, GameWeight, FadeMs; }

        private readonly Dictionary<uint, float> _params = new Dictionary<uint, float>(MaxParams);
        private readonly NativeParamValue[] _batch = new NativeParamValue[MaxParams];
        private readonly NativeDspParams[] _slots = new NativeDspParams[Buses * Slots];
        private readonly bool[] _hasSlot = new bool[Buses * Slots];
        private readonly uint?[] _busFlags = new uint?[Buses];
        private readonly int[] _busSeen = new int[Buses];
        private readonly Snapshot[] _snapshots = new Snapshot[KlangAbi.KLANG_MAX_SNAPSHOTS];
        private readonly Parameter[] _parameters = new Parameter[KlangAbi.KLANG_MAX_RTPCS];
        private readonly float?[] _portals = new float?[KlangAbi.KLANG_MAX_PORTALS + 1];
        private NativeHdrConfig? _hdr;
        private uint _buses; // that have an override of any kind
        private bool _reverting, _repeat;
        private int _generation;
        private object? _mixer;

        internal bool IsEmpty { get; private set; } = true;

        // ---- Changes ----

        /// <summary>Carries out one message. Returns a KLANG_STATUS_*.</summary>
        internal int Apply(KlangEngine engine, KlangLinkMessage type, ReadOnlySpan<byte> payload)
        {
            if (type == KlangLinkMessage.RevertAll) { Revert(engine); return KlangAbi.KLANG_STATUS_OK; }
            if (_reverting && !TryRevert(engine)) return KlangAbi.KLANG_STATUS_COMMAND_RING_FULL;
            Remember(engine);
            int status = type switch
            {
                KlangLinkMessage.SetParams => SetParams(engine, payload),
                KlangLinkMessage.SetDsp => SetDsp(engine, MemoryMarshal.Read<KlangLinkSetDsp>(payload)),
                KlangLinkMessage.SetBusFlags => SetBusFlags(engine, MemoryMarshal.Read<KlangLinkSetBusFlags>(payload)),
                KlangLinkMessage.ApplySnapshot => ApplySnapshot(engine, MemoryMarshal.Read<KlangLinkApplySnapshot>(payload)),
                KlangLinkMessage.SetHdr => SetHdr(engine, MemoryMarshal.Read<NativeHdrConfig>(payload)),
                KlangLinkMessage.SetPortalOpenness => SetPortals(engine, MemoryMarshal.Cast<byte, KlangLinkPortalOpenness>(payload)),
                _ => KlangAbi.KLANG_STATUS_NOT_IMPLEMENTED,
            };
            if (status != KlangAbi.KLANG_STATUS_COMMAND_RING_FULL) return status;
            // It is in the table, so it goes with the next frame.
            _repeat = true;
            return KlangAbi.KLANG_STATUS_OK;
        }

        private int SetParams(KlangEngine engine, ReadOnlySpan<byte> payload)
        {
            var head = MemoryMarshal.Read<KlangLinkSetParams>(payload);
            ReadOnlySpan<NativeParamValue> values = MemoryMarshal.Cast<byte, NativeParamValue>(payload.Slice(sizeof(KlangLinkSetParams)));
            if (values.Length != head.Count || !(head.RampMs >= 0f && head.RampMs <= 60000f)) return KlangAbi.KLANG_STATUS_INVALID_ARGUMENT;
            foreach (NativeParamValue item in values) if (!float.IsFinite(item.value)) return KlangAbi.KLANG_STATUS_INVALID_ARGUMENT;
            int count = 0, refused = KlangAbi.KLANG_STATUS_OK;
            foreach (NativeParamValue item in values)
            {
                if (item.param >> 24 != KlangAbi.KLANG_TARGET_RTPC) _batch[count++] = item;
                // A parameter that this game does not have is no reason to leave out the fader next to it.
                else if (!SetParameter(engine, item.param & 0xFFFFFFu, item.value)) refused = KlangAbi.KLANG_STATUS_INVALID_ARGUMENT;
            }

            if (count == 0) return refused;
            if (_params.Count + count > MaxParams && !Knows(count)) return KlangAbi.KLANG_STATUS_CAPACITY_EXCEEDED;
            int status;
            fixed (NativeParamValue* batch = _batch) status = engine.Api.SetParams(engine.NativeHandle, batch, (uint)count, head.RampMs);
            if (status != KlangAbi.KLANG_STATUS_OK && status != KlangAbi.KLANG_STATUS_COMMAND_RING_FULL) return status;
            for (int i = 0; i < count; i++)
            {
                uint param = _batch[i].param;
                _params[param] = _batch[i].value;
                if (param >> 24 <= KlangAbi.KLANG_TARGET_SEND) Touch(engine, param >> 16 & 255u);
                IsEmpty = false;
            }

            return status != KlangAbi.KLANG_STATUS_OK ? status : refused;
        }

        private bool Knows(int count)
        {
            for (int i = 0; i < count; i++) if (!_params.ContainsKey(_batch[i].param)) return false;
            return true;
        }

        private int SetDsp(KlangEngine engine, in KlangLinkSetDsp message)
        {
            if (!engine.KnowsBus(message.Bus) || message.Slot >= Slots) return KlangAbi.KLANG_STATUS_INVALID_ARGUMENT;
            NativeDspParams values = message.Values;
            int status = engine.Api.BusDsp(engine.NativeHandle, message.Bus, message.Slot, &values);
            if (status != KlangAbi.KLANG_STATUS_OK && status != KlangAbi.KLANG_STATUS_COMMAND_RING_FULL) return status;
            int slot = (int)(message.Bus * Slots + message.Slot);
            _slots[slot] = values;
            _hasSlot[slot] = true;
            // It carries all values of the effect, so earlier ones no longer count.
            for (uint field = 0; field <= KlangAbi.KLANG_DSP_P_WET; field++) _params.Remove(KlangAbi.Param(KlangAbi.KLANG_TARGET_DSP, message.Bus, message.Slot, field));
            Touch(engine, message.Bus);
            return status;
        }

        private int SetBusFlags(KlangEngine engine, in KlangLinkSetBusFlags message)
        {
            if (message.Bus >= Buses || !(message.RampMs >= 0f && message.RampMs <= 60000f)) return KlangAbi.KLANG_STATUS_INVALID_ARGUMENT;
            int status = engine.OverrideBusFlags(message.Bus, message.Flags, GainOf(message.Bus), message.RampMs);
            if (status != KlangAbi.KLANG_STATUS_OK && status != KlangAbi.KLANG_STATUS_COMMAND_RING_FULL) return status;
            _busFlags[message.Bus] = message.Flags;
            Touch(engine, message.Bus);
            return status;
        }

        private float GainOf(uint bus) => _params.TryGetValue(KlangAbi.Param(KlangAbi.KLANG_TARGET_BUS, bus, 0, KlangAbi.KLANG_BUS_P_GAIN), out float gain) ? gain : float.NaN;

        private int ApplySnapshot(KlangEngine engine, in KlangLinkApplySnapshot message)
        {
            if (message.Index >= engine.LiveSnapshotCount || message.Index >= _snapshots.Length || !(message.Transition.weight >= 0f && message.Transition.weight <= 1f)) return KlangAbi.KLANG_STATUS_INVALID_ARGUMENT;
            if (!(message.Transition.duration_ms >= 0f && message.Transition.duration_ms <= 60000f)) return KlangAbi.KLANG_STATUS_INVALID_ARGUMENT;
            ref Snapshot snapshot = ref _snapshots[message.Index];
            KlangId id = engine.LiveSnapshotId((int)message.Index);
            if (!snapshot.HasValue || snapshot.Id != id) snapshot.GameWeight = engine.LiveSnapshotWeight((int)message.Index);
            snapshot.Id = id;
            snapshot.HasValue = true;
            snapshot.Weight = message.Transition.weight;
            snapshot.FadeMs = message.Transition.duration_ms;
            IsEmpty = false;
            engine.SetSnapshot(id, snapshot.Weight, snapshot.FadeMs * 0.001f);
            return KlangAbi.KLANG_STATUS_OK;
        }

        private int SetHdr(KlangEngine engine, NativeHdrConfig config)
        {
            int status = engine.Api.SetHdr(engine.NativeHandle, &config);
            if (status != KlangAbi.KLANG_STATUS_OK && status != KlangAbi.KLANG_STATUS_COMMAND_RING_FULL) return status;
            _hdr = config;
            IsEmpty = false;
            return status;
        }

        private int SetPortals(KlangEngine engine, ReadOnlySpan<KlangLinkPortalOpenness> values)
        {
            foreach (KlangLinkPortalOpenness item in values)
            {
                uint portal = item.Portal;
                float openness = item.Openness;
                if (portal == 0 || portal >= _portals.Length || !(openness >= 0f && openness <= 1f)) return KlangAbi.KLANG_STATUS_INVALID_ARGUMENT;
                int status = engine.Api.PortalOpenness(engine.NativeHandle, &portal, &openness, 1);
                if (status != KlangAbi.KLANG_STATUS_OK && status != KlangAbi.KLANG_STATUS_COMMAND_RING_FULL) return status;
                _portals[portal] = openness;
                IsEmpty = false;
                if (status != KlangAbi.KLANG_STATUS_OK) _repeat = true;
            }

            return KlangAbi.KLANG_STATUS_OK;
        }

        /// <summary>The client says which parameter it means by a number.</summary>
        internal bool Name(uint index, KlangRtpcId id)
        {
            if (index >= _parameters.Length) return false;
            if (_parameters[index].HasValue) return _parameters[index].Id.Equals(id); // the way back still needs the old one
            _parameters[index] = new Parameter { Id = id, IsNamed = true };
            return true;
        }

        private bool SetParameter(KlangEngine engine, uint index, float value)
        {
            if (index >= _parameters.Length || !_parameters[index].IsNamed) return false;
            ref Parameter parameter = ref _parameters[index];
            if (!engine.TryReadParameter(parameter.Id, out float before, out bool isSet)) return false;
            if (!parameter.HasValue) (parameter.GameValue, parameter.GameSet) = (before, isSet);
            parameter.HasValue = true;
            parameter.Value = value;
            IsEmpty = false;
            return engine.SetGlobalRtpc(parameter.Id, value).IsOk;
        }

        private void Touch(KlangEngine engine, uint bus)
        {
            IsEmpty = false;
            _buses |= 1u << (int)bus;
            _busSeen[bus] = engine.LiveBusState(bus);
        }

        // ---- Once per frame ----

        /// <summary>Sends again what the game or a restart has replaced since the last frame, and goes on with a revert.</summary>
        internal void Keep(KlangEngine engine)
        {
            if (IsEmpty) return;
            if (_reverting) { TryRevert(engine); return; }
            bool all = _repeat || _generation != engine.LiveGeneration || _mixer != engine.LiveMixer;
            _repeat = false;
            Remember(engine);
            for (uint bus = 0; bus < Buses; bus++)
            {
                if ((_buses & (1u << (int)bus)) == 0) continue;
                int seen = engine.LiveBusState(bus);
                if (!all && seen == _busSeen[bus]) continue;
                _busSeen[bus] = seen;
                if (_busFlags[bus] is { } flags && engine.OverrideBusFlags(bus, flags, GainOf(bus), RepeatMs) == KlangAbi.KLANG_STATUS_COMMAND_RING_FULL) _repeat = true;
                if (!all) SendParams(engine, KlangAbi.KLANG_TARGET_BUS, bus);
            }

            KeepSnapshots(engine);
            KeepParameters(engine);
            if (!all) return;
            for (uint slot = 0; slot < _slots.Length; slot++)
            {
                if (!_hasSlot[slot]) continue;
                NativeDspParams values = _slots[slot];
                if (engine.Api.BusDsp(engine.NativeHandle, slot / Slots, slot % Slots, &values) == KlangAbi.KLANG_STATUS_COMMAND_RING_FULL) _repeat = true;
            }

            SendParams(engine, 0, 0);
            if (_hdr is { } hdr) engine.Api.SetHdr(engine.NativeHandle, &hdr);
            for (uint portal = 1; portal < _portals.Length; portal++)
            {
                if (!(_portals[portal] is { } openness)) continue;
                uint id = portal;
                engine.Api.PortalOpenness(engine.NativeHandle, &id, &openness, 1);
            }
        }

        private void Remember(KlangEngine engine) { _generation = engine.LiveGeneration; _mixer = engine.LiveMixer; }

        /// <summary>One by one: a bus that the new engine does not have must not hold back the others.</summary>
        private void SendParams(KlangEngine engine, uint target, uint bus)
        {
            foreach (KeyValuePair<uint, float> item in _params)
            {
                if (target != 0 && (item.Key >> 24 != target || (item.Key >> 16 & 255u) != bus)) continue;
                var value = new NativeParamValue { param = item.Key, value = item.Value };
                if (engine.Api.SetParams(engine.NativeHandle, &value, 1, RepeatMs) == KlangAbi.KLANG_STATUS_COMMAND_RING_FULL) _repeat = true;
            }
        }

        private void KeepSnapshots(KlangEngine engine)
        {
            int count = Math.Min(engine.LiveSnapshotCount, _snapshots.Length);
            for (int i = 0; i < count; i++)
            {
                ref Snapshot snapshot = ref _snapshots[i];
                if (!snapshot.HasValue || snapshot.Id != engine.LiveSnapshotId(i) || engine.LiveSnapshotWeight(i) == snapshot.Weight) continue;
                snapshot.GameWeight = engine.LiveSnapshotWeight(i);
                engine.SetSnapshot(engine.LiveSnapshotId(i), snapshot.Weight, RepeatMs * 0.001f);
            }
        }

        private void KeepParameters(KlangEngine engine)
        {
            for (int i = 0; i < _parameters.Length; i++)
            {
                ref Parameter parameter = ref _parameters[i];
                if (!parameter.HasValue || !engine.TryReadParameter(parameter.Id, out float value, out bool isSet) || (isSet && value == parameter.Value)) continue;
                (parameter.GameValue, parameter.GameSet) = (value, isSet);
                engine.SetGlobalRtpc(parameter.Id, parameter.Value);
            }
        }

        // ---- The way back ----

        /// <summary>Gives everything back to the game. If the queue of the engine is full, the rest follows with the next frames.</summary>
        internal void Revert(KlangEngine engine)
        {
            if (IsEmpty) return;
            _reverting = true;
            TryRevert(engine);
        }

        /// <summary>The game has started another engine. It gets everything with its next frame.</summary>
        internal void Move()
        {
            _repeat = true;
            if (_reverting) Forget(); // the new one knows only what the game wants
        }

        /// <summary>For an engine that has ended: there is nothing to give back.</summary>
        internal void Forget()
        {
            _params.Clear();
            Array.Clear(_hasSlot, 0, _hasSlot.Length);
            Array.Clear(_busFlags, 0, _busFlags.Length);
            Array.Clear(_snapshots, 0, _snapshots.Length);
            Array.Clear(_portals, 0, _portals.Length);
            for (int i = 0; i < _parameters.Length; i++) _parameters[i].HasValue = false;
            _hdr = null;
            _buses = 0;
            _reverting = _repeat = false;
            IsEmpty = true;
        }

        private bool TryRevert(KlangEngine engine)
        {
            for (uint slot = 0; slot < _slots.Length; slot++)
            {
                if (!_hasSlot[slot]) continue;
                if (!Sent(engine.RestoreSlot(slot / Slots, slot % Slots, RevertMs))) return false;
                _hasSlot[slot] = false;
            }

            while (_params.Count > 0)
            {
                uint param = 0;
                foreach (KeyValuePair<uint, float> item in _params) { param = item.Key; break; }
                uint bus = param >> 16 & 255u, slot = param >> 8 & 255u;
                KlangResult sent = (param >> 24) switch
                {
                    KlangAbi.KLANG_TARGET_BUS => engine.RestoreBus(bus, RevertMs),
                    KlangAbi.KLANG_TARGET_SEND => engine.RestoreSend(bus, slot, RevertMs),
                    KlangAbi.KLANG_TARGET_DSP => engine.RestoreSlot(bus, slot, RevertMs),
                    KlangAbi.KLANG_TARGET_ENGINE => engine.RestoreEngineValue(param, RevertMs),
                    _ => RestoreHdr(engine),
                };
                if (!Sent(sent)) return false;
                _params.Remove(param);
            }

            for (uint bus = 0; bus < Buses; bus++)
            {
                if (_busFlags[bus] == null) continue;
                if (!Sent(engine.RestoreBus(bus, RevertMs))) return false;
                _busFlags[bus] = null;
            }

            if (_hdr != null && !Sent(RestoreHdr(engine))) return false;
            for (int i = 0; i < Math.Min(engine.LiveSnapshotCount, _snapshots.Length); i++) if (_snapshots[i].HasValue) engine.SetSnapshot(_snapshots[i].Id, _snapshots[i].GameWeight, RevertMs * 0.001f);
            for (int i = 0; i < _parameters.Length; i++) if (_parameters[i].HasValue) engine.RestoreParameter(_parameters[i].Id, _parameters[i].GameValue, _parameters[i].GameSet);
            for (uint portal = 1; portal < _portals.Length; portal++) if (_portals[portal] != null) engine.RestorePortal(portal);
            Forget();
            return true;
        }

        private static bool Sent(KlangResult result) => result.Error != KlangError.CommandQueueFull;

        private static KlangResult RestoreHdr(KlangEngine engine)
        {
            if (engine.RestoreHdr()) return KlangResult.Ok;
            NativeHdrConfig off;
            engine.Api.HdrDefault(&off);
            return KlangResult.FromNative(engine.Api.SetHdr(engine.NativeHandle, &off));
        }
    }
}
#endif
