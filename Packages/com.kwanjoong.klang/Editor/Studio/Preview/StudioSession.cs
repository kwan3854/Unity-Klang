#nullable enable
using System;
using System.Collections.Generic;
using Klang.Authoring;
using UnityEditor;
using UnityEngine;

namespace Klang.Editor.Studio
{
    internal enum StudioBackend { BuiltInPreview, NativePreview, RunningEngine, ConnectedGame }

    /// <summary>One line of the command log that goes into a bug report.</summary>
    [Serializable] internal struct StudioCommand { public double time; public string call, target, value, result; }

    /// <summary>
    /// The one path from the window to an engine. Tabs call this class only, so the same button works against the game's
    /// engine, a native preview engine or the built-in preview. Every call is logged for the profiler's bug report.
    /// </summary>
    internal sealed class StudioSession : IDisposable
    {
        private readonly Func<double> _clock;
        private readonly PreviewOutput _output;
        private readonly Queue<StudioCommand> _log = new Queue<StudioCommand>();
        private readonly HashSet<KlangBusKind> _muted = new HashSet<KlangBusKind>(), _soloed = new HashSet<KlangBusKind>(), _silenced = new HashSet<KlangBusKind>();
        private readonly HashSet<string> _mutedStems = new HashSet<string>(), _soloedStems = new HashSet<string>();
        private readonly bool _fixedEngine;
        private IKlangEngine? _nativePreview;
        private bool _nativeTried, _masterMute;
        private double _nextProbe;
        private KlangMixerSO? _openMixer;

        /// <param name="state">Where the changes of a connected game are remembered.</param>
        public StudioSession(Func<double>? clock = null, bool silent = false, IKlangEngine? engine = null, StudioState? state = null)
        {
            Link = new StudioLink(state ?? new StudioState());
            _clock = clock ?? (static () => EditorApplication.timeSinceStartup);
            Preview = new PreviewEngine(AudioSettings.outputSampleRate > 0 ? AudioSettings.outputSampleRate : 48000);
            _output = new PreviewOutput(Preview, silent || Application.isBatchMode);
            _fixedEngine = engine != null;
            Engine = Preview;
            Use(engine ?? Preview, engine != null ? StudioBackend.RunningEngine : StudioBackend.BuiltInPreview);
            KlangStudioBridge.Changed += Probe;
        }

        /// <summary>The way to a game on another device, or in another process.</summary>
        public StudioLink Link { get; }
        /// <summary>A connected game takes changes of values, but nothing new and nothing to play.</summary>
        public bool IsRemote => Backend == StudioBackend.ConnectedGame;
        /// <summary>Stage times, voice records and events of the engine, or null when it has none.</summary>
        public ILiveSource? Live { get; private set; }

        public PreviewEngine Preview { get; }
        public StudioBackend Backend { get; private set; }
        public IKlangEngine Engine { get; private set; }
        /// <summary>What plays an audition. A connected game plays only its own sounds, so the preview takes over then.</summary>
        private IKlangEngine Player => IsRemote ? Preview : Engine;
        /// <summary>Auditions run on the built-in preview.</summary>
        public bool PlaysOnPreview => UsesPreview || IsRemote;
        public IKlangFoley? Foley => Player as IKlangFoley;
        public IKlangMixer? Mixer => Engine as IKlangMixer;
        public IKlangMusic? Music => Player as IKlangMusic;
        public IKlangTelemetry? Telemetry => Engine as IKlangTelemetry;
        public bool UsesPreview => ReferenceEquals(Engine, Preview);
        public bool IsSilentPreview => UsesPreview && _output.Silent;
        /// <summary>The voice started last by an audition.</summary>
        public KlangHandle Current { get; private set; }
        public bool Loop { get; set; }
        public double Now => _clock();
        public IEnumerable<StudioCommand> Log => _log;
        /// <summary>Raised when another engine takes over. Handles of the old one are stale.</summary>
        public event Action? BackendChanged;
        /// <summary>Raised after mute, solo or the listening level changed.</summary>
        public event Action? MixChanged;

        public string BackendLabel => Backend switch
        {
            StudioBackend.RunningEngine => "Engine",
            StudioBackend.ConnectedGame => Link.DeviceName.Length > 0 ? Link.DeviceName : "Game",
            StudioBackend.NativePreview => "Native preview",
            _ => _output.Silent ? "Preview (silent)" : "Preview",
        };

        // ---- engine selection ----

