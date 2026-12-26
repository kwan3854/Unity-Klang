#nullable enable
#pragma warning disable UAC0009 // Unity 7 has no DEVELOPMENT_BUILD: there UNITY_ENABLE_CHECKS decides
using System;
using Klang.Native;
using UnityEngine;

namespace Klang
{
    public sealed unsafe partial class KlangEngine
    {
        private readonly KlangPercentiles _cpu = new KlangPercentiles();
        private readonly KlangBusMeter[] _meters = new KlangBusMeter[KlangAbi.KLANG_MAX_BUSES];
        private readonly ulong[] _meterTimes = new ulong[KlangAbi.KLANG_MAX_BUSES];
        private NativeTelemetrySnapshot _telemetry;
        private ulong _renderCalls;
        private long _nativeBytes;
        private int _blockFrames;

        /// <summary>
        /// Music callbacks, on the main thread, from <see cref="Update"/>. A handler that throws is logged and does not stop
        /// the others. For sample-exact starts use <see cref="KlangQuantize"/> instead.
        /// </summary>
        public event Action<KlangBeat>? Beat, Bar;

        /// <summary>
        /// Collects what the audio thread reported since the last call: voice ends, beats, meters, levels and load.
        /// <see cref="Update"/> does this once per frame.
        /// </summary>
        public void PollTelemetry()
        {
            if (_engine == 0UL) return;
            UpdateNative();
            fixed (NativeTelemetrySnapshot* snapshot = &_telemetry) _api.Telemetry(_engine, snapshot);
            if (_telemetry.last_render_frames > 0) _blockFrames = (int)_telemetry.last_render_frames;
            if (_telemetry.render_calls != _renderCalls && _telemetry.cpu_us_last > 0f) _cpu.Add(_telemetry.cpu_us_last);
            _renderCalls = _telemetry.render_calls;
            PollEvents();
            PollMeters();
            PollEnvelopes();
            if (_engine != 0UL) WatchMusicEnd();
        }

        /// <summary>klang_engine_update. In a development build LiveLink may change something first, and the call is timed.</summary>
        private void UpdateNative()
        {
#if DEVELOPMENT_BUILD || UNITY_ENABLE_CHECKS || UNITY_EDITOR
            LiveTap?.BeforeUpdate(this);
            if ((_liveSent & KlangAbi.KLANG_LIVE_FLAG_STAGES) != 0)
            {
                long started = System.Diagnostics.Stopwatch.GetTimestamp();
                _api.Update(_engine);
                _updateMicros = (float)((System.Diagnostics.Stopwatch.GetTimestamp() - started) * 1e6 / System.Diagnostics.Stopwatch.Frequency);
                return;
            }
#endif
            _api.Update(_engine);
        }

        private void PollEvents()
        {
            // The ring holds 2048; more than that per frame can only be new arrivals.
            for (int batch = 0; batch < 8 && _engine != 0UL; batch++)
            {
                if (_api.PollEvents(_engine, _scratch.Events, KlangScratch.EventCapacity, out uint count) != KlangAbi.KLANG_STATUS_OK) return;
#if DEVELOPMENT_BUILD || UNITY_ENABLE_CHECKS || UNITY_EDITOR
                if (count > 0) LiveTap?.OnEvents(this, _scratch.Events, count);
#endif
                for (uint i = 0; i < count; i++)
                {
                    NativeEvent e = _scratch.Events[i];
                    switch (e.kind)
                    {
                        case KlangAbi.KLANG_EVENT_VOICE_ENDED:
                            OnVoiceEnded(new KlangHandle(e.user_data), e.voice);
                            break;
                        case KlangAbi.KLANG_EVENT_VOICE_STARTED:
                            if (Resolve(new KlangHandle(e.user_data), out int index) == KlangError.None && _instances[index].Kind == KlangInstanceKind.Stinger) OnStingerStarted(index);
                            break;
                        case KlangAbi.KLANG_EVENT_MUSIC_TRANSITION:
                            OnMusicTransition(e);
                            break;
                        case KlangAbi.KLANG_EVENT_MUSIC_BAR:
                            OnMusicBar(e);
                            Raise(Bar, e);
                            Raise(Beat, e); // the first beat of the bar
                            break;
                        case KlangAbi.KLANG_EVENT_MUSIC_BEAT:
                            Raise(Beat, e);
                            break;
                        case KlangAbi.KLANG_EVENT_INSTANCE_ENDED: OnInstanceEnded(e); break;
                        case KlangAbi.KLANG_EVENT_CLIP_READY: OnClipReady(e); break;
                        case KlangAbi.KLANG_EVENT_CLIP_RELEASED: OnClipReleased(e); break;
                        case KlangAbi.KLANG_EVENT_STREAM_UNDERRUN: OnStreamUnderrun(e); break;
                    }

                    if (_engine == 0UL) return; // a handler disposed the engine
                }

                if (count < KlangScratch.EventCapacity) return;
            }
        }

