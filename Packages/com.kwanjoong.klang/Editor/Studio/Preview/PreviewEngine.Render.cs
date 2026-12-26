#nullable enable
using System;
using System.Collections.Generic;
using System.Diagnostics;
using Klang.Authoring;
using UnityEngine;

namespace Klang.Editor.Studio
{
    /// <summary>The render half: buses, racks, snapshots, ducking, limiter, meters.</summary>
    internal sealed partial class PreviewEngine
    {
        private sealed class Bus
        {
            public readonly float[] Buffer = new float[BlockFrames * 2];
            public readonly LevelMeter Meter;
            public readonly Dictionary<KlangDsp, PreviewEffect?> Effects = new Dictionary<KlangDsp, PreviewEffect?>();
            /// <summary>Set through <see cref="SetBusGain"/>; null follows the mixer asset.</summary>
            public float? Override;
            public float RuntimeDb, FadePerSecond, LastGain = -1f, DuckDb, HoldSeconds, ReductionDb, LowPassLeft, LowPassRight;
            public bool Muted;
            public int QuietBlocks;
            public Bus(float sampleRate) => Meter = new LevelMeter(sampleRate);
        }

        private struct SnapshotBlend { public KlangSnapshotSO Asset; public float Weight, Target, PerSecond; }

        private readonly Bus?[] _buses = new Bus?[BusCount];
        private readonly List<SnapshotBlend> _blends = new List<SnapshotBlend>();
        private readonly float[] _scratch = new float[BlockFrames], _mono = new float[BlockFrames];
        private readonly KlangReverbDsp _defaultReverb = new KlangReverbDsp();
        private float _limiterGain = 1f, _blockLast, _blockAverage, _blockPeak;
        private int _silentBlocks = 1 << 20;

        /// <summary>Samples rendered since the engine was made.</summary>
        public long Clock { get; private set; }
        public long Underruns { get; set; }

        /// <summary>False once every voice, the music and the effect tails have died away.</summary>
        public bool IsAudible => _silentBlocks < SampleRate / BlockFrames;

        /// <summary>A voice or the music is waiting for its first block.</summary>
        public bool HasWork
        {
            get
            {
                foreach (PreviewVoice? voice in _voices) if (voice != null && !voice.Paused) return true;
                return Music.IsPlaying;
            }
        }

        private void CreateBuses() { for (int i = 0; i < (int)KlangBusKind.FirstCustom; i++) _buses[i] = new Bus(SampleRate); }
        private Bus BusOf(KlangBusKind id) => _buses[(int)id % BusCount] ??= new Bus(SampleRate);

        private static KlangMixerSO.Bus? Authored(KlangMixerSO? mixer, KlangBusKind id)
        {
            if (mixer == null) return null;
            foreach (KlangMixerSO.Bus bus in mixer.buses) if (bus.id == id) return bus;
            return null;
        }

        /// <summary>Renders one block of interleaved stereo. The output never exceeds -0.3 dBFS and never contains NaN.</summary>
        public void RenderBlock(float[] output, int offset)
        {
            long start = Stopwatch.GetTimestamp();
            foreach (Bus? bus in _buses) if (bus != null) Array.Clear(bus.Buffer, 0, bus.Buffer.Length);
            float seconds = BlockFrames / (float)SampleRate;
            float[] send = BusOf(KlangBusKind.ReverbSend).Buffer;

            bool active = Music.Render(BusOf(KlangBusKind.Music).Buffer, BlockFrames);
            for (int i = 0; i < MaxVoices; i++)
            {
                if (!(_voices[i] is { } voice)) continue;
                voice.Clock = Clock;
                voice.Render(_scratch, _mono, BusOf(voice.Bus).Buffer, send, BlockFrames, SampleRate, _listener);
                if (voice.Finished) _voices[i] = null; else active |= !voice.Paused;
            }

            StepSnapshots(seconds);
            for (int id = BusCount - 1; id > 0; id--) if (id != (int)KlangBusKind.ReverbSend && id != (int)KlangBusKind.DelaySend) MixDown((KlangBusKind)id, seconds, send);
            MixDown(KlangBusKind.ReverbSend, seconds, send);
            MixDown(KlangBusKind.DelaySend, seconds, send);
            MixDown(KlangBusKind.Master, seconds, send);
            StepDucking(seconds);

            float[] master = BusOf(KlangBusKind.Master).Buffer;
            Limit(master);
            float peak = 0f;
            for (int i = 0; i < master.Length; i++) { output[offset + i] = master[i]; peak = Mathf.Max(peak, Mathf.Abs(master[i])); }
            if (peak > 0f) BusOf(KlangBusKind.Master).Meter.Add(master, BlockFrames); else BusOf(KlangBusKind.Master).Meter.AddSilence(BlockFrames);
            _silentBlocks = active || peak > 1e-5f ? 0 : Math.Min(_silentBlocks + 1, 1 << 20);
            Clock += BlockFrames;

            _blockLast = (float)((Stopwatch.GetTimestamp() - start) * 1e6 / Stopwatch.Frequency);
            _blockAverage = _blockAverage <= 0f ? _blockLast : Mathf.Lerp(_blockAverage, _blockLast, 0.05f);
            _blockPeak = Mathf.Max(_blockPeak, _blockLast);
        }

