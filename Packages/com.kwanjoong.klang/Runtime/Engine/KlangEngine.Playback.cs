#nullable enable
using System;
using Klang.Authoring;
using Klang.Native;
using UnityEngine;

namespace Klang
{
    public sealed unsafe partial class KlangEngine
    {
        private const float StealFadeMs = 8f;

        public KlangResult<KlangHandle> Play(in KlangPlayRequest request)
        {
            KlangError error = TryPlay(request, out KlangHandle handle);
            if (error == KlangError.None) return handle;
            KlangLog.Failure(error, "Play");
            return error;
        }

        private KlangError TryPlay(in KlangPlayRequest request, out KlangHandle handle)
        {
            handle = default;
            if (_engine == 0UL) return KlangError.EngineNotRunning;
            if (!request.Event.IsValid) return KlangError.InvalidId;
            if (!KlangMath.IsFinite(request.Position) || !KlangMath.IsFinite(request.Velocity) || !float.IsFinite(request.GainDb) || !float.IsFinite(request.PitchSemitones)) return KlangError.NotFinite;
            if ((uint)request.Quantize > (uint)KlangQuantize.NextMarker) return KlangError.InvalidArgument;
            if (!_events.TryGetValue(request.Event.Value, out KlangEventData? data)) return _events.Count == 0 ? KlangError.BankNotLoaded : KlangError.UnknownEvent;
            if (data.Root < 0) return KlangError.AssetNotBaked;
            double now = _clock / (double)_sampleRate;
            if (data.Cooldown > 0f && now - data.LastPlay < data.Cooldown && (request.Flags & (KlangPlayFlags.IgnoreCooldown | KlangPlayFlags.Preview)) == 0) return KlangError.CooldownActive;
            if (data.Active >= data.MaxInstances)
            {
                int victim = FindVictim(data, request.Position);
                if (victim < 0) return KlangError.PolyphonyLimitReached;
                StopInstance(victim, StealFadeMs);
            }

            int index = Allocate(KlangInstanceKind.Event);
            if (index < 0) return KlangError.CapacityExceeded;
            ref KlangInstance instance = ref _instances[index];
            Link(index, data);
            instance.Bus = data.Bus;
            instance.Priority = (byte)data.Priority;
            instance.Paused = (request.Flags & KlangPlayFlags.StartPaused) != 0;
            instance.PausedAt = _clock;
            instance.Position = request.Position;
            instance.Velocity = request.Velocity;
            instance.HasPosition = request.HasPosition;
            if (request.Seed != 0)
            {
                instance.Rng = request.Seed;
                instance.FixedSeed = true;
            }

            instance.GainDb = request.GainDb + KlangMath.NextRange(ref instance.Rng, data.GainMinDb, data.GainMaxDb);
            instance.PitchSemitones = request.PitchSemitones + KlangMath.NextRange(ref instance.Rng, data.PitchMin, data.PitchMax);
            instance.ReverbSendDb = data.ReverbSendDb;
            instance.MinDistance = data.SpatialTemplate.min_distance_m;
            instance.MaxDistance = data.SpatialTemplate.max_distance_m;
            for (int i = 0; i < KlangEventData.MaxGroups; i++) _switches[index * KlangEventData.MaxGroups + i] = 0UL;

            var start = new KlangStart { Instance = index, Quantize = (uint)request.Quantize };
            var path = default(KlangVoicePath);
            StartNode(ref start, data.Root, ref path);
            if (start.Voices == 0 && instance.FirstProgram < 0)
            {
                Release(index);
                return start.Error != KlangError.Uninitialized ? start.Error : KlangError.AssetNotBaked;
            }

            data.LastPlay = now;
            handle = HandleOf(index);
            return KlangError.None;
        }

        /// <summary>The instance that makes room, or -1 when the event would rather not start another one.</summary>
        private int FindVictim(KlangEventData data, in Vector3 position)
        {
            if (data.Steal == KlangEventSO.Steal.RejectNew) return -1;
            if (data.Steal == KlangEventSO.Steal.Oldest) return data.FirstInstance;
            int victim = data.FirstInstance;
            float worst = float.NegativeInfinity;
            for (int i = data.FirstInstance; i >= 0; i = _instances[i].Next)
            {
                float score = data.Steal == KlangEventSO.Steal.Farthest ? (_instances[i].Position - _listener.Position).sqrMagnitude : -EstimateAudibility(ref _instances[i]);
                if (score > worst) { worst = score; victim = i; }
            }

            return victim;
        }

