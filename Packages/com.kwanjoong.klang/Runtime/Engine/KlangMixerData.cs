#nullable enable
using System.Collections.Generic;
using Klang.Authoring;
using Klang.Native;
using UnityEngine;
using static Klang.Native.KlangAbi;

namespace Klang
{
    internal struct KlangDspSlot { internal uint Bus, Slot; internal NativeDspParams Values; }

    internal sealed class KlangSnapshotData
    {
        internal KlangId Id;
        internal int Priority;
        internal uint BusMask;
        internal float FadeIn, FadeOut;
        internal NativeParamValue[] Values = System.Array.Empty<NativeParamValue>();
        internal float Weight, Applied; // requested, and after higher priorities took their share
        internal float FadeMs;
        internal bool Dirty;
    }

    /// <summary>The mixer asset as plain calls: parents, gains, sends and racks, plus the buses Klang adds itself.</summary>
    internal sealed unsafe class KlangMixerData
    {
        /// <summary>Voice colours are racks, and a voice has none of its own, so each colour gets a bus below Voice.</summary>
        internal const uint WalkieTalkieBus = 30, TinCanBus = 31;

        internal uint Known = 0xFFu; // the eight built-in buses
        internal readonly uint[] Parents = new uint[KLANG_MAX_BUSES];
        internal readonly float[] GainDb = new float[KLANG_MAX_BUSES], ReverbSendDb = new float[KLANG_MAX_BUSES];
        internal readonly List<KlangDspSlot> Racks = new List<KlangDspSlot>();
        internal readonly List<KlangSnapshotData> Snapshots = new List<KlangSnapshotData>();
        internal bool HasVoiceColours;

        private readonly KlangBackend _api;
        private readonly uint[] _slots = new uint[KLANG_MAX_BUSES];

        internal KlangMixerData(KlangMixerSO? mixer, List<KlangSnapshotSO>? snapshots, KlangBackend api)
        {
            _api = api;
            for (int i = 0; i < ReverbSendDb.Length; i++) ReverbSendDb[i] = KlangMath.SilenceDb;
            bool reverb = false, delay = false;
            if (mixer != null)
            {
                foreach (KlangMixerSO.Bus bus in mixer.buses)
                {
                    uint id = (uint)bus.id;
                    if (id >= KLANG_MAX_BUSES) { KlangLog.Content("bus '" + bus.name + "' has an id above 31.", mixer); continue; }
                    Known |= 1u << (int)id;
                    Parents[id] = id == 0 ? 0 : (uint)bus.parent;
                    GainDb[id] = bus.gainDb;
                    if (id != KLANG_BUS_REVERB_SEND) ReverbSendDb[id] = bus.reverbSendDb;
                    foreach (KlangDsp? dsp in bus.rack)
                    {
                        if (dsp == null) continue;
                        reverb |= id == KLANG_BUS_REVERB_SEND && dsp is KlangReverbDsp;
                        delay |= id == KLANG_BUS_DELAY_SEND && dsp is KlangDelayDsp;
                        Add(id, Convert(dsp), mixer);
                    }
                }

                foreach (KlangMixerSO.DuckRule rule in mixer.ducking) Add((uint)rule.target, Ducker(rule), mixer);
            }

            // Sends without a return would be silent.
            if (!reverb) Add(KLANG_BUS_REVERB_SEND, Convert(new KlangReverbDsp { wetDb = 0f }), null);
            if (!delay) Add(KLANG_BUS_DELAY_SEND, Convert(new KlangDelayDsp { wetDb = 0f }), null);
            AddVoiceColours();
            if (snapshots != null) foreach (KlangSnapshotSO? snapshot in snapshots) if (snapshot != null) AddSnapshot(snapshot);
        }

        private bool Add(uint bus, NativeDspParams values, Object? context)
        {
            if (bus >= KLANG_MAX_BUSES) return false;
            if (_slots[bus] >= KLANG_MAX_DSP_SLOTS) { KlangLog.Content("bus " + bus + " needs more than " + KLANG_MAX_DSP_SLOTS + " rack slots; the rest is dropped.", context); return false; }
            Racks.Add(new KlangDspSlot { Bus = bus, Slot = _slots[bus]++, Values = values });
            return true;
        }

        private NativeDspParams Default(uint kind)
        {
            NativeDspParams values;
            _api.DspDefault(kind, &values);
            return values;
        }

