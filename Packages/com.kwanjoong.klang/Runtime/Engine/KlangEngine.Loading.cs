#nullable enable
using System;
using System.Collections.Generic;
using Klang.Authoring;
using Klang.Native;
using UnityEngine;

namespace Klang
{
    public sealed unsafe partial class KlangEngine
    {
        private readonly KlangParameterTable _parameters;
        private readonly Dictionary<ulong, KlangEventData> _events = new Dictionary<ulong, KlangEventData>();
        /// <summary>The distance curves in the slots of the native engine: whose they are, and their points.</summary>
        private readonly List<(ulong Id, float[] Points)> _curves = new List<(ulong, float[])>();
        private KlangBankSO? _bank;
        private KlangCompiledBank _tables = null!;
        private KlangClipStore _clips = null!;
        private KlangEventCompiler _compiler = null!;
        private KlangFoleyTable _foley = null!;
        private ulong[] _patches = Array.Empty<ulong>();
        private bool _tracksWaiting, _reportedMissingFeature;

        /// <summary>The bank the engine was given as assets. Null for a baked bank and without a bank.</summary>
        public KlangBankSO? Bank => _bank;
        /// <summary>The bank that is loaded, authored or baked.</summary>
        public KlangId BankId => _tables.Id;
        /// <summary>Clips whose samples Unity is still loading. Events that need them return <see cref="KlangError.BankNotLoaded"/>.</summary>
        public int ClipsLoading => _clips.Waiting;

        /// <summary>
        /// Replaces everything that is loaded and stops what plays. The assets are compiled as they are now, unsaved edits
        /// included. Null leaves only procedural Foley and voice chat.
        /// </summary>
        public KlangResult LoadBank(KlangBankSO? bank)
        {
            if (_engine == 0UL) return KlangError.EngineNotRunning;
            Compile(bank);
            return Reload();
        }

        /// <summary>The same for a baked bank: <c>KlangBankFiles.Load</c> or <see cref="KlangCompiledBank.FromBytes"/>.</summary>
        public KlangResult LoadBank(KlangCompiledBank bank)
        {
            if (_engine == 0UL) return KlangError.EngineNotRunning;
            if (bank == null) return KlangError.InvalidArgument;
            _bank = null;
            Read(bank);
            return Reload();
        }

        private KlangResult Reload()
        {
            KlangError error = Rebuild();
            return error == KlangError.None ? KlangResult.Ok : error;
        }

        public bool HasEvent(KlangId id) => _events.ContainsKey(id.Value);

        /// <summary>Compiles the assets and reads the result. Touches no native state.</summary>
        private void Compile(KlangBankSO? bank)
        {
            _bank = bank;
            var report = new KlangReport();
            Read(bank != null ? KlangBankCompiler.Compile(bank, report).Value : KlangBankCompiler.Procedural());
            LogErrors(report);
            if (bank == null) return;
            // Left out by the compiler: known, but not playable.
            foreach (KlangEventSO? asset in bank.events)
                if (asset != null && asset.Id.IsValid && !_events.ContainsKey(asset.Id.Value)) _events.Add(asset.Id.Value, new KlangEventData { Id = asset.Id });
        }

        private static void LogErrors(KlangReport report)
        {
            foreach (KlangIssue issue in report.Issues) if (issue.Severity == KlangSeverity.Error) KlangLog.Content(issue.ToString(), issue.Context);
        }

        /// <summary>A compiled bank to the data the engine plays from. Baked files and assets both end up here.</summary>
        private void Read(KlangCompiledBank bank)
        {
            _tables = bank;
            _clips = new KlangClipStore();
            if (bank.MediaSource != null) _clips.Reserve(bank, bank.MediaSource);
            _compiler = new KlangEventCompiler(_clips, _parameters);
            _compiler.Open(bank);
            _events.Clear();
            _tracks.Clear();
            for (int i = 0; i < bank.Events.Length; i++) _events[bank.Events[i].Id.Value] = _compiler.Read(i);
            for (int i = 0; i < bank.Tracks.Length; i++) _tracks[bank.Tracks[i].Id.Value] = new KlangMusicData(bank, i, _clips, _parameters);
            _foley = new KlangFoleyTable(bank, _clips, _compiler);
            _mixerTables = bank;
            _snapshotRows.Clear();
            for (int i = 0; i < bank.Snapshots.Length; i++) _snapshotRows.Add(new KlangSnapshotRow(bank, i));
            _mixer = new KlangMixerData(_mixerTables, _snapshotRows, _api);
        }