        /// <summary>Linear gain after distance and occlusion, without what the mixer does later.</summary>
        private float EstimateAudibility(ref KlangInstance instance)
        {
            float gain = instance.FirstVoice >= 0 && instance.Event != null ? _voices[instance.FirstVoice].Sent.Gain : KlangMath.DbToGain(instance.GainDb);
            if (instance.HasPosition)
            {
                float distance = Vector3.Distance(instance.Position, _listener.Position);
                gain *= distance >= instance.MaxDistance ? 0f : instance.MinDistance / Mathf.Max(distance, instance.MinDistance);
            }

            return gain * (1f - instance.Obstruction.Occlusion * 0.9f);
        }

        public KlangResult Stop(KlangHandle handle, float fadeSeconds = 0.02f)
        {
            KlangError error = Resolve(handle, out int index);
            if (error != KlangError.None) return error;
            if (!float.IsFinite(fadeSeconds)) return KlangError.NotFinite;
            ref KlangInstance instance = ref _instances[index];
            if (instance.Kind == KlangInstanceKind.Track) return StopTrack(fadeSeconds);
            if (instance.Kind == KlangInstanceKind.Stream) return CloseStream(handle);
            // A sequence that starts over does so when somebody stops it, not when it runs out.
            KlangEventData? data = instance.Event;
            if (data != null) for (int i = 0; i < data.Nodes.Length; i++) if (data.Nodes[i].RestartOnStop) data.Nodes[i].Cursor = 0;
            StopInstance(index, Mathf.Max(0f, fadeSeconds) * 1000f);
            return KlangResult.Ok;
        }

        /// <summary>The handle stays valid while the sound fades, so a moving emitter keeps moving.</summary>
        private void StopInstance(int index, float fadeMs)
        {
            ref KlangInstance instance = ref _instances[index];
            instance.Stopping = true;
            instance.StopFadeMs = fadeMs;
            FreePrograms(ref instance);
            Unlink(index);
            SendStops(index);
            ReleaseIfDone(index);
        }

        /// <summary>Tells every voice to fade out. What a full queue refuses is sent again by the next flush.</summary>
        private void SendStops(int index)
        {
            ref KlangInstance instance = ref _instances[index];
            for (int slot = instance.FirstVoice; slot >= 0; slot = _voices[slot].Next)
            {
                if (!_voices[slot].Fading) _voices[slot].Fading = StopVoice(_voices[slot].Id, instance.StopFadeMs);
            }
        }

        private bool StopVoice(ulong voice, float fadeMs)
        {
            NativeVoiceCommand command = _command;
            command.kind = KlangAbi.KLANG_VOICE_CMD_STOP;
            command.voice = voice;
            command.fade_out_ms = fadeMs;
            return _api.Submit(_engine, &command, 1, out _) != KlangAbi.KLANG_STATUS_COMMAND_RING_FULL;
        }

        public KlangResult SetPaused(KlangHandle handle, bool paused)
        {
            KlangError error = Resolve(handle, out int index);
            if (error != KlangError.None) return error;
            ref KlangInstance instance = ref _instances[index];
            if (instance.Kind == KlangInstanceKind.Track) return KlangError.NotImplemented; // music runs on its clock
            if (instance.Paused == paused || instance.Stopping) return KlangResult.Ok;
            _api.SampleClock(_engine, out _clock);
            for (int slot = instance.FirstVoice; slot >= 0; slot = _voices[slot].Next)
            {
                NativeVoiceCommand command = _command;
                command.kind = paused ? KlangAbi.KLANG_VOICE_CMD_PAUSE : KlangAbi.KLANG_VOICE_CMD_RESUME;
                command.voice = _voices[slot].Id;
                KlangResult sent = KlangResult.FromNative(_api.Submit(_engine, &command, 1, out _));
                // The state stays as it was, so calling again repeats the command for every voice.
                if (sent.Error == KlangError.CommandQueueFull) return sent;
            }

            instance.Paused = paused;
            if (paused) instance.PausedAt = _clock;
            else for (int i = instance.FirstProgram; i >= 0; i = _programs[i].Next) _programs[i].Origin += _clock - Math.Min(_clock, instance.PausedAt);
            return KlangResult.Ok;
        }

