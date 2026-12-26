#nullable enable
using System;
using System.Collections.Generic;
using Klang.Authoring;
using Klang.Native;
using UnityEngine;

namespace Klang
{
    internal sealed class KlangSegmentData
    {
        internal KlangId Id;
        internal string Name = "";
        internal int Bars;
        internal bool Loop;
        internal int[] Clips = Array.Empty<int>();       // one per stem, -1 for a stem that rests here
        internal int[] NativeStems = Array.Empty<int>(); // stem to native stem; the ABI has no empty stems
        internal int[] ExitBars = Array.Empty<int>();
        internal ulong Track;
        internal KlangError Error = KlangError.BankNotLoaded; // why Track is still 0
        internal float Seconds; // length of the longest stem
    }

    internal struct KlangTransitionData { internal ulong From, To; internal KlangQuantize At; internal float Fade; internal int Via; internal bool KeepPosition; }
    internal struct KlangStingerData { internal KlangId Id; internal int Clip; internal KlangQuantize At; internal float DuckDb; }

    /// <summary>A <c>KlangMusicTrackSO</c>. Each segment becomes one native music track.</summary>
    internal sealed class KlangMusicData
    {
        internal KlangId Id;
        internal string Key = "";
        internal double Bpm;
        internal int BeatsPerBar, BeatUnit;
        internal KlangSegmentData[] Segments = Array.Empty<KlangSegmentData>();
        internal ulong[] StemIds = Array.Empty<ulong>();
        internal int[] StemParameters = Array.Empty<int>(); // engine parameter table, -1 for none
        internal float[] StemGainDb = Array.Empty<float>(); // authored first, then whatever SetStemGain asked for
        internal float[] SentGain = Array.Empty<float>();
        internal KlangTransitionData[] Transitions = Array.Empty<KlangTransitionData>();
        internal KlangStingerData[] Stingers = Array.Empty<KlangStingerData>();

        internal KlangMusicData(KlangMusicTrackSO asset, KlangClipStore clips, KlangParameterTable parameters)
        {
            Id = asset.Id;
            Key = asset.Key;
            Bpm = Mathf.Clamp(asset.bpm, 20f, 400f);
            BeatsPerBar = Mathf.Clamp(asset.beatsPerBar, 1, 32);
            BeatUnit = asset.beatUnit == 1 || asset.beatUnit == 2 || asset.beatUnit == 8 || asset.beatUnit == 16 ? asset.beatUnit : 4;

            int stems = Mathf.Min(asset.stems.Count, (int)KlangAbi.KLANG_MAX_MUSIC_STEMS);
            StemIds = new ulong[stems];
            StemParameters = new int[stems];
            StemGainDb = new float[stems];
            SentGain = new float[stems];
            for (int i = 0; i < stems; i++)
            {
                StemIds[i] = KlangId.From(asset.stems[i].name).Value;
                StemGainDb[i] = asset.stems[i].gainDb;
                KlangRtpcId parameter = KlangRtpcId.From(asset.stems[i].parameter);
                StemParameters[i] = parameter.IsValid ? parameters.Add(parameter) : -1;
            }

            Segments = new KlangSegmentData[asset.segments.Count];
            for (int s = 0; s < Segments.Length; s++)
            {
                KlangMusicTrackSO.Segment authored = asset.segments[s];
                var segment = new KlangSegmentData
                {
                    Id = KlangId.From(authored.name), Name = authored.name, Bars = Mathf.Max(1, authored.bars), Loop = authored.loop,
                    Clips = new int[stems], NativeStems = new int[stems],
                };
                int native = 0;
                for (int i = 0; i < stems; i++)
                {
                    AudioClip? clip = i < authored.clips.Count ? authored.clips[i] : null;
                    segment.Clips[i] = clip != null ? clips.Add(clip) : -1;
                    segment.NativeStems[i] = clip != null ? native++ : -1;
                }

                var exits = new SortedSet<int>();
                foreach (int bar in authored.exitBars) if (bar > 0 && bar < segment.Bars) exits.Add(bar);
                segment.ExitBars = new int[exits.Count];
                exits.CopyTo(segment.ExitBars);
                Segments[s] = segment;
            }

            Transitions = new KlangTransitionData[asset.transitions.Count];
            for (int i = 0; i < Transitions.Length; i++)
            {
                KlangMusicTrackSO.Transition rule = asset.transitions[i];
                Transitions[i] = new KlangTransitionData
                {
                    From = KlangId.From(rule.from).Value, To = KlangId.From(rule.to).Value, At = rule.at, Fade = Mathf.Max(0f, rule.fadeSeconds),
                    Via = FindSegment(KlangId.From(rule.via)), KeepPosition = rule.keepPosition,
                };
            }

            Stingers = new KlangStingerData[asset.stingers.Count];
            for (int i = 0; i < Stingers.Length; i++)
            {
                KlangMusicTrackSO.Stinger stinger = asset.stingers[i];
                Stingers[i] = new KlangStingerData { Id = KlangId.From(stinger.name), Clip = stinger.clip != null ? clips.Add(stinger.clip) : -1, At = stinger.at, DuckDb = Mathf.Min(0f, stinger.duckDb) };
            }
        }

        internal double SecondsPerBar => 60d / Bpm * 4d / BeatUnit * BeatsPerBar;

        internal int FindSegment(KlangId id)
        {
            for (int i = 0; i < Segments.Length; i++) if (id.IsValid && Segments[i].Id == id) return i;
            return -1;
        }

        internal int FindStem(KlangId id)
        {
            for (int i = 0; i < StemIds.Length; i++) if (StemIds[i] == id.Value) return i;
            return -1;
        }

        /// <summary>The most specific rule wins: both ends named, then one, then none. -1 when no rule fits.</summary>
        internal int FindRule(KlangId from, KlangId to)
        {
            int best = -1, bestScore = -1;
            for (int i = 0; i < Transitions.Length; i++)
            {
                ref readonly KlangTransitionData rule = ref Transitions[i];
                if ((rule.From != 0 && rule.From != from.Value) || (rule.To != 0 && rule.To != to.Value)) continue;
                int score = (rule.To != 0 ? 2 : 0) + (rule.From != 0 ? 1 : 0);
                if (score > bestScore) { best = i; bestScore = score; }
            }

            return best;
        }

        /// <summary>Where a segment that does not loop goes on: the first rule that starts at it. -1 ends the music.</summary>
        internal int FindFollower(int segment)
        {
            foreach (KlangTransitionData rule in Transitions)
            {
                if (rule.From == Segments[segment].Id.Value && rule.From != 0 && rule.To != 0) return FindSegment(new KlangId(rule.To));
            }

            return -1;
        }
    }
}
