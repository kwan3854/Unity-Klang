#nullable enable
using System.Collections.Generic;

namespace Klang.Authoring
{
    /// <summary>Checks a mixer against the limits of SPEC_01: 32 buses, 8 slots per rack, a graph without cycles, pooled effects.</summary>
    internal static class KlangMixerRules
    {
        internal const int MaxBuses = 32, MaxSlots = 8;

        internal static void Check(KlangMixerSO mixer, KlangReport report)
        {
            var byId = new Dictionary<int, KlangMixerSO.Bus>();
            var slots = new int[MaxBuses];
            var pool = new Pool();
            for (int i = 0; i < mixer.buses.Count; i++)
            {
                KlangMixerSO.Bus? bus = mixer.buses[i];
                if (bus == null) { report.Error(KlangIssueCode.MissingReference, "buses[" + i + "]", "the bus is empty"); continue; }
                string at = "buses[" + bus.id + "]";
                if ((int)bus.id >= MaxBuses) { report.Error(KlangIssueCode.OutOfRange, at, "bus ids run from 0 to 31"); continue; }
                if (byId.ContainsKey((int)bus.id)) { report.Error(KlangIssueCode.DuplicateEntry, at, "two buses have this id"); continue; }
                byId.Add((int)bus.id, bus);
                slots[(int)bus.id] = bus.rack.Count;
                if (bus.id >= KlangBusKind.FirstCustom && string.IsNullOrEmpty(bus.name)) report.Error(KlangIssueCode.InvalidName, at + ".name", "a custom bus needs a name");
                report.Range(at + ".gainDb", bus.gainDb, -80f, 12f);
                report.Range(at + ".reverbSendDb", bus.reverbSendDb, -80f, 12f);
                for (int slot = 0; slot < bus.rack.Count; slot++) Effect(bus.rack[slot], at + ".rack[" + slot + "]", ref pool, report);
            }

            foreach (KlangMixerSO.Bus bus in byId.Values)
            {
                if (bus.id != KlangBusKind.Master && !Exists((int)bus.parent, byId))
                    report.Error(KlangIssueCode.MissingReference, "buses[" + bus.id + "].parent", "bus " + bus.parent + " does not exist");
            }

            var pairs = new HashSet<int>();
            for (int i = 0; i < mixer.ducking.Count; i++)
            {
                KlangMixerSO.DuckRule? rule = mixer.ducking[i];
                if (rule == null) { report.Error(KlangIssueCode.MissingReference, "ducking[" + i + "]", "the rule is empty"); continue; }
                string at = "ducking[" + rule.trigger + " > " + rule.target + "]";
                if (!Exists((int)rule.trigger, byId) || !Exists((int)rule.target, byId)) { report.Error(KlangIssueCode.MissingReference, at, "a bus of this rule does not exist"); continue; }
                if (!pairs.Add(((int)rule.trigger << 8) | (int)rule.target)) report.Error(KlangIssueCode.DuplicateEntry, at, "the rule is listed twice");
                slots[(int)rule.target]++;
                pool.Dynamics++;
                report.Range(at + ".thresholdDb", rule.thresholdDb, -80f, 0f);
                report.Range(at + ".depthDb", rule.depthDb, -80f, 0f);
                report.Range(at + ".attackMs", rule.attackMs, 0f, 10000f);
                report.Range(at + ".holdMs", rule.holdMs, 0f, 10000f);
                report.Range(at + ".releaseMs", rule.releaseMs, 0f, 10000f);
            }

            for (int id = 0; id < MaxBuses; id++)
                if (slots[id] > MaxSlots) report.Error(KlangIssueCode.CapacityExceeded, "buses[" + (KlangBusKind)id + "].rack", slots[id] + " slots with the duck rules on this bus; a rack has " + MaxSlots);
            pool.Check(report);
            KlangModulationRules.Mixer(mixer, report);
            Cycles(mixer, byId, report);
        }

        private static bool Exists(int id, Dictionary<int, KlangMixerSO.Bus> byId) => id < (int)KlangBusKind.FirstCustom || byId.ContainsKey(id);

        /// <summary>Parents, reverb sends and duck keys form one graph; the native mixer refuses it when it has a cycle.</summary>
        private static void Cycles(KlangMixerSO mixer, Dictionary<int, KlangMixerSO.Bus> byId, KlangReport report)
        {
            // targets[a] has bit b set when bus b needs the output of bus a.
            var targets = new uint[MaxBuses];
            uint open = 0;
            for (int id = 0; id < MaxBuses; id++)
            {
                if (!Exists(id, byId)) continue;
                open |= 1u << id;
                byId.TryGetValue(id, out KlangMixerSO.Bus? bus);
                if (id != 0) targets[id] |= 1u << (bus == null ? 0 : (int)bus.parent & 31);
                if (bus != null && bus.reverbSendDb > KlangUnits.SilenceDb) targets[id] |= 1u << (int)KlangBusKind.ReverbSend;
            }

            foreach (KlangMixerSO.DuckRule? rule in mixer.ducking)
                if (rule != null) targets[(int)rule.trigger & 31] |= 1u << ((int)rule.target & 31);

            // Peel off buses that no open bus feeds, or that feed no open bus. What stays is a loop.
            for (uint before = 0; before != open;)
            {
                before = open;
                uint fed = 0;
                for (int id = 0; id < MaxBuses; id++) if ((open & (1u << id)) != 0) fed |= targets[id];
                open &= fed;
                for (int id = 0; id < MaxBuses; id++) if ((targets[id] & open) == 0) open &= ~(1u << id);
            }

            if (open == 0) return;
            string names = "";
            for (int id = 0; id < MaxBuses; id++) if ((open & (1u << id)) != 0) names += (names.Length == 0 ? "" : ", ") + (KlangBusKind)id;
            report.Error(KlangIssueCode.GraphCycle, "buses", "parents, reverb sends and duck rules form a loop through " + names);
        }

