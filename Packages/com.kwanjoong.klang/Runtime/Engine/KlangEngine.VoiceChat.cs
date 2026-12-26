#nullable enable
using System;
using System.Threading;
using Klang.Native;
using UnityEngine;

namespace Klang
{
    public sealed unsafe partial class KlangEngine
    {
        private const int StreamFrames = 8192;
        private const float StreamLatencyMs = 30f;

        // Read by the threads that write PCM: the handle that owns a slot, and the native stream behind it.
        private readonly long[] _streamHandles, _streams;
        private readonly KlangVoiceLevel[] _levels;
        private readonly ulong[] _levelTimes;

        /// <summary>
        /// Opens a stream for one speaker: mono at 16, 24 or 48 kHz. It starts at the listener; move it with
        /// <see cref="SetMotion"/>. A change of audio device can end it, then writing returns ForeignHandle: open a new one.
        /// </summary>
        public KlangResult<KlangHandle> OpenStream(int sampleRate, KlangSpatialMode mode, KlangVoiceFx fx = KlangVoiceFx.Clean)
        {
            KlangError error = TryOpenStream(sampleRate, mode, fx, out KlangHandle handle);
            if (error == KlangError.None) return handle;
            return Refused(error, "OpenStream");
        }

        private KlangError TryOpenStream(int sampleRate, KlangSpatialMode mode, KlangVoiceFx fx, out KlangHandle handle)
        {
            handle = default;
            if (_engine == 0UL) return KlangError.EngineNotRunning;
            if (sampleRate != 16000 && sampleRate != 24000 && sampleRate != 48000) return KlangError.UnsupportedFormat;
            if ((uint)mode > (uint)KlangSpatialMode.Hrtf || (uint)fx > (uint)KlangVoiceFx.TinCan) return KlangError.InvalidArgument;
            var desc = new NativePcmStreamDesc
            {
                struct_size = (uint)sizeof(NativePcmStreamDesc), sample_rate = (uint)sampleRate, channels = 1, flags = KlangAbi.KLANG_PCM_FLAG_VOICE_CHAT,
                capacity_frames = StreamFrames, target_latency_ms = StreamLatencyMs,
            };
            int index = Allocate(KlangInstanceKind.Stream);
            if (index < 0) return KlangError.CapacityExceeded;
            ref KlangInstance instance = ref _instances[index];
            instance.StreamMode = mode;
            instance.Priority = 230; // people first
            instance.Bus = _mixer.HasVoiceColours && fx != KlangVoiceFx.Clean
                ? (KlangBusKind)(fx == KlangVoiceFx.TinCan ? KlangMixerData.TinCanBus : KlangMixerData.WalkieTalkieBus) : KlangBusKind.Voice;
            instance.Position = _listener.Position;
            instance.HasPosition = mode != KlangSpatialMode.Flat2D;
            instance.ReverbSendDb = mode != KlangSpatialMode.Flat2D ? -12f : KlangMath.SilenceDb;
            instance.MinDistance = _spatial.min_distance_m;
            instance.MaxDistance = _spatial.max_distance_m;
            KlangResult created = KlangResult.FromNative(_api.StreamCreate(_engine, &desc, out ulong stream));
            if (created.IsError)
            {
                Release(index);
                return created.Error;
            }

            instance.Stream = stream;
            KlangVoiceMix mix = ContactMix(ref instance);
            NativeVoiceCommand command = Command(ref instance, index, mix);
            command.source_kind = KlangAbi.KLANG_SOURCE_PCM_STREAM;
            command.source = stream;
            command.flags |= KlangAbi.KLANG_VOICE_FLAG_EMIT_ENVELOPE;
            NativeSpatialParams spatial;
            NativeSpatialParams* placed = null;
            if (mode != KlangSpatialMode.Flat2D)
            {
                command.flags |= KlangAbi.KLANG_VOICE_FLAG_SPATIAL;
                Place(ref instance, ContactSpatial(ref instance), &spatial);
                placed = &spatial;
            }

            KlangError error = AddContactVoice(index, _api.Play(_engine, &command, placed, out ulong voice), voice, mix);
            if (error != KlangError.None)
            {
                Release(index);
                return error;
            }

            handle = HandleOf(index);
            _levels[index] = default;
            _levelTimes[index] = 0UL;
            Volatile.Write(ref _streams[index], unchecked((long)stream));
            Volatile.Write(ref _streamHandles[index], unchecked((long)handle.Raw));
            return KlangError.None;
        }

