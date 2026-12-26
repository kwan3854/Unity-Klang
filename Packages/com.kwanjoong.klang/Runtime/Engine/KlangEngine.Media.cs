#nullable enable
using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.Threading;
using Klang.Authoring;
using Klang.Native;
using static Klang.Native.KlangAbi;

namespace Klang
{
    public sealed unsafe partial class KlangEngine
    {
        private List<KlangMediaUpload>? _uploads;
        private int _nextUpload, _nextTicket;

        internal KlangBankTicket NextBankTicket()
        {
            if (++_nextTicket <= 0) _nextTicket = 1;
            return new KlangBankTicket(Token, _nextTicket);
        }
        private bool _streaming;
        public ulong StreamUnderruns { get; private set; }

        partial void StartMedia()
        {
            _streaming = false;
            StreamUnderruns = 0;
            if (_tables.MediaSource != null) RegisterMedia(_tables, true);
        }

        private KlangMediaUpload RegisterMedia(KlangCompiledBank bank, bool primary)
        {
            if (++_nextUpload <= 0) _nextUpload = 1;
            bool original = !Has(KLANG_CAP_ENCODED_CLIPS);
            if (_config.highQualityResampling)
                foreach (var row in bank.Media) original |= row.Storage != KlangClipStorage.PcmInRam;
            var upload = new KlangMediaUpload(bank, _clips, _nextUpload, primary, original);
            (_uploads ??= new List<KlangMediaUpload>()).Add(upload);
            if (!upload.Streams) return upload;
            if (!_streaming)
            {
                NativeStreamingConfig cfg;
                int result = _api.StreamingDefault(&cfg);
                if (result == 0)
                {
                    cfg.max_streams = (uint)_config.maxMediaStreams;
                    cfg.ring_frames = 1u << 14;
                    result = _api.SetStreaming(_engine, &cfg);
                }
                if (result != 0) { upload.Fail(KlangResult.MapNative(result)); return upload; }
                _streaming = true;
                NativeEngineInfo info;
                if (_api.Info(_engine, &info) == 0) _nativeBytes = (long)info.memory_bytes;
            }
            return upload;
        }

        /// <summary>Attach additive banks without stopping another bank's music or rebuilding the native engine.</summary>
        internal KlangResult<KlangMediaUpload> BeginMedia(KlangCompiledBank bank)
        {
            if (_engine == 0) return KlangError.EngineNotRunning;
            if (bank.Id == BankId) return KlangError.InvalidState;
            if (_uploads != null)
                foreach (var active in _uploads) if (active.Bank.Id == bank.Id) return KlangError.InvalidState;
            foreach (var row in bank.Events) if (_events.ContainsKey(row.Id.Value)) return KlangError.InvalidState;
            foreach (var row in bank.Tracks) if (_tracks.ContainsKey(row.Id.Value)) return KlangError.InvalidState;
            var upload = RegisterMedia(bank, false);
            _compiler.Open(bank);
            for (int i = 0; i < bank.Events.Length; i++)
            {
                KlangEventData data = _compiler.Read(i);
                _events.Add(data.Id.Value, data);
            }
            UploadPatches();
            foreach (var row in bank.Events) Bind(_events[row.Id.Value]);
            for (int i = 0; i < bank.Tracks.Length; i++)
                _tracks.Add(bank.Tracks[i].Id.Value, new KlangMusicData(bank, i, _clips, _parameters));
            _tracksWaiting |= bank.Tracks.Length != 0;
            return upload;
        }

        internal void ReleaseMedia(KlangMediaUpload upload)
        {
            if (upload.Retiring || upload.State == KlangLoadState.Released) return;
            bool fading = false;
            foreach (var row in upload.Bank.Events)
            {
                if (!_events.TryGetValue(row.Id.Value, out var data)) continue;
                while (data.FirstInstance >= 0) { StopInstance(data.FirstInstance, 20f); fading = true; }
                _events.Remove(row.Id.Value);
            }
            foreach (var row in upload.Bank.Tracks)
            {
                if (!_tracks.TryGetValue(row.Id.Value, out var track)) continue;
                if (_music == track) { StopTrack(0.02f); fading = true; }
                foreach (var segment in track.Segments)
                    if (segment.Track != 0) _replaced.Add((segment.Track, _clock + (ulong)(_sampleRate / 50)));
                _tracks.Remove(row.Id.Value);
            }
            DropUnusedPatches();
            upload.BeginRelease(fading ? _clock + (ulong)(_sampleRate / 50) : _clock);
        }

        partial void UpdateMedia()
        {
            if (_uploads == null || _uploads.Count == 0) return;
            long deadline = 0;
            for (int i = _uploads.Count - 1; i >= 0; i--)
            {
                KlangMediaUpload upload = _uploads[i];
                if (!upload.Retiring && upload.State != KlangLoadState.Loading) continue;
                // Leave time for publishing the last ids and returning to the frame.
                if (deadline == 0) deadline = Stopwatch.GetTimestamp() + Stopwatch.Frequency * 4 / 10000;
                if (upload.Retiring)
                {
                    if (_clock < upload.RetireAfter || !upload.Drain(_api, _engine, deadline)) continue;
                    _uploads.RemoveAt(i);
                    upload.Complete();
                }
                else
                {
                    upload.Pump(_api, _engine, _config.highQualityResampling, deadline);
                    if (upload.State == KlangLoadState.Ready && upload.Bank.Tracks.Length != 0) UploadTracks();
                }
            }
        }

        partial void StopMedia()
        {
            if (_uploads == null) return;
            foreach (var upload in _uploads)
            {
                upload.Close();
                if (upload.Primary) continue;
                if (!upload.Retiring && upload.Uses(_clips)) ReleaseMedia(upload);
                // StopFeatures runs immediately before Destroy. The next main-thread turn
                // runs after Destroy has joined the worker, including on a device reset.
                if (SynchronizationContext.Current is { } context)
                    context.Post(static state => ((KlangMediaUpload)state).Complete(), upload);
                else if (upload.Released == null) upload.Complete();
                else CompleteAfterDestroy(upload);
            }
            _uploads.Clear();
        }

        private static void CompleteAfterDestroy(KlangMediaUpload upload) =>
            UnityEngine.Awaitable.NextFrameAsync().GetAwaiter().OnCompleted(upload.Complete);

        private void MediaEvent(in NativeEvent e, bool release)
        {
            int generation = (int)(e.user_data >> 32);
            if (generation == 0 || _uploads == null) return;
            foreach (var upload in _uploads)
                if (upload.Generation == generation) { upload.Notify((int)(uint)e.user_data, release, e.detail); break; }
        }

        partial void OnClipReady(in NativeEvent e) => MediaEvent(e, false);
        partial void OnClipReleased(in NativeEvent e) => MediaEvent(e, true);
        partial void OnStreamUnderrun(in NativeEvent e) => StreamUnderruns++;
    }
}