        /// <summary>Plain data to native objects. Runs again for every new native engine.</summary>
        private void Upload()
        {
            _patches = Array.Empty<ulong>();
            UploadPatches();
            UploadFoleyPatches();
            _curves.Clear();
            _replaced.Clear();
            UploadModulation();
            foreach (KlangEventData data in _events.Values) Bind(data);
            UploadMixer(null);
            foreach (KlangMusicData track in _tracks.Values) foreach (KlangSegmentData segment in track.Segments) segment.Track = 0;
            _tracksWaiting = _tracks.Count > 0;
            FinishLoading();
            SendListener();
            SendRoom();
        }

        /// <summary>Uploads what Unity finished loading. Allocates only while something is still on its way.</summary>
        private void FinishLoading()
        {
            _clips.Pump(_api, _engine, _config.highQualityResampling);
            if (_tracksWaiting) UploadTracks();
        }

        /// <summary>Loading goes on after a refusal, so one missing feature or bad asset does not silence the rest.</summary>
        private bool Accept(int status, string what)
        {
            if (status == KlangAbi.KLANG_STATUS_OK) return true;
            if (status != KlangAbi.KLANG_STATUS_NOT_IMPLEMENTED) KlangLog.Content(what + " was refused by the engine (" + KlangResult.MapNative(status) + ").");
            else if (!_reportedMissingFeature)
            {
                _reportedMissingFeature = true;
                KlangLog.Content("this build of the native library does not have every feature yet; the first missing one is needed for " + what + ".");
            }

            return false;
        }

        private void UploadPatches()
        {
            if (_patches.Length < _compiler.Patches.Count) Array.Resize(ref _patches, _compiler.Patches.Count);
            for (int i = 0; i < _compiler.Patches.Count; i++)
            {
                if (_patches[i] != 0UL || !(_compiler.Patches[i] is { } modes)) continue;
                NativeSynthPatchDesc desc = KlangSynthTemplates.Patch(modes, _compiler.PatchMaterials[i]);
                // Without its own body the node still sounds like its material.
                _patches[i] = Accept(_api.PatchCreate(_engine, &desc, out ulong patch), "a custom modal body")
                    ? patch : KlangSynthTemplates.BuiltInPatch(_compiler.PatchMaterials[i]);
            }
        }

        /// <summary>Live editing makes a new body with every change of a mode, so the unused ones go.</summary>
        private void DropUnusedPatches()
        {
            for (int i = 0; i < _patches.Length; i++)
            {
                if (_patches[i] == 0UL || IsPatchUsed(i)) continue;
                if (_patches[i] >= KlangAbi.KLANG_SYNTH_BUILTIN_BASE * 2UL) _api.PatchDestroy(_engine, _patches[i]);
                _patches[i] = 0UL;
                _compiler.Patches[i] = null;
            }
        }

        private bool IsPatchUsed(int patch)
        {
            if (Array.IndexOf(_foley.CustomPatches, patch) >= 0) return true;
            foreach (KlangEventData data in _events.Values) foreach (KlangModalData modal in data.Modals) if (modal.CustomPatch == patch) return true;
            return false;
        }

        private void UploadFoleyPatches()
        {
            for (int i = 0; i < _foley.Patches.Length; i++)
            {
                int custom = _foley.CustomPatches[i];
                _foley.Patches[i] = custom >= 0 ? _patches[custom] : KlangSynthTemplates.BuiltInPatch((KlangMaterialKind)(i % KlangMatrixTable.Materials));
            }
        }

        /// <summary>Creates the native tracks whose clips have arrived.</summary>
        private void UploadTracks()
        {
            _tracksWaiting = false;
            foreach (KlangMusicData music in _tracks.Values)
            {
                foreach (KlangSegmentData segment in music.Segments)
                {
                    if (segment.Track != 0UL || segment.Error != KlangError.BankNotLoaded) continue;
                    UploadSegment(music, segment);
                    _tracksWaiting |= segment.Error == KlangError.BankNotLoaded;
                }
            }
        }