        private void Raise(Action<KlangBeat>? handlers, in NativeEvent e)
        {
            if (handlers == null) return;
            KlangId segment = _music != null && _segment >= 0 ? _music.Segments[_segment].Id : default;
            try { handlers(new KlangBeat(segment, (int)e.bar, (int)e.beat, (long)e.sample_time)); }
            catch (Exception exception) { Debug.LogException(exception); }
        }

        private void PollMeters()
        {
            if (_engine == 0UL || _api.ReadMeters(_engine, _scratch.Meters, KlangAbi.KLANG_MAX_BUSES, out uint count) != KlangAbi.KLANG_STATUS_OK) return;
            for (uint i = 0; i < count; i++)
            {
                NativeMeterFrame* frame = _scratch.Meters + i;
                if (frame->bus >= KlangAbi.KLANG_MAX_BUSES) continue;
                _meterTimes[frame->bus] = Math.Max(1UL, frame->sample_time);
                _meters[frame->bus] = new KlangBusMeter
                {
                    PeakL = frame->peak_l, PeakR = frame->peak_r, RmsL = frame->rms_l, RmsR = frame->rms_r, TruePeakL = frame->true_peak_l, TruePeakR = frame->true_peak_r,
                    LufsMomentary = frame->lufs_momentary, LufsShortTerm = frame->lufs_short_term, LufsIntegrated = frame->lufs_integrated, GainReductionDb = frame->gain_reduction_db,
                };
            }
        }

        /// <summary>The newest meter frame of a bus. False while the bus has none, for example because nothing plays on it.</summary>
        public bool TryReadMeter(KlangBusKind bus, out KlangBusMeter meter)
        {
            meter = default;
            if (_engine == 0UL || (uint)bus >= KlangAbi.KLANG_MAX_BUSES) return false;
            ulong time = _meterTimes[(int)bus];
            // A bus that fell silent stops reporting; do not show its last peak forever.
            if (time == 0UL || (_clock > time && _clock - time > (ulong)_sampleRate / 2UL)) return false;
            meter = _meters[(int)bus];
            return true;
        }

        public bool TryReadStats(out KlangEngineStats stats)
        {
            stats = default;
            if (_engine == 0UL) return false;
            KlangOutputKind output = _output != null ? _output.Kind : IsRealtime ? KlangOutputKind.None : KlangOutputKind.Offline;
            stats = new KlangEngineStats
            {
                RealVoices = (int)_telemetry.real_voices, VirtualVoices = (int)_telemetry.virtual_voices, VoicesStolen = (long)_telemetry.voices_stolen,
                CommandsRejected = (long)_telemetry.commands_rejected, SanitizedSamples = (long)_telemetry.sanitized_samples, PcmUnderruns = (long)_telemetry.pcm_underruns,
                BlockMicrosLast = _telemetry.cpu_us_last, BlockMicrosAverage = _telemetry.cpu_us_average, BlockMicrosPeak = _telemetry.cpu_us_peak, CpuLoad = _telemetry.cpu_load,
                NativeBytes = _nativeBytes, SampleBytes = _clips.Bytes, SampleRate = _sampleRate, BlockFrames = _blockFrames, Output = output,
                // The filter attaches the audio thread by itself. For the effect, any other script may have done it: unknown.
                AudioThreadAttached = (byte)(output == KlangOutputKind.ManagedFilter ? 2 : 0),
            };
            return true;
        }

        /// <summary>Percentiles of the render time, one sample per frame. False until something was rendered.</summary>
        public bool TryReadCpu(out KlangCpuStats stats) => _cpu.TryRead(out stats);

        public int CopyVoices(Span<KlangVoiceInfo> destination)
        {
            if (_engine == 0UL || destination.IsEmpty) return 0;
            int count = 0;
            for (int a = 0; a < _activeCount; a++)
            {
                int index = _active[a];
                ref KlangInstance instance = ref _instances[index];
                if (instance.FirstVoice < 0) continue;
                float loudest = 0f;
                bool isVirtual = true;
                for (int slot = instance.FirstVoice; slot >= 0; slot = _voices[slot].Next)
                {
                    NativeVoiceState state;
                    if (_api.VoiceState(_engine, _voices[slot].Id, &state) != KlangAbi.KLANG_STATUS_OK) continue;
                    loudest = Math.Max(loudest, state.audibility_db <= -144f ? 0f : MathF.Pow(10f, state.audibility_db * 0.05f));
                    isVirtual &= state.state != KlangAbi.KLANG_VOICE_STATE_REAL;
                }

                // Insertion into the part that is already in order; the quietest falls off the end.
                int at = count;
                while (at > 0 && destination[at - 1].Audibility < loudest) at--;
                if (at >= destination.Length) continue;
                if (count < destination.Length) count++;
                for (int i = count - 1; i > at; i--) destination[i] = destination[i - 1];
                destination[at] = new KlangVoiceInfo
                {
                    Handle = HandleOf(index), Event = instance.Event != null ? instance.Event.Id : instance.Id, Position = instance.Position, Audibility = loudest,
                    Occlusion = instance.Obstruction.Occlusion, Bus = instance.Bus, IsVirtual = (byte)(isVirtual ? 1 : 0),
                };
            }

            return count;
        }
    }
}
