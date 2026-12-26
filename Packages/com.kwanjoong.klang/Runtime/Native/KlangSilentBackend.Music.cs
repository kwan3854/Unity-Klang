#nullable enable
using System;
using System.Threading;
using static Klang.Native.KlangAbi;

namespace Klang.Native
{
    internal sealed unsafe partial class KlangSilentBackend
    {
        private struct Music
        {
            public ulong Track, Origin, NextTick; // Track is index + 1, 0 = stopped
            public bool Pending;
            public ulong PendingAt;
            public NativeMusicTransition Request;
        }

        private static double SamplesPerBeat(Engine e, in NativeMusicTrackDesc track)
            => e.Config.sample_rate * 60d / track.bpm * 4d / track.beat_unit;

        private static ulong Quantize(Engine e, ulong sample, uint quantize)
        {
            if (quantize == KLANG_QUANTIZE_IMMEDIATE || e.Music.Track == 0) return sample;
            ref NativeMusicTrackDesc track = ref e.Tracks[e.Music.Track - 1];
            double step = SamplesPerBeat(e, track) * (quantize == KLANG_QUANTIZE_NEXT_BEAT ? 1 : track.beats_per_bar);
            double elapsed = sample > e.Music.Origin ? sample - e.Music.Origin : 0d;
            if (quantize == KLANG_QUANTIZE_NEXT_MARKER) return NextMarker(e, elapsed);
            return e.Music.Origin + (ulong)Math.Round(Math.Ceiling(elapsed / step - 1e-9) * step);
        }

        private static ulong NextMarker(Engine e, double elapsed)
        {
            ref NativeMusicTrackDesc track = ref e.Tracks[e.Music.Track - 1];
            Clip stem = e.Clips[track.stems[0] - 1];
            double scale = e.Config.sample_rate / (double)stem.Rate, pass = (track.loop_end_frame != 0 ? track.loop_end_frame : stem.Frames) * scale;
            double start = Math.Floor(elapsed / pass) * pass, first = double.PositiveInfinity;
            foreach (ulong marker in e.Markers[e.Music.Track - 1]!)
            {
                double at = start + marker * scale;
                first = Math.Min(first, at < elapsed ? at + pass : at);
            }

            return e.Music.Origin + (ulong)Math.Round(double.IsInfinity(first) ? elapsed : first);
        }

        private static void AdvanceMusic(Engine e, ulong now)
        {
            ref Music music = ref e.Music;
            EmitTicks(e, music.Pending ? Math.Min(now, music.PendingAt) : now);
            if (!music.Pending || now <= music.PendingAt) return; // the frame at PendingAt has not been rendered yet
            NativeMusicTransition request = music.Request;
            ulong at = music.PendingAt;
            // The same bar and beat of another track: the grid goes on.
            music = request.sync_position != 0 && music.Track != 0 && request.track != 0
                ? new Music { Track = request.track, Origin = music.Origin, NextTick = music.NextTick } : new Music { Track = request.track, Origin = at };
            Push(e, new NativeEvent { kind = KLANG_EVENT_MUSIC_TRANSITION, sample_time = at, track = request.track });
            EmitTicks(e, now);
        }

        private static void EmitTicks(Engine e, ulong until)
        {
            ref Music music = ref e.Music;
            if (music.Track == 0) return;
            ref NativeMusicTrackDesc track = ref e.Tracks[music.Track - 1];
            double step = SamplesPerBeat(e, track);
            if (track.loop_end_frame == 0 && track.stems[0] != 0)
            {
                Clip stem = e.Clips[track.stems[0] - 1];
                ulong end = music.Origin + stem.Frames * e.Config.sample_rate / stem.Rate;
                if (until >= end) { music.Track = 0; return; }
            }

            for (int guard = 0; guard < 256; guard++, music.NextTick++)
            {
                ulong at = music.Origin + (ulong)Math.Round(music.NextTick * step);
                if (at >= until) return;
                uint beat = (uint)(music.NextTick % track.beats_per_bar);
                Push(e, new NativeEvent
                {
                    kind = beat == 0 ? KLANG_EVENT_MUSIC_BAR : KLANG_EVENT_MUSIC_BEAT, sample_time = at, track = music.Track,
                    bar = (uint)(music.NextTick / track.beats_per_bar), beat = beat,
                });
            }
        }

