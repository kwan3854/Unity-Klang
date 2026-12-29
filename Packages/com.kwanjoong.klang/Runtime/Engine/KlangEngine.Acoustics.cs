#nullable enable
using System;
using Klang.Native;
using UnityEngine;

namespace Klang
{
    public sealed unsafe partial class KlangEngine
    {
        private const float SpeedOfSound = 343f;
        private KlangListenerPose _listener;
        private KlangAcousticProbeSnapshot _room;
        private bool _hasRoom;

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

        public KlangResult SetListener(in KlangListenerPose pose)
        {
            if (_engine == 0UL) return KlangError.EngineNotRunning;
            if (!KlangMath.IsFinite(pose.Position) || !KlangMath.IsFinite(pose.Forward) || !KlangMath.IsFinite(pose.Up) || !KlangMath.IsFinite(pose.Velocity)) return KlangError.NotFinite;
            Vector3 forward = pose.Forward.normalized, right = Vector3.Cross(pose.Up, forward).normalized;
            if (forward == Vector3.zero || right == Vector3.zero) return KlangError.InvalidArgument; // no such orientation
            if (pose.Position == _listener.Position && forward == _listener.Forward && pose.Up == _listener.Up && pose.Velocity == _listener.Velocity) return KlangResult.Ok;
            _listener = new KlangListenerPose { Position = pose.Position, Forward = forward, Up = pose.Up, Velocity = pose.Velocity };
            return KlangResult.FromNative(SendListener());
        }

        private int SendListener()
        {
            Vector3 up = Vector3.Cross(_listener.Forward, Vector3.Cross(_listener.Up, _listener.Forward)).normalized;
            NativeListenerParams values = default;
            Set(values.position, _listener.Position);
            Set(values.velocity, _listener.Velocity);
            Set(values.forward, _listener.Forward);
            Set(values.up, up);
            values.head_radius_m = 0.0875f;
            values.output_mode = KlangAbi.KLANG_LISTENER_HEADPHONES;
            return _api.SetListener(_engine, &values);
        }

        private static void Set(float* target, in Vector3 value)
        {
            target[0] = value.x;
            target[1] = value.y;
            target[2] = value.z;
        }

        /// <summary>The room around the listener. A snapshot whose sequence was already taken is skipped.</summary>
        public KlangResult SetRoom(in KlangAcousticProbeSnapshot room)
        {
            if (_engine == 0UL) return KlangError.EngineNotRunning;
            if (room.StructSize != KlangAcousticProbeSnapshot.ExpectedSize) return KlangError.InvalidArgument;
            if (_hasRoom && room.Sequence == _room.Sequence) return KlangResult.Ok;
            fixed (KlangAcousticProbeSnapshot* source = &room)
            {
                float* values = (float*)source;
                for (int i = 2; i < KlangAcousticProbeSnapshot.ExpectedSize / sizeof(float); i++) if (!float.IsFinite(values[i])) return KlangError.NotFinite;
            }

            _room = room;
            _hasRoom = true;
            float width = room.DistancePosX + room.DistanceNegX, depth = room.DistancePosZ + room.DistanceNegZ;
            if (width > 0f && depth > 0f) SetGlobalRtpc(KlangRtpcId.RoomSize, width * depth); // floor, square metres
            // A voice with its own path carries a copy of the room.
            for (int a = 0; a < _activeCount; a++) _instances[_active[a]].AcousticsDirty |= _instances[_active[a]].HasObstruction;
            return KlangResult.FromNative(SendRoom());
        }

        private int SendRoom()
        {
            NativeAcousticState state = RoomState(Vector3.zero);
            return _api.SetAcoustics(_engine, KlangAbi.KLANG_INVALID_ID, &state);
        }