        /// <summary>Picks the engine: a connected game first, then an attached or running one, then a native preview, then the built-in one.</summary>
        public void Probe()
        {
            if (_fixedEngine) return;
            if (Link.Engine != null) { Use(Link.Engine, StudioBackend.ConnectedGame); return; }
            IKlangEngine? running = KlangStudioBridge.FindRunning();
            // The native preview may be reported as the running engine as well; it is still the preview.
            if (running != null && !ReferenceEquals(running, _nativePreview)) { Use(running, StudioBackend.RunningEngine); return; }
            // The game's engine takes the device from the preview. Afterwards the preview is started again, once.
            if (_nativePreview != null && _nativePreview.State == KlangEngineState.Stopped) { _nativePreview = null; _nativeTried = false; }
            if (!_nativeTried && KlangStudioBridge.CreatePreviewEngine != null && !EditorApplication.isPlayingOrWillChangePlaymode)
            {
                _nativeTried = true;
                _nativePreview = KlangStudioBridge.CreatePreviewEngine();
                if (_nativePreview != null && _nativePreview.State == KlangEngineState.Stopped) { (_nativePreview as IDisposable)?.Dispose(); _nativePreview = null; }
            }
            if (_nativePreview != null && _nativePreview.State == KlangEngineState.Running) Use(_nativePreview, StudioBackend.NativePreview);
            else Use(Preview, StudioBackend.BuiltInPreview);
        }

        private void Use(IKlangEngine engine, StudioBackend backend)
        {
            if (ReferenceEquals(engine, Engine) && backend == Backend) return;
            Unsilence();
            Live?.Watch(false);
            Engine = engine;
            Backend = backend;
            Live = engine as ILiveSource ?? (engine is KlangEngine local ? new LocalLive(local) : null);
            Current = default;
            _loaded.Clear();
            _syncedMixer = null;
            SetMixer(_openMixer);
            BackendChanged?.Invoke();
        }

        /// <summary>Keeps the audition running. The window calls it on every Editor update.</summary>
        public void Pump()
        {
            double now = _clock();
            Link.Pump(now);
            if (IsRemote != Link.IsConnected && !_fixedEngine) Probe(); // not half a second later
            Live?.Pump(now);
            if (now >= _nextProbe) { _nextProbe = now + 0.5; Probe(); }
            _output.Pump(now);
            SyncMixer();
            if (Loop && _replay != null && Current.IsAssigned && !Player.IsPlaying(Current)) _replay();
        }

        /// <summary>What the engine has under each id: two versions of one asset, edited and saved, take turns there.</summary>
        private readonly Dictionary<KlangId, (KlangAssetSO Asset, int Version)> _loaded = new Dictionary<KlangId, (KlangAssetSO, int)>();
        private KlangMixerSO? _syncedMixer;
        private int _mixerVersion;
        private KlangEventSO? _layer;

        /// <summary>Gives the engine the edited asset. The built-in preview reads assets directly and needs none of this.</summary>
        private KlangResult Load(KlangAssetSO? asset)
        {
            if (PlaysOnPreview || asset == null || KlangStudioBridge.LoadAsset == null) return KlangResult.Ok;
            int version = EditorUtility.GetDirtyCount(asset);
            if (_loaded.TryGetValue(asset.Id, out (KlangAssetSO Asset, int Version) known) && known.Asset == asset && known.Version == version) return KlangResult.Ok;
            KlangResult result = KlangStudioBridge.LoadAsset(Engine, asset);
            if (result.IsOk) _loaded[asset.Id] = (asset, version);
            Record("LoadAsset", asset.Key, "", result.Error);
            return result;
        }

        /// <summary>
        /// Racks, sends and routing of the open mixer follow every edit, a refused one is not tried again. A running game has
        /// its own mixer: it hears this one only once it is edited here.
        /// </summary>
        private void SyncMixer()
        {
            if (UsesPreview || MixerAsset == null) return;
            int version = EditorUtility.GetDirtyCount(MixerAsset);
            bool first = _syncedMixer != MixerAsset;
            if (!first && version == _mixerVersion) return;
            _syncedMixer = MixerAsset;
            _mixerVersion = version;
            if (IsRemote) { SendOverrides(first); return; }
            if (!first || Backend == StudioBackend.NativePreview) Load(MixerAsset);
        }

        /// <summary>After Undo or a change from outside: the asset or its copy may differ in other places now.</summary>
        public void CompareLive() { if (IsRemote) SendOverrides(); else Link.Overrides.Refresh(); }

        private void SendOverrides(bool isNew = false)
        {
            if (Link.Engine == null) return;
            Link.Overrides.Refresh();
            Link.Overrides.Sync(Link.Engine, MasterTrimDb, isNew);
        }