        public KlangResult SetMotion(KlangHandle handle, Vector3 position, Vector3 velocity)
        {
            KlangError error = Resolve(handle, out int index);
            if (error != KlangError.None) return error;
            if (!KlangMath.IsFinite(position) || !KlangMath.IsFinite(velocity)) return KlangError.NotFinite;
            ref KlangInstance instance = ref _instances[index];
            if (instance.HasPosition && instance.Position == position && instance.Velocity == velocity) return KlangResult.Ok;
            instance.Position = position;
            instance.Velocity = velocity;
            instance.HasPosition = instance.MotionDirty = true;
            return KlangResult.Ok;
        }

        public KlangResult SetObstruction(KlangHandle handle, in KlangObstruction obstruction)
        {
            KlangError error = Resolve(handle, out int index);
            if (error != KlangError.None) return error;
            if (!float.IsFinite(obstruction.Occlusion) || !float.IsFinite(obstruction.TransmissionLowPassHz)) return KlangError.NotFinite;
            ref KlangInstance instance = ref _instances[index];
            instance.Obstruction = new KlangObstruction { Occlusion = Mathf.Clamp01(obstruction.Occlusion), TransmissionLowPassHz = Mathf.Clamp(obstruction.TransmissionLowPassHz, 20f, 22000f) };
            // Scanners report every frame; only changes one could hear go down.
            if (!instance.HasObstruction && instance.Obstruction.Occlusion < 0.005f) return KlangResult.Ok;
            if (!instance.HasObstruction || Mathf.Abs(instance.Obstruction.Occlusion - instance.SentObstruction.Occlusion) > 0.005f
                || Mathf.Abs(instance.Obstruction.TransmissionLowPassHz - instance.SentObstruction.TransmissionLowPassHz) > instance.SentObstruction.TransmissionLowPassHz * 0.01f)
            {
                instance.HasObstruction = instance.AcousticsDirty = true;
            }

            return KlangResult.Ok;
        }

        public KlangResult SetRtpc(KlangHandle handle, KlangRtpcId parameter, float value)
        {
            KlangError error = Resolve(handle, out int index);
            if (error != KlangError.None) return error;
            if (!float.IsFinite(value)) return KlangError.NotFinite;
            ref KlangInstance instance = ref _instances[index];
            int local = instance.Event != null ? LocalParameter(instance.Event, _parameters.Find(parameter)) : -1;
            if (local < 0) return KlangError.UnknownParameter;
            ref float current = ref _values[index * KlangEventData.MaxParameters + local];
            uint bit = 1u << local;
            if ((instance.ParameterMask & bit) != 0 && current == value) return KlangResult.Ok;
            current = value;
            instance.ParameterMask |= bit;
            instance.ParametersDirty = true;
            return KlangResult.Ok;
        }

        private static int LocalParameter(KlangEventData data, int global)
        {
            if (global >= 0) for (int i = 0; i < data.Parameters.Length; i++) if (data.Parameters[i] == global) return i;
            return -1;
        }

        /// <summary>For every sound that uses the parameter and has no value of its own.</summary>
        public KlangResult SetGlobalRtpc(KlangRtpcId parameter, float value)
        {
            if (_engine == 0UL) return KlangError.EngineNotRunning;
            if (!float.IsFinite(value)) return KlangError.NotFinite;
            int global = _parameters.Find(parameter);
            if (global < 0) return KlangError.UnknownParameter;
            if (_parameters.IsSet[global] && _parameters.Values[global] == value) return KlangResult.Ok;
            _parameters.Values[global] = value;
            _parameters.IsSet[global] = true;
            for (int i = 0; i < _activeCount; i++)
            {
                ref KlangInstance instance = ref _instances[_active[i]];
                if (instance.Event != null && LocalParameter(instance.Event, global) >= 0) instance.ParametersDirty = true;
            }

            _stemsDirty = true;
            return KlangResult.Ok;
        }

        /// <summary>False from <see cref="Stop"/> on, even while the sound still fades.</summary>
        public bool IsPlaying(KlangHandle handle) => Resolve(handle, out int index) == KlangError.None && !_instances[index].Stopping;
    }
}
