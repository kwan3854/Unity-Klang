#nullable enable
using System;
using System.Collections.Generic;
using System.Runtime.InteropServices;
using Klang.LiveLink;
using Klang.Native;
using UnityEngine;

namespace Klang.Editor.Studio
{
    /// <summary>
    /// A connected game, as far as Klang Studio can use it: it reports everything and takes changes of values. It cannot be
    /// told to play something, because no message of the link can load or start anything.
    /// </summary>
    internal sealed unsafe class RemoteEngine : IKlangEngine, IKlangMixer, IKlangTelemetry, ILiveSource
    {
        private const double MeterSeconds = 0.5;
        private readonly KlangLinkClient _client;
        private readonly KlangBusMeter[] _meters = new KlangBusMeter[KlangAbi.KLANG_MAX_BUSES];
        private readonly double[] _meterAt = new double[KlangAbi.KLANG_MAX_BUSES];
        private readonly Dictionary<KlangId, int> _snapshots = new Dictionary<KlangId, int>();
        private readonly Dictionary<KlangId, float> _waiting = new Dictionary<KlangId, float>();
        private readonly List<KlangRtpcId> _parameters = new List<KlangRtpcId>();
        private bool _watched;
        private int _rate;
        private double _now;

        /// <param name="now">Of the clock of the window. The records are shown with their age, so they need the same one.</param>
        public RemoteEngine(KlangLinkClient client, double now)
        {
            _client = client;
            _now = now;
            _rate = client.EngineRate;
            client.Received += OnFrame;
            Subscribe();
        }

        public LiveData Data { get; } = new LiveData();
        /// <summary>What the player calls its events. Those of this project may have other names by now.</summary>
        public Dictionary<ulong, string> Names { get; } = new Dictionary<ulong, string>();
        public int DroppedTicks { get; private set; }
        public int LostEvents { get; private set; }
        /// <summary>The last change that the game did not take, or None.</summary>
        public KlangError Refusal { get; private set; } = KlangError.None;
        public KlangEngineState State => _client.IsConnected ? KlangEngineState.Running : KlangEngineState.Stopped;

        // ---- telemetry ----

        private void OnFrame(in KlangLinkHeader header, ReadOnlySpan<byte> payload)
        {
            switch (header.Type)
            {
                case KlangLinkMessage.Stats:
                    DroppedTicks += header.Flags;
                    Data.SetStats(MemoryMarshal.Read<NativeTelemetrySnapshot>(payload), MemoryMarshal.Read<NativeEngineStats>(payload.Slice(sizeof(NativeTelemetrySnapshot))), _now);
                    break;
                case KlangLinkMessage.Meters:
                    foreach (NativeMeterFrame f in MemoryMarshal.Cast<byte, NativeMeterFrame>(payload))
                    {
                        if (f.bus >= _meters.Length) continue;
                        _meterAt[f.bus] = KlangLinkClock.Seconds;
                        _meters[f.bus] = new KlangBusMeter
                        {
                            PeakL = f.peak_l, PeakR = f.peak_r, RmsL = f.rms_l, RmsR = f.rms_r, TruePeakL = f.true_peak_l, TruePeakR = f.true_peak_r,
                            LufsMomentary = f.lufs_momentary, LufsShortTerm = f.lufs_short_term, LufsIntegrated = f.lufs_integrated, GainReductionDb = f.gain_reduction_db,
                        };
                    }

                    break;
                case KlangLinkMessage.Voices: Data.SetVoices(MemoryMarshal.Cast<byte, NativeVoiceRecord>(payload)); break;
                case KlangLinkMessage.Events:
                    LostEvents += header.Flags;
                    foreach (NativeEvent e in MemoryMarshal.Cast<byte, NativeEvent>(payload)) Data.AddEvent(e, new KlangId(e.track), _now);
                    break;
                case KlangLinkMessage.Paths: Data.SetPaths(MemoryMarshal.Cast<byte, KlangLinkPath>(payload)); break;
                case KlangLinkMessage.Portals: Data.SetPortals(MemoryMarshal.Cast<byte, NativePortalDesc>(payload)); break;
                case KlangLinkMessage.Names: ReadNames(payload); break;
                case KlangLinkMessage.Result:
                    int status = MemoryMarshal.Read<KlangLinkResult>(payload).Status;
                    if (status != KlangAbi.KLANG_STATUS_OK) Refusal = KlangResult.FromNative(status).Error;
                    break;
            }
        }

