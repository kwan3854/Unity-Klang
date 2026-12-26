#nullable enable
using System.Collections.Generic;

namespace Klang.Authoring
{
    /// <summary>Checks modulators, their routes, game parameters, the HDR window and polyphony groups against the limits of klang.h.</summary>
    internal static class KlangModulationRules
    {
        /// <summary>KLANG_MAX_MODULATORS, KLANG_MAX_RTPCS and KLANG_MAX_POLYPHONY_GROUPS; group 0 is none.</summary>
        internal const int MaxModulators = 256, MaxParameters = 256, MaxGroups = 64;
        /// <summary>KLANG_MAX_ROUTES and KLANG_MAX_INSTANCE_MODULATORS, per event.</summary>
        internal const int MaxRoutes = 32, MaxEventModulators = 8;

        internal static void Check(KlangModulatorSO asset, KlangReport report)
        {
            if (asset.kind < KlangModulatorSO.Kind.Lfo || asset.kind > KlangModulatorSO.Kind.Envelope) report.Error(KlangIssueCode.OutOfRange, "kind", "unknown kind " + (int)asset.kind);
            if (asset.wave > KlangModulatorSO.Wave.SmoothRandom) report.Error(KlangIssueCode.OutOfRange, "wave", "unknown wave " + (int)asset.wave);
            report.Range("rateHz", asset.rateHz, 0.001f, asset.audioRate ? 200f : 20f);
            report.Range("depth", asset.depth, -1000f, 1000f);
            report.Range("phase", asset.phase, 0f, 1f);
            report.Range("pulseWidth", asset.pulseWidth, 0.01f, 0.99f);
            report.Range("delayMs", asset.delayMs, 0f, 3.6e6f);
            report.Range("attackMs", asset.attackMs, 0f, 3.6e6f);
            report.Range("holdMs", asset.holdMs, 0f, 3.6e6f);
            report.Range("decayMs", asset.decayMs, 0f, 3.6e6f);
            report.Range("releaseMs", asset.releaseMs, 0f, 3.6e6f);
            report.Range("sustain", asset.sustain, 0f, 1f);
            if (!asset.audioRate) return;
            if (asset.kind != KlangModulatorSO.Kind.Lfo || asset.wave > KlangModulatorSO.Wave.Triangle)
                report.Error(KlangIssueCode.OutOfRange, "audioRate", "only a sine or triangle LFO can run at audio rate");
        }

        internal static void Check(KlangParametersSO asset, KlangReport report)
        {
            var seen = new Dictionary<ulong, string>();
            for (int i = 0; i < asset.parameters.Count; i++)
            {
                KlangParameterDef? item = asset.parameters[i];
                string at = "parameters[" + i + "]";
                if (item == null) { report.Error(KlangIssueCode.MissingReference, at, "the parameter is empty"); continue; }
                if (string.IsNullOrEmpty(item.name)) { report.Error(KlangIssueCode.InvalidName, at + ".name", "the parameter has no name"); continue; }
                at = "parameters[" + item.name + "]";
                ulong id = KlangRtpcId.From(item.name).Value;
                if (!seen.TryGetValue(id, out string? other)) seen.Add(id, item.name);
                else if (other == item.name) report.Error(KlangIssueCode.DuplicateEntry, at, "the parameter is listed twice");
                else report.Error(KlangIssueCode.HashCollision, at, "'" + other + "' has the same id; rename one");
                bool finite = report.Range(at + ".min", item.min, -1e6f, 1e6f) & report.Range(at + ".max", item.max, -1e6f, 1e6f);
                if (finite && item.min >= item.max) report.Error(KlangIssueCode.OutOfRange, at + ".max", "must be above min");
                else if (finite) report.Range(at + ".defaultValue", item.defaultValue, item.min, item.max);
                report.Range(at + ".seekUpPerSecond", item.seekUpPerSecond, 0f, 1e9f);
                report.Range(at + ".seekDownPerSecond", item.seekDownPerSecond, 0f, 1e9f);
            }

            if (asset.parameters.Count > MaxParameters) report.Error(KlangIssueCode.CapacityExceeded, "parameters", asset.parameters.Count + " parameters; one engine holds " + MaxParameters);
        }