        private NativeDspParams Convert(KlangDsp dsp)
        {
            NativeDspParams v;
            switch (dsp)
            {
                case KlangEqDsp eq:
                    v = Default(KLANG_DSP_EQ4);
                    v.mode = 0;
                    for (int i = 0; i < Mathf.Min(4, eq.bands.Count); i++)
                    {
                        KlangEqDsp.Band band = eq.bands[i];
                        SetBand(ref v, i, Shape(band.shape), Mathf.Clamp(band.frequencyHz, 10f, 20000f), band.gainDb, band.q > 0f ? band.q : 0.707f);
                    }

                    break;
                case KlangCompressorDsp c:
                    v = Default(KLANG_DSP_COMPRESSOR);
                    v.p[KLANG_COMP_P_THRESHOLD_DB] = c.thresholdDb;
                    v.p[KLANG_COMP_P_RATIO] = Mathf.Max(1f, c.ratio);
                    v.p[KLANG_COMP_P_KNEE_DB] = Mathf.Max(0f, c.kneeDb);
                    v.p[KLANG_COMP_P_ATTACK_MS] = Mathf.Max(0.05f, c.attackMs);
                    v.p[KLANG_COMP_P_RELEASE_MS] = Mathf.Max(1f, c.releaseMs);
                    v.p[KLANG_COMP_P_MAKEUP_DB] = c.makeupDb;
                    break;
                case KlangReverbDsp r:
                    v = Default(KLANG_DSP_REVERB);
                    v.p[KLANG_REVERB_P_RT60_S] = Mathf.Clamp(r.decaySeconds, 0.1f, 12f);
                    v.p[KLANG_REVERB_P_PRE_DELAY_MS] = Mathf.Clamp(r.preDelayMs, 0f, 250f);
                    v.p[KLANG_REVERB_P_HF_RATIO] = Mathf.Lerp(1f, 0.1f, r.damping);
                    v.wet = KlangMath.DbToGain(r.wetDb);
                    if (r.followRoom) v.flags |= KLANG_DSP_FLAG_FOLLOW_ACOUSTICS;
                    break;
                case KlangDelayDsp d:
                    v = Default(KLANG_DSP_DELAY);
                    v.p[KLANG_DELAY_P_TIME_L_MS] = v.p[KLANG_DELAY_P_TIME_R_MS] = Mathf.Clamp(d.timeMs, 1f, 2000f);
                    v.p[KLANG_DELAY_P_FEEDBACK] = Mathf.Clamp(d.feedback, 0f, 0.98f);
                    // Synced, the time counts as at 120 BPM: 250 ms is an eighth. Rounded to sixteenths.
                    v.p[KLANG_DELAY_P_SYNC_BEATS] = d.syncToMusic ? Mathf.Max(0.25f, Mathf.Round(d.timeMs / 125f) * 0.25f) : 0f;
                    v.wet = KlangMath.DbToGain(d.wetDb);
                    break;
                case KlangSaturatorDsp s:
                    v = Default(KLANG_DSP_SATURATOR);
                    v.p[KLANG_SAT_P_DRIVE_DB] = s.driveDb;
                    v.p[KLANG_SAT_P_OUTPUT_DB] = s.outputDb;
                    v.p[KLANG_SAT_P_TONE_HZ] = Mathf.Clamp(s.toneHz, 200f, 20000f);
                    break;
                case KlangRadioDsp r:
                    v = Radio(r.lowCutHz, r.highCutHz, Mathf.Clamp01(r.drive) * 24f, r.noiseDb);
                    break;
                default:
                    v = Default(KLANG_DSP_NONE);
                    break;
            }

            if (dsp.bypass) v.flags |= KLANG_DSP_FLAG_BYPASS;
            return v;
        }

        private static uint Shape(KlangEqDsp.Shape shape)
        {
            switch (shape)
            {
                case KlangEqDsp.Shape.LowShelf: return KLANG_EQ_BAND_LOW_SHELF;
                case KlangEqDsp.Shape.HighShelf: return KLANG_EQ_BAND_HIGH_SHELF;
                case KlangEqDsp.Shape.LowPass: return KLANG_EQ_BAND_LOWPASS;
                case KlangEqDsp.Shape.HighPass: return KLANG_EQ_BAND_HIGHPASS;
                default: return KLANG_EQ_BAND_PEAK;
            }
        }

        private static void SetBand(ref NativeDspParams v, int band, uint type, float frequency, float gainDb, float q)
        {
            uint at = (uint)band * KLANG_EQ_P_STRIDE;
            v.mode |= type << (band * 8);
            v.p[at + KLANG_EQ_P_FREQ_HZ] = frequency;
            v.p[at + KLANG_EQ_P_GAIN_DB] = gainDb;
            v.p[at + KLANG_EQ_P_Q] = q;
        }

        private NativeDspParams Radio(float low, float high, float driveDb, float noiseDb)
        {
            NativeDspParams v = Default(KLANG_DSP_RADIO);
            v.p[KLANG_RADIO_P_LOW_HZ] = Mathf.Clamp(low, 20f, 10000f);
            v.p[KLANG_RADIO_P_HIGH_HZ] = Mathf.Clamp(high, 200f, 20000f);
            v.p[KLANG_RADIO_P_DRIVE_DB] = driveDb;
            v.p[KLANG_RADIO_P_NOISE_DB] = noiseDb;
            return v;
        }

