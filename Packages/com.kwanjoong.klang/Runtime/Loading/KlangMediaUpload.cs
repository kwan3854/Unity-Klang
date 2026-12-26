#nullable enable
using System;
using System.Diagnostics;
using System.IO;
using Klang.Authoring;
using Klang.Native;
using UnityEngine;
using static Klang.Native.KlangAbi;

namespace Klang
{
    /// <summary>One bank on one native engine. Native event cookies include the generation so a
    /// delayed notification cannot complete a new load at the same clip index.</summary>
    internal sealed unsafe class KlangMediaUpload
    {
        internal readonly KlangCompiledBank Bank;
        internal readonly KlangMediaSource? Source;
        internal readonly int Generation;
        internal readonly bool Primary;
        internal bool Uses(KlangClipStore clips) => ReferenceEquals(clips, _store);
        internal readonly int[] Slots;
        private readonly KlangClipStore _store;
        private readonly ulong[] _ids;
        private readonly bool[] _ready;
        private KlangMediaReader? _reader;
        private float[]? _pcm;
        private int _next, _completed, _pendingRelease;
        internal ulong RetireAfter;
        internal bool Retiring;
        internal Action? Released;
        internal KlangError Error = KlangError.None;
        internal KlangLoadState State = KlangLoadState.Loading;
        internal float Progress => Slots.Length == 0 ? 1 : _completed / (float)Slots.Length;
        internal bool Streams { get; }

        internal KlangMediaUpload(KlangCompiledBank bank, KlangClipStore store, int generation, bool primary, bool original)
        {
            Bank = bank;
            Source = original ? null : bank.MediaSource;
            Primary = primary;
            Generation = generation;
            Slots = store.Reserve(bank, Source);
            _store = store;
            _ids = new ulong[Slots.Length];
            _ready = new bool[Slots.Length];
            int largest = 0;
            if (Source != null)
            {
                foreach (var row in Source.Rows)
                {
                    if (row.Storage >= 3) Streams = true;
                    else largest = Math.Max(largest, (int)row.Bytes);
                }
                if (largest > 0 && Source.FilePath != null)
                {
                    _reader = new KlangMediaReader(Source, largest);
                }
            }
            else
            {
                foreach (AudioClip? clip in bank.Clips)
                {
                    if (clip == null || clip.channels > 2 || clip.samples <= 0 || clip.samples > int.MaxValue / clip.channels)
                    { Fail(KlangError.UnsupportedFormat); return; }
                    largest = Math.Max(largest, clip.samples * clip.channels);
                    if (clip.loadState == AudioDataLoadState.Unloaded) clip.LoadAudioData();
                }
                _pcm = new float[largest];
            }
        }

        internal void Fail(KlangError error)
        {
            Close();
            State = KlangLoadState.Failed;
            Error = error;
            foreach (int slot in Slots) _store.Publish(slot, 0, error);
        }

        internal void Close() { _reader?.Close(); _reader = null; _pcm = null; }

        internal void Notify(int row, bool release, uint detail)
        {
            if ((uint)row >= _ids.Length || _ids[row] == 0) return;
            if (release)
            {
                _ids[row] = 0;
                _pendingRelease--;
            }
            else if (!Retiring)
            {
                if (detail != 0) Fail(KlangResult.MapNative(-(int)detail));
                else if (!_ready[row]) { _ready[row] = true; _completed++; }
            }
        }

        internal void Pump(KlangBackend api, ulong engine, bool highQuality, long deadline)
        {
            if (State != KlangLoadState.Loading) return;
            while (_next < Slots.Length && Stopwatch.GetTimestamp() < deadline)
            {
                int row = _next;
                ulong cookie = ((ulong)(uint)Generation << 32) | (uint)row;
                int status;
                try
                {
                    status = Source == null ? UploadOriginal(api, engine, highQuality, row, cookie) : UploadMedia(api, engine, highQuality, row, cookie);
                }
                catch (Exception e) when (e is IOException || e is UnauthorizedAccessException)
                { Fail(KlangError.CorruptAsset); return; }
                if (status == KLANG_STATUS_COMMAND_RING_FULL) return;
                if (status != 0) { Fail(KlangResult.MapNative(status)); return; }
                _next++;
                if (Source == null || Source.Rows[row].Storage <= 2) Notify(row, false, 0);
            }
            if (_next == Slots.Length) Close();
            if (_completed != Slots.Length) return;
            for (int i = 0; i < Slots.Length; i++) _store.Publish(Slots[i], _ids[i], KlangError.None);
            State = KlangLoadState.Ready;
        }