        private void ReadNames(ReadOnlySpan<byte> payload)
        {
            while (payload.Length >= sizeof(KlangLinkName))
            {
                var name = MemoryMarshal.Read<KlangLinkName>(payload);
                int length = sizeof(KlangLinkName) + name.Bytes;
                if (length > payload.Length) return;
                string text = KlangLinkText.Clean(payload.Slice(sizeof(KlangLinkName), name.Bytes), 192);
                if (name.Kind == KlangLinkNameKind.Engine) _rate = (int)Math.Min(name.Id, 1000000UL);
                if (name.Kind == KlangLinkNameKind.Event && text.Length > 0) Names[name.Id] = text;
                if (name.Kind == KlangLinkNameKind.Snapshot)
                {
                    var id = new KlangId(name.Id);
                    _snapshots[id] = name.Index;
                    if (_waiting.TryGetValue(id, out float weight)) { _waiting.Remove(id); SetSnapshot(id, weight, 0.05f); }
                }

                payload = payload.Slice(length);
            }
        }

        public void Watch(bool on) { if (_watched == on) return; _watched = on; Subscribe(); }

        public void Select(ulong voice) { if (Data.Selected == voice) return; Data.Selected = voice; Data.Paths.Clear(); Subscribe(); }

        private void Subscribe()
        {
            KlangLinkSubscribe wanted = KlangLinkSubscribe.Default;
            wanted.MaxVoices = 128;
            if (!_watched) wanted.Topics &= ~(KlangLinkTopics.Voices | KlangLinkTopics.StageTimes | KlangLinkTopics.Paths | KlangLinkTopics.Portals);
            if (Data.Selected != 0UL) { wanted.SelectedCount = 1; wanted.Selected[0] = Data.Selected; }
            _client.Send(KlangLinkMessage.Subscribe, wanted);
        }

        /// <summary>Before the link reads what has arrived.</summary>
        public void Pump(double now) => _now = now;

        public bool TryReadStats(out KlangEngineStats stats)
        {
            ref readonly NativeTelemetrySnapshot t = ref Data.Telemetry;
            stats = new KlangEngineStats
            {
                RealVoices = (int)Math.Min(t.real_voices, 4096u), VirtualVoices = (int)Math.Min(t.virtual_voices, 4096u), VoicesStolen = (long)t.voices_stolen,
                CommandsRejected = (long)t.commands_rejected, SanitizedSamples = (long)t.sanitized_samples, PcmUnderruns = (long)t.pcm_underruns,
                BlockMicrosLast = t.cpu_us_last, BlockMicrosAverage = t.cpu_us_average, BlockMicrosPeak = t.cpu_us_peak, CpuLoad = t.cpu_load,
                SampleBytes = (long)Data.Stats.media_bytes, SampleRate = _rate, BlockFrames = (int)Math.Min(t.last_render_frames, 65536u),
            };
            return Data.HasStats;
        }

        public bool TryReadMeter(KlangBusKind bus, out KlangBusMeter meter)
        {
            bool fresh = (uint)bus < _meters.Length && _meterAt[(int)bus] > 0.0 && KlangLinkClock.Seconds - _meterAt[(int)bus] < MeterSeconds;
            meter = fresh ? _meters[(int)bus] : default;
            return fresh;
        }

        public int CopyVoices(Span<KlangVoiceInfo> destination)
        {
            int count = Math.Min(destination.Length, Data.VoiceCount);
            for (int i = 0; i < count; i++) destination[i] = LiveData.ToInfo(Data.Voices[i]);
            return count;
        }

        // ---- changes of values ----

        private KlangResult Sent(uint sequence) => sequence != 0u ? KlangResult.Ok : KlangError.EngineNotRunning;

