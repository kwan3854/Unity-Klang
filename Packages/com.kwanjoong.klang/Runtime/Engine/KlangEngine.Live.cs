#nullable enable
#pragma warning disable UAC0009 // Unity 7 has no DEVELOPMENT_BUILD: there UNITY_ENABLE_CHECKS decides
#if DEVELOPMENT_BUILD || UNITY_ENABLE_CHECKS || UNITY_EDITOR
using System;
using System.Runtime.CompilerServices;
using Klang.Native;

[assembly: InternalsVisibleTo("Klang.LiveLink")] // here and not with the others, so that a release build does not even have the name

namespace Klang
{
    /// <summary>What LiveLink hears of an engine: main thread, once per <see cref="KlangEngine.Update"/>, no allocations.</summary>
    internal unsafe interface IKlangLiveTap
    {
        /// <summary>Right before klang_engine_update: the moment for changes from outside.</summary>
        void BeforeUpdate(KlangEngine engine);
        /// <summary>Before the engine itself has read them, so the instances they are about still exist.</summary>
        void OnEvents(KlangEngine engine, NativeEvent* events, uint count);
        void AfterUpdate(KlangEngine engine);
    }

    // Voice records and stage times for LiveLink and Klang Studio, and the way back from what they changed. The hooks are in
    // KlangEngine.Features.cs. A release build has none of this.
    public sealed unsafe partial class KlangEngine
    {
        /// <summary>Who wants live telemetry. Each asks for itself; the engine gets the sum.</summary>
        internal enum LiveWatcher { Link, Studio }

        private readonly uint[] _liveFlags = new uint[2];
        private uint _liveSent;
        private float _updateMicros;

        internal IKlangLiveTap? LiveTap { get; set; }

        /// <summary>Counts the native engines this one has had. A new one knows nothing of earlier changes from outside.</summary>
        internal int LiveGeneration { get; private set; }

        /// <summary>Changes when the mixer was replaced and all its values have been sent again.</summary>
        internal object LiveMixer => _mixer;

        partial void StartLive()
        {
            LiveGeneration++;
            _liveSent = 0;
            SendLiveFlags();
        }

        partial void UpdateLive() => LiveTap?.AfterUpdate(this);

        /// <summary>Switches telemetry on with KLANG_LIVE_FLAG_*, or off with 0. Allocates in the native engine, not here.</summary>
        internal KlangResult WatchLive(LiveWatcher watcher, uint flags)
        {
            _liveFlags[(int)watcher] = flags;
            return SendLiveFlags();
        }

        private KlangResult SendLiveFlags()
        {
            if (_engine == 0UL) return KlangError.EngineNotRunning;
            uint wanted = _liveFlags[0] | _liveFlags[1];
            if (wanted == _liveSent) return KlangResult.Ok;
            if (!Has(KlangAbi.KLANG_CAP_LIVE_TELEMETRY)) return KlangError.NotImplemented;
            int status = _api.SetLiveTelemetry(_engine, wanted);
            if (status == KlangAbi.KLANG_STATUS_OK) _liveSent = wanted;
            return KlangResult.FromNative(status);
        }

        /// <summary>Counters and stage times of the last block. False without KLANG_CAP_LIVE_TELEMETRY.</summary>
        internal bool TryReadLive(out NativeTelemetrySnapshot snapshot, out NativeEngineStats stats)
        {
            snapshot = _telemetry;
            NativeEngineStats read = default;
            bool ok = _engine != 0UL && _api.Stats(_engine, &read) == KlangAbi.KLANG_STATUS_OK;
            // The native side cannot time the call that it is in.
            if (ok && (_liveSent & KlangAbi.KLANG_LIVE_FLAG_STAGES) != 0 && read.stage_us[7] == 0f) read.stage_us[7] = _updateMicros;
            stats = read;
            return ok;
        }

        /// <summary>
        /// The loudest voices. <c>source</c> becomes the id of the event: a clip handle means nothing outside of this engine,
        /// and "which sound is this" is what everybody wants to know.
        /// </summary>
        internal int ReadLiveVoices(NativeVoiceRecord* records, int capacity)
        {
            if (_engine == 0UL || capacity <= 0 || _api.ReadVoices(_engine, records, (uint)capacity, out uint count) != KlangAbi.KLANG_STATUS_OK) return 0;
            for (uint i = 0; i < count; i++) records[i].source = EventOf(records[i].user_data).Value;
            return (int)count;
        }

        /// <summary>The event behind the user data of a voice, or an empty id once it has ended.</summary>
        internal KlangId EventOf(ulong userData)
        {
            if (Resolve(new KlangHandle(userData), out int index) != KlangError.None) return default;
            ref readonly KlangInstance instance = ref _instances[index];
            return instance.Event != null ? instance.Event.Id : instance.Id;
        }

        internal int ReadLiveMeters(NativeMeterFrame* frames, int capacity)
        {
            int count = 0;
            for (uint bus = 0; bus < KlangAbi.KLANG_MAX_BUSES && count < capacity; bus++)
            {
                if (!TryReadMeter((KlangBusKind)bus, out KlangBusMeter meter)) continue;
                frames[count++] = new NativeMeterFrame
                {
                    sample_time = _meterTimes[bus], bus = bus, rms_l = meter.RmsL, rms_r = meter.RmsR, peak_l = meter.PeakL, peak_r = meter.PeakR,
                    true_peak_l = meter.TruePeakL, true_peak_r = meter.TruePeakR, lufs_momentary = meter.LufsMomentary, lufs_short_term = meter.LufsShortTerm,
                    lufs_integrated = meter.LufsIntegrated, gain_reduction_db = meter.GainReductionDb,
                };
            }

            return count;
        }

