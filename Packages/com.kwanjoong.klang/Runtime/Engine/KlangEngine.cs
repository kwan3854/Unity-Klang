#nullable enable
using System;
using Klang.Authoring;
using Klang.Components;
using Klang.Native;
using Klang.Output;
using Unity.Profiling;
using UnityEngine;

namespace Klang
{
    /// <summary>
    /// The engine: event graphs, handles, Foley, mixer, music and voice chat on top of the native library. Create one, then
    /// call <see cref="Update"/> once per frame; the output does that by itself unless the engine is offline.
    /// Main thread only, except <see cref="IKlangVoiceChat.Write"/>. Only creating, loading and disposing allocate.
    /// </summary>
    public sealed unsafe partial class KlangEngine : IKlangEngine, IKlangFoley, IKlangFootstepSink, IKlangMixer, IKlangHdr, IKlangPortals, IKlangMusic, IKlangVoiceChat, IKlangTelemetry, IDisposable
    {
        private readonly KlangBackend _api;
        private readonly KlangEngineConfig _config;
        private static readonly ProfilerMarker Marker = new ProfilerMarker("Klang.Engine");
        private readonly KlangScratch _scratch;
        private KlangOutputDriver? _output;
        private ulong _engine;
        private ushort _token;
        private int _sampleRate, _frame;
        private ulong _clock;
        private uint _rng;
        private KlangEngineState _state;
        private bool _disposed;
        private NativeVoiceCommand _command; // defaults of the library
        private NativeSpatialParams _spatial;

        /// <summary>Starts an engine. Fails without throwing: read <see cref="KlangResult{T}.Error"/>.</summary>
        public static KlangResult<KlangEngine> Create(in KlangEngineConfig config, KlangBankSO? bank = null) => Create(config, bank, null);

        /// <summary>Starts an engine with a baked bank, as a player does: see <c>KlangBankFiles</c>.</summary>
        public static KlangResult<KlangEngine> Create(in KlangEngineConfig config, KlangCompiledBank bank) => bank != null ? Create(config, null, bank) : Refuse(KlangError.BankNotLoaded);

        private static KlangResult<KlangEngine> Create(in KlangEngineConfig config, KlangBankSO? bank, KlangCompiledBank? baked)
        {
            KlangEngineConfig settings = config.Sanitized();
            KlangError problem = SelectBackend(settings.backend, out KlangBackend api);
            if (problem != KlangError.None) return Refuse(problem);
            if (settings.output != KlangOutputMode.Offline && KlangEngineRegistry.Realtime is { } running)
            {
                // One device, one engine. The Editor's preview engine makes room for the game.
                if (!running.IsPreview || settings.preview) return Refuse(KlangError.EngineAlreadyRunning);
                running.Dispose();
            }

            var engine = new KlangEngine(api, settings);
            KlangError error = engine.Start(bank, baked);
            if (error != KlangError.None)
            {
                engine.Dispose();
                return Refuse(error);
            }

            return engine;
        }

        private static KlangResult<KlangEngine> Refuse(KlangError error)
        {
            KlangLog.Failure(error, "Create");
            return error;
        }

        private static KlangError SelectBackend(KlangBackendMode mode, out KlangBackend api)
        {
            api = KlangSilentBackend.Instance;
            if (mode == KlangBackendMode.Silent) return KlangError.None;
            KlangError probe = KlangNativeBackend.Instance.Probe();
            if (probe == KlangError.None) api = KlangNativeBackend.Instance;
#if UNITY_EDITOR
            // Never for another version of the library: that is a broken installation and must be seen.
            if (probe == KlangError.NativeLibraryMissing && mode == KlangBackendMode.Auto)
            {
                KlangEngineRegistry.WarnMissingLibrary();
                return KlangError.None;
            }
#endif
            return probe;
        }

        private KlangEngine(KlangBackend api, in KlangEngineConfig config)
        {
            _api = api;
            _config = config;
            Tier = config.tier;
            _rng = config.randomSeed != 0 ? config.randomSeed : (uint)Environment.TickCount * 2654435761u | 1u;
            _scratch = new KlangScratch();
            _instances = new KlangInstance[config.maxInstances];
            _active = new int[config.maxInstances];
            _values = new float[config.maxInstances * KlangEventData.MaxParameters];
            _switches = new ulong[config.maxInstances * KlangEventData.MaxGroups];
            // More slots than native voices: a voice that ended natively keeps its slot until the next update.
            _voices = new KlangVoiceSlot[config.maxVirtualVoices + 128];
            _programs = new KlangProgram[Math.Max(32, config.maxInstances / 4)];
            _streamHandles = new long[config.maxInstances];
            _streams = new long[config.maxInstances];
            _levels = new KlangVoiceLevel[config.maxInstances];
            _levelTimes = new ulong[config.maxInstances];
            _parameters = new KlangParameterTable();
            for (int i = 0; i < _instances.Length; i++) _instances[i].Generation = 1;
            fixed (NativeVoiceCommand* command = &_command) _api.VoiceDefault(command);
            fixed (NativeSpatialParams* spatial = &_spatial) _api.SpatialDefault(spatial);
            _room = DefaultRoom();
            _listener = new KlangListenerPose { Forward = Vector3.forward, Up = Vector3.up };
        }