        /// <summary>One layer as an event of its own, because an engine plays events from their root.</summary>
        private KlangEventSO Layer(KlangEventSO asset, int layerId)
        {
            if (_layer != null) UnityEngine.Object.DestroyImmediate(_layer);
            _layer = UnityEngine.Object.Instantiate(asset);
            _layer.hideFlags = HideFlags.HideAndDontSave;
            _layer.SetKey("Klang/Studio/Layer");
            _layer.rootId = layerId;
            return _layer;
        }

        // ---- auditions ----

        private Action? _replay;

        public bool IsAuditioning => Current.IsAssigned && Player.IsPlaying(Current) || _startedTrack && Music != null && Music.TryReadPosition(out _);

        public KlangResult<KlangHandle> PlayEvent(KlangEventSO asset, IReadOnlyDictionary<string, float> parameters, int layerId = 0, uint seed = 0)
        {
            if (IsRemote) { Record("Play", asset.Key, "", KlangError.PlatformNotSupported); return KlangError.PlatformNotSupported; }
            Preview.Register(asset);
            // The preview reads its global values at the start, so the first sample is already right. A running game keeps
            // its own global values: there, only the instance Studio started is touched.
            if (UsesPreview) foreach (KeyValuePair<string, float> p in parameters) Preview.SetGlobalRtpc(KlangRtpcId.From(p.Key), p.Value);
            KlangEventSO played = layerId != 0 && !UsesPreview && KlangStudioBridge.LoadAsset != null ? Layer(asset, layerId) : asset;
            KlangPlayRequest request = new KlangPlayRequest(played.Id).With(KlangPlayFlags.Preview | KlangPlayFlags.IgnoreCooldown).WithSeed(seed);
            KlangResult loaded = Load(played);
            KlangResult<KlangHandle> result = loaded.IsError ? loaded.Error : UsesPreview && layerId != 0 ? Preview.Play(asset, request, layerId) : Engine.Play(request);
            Record("Play", asset.Key + (layerId != 0 ? " node " + layerId : ""), "", result.Error);
            if (result.TryGetValue(out KlangHandle handle))
            {
                Current = handle;
                foreach (KeyValuePair<string, float> p in parameters) Engine.SetRtpc(handle, KlangRtpcId.From(p.Key), p.Value);
                _replay = () => PlayEvent(asset, parameters, layerId);
            }
            return result;
        }

        /// <summary>Sends a parameter to the sounding instance and keeps it for the next start.</summary>
        public void SetParameter(string name, float value)
        {
            KlangRtpcId id = KlangRtpcId.From(name);
            KlangResult result = UsesPreview ? Preview.SetGlobalRtpc(id, value) : IsRemote ? Engine.SetGlobalRtpc(id, value) : KlangResult.Ok;
            if (IsRemote && result.IsOk) Link.Overrides.SetParameter(name, value);
            if (Current.IsAssigned && Player.IsPlaying(Current)) result = Player.SetRtpc(Current, id, value);
            Record("SetRtpc", name, Number(value), result.Error);
        }

        public KlangResult<KlangHandle> Strike(KlangMaterialMatrixSO? matrix, in KlangImpact impact)
        {
            Preview.Matrix = matrix;
            KlangResult loaded = Load(matrix);
            KlangResult<KlangHandle> result = loaded.IsError ? loaded.Error : Foley?.Strike(impact) ?? KlangError.NotImplemented;
            Record("Strike", impact.Striker + " x " + impact.Target + " " + impact.Modifier, Number(impact.NormalSpeed) + " m/s", result.Error);
            if (result.TryGetValue(out KlangHandle handle))
            {
                Current = handle;
                KlangImpact again = impact;
                _replay = () => Strike(matrix, again);
            }
            return result;
        }

        public KlangResult<KlangHandle> BeginScrape(KlangMaterialMatrixSO? matrix, in KlangImpact contact)
        {
            Preview.Matrix = matrix;
            KlangResult loaded = Load(matrix);
            KlangResult<KlangHandle> result = loaded.IsError ? loaded.Error : Foley?.BeginScrape(contact) ?? KlangError.NotImplemented;
            Record("BeginScrape", contact.Striker + " x " + contact.Target, "", result.Error);
            return result;
        }

        public void Stop(KlangHandle handle, float fadeSeconds = 0.05f) => Record("Stop", handle.ToString(), "", Player.Stop(handle, fadeSeconds).Error);

