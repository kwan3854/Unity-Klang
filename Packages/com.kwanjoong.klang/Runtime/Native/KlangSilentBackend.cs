#nullable enable
using System;
using System.Diagnostics;
using static Klang.Native.KlangAbi;

namespace Klang.Native
{
    /// <summary>
    /// Stands in for the native library where it was never built: same handles, statuses, voice lifetimes and music clock,
    /// but no sound. Time follows the wall clock, or the rendered frames once <see cref="Render"/> has been called, which
    /// makes tests deterministic. All memory is allocated in <see cref="Create"/>.
    /// </summary>
    internal sealed unsafe partial class KlangSilentBackend : KlangBackend
    {
        internal static readonly KlangSilentBackend Instance = new KlangSilentBackend();

        private const int MaxVoices = (int)KLANG_MAX_VIRTUAL_VOICES;
        private const uint SlotBase = 0x100; // keeps these handles apart from native ones

        private struct Voice
        {
            public uint Generation;
            public bool Live, Paused, Envelope;
            public ulong Start, End, UserData; // End 0 = until stopped
            public ulong PausedAt;
            public ulong Source; // clip, stream or patch
            public uint SourceKind, Bus;
        }

        private struct Clip { public uint Generation; public bool Live; public ulong Frames, UserData; public uint Rate; }
        private struct Stream { public uint Generation; public bool Live; public float Rms, Peak; public ulong WrittenAt; }

        private sealed class Engine
        {
            internal uint Generation;
            internal NativeEngineConfig Config;
            internal ulong Clock;
            internal bool Offline;
            internal readonly long Started = Stopwatch.GetTimestamp();
            internal readonly Voice[] Voices = new Voice[MaxVoices];
            internal readonly NativeEvent[] Events = new NativeEvent[KLANG_TELEMETRY_RING_CAPACITY];
            internal int EventHead, EventCount;
            internal Clip[] Clips = Array.Empty<Clip>();
            internal Stream[] Streams = Array.Empty<Stream>();
            internal NativeMusicTrackDesc[] Tracks = Array.Empty<NativeMusicTrackDesc>();
            internal ulong[]?[] Markers = Array.Empty<ulong[]>(); // null is a free track
            internal int PatchCount;
            internal ulong Dropped, RenderCalls;
            internal Music Music;
        }

        private readonly Engine?[] _engines = new Engine?[KLANG_MAX_ENGINES];
        // Differs between domains, so a handle that survives a domain reload is not mistaken for a new one.
        private uint _generation = (uint)Stopwatch.GetTimestamp() | 1u;

        /// <summary>What arrived last, for tests: nobody can hear this backend.</summary>
        internal NativeModalTrigger LastTrigger;
        internal NativeVoiceCommand LastClip, ClipBefore;

        internal override bool IsSilent => true;
        internal override KlangError Probe() => KlangError.None;

        internal int LiveEngines
        {
            get
            {
                int live = 0;
                foreach (Engine? engine in _engines) if (engine != null) live++;
                return live;
            }
        }

        private Engine? Find(ulong handle)
        {
            uint slot = (uint)handle - SlotBase;
            Engine? engine = slot < KLANG_MAX_ENGINES ? _engines[slot] : null;
            return engine != null && engine.Generation == (uint)(handle >> 32) ? engine : null;
        }

        private int Check(ulong engine) => Find(engine) != null ? KLANG_STATUS_OK : KLANG_STATUS_INVALID_ENGINE;

        /// <summary>The answer of a v1.1 function whose capability bit is clear.</summary>
        private int Missing(ulong engine) => Find(engine) != null ? KLANG_STATUS_NOT_IMPLEMENTED : KLANG_STATUS_INVALID_ENGINE;

        internal override int ConfigDefault(NativeEngineConfig* config)
        {
            *config = new NativeEngineConfig
            {
                struct_size = (uint)sizeof(NativeEngineConfig), abi_version = KLANG_ABI_VERSION, sample_rate = 48000,
                max_virtual_voices = 512, max_real_voices = 64, max_clips = 1024, max_pcm_streams = 32, max_synth_patches = 128,
                max_music_tracks = 16, telemetry_rate_hz = 60, limiter_ceiling_db = -0.3f, limiter_release_ms = 80f, master_gain = 1f,
            };
            return KLANG_STATUS_OK;
        }

        internal override int Create(NativeEngineConfig* config, out ulong engine)
        {
            engine = 0;
            if (config->tier != KLANG_TIER_FULL) return KLANG_STATUS_NOT_IMPLEMENTED;
            if (config->sample_rate < 22050 || config->sample_rate > 192000) return KLANG_STATUS_INVALID_ARGUMENT;
            for (uint i = 0; i < KLANG_MAX_ENGINES; i++)
            {
                if (_engines[i] != null) continue;
                if (++_generation == 0) _generation = 1;
                _engines[i] = new Engine
                {
                    Generation = _generation, Config = *config, Clips = new Clip[config->max_clips],
                    Streams = new Stream[config->max_pcm_streams], Tracks = new NativeMusicTrackDesc[config->max_music_tracks],
                    Markers = new ulong[]?[config->max_music_tracks],
                };
                engine = ((ulong)_generation << 32) | (SlotBase + i);
                return KLANG_STATUS_OK;
            }

            return KLANG_STATUS_CAPACITY_EXCEEDED;
        }

