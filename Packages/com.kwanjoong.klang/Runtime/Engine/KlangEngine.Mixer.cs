#nullable enable
using System;
using Klang.Native;

namespace Klang
{
    public sealed unsafe partial class KlangEngine
    {
        /// <summary>What was asked for at runtime. It outlives a change of device or bank.</summary>
        private struct BusShadow { internal bool HasGain, Muted, Dirty; internal float GainDb, FadeMs; }

        private readonly BusShadow[] _busShadow = new BusShadow[KlangAbi.KLANG_MAX_BUSES];
        private KlangMixerData _mixer = null!;

        /// <summary>Moves the fader of a bus: the value replaces the one of the mixer asset. -80 dB and below is silence.</summary>
        public KlangResult SetBusGain(KlangBusKind bus, float decibels, float fadeSeconds = 0.05f)
        {
            KlangError error = CheckBus(bus);
            if (error != KlangError.None) return error;
            if (!float.IsFinite(decibels) || !float.IsFinite(fadeSeconds)) return KlangError.NotFinite;
            ref BusShadow shadow = ref _busShadow[(int)bus];
            shadow.HasGain = true;
            shadow.GainDb = Math.Min(decibels, 12f);
            return SendBus((uint)bus, Math.Max(0f, fadeSeconds) * 1000f);
        }

        public KlangResult SetBusMute(KlangBusKind bus, bool muted)
        {
            KlangError error = CheckBus(bus);
            if (error != KlangError.None) return error;
            _busShadow[(int)bus].Muted = muted;
            return SendBus((uint)bus, 10f);
        }

        /// <summary>Blends a snapshot in or out. Where two set the same bus, the higher priority takes its share first.</summary>
        public KlangResult SetSnapshot(KlangId snapshot, float weight, float fadeSeconds = 0.5f)
        {
            if (_engine == 0UL) return KlangError.EngineNotRunning;
            if (!float.IsFinite(weight) || !float.IsFinite(fadeSeconds)) return KlangError.NotFinite;
            int index = -1;
            for (int i = 0; i < _mixer.Snapshots.Count && index < 0; i++) if (_mixer.Snapshots[i].Id == snapshot) index = i;
            if (index < 0) return KlangError.UnknownSnapshot;
            _mixer.Snapshots[index].Weight = Math.Min(Math.Max(weight, 0f), 1f);
            return ApplySnapshots(Math.Max(0f, fadeSeconds) * 1000f);
        }

        private KlangError CheckBus(KlangBusKind bus)
            => _engine == 0UL ? KlangError.EngineNotRunning
                : (uint)bus < KlangAbi.KLANG_MAX_BUSES && (_mixer.Known & (1u << (int)bus)) != 0 ? KlangError.None : KlangError.UnknownBus;

        private KlangResult SendBus(uint bus, float fadeMs)
        {
            ref BusShadow shadow = ref _busShadow[bus];
            var values = new NativeBusParams
            {
                gain = KlangMath.DbToGain(shadow.HasGain ? shadow.GainDb : _mixer.GainDb[bus]), width = 1f, ramp_ms = fadeMs,
                flags = shadow.Muted ? KlangAbi.KLANG_BUS_FLAG_MUTE : 0u,
            };
            int status = _api.BusParams(_engine, bus, &values);
            // A full queue delays a fader by a frame; it must not lose it.
            shadow.Dirty = status == KlangAbi.KLANG_STATUS_COMMAND_RING_FULL;
            shadow.FadeMs = fadeMs;
            return shadow.Dirty ? KlangResult.Ok : KlangResult.FromNative(status);
        }

        private KlangResult ApplySnapshots(float fadeMs)
        {
            KlangResult result = KlangResult.Ok;
            for (int i = 0; i < _mixer.Snapshots.Count; i++)
            {
                KlangSnapshotData snapshot = _mixer.Snapshots[i];
                float weight = snapshot.Weight;
                for (int j = 0; j < _mixer.Snapshots.Count; j++)
                {
                    KlangSnapshotData other = _mixer.Snapshots[j];
                    bool wins = other.Priority > snapshot.Priority || (other.Priority == snapshot.Priority && j > i);
                    if (wins && (other.BusMask & snapshot.BusMask) != 0) weight *= 1f - other.Weight;
                }

                if (weight == snapshot.Applied) continue;
                snapshot.Applied = weight;
                snapshot.FadeMs = fadeMs;
                KlangResult sent = SendSnapshot((uint)i);
                if (sent.IsError) result = sent;
            }

            return result;
        }

        private KlangResult SendSnapshot(uint index)
        {
            KlangSnapshotData snapshot = _mixer.Snapshots[(int)index];
            var transition = new NativeSnapshotTransition { weight = snapshot.Applied, duration_ms = snapshot.FadeMs, curve = KlangAbi.KLANG_FADE_S_CURVE };
            int status = _api.SnapshotApply(_engine, index, &transition);
            snapshot.Dirty = status == KlangAbi.KLANG_STATUS_COMMAND_RING_FULL;
            return snapshot.Dirty ? KlangResult.Ok : KlangResult.FromNative(status);
        }

        private void FlushMixer()
        {
            for (uint bus = 0; bus < _busShadow.Length; bus++) if (_busShadow[bus].Dirty) SendBus(bus, _busShadow[bus].FadeMs);
            for (int i = 0; i < _mixer.Snapshots.Count; i++) if (_mixer.Snapshots[i].Dirty) SendSnapshot((uint)i);
        }

        private void UploadMixer()
        {
            for (uint bus = 0; bus < KlangAbi.KLANG_MAX_BUSES; bus++)
            {
                if ((_mixer.Known & (1u << (int)bus)) == 0) continue;
                if (bus != KlangAbi.KLANG_BUS_MASTER) Accept(_api.BusParent(_engine, bus, _mixer.Parents[bus]), "the bus tree");
                KlangResult sent = SendBus(bus, 0f);
                if (sent.IsError && sent.Error != KlangError.NotImplemented) KlangLog.Content("bus " + bus + " was refused by the engine (" + sent.Error + ").");
                float send = KlangMath.DbToGain(_mixer.ReverbSendDb[bus]);
                if (send <= 0f) continue;
                var values = new NativeSendParams { gain = send };
                Accept(_api.BusSend(_engine, bus, KlangAbi.KLANG_BUS_REVERB_SEND, &values), "a reverb send");
            }

            foreach (KlangDspSlot slot in _mixer.Racks)
            {
                NativeDspParams values = slot.Values;
                Accept(_api.BusDsp(_engine, slot.Bus, slot.Slot, &values), "an effect on bus " + slot.Bus);
            }

            for (int i = 0; i < _mixer.Snapshots.Count; i++)
            {
                KlangSnapshotData snapshot = _mixer.Snapshots[i];
                snapshot.Applied = 0f;
                fixed (NativeParamValue* values = snapshot.Values) if (values != null) Accept(_api.SnapshotDefine(_engine, (uint)i, values, (uint)snapshot.Values.Length), "a snapshot");
            }

            ApplySnapshots(0f);
        }
    }
}
