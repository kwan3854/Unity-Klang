#nullable enable
using System;
using System.Collections.Generic;
using Klang.Authoring;
using Klang.Native;

namespace Klang
{
    internal sealed class KlangSegmentData
    {
        internal KlangId Id;
        internal int Bars;
        internal bool Loop;
        internal int[] Clips = Array.Empty<int>();       // one per stem, -1 for a stem that rests here
        internal int[] NativeStems = Array.Empty<int>(); // stem to native stem; the ABI has no empty stems
        internal int[] ExitBars = Array.Empty<int>();
        internal ulong Track;
        internal KlangError Error = KlangError.BankNotLoaded; // why Track is still 0
        internal float Seconds; // length of the longest stem
    }

    /// <summary>A rule between two segments of the track; -1 in From or To matches any, and in Via means no bridge.</summary>
    internal struct KlangTransitionData { internal int From, To, Via; internal KlangQuantize At; internal float Fade; internal bool KeepPosition; }
    internal struct KlangStingerData { internal KlangId Id; internal int Clip; internal KlangQuantize At; internal float DuckDb; }

    /// <summary>A track of a compiled bank. Each segment becomes one native music track.</summary>
    internal sealed class KlangMusicData
    {
        internal readonly KlangId Id;
        internal readonly double Bpm, SecondsPerBar;
        internal readonly int BeatsPerBar, BeatUnit;
        internal readonly KlangSegmentData[] Segments;
        internal readonly ulong[] StemIds;
        internal readonly int[] StemParameters; // engine parameter table, -1 for none
        internal readonly float[] StemGainDb; // authored first, then whatever SetStemGain asked for
        internal readonly float[] SentGain;
        internal readonly KlangTransitionData[] Transitions;
        internal readonly KlangStingerData[] Stingers;

        internal KlangMusicData(KlangCompiledBank bank, int row, KlangClipStore clips, KlangParameterTable parameters)
        {
            KlangCompiledTrack track = bank.Tracks[row];
            int[] clipOfRow = clips.AddAll(bank);
            (Id, Bpm, BeatsPerBar, BeatUnit, SecondsPerBar) = (track.Id, track.Bpm, track.BeatsPerBar, track.BeatUnit, track.SecondsPerBar);

            int stems = track.Stems.Count;
            StemIds = new ulong[stems];
            StemParameters = new int[stems];
            StemGainDb = new float[stems];
            SentGain = new float[stems];
            for (int i = 0; i < stems; i++)
            {
                KlangCompiledStem stem = bank.Stems[track.Stems.First + i];
                StemIds[i] = stem.Id.Value;
                StemGainDb[i] = KlangMath.GainToFaderDb(stem.Gain);
                StemParameters[i] = stem.Parameter.IsValid ? parameters.Add(stem.Parameter) : -1;
            }

            Segments = new KlangSegmentData[track.Segments.Count];
            for (int s = 0; s < Segments.Length; s++)
            {
                KlangCompiledSegment authored = bank.Segments[track.Segments.First + s];
                var segment = new KlangSegmentData { Id = authored.Id, Bars = authored.Bars, Loop = authored.Loop != 0, Clips = new int[stems], NativeStems = new int[stems] };
                int native = 0;
                for (int i = 0; i < stems; i++)
                {
                    int clip = i < authored.Clips.Count ? bank.Ints[authored.Clips.First + i] : -1;
                    segment.Clips[i] = clip >= 0 ? clipOfRow[clip] : -1;
                    segment.NativeStems[i] = segment.Clips[i] >= 0 ? native++ : -1;
                }

                var exits = new SortedSet<int>(); // the same bar may be listed twice
                foreach (int bar in bank.Ints.Slice(authored.ExitBars.First, authored.ExitBars.Count)) exits.Add(bar);
                segment.ExitBars = new int[exits.Count];
                exits.CopyTo(segment.ExitBars);
                Segments[s] = segment;
            }

            Transitions = new KlangTransitionData[track.Transitions.Count];
            for (int i = 0; i < Transitions.Length; i++)
            {
                KlangCompiledTransition rule = bank.Transitions[track.Transitions.First + i];
                Transitions[i] = new KlangTransitionData { From = rule.From, To = rule.To, Via = rule.Via, At = rule.At, Fade = rule.FadeSeconds, KeepPosition = rule.KeepPosition != 0 };
            }

            Stingers = new KlangStingerData[track.Stingers.Count];
            for (int i = 0; i < Stingers.Length; i++)
            {
                KlangCompiledStinger stinger = bank.Stingers[track.Stingers.First + i];
                Stingers[i] = new KlangStingerData { Id = stinger.Id, Clip = stinger.Clip >= 0 ? clipOfRow[stinger.Clip] : -1, At = stinger.At, DuckDb = stinger.DuckDb };
            }
        }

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

        /// <summary>The most specific rule wins: both ends named, then the target, then the source, then none. -1 when no rule fits.</summary>
        internal int FindRule(int from, int to)
        {
            int best = -1, bestScore = -1;
            for (int i = 0; i < Transitions.Length; i++)
            {
                ref readonly KlangTransitionData rule = ref Transitions[i];
                if ((rule.From >= 0 && rule.From != from) || (rule.To >= 0 && rule.To != to)) continue;
                int score = (rule.To >= 0 ? 2 : 0) + (rule.From >= 0 ? 1 : 0);
                if (score > bestScore) { best = i; bestScore = score; }
            }

            return best;
        }

        /// <summary>Where a segment that does not loop goes on: the first rule that starts at it. -1 ends the music.</summary>
        internal int FindFollower(int segment)
        {
            foreach (KlangTransitionData rule in Transitions) if (rule.From == segment && rule.To >= 0) return rule.To;
            return -1;
        }
    }
}