        internal override int Destroy(ulong engine)
        {
            if (Find(engine) == null) return KLANG_STATUS_INVALID_ENGINE;
            _engines[(uint)engine - SlotBase] = null;
            return KLANG_STATUS_OK;
        }

        internal override int Info(ulong engine, NativeEngineInfo* info)
        {
            *info = default;
            Engine? e = Find(engine);
            if (e == null) return KLANG_STATUS_INVALID_ENGINE;
            info->abi_version = KLANG_ABI_VERSION;
            info->sample_rate = e.Config.sample_rate;
            info->quantum_frames = KLANG_QUANTUM_FRAMES;
            info->max_virtual_voices = e.Config.max_virtual_voices;
            info->max_real_voices = e.Config.max_real_voices;
            info->max_buses = KLANG_MAX_BUSES;
            info->capabilities = SoundfieldCapabilities | AdmissionCapabilities | MediaCapabilities | PortalsCapabilities | LiveCapabilities;
            return KLANG_STATUS_OK;
        }

        /// <summary>Silence. Moves the clock, which from now on only follows render calls.</summary>
        internal override int Render(ulong engine, float* output, uint frames, uint channels)
        {
            new Span<float>(output, (int)(frames * channels)).Clear();
            Engine? e = Find(engine);
            if (e == null) return KLANG_STATUS_INVALID_ENGINE;
            e.Offline = true;
            e.Clock += frames;
            e.RenderCalls++;
            return KLANG_STATUS_OK;
        }

        private static ulong Now(Engine e)
        {
            if (!e.Offline)
            {
                double seconds = (Stopwatch.GetTimestamp() - e.Started) / (double)Stopwatch.Frequency;
                e.Clock = Math.Max(e.Clock, (ulong)(seconds * e.Config.sample_rate));
            }

            return e.Clock;
        }

        internal override int SampleClock(ulong engine, out ulong sample)
        {
            Engine? e = Find(engine);
            sample = e != null ? Now(e) : 0UL;
            return Check(engine);
        }

        internal override int Update(ulong engine)
        {
            Engine? e = Find(engine);
            if (e == null) return KLANG_STATUS_INVALID_ENGINE;
            ulong now = Now(e);
            for (int i = 0; i < MaxVoices; i++)
            {
                ref Voice voice = ref e.Voices[i];
                if (voice.Live && !voice.Paused && voice.End != 0 && voice.End <= now) End(e, i, KLANG_END_FINISHED);
            }

            AdvanceMusic(e, now);
            return KLANG_STATUS_OK;
        }

        internal override int SetTier(ulong engine, uint tier) => Missing(engine);
        internal override int StopAll(ulong engine, float fadeMs)
        {
            Engine? e = Find(engine);
            if (e == null) return KLANG_STATUS_INVALID_ENGINE;
            for (int i = 0; i < MaxVoices; i++) if (e.Voices[i].Live) End(e, i, KLANG_END_STOPPED);
            e.Music = default;
            return KLANG_STATUS_OK;
        }

        private static void Push(Engine e, in NativeEvent item)
        {
            if (e.EventCount == e.Events.Length) { e.Dropped++; return; }
            e.Events[(e.EventHead + e.EventCount++) % e.Events.Length] = item;
        }

        private static ulong VoiceId(Engine e, int slot) => ((ulong)e.Voices[slot].Generation << 32) | (uint)(slot + 1);

        private static int FindVoice(Engine e, ulong voice)
        {
            uint slot = (uint)voice - 1u;
            return slot < MaxVoices && e.Voices[slot].Live && e.Voices[slot].Generation == (uint)(voice >> 32) ? (int)slot : -1;
        }

        private static void End(Engine e, int slot, uint detail)
        {
            ref Voice voice = ref e.Voices[slot];
            voice.Live = false;
            Push(e, new NativeEvent { kind = KLANG_EVENT_VOICE_ENDED, detail = detail, sample_time = e.Clock, voice = VoiceId(e, slot), user_data = voice.UserData });
        }

        /// <summary>Ends every voice that plays a source which is being destroyed.</summary>
        private static void EndSource(Engine e, uint kind, ulong source)
        {
            for (int i = 0; i < MaxVoices; i++)
                if (e.Voices[i].Live && e.Voices[i].SourceKind == kind && e.Voices[i].Source == source) End(e, i, KLANG_END_SOURCE_DESTROYED);
        }