        private void MixDown(KlangBusKind id, float seconds, float[] send)
        {
            if (!(_buses[(int)id] is { } bus)) return;
            KlangMixerSO.Bus? authored = Authored(Mixer, id);
            bus.ReductionDb = 0f;
            bool silent = IsZero(bus.Buffer);
            // A rack can still ring after its input stopped; two silent seconds are enough for every delay line in here.
            bus.QuietBlocks = silent ? bus.QuietBlocks + 1 : 0;
            bool asleep = silent && bus.QuietBlocks * BlockFrames > 2 * SampleRate && bus.Meter.BlockPeak < 1e-5f;
            if (authored != null)
            {
                foreach (KlangDsp? slot in authored.rack)
                {
                    if (slot == null || slot.bypass || asleep) continue;
                    if (!bus.Effects.TryGetValue(slot, out PreviewEffect? effect)) bus.Effects[slot] = effect = PreviewEffect.Create(slot);
                    effect?.Process(slot, bus.Buffer, BlockFrames, SampleRate);
                    bus.ReductionDb += effect?.GainReductionDb ?? 0f;
                }
            }
            else if (id == KlangBusKind.ReverbSend && Mixer == null && !asleep)
            {
                if (!bus.Effects.TryGetValue(_defaultReverb, out PreviewEffect? reverb)) bus.Effects[_defaultReverb] = reverb = PreviewEffect.Create(_defaultReverb);
                reverb?.Process(_defaultReverb, bus.Buffer, BlockFrames, SampleRate);
            }

            float target = bus.Override ?? authored?.gainDb ?? 0f, sendDb = authored?.reverbSendDb ?? -80f, lowPass = 20000f;
            if (bus.FadePerSecond > 0f) bus.RuntimeDb = Mathf.MoveTowards(bus.RuntimeDb, target, bus.FadePerSecond * seconds); else bus.RuntimeDb = target;
            float db = bus.RuntimeDb;
            foreach (SnapshotBlend blend in _blends)
                foreach (KlangSnapshotSO.BusOverride o in blend.Asset.overrides)
                {
                    if (o.bus != id) continue;
                    db = Mathf.Lerp(db, o.gainDb, blend.Weight);
                    sendDb = Mathf.Lerp(sendDb, o.reverbSendDb, blend.Weight);
                    if (o.lowPassHz > 0f) lowPass = Mathf.Exp(Mathf.Lerp(Mathf.Log(lowPass), Mathf.Log(Mathf.Clamp(o.lowPassHz, 20f, 20000f)), blend.Weight));
                }

            float gain = bus.Muted ? 0f : PreviewMath.ToLinear(db + bus.DuckDb), from = bus.LastGain < 0f ? gain : bus.LastGain;
            bus.LastGain = gain;
            if (IsZero(bus.Buffer))
            {
                bus.LowPassLeft = bus.LowPassRight = 0f;
                if (id != KlangBusKind.Master) bus.Meter.AddSilence(BlockFrames);
                return;
            }
            float pole = lowPass >= 19999f ? 0f : Mathf.Exp(-2f * Mathf.PI * lowPass / SampleRate);
            float[] parent = BusOf(authored != null && authored.parent != id ? authored.parent : KlangBusKind.Master).Buffer;
            float sendGain = id == KlangBusKind.ReverbSend || id == KlangBusKind.DelaySend || id == KlangBusKind.Master ? 0f : PreviewMath.ToLinear(sendDb);
            for (int i = 0; i < BlockFrames; i++)
            {
                float g = Mathf.Lerp(from, gain, i / (float)BlockFrames);
                bus.LowPassLeft = bus.Buffer[i * 2] + (bus.LowPassLeft - bus.Buffer[i * 2]) * pole;
                bus.LowPassRight = bus.Buffer[i * 2 + 1] + (bus.LowPassRight - bus.Buffer[i * 2 + 1]) * pole;
                float l = bus.LowPassLeft * g, r = bus.LowPassRight * g;
                bus.Buffer[i * 2] = l; bus.Buffer[i * 2 + 1] = r;
                if (id == KlangBusKind.Master) continue;
                parent[i * 2] += l; parent[i * 2 + 1] += r;
                send[i * 2] += l * sendGain; send[i * 2 + 1] += r * sendGain;
            }
            if (id != KlangBusKind.Master) bus.Meter.Add(bus.Buffer, BlockFrames);
        }