        public void StopAll()
        {
            _replay = null;
            Preview.StopAll();
            if (!PlaysOnPreview)
            {
                // Only what Studio started: a running game keeps its own voices.
                if (Current.IsAssigned) Engine.Stop(Current, 0.05f);
                if (_startedTrack) Music?.StopTrack(0.1f);
            }
            _startedTrack = false;
            Current = default;
            Record("StopAll", "", "", KlangError.None);
        }

        // ---- mixer: mute, solo and the listening level are never saved ----

        public KlangMixerSO? MixerAsset { get; private set; }
        public float MasterTrimDb { get; private set; }
        public bool MasterMute { get => _masterMute; set { _masterMute = value; ApplyMutes(); } }
        public int SoloCount => _soloed.Count + _soloedStems.Count;
        public bool IsMuted(KlangBusKind bus) => _muted.Contains(bus);
        public bool IsSoloed(KlangBusKind bus) => _soloed.Contains(bus);
        public bool IsAudible(KlangBusKind bus) => bus == KlangBusKind.Master ? !_masterMute && !_muted.Contains(bus) : MixerGraph.IsAudible(MixerAsset, bus, _muted, _soloed);

        /// <summary>The mixer of the window. While a game is connected, edits go into a copy: see <see cref="StudioOverrides"/>.</summary>
        public void SetMixer(KlangMixerSO? mixer)
        {
            _openMixer = mixer;
            // The changes belong to the mixer that the game was built with, whatever is open here.
            if (IsRemote) mixer = Link.Overrides.Open(mixer != null ? mixer : GameMixer());
            MixerAsset = mixer;
            Preview.Mixer = mixer;
            SyncMixer();
            ApplyMutes();
        }

        private static KlangMixerSO? GameMixer() { KlangSettings? settings = KlangSettings.Load(); return settings != null && settings.bank != null ? settings.bank.mixer : null; }

        /// <summary>Takes back everything that was changed in the connected game.</summary>
        public void RevertLive()
        {
            Link.RevertAll();
            _syncedMixer = null;
            SyncMixer();
            // The way back has also reset what is only for listening.
            _silenced.Clear();
            ApplyMutes();
        }

        public void SetMute(KlangBusKind bus, bool on) { if (on) _muted.Add(bus); else _muted.Remove(bus); ApplyMutes(); }
        public void SetSolo(KlangBusKind bus, bool on) { if (on) _soloed.Add(bus); else _soloed.Remove(bus); ApplyMutes(); }

        public void ClearSolo()
        {
            _soloed.Clear(); _soloedStems.Clear();
            ApplyMutes();
            StemsChanged?.Invoke();
        }

        public void SetMasterTrim(float db) { MasterTrimDb = db; SendBusGain(KlangBusKind.Master); MixChanged?.Invoke(); }

        /// <summary>Sends a bus gain from the asset to the engine, after an edit or an Undo.</summary>
        public void SendBusGain(KlangBusKind bus, float fadeSeconds = 0.03f)
        {
            float db = MixerGraph.Find(MixerAsset, bus)?.gainDb ?? 0f;
            if (bus == KlangBusKind.Master) db += MasterTrimDb;
            if (IsRemote) { SendOverrides(); Record("SetBusGain", bus.ToString(), Number(db), KlangError.None); return; }
            KlangResult result = Mixer?.SetBusGain(bus, db, fadeSeconds) ?? KlangError.NotImplemented;
            Record("SetBusGain", bus.ToString(), Number(db), result.Error);
        }

        // Only changes are sent, so opening the window does not unmute what a running game has muted.
        private void ApplyMutes()
        {
            foreach (KlangBusKind bus in MixerGraph.BusIds(MixerAsset))
            {
                bool silent = bus == KlangBusKind.Master ? _masterMute || _muted.Contains(bus) : !MixerGraph.IsAudible(MixerAsset, bus, _muted, _soloed);
                if (silent != _silenced.Contains(bus)) SendMute(bus, silent);
            }
            MixChanged?.Invoke();
        }

        private void SendMute(KlangBusKind bus, bool silent)
        {
            if (silent) _silenced.Add(bus); else _silenced.Remove(bus);
            KlangResult result = Mixer?.SetBusMute(bus, silent) ?? KlangError.NotImplemented;
            Record("SetBusMute", bus.ToString(), silent ? "1" : "0", result.Error);
        }

        private void Unsilence()
        {
            foreach (KlangBusKind bus in new List<KlangBusKind>(_silenced)) SendMute(bus, false);
        }

