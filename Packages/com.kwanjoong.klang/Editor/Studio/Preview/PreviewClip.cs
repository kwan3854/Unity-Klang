#nullable enable
using System;
using System.Collections.Generic;
using UnityEditor;
using UnityEngine;

namespace Klang.Editor.Studio
{
    /// <summary>Decoded mono copy of an AudioClip, for the preview and for waveforms.</summary>
    internal sealed class PreviewClip
    {
        private static readonly Dictionary<AudioClip, PreviewClip> Cache = new Dictionary<AudioClip, PreviewClip>();

        public readonly float[] Mono;
        public readonly int SampleRate;
        /// <summary>Set when Unity cannot hand out the samples, for example of a streaming clip.</summary>
        public readonly bool Unreadable;
        private Vector2[]? _peaks;

        private PreviewClip(float[] mono, int sampleRate, bool unreadable) { Mono = mono; SampleRate = sampleRate; Unreadable = unreadable; }

        public static long CachedBytes
        {
            get { long sum = 0; foreach (PreviewClip clip in Cache.Values) sum += clip.Mono.Length * sizeof(float); return sum; }
        }

        public static void ClearCache() => Cache.Clear();

        public static PreviewClip Of(AudioClip clip)
        {
            if (Cache.TryGetValue(clip, out PreviewClip? cached) && cached.IsCurrent(clip)) return cached;
            return Cache[clip] = Decode(clip);
        }

        // A reimport keeps the object and changes its length.
        private bool IsCurrent(AudioClip clip) => Unreadable || Mono.Length == clip.samples;

        private static PreviewClip Decode(AudioClip clip)
        {
            if (clip.loadType == AudioClipLoadType.Streaming) return new PreviewClip(Array.Empty<float>(), clip.frequency, true);
            if (clip.loadState != AudioDataLoadState.Loaded) clip.LoadAudioData();
            var interleaved = new float[clip.samples * clip.channels];
            if (interleaved.Length == 0 || !clip.GetData(interleaved, 0)) return new PreviewClip(Array.Empty<float>(), clip.frequency, true);
            if (clip.channels == 1) return new PreviewClip(interleaved, clip.frequency, false);
            var mono = new float[clip.samples];
            for (int i = 0; i < mono.Length; i++)
            {
                float sum = 0f;
                for (int c = 0; c < clip.channels; c++) sum += interleaved[i * clip.channels + c];
                mono[i] = sum / clip.channels;
            }
            return new PreviewClip(mono, clip.frequency, false);
        }

        /// <summary>256 columns of minimum and maximum.</summary>
        public Vector2[] Peaks => _peaks ??= PeaksOf(Mono, Mono.Length, 256);

        public static Vector2[] PeaksOf(float[] mono, int length, int columns)
        {
            var peaks = new Vector2[columns];
            if (length == 0) return peaks;
            for (int c = 0; c < columns; c++)
            {
                int from = (int)((long)c * length / columns), to = Math.Max(from + 1, (int)((long)(c + 1) * length / columns));
                float low = 0f, high = 0f;
                for (int i = from; i < to && i < length; i++) { low = Mathf.Min(low, mono[i]); high = Mathf.Max(high, mono[i]); }
                peaks[c] = new Vector2(low, high);
            }
            return peaks;
        }
    }
}
