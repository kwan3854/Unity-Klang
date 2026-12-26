#nullable enable
using System;
using System.Collections.Generic;
using Klang.Native;
using Unity.Collections;
using Unity.Collections.LowLevel.Unsafe;
using UnityEngine;

namespace Klang
{
    /// <summary>
    /// Copies AudioClips into the native engine, each one once. All clips of a load share one unmanaged buffer; the engine
    /// keeps its own copy. Clips that Unity is still loading in the background are picked up by <see cref="Pump"/>.
    /// </summary>
    internal sealed unsafe class KlangClipStore
    {
        private enum State : byte { Waiting, Ready, Failed }

        internal struct Entry { internal AudioClip Source; internal ulong Id; internal int Frames, Rate; internal float Seconds; internal KlangError Error; }

        private readonly Dictionary<AudioClip, int> _index = new Dictionary<AudioClip, int>();
        private readonly List<State> _states = new List<State>();
        internal Entry[] Entries = new Entry[64];

        internal int Count { get; private set; }
        internal int Waiting { get; private set; }
        internal long Bytes { get; private set; }

        /// <summary>Every clip of a bank. Returns the index of each clip row, -1 for a clip that is missing.</summary>
        internal int[] AddAll(Authoring.KlangCompiledBank bank)
        {
            var indices = new int[bank.Clips.Length];
            for (int row = 0; row < indices.Length; row++) indices[row] = bank.Clips[row] is { } clip && clip != null ? Add(clip) : -1;
            return indices;
        }

        internal int Add(AudioClip clip)
        {
            if (_index.TryGetValue(clip, out int index)) return index;
            index = Count++;
            if (index == Entries.Length) Array.Resize(ref Entries, index * 2);
            Entries[index] = new Entry { Source = clip, Frames = clip.samples, Rate = clip.frequency, Seconds = clip.length, Error = KlangError.BankNotLoaded };
            _index.Add(clip, index);
            _states.Add(State.Waiting);
            Waiting++;
            return index;
        }

        /// <summary>Forgets the native ids after the engine behind them is gone.</summary>
        internal void Invalidate()
        {
            for (int i = 0; i < Count; i++)
            {
                Entries[i].Id = 0;
                Entries[i].Error = KlangError.BankNotLoaded;
                _states[i] = State.Waiting;
            }

            Waiting = Count;
            Bytes = 0;
        }

        /// <summary>Uploads every clip whose samples are in memory.</summary>
        internal void Pump(KlangBackend api, ulong engine, bool highQuality)
        {
            if (Waiting == 0) return;
            int largest = 0;
            for (int i = 0; i < Count; i++)
            {
                if (_states[i] != State.Waiting || !IsLoaded(i)) continue;
                AudioClip clip = Entries[i].Source;
                largest = Math.Max(largest, clip.samples * clip.channels);
            }

            if (largest == 0) return;
            var buffer = new NativeArray<float>(largest, Allocator.Persistent, NativeArrayOptions.UninitializedMemory);
            try
            {
                for (int i = 0; i < Count; i++)
                {
                    if (_states[i] == State.Waiting && Entries[i].Source != null && Entries[i].Source.loadState == AudioDataLoadState.Loaded) Upload(i, api, engine, highQuality, buffer);
                }
            }
            finally { buffer.Dispose(); }
        }

        private bool IsLoaded(int index)
        {
            AudioClip clip = Entries[index].Source;
            if (clip == null) { Fail(index, KlangError.CorruptAsset, "was destroyed"); return false; }
            if (clip.loadState == AudioDataLoadState.Unloaded) clip.LoadAudioData();
            if (clip.loadState == AudioDataLoadState.Failed) Fail(index, KlangError.CorruptAsset, "failed to load");
            return clip.loadState == AudioDataLoadState.Loaded;
        }

        private void Upload(int index, KlangBackend api, ulong engine, bool highQuality, NativeArray<float> buffer)
        {
            AudioClip clip = Entries[index].Source;
            int samples = clip.samples * clip.channels;
            if (clip.channels > 2 || samples == 0) { Fail(index, KlangError.UnsupportedFormat, "has " + clip.channels + " channels; Klang plays mono and stereo"); return; }
            Span<float> pcm = buffer.AsSpan().Slice(0, samples);
            bool compressed = clip.loadType != AudioClipLoadType.DecompressOnLoad;
            // Unity cannot hand out compressed data. Depending on the format it refuses, or it returns zeros.
            if ((compressed && clip.loadType == AudioClipLoadType.Streaming) || !clip.GetData(pcm, 0) || (compressed && IsZero(pcm)))
            {
                Fail(index, KlangError.UnsupportedFormat, "is not readable; set its Load Type to 'Decompress On Load'");
                return;
            }

            var desc = new NativeClipDesc
            {
                struct_size = (uint)sizeof(NativeClipDesc), format = KlangAbi.KLANG_FORMAT_F32, channels = (uint)clip.channels,
                flags = highQuality ? KlangAbi.KLANG_CLIP_FLAG_HQ_2X : 0u, sample_rate = (uint)clip.frequency, frame_count = (ulong)clip.samples,
                user_data = (ulong)index,
            };
            KlangResult result = KlangResult.FromNative(api.ClipCreate(engine, &desc, buffer.GetUnsafeReadOnlyPtr(), out ulong id));
            if (result.IsError) { Fail(index, result.Error, "was refused by the engine (" + result.Error + ")"); return; }
            Entries[index].Id = id;
            Entries[index].Error = KlangError.None;
            Entries[index].Frames = clip.samples;
            Bytes += (long)samples * sizeof(float) * (highQuality ? 2 : 1);
            _states[index] = State.Ready;
            Waiting--;
        }

        private void Fail(int index, KlangError error, string problem)
        {
            _states[index] = State.Failed;
            Entries[index].Error = error;
            Waiting--;
            // A library without clip support refuses all of them; the engine reports that once.
            if (error == KlangError.NotImplemented) return;
            AudioClip clip = Entries[index].Source;
            KlangLog.Content("clip '" + (clip != null ? clip.name : "?") + "' " + problem + ".", clip);
        }

        private static bool IsZero(Span<float> pcm)
        {
            foreach (float sample in pcm) if (sample != 0f) return false;
            return true;
        }
    }
}