        private void UploadSegment(KlangMusicData music, KlangSegmentData segment)
        {
            var desc = new NativeMusicTrackDesc
            {
                struct_size = (uint)sizeof(NativeMusicTrackDesc), bus = KlangAbi.KLANG_BUS_MUSIC, bpm = music.Bpm, beats_per_bar = (uint)music.BeatsPerBar,
                beat_unit = (uint)music.BeatUnit, subdivisions = 1, user_data = segment.Id.Value,
            };
            int rate = 0;
            long frames = 0;
            for (int i = 0; i < segment.Clips.Length; i++)
            {
                if (segment.Clips[i] < 0) continue;
                ref KlangClipStore.Entry clip = ref _clips.Entries[segment.Clips[i]];
                if (clip.Id == 0UL) { segment.Error = clip.Error; return; }
                desc.stems[(int)desc.stem_count] = clip.Id;
                desc.stem_gain[(int)desc.stem_count++] = KlangMath.DbToGain(music.StemGainDb[i]);
                rate = clip.Rate;
                frames = Math.Max(frames, clip.Frames);
            }

            if (desc.stem_count == 0) { segment.Error = KlangError.AssetNotBaked; return; }
            segment.Seconds = frames / (float)rate;
            double bar = music.SecondsPerBar * rate;
            if (segment.Loop) desc.loop_end_frame = (ulong)Math.Min(frames, Math.Round(segment.Bars * bar));
            const int most = 256;
            NativeMusicMarker* markers = stackalloc NativeMusicMarker[most];
            foreach (int exit in segment.ExitBars)
            {
                double frame = Math.Round(exit * bar);
                if (desc.marker_count == most || frame > frames) break; // a clip that is too short has no such bar
                markers[desc.marker_count++] = new NativeMusicMarker { frame = (ulong)frame, marker_id = (uint)exit + 1u }; // 0 is no marker
            }

            int status = _api.TrackCreate(_engine, &desc, markers, out segment.Track);
            segment.Error = status == KlangAbi.KLANG_STATUS_OK ? KlangError.None : KlangResult.MapNative(status);
            if (!Accept(status, "segment " + (Array.IndexOf(music.Segments, segment) + 1) + " of a music track")) segment.Track = 0UL;
        }

        /// <summary>Fills in what depends on the native engine.</summary>
        private void Bind(KlangEventData data)
        {
            for (int i = 0; i < data.Modals.Length; i++) if (data.Modals[i].CustomPatch >= 0) data.Modals[i].Patch = _patches[data.Modals[i].CustomPatch];
            NativeSpatialParams spatial = _spatial;
            spatial.mode = (uint)data.Spatial;
            if (data.Attenuation is { } shape)
            {
                spatial.min_distance_m = shape.MinDistance;
                spatial.max_distance_m = shape.MaxDistance;
                spatial.cone_inner_deg = shape.InnerConeDegrees;
                spatial.cone_outer_deg = shape.OuterConeDegrees;
                spatial.cone_outer_gain = Mathf.Min(1f, shape.OuterConeGain);
                spatial.air_absorption = shape.AirAbsorption;
                spatial.doppler_factor = shape.Doppler;
                spatial.rolloff = (uint)shape.Model;
                if (shape.Model == KlangAttenuationSO.Model.Curve) spatial.rolloff_curve = CurveSlot(shape.Id.Value, data.Rolloff, ref spatial.rolloff);
            }

            data.SpatialTemplate = spatial;
            DefineEvent(data);
        }

        private uint CurveSlot(ulong id, float[] points, ref uint rolloff)
        {
            int slot = _curves.FindIndex(curve => curve.Id == id);
            if (slot >= 0 && points.AsSpan().SequenceEqual(_curves[slot].Points)) return (uint)slot;
            if (slot < 0)
            {
                if (_curves.Count == KlangAbi.KLANG_ROLLOFF_CURVES)
                {
                    KlangLog.Content("more than " + KlangAbi.KLANG_ROLLOFF_CURVES + " attenuation curves; the next one falls off linearly.");
                    rolloff = KlangAbi.KLANG_ROLLOFF_LINEAR;
                    return 0;
                }

                slot = _curves.Count;
                _curves.Add(default);
            }

            // An edited curve keeps its slot, so sounds that already play follow it.
            _curves[slot] = (id, points);
            fixed (float* gains = points) Accept(_api.SetRolloff(_engine, (uint)slot, gains, (uint)points.Length), "a distance curve");
            return (uint)slot;
        }
    }
}
