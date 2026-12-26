#nullable enable
using System;
using System.Threading;
using Unity.Profiling;
using UnityEngine;

namespace Klang.Components
{
    [DefaultExecutionOrder(150), DisallowMultipleComponent]
    public sealed class KlangVoiceEmitter : KlangSpatialSource
    {
        public enum Input { Network, Microphone }
        [Tooltip("Supply ordered mono PCM from one producer. Network transport, permissions and echo cancellation are upstream.")]
        public Input source;
        public string microphoneDevice = "";
        public int sampleRate = 48000;
        public KlangVoiceFx fx;
        public KlangSpatialMode spatialMode = KlangSpatialMode.Hrtf;
        public bool openOnEnable = true;
        public float VoiceRms01 { get; private set; }
        public float VoicePeak01 { get; private set; }
        public float Mouth01 { get; private set; }
        public float HeadScale { get; private set; } = 1f;
        public KlangVoiceLevel Level { get; private set; }
        public long DroppedFrames => Interlocked.Read(ref _dropped);
        internal override bool IsChat => true;
        internal override bool IsSpatial => spatialMode != KlangSpatialMode.Flat2D;

        // Publish service and generation as a unit. An in-flight network write can only address its old generation.
        private sealed class Stream
        {
            internal readonly IKlangVoiceChat Chat;
            internal readonly KlangHandle Handle;
            internal readonly bool Local;
            internal Stream(IKlangVoiceChat chat, KlangHandle handle, bool local)
            {
                Chat = chat;
                Handle = handle;
                Local = local;
            }
        }

        private static readonly ProfilerMarker Marker = new("Klang.Voice");
        private Stream? _stream;
        private long _dropped;
        private string _device = "";
        private AudioClip? _clip;
        private float[]? _buffer;
        private int _read, _frames;
        private float _stale;

        private void OnEnable()
        {
            if (openOnEnable) Open();
        }

        public KlangResult<KlangHandle> Open()
        {
            if (Handle.IsAssigned) return KlangError.InvalidState;
            if (sampleRate != 16000 && sampleRate != 24000 && sampleRate != 48000) return KlangError.UnsupportedFormat;
            var engine = Engine;
            if (engine is not IKlangVoiceChat chat) return KlangError.EngineNotRunning;
            bool local = source == Input.Microphone;
            if (local)
            {
                // Only enumerate at open. Unity can throw for an unknown device name.
                string[] devices = Microphone.devices;
                if (devices.Length == 0 || (!string.IsNullOrEmpty(microphoneDevice) &&
                    Array.IndexOf(devices, microphoneDevice) < 0)) return KlangError.AudioDeviceUnavailable;
            }
            var result = chat.OpenStream(sampleRate, spatialMode, fx);
            if (!result.TryGetValue(out var handle)) return result;
            if (local)
            {
                _device = microphoneDevice;
                _clip = Microphone.Start(_device, true, 1, sampleRate);
                if (!_clip || _clip!.frequency != sampleRate)
                {
                    EndCapture();
                    chat.CloseStream(handle);
                    return KlangError.AudioDeviceUnavailable;
                }
                _frames = sampleRate / 100;
                _buffer = new float[_frames * _clip.channels];
                _read = 0;
            }
            var tracked = Track(engine, handle);
            if (tracked.IsError)
            {
                EndCapture();
                chat.CloseStream(handle);
                return tracked.Error;
            }
            engine.SetMotion(handle, Position, default);
            Interlocked.Exchange(ref _dropped, 0);
            Volatile.Write(ref _stream, new Stream(chat, handle, local));
            return handle;
        }

        /// <summary>Network producer only. Returns the accepted prefix. Drop any unwritten suffix.</summary>
        public KlangResult<int> Write(ReadOnlySpan<float> mono)
        {
            var stream = Volatile.Read(ref _stream);
            if (stream == null || stream.Local) return KlangError.InvalidState;
            return Send(stream, mono);
        }

        private KlangResult<int> Send(Stream stream, ReadOnlySpan<float> mono)
        {
            var result = stream.Chat.Write(stream.Handle, mono);
            int missed = mono.Length - result.Value;
            if (missed > 0) Interlocked.Add(ref _dropped, missed);
            return result;
        }

        private void Update() => Poll(Time.unscaledDeltaTime);

        /// <summary>Main thread. Reads whole 10 ms packets and consumes the latest post-gate level.</summary>
        public void Poll(float dt)
        {
            using var scope = Marker.Auto();
            var stream = Volatile.Read(ref _stream);
            if (stream == null) return;
            if (stream.Local && _clip) Capture(stream, _clip!, _buffer!);
            if (stream.Chat.TryReadLevel(stream.Handle, out var level))
            {
                Level = level;
                VoiceRms01 = float.IsFinite(level.Rms) ? Mathf.Clamp01(level.Rms) : 0f;
                VoicePeak01 = float.IsFinite(level.Peak) ? Mathf.Clamp01(level.Peak) : 0f;
                _stale = 0f;
            }
            else if ((_stale += dt) >= .1f)
            {
                Level = default;
                VoicePeak01 = VoiceRms01 = 0f;
            }
            Mouth01 = Follow(Mouth01, Mathf.Clamp01(6f * VoiceRms01), dt);
            HeadScale = Follow(HeadScale, 1f + .18f * Mathf.Clamp01(4f * VoicePeak01), dt);
        }

        private static float Follow(float current, float target, float dt) =>
            Mathf.Lerp(current, target, 1f - Mathf.Exp(-dt / (target > current ? .025f : .1f)));

        private void Capture(Stream stream, AudioClip clip, float[] buffer)
        {
            int write = Microphone.GetPosition(_device);
            if (write < 0) return;
            int size = clip.samples;
            int ready = (write - _read + size) % size;
            // Bound work after a hitch. Keep the newest 30 ms if over 80 ms behind.
            if (ready > 8 * _frames)
            {
                int skip = ready - 3 * _frames;
                Interlocked.Add(ref _dropped, skip);
                _read = (_read + skip) % size;
                ready -= skip;
            }
            while (ready >= _frames)
            {
                if (!ReadMonoPacket(clip, _read, buffer)) break;
                Send(stream, buffer.AsSpan(0, _frames));
                _read = (_read + _frames) % size;
                ready -= _frames;
            }
        }

        /// <summary>Read a looping capture clip into caller-owned storage. Mono occupies the first buffer.Length/channels samples.</summary>
        public static bool ReadMonoPacket(AudioClip clip, int offset, float[] buffer)
        {
            if (!clip || buffer == null || buffer.Length == 0 || offset < 0 || offset >= clip.samples) return false;
            int channels = clip.channels;
            if (channels < 1 || buffer.Length % channels != 0 || !clip.GetData(buffer, offset)) return false;
            if (channels == 1) return true;
            int frames = buffer.Length / channels;
            for (int i = 0; i < frames; i++)
            {
                float sum = 0;
                for (int c = 0; c < channels; c++) sum += buffer[i * channels + c];
                buffer[i] = sum / channels;
            }
            return true;
        }

        private void EndCapture()
        {
            if (_clip)
            {
                Microphone.End(_device);
                Destroy(_clip);
                _clip = null;
            }
            _buffer = null;
        }

        public KlangResult Close()
        {
            var stream = Interlocked.Exchange(ref _stream, null);
            if (stream == null) return KlangError.StaleHandle;
            EndCapture();
            Untrack();
            Level = default;
            VoiceRms01 = VoicePeak01 = Mouth01 = _stale = 0f;
            HeadScale = 1f;
            return stream.Chat.CloseStream(stream.Handle);
        }

        protected override void Release() => Close();
    }
}