        internal override int TrackCreate(ulong engine, NativeMusicTrackDesc* desc, NativeMusicMarker* markers, out ulong track)
        {
            track = 0;
            Engine? e = Find(engine);
            if (e == null) return KLANG_STATUS_INVALID_ENGINE;
            int free = Array.IndexOf(e.Markers, null);
            if (free < 0) return KLANG_STATUS_CAPACITY_EXCEEDED;
            e.Tracks[free] = *desc;
            var frames = new ulong[desc->marker_count];
            for (int i = 0; i < frames.Length; i++) frames[i] = markers[i].frame;
            e.Markers[free] = frames;
            track = (ulong)free + 1UL;
            return KLANG_STATUS_OK;
        }

        internal override int TrackDestroy(ulong engine, ulong track)
        {
            Engine? e = Find(engine);
            if (e == null) return KLANG_STATUS_INVALID_ENGINE;
            if (!IsTrack(e, track)) return KLANG_STATUS_INVALID_HANDLE;
            e.Markers[track - 1UL] = null;
            if (e.Music.Pending && e.Music.Request.track == track) e.Music.Pending = false;
            if (e.Music.Track == track) e.Music.Track = 0;
            return KLANG_STATUS_OK;
        }

        private static bool IsTrack(Engine e, ulong track) => track - 1UL < (ulong)e.Markers.Length && e.Markers[track - 1UL] != null;

        internal override int Transition(ulong engine, NativeMusicTransition* transition)
        {
            Engine? e = Find(engine);
            if (e == null) return KLANG_STATUS_INVALID_ENGINE;
            if (transition->track != 0 && !IsTrack(e, transition->track)) return KLANG_STATUS_INVALID_HANDLE;
            e.Music.Pending = true;
            e.Music.PendingAt = Quantize(e, Now(e), transition->quantize);
            e.Music.Request = *transition;
            return KLANG_STATUS_OK;
        }

        internal override int StemGain(ulong engine, ulong track, uint stem, float gain, float rampMs, uint quantize) => Check(engine);

        internal override int MusicPosition(ulong engine, NativeMusicPosition* position)
        {
            *position = default;
            Engine? e = Find(engine);
            if (e == null) return KLANG_STATUS_INVALID_ENGINE;
            ulong now = Now(e);
            position->sample_time = now;
            if (e.Music.Track == 0) return KLANG_STATUS_OK;
            ref NativeMusicTrackDesc track = ref e.Tracks[e.Music.Track - 1];
            double beats = (now - Math.Min(now, e.Music.Origin)) / SamplesPerBeat(e, track);
            position->track = e.Music.Track;
            position->bpm = track.bpm;
            position->bar = (uint)(beats / track.beats_per_bar);
            position->beat = (uint)(beats % track.beats_per_bar);
            position->beat_phase = (float)(beats - Math.Floor(beats));
            position->next_beat_sample = Quantize(e, now, KLANG_QUANTIZE_NEXT_BEAT);
            position->next_bar_sample = Quantize(e, now, KLANG_QUANTIZE_NEXT_BAR);
            position->running = 1;
            return KLANG_STATUS_OK;
        }

        internal override int PollEvents(ulong engine, NativeEvent* events, uint capacity, out uint count)
        {
            count = 0;
            Engine? e = Find(engine);
            if (e == null) return KLANG_STATUS_INVALID_ENGINE;
            for (; count < capacity && e.EventCount > 0; count++, e.EventCount--)
            {
                events[count] = e.Events[e.EventHead];
                e.EventHead = (e.EventHead + 1) % e.Events.Length;
            }

            return KLANG_STATUS_OK;
        }

