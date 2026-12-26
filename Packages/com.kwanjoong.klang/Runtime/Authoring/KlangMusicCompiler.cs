#nullable enable
using System;
using System.Collections.Generic;

namespace Klang.Authoring
{
    /// <summary>Flattens tracks and resolves every transition in advance, so a change of segment is one array read.</summary>
    internal static class KlangMusicCompiler
    {
        internal static void Compile(List<KlangMusicTrackSO> assets, KlangCompiledBank result, KlangTableBuilder tables, List<int> ints)
        {
            var stems = new List<KlangCompiledStem>();
            var segments = new List<KlangCompiledSegment>();
            var transitions = new List<KlangCompiledTransition>();
            var stingers = new List<KlangCompiledStinger>();
            result._tracks = new KlangCompiledTrack[assets.Count];
            for (int i = 0; i < assets.Count; i++)
            {
                KlangMusicTrackSO asset = assets[i];
                int firstStem = stems.Count, firstSegment = segments.Count, firstTransition = transitions.Count, firstStinger = stingers.Count;
                foreach (KlangMusicTrackSO.Stem stem in asset.stems)
                    stems.Add(new KlangCompiledStem { Id = KlangId.From(stem.name), Parameter = KlangRtpcId.From(stem.parameter), Gain = KlangUnits.Gain(stem.gainDb) });
                foreach (KlangMusicTrackSO.Segment segment in asset.segments) segments.Add(Segment(segment, tables, ints));
                foreach (KlangMusicTrackSO.Stinger stinger in asset.stingers)
                    stingers.Add(new KlangCompiledStinger { Id = KlangId.From(stinger.name), Clip = tables.AddClip(stinger.clip), At = stinger.at, DuckDb = stinger.duckDb });

                result._tracks[i] = new KlangCompiledTrack
                {
                    Id = asset.Id, Bpm = asset.bpm, BeatsPerBar = asset.beatsPerBar, BeatUnit = asset.beatUnit,
                    TransitionTable = Transitions(asset, transitions, ints),
                    Stems = KlangTableBuilder.Slice(firstStem, stems.Count), Segments = KlangTableBuilder.Slice(firstSegment, segments.Count),
                    Transitions = KlangTableBuilder.Slice(firstTransition, transitions.Count), Stingers = KlangTableBuilder.Slice(firstStinger, stingers.Count),
                };
            }

            result._stems = stems.ToArray();
            result._segments = segments.ToArray();
            result._transitions = transitions.ToArray();
            result._stingers = stingers.ToArray();
        }

        private static KlangCompiledSegment Segment(KlangMusicTrackSO.Segment segment, KlangTableBuilder tables, List<int> ints)
        {
            int firstClip = ints.Count;
            foreach (UnityEngine.AudioClip? clip in segment.clips) ints.Add(tables.AddClip(clip));
            int firstExit = ints.Count;
            var exits = new List<int>(segment.exitBars);
            exits.Sort();
            ints.AddRange(exits);
            return new KlangCompiledSegment
            {
                Id = KlangId.From(segment.name), Bars = segment.bars, Loop = segment.loop ? 1 : 0,
                Clips = KlangTableBuilder.Slice(firstClip, firstExit), ExitBars = KlangTableBuilder.Slice(firstExit, ints.Count),
            };
        }

        private static int Transitions(KlangMusicTrackSO asset, List<KlangCompiledTransition> into, List<int> ints)
        {
            var rules = new List<KlangCompiledTransition>();
            foreach (KlangMusicTrackSO.Transition rule in asset.transitions)
            {
                rules.Add(new KlangCompiledTransition
                {
                    From = Find(asset, rule.from), To = Find(asset, rule.to), Via = Find(asset, rule.via),
                    At = rule.at, FadeSeconds = rule.fadeSeconds, KeepPosition = rule.keepPosition ? (byte)1 : (byte)0,
                });
            }

            KlangAssetSO.Sort(rules, static (a, b) => a.From != b.From ? a.From.CompareTo(b.From) : a.To.CompareTo(b.To));
            int firstRule = into.Count, table = ints.Count, count = asset.segments.Count;
            into.AddRange(rules);
            for (int from = 0; from <= count; from++)
            {
                for (int to = 0; to < count; to++)
                {
                    int best = -1, bestScore = -1;
                    for (int i = 0; i < rules.Count; i++)
                    {
                        bool fromFits = rules[i].From < 0 || rules[i].From == from, toFits = rules[i].To < 0 || rules[i].To == to;
                        int score = (rules[i].To < 0 ? 0 : 2) + (rules[i].From < 0 ? 0 : 1);
                        if (!fromFits || !toFits || score <= bestScore) continue;
                        best = firstRule + i;
                        bestScore = score;
                    }

                    ints.Add(best);
                }
            }

            return table;
        }

        private static int Find(KlangMusicTrackSO asset, string? name)
            => string.IsNullOrEmpty(name) ? -1 : asset.segments.FindIndex(segment => string.Equals(segment.name, name, StringComparison.Ordinal));
    }
}
