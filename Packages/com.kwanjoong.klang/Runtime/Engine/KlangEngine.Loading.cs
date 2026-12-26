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
        private readonly Dictionary<KlangAttenuationSO, uint> _curves = new Dictionary<KlangAttenuationSO, uint>();
        private KlangBankSO? _bank;
        private KlangClipStore _clips = null!;
        private KlangEventCompiler _compiler = null!;
        private KlangFoleyTable _foley = null!;
        private ulong[] _patches = Array.Empty<ulong>();
        private bool _tracksWaiting, _reportedMissingFeature;

        public KlangBankSO? Bank => _bank;
        /// <summary>Clips whose samples Unity is still loading. Events that need them return <see cref="KlangError.BankNotLoaded"/>.</summary>
        public int ClipsLoading => _clips.Waiting;

        /// <summary>Replaces everything that is loaded and stops what plays. Null leaves only procedural Foley and voice chat.</summary>
        public KlangResult LoadBank(KlangBankSO? bank)
        {
            if (_engine == 0UL) return KlangError.EngineNotRunning;
            Compile(bank);
            KlangError error = Rebuild();
            return error == KlangError.None ? KlangResult.Ok : error;
        }

        /// <summary>
        /// Adds one event, or replaces it while the engine runs: live editing. Playing instances take over new gains and
        /// curves; when the graph itself changed, they fade out instead.
        /// </summary>
        public KlangResult LoadEvent(KlangEventSO asset)
        {
            if (_engine == 0UL) return KlangError.EngineNotRunning;
            if (asset == null) return KlangError.InvalidArgument;
            if (!asset.Id.IsValid) return KlangError.InvalidId;
            KlangEventData data = _compiler.Compile(asset);
            UploadPatches();
            Bind(data);
            _clips.Pump(_api, _engine, _config.highQualityResampling);
            if (_events.TryGetValue(data.Id.Value, out KlangEventData old))
            {
                bool same = old.SameShape(data);
                if (same) (data.Active, data.FirstInstance, data.LastInstance, data.LastPlay) = (old.Active, old.FirstInstance, old.LastInstance, old.LastPlay);
                for (int i = _activeCount - 1; i >= 0; i--)
                {
                    int index = _active[i];
                    ref KlangInstance instance = ref _instances[index];
                    if (instance.Event != old) continue;
                    if (same)
                    {
                        instance.Event = data;
                        instance.ParametersDirty = instance.MotionDirty = true;
                    }
                    else if (!instance.Stopping) StopInstance(index, 20f);
                }
            }

            _events[data.Id.Value] = data;
            DropUnusedPatches();
            return KlangResult.Ok;
        }

        public bool HasEvent(KlangId id) => _events.ContainsKey(id.Value);

        /// <summary>Assets to plain data. Touches no native state.</summary>
        private void Compile(KlangBankSO? bank)
        {
            _bank = bank;
            _clips = new KlangClipStore();
            _compiler = new KlangEventCompiler(_clips, _parameters);
            _events.Clear();
            _curves.Clear();
            _tracks.Clear();
            _foley = new KlangFoleyTable(bank != null ? bank.materials : null, _clips, _compiler);
            _mixer = new KlangMixerData(bank != null ? bank.mixer : null, bank != null ? bank.snapshots : null, _api);
            if (bank == null) return;
            foreach (KlangEventSO? asset in bank.events)
            {
                if (asset == null) continue;
                KlangEventData data = _compiler.Compile(asset);
                if (!data.Id.IsValid) KlangLog.Content("event '" + asset.name + "' has no key and cannot be played.", asset);
                else if (!_events.TryAdd(data.Id.Value, data)) KlangLog.Content("two events use the key '" + data.Key + "'; the first one wins.", asset);
            }

            foreach (KlangMusicTrackSO? asset in bank.music)
            {
                if (asset == null) continue;
                var track = new KlangMusicData(asset, _clips, _parameters);
                if (track.Id.IsValid && track.Segments.Length > 0) _tracks[track.Id.Value] = track;
                else KlangLog.Content("music track '" + asset.name + "' has no key or no segment.", asset);
            }
        }

        /// <summary>Plain data to native objects. Runs again for every new native engine.</summary>
        private void Upload()
        {
            _patches = Array.Empty<ulong>();
            UploadPatches();
            UploadFoleyPatches();
            foreach (KlangEventData data in _events.Values) Bind(data);
            foreach (KeyValuePair<KlangAttenuationSO, uint> curve in _curves) UploadCurve(curve.Key, curve.Value);
            UploadMixer();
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
            foreach (KlangFoleyCell cell in _foley.Cells) if (cell.CustomPatch == patch) return true;
            foreach (KlangEventData data in _events.Values) foreach (KlangModalData modal in data.Modals) if (modal.CustomPatch == patch) return true;
            return false;
        }

        private void UploadFoleyPatches()
        {
            for (int i = 0; i < _foley.Cells.Length; i++)
            {
                ref KlangFoleyCell cell = ref _foley.Cells[i];
                cell.Patch = cell.CustomPatch >= 0 ? _patches[cell.CustomPatch] : 0UL; // 0: the body of the target
            }
        }

        /// <summary>Fills in what depends on the native engine or on other assets.</summary>
        private void Bind(KlangEventData data)
        {
            for (int i = 0; i < data.Modals.Length; i++) if (data.Modals[i].CustomPatch >= 0) data.Modals[i].Patch = _patches[data.Modals[i].CustomPatch];
            NativeSpatialParams spatial = _spatial;
            spatial.mode = (uint)data.Spatial;
            KlangAttenuationSO? shape = data.Attenuation;
            if (shape != null)
            {
                spatial.min_distance_m = Mathf.Max(0.01f, shape.minDistance);
                spatial.max_distance_m = Mathf.Max(spatial.min_distance_m + 0.01f, shape.maxDistance);
                spatial.cone_inner_deg = Mathf.Clamp(shape.innerCone, 0f, 360f);
                spatial.cone_outer_deg = Mathf.Clamp(shape.outerCone, spatial.cone_inner_deg, 360f);
                spatial.cone_outer_gain = Mathf.Min(1f, KlangMath.DbToGain(shape.outerConeGainDb));
                spatial.air_absorption = shape.airAbsorption;
                spatial.doppler_factor = shape.doppler;
                spatial.rolloff = (uint)shape.model;
                if (shape.model == KlangAttenuationSO.Model.Curve) spatial.rolloff_curve = CurveIndex(shape, ref spatial.rolloff);
            }

            data.SpatialTemplate = spatial;
        }

        private uint CurveIndex(KlangAttenuationSO shape, ref uint rolloff)
        {
            if (_curves.TryGetValue(shape, out uint index)) return index;
            if (_curves.Count == KlangAbi.KLANG_ROLLOFF_CURVES)
            {
                KlangLog.Content("more than " + KlangAbi.KLANG_ROLLOFF_CURVES + " attenuation curves; '" + shape.Key + "' falls off linearly.", shape);
                rolloff = KlangAbi.KLANG_ROLLOFF_LINEAR;
                return 0;
            }

            index = (uint)_curves.Count;
            _curves.Add(shape, index);
            UploadCurve(shape, index);
            return index;
        }

        private void UploadCurve(KlangAttenuationSO shape, uint index)
        {
            const int points = (int)KlangAbi.KLANG_ROLLOFF_CURVE_POINTS;
            float* gains = stackalloc float[points];
            for (int i = 0; i < points; i++) gains[i] = Mathf.Clamp01(shape.gainByDistance.Evaluate(i / (points - 1f)));
            Accept(_api.SetRolloff(_engine, index, gains, (uint)points), "attenuation '" + shape.Key + "'");
        }
    }
}