        private int Start(ulong engine, NativeVoiceCommand* command, double seconds, out ulong id)
        {
            id = 0;
            Engine? e = Find(engine);
            if (e == null) return KLANG_STATUS_INVALID_ENGINE;
            for (int i = 0; i < MaxVoices; i++)
            {
                ref Voice voice = ref e.Voices[i];
                if (voice.Live) continue;
                uint generation = voice.Generation + 1 == 0 ? 1 : voice.Generation + 1;
                ulong now = Now(e), start = Quantize(e, Math.Max(now, command->start_sample), command->quantize);
                voice = new Voice
                {
                    Generation = generation, Live = true, Start = start, UserData = command->user_data, PausedAt = start,
                    End = seconds > 0 ? start + Math.Max(1UL, (ulong)(seconds * e.Config.sample_rate)) : 0UL,
                    Paused = (command->flags & KLANG_VOICE_FLAG_START_PAUSED) != 0,
                    Envelope = (command->flags & KLANG_VOICE_FLAG_EMIT_ENVELOPE) != 0,
                    Source = command->source, SourceKind = command->source_kind, Bus = command->bus,
                };
                if (command->stop_sample != 0 && (voice.End == 0 || command->stop_sample < voice.End)) voice.End = command->stop_sample;
                id = command->voice = VoiceId(e, i);
                Push(e, new NativeEvent { kind = KLANG_EVENT_VOICE_STARTED, sample_time = start, voice = id, user_data = voice.UserData });
                return KLANG_STATUS_OK;
            }

            return KLANG_STATUS_VOICE_LIMIT;
        }

        internal override int Play(ulong engine, NativeVoiceCommand* command, NativeSpatialParams* spatial, out ulong voice)
        {
            voice = 0;
            Engine? e = Find(engine);
            if (e == null) return KLANG_STATUS_INVALID_ENGINE;
            if (command->source_kind == KLANG_SOURCE_PCM_STREAM)
            {
                return FindStream(e, command->source) < 0 ? KLANG_STATUS_INVALID_HANDLE : Start(engine, command, 0d, out voice);
            }

            int slot = command->source_kind == KLANG_SOURCE_CLIP ? FindClip(e, command->source) : -1;
            if (slot < 0) return KLANG_STATUS_INVALID_HANDLE;
            Clip clip = e.Clips[slot];
            double once = clip.Frames / (double)clip.Rate / command->pitch;
            double skipped = command->source_offset_frames / (double)clip.Rate / command->pitch;
            ClipBefore = LastClip;
            LastClip = *command;
            double seconds = command->loop_count < 0 ? 0d : Math.Max(once * (command->loop_count + 1) - skipped, 1e-4);
            return Start(engine, command, seconds, out voice);
        }

        internal override int PlayModal(ulong engine, NativeVoiceCommand* command, NativeSpatialParams* spatial, NativeModalTrigger* trigger, out ulong voice)
        {
            LastTrigger = *trigger;
            return Start(engine, command, 1.5d, out voice);
        }

        internal override int PlayContinuous(ulong engine, NativeVoiceCommand* command, NativeSpatialParams* spatial, NativeContinuousSynthParams* synth, out ulong voice)
            => Start(engine, command, 0d, out voice);

        internal override int SetContinuous(ulong engine, ulong voice, NativeContinuousSynthParams* synth)
        {
            Engine? e = Find(engine);
            if (e == null) return KLANG_STATUS_INVALID_ENGINE;
            return FindVoice(e, voice) < 0 ? KLANG_STATUS_INVALID_HANDLE : KLANG_STATUS_OK;
        }

        internal override int Submit(ulong engine, NativeVoiceCommand* commands, uint count, out uint accepted)
        {
            accepted = 0;
            Engine? e = Find(engine);
            if (e == null) return KLANG_STATUS_INVALID_ENGINE;
            ulong now = Now(e);
            for (; accepted < count; accepted++)
            {
                NativeVoiceCommand* command = commands + accepted;
                if (command->kind == KLANG_VOICE_CMD_PLAY)
                {
                    int status = Play(engine, command, null, out _);
                    if (status != KLANG_STATUS_OK) return status;
                    continue;
                }

                int slot = FindVoice(e, command->voice);
                if (slot < 0) return KLANG_STATUS_INVALID_HANDLE;
                ref Voice voice = ref e.Voices[slot];
                switch (command->kind)
                {
                    case KLANG_VOICE_CMD_STOP:
                        voice.Paused = false;
                        voice.End = Math.Max(now, command->stop_sample) + (ulong)(command->fade_out_ms * 0.001f * e.Config.sample_rate) + 1UL;
                        break;
                    case KLANG_VOICE_CMD_PAUSE when !voice.Paused:
                        voice.Paused = true;
                        voice.PausedAt = now;
                        break;
                    case KLANG_VOICE_CMD_RESUME when voice.Paused:
                        voice.Paused = false;
                        if (voice.End != 0) voice.End += now - Math.Min(now, voice.PausedAt);
                        break;
                }
            }

            return KLANG_STATUS_OK;
        }

        internal override int VoiceState(ulong engine, ulong voice, NativeVoiceState* state)
        {
            *state = default;
            Engine? e = Find(engine);
            if (e == null) return KLANG_STATUS_INVALID_ENGINE;
            int slot = FindVoice(e, voice);
            if (slot < 0) return KLANG_STATUS_INVALID_HANDLE;
            state->state = e.Voices[slot].Paused ? KLANG_VOICE_STATE_PAUSED : KLANG_VOICE_STATE_VIRTUAL;
            state->audibility_db = -144f;
            return KLANG_STATUS_OK;
        }
    }
}