        public KlangResult SetSnapshot(KlangSnapshotSO snapshot, float weight, float fadeSeconds)
        {
            Preview.Register(snapshot);
            Load(snapshot);
            KlangResult result = Mixer?.SetSnapshot(snapshot.Id, weight, fadeSeconds) ?? KlangError.NotImplemented;
            if (IsRemote && result.IsOk) Link.Overrides.SetWeight(snapshot, weight);
            Record("SetSnapshot", snapshot.Key, Number(weight), result.Error);
            return result;
        }

        // ---- music ----

        private bool _startedTrack;
        public event Action? StemsChanged;
        public bool IsStemMuted(string stem) => _mutedStems.Contains(stem);
        public bool IsStemSoloed(string stem) => _soloedStems.Contains(stem);
        public bool IsStemAudible(string stem) => !_mutedStems.Contains(stem) && (_soloedStems.Count == 0 || _soloedStems.Contains(stem));

        public KlangResult PlayTrack(KlangMusicTrackSO track)
        {
            Preview.Music.Register(track);
            Load(track);
            KlangResult result = Music?.PlayTrack(track.Id).ToResult() ?? KlangError.NotImplemented;
            _startedTrack = result.IsOk;
            if (_startedTrack) foreach (KlangMusicTrackSO.Stem stem in track.stems) SendStem(track, stem.name, 0f);
            Record("PlayTrack", track.Key, "", result.Error);
            return result;
        }

        public KlangResult TransitionTo(string segment, KlangQuantize at)
        {
            KlangResult result = Music?.TransitionTo(KlangId.From(segment), at) ?? KlangError.NotImplemented;
            Record("TransitionTo", segment, at.ToString(), result.Error);
            return result;
        }

        public void CancelTransition(string currentSegment)
        {
            if (PlaysOnPreview) Preview.Music.Cancel(); else Music?.TransitionTo(KlangId.From(currentSegment), KlangQuantize.NextBar);
            Record("CancelTransition", currentSegment, "", KlangError.None);
        }

        public KlangResult PlayStinger(KlangMusicTrackSO track, string stinger, KlangQuantize at)
        {
            Preview.Music.Register(track);
            Load(track);
            KlangResult result = Music?.PlayStinger(KlangId.From(stinger), at) ?? KlangError.NotImplemented;
            Record("PlayStinger", stinger, at.ToString(), result.Error);
            return result;
        }

        public void SetStemMute(KlangMusicTrackSO track, string stem, bool on) { if (on) _mutedStems.Add(stem); else _mutedStems.Remove(stem); SendStems(track); }
        public void SetStemSolo(KlangMusicTrackSO track, string stem, bool on) { if (on) _soloedStems.Add(stem); else _soloedStems.Remove(stem); SendStems(track); }

        public void SendStems(KlangMusicTrackSO track)
        {
            foreach (KlangMusicTrackSO.Stem stem in track.stems) SendStem(track, stem.name, 0.05f);
            StemsChanged?.Invoke();
            MixChanged?.Invoke();
        }

        private void SendStem(KlangMusicTrackSO track, string name, float fade)
        {
            foreach (KlangMusicTrackSO.Stem stem in track.stems)
            {
                if (stem.name != name || string.IsNullOrEmpty(name)) continue;
                bool audible = IsStemAudible(name);
                KlangResult result = Music?.SetStemGain(KlangId.From(name), audible ? stem.gainDb : -80f, fade) ?? KlangError.NotImplemented;
                Record("SetStemGain", name, Number(audible ? stem.gainDb : -80f), result.Error);
            }
        }

        // ---- log ----

        private static string Number(float value) => value.ToString("0.###", System.Globalization.CultureInfo.InvariantCulture);

        private void Record(string call, string target, string value, KlangError error)
        {
            double now = _clock();
            _log.Enqueue(new StudioCommand { time = now, call = call, target = target, value = value, result = error == KlangError.None ? "Ok" : error.ToString() });
            while (_log.Count > 4096 || _log.Count > 0 && _log.Peek().time < now - 60.0) _log.Dequeue();
        }

        public void Dispose()
        {
            KlangStudioBridge.Changed -= Probe;
            if (!PlaysOnPreview && Current.IsAssigned) Engine.Stop(Current);
            // Mute and solo are for listening here: a running game must not stay muted after the window closes.
            Unsilence();
            Live?.Watch(false);
            Link.Dispose();
            _output.Dispose();
            Preview.Dispose();
            if (_layer != null) UnityEngine.Object.DestroyImmediate(_layer);
            (_nativePreview as IDisposable)?.Dispose();
        }
    }
}
