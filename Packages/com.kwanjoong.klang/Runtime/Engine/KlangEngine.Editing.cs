#nullable enable
using System;
using System.Collections.Generic;
using Klang.Authoring;
using Klang.Native;

namespace Klang
{
    /// <summary>
    /// Live editing: one asset at a time, compiled as it is now, unsaved changes included. An asset with a structural error
    /// is refused with <see cref="KlangError.AssetNotBaked"/> and the engine goes on with what it had. These calls allocate.
    /// </summary>
    public sealed unsafe partial class KlangEngine
    {
        /// <summary>Native tracks that an edit replaced. They go once the new version has taken over their position.</summary>
        private readonly List<(ulong Track, ulong At)> _replaced = new List<(ulong, ulong)>();

        /// <summary>Loads an event, music track, snapshot, mixer, material matrix, modulator, parameter list or whole bank.</summary>
        public KlangResult LoadAsset(KlangAssetSO asset) => asset switch
        {
            KlangEventSO item => LoadEvent(item),
            KlangMusicTrackSO item => LoadTrack(item),
            KlangSnapshotSO item => LoadSnapshot(item),
            KlangMixerSO item => LoadMixer(item),
            KlangMaterialMatrixSO item => LoadMaterials(item),
            KlangModulatorSO item => LoadModulator(item),
            KlangParametersSO item => LoadParameters(item),
            KlangBankSO item => LoadBank(item),
            _ => KlangError.InvalidArgument,
        };

        /// <summary>
        /// Adds one event, or replaces it. Playing instances take over new gains and curves; when the graph itself changed,
        /// they fade out instead.
        /// </summary>
        public KlangResult LoadEvent(KlangEventSO asset)
        {
            KlangError error = CompileOne(asset, out KlangCompiledBank tables);
            if (error == KlangError.AssetNotBaked) _events.TryAdd(asset.Id.Value, new KlangEventData { Id = asset.Id }); // known, but not playable
            if (error != KlangError.None) return error;
            _compiler.Open(tables);
            KlangEventData data = _compiler.Read(0);
            UploadPatches();
            Bind(data);
            _clips.Pump(_api, _engine, _config.highQualityResampling);
            if (_events.TryGetValue(data.Id.Value, out KlangEventData? old))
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

        private KlangError CompileOne(KlangAssetSO asset, out KlangCompiledBank tables)
        {
            tables = null!;
            if (_engine == 0UL) return KlangError.EngineNotRunning;
            if (asset == null) return KlangError.InvalidArgument;
            asset.Invalidate(); // an edit through SerializedObject leaves the cached id and lookups behind
            if (!asset.Id.IsValid) return KlangError.InvalidId;
            var report = new KlangReport();
            tables = KlangBankCompiler.Compile(asset, report);
            LogErrors(report);
            return report.BlockingCount == 0 ? KlangError.None : KlangError.AssetNotBaked;
        }

        /// <summary>A track that plays goes on from the same bar with its new version, unless the segment is gone.</summary>
        private KlangResult LoadTrack(KlangMusicTrackSO asset)
        {
            KlangError error = CompileOne(asset, out KlangCompiledBank tables);
            if (error != KlangError.None) return error;
            var music = new KlangMusicData(tables, 0, _clips, _parameters);
            _tracks.TryGetValue(music.Id.Value, out KlangMusicData? old);
            _tracks[music.Id.Value] = music;
            _tracksWaiting = true;
            FinishLoading();
            if (old == null) return KlangResult.Ok;
            if (_music == old)
            {
                int segment = _segment >= 0 ? music.FindSegment(old.Segments[_segment].Id) : -1;
                _bridgeTarget = -1;
                if (segment >= 0 && SendTransition(music, segment, KlangQuantize.Immediate, 0.03f, true) == KlangError.None)
                {
                    _music = music;
                    _segment = segment;
                    _stemsDirty = true;
                    Array.Fill(music.SentGain, -1f);
                }
                else StopTrack(0.03f);
            }

            foreach (KlangSegmentData segment in old.Segments) if (segment.Track != 0UL) _replaced.Add((segment.Track, _clock + (ulong)_sampleRate / 10UL));
            return KlangResult.Ok;
        }

        private void DropReplacedTracks()
        {
            for (int i = _replaced.Count - 1; i >= 0; i--)
            {
                if (_clock < _replaced[i].At) continue;
                _api.TrackDestroy(_engine, _replaced[i].Track);
                _replaced.RemoveAt(i);
            }
        }

        private KlangResult LoadMaterials(KlangMaterialMatrixSO asset)
        {
            KlangError error = CompileOne(asset, out KlangCompiledBank tables);
            if (error != KlangError.None) return error;
            _foley = new KlangFoleyTable(tables, _clips, _compiler);
            UploadPatches();
            UploadFoleyPatches();
            _clips.Pump(_api, _engine, _config.highQualityResampling);
            DropUnusedPatches();
            return KlangResult.Ok;
        }

        private KlangResult LoadSnapshot(KlangSnapshotSO asset)
        {
            KlangError error = CompileOne(asset, out KlangCompiledBank tables);
            if (error != KlangError.None) return error;
            int index = _snapshotRows.FindIndex(row => row.Id == asset.Id);
            if (index < 0 && _snapshotRows.Count == KlangAbi.KLANG_MAX_SNAPSHOTS) return KlangError.CapacityExceeded;
            var added = new KlangSnapshotRow(tables, 0);
            if (index >= 0) _snapshotRows[index] = added;
            else _snapshotRows.Add(added);
            ReplaceMixer();
            return KlangResult.Ok;
        }

        private KlangResult LoadMixer(KlangMixerSO asset)
        {
            KlangError error = CompileOne(asset, out KlangCompiledBank tables);
            if (error != KlangError.None) return error;
            _mixerTables = tables;
            ReplaceMixer();
            return KlangResult.Ok;
        }

        /// <summary>Snapshots keep their weights, and faders that the game moved stay where they are.</summary>
        private void ReplaceMixer()
        {
            KlangMixerData old = _mixer;
            _mixer = new KlangMixerData(_mixerTables, _snapshotRows, _api);
            foreach (KlangSnapshotData snapshot in _mixer.Snapshots)
                foreach (KlangSnapshotData known in old.Snapshots) if (known.Id == snapshot.Id) snapshot.Weight = known.Weight;
            UploadMixer(old);
        }
    }
}
