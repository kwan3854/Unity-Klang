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
            if (!KlangMath.IsFinite(request.Forward) || !KlangMath.IsFinite(request.Position) || !KlangMath.IsFinite(request.Velocity) || !float.IsFinite(request.GainDb) || !float.IsFinite(request.PitchSemitones)) return KlangError.NotFinite;
            if ((uint)request.Quantize > (uint)KlangQuantize.NextMarker) return KlangError.InvalidArgument;
            if (!_events.TryGetValue(request.Event.Value, out KlangEventData? data)) return _events.Count == 0 ? KlangError.BankNotLoaded : KlangError.UnknownEvent;
            if (data.Root < 0) return KlangError.AssetNotBaked;
            if (data.Native < 0 || data.Cooldown > LongestCooldown)
            {
                KlangError refusal = Admit(data, request);
                if (refusal != KlangError.None) return refusal;
            }

            uint rng = _rng;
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
            instance.Forward = request.Forward.normalized;
            instance.HasPosition = request.HasPosition;
            instance.Emitter = request.Emitter;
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
            KlangError error = data.Native >= 0 ? BeginEvent(index, data, request.Flags) : KlangError.None;
            if (error != KlangError.None)
            {
                // A refusal leaves no trace: the next sound is the one that would have come without it.
                Release(index);
                _rng = rng;
                return error;
            }

            var start = new KlangStart { Instance = index, Quantize = (uint)request.Quantize };
            var path = default(KlangVoicePath);
            StartNode(ref start, data.Root, ref path);
            if (start.Voices == 0 && instance.FirstProgram < 0)
            {
                CloseNative(ref instance);
                Release(index);
                return start.Error != KlangError.Uninitialized ? start.Error : KlangError.AssetNotBaked;
            }

            LastPlay(data, request.Emitter) = _clock / (double)_sampleRate;
            handle = HandleOf(index);
            return KlangError.None;
        }

        /// <summary>Where the event remembers its last start: once, or once per emitter.</summary>
        private static ref double LastPlay(KlangEventData data, ulong emitter)
        {
            if (data.PerEmitter && data.LastPlays != null) return ref data.LastPlays.Get(emitter);
            return ref data.LastPlay;
        }

        /// <summary>
        /// The limits of an event on this side, for a library without instances and for cooldowns that are too long for it.
        /// It knows distances but no loudness, so nothing is culled for being quiet.
        /// </summary>
        private KlangError Admit(KlangEventData data, in KlangPlayRequest request)
        {
            const KlangPlayFlags free = KlangPlayFlags.IgnoreCooldown | KlangPlayFlags.Preview;
            bool native = data.Native >= 0;
            if (!native && data.MaxDistance > 0f && !data.Endless && request.HasPosition && data.Spatial != KlangSpatialMode.Flat2D && (request.Flags & KlangPlayFlags.Preview) == 0
                && Vector3.Distance(request.Position, _listener.Position) > data.MaxDistance) return KlangError.Culled;
            if (data.Cooldown > 0f && (request.Flags & free) == 0 && _clock / (double)_sampleRate - LastPlay(data, request.Emitter) < data.Cooldown) return KlangError.CooldownActive;
            if (native) return KlangError.None;
            int live = data.Active;
            if (data.PerEmitter)
            {
                live = 0;
                for (int i = data.FirstInstance; i >= 0; i = _instances[i].Next) if (_instances[i].Emitter == request.Emitter) live++;
            }

            if (live < data.MaxInstances) return KlangError.None;
            int victim = FindVictim(data, request.Emitter);
            if (victim < 0) return KlangError.PolyphonyLimitReached;
            StopInstance(victim, StealFadeMs);
            return KlangError.None;
        }

        /// <summary>The instance that makes room, or -1 when the event would rather not start another one.</summary>
        private int FindVictim(KlangEventData data, ulong emitter)
        {
            if (data.Steal == KlangEventSO.Steal.RejectNew) return -1;
            int victim = -1;
            float worst = float.NegativeInfinity;
            for (int i = data.FirstInstance; i >= 0; i = _instances[i].Next)
            {
                if (data.PerEmitter && _instances[i].Emitter != emitter) continue;
                if (data.Steal == KlangEventSO.Steal.Oldest) return i;
                float score = data.Steal == KlangEventSO.Steal.Farthest ? (_instances[i].Position - _listener.Position).sqrMagnitude : -EstimateAudibility(ref _instances[i]);
                if (victim < 0 || score > worst) { worst = score; victim = i; }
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

        public KlangResult Stop(KlangHandle handle, float fadeSeconds = -1f)
        {
            KlangError error = Resolve(handle, out int index);
            if (error != KlangError.None) return error;
            if (!float.IsFinite(fadeSeconds)) return KlangError.NotFinite;
            ref KlangInstance instance = ref _instances[index];
            if (instance.Kind == KlangInstanceKind.Track) return StopTrack(fadeSeconds == -1f ? .02f : fadeSeconds);
            if (instance.Kind == KlangInstanceKind.Stream) return CloseStream(handle);
            // A sequence that starts over does so when somebody stops it, not when it runs out.
            KlangEventData? data = instance.Event;
            if (data != null) for (int i = 0; i < data.Nodes.Length; i++) if (data.Nodes[i].RestartOnStop) data.Nodes[i].Cursor = 0;
            float fadeMs = Mathf.Max(0f, fadeSeconds) * 1000f;
            if (fadeSeconds == -1f)
            {
                fadeMs = 20f;
                if (data != null)
                    foreach (ref readonly var source in data.Modulators.AsSpan())
                        if (source.Kind == KlangModulatorSO.Kind.Envelope)
                            fadeMs = Math.Max(fadeMs, source.ReleaseMs);
            }
            StopInstance(index, fadeMs);
            return KlangResult.Ok;
        }

        /// <summary>The handle stays valid while the sound fades, so a moving emitter keeps moving.</summary>
        private void StopInstance(int index, float fadeMs)
        {
            ref KlangInstance instance = ref _instances[index];
            instance.Stopping = true;
            instance.StopFadeMs = Math.Min(fadeMs, LongFadeMs);
            FreePrograms(ref instance);
            Unlink(index);
            SendStops(index);
            ReleaseIfDone(index);
        }

        /// <summary>Tells every voice to fade out. What a full queue refuses is sent again by the next flush.</summary>
        private void SendStops(int index)
        {
            ref KlangInstance instance = ref _instances[index];
            if (instance.Native != 0UL)
            {
                if (_api.InstanceStop(_engine, instance.Native, instance.StopFadeMs) == KlangAbi.KLANG_STATUS_COMMAND_RING_FULL) return;
                LeaveNative(ref instance);
            }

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
            => Move(handle, position, velocity, null);

        /// <summary>Update the emission cone even when the source only turns in place.</summary>
        public KlangResult SetMotion(KlangHandle handle, Vector3 position, Vector3 velocity, Vector3 forward)
            => Move(handle, position, velocity, forward);

        private KlangResult Move(KlangHandle handle, Vector3 position, Vector3 velocity, Vector3? forward)
        {
            KlangError error = Resolve(handle, out int index);
            if (error != KlangError.None) return error;
            if (!KlangMath.IsFinite(position) || !KlangMath.IsFinite(velocity)) return KlangError.NotFinite;
            ref KlangInstance instance = ref _instances[index];
            if (forward.HasValue && !KlangMath.IsFinite(forward.Value)) return KlangError.NotFinite;
            Vector3 axis = forward.HasValue ? forward.Value.normalized : instance.Forward;
            if (instance.HasPosition && instance.Position == position && instance.Velocity == velocity && instance.Forward == axis) return KlangResult.Ok;
            instance.Forward = axis;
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
            if (_parameters.Rules[instance.Event!.Parameters[local]].IsShared) return SetGlobalRtpc(parameter, value);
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

        /// <summary>For every sound that uses the parameter and has no value of its own. A parameter that is not per instance has only this one.</summary>
        public KlangResult SetGlobalRtpc(KlangRtpcId parameter, float value)
        {
            if (_engine == 0UL) return KlangError.EngineNotRunning;
            if (!float.IsFinite(value)) return KlangError.NotFinite;
            int global = _parameters.Find(parameter);
            if (global < 0) return KlangError.UnknownParameter;
            if (_parameters.IsSet[global] && _parameters.Values[global] == value) return KlangResult.Ok;
            _parameters.Values[global] = value;
            _parameters.IsSet[global] = true;
            _sharedDirty |= _parameters.Rules[global].IsShared;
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
