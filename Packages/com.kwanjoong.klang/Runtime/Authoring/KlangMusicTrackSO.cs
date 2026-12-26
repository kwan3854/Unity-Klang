#nullable enable
using System;
using System.Collections.Generic;
using UnityEngine;

namespace Klang.Authoring
{
    [CreateAssetMenu(menuName = "Klang/Music Track", fileName = "KlangMusicTrack")]
    public sealed class KlangMusicTrackSO : KlangAssetSO
    {
        [Serializable] public struct Stem { public string name; public float gainDb; [Tooltip("Optional: parameter that fades this stem")] public string parameter; }
        [Serializable] public sealed class Segment
        {
            public string name = "Intro";
            [Min(1)] public int bars = 8;
            public bool loop = true;
            [Tooltip("One clip per stem, same order and length")] public List<AudioClip?> clips = new List<AudioClip?>();
            [Tooltip("Bars where a NextMarker transition may leave")] public List<int> exitBars = new List<int>();
        }
        [Serializable] public struct Transition { public string from, to; public KlangQuantize at; public float fadeSeconds; [Tooltip("Optional bridge segment: runs as two transitions")] public string via; [Tooltip("Enter at the same bar and beat")] public bool keepPosition; }
        [Serializable] public struct Stinger { public string name; public AudioClip? clip; public KlangQuantize at; public float duckDb; }

        [Range(20f, 400f)] public float bpm = 120f;
        [Range(1, 16)] public int beatsPerBar = 4;
        [Tooltip("2, 4, 8 or 16")] public int beatUnit = 4;
        [Tooltip("Up to 8")] public List<Stem> stems = new List<Stem>();
        public List<Segment> segments = new List<Segment>();
        [Tooltip("An empty 'from' or 'to' matches any segment; the most specific rule wins")] public List<Transition> transitions = new List<Transition>();
        public List<Stinger> stingers = new List<Stinger>();

        /// <summary>Stems, segments and stingers keep their order: it means something. Exit bars and rules do not.</summary>
        public override bool Canonicalize()
        {
            bool changed = base.Canonicalize();
            foreach (Segment? segment in segments)
                if (segment != null) changed |= Sort(segment.exitBars, static (a, b) => a.CompareTo(b));
            return Sort(transitions, static (a, b) =>
            {
                int order = string.CompareOrdinal(a.from ?? "", b.from ?? "");
                return order != 0 ? order : string.CompareOrdinal(a.to ?? "", b.to ?? "");
            }) || changed;
        }

        protected override void CollectIssues(KlangReport report) => KlangMusicRules.Check(this, report);
    }
}
