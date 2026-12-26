#nullable enable
using System.Collections.Generic;
using UnityEngine;

namespace Klang.Authoring
{
    /// <summary>
    /// Flattens the bus tree and maps each effect to the parameter layout of klang.h v1.0. Parameters that an asset does not
    /// expose take the values of <c>klang_dsp_params_default</c>.
    /// </summary>
    public static class KlangMixerCompiler
    {
        // KLANG_DSP_*, KLANG_DSP_FLAG_* and KLANG_BUS_NONE.
        public const uint Eq4 = 1, Compressor = 2, Ducker = 4, Reverb = 5, Delay = 6, Saturator = 7, Radio = 8;
        public const uint Bypass = 1, FollowAcoustics = 2;
        public const uint NoBus = 0x7FFFFFFF;
        /// <summary>A synced delay reads its time at this tempo: 250 ms is half a beat.</summary>
        public const float SyncReferenceBpm = 120f;

        internal static void Compile(KlangMixerSO? mixer, KlangCompiledBank result)
        {
            var authored = new KlangMixerSO.Bus?[KlangMixerRules.MaxBuses];
            if (mixer != null) foreach (KlangMixerSO.Bus bus in mixer.buses) authored[(int)bus.id] ??= bus;

            var buses = new List<KlangCompiledBus>();
            var rack = new List<KlangCompiledDsp>();
            uint placed = 0;
            for (bool added = true; added;)
            {
                added = false;
                for (int id = 0; id < authored.Length; id++)
                {
                    KlangMixerSO.Bus? bus = authored[id];
                    if (bus == null && id >= (int)KlangBusKind.FirstCustom || (placed & (1u << id)) != 0) continue;
                    int parent = id == 0 ? -1 : bus == null ? 0 : (int)bus.parent;
                    if (parent >= 0 && (placed & (1u << parent)) == 0) continue;
                    placed |= 1u << id;
                    added = true;
                    buses.Add(Bus(id, parent, bus, mixer, rack));
                }
            }

            result._buses = buses.ToArray();
            result._rack = rack.ToArray();
            if (mixer == null) return;
            if (mixer.hdr.Enabled) result._hdr = new[] { Hdr(mixer.hdr) };
            var groups = new List<KlangMixerSO.PolyphonyGroup>(mixer.polyphonyGroups);
            KlangAssetSO.Sort(groups, static (a, b) => a.id.CompareTo(b.id));
            result._polyphonyGroups = new KlangCompiledPolyphonyGroup[groups.Count];
            for (int i = 0; i < groups.Count; i++) result._polyphonyGroups[i] = new KlangCompiledPolyphonyGroup { Id = groups[i].id, MaxInstances = groups[i].maxInstances, Steal = groups[i].steal };
        }

        private static KlangCompiledHdr Hdr(in KlangHdrSettings from) => new KlangCompiledHdr
        {
            Enabled = 1, WindowTopDb = from.WindowTopDb, WindowSizeDb = from.WindowSizeDb, MaxTopDb = from.MaxTopDb, Strength = from.Strength,
            AttackMs = from.AttackMs, HoldMs = from.HoldMs, ReleaseDbPerSecond = from.ReleaseDbPerSecond, KneeDb = from.KneeDb,
        };

        internal static void Compile(List<KlangSnapshotSO> snapshots, KlangCompiledBank result)
        {
            var overrides = new List<KlangCompiledBusOverride>();
            result._snapshots = new KlangCompiledSnapshot[snapshots.Count];
            for (int i = 0; i < snapshots.Count; i++)
            {
                KlangSnapshotSO asset = snapshots[i];
                int first = overrides.Count;
                var sorted = new List<KlangSnapshotSO.BusOverride>(asset.overrides);
                KlangAssetSO.Sort(sorted, static (a, b) => a.bus.CompareTo(b.bus));
                foreach (KlangSnapshotSO.BusOverride item in sorted)
                {
                    overrides.Add(new KlangCompiledBusOverride
                    {
                        Bus = (int)item.bus, GainDb = item.gainDb, ReverbSendDb = item.reverbSendDb,
                        LowPassHz = item.lowPassHz <= 0f ? KlangUnits.OpenLowPassHz : Mathf.Max(item.lowPassHz, 10f),
                    });
                }

                result._snapshots[i] = new KlangCompiledSnapshot
                {
                    Id = asset.Id, Overrides = KlangTableBuilder.Slice(first, overrides.Count), Priority = asset.priority,
                    FadeInSeconds = asset.fadeInSeconds, FadeOutSeconds = asset.fadeOutSeconds,
                };
            }

            result._overrides = overrides.ToArray();
        }