        private static bool IsZero(float[] buffer)
        {
            foreach (float sample in buffer) if (sample != 0f) return false;
            return true;
        }

        private void Limit(float[] master)
        {
            const float ceiling = 0.966f; // -0.3 dBFS
            float release = 1f - Mathf.Exp(-1f / (0.08f * SampleRate));
            for (int i = 0; i < BlockFrames; i++)
            {
                float l = master[i * 2], r = master[i * 2 + 1];
                if (float.IsNaN(l) || float.IsInfinity(l)) { l = 0f; Sanitized++; }
                if (float.IsNaN(r) || float.IsInfinity(r)) { r = 0f; Sanitized++; }
                float peak = Mathf.Max(Mathf.Abs(l), Mathf.Abs(r)), needed = peak > ceiling ? ceiling / peak : 1f;
                _limiterGain = needed < _limiterGain ? needed : _limiterGain + (1f - _limiterGain) * release;
                if (_limiterGain > needed) _limiterGain = needed;
                master[i * 2] = l * _limiterGain; master[i * 2 + 1] = r * _limiterGain;
            }
            BusOf(KlangBusKind.Master).ReductionDb += -PreviewMath.ToDb(_limiterGain);
        }

        private long Sanitized { get; set; }

        private void StepDucking(float seconds)
        {
            if (Mixer == null) return;
            foreach (KlangMixerSO.DuckRule rule in Mixer.ducking)
            {
                Bus target = BusOf(rule.target);
                bool loud = PreviewMath.ToDb(BusOf(rule.trigger).Meter.BlockPeak) > rule.thresholdDb;
                if (loud) target.HoldSeconds = rule.holdMs * 0.001f; else target.HoldSeconds -= seconds;
                float goal = target.HoldSeconds > 0f ? rule.depthDb : 0f;
                float time = Mathf.Max(0.001f, (goal < target.DuckDb ? rule.attackMs : rule.releaseMs) * 0.001f);
                target.DuckDb = Mathf.MoveTowards(target.DuckDb, goal, Mathf.Abs(rule.depthDb) / time * seconds);
            }
        }

        private void StepSnapshots(float seconds)
        {
            for (int i = _blends.Count - 1; i >= 0; i--)
            {
                SnapshotBlend blend = _blends[i];
                blend.Weight = Mathf.MoveTowards(blend.Weight, blend.Target, blend.PerSecond * seconds);
                if (blend.Asset == null || blend.Weight <= 0f && blend.Target <= 0f) _blends.RemoveAt(i); else _blends[i] = blend;
            }
        }

        // ---- IKlangMixer ----

