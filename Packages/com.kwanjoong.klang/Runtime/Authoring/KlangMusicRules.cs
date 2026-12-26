#nullable enable
using System.Collections.Generic;
using UnityEngine;

namespace Klang.Authoring
{
    /// <summary>Checks an interactive track: names, the bar grid, and that every clip fits it to the sample.</summary>
    internal static class KlangMusicRules
    {
        internal const int MaxStems = 8;

        internal static void Check(KlangMusicTrackSO track, KlangReport report)
        {
            bool tempo = report.Range("bpm", track.bpm, 20f, 400f) & report.Range("beatsPerBar", track.beatsPerBar, 1, 16);
            if (track.beatUnit != 2 && track.beatUnit != 4 && track.beatUnit != 8 && track.beatUnit != 16)
            {
                report.Error(KlangIssueCode.OutOfRange, "beatUnit", "must be 2, 4, 8 or 16");
                tempo = false;
            }

            if (track.stems.Count > MaxStems) report.Error(KlangIssueCode.CapacityExceeded, "stems", track.stems.Count + " stems; a track has " + MaxStems);
            var stems = new HashSet<string>();
            for (int i = 0; i < track.stems.Count; i++)
            {
                Name(track.stems[i].name, "stems[" + i + "]", stems, report);
                report.Range("stems[" + i + "].gainDb", track.stems[i].gainDb, -80f, 12f);
            }

            var segments = new HashSet<string>();
            if (track.segments.Count == 0) report.Error(KlangIssueCode.EmptyGraph, "segments", "the track has no segments, so it cannot play");
            double secondsPerBar = tempo ? track.beatsPerBar * (4.0 / track.beatUnit) * 60.0 / track.bpm : 0.0;
            for (int i = 0; i < track.segments.Count; i++)
            {
                KlangMusicTrackSO.Segment? segment = track.segments[i];
                if (segment == null) { report.Error(KlangIssueCode.MissingReference, "segments[" + i + "]", "the segment is empty"); continue; }
                Name(segment.name, "segments[" + i + "]", segments, report);
                Segment(segment, track.stems.Count, secondsPerBar, report);
            }

            Transitions(track, segments, report);
            var stingers = new HashSet<string>();
            for (int i = 0; i < track.stingers.Count; i++)
            {
                string at = "stingers[" + i + "]";
                Name(track.stingers[i].name, at, stingers, report);
                if (track.stingers[i].clip == null) report.Error(KlangIssueCode.MissingClip, at + ".clip", "the clip is missing");
                report.Range(at + ".duckDb", track.stingers[i].duckDb, -80f, 0f);
                Quantize(track.stingers[i].at, at, report);
            }
        }

        private static void Name(string? name, string at, HashSet<string> seen, KlangReport report)
        {
            if (string.IsNullOrEmpty(name)) report.Error(KlangIssueCode.InvalidName, at + ".name", "a name is needed: the runtime finds it by the hash of the name");
            else if (!seen.Add(name!)) report.Error(KlangIssueCode.DuplicateEntry, at + ".name", "'" + name + "' is used twice");
        }

        private static void Quantize(KlangQuantize at, string field, KlangReport report)
        {
            if (at > KlangQuantize.NextMarker) report.Error(KlangIssueCode.OutOfRange, field + ".at", "unknown value " + (int)at);
        }

        private static void Segment(KlangMusicTrackSO.Segment segment, int stems, double secondsPerBar, KlangReport report)
        {
            string at = "segments[" + segment.name + "]";
            report.Range(at + ".bars", segment.bars, 1, 4096);
            if (segment.clips.Count != stems) report.Error(KlangIssueCode.CountMismatch, at + ".clips", segment.clips.Count + " clips for " + stems + " stems");
            foreach (int bar in segment.exitBars)
                if (bar < 0 || bar >= segment.bars) report.Error(KlangIssueCode.OutOfRange, at + ".exitBars", "bar " + bar + " is outside 0 to " + (segment.bars - 1));

            int present = 0;
            foreach (AudioClip? clip in segment.clips)
            {
                if (clip == null) continue;
                present++;
                if (secondsPerBar <= 0.0) continue;
                double expected = segment.bars * secondsPerBar * clip.frequency;
                long difference = clip.samples - (long)System.Math.Round(expected);
                if (difference != 0)
                {
                    report.Warn(KlangIssueCode.ClipLength, at + ".clips", "'" + clip.name + "' is " + System.Math.Abs(difference) + " samples too "
                        + (difference < 0 ? "short" : "long") + " for " + segment.bars + " bars; the loop will click or drift");
                }
            }

            if (present == 0 && stems > 0) report.Error(KlangIssueCode.MissingClip, at + ".clips", "every clip of the segment is missing");
        }

        private static void Transitions(KlangMusicTrackSO track, HashSet<string> segments, KlangReport report)
        {
            var pairs = new HashSet<(string, string)>();
            for (int i = 0; i < track.transitions.Count; i++)
            {
                KlangMusicTrackSO.Transition rule = track.transitions[i];
                string at = "transitions[" + i + "]", from = rule.from ?? "", to = rule.to ?? "", via = rule.via ?? "";
                if (from.Length > 0 && !segments.Contains(from)) report.Error(KlangIssueCode.MissingReference, at + ".from", "there is no segment '" + from + "'");
                if (to.Length > 0 && !segments.Contains(to)) report.Error(KlangIssueCode.MissingReference, at + ".to", "there is no segment '" + to + "'");
                if (via.Length > 0 && !segments.Contains(via)) report.Error(KlangIssueCode.MissingReference, at + ".via", "there is no segment '" + via + "'");
                if (!pairs.Add((from, to))) report.Error(KlangIssueCode.DuplicateEntry, at, "another rule has the same 'from' and 'to'");
                report.Range(at + ".fadeSeconds", rule.fadeSeconds, 0f, 600f);
                Quantize(rule.at, at, report);
            }
        }
    }
}