        // ---- What the game wants, for the way back ----

        /// <summary>Changes whenever the game moves the fader or the mute of a bus.</summary>
        internal int LiveBusState(uint bus) => bus < _busShadow.Length ? HashCode.Combine(_busShadow[bus].HasGain, _busShadow[bus].GainDb, _busShadow[bus].Muted) : 0;

        internal bool KnowsBus(uint bus) => bus < KlangAbi.KLANG_MAX_BUSES && (_mixer.Known & (1u << (int)bus)) != 0;

        /// <summary>Fader, width, balance and mute as the game and the mixer asset have them.</summary>
        internal KlangResult RestoreBus(uint bus, float fadeMs) => KnowsBus(bus) ? SendBus(bus, fadeMs) : KlangError.UnknownBus;

        /// <summary>Mute and the like from outside. The fader keeps its place: NaN is the one of the game.</summary>
        internal int OverrideBusFlags(uint bus, uint flags, float gain, float rampMs)
        {
            if (!KnowsBus(bus)) return KlangAbi.KLANG_STATUS_INVALID_ARGUMENT;
            ref readonly BusShadow shadow = ref _busShadow[bus];
            if (float.IsNaN(gain)) gain = KlangMath.DbToGain(shadow.HasGain ? shadow.GainDb : _mixer.GainDb[bus]) * _mixer.ReturnGain[bus];
            var values = new NativeBusParams { gain = Math.Min(4f, gain), width = 1f, ramp_ms = rampMs, flags = flags };
            return _api.BusParams(_engine, bus, &values);
        }

        /// <summary>Master gain and limiter as the engine was started with.</summary>
        internal KlangResult RestoreEngineValue(uint param, float rampMs)
        {
            float value = (param & 255u) switch
            {
                KlangAbi.KLANG_ENGINE_P_MASTER_GAIN => KlangMath.DbToGain(_config.masterGainDb),
                KlangAbi.KLANG_ENGINE_P_LIMITER_CEILING_DB => _config.limiterCeilingDb,
                _ => _config.limiterReleaseMs,
            };
            var back = new NativeParamValue { param = param, value = value };
            return KlangResult.FromNative(_api.SetParams(_engine, &back, 1, rampMs));
        }

        internal KlangResult RestoreSend(uint bus, uint target, float fadeMs)
        {
            if (!KnowsBus(bus)) return KlangError.UnknownBus;
            var values = new NativeSendParams { gain = target == KlangAbi.KLANG_BUS_REVERB_SEND ? _mixer.ReverbSend[bus] : 0f, ramp_ms = fadeMs };
            return KlangResult.FromNative(_api.BusSend(_engine, bus, target, &values));
        }

        internal KlangResult RestoreSlot(uint bus, uint slot, float fadeMs)
        {
            NativeDspParams values;
            _api.DspDefault(KlangAbi.KLANG_DSP_NONE, &values);
            for (int i = 0; i < _mixer.Racks.Count; i++) if (_mixer.Racks[i].Bus == bus && _mixer.Racks[i].Slot == slot) values = _mixer.Racks[i].Values;
            if (fadeMs > 0f && values.kind != KlangAbi.KLANG_DSP_NONE) values.ramp_ms = fadeMs;
            return KlangResult.FromNative(_api.BusDsp(_engine, bus, slot, &values));
        }

        internal int LiveSnapshotCount => _engine != 0UL ? _mixer.Snapshots.Count : 0;
        internal KlangId LiveSnapshotId(int index) => _mixer.Snapshots[index].Id;
        internal float LiveSnapshotWeight(int index) => _mixer.Snapshots[index].Weight;

        /// <summary>False for a name that no loaded event uses. <paramref name="isSet"/> says whether the game has set it.</summary>
        internal bool TryReadParameter(KlangRtpcId parameter, out float value, out bool isSet)
        {
            int index = _parameters.Find(parameter);
            value = index >= 0 ? _parameters.Values[index] : 0f;
            isSet = index >= 0 && _parameters.IsSet[index];
            return index >= 0;
        }

        /// <summary>Back to a value of the game, or to "never set", where each event uses its own.</summary>
        internal void RestoreParameter(KlangRtpcId parameter, float value, bool isSet)
        {
            int index = _parameters.Find(parameter);
            if (index < 0 || _engine == 0UL) return;
            _parameters.IsSet[index] = false; // so that the call tells the playing instances, whatever the value
            SetGlobalRtpc(parameter, value);
            _parameters.IsSet[index] = isSet;
        }

        /// <summary>Whether the HDR window of the mixer asset is in force again. The file of the HDR window implements it.</summary>
        internal bool RestoreHdr() { bool done = false; OnRestoreHdr(ref done); return done; }
        partial void OnRestoreHdr(ref bool done);

        /// <summary>Doors as the scene has them. The file of the portals implements it.</summary>
        internal bool RestorePortal(uint portal) { bool done = false; OnRestorePortal(portal, ref done); return done; }
        partial void OnRestorePortal(uint portal, ref bool done);

        /// <summary>Copies the portals of the scene for the rays of Klang Studio. The file of the portals implements it.</summary>
        internal int ReadLivePortals(NativePortalDesc* portals, int capacity) { int count = 0; OnReadPortals(portals, capacity, ref count); return count; }
        partial void OnReadPortals(NativePortalDesc* portals, int capacity, ref int count);
    }
}
#endif