        public KlangResult SetBusGain(KlangBusKind bus, float decibels, float fadeSeconds = 0.05f)
        {
            if ((int)bus >= BusCount) return KlangError.UnknownBus;
            if (float.IsNaN(decibels) || float.IsInfinity(decibels)) return KlangError.NotFinite;
            Bus target = BusOf(bus);
            target.Override = decibels;
            target.FadePerSecond = fadeSeconds > 0f ? Mathf.Abs(decibels - target.RuntimeDb) / fadeSeconds : 0f;
            return KlangResult.Ok;
        }

        public KlangResult SetBusMute(KlangBusKind bus, bool muted)
        {
            if ((int)bus >= BusCount) return KlangError.UnknownBus;
            BusOf(bus).Muted = muted;
            return KlangResult.Ok;
        }

        public KlangResult SetSnapshot(KlangId snapshot, float weight, float fadeSeconds = 0.5f)
        {
            if (!_snapshots.TryGetValue(snapshot.Value, out KlangSnapshotSO? asset) || asset == null) return KlangError.UnknownSnapshot;
            int index = _blends.FindIndex(b => b.Asset == asset);
            SnapshotBlend blend = index >= 0 ? _blends[index] : new SnapshotBlend { Asset = asset };
            blend.Target = Mathf.Clamp01(weight);
            if (fadeSeconds <= 0f) blend.Weight = blend.Target;
            blend.PerSecond = Mathf.Abs(blend.Target - blend.Weight) / Mathf.Max(0.001f, fadeSeconds);
            if (index >= 0) _blends[index] = blend; else _blends.Add(blend);
            _blends.Sort(static (a, b) => a.Asset.priority.CompareTo(b.Asset.priority));
            return KlangResult.Ok;
        }

        public bool TryReadMeter(KlangBusKind bus, out KlangBusMeter meter)
        {
            meter = default;
            if ((int)bus >= BusCount || !(_buses[(int)bus] is { } source)) return false;
            meter = source.Meter.Read();
            meter.GainReductionDb = source.ReductionDb - source.DuckDb;
            return true;
        }

        // ---- IKlangTelemetry ----

        public bool TryReadStats(out KlangEngineStats stats)
        {
            int real = 0, silent = 0;
            foreach (PreviewVoice? voice in _voices) if (voice != null) { if (voice.Paused || voice.Audibility < 1e-4f) silent++; else real++; }
            stats = new KlangEngineStats
            {
                RealVoices = real, VirtualVoices = silent, VoicesStolen = _stolen, CommandsRejected = _rejected, SanitizedSamples = Sanitized, PcmUnderruns = Underruns,
                BlockMicrosLast = _blockLast, BlockMicrosAverage = _blockAverage, BlockMicrosPeak = _blockPeak, CpuLoad = _blockAverage / (BlockFrames * 1e6f / SampleRate),
                SampleBytes = PreviewClip.CachedBytes, SampleRate = SampleRate, BlockFrames = BlockFrames, Output = KlangOutputKind.Offline,
            };
            return !_disposed;
        }

        public int CopyVoices(Span<KlangVoiceInfo> destination)
        {
            int count = 0;
            foreach (PreviewVoice? voice in _voices)
            {
                if (voice == null || count >= destination.Length) continue;
                destination[count++] = new KlangVoiceInfo
                {
                    Handle = voice.Handle, Event = voice.Event, Position = voice.Position, Audibility = voice.Audibility,
                    Occlusion = voice.Obstruction.Occlusion, Bus = voice.Bus, IsVirtual = (byte)(voice.Paused || voice.Audibility < 1e-4f ? 1 : 0),
                };
            }
            // Loudest first; an insertion sort is enough for 64.
            for (int i = 1; i < count; i++)
            {
                KlangVoiceInfo info = destination[i];
                int j = i - 1;
                for (; j >= 0 && destination[j].Audibility < info.Audibility; j--) destination[j + 1] = destination[j];
                destination[j + 1] = info;
            }
            return count;
        }
    }