        private static void Effect(KlangDsp? effect, string at, ref Pool pool, KlangReport report)
        {
            switch (effect)
            {
                case null: report.Error(KlangIssueCode.MissingReference, at, "the slot is empty, or its effect type no longer exists"); break;
                case KlangEqDsp eq:
                    pool.Eqs++;
                    if (eq.bands.Count > 4) report.Error(KlangIssueCode.CapacityExceeded, at + ".bands", eq.bands.Count + " bands; the EQ has 4");
                    for (int i = 0; i < eq.bands.Count; i++)
                    {
                        string band = at + ".bands[" + i + "]";
                        report.Range(band + ".frequencyHz", eq.bands[i].frequencyHz, 10f, 22000f);
                        report.Range(band + ".gainDb", eq.bands[i].gainDb, -24f, 24f);
                        report.Range(band + ".q", eq.bands[i].q, 0.05f, 40f);
                        if (eq.bands[i].shape > KlangEqDsp.Shape.HighPass) report.Error(KlangIssueCode.OutOfRange, band + ".shape", "unknown shape " + (int)eq.bands[i].shape);
                    }

                    break;
                case KlangCompressorDsp compressor:
                    pool.Dynamics++;
                    report.Range(at + ".thresholdDb", compressor.thresholdDb, -80f, 0f);
                    report.Range(at + ".ratio", compressor.ratio, 1f, 100f);
                    report.Range(at + ".attackMs", compressor.attackMs, 0f, 10000f);
                    report.Range(at + ".releaseMs", compressor.releaseMs, 0f, 10000f);
                    report.Range(at + ".kneeDb", compressor.kneeDb, 0f, 48f);
                    report.Range(at + ".makeupDb", compressor.makeupDb, -24f, 24f);
                    break;
                case KlangReverbDsp reverb:
                    pool.Reverbs++;
                    report.Range(at + ".decaySeconds", reverb.decaySeconds, 0.2f, 12f);
                    report.Range(at + ".preDelayMs", reverb.preDelayMs, 0f, 200f);
                    report.Range(at + ".damping", reverb.damping, 0f, 1f);
                    report.Range(at + ".wetDb", reverb.wetDb, -80f, 0f);
                    break;
                case KlangDelayDsp delay:
                    pool.Delays++;
                    report.Range(at + ".timeMs", delay.timeMs, 1f, 2000f);
                    report.Range(at + ".feedback", delay.feedback, 0f, 0.98f);
                    report.Range(at + ".wetDb", delay.wetDb, -80f, 0f);
                    break;
                case KlangSaturatorDsp saturator:
                    pool.Colours++;
                    report.Range(at + ".driveDb", saturator.driveDb, 0f, 48f);
                    report.Range(at + ".toneHz", saturator.toneHz, 10f, 22000f);
                    report.Range(at + ".outputDb", saturator.outputDb, -80f, 12f);
                    break;
                case KlangRadioDsp radio:
                    pool.Colours++;
                    bool low = report.Range(at + ".lowCutHz", radio.lowCutHz, 10f, 20000f), high = report.Range(at + ".highCutHz", radio.highCutHz, 10f, 22000f);
                    if (low && high && radio.lowCutHz >= radio.highCutHz) report.Error(KlangIssueCode.OutOfRange, at + ".lowCutHz", "must be below highCutHz");
                    report.Range(at + ".drive", radio.drive, 0f, 1f);
                    report.Range(at + ".noiseDb", radio.noiseDb, -144f, 0f);
                    break;
                default: report.Error(KlangIssueCode.MissingReference, at, "Klang has no effect " + effect.GetType().Name); break;
            }
        }

        /// <summary>Effects share memory that is allocated once per engine (SPEC_01 section 5.1).</summary>
        private struct Pool
        {
            internal int Eqs, Dynamics, Colours, Delays, Reverbs;

            internal readonly void Check(KlangReport report)
            {
                Limit(Eqs, 32, "EQs", report);
                Limit(Dynamics, 32, "compressors and duck rules", report);
                Limit(Colours, 16, "saturators and radios", report);
                Limit(Delays, 4, "delays", report);
                Limit(Reverbs, 4, "reverbs", report);
            }

            private static void Limit(int count, int limit, string what, KlangReport report)
            {
                if (count > limit) report.Error(KlangIssueCode.CapacityExceeded, "buses", count + " " + what + "; one engine holds " + limit);
            }
        }
    }
}