        /// <summary>
        /// Any one thread per stream. Returns how many frames fitted. Closing the stream or the engine meanwhile is safe:
        /// the native side checks both ids again and refuses them.
        /// </summary>
        public KlangResult<int> Write(KlangHandle stream, ReadOnlySpan<float> mono)
        {
            ulong engine = Volatile.Read(ref _engine);
            if (engine == 0UL) return KlangError.EngineNotRunning;
            if (!stream.IsAssigned) return KlangError.StaleHandle;
            if (stream.EngineToken != _token) return KlangError.ForeignHandle;
            int index = stream.Index;
            if ((uint)index >= (uint)_streamHandles.Length) return KlangError.StaleHandle;
            ulong native = unchecked((ulong)Volatile.Read(ref _streams[index]));
            // The id was read before this check, so a match proves that it belongs to this handle.
            if (unchecked((ulong)Volatile.Read(ref _streamHandles[index])) != stream.Raw) return KlangError.StaleHandle;
            if (mono.IsEmpty) return 0;
            uint written;
            int status;
            fixed (float* pcm = mono) status = _api.StreamWrite(engine, native, pcm, (uint)mono.Length, out written);
            return status == KlangAbi.KLANG_STATUS_OK ? (int)written : KlangResult<int>.Fail(KlangResult.MapNative(status));
        }

        /// <summary>The newest level of the stream. False when there is none, or when it is older than a tenth of a second.</summary>
        public bool TryReadLevel(KlangHandle stream, out KlangVoiceLevel level)
        {
            level = default;
            if (Resolve(stream, out int index) != KlangError.None || _instances[index].Kind != KlangInstanceKind.Stream) return false;
            ulong time = _levelTimes[index];
            if (time == 0UL || (_clock > time && _clock - time > (ulong)(_sampleRate / 10 + _blockFrames))) return false;
            level = _levels[index];
            return true;
        }

        public KlangResult CloseStream(KlangHandle stream)
        {
            KlangError error = Resolve(stream, out int index);
            if (error != KlangError.None) return error;
            if (_instances[index].Kind != KlangInstanceKind.Stream) return KlangError.InvalidArgument;
            if (_instances[index].Stopping) return KlangError.StaleHandle;
            Volatile.Write(ref _streamHandles[index], 0L);
            StopInstance(index, 10f); // the stream itself goes when its voice has ended
            return KlangResult.Ok;
        }

        private void ForgetStream(int index)
        {
            Volatile.Write(ref _streamHandles[index], 0L);
            Volatile.Write(ref _streams[index], 0L);
            if (_instances[index].Stream != 0UL && _engine != 0UL) _api.StreamDestroy(_engine, _instances[index].Stream);
            _instances[index].Stream = 0UL;
        }

        private void PollEnvelopes()
        {
            if (_api.ReadEnvelopes(_engine, _scratch.Envelopes, KlangScratch.VoiceCapacity, out uint count) != KlangAbi.KLANG_STATUS_OK) return;
            for (uint i = 0; i < count; i++)
            {
                NativeVoiceEnvelope* envelope = _scratch.Envelopes + i;
                if (Resolve(new KlangHandle(envelope->user_data), out int index) != KlangError.None) continue;
                _levelTimes[index] = envelope->sample_time;
                _levels[index] = new KlangVoiceLevel
                {
                    Rms = envelope->rms, Peak = envelope->peak, PitchHz = envelope->pitch_hz, PitchConfidence = envelope->pitch_confidence,
                    IsSpeaking = (byte)(envelope->speaking != 0 ? 1 : 0),
                };
            }
        }
    }
}