        private void SendObstruction(int index)
        {
            ref KlangInstance instance = ref _instances[index];
            instance.AcousticsDirty = false;
            instance.SentObstruction = instance.Obstruction;
            NativeAcousticState state = RoomState(instance.HasPosition ? instance.Position - _listener.Position : Vector3.zero);
            state.direct_occlusion = instance.Obstruction.Occlusion;
            state.transmission_lpf_hz = instance.Obstruction.TransmissionLowPassHz;
            state.blend_ms = 60f;
            for (int slot = instance.FirstVoice; slot >= 0; slot = _voices[slot].Next)
            {
                if (_api.SetAcoustics(_engine, _voices[slot].Id, &state) == KlangAbi.KLANG_STATUS_COMMAND_RING_FULL) instance.AcousticsDirty = true;
            }
        }

        /// <summary>The scan in the units of the ABI, with the first reflection of each wall for a source at that offset.</summary>
        private NativeAcousticState RoomState(Vector3 source)
        {
            ref KlangAcousticProbeSnapshot room = ref _room;
            NativeAcousticState state = default;
            float* distance = stackalloc float[] { room.DistancePosX, room.DistanceNegX, room.DistancePosY, room.DistanceNegY, room.DistancePosZ, room.DistanceNegZ };
            float* reflect = stackalloc float[] { room.ReflectPosX, room.ReflectNegX, room.ReflectPosY, room.ReflectNegY, room.ReflectPosZ, room.ReflectNegZ };
            Vector3 right = Vector3.Cross(_listener.Up, _listener.Forward).normalized;
            float direct = source.magnitude;
            for (int i = 0; i < 6; i++)
            {
                float gain = Mathf.Clamp01(reflect[i]);
                state.wall_distance_m[i] = Math.Max(0f, distance[i]);
                state.wall_absorption[i] = distance[i] > 0f ? 1f - gain * gain : 1f; // reflected energy is what was not absorbed
                if (distance[i] <= 0f) continue;
                Vector3 normal = Vector3.zero;
                normal[i >> 1] = (i & 1) == 0 ? 1f : -1f;
                float gap = distance[i] - Vector3.Dot(source, normal);
                if (gap <= 0f) continue; // the source is behind this wall
                Vector3 image = source + normal * (2f * gap);
                float path = image.magnitude, delay = (path - direct) / SpeedOfSound * 1000f;
                if (delay < 1f || delay > 120f) continue;
                state.tap_delay_ms[i] = delay;
                state.tap_gain[i] = 0.3f * gain * (1f + direct) / (1f + path);
                state.tap_pan[i] = Mathf.Clamp(Vector3.Dot(image, right) / path, -1f, 1f);
            }

            state.room_volume_m3 = Math.Max(0f, room.VolumeCubicMetres);
            state.rt60_s = Mathf.Clamp(room.Rt60Mid, 0.1f, 12f);
            state.transmission_lpf_hz = 20000f;
            state.early_gain = Mathf.Clamp(room.EarlyGain, 0f, 2f);
            state.late_gain = Mathf.Clamp(room.LateGain, 0f, 2f);
            state.hf_ratio = Mathf.Clamp(room.Rt60Mid > 0f ? room.Rt60High / room.Rt60Mid : 1f, 0.1f, 1f);
            state.pre_delay_ms = Mathf.Clamp(room.PreDelay * 1000f, 0f, 250f);
            state.blend_ms = Mathf.Lerp(400f, 100f, room.Confidence);
            return state;
        }

        /// <summary>Until somebody scans: outdoors (SPEC_02, OutdoorYard).</summary>
        private static KlangAcousticProbeSnapshot DefaultRoom() => new KlangAcousticProbeSnapshot
        {
            StructSize = KlangAcousticProbeSnapshot.ExpectedSize, Openness = 1f, Rt60Low = 0.2f, Rt60Mid = 0.2f, Rt60High = 0.18f,
            PreDelay = 0.032f, EarlyGain = 0.18f, LateGain = 0.025f, Confidence = 1f,
        };
    }
}