        public void Set(uint param, float value) { if (_client.IsConnected) _client.Set(param, value); }
        public void SetDsp(uint bus, uint slot, in NativeDspParams values) => _client.SetDsp(bus, slot, values);
        public void SetHdr(in NativeHdrConfig config) => _client.Send(KlangLinkMessage.SetHdr, config);

        public void RevertAll()
        {
            _client.ClearPendingParams();
            _waiting.Clear();
            Refusal = KlangError.None;
            _client.Send(KlangLinkMessage.RevertAll, ReadOnlySpan<byte>.Empty);
        }

        /// <summary>Not used for faders: <see cref="StudioOverrides"/> compares whole mixers and sends what differs.</summary>
        public KlangResult SetBusGain(KlangBusKind bus, float decibels, float fadeSeconds = 0.05f)
        {
            Set(KlangAbi.Param(KlangAbi.KLANG_TARGET_BUS, (uint)bus, 0, KlangAbi.KLANG_BUS_P_GAIN), Mathf.Min(4f, KlangMath.DbToGain(decibels)));
            return _client.IsConnected ? KlangResult.Ok : KlangError.EngineNotRunning;
        }

        public KlangResult SetBusMute(KlangBusKind bus, bool muted)
            => Sent(_client.Send(KlangLinkMessage.SetBusFlags, new KlangLinkSetBusFlags { Bus = (uint)bus, Flags = muted ? KlangAbi.KLANG_BUS_FLAG_MUTE : 0u, RampMs = 20f }));

        public KlangResult SetSnapshot(KlangId snapshot, float weight, float fadeSeconds = 0.5f)
        {
            if (!_snapshots.TryGetValue(snapshot, out int index))
            {
                if (_snapshots.Count > 0) return KlangError.UnknownSnapshot;
                _waiting[snapshot] = weight; // the names come with the first ticks
                return KlangResult.Ok;
            }

            var transition = new NativeSnapshotTransition { weight = Mathf.Clamp01(weight), duration_ms = Mathf.Clamp(fadeSeconds * 1000f, 0f, 60000f) };
            return Sent(_client.Send(KlangLinkMessage.ApplySnapshot, new KlangLinkApplySnapshot { Index = (uint)index, Transition = transition }));
        }

        public KlangResult SetGlobalRtpc(KlangRtpcId parameter, float value)
        {
            if (!_client.IsConnected) return KlangError.EngineNotRunning;
            int index = _parameters.IndexOf(parameter);
            if (index < 0)
            {
                if (_parameters.Count == KlangAbi.KLANG_MAX_RTPCS) return KlangError.CapacityExceeded;
                index = _parameters.Count;
                _parameters.Add(parameter);
                _client.NameParameters(_parameters);
            }

            _client.Set(KlangAbi.Param(KlangAbi.KLANG_TARGET_RTPC, 0, 0, (uint)index), value);
            return KlangResult.Ok;
        }

        // ---- not over the link ----

        public KlangResult<KlangHandle> Play(in KlangPlayRequest request) => KlangError.PlatformNotSupported;
        public KlangResult Stop(KlangHandle handle, float fadeSeconds = 0.02f) => KlangError.PlatformNotSupported;
        public KlangResult SetPaused(KlangHandle handle, bool paused) => KlangError.PlatformNotSupported;
        public KlangResult SetMotion(KlangHandle handle, Vector3 position, Vector3 velocity) => KlangError.PlatformNotSupported;
        public KlangResult SetObstruction(KlangHandle handle, in KlangObstruction obstruction) => KlangError.PlatformNotSupported;
        public KlangResult SetRtpc(KlangHandle handle, KlangRtpcId parameter, float value) => KlangError.PlatformNotSupported;
        public KlangResult SetSwitch(KlangHandle handle, KlangId group, KlangId value) => KlangError.PlatformNotSupported;
        public KlangResult SetListener(in KlangListenerPose pose) => KlangError.PlatformNotSupported;
        public KlangResult SetRoom(in KlangAcousticProbeSnapshot room) => KlangError.PlatformNotSupported;
        public bool IsPlaying(KlangHandle handle) => false;
    }
}
