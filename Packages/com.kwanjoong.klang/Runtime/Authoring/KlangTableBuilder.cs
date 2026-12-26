#nullable enable
using System;
using System.Collections.Generic;
using UnityEngine;
using Mode = Klang.Authoring.KlangModalSynthNode.Mode;

namespace Klang.Authoring
{
    /// <summary>
    /// The shared side tables of a compile. Clip rows are numbered in the order of first use, which depends only on the
    /// content, so a baked file and the bank it came from agree on them.
    /// </summary>
    internal sealed class KlangTableBuilder
    {
        internal readonly List<AudioClip?> Clips = new List<AudioClip?>();
        /// <summary>Rows of other tables: node children and clip variants.</summary>
        internal readonly List<int> Links = new List<int>();
        internal readonly List<Mode> Modes = new List<Mode>();
        internal readonly List<float> Values = new List<float>();
        internal readonly List<KlangId> Ids = new List<KlangId>();
        internal readonly List<float> CurvePoints = new List<float>();
        internal readonly List<float> RolloffPoints = new List<float>();

        private readonly Dictionary<AudioClip, int> _clipRows = new Dictionary<AudioClip, int>();

        /// <summary>-1 for a missing clip.</summary>
        internal int AddClip(AudioClip? clip)
        {
            if (clip == null) return -1;
            if (_clipRows.TryGetValue(clip, out int row)) return row;
            row = Clips.Count;
            Clips.Add(clip);
            _clipRows.Add(clip, row);
            return row;
        }

        /// <summary>Variants of one layer. Missing clips are left out, so a random pick never lands on silence.</summary>
        internal KlangSlice AddClips(List<AudioClip?> clips)
        {
            int first = Links.Count;
            foreach (AudioClip? clip in clips)
            {
                int row = AddClip(clip);
                if (row >= 0) Links.Add(row);
            }

            return Slice(first, Links.Count);
        }

        internal KlangSlice AddModes(ReadOnlySpan<Mode> modes)
        {
            int first = Modes.Count;
            foreach (Mode mode in modes) Modes.Add(mode);
            return Slice(first, Modes.Count);
        }

        /// <summary>Authored modes, cut to 16 and forced into ranges the resonator is stable in.</summary>
        internal KlangSlice AddModes(List<Mode> modes)
        {
            int first = Modes.Count;
            for (int i = 0; i < modes.Count && i < KlangMaterialPresets.MaxModes; i++)
            {
                Modes.Add(new Mode
                {
                    frequencyHz = KlangUnits.Clamp(modes[i].frequencyHz, 10f, 20000f, 1000f),
                    relativeGain = KlangUnits.Clamp(modes[i].relativeGain, 0f, 4f, 0f),
                    t60Seconds = KlangUnits.Clamp(modes[i].t60Seconds, 0.001f, 30f, 0.1f),
                });
            }

            return Slice(first, Modes.Count);
        }

        /// <summary>An empty slice always starts at 0, so equal content gives equal bytes.</summary>
        internal static KlangSlice Slice(int first, int end) => end == first ? default : new KlangSlice(first, end - first);
    }
}
