#nullable enable
using System.Collections.Generic;
using Klang.Authoring;
using Klang.Native;
using UnityEngine;
using static Klang.Native.KlangAbi;

namespace Klang
{
    internal struct KlangDspSlot { internal uint Bus, Slot; internal NativeDspParams Values; }

    /// <summary>Where the engine read a snapshot from. Live editing replaces one without touching the others.</summary>
    internal readonly struct KlangSnapshotRow
    {
        internal readonly KlangCompiledBank Bank;
        internal readonly int Row;
        internal KlangSnapshotRow(KlangCompiledBank bank, int row) { Bank = bank; Row = row; }
        internal KlangId Id => Bank.Snapshots[Row].Id;
    }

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

    /// <summary>The compiled mixer as plain calls: parents, gains, sends and racks, plus the buses Klang adds itself.</summary>
    internal sealed unsafe class KlangMixerData
    {
        /// <summary>Voice colours are racks, and a voice has none of its own, so each colour gets a bus below Voice.</summary>
        internal const uint WalkieTalkieBus = 30, TinCanBus = 31;

        internal uint Known;
        internal readonly uint[] Parents = new uint[KLANG_MAX_BUSES];
        internal readonly float[] GainDb = new float[KLANG_MAX_BUSES], ReverbSend = new float[KLANG_MAX_BUSES];
        /// <summary>Multiplies every gain of the bus. Not 1 where the wet level of a reverb or delay return moved to its bus.</summary>
        internal readonly float[] ReturnGain = new float[KLANG_MAX_BUSES];
        internal readonly List<KlangDspSlot> Racks = new List<KlangDspSlot>();
        internal readonly List<KlangSnapshotData> Snapshots = new List<KlangSnapshotData>();
        internal bool HasVoiceColours;
        /// <summary>Not enabled when the mixer has no window of its own.</summary>
        internal readonly KlangHdrSettings Hdr;
        internal readonly KlangCompiledPolyphonyGroup[] Groups;

        private readonly KlangBackend _api;
        private readonly uint[] _slots = new uint[KLANG_MAX_BUSES];
        private readonly Dictionary<uint, uint> _filters = new Dictionary<uint, uint>();

        internal KlangMixerData(KlangCompiledBank bank, List<KlangSnapshotRow> snapshots, KlangBackend api)
        {
            _api = api;
            System.Array.Fill(ReturnGain, 1f);
            Groups = bank.PolyphonyGroups.ToArray();
            foreach (KlangCompiledHdr hdr in bank.Hdr)
            {
                Hdr = new KlangHdrSettings
                {
                    Enabled = hdr.Enabled != 0, WindowTopDb = hdr.WindowTopDb, WindowSizeDb = hdr.WindowSizeDb, MaxTopDb = hdr.MaxTopDb, Strength = hdr.Strength,
                    AttackMs = hdr.AttackMs, HoldMs = hdr.HoldMs, ReleaseDbPerSecond = hdr.ReleaseDbPerSecond, KneeDb = hdr.KneeDb,
                };
            }

            foreach (KlangCompiledBus bus in bank.Buses)
            {
                uint id = (uint)bus.Id;
                Known |= 1u << bus.Id;
                Parents[id] = bus.Parent < 0 ? 0u : (uint)bus.Parent;
                GainDb[id] = KlangMath.GainToFaderDb(bus.Gain);
                ReturnGain[id] = bus.ReturnGain;
                if (id != KLANG_BUS_REVERB_SEND) ReverbSend[id] = bus.ReverbSend;
                foreach (KlangCompiledDsp dsp in bank.Rack.Slice(bus.Rack.First, bus.Rack.Count))
                {
                    KlangCompiledDsp row = dsp; // the row has the layout of the native struct
                    Add(id, *(NativeDspParams*)&row);
                }

            }

            AddVoiceColours();
            foreach (KlangSnapshotRow snapshot in snapshots) AddSnapshot(snapshot);
        }

        private bool Add(uint bus, in NativeDspParams values)
        {
            if (_slots[bus] >= KLANG_MAX_DSP_SLOTS) { KlangLog.Content("bus " + (KlangBusKind)bus + " needs more than " + KLANG_MAX_DSP_SLOTS + " rack slots; the rest is dropped."); return false; }
            Racks.Add(new KlangDspSlot { Bus = bus, Slot = _slots[bus]++, Values = values });
            return true;
        }

        private NativeDspParams Default(uint kind)
        {
            NativeDspParams values;
            _api.DspDefault(kind, &values);
            return values;
        }