        private KlangError Start(KlangBankSO? bank, KlangCompiledBank? baked)
        {
            if (baked != null) Read(baked);
            else Compile(bank);
            KlangError error = StartNative();
            if (error != KlangError.None) return error;
            KlangEngineRegistry.Add(this);
            if (_config.output == KlangOutputMode.Offline) return KlangError.None;
            return KlangOutputDriver.Attach(this, out _output);
        }

        /// <summary>Creates the native engine and sends it everything that is already loaded and set.</summary>
        private KlangError StartNative()
        {
            NativeEngineConfig native;
            _api.ConfigDefault(&native);
            native.abi_version = KlangAbi.KLANG_ABI_VERSION; // what this side was written for; the library may be newer
            _sampleRate = _config.sampleRate > 0 ? _config.sampleRate : AudioSettings.outputSampleRate;
            // The device decides whenever it plays; a fixed rate is for offline renders.
            if (_config.output != KlangOutputMode.Offline && AudioSettings.outputSampleRate > 0) _sampleRate = AudioSettings.outputSampleRate;
            if (_sampleRate <= 0) _sampleRate = 48000;
            native.sample_rate = (uint)_sampleRate;
            if ((uint)Tier > KlangAbi.KLANG_TIER_ULTRA_COMPACT) return KlangError.InvalidArgument;
            native.tier = (uint)Tier;
            native.flags = _config.testTone ? KlangAbi.KLANG_ENGINE_FLAG_TEST_TONE : 0u;
            native.max_virtual_voices = (uint)_config.maxVirtualVoices;
            native.max_real_voices = (uint)_config.maxRealVoices;
            native.max_clips = (uint)_config.maxClips;
            native.max_pcm_streams = (uint)_config.maxStreams;
            native.max_synth_patches = 512;
            native.max_music_tracks = 64;
            native.telemetry_rate_hz = (uint)_config.telemetryRateHz;
            native.limiter_ceiling_db = _config.limiterCeilingDb;
            native.limiter_release_ms = _config.limiterReleaseMs;
            native.master_gain = KlangMath.DbToGain(_config.masterGainDb);
            native.random_seed = _rng;
            KlangResult created = KlangResult.FromNative(_api.Create(&native, out ulong engine));
            if (created.IsError)
            {
                _state = KlangEngineState.Faulted;
                return created.Error;
            }

            System.Threading.Volatile.Write(ref _engine, engine);
            _token = KlangEngineRegistry.NextToken((ushort)((engine >> 32 << 3) | (engine & 7UL)));
            _state = KlangEngineState.Running;
            _clock = _renderCalls = 0UL;
            _telemetry = default;
            _cpu.Clear();
            Array.Clear(_meterTimes, 0, _meterTimes.Length);
            ResetPools();
            NativeEngineInfo info;
            bool known = _api.Info(engine, &info) == KlangAbi.KLANG_STATUS_OK;
            _nativeBytes = known ? (long)info.memory_bytes : 0L;
            _capabilities = known ? info.capabilities : 0UL;
            StartFeatures();
            Upload();
            return KlangError.None;
        }

        private void StopNative()
        {
            ulong engine = _engine;
            if (engine == 0UL) return;
            for (int i = 0; i < _streamHandles.Length; i++) System.Threading.Volatile.Write(ref _streamHandles[i], 0L);
            StopFeatures();
            System.Threading.Volatile.Write(ref _engine, 0UL);
            _capabilities = 0UL;
            _api.Destroy(engine);
        }

        /// <summary>
        /// Starts over with a new native engine: another bank, or a device with another sample rate. Handles from before
        /// return <see cref="KlangError.ForeignHandle"/>. Bus gains, snapshots, parameters, listener and room stay.
        /// </summary>
        private KlangError Rebuild()
        {
            _output?.Release();
            StopNative();
            _clips.Invalidate();
            KlangError error = StartNative();
            if (error == KlangError.None && _output != null) error = _output.Rebind();
            if (error != KlangError.None) _state = KlangEngineState.Faulted;
            else Restarted?.Invoke();
            return error;
        }