        internal override int Telemetry(ulong engine, NativeTelemetrySnapshot* snapshot)
        {
            *snapshot = default;
            Engine? e = Find(engine);
            if (e == null) return KLANG_STATUS_INVALID_ENGINE;
            snapshot->sample_clock = e.Clock;
            snapshot->render_calls = e.RenderCalls;
            snapshot->telemetry_dropped = e.Dropped;
            foreach (ref readonly Voice voice in e.Voices.AsSpan()) if (voice.Live) snapshot->virtual_voices++;
            snapshot->lufs_momentary = snapshot->lufs_short_term = snapshot->lufs_integrated = snapshot->true_peak_db = -144f;
            return KLANG_STATUS_OK;
        }

        internal override int ReadMeters(ulong engine, NativeMeterFrame* frames, uint capacity, out uint count)
        {
            count = 0;
            return Check(engine);
        }

        internal override int ReadEnvelopes(ulong engine, NativeVoiceEnvelope* envelopes, uint capacity, out uint count)
        {
            count = 0;
            Engine? e = Find(engine);
            if (e == null) return KLANG_STATUS_INVALID_ENGINE;
            for (int i = 0; i < MaxVoices && count < capacity; i++)
            {
                ref Voice voice = ref e.Voices[i];
                int stream = voice.Live && voice.Envelope ? FindStream(e, voice.Stream) : -1;
                if (stream < 0) continue;
                float rms = Volatile.Read(ref e.Streams[stream].Rms);
                envelopes[count++] = new NativeVoiceEnvelope
                {
                    voice = VoiceId(e, i), sample_time = Volatile.Read(ref e.Streams[stream].WrittenAt), user_data = voice.UserData,
                    rms = rms, peak = Volatile.Read(ref e.Streams[stream].Peak), speaking = rms > 0.008f ? 1u : 0u,
                };
            }

            return KLANG_STATUS_OK;
        }

        private static int FindStream(Engine e, ulong stream)
        {
            uint slot = (uint)stream - 1u;
            return slot < (uint)e.Streams.Length && e.Streams[slot].Live && e.Streams[slot].Generation == (uint)(stream >> 32) ? (int)slot : -1;
        }

        internal override int StreamCreate(ulong engine, NativePcmStreamDesc* desc, out ulong stream)
        {
            stream = 0;
            Engine? e = Find(engine);
            if (e == null) return KLANG_STATUS_INVALID_ENGINE;
            for (int i = 0; i < e.Streams.Length; i++)
            {
                if (e.Streams[i].Live) continue;
                e.Streams[i] = new Stream { Generation = e.Streams[i].Generation + 1, Live = true };
                stream = ((ulong)e.Streams[i].Generation << 32) | (uint)(i + 1);
                return KLANG_STATUS_OK;
            }

            return KLANG_STATUS_CAPACITY_EXCEEDED;
        }

        /// <summary>Accepts everything and measures it, so lip sync works without sound.</summary>
        internal override int StreamWrite(ulong engine, ulong stream, float* pcm, uint frames, out uint written)
        {
            written = 0;
            Engine? e = Find(engine);
            if (e == null) return KLANG_STATUS_INVALID_ENGINE;
            int slot = FindStream(e, stream);
            if (slot < 0) return KLANG_STATUS_INVALID_HANDLE;
            float peak = 0f, sum = 0f;
            for (uint i = 0; i < frames; i++)
            {
                float sample = Math.Abs(pcm[i]);
                peak = Math.Max(peak, sample);
                sum += sample * sample;
            }

            Volatile.Write(ref e.Streams[slot].Peak, peak);
            Volatile.Write(ref e.Streams[slot].Rms, frames > 0 ? MathF.Sqrt(sum / frames) : 0f);
            Volatile.Write(ref e.Streams[slot].WrittenAt, Math.Max(1UL, e.Clock));
            written = frames;
            return KLANG_STATUS_OK;
        }