        private static void SetBand(ref NativeDspParams v, int band, uint type, float frequency, float gainDb, float q)
        {
            uint at = (uint)band * KLANG_EQ_P_STRIDE;
            v.mode |= type << (band * 8);
            v.p[at + KLANG_EQ_P_FREQ_HZ] = frequency;
            v.p[at + KLANG_EQ_P_GAIN_DB] = gainDb;
            v.p[at + KLANG_EQ_P_Q] = q;
        }

        /// <summary>SPEC_02 section 4: band-pass with soft drive, and a small resonant can.</summary>
        private void AddVoiceColours()
        {
            const uint both = (1u << (int)WalkieTalkieBus) | (1u << (int)TinCanBus);
            if ((Known & both) != 0) return; // the project uses these buses, so streams stay clean
            HasVoiceColours = true;
            Known |= both;
            Parents[WalkieTalkieBus] = Parents[TinCanBus] = KLANG_BUS_VOICE;
            NativeDspParams radio = Default(KLANG_DSP_RADIO);
            radio.p[KLANG_RADIO_P_LOW_HZ] = 300f;
            radio.p[KLANG_RADIO_P_HIGH_HZ] = 3400f;
            radio.p[KLANG_RADIO_P_DRIVE_DB] = 6f;
            radio.p[KLANG_RADIO_P_NOISE_DB] = -60f;
            Add(WalkieTalkieBus, radio);
            NativeDspParams can = Default(KLANG_DSP_EQ4);
            can.mode = 0;
            SetBand(ref can, 0, KLANG_EQ_BAND_HIGHPASS, 200f, 0f, 0.707f);
            SetBand(ref can, 1, KLANG_EQ_BAND_PEAK, 950f, 6f, 4f);
            SetBand(ref can, 2, KLANG_EQ_BAND_PEAK, 2150f, 3f, 6f);
            SetBand(ref can, 3, KLANG_EQ_BAND_LOWPASS, 5000f, 0f, 0.707f);
            Add(TinCanBus, can);
        }

        private void AddSnapshot(in KlangSnapshotRow source)
        {
            KlangCompiledSnapshot from = source.Bank.Snapshots[source.Row];
            if (Snapshots.Count == KLANG_MAX_SNAPSHOTS) { KlangLog.Content("more than " + KLANG_MAX_SNAPSHOTS + " snapshots; the rest is ignored."); return; }
            var data = new KlangSnapshotData { Id = from.Id, Priority = from.Priority, FadeIn = from.FadeInSeconds, FadeOut = from.FadeOutSeconds };
            var values = new List<NativeParamValue>();
            foreach (KlangCompiledBusOverride change in source.Bank.Overrides.Slice(from.Overrides.First, from.Overrides.Count))
            {
                uint bus = (uint)change.Bus;
                if (bus >= KLANG_MAX_BUSES || (Known & (1u << (int)bus)) == 0) continue;
                data.BusMask |= 1u << (int)bus;
                values.Add(new NativeParamValue { param = Param(KLANG_TARGET_BUS, bus, 0, KLANG_BUS_P_GAIN), value = Mathf.Min(4f, KlangMath.DbToGain(change.GainDb) * ReturnGain[bus]) });
                // A send address names its destination in the slot field.
                if (bus != KLANG_BUS_REVERB_SEND) values.Add(new NativeParamValue { param = Param(KLANG_TARGET_SEND, bus, KLANG_BUS_REVERB_SEND, 0), value = Mathf.Min(4f, KlangMath.DbToGain(change.ReverbSendDb)) });
                if (change.LowPassHz < 20000f && FilterSlot(bus) is { } slot)
                {
                    values.Add(new NativeParamValue { param = Param(KLANG_TARGET_DSP, bus, slot, KLANG_EQ_P_FREQ_HZ), value = Mathf.Max(20f, change.LowPassHz) });
                }
            }

            data.Values = values.ToArray();
            Snapshots.Add(data);
        }

        /// <summary>A bus has no filter of its own, so the first snapshot that needs one adds an open low-pass to the rack.</summary>
        private uint? FilterSlot(uint bus)
        {
            if (_filters.TryGetValue(bus, out uint slot)) return slot;
            NativeDspParams open = Default(KLANG_DSP_EQ4);
            open.mode = 0;
            SetBand(ref open, 0, KLANG_EQ_BAND_LOWPASS, 20000f, 0f, 0.707f);
            if (!Add(bus, open)) return null;
            return _filters[bus] = _slots[bus] - 1;
        }
    }
}