        internal static void Routes(KlangEventSO asset, Dictionary<int, KlangNode> byId, KlangReport report)
        {
            var used = new HashSet<KlangModulatorSO>();
            for (int i = 0; i < asset.modulators.Count; i++)
            {
                KlangModulatorRoute? route = asset.modulators[i];
                string at = "modulators[" + i + "]";
                if (route == null) { report.Error(KlangIssueCode.MissingReference, at, "the route is empty"); continue; }
                if (route.modulator == null) report.Error(KlangIssueCode.MissingReference, at + ".modulator", "the modulator is missing");
                else
                {
                    used.Add(route.modulator);
                    if (route.modulator.audioRate && route.target != KlangRtpcCurve.Target.GainDb)
                        report.Error(KlangIssueCode.OutOfRange, at + ".target", "'" + route.modulator.Key + "' runs at audio rate, which can only move the gain");
                }

                if (route.nodeId != 0 && !byId.ContainsKey(route.nodeId)) report.Error(KlangIssueCode.MissingNode, at + ".nodeId", "node " + route.nodeId + " does not exist");
                if (route.nodeId == 0 && route.target == KlangRtpcCurve.Target.NodeWeight) report.Error(KlangIssueCode.MissingNode, at + ".nodeId", "a node weight needs a node");
                if (route.target >= KlangRtpcCurve.Target.SynthBrightness)
                    report.Error(KlangIssueCode.OutOfRange, at + ".target", "a modulator cannot move " + route.target + ": a synth reads it once, when it starts");
                if (route.target == KlangRtpcCurve.Target.NodeWeight) report.Range(at + ".amount", route.amount, 0f, 1f);
                else report.Range(at + ".amount", route.amount, -144f, 144f);
            }

            if (used.Count > MaxEventModulators) report.Error(KlangIssueCode.CapacityExceeded, "modulators", used.Count + " modulators; an event has room for " + MaxEventModulators);
            if (asset.modulators.Count > MaxRoutes) report.Error(KlangIssueCode.CapacityExceeded, "modulators", asset.modulators.Count + " routes; an event has room for " + MaxRoutes);
        }

        internal static void Mixer(KlangMixerSO mixer, KlangReport report)
        {
            KlangHdrSettings hdr = mixer.hdr;
            report.Range("hdr.WindowTopDb", hdr.WindowTopDb, -60f, 0f);
            report.Range("hdr.WindowSizeDb", hdr.WindowSizeDb, 12f, 96f);
            report.Range("hdr.MaxTopDb", hdr.MaxTopDb, hdr.WindowTopDb, 60f);
            report.Range("hdr.Strength", hdr.Strength, 0f, 1f);
            report.Range("hdr.AttackMs", hdr.AttackMs, 1f, 200f);
            report.Range("hdr.HoldMs", hdr.HoldMs, 0f, 2000f);
            report.Range("hdr.ReleaseDbPerSecond", hdr.ReleaseDbPerSecond, 1f, 200f);
            report.Range("hdr.KneeDb", hdr.KneeDb, 1f, 24f);

            var ids = new HashSet<int>();
            for (int i = 0; i < mixer.polyphonyGroups.Count; i++)
            {
                KlangMixerSO.PolyphonyGroup? group = mixer.polyphonyGroups[i];
                if (group == null) { report.Error(KlangIssueCode.MissingReference, "polyphonyGroups[" + i + "]", "the group is empty"); continue; }
                string at = "polyphonyGroups[" + group.id + "]";
                if (report.Range(at + ".id", group.id, 1, MaxGroups - 1) && !ids.Add(group.id)) report.Error(KlangIssueCode.DuplicateEntry, at, "two groups have this id");
                report.Range(at + ".maxInstances", group.maxInstances, 1, 1024);
            }
        }

        /// <summary>What <see cref="IKlangHdr.SetHdr"/> accepts.</summary>
        internal static bool IsValid(in KlangHdrSettings hdr)
            => hdr.WindowTopDb >= -60f && hdr.WindowTopDb <= 0f && hdr.WindowSizeDb >= 12f && hdr.WindowSizeDb <= 96f && hdr.MaxTopDb >= hdr.WindowTopDb && hdr.MaxTopDb <= 60f
                && hdr.Strength >= 0f && hdr.Strength <= 1f && hdr.AttackMs >= 1f && hdr.AttackMs <= 200f && hdr.HoldMs >= 0f && hdr.HoldMs <= 2000f
                && hdr.ReleaseDbPerSecond >= 1f && hdr.ReleaseDbPerSecond <= 200f && hdr.KneeDb >= 1f && hdr.KneeDb <= 24f;

        /// <summary>Limits that no single asset can check.</summary>
        internal static void Bank(KlangBankSO bank, List<KlangAssetSO> assets, KlangReport report)
        {
            int modulators = 0;
            foreach (KlangAssetSO asset in assets) if (asset is KlangModulatorSO) modulators++;
            if (modulators > MaxModulators) report.Error(KlangIssueCode.CapacityExceeded, "events", modulators + " modulators; one engine holds " + MaxModulators);
            foreach (KlangEventSO asset in bank.events)
            {
                if (asset == null || asset.polyphonyGroup == 0) continue;
                bool known = false;
                if (bank.mixer != null) foreach (KlangMixerSO.PolyphonyGroup? group in bank.mixer.polyphonyGroups) known |= group != null && group.id == asset.polyphonyGroup;
                if (!known) report.Warn(KlangIssueCode.MissingReference, "events", "'" + asset.Key + "' counts in polyphony group " + asset.polyphonyGroup + ", which the mixer does not define, so the group has no limit");
            }
        }
    }
}