        internal override int StreamDestroy(ulong engine, ulong stream)
        {
            Engine? e = Find(engine);
            if (e == null) return KLANG_STATUS_INVALID_ENGINE;
            int slot = FindStream(e, stream);
            if (slot < 0) return KLANG_STATUS_INVALID_HANDLE;
            e.Streams[slot].Live = false;
            for (int i = 0; i < MaxVoices; i++) if (e.Voices[i].Live && e.Voices[i].Stream == stream) End(e, i, KLANG_END_SOURCE_DESTROYED);
            return KLANG_STATUS_OK;
        }

        internal override int ClipCreate(ulong engine, NativeClipDesc* desc, void* pcm, out ulong clip)
        {
            clip = 0;
            Engine? e = Find(engine);
            if (e == null) return KLANG_STATUS_INVALID_ENGINE;
            if (desc->channels - 1u > 1u || desc->frame_count == 0) return KLANG_STATUS_UNSUPPORTED_FORMAT;
            if (e.ClipCount >= e.Clips.Length) return KLANG_STATUS_CAPACITY_EXCEEDED;
            e.Clips[e.ClipCount] = new Clip { Frames = desc->frame_count, Rate = desc->sample_rate };
            clip = (ulong)++e.ClipCount;
            return KLANG_STATUS_OK;
        }

        internal override int PatchCreate(ulong engine, NativeSynthPatchDesc* desc, out ulong patch)
        {
            Engine? e = Find(engine);
            patch = e != null ? 0x1000UL + (ulong)e.PatchCount++ : 0UL;
            return Check(engine);
        }

        internal override int PatchDestroy(ulong engine, ulong patch) => Check(engine);

        internal override int VoiceDefault(NativeVoiceCommand* command)
        {
            *command = new NativeVoiceCommand
            {
                kind = KLANG_VOICE_CMD_PLAY, source_kind = KLANG_SOURCE_CLIP, bus = KLANG_BUS_SFX, priority = 128, gain = 1f, pitch = 1f,
                width = 1f, fade_out_ms = 5f, lowpass_hz = 22000f, ramp_ms = 10f,
            };
            return KLANG_STATUS_OK;
        }

        internal override int SpatialDefault(NativeSpatialParams* spatial)
        {
            *spatial = new NativeSpatialParams
            {
                min_distance_m = 1f, max_distance_m = 50f, rolloff_factor = 1f, doppler_factor = 1f, spatial_blend = 1f, cone_inner_deg = 360f,
                cone_outer_deg = 360f, cone_outer_gain = 1f, air_absorption = 1f, mode = KLANG_SPATIAL_HRTF,
            };
            spatial->forward[2] = 1f;
            return KLANG_STATUS_OK;
        }

        internal override int DspDefault(uint kind, NativeDspParams* values)
        {
            *values = new NativeDspParams { kind = kind, key_bus = KLANG_BUS_NONE, wet = 1f, ramp_ms = 20f };
            return kind <= KLANG_DSP_CHORUS ? KLANG_STATUS_OK : KLANG_STATUS_INVALID_ARGUMENT;
        }

        internal override int SetSpatial(ulong engine, ulong* voices, NativeSpatialParams* spatial, uint count) => Check(engine);
        internal override int SetListener(ulong engine, NativeListenerParams* listener) => Check(engine);
        internal override int SetAcoustics(ulong engine, ulong voice, NativeAcousticState* state) => Check(engine);
        internal override int SetRolloff(ulong engine, uint curve, float* gains, uint count) => Check(engine);
        internal override int BusParent(ulong engine, uint bus, uint parent) => Check(engine);
        internal override int BusParams(ulong engine, uint bus, NativeBusParams* values) => Check(engine);
        internal override int BusSend(ulong engine, uint source, uint destination, NativeSendParams* values) => Check(engine);
        internal override int BusDsp(ulong engine, uint bus, uint slot, NativeDspParams* values) => Check(engine);
        internal override int SnapshotDefine(ulong engine, uint snapshot, NativeParamValue* values, uint count) => Check(engine);
        internal override int SnapshotApply(ulong engine, uint snapshot, NativeSnapshotTransition* transition) => Check(engine);
        internal override ulong BindOutput(ulong engine) => 0UL;
        internal override int UnbindOutput(ulong token) => 0;
    }
}