        private NativeDspParams Ducker(KlangMixerSO.DuckRule rule)
        {
            NativeDspParams v = Default(KLANG_DSP_DUCKER);
            v.key_bus = (uint)rule.trigger;
            v.p[KLANG_DUCK_P_THRESHOLD_DB] = rule.thresholdDb;
            v.p[KLANG_DUCK_P_DUCK_DB] = Mathf.Min(0f, rule.depthDb);
            v.p[KLANG_DUCK_P_ATTACK_MS] = Mathf.Max(0.05f, rule.attackMs);
            v.p[KLANG_DUCK_P_HOLD_MS] = Mathf.Max(0f, rule.holdMs);
            v.p[KLANG_DUCK_P_RELEASE_MS] = Mathf.Max(1f, rule.releaseMs);
            return v;
        }

        /// <summary>SPEC_02 section 4: band-pass with soft drive, and a small resonant can.</summary>
        private void AddVoiceColours()
        {
            const uint both = (1u << (int)WalkieTalkieBus) | (1u << (int)TinCanBus);
            if ((Known & both) != 0) return; // the project uses these buses, so streams stay clean
            HasVoiceColours = true;
            Known |= both;
            Parents[WalkieTalkieBus] = Parents[TinCanBus] = KLANG_BUS_VOICE;
            Add(WalkieTalkieBus, Radio(300f, 3400f, 6f, -60f), null);
            NativeDspParams can = Default(KLANG_DSP_EQ4);
            can.mode = 0;
            SetBand(ref can, 0, KLANG_EQ_BAND_HIGHPASS, 200f, 0f, 0.707f);
            SetBand(ref can, 1, KLANG_EQ_BAND_PEAK, 950f, 6f, 4f);
            SetBand(ref can, 2, KLANG_EQ_BAND_PEAK, 2150f, 3f, 6f);
            SetBand(ref can, 3, KLANG_EQ_BAND_LOWPASS, 5000f, 0f, 0.707f);
            Add(TinCanBus, can, null);
        }

        private void AddSnapshot(KlangSnapshotSO asset)
        {
            if (Snapshots.Count == KLANG_MAX_SNAPSHOTS) { KlangLog.Content("more than " + KLANG_MAX_SNAPSHOTS + " snapshots; '" + asset.Key + "' is ignored.", asset); return; }
            var data = new KlangSnapshotData { Id = asset.Id, Priority = asset.priority, FadeIn = asset.fadeInSeconds, FadeOut = asset.fadeOutSeconds };
            var values = new List<NativeParamValue>();
            foreach (KlangSnapshotSO.BusOverride change in asset.overrides)
            {
                uint bus = (uint)change.bus;
                if (bus >= KLANG_MAX_BUSES || (Known & (1u << (int)bus)) == 0) continue;
                data.BusMask |= 1u << (int)bus;
                values.Add(new NativeParamValue { param = Param(KLANG_TARGET_BUS, bus, 0, KLANG_BUS_P_GAIN), value = KlangMath.DbToGain(change.gainDb) });
                // A send address names its destination in the slot field.
                if (bus != KLANG_BUS_REVERB_SEND) values.Add(new NativeParamValue { param = Param(KLANG_TARGET_SEND, bus, KLANG_BUS_REVERB_SEND, 0), value = KlangMath.DbToGain(change.reverbSendDb) });
                if (change.lowPassHz > 0f && change.lowPassHz < 20000f && FilterSlot(bus, asset) is { } slot)
                {
                    values.Add(new NativeParamValue { param = Param(KLANG_TARGET_DSP, bus, slot, KLANG_EQ_P_FREQ_HZ), value = Mathf.Max(20f, change.lowPassHz) });
                }
            }

            data.Values = values.ToArray();
            Snapshots.Add(data);
        }

        private readonly Dictionary<uint, uint> _filters = new Dictionary<uint, uint>();

        /// <summary>A bus has no filter of its own, so the first snapshot that needs one adds an open low-pass to the rack.</summary>
        private uint? FilterSlot(uint bus, KlangSnapshotSO context)
        {
            if (_filters.TryGetValue(bus, out uint slot)) return slot;
            NativeDspParams open = Default(KLANG_DSP_EQ4);
            open.mode = 0;
            SetBand(ref open, 0, KLANG_EQ_BAND_LOWPASS, 20000f, 0f, 0.707f);
            if (!Add(bus, open, context)) return null;
            return _filters[bus] = _slots[bus] - 1;
        }
    }
}