        /// <summary>
        /// The engine started over, for example because the headphones run at another sample rate. Everything stopped and old
        /// handles are foreign now: start music and loops again here.
        /// </summary>
        public event Action? Restarted;

        /// <summary>Unity restarted its audio system, perhaps with another device. Called by the output.</summary>
        internal void OnDeviceChanged()
        {
            if (_disposed || _output == null) return;
            int rate = AudioSettings.outputSampleRate;
            if (rate > 0 && rate != _sampleRate) Rebuild();
            else if (_state != KlangEngineState.Suspended && _output.Rebind() != KlangError.None) _state = KlangEngineState.Faulted;
        }

        public KlangEngineState State => _state;
        public bool IsPreview => _config.preview;
        /// <summary>False when the silent stand-in runs because the native library is missing or was not asked for.</summary>
        public bool IsNative => !_api.IsSilent;
        public int SampleRate => _sampleRate;
        internal bool IsRealtime => _config.output != KlangOutputMode.Offline;
        internal ushort Token => _token;
        internal KlangBackend Api => _api;
        internal ulong NativeHandle => _engine;
        /// <summary>Samples rendered so far, as of the last update.</summary>
        internal ulong Clock => _clock;
        internal ref readonly KlangEngineConfig Config => ref _config;
        internal KlangOutputDriver? Output => _output;

        /// <summary>Once per frame, after the game moved its emitters.</summary>
        public void Update()
        {
            if (_engine == 0UL) return;
            using var scope = Marker.Auto();
            _frame++;
            _api.SampleClock(_engine, out _clock);
            if (_clips.Waiting > 0 || _tracksWaiting) FinishLoading();
            if (_replaced.Count > 0) DropReplacedTracks();
            AdvancePrograms();
            UpdateFeatures();
            Flush();
            PollTelemetry();
            AuditVoices();
            if (_engine != 0UL) UpdateLive();
        }

        /// <summary>
        /// Renders the next frames as interleaved samples: tests, bounces and streams to a file. Only for engines with
        /// <see cref="KlangOutputMode.Offline"/>; two callers cannot share one engine.
        /// </summary>
        public KlangResult RenderOffline(Span<float> interleaved, int channels)
        {
            if (_engine == 0UL) return KlangError.EngineNotRunning;
            if (IsRealtime) return KlangError.InvalidState;
            if (channels < 1 || channels > KlangAbi.KLANG_MAX_OUTPUT_CHANNELS || interleaved.Length % channels != 0) return KlangError.InvalidArgument;
            int status;
            fixed (float* output = interleaved) status = _api.Render(_engine, output, (uint)(interleaved.Length / channels), (uint)channels);
            _api.SampleClock(_engine, out _clock);
            return KlangResult.FromNative(status);
        }

        /// <summary>Takes the engine off the device, for a paused game or an app in the background. Sounds stay where they are.</summary>
        public KlangResult Suspend()
        {
            if (_engine == 0UL) return KlangError.EngineNotRunning;
            if (_output == null) return KlangError.InvalidState;
            _output.Release();
            _state = KlangEngineState.Suspended;
            return KlangResult.Ok;
        }

        public KlangResult Resume()
        {
            if (_engine == 0UL) return KlangError.EngineNotRunning;
            if (_state != KlangEngineState.Suspended || _output == null) return KlangError.InvalidState;
            _state = KlangEngineState.Running;
            KlangError error = _output.Rebind();
            if (error != KlangError.None) _state = KlangEngineState.Faulted;
            return error == KlangError.None ? KlangResult.Ok : error;
        }

        /// <summary>Stops every sound, music and voice chat included.</summary>
        public KlangResult StopAll(float fadeSeconds = 0.05f)
        {
            if (_engine == 0UL) return KlangError.EngineNotRunning;
            if (!float.IsFinite(fadeSeconds)) return KlangError.NotFinite;
            for (int i = _activeCount - 1; i >= 0; i--) Release(_active[i]);
            ResetMusic();
            return KlangResult.FromNative(_api.StopAll(_engine, Math.Max(0f, fadeSeconds) * 1000f));
        }

        /// <summary>Stops the sound at once and frees all memory. Safe to call twice.</summary>
        public void Dispose()
        {
            if (_disposed) return;
            _disposed = true;
            // The output lets go first: from then on no callback can reach the engine.
            _output?.Dispose();
            _output = null;
            StopNative();
            _scratch.Dispose();
            if (_state != KlangEngineState.Faulted) _state = KlangEngineState.Stopped;
            KlangEngineRegistry.Remove(this);
        }
    }
}