        private static KlangCompiledBus Bus(int id, int parent, KlangMixerSO.Bus? bus, KlangMixerSO? mixer, List<KlangCompiledDsp> rack)
        {
            int first = rack.Count;
            bool isReturn = id == (int)KlangBusKind.ReverbSend || id == (int)KlangBusKind.DelaySend;
            float returnGain = 1f;
            if (bus != null) foreach (KlangDsp effect in bus.rack) rack.Add(Effect(effect, isReturn, ref returnGain));

            // A return without an effect would add a second dry copy of every send, so it gets the default one.
            if (isReturn && (bus == null || bus.rack.Count == 0))
                rack.Add(Effect(id == (int)KlangBusKind.ReverbSend ? (KlangDsp)new KlangReverbDsp() : new KlangDelayDsp(), true, ref returnGain));

            if (mixer != null)
            {
                var rules = new List<KlangMixerSO.DuckRule>(mixer.ducking);
                rules.RemoveAll(rule => (int)rule.target != id);
                KlangAssetSO.Sort(rules, static (a, b) => a.trigger.CompareTo(b.trigger));
                foreach (KlangMixerSO.DuckRule rule in rules)
                {
                    KlangCompiledDsp duck = Make(Ducker, rule.thresholdDb, rule.depthDb, rule.attackMs, rule.holdMs, rule.releaseMs, 80f);
                    duck.KeyBus = (uint)rule.trigger;
                    rack.Add(duck);
                }
            }

            return new KlangCompiledBus
            {
                Id = id, Parent = parent, Gain = KlangUnits.Gain(bus == null ? 0f : bus.gainDb),
                ReverbSend = KlangUnits.Gain(bus == null ? KlangUnits.SilenceDb : bus.reverbSendDb), ReturnGain = returnGain,
                Rack = KlangTableBuilder.Slice(first, rack.Count),
            };
        }

        private static KlangCompiledDsp Effect(KlangDsp effect, bool isReturn, ref float returnGain)
        {
            KlangCompiledDsp dsp;
            switch (effect)
            {
                case KlangEqDsp eq: dsp = Equalizer(eq); break;
                case KlangCompressorDsp c: dsp = Make(Compressor, c.thresholdDb, c.ratio, c.kneeDb, c.attackMs, 0f, c.releaseMs, c.makeupDb, 20f, 10f); break;
                case KlangReverbDsp r:
                    dsp = Make(Reverb, r.decaySeconds, r.preDelayMs, 1f, Mathf.Clamp(1f - r.damping, 0.1f, 1f), 120f, 1f, 1f, 0.7f, 1f, 0.2f);
                    if (r.followRoom) dsp.Flags |= FollowAcoustics;
                    Wet(ref dsp, r.wetDb, isReturn && !r.bypass, ref returnGain);
                    break;
                case KlangDelayDsp d:
                    dsp = Make(Delay, d.timeMs, d.timeMs, d.feedback, 6000f, 120f, 0f, 0f, 0.5f, d.syncToMusic ? d.timeMs * SyncReferenceBpm / 60000f : 0f);
                    dsp.Mode = 1; // ping-pong, the native default
                    Wet(ref dsp, d.wetDb, isReturn && !d.bypass, ref returnGain);
                    break;
                case KlangSaturatorDsp s: dsp = Make(Saturator, s.driveDb, 0f, s.outputDb, s.toneHz); break;
                default:
                    var radio = (KlangRadioDsp)effect;
                    dsp = Make(Radio, radio.lowCutHz, radio.highCutHz, 10f, 11025f, radio.noiseDb, radio.drive * 24f);
                    break;
            }

            if (effect.bypass) dsp.Flags |= Bypass;
            return dsp;
        }

        private static void Wet(ref KlangCompiledDsp dsp, float wetDb, bool isReturn, ref float returnGain)
        {
            if (isReturn) returnGain *= KlangUnits.Gain(wetDb);
            else dsp.Wet = Mathf.Min(KlangUnits.Gain(wetDb), 1f);
        }

        private static unsafe KlangCompiledDsp Equalizer(KlangEqDsp eq)
        {
            KlangCompiledDsp dsp = Make(Eq4);
            for (int i = 0; i < eq.bands.Count && i < 4; i++)
            {
                KlangEqDsp.Band band = eq.bands[i];
                uint type = band.shape switch
                {
                    KlangEqDsp.Shape.LowPass => 1u, KlangEqDsp.Shape.HighPass => 2u, KlangEqDsp.Shape.Peak => 4u, KlangEqDsp.Shape.LowShelf => 5u, _ => 6u,
                };
                dsp.Mode |= type << (8 * i);
                dsp.P[i * 4] = band.frequencyHz;
                dsp.P[i * 4 + 1] = band.gainDb;
                dsp.P[i * 4 + 2] = band.q;
            }

            // Unused bands are off, but klang.h still wants a valid frequency and Q in them.
            for (int i = eq.bands.Count; i < 4; i++) { dsp.P[i * 4] = 1000f; dsp.P[i * 4 + 2] = 1f; }
            return dsp;
        }

        private static unsafe KlangCompiledDsp Make(uint kind, params float[] values)
        {
            var dsp = new KlangCompiledDsp { Kind = kind, KeyBus = NoBus, Wet = 1f, RampMs = 20f };
            for (int i = 0; i < values.Length; i++) dsp.P[i] = values[i];
            return dsp;
        }
    }
}