    /// <summary>Peak and RMS since the last read, and K-weighted loudness after ITU-R BS.1770 (integrated value without gating).</summary>
    internal sealed class LevelMeter
    {
        private const int HopsMomentary = 4, HopsShort = 30;
        private readonly int _hop;
        private readonly float[] _hops = new float[HopsShort];
        private Biquad _shelfL, _shelfR, _highL, _highR;
        private float _peakL, _peakR, _trueL, _trueR, _hopEnergy, _l1, _l2, _l3, _r1, _r2, _r3;
        private double _sumL, _sumR, _total;
        private long _count, _totalHops;
        private int _hopFill, _hopIndex;
        private KlangBusMeter _last;

        public LevelMeter(float sampleRate)
        {
            _hop = (int)(sampleRate * 0.1f);
            Biquad.KWeighting(sampleRate, out _shelfL, out _highL);
            _shelfR = _shelfL; _highR = _highL;
        }

        public float BlockPeak { get; private set; }

        public void Add(float[] stereo, int frames)
        {
            float block = 0f;
            for (int i = 0; i < frames; i++)
            {
                float l = stereo[i * 2], r = stereo[i * 2 + 1], al = Mathf.Abs(l), ar = Mathf.Abs(r);
                _peakL = Mathf.Max(_peakL, al); _peakR = Mathf.Max(_peakR, ar);
                block = Mathf.Max(block, Mathf.Max(al, ar));
                // Cubic midpoint between samples: an estimate of the inter-sample peak, not a certified true-peak meter.
                _trueL = Mathf.Max(_trueL, Mathf.Abs((-_l3 + 9f * _l2 + 9f * _l1 - l) / 16f)); _l3 = _l2; _l2 = _l1; _l1 = l;
                _trueR = Mathf.Max(_trueR, Mathf.Abs((-_r3 + 9f * _r2 + 9f * _r1 - r) / 16f)); _r3 = _r2; _r2 = _r1; _r1 = r;
                _sumL += l * l; _sumR += r * r;
                float kl = _highL.Process(_shelfL.Process(l)), kr = _highR.Process(_shelfR.Process(r));
                _hopEnergy += kl * kl + kr * kr;
                if (++_hopFill < _hop) continue;
                float energy = _hopEnergy / _hop;
                _hops[_hopIndex] = energy; _hopIndex = (_hopIndex + 1) % HopsShort;
                if (energy > 1e-7f) { _total += energy; _totalHops++; }
                _hopEnergy = 0f; _hopFill = 0;
            }
            _shelfL.Flush(); _shelfR.Flush(); _highL.Flush(); _highR.Flush();
            _count += frames;
            BlockPeak = block;
        }

        /// <summary>Like <see cref="Add"/> with zeros, without running the filters.</summary>
        public void AddSilence(int frames)
        {
            BlockPeak = 0f;
            _count += frames;
            _hopFill += frames;
            if (_hopFill < _hop) return;
            _hops[_hopIndex] = _hopEnergy / _hop; _hopIndex = (_hopIndex + 1) % HopsShort;
            _hopEnergy = 0f; _hopFill = 0;
        }

        public KlangBusMeter Read()
        {
            if (_count == 0) return _last;
            _last = new KlangBusMeter
            {
                PeakL = _peakL, PeakR = _peakR, TruePeakL = Mathf.Max(_peakL, _trueL), TruePeakR = Mathf.Max(_peakR, _trueR),
                RmsL = Mathf.Sqrt((float)(_sumL / _count)), RmsR = Mathf.Sqrt((float)(_sumR / _count)),
                LufsMomentary = Loudness(HopsMomentary), LufsShortTerm = Loudness(HopsShort), LufsIntegrated = ToLufs(_totalHops > 0 ? (float)(_total / _totalHops) : 0f),
            };
            _peakL = _peakR = _trueL = _trueR = 0f; _sumL = _sumR = 0; _count = 0;
            return _last;
        }

        private float Loudness(int hops)
        {
            float sum = 0f;
            for (int i = 1; i <= hops; i++) sum += _hops[(_hopIndex - i + HopsShort) % HopsShort];
            return ToLufs(sum / hops);
        }

        private static float ToLufs(float energy) => energy > 1e-14f ? Mathf.Max(PreviewMath.SilenceDb, -0.691f + 10f * Mathf.Log10(energy)) : PreviewMath.SilenceDb;
    }
}