        private int UploadOriginal(KlangBackend api, ulong engine, bool highQuality, int i, ulong cookie)
        {
            AudioClip? clip = Bank.Clips[i];
            if (clip == null || clip.loadState == AudioDataLoadState.Failed || clip.loadType == AudioClipLoadType.Streaming) return KLANG_STATUS_UNSUPPORTED_FORMAT;
            if (clip.loadState != AudioDataLoadState.Loaded) return KLANG_STATUS_COMMAND_RING_FULL;
            if (!clip.GetData(_pcm.AsSpan(0, clip.samples * clip.channels), 0)) return KLANG_STATUS_UNSUPPORTED_FORMAT;
            fixed (float* p = _pcm) return Pcm(api, engine, i, cookie, p, clip.channels, highQuality);
        }

        private int Pcm(KlangBackend api, ulong engine, int i, ulong cookie, void* data, int channels, bool highQuality)
        {
            ref var entry = ref _store.Entries[Slots[i]];
            var desc = new NativeClipDesc
            {
                struct_size = (uint)sizeof(NativeClipDesc), format = KLANG_FORMAT_F32, channels = (uint)channels,
                flags = (highQuality ? KLANG_CLIP_FLAG_HQ_2X : 0) | (Source?.Rows[i].Flags ?? 0), sample_rate = (uint)entry.Rate,
                frame_count = (ulong)entry.Frames, user_data = cookie
            };
            return api.ClipCreate(engine, &desc, data, out _ids[i]);
        }

        private int UploadMedia(KlangBackend api, ulong engine, bool highQuality, int i, ulong cookie)
        {
            var source = Source!;
            ref readonly KlangMediaRow row = ref source.Rows[i];
            var desc = new NativeEncodedClipDesc
            {
                struct_size = (uint)sizeof(NativeEncodedClipDesc), storage = (uint)row.Storage - 1,
                channels = (uint)row.Channels, sample_rate = (uint)row.Rate, frame_count = row.Frames,
                loop_start_frame = row.LoopStart, loop_end_frame = row.LoopEnd, rms_db = row.RmsDb, user_data = cookie
            };
            if (row.Storage >= 3 && source.PathUtf8 != null)
            {
                fixed (byte* path = source.PathUtf8) return api.ClipCreateFile(engine, &desc, path, row.Offset, row.Bytes, out _ids[i]);
            }
            byte* data;
            if (source.Borrowed)
            {
                data = source.Pointer + (long)row.Offset;
                desc.flags = KLANG_ENCODED_FLAG_BORROW;
            }
            else
            {
                if (_reader == null) return KLANG_STATUS_INVALID_STATE;
                int result = _reader.Get(i, out data);
                if (result <= 0) return result == 0 ? KLANG_STATUS_COMMAND_RING_FULL : KLANG_STATUS_UNSUPPORTED_FORMAT;
            }
            return row.Storage == 1 ? Pcm(api, engine, i, cookie, data, row.Channels, highQuality)
                : api.ClipCreateEncoded(engine, &desc, data, row.Bytes, out _ids[i]);
        }

        internal void BeginRelease(ulong at)
        {
            Retiring = true;
            RetireAfter = at;
            _reader?.Cancel();
            _next = 0;
        }

        internal bool Drain(KlangBackend api, ulong engine, long deadline)
        {
            while (_next < _ids.Length && Stopwatch.GetTimestamp() < deadline)
            {
                if (_ids[_next] != 0)
                {
                    int result = api.ClipDestroy(engine, _ids[_next]);
                    if (result != 0) return false;
                    _pendingRelease++;
                }
                _next++;
            }
            return _next == _ids.Length && _pendingRelease == 0 && _reader?.Pending != true;
        }

        internal void Complete()
        {
            Close();
            _store.Forget(Bank);
            State = KlangLoadState.Released;
            var release = Released;
            Released = null;
            release?.Invoke();
        }
    }
}
