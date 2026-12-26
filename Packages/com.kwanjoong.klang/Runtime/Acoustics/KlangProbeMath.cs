#nullable enable
using System;
using Unity.Collections;
using Unity.Mathematics;
using UnityEngine;

namespace Klang.Acoustics
{
    public struct KlangScanRay
    {
        public Vector3 Origin, End, HitPoint, Normal;
        /// <summary>The nearest collider: its EntityId, or its instance id before Unity 6000.3, as a number. 0: nothing was hit.</summary>
        public ulong ColliderId;
        public int HitCount;
        public float Distance, Absorption1k, Absorption4k, Scattering, Loss1k, Loss4k;
        public bool Blocked => ColliderId != 0;
        public float Occlusion => 1f - math.pow(10f, -.05f * Loss1k);
    }

    public struct KlangReflectionTap
    {
        public Vector3 Direction;
        public float Distance, DelaySeconds, Gain, Pan;
    }

    /// <summary>Optional extension for engines with per-voice image taps. Spans are valid during the call only.</summary>
    public interface IKlangAcousticPaths
    {
        KlangResult SetReflections(KlangHandle handle, uint sequence,
            ReadOnlySpan<KlangScanRay> walls, ReadOnlySpan<KlangReflectionTap> taps, float dampingHz);
    }

    /// <summary>SPEC_02 control functions shared by the Burst reducer and deterministic offline checks.</summary>
    public static class KlangProbeMath
    {
        private static float Reflection(KlangScanRay ray) =>
            ray.Distance > 0f ? math.sqrt((1f - ray.Absorption1k) * (1f - ray.Scattering)) : 0f;

        private static float Decay(float volume, float area, float absorption)
        {
            float m = math.clamp(absorption, .001f, .999f);
            float loss = m < .2f ? m : -math.log(1f - m);
            return math.clamp(.161f * volume / (area * loss), .2f, 12f);
        }

        public static KlangAcousticProbeSnapshot Estimate(NativeArray<KlangScanRay> rays, float3 listener, uint sequence)
        {
            var room = new KlangAcousticProbeSnapshot
            {
                StructSize = KlangAcousticProbeSnapshot.ExpectedSize, Sequence = sequence,
                ListenerX = listener.x, ListenerY = listener.y, ListenerZ = listener.z,
                DistancePosX = rays[0].Distance, DistanceNegX = rays[1].Distance,
                DistancePosY = rays[2].Distance, DistanceNegY = rays[3].Distance,
                DistancePosZ = rays[4].Distance, DistanceNegZ = rays[5].Distance,
                ReflectPosX = Reflection(rays[0]), ReflectNegX = Reflection(rays[1]),
                ReflectPosY = Reflection(rays[2]), ReflectNegY = Reflection(rays[3]),
                ReflectPosZ = Reflection(rays[4]), ReflectNegZ = Reflection(rays[5])
            };
            float x = room.DistancePosX + room.DistanceNegX;
            float y = room.DistancePosY + room.DistanceNegY;
            float z = room.DistancePosZ + room.DistanceNegZ;
            int misses = 0;
            float2 absorbed = default;
            for (int i = 0; i < 6; i++)
            {
                var r = rays[i];
                if (r.Distance <= 0f) misses++;
                float face = i < 2 ? y * z : i < 4 ? x * z : x * y;
                absorbed += face * new float2(r.Absorption1k, r.Absorption4k);
            }
            room.Openness = misses / 6f;
            room.Confidence = 1f - room.Openness;
            if (misses > 0)
            {
                room.AbsorptionLow = room.AbsorptionMid = room.AbsorptionHigh = 1f;
                room.Rt60Low = room.Rt60Mid = room.Rt60High = .2f;
                room.PreDelay = .032f;
                room.EarlyGain = .18f;
                room.LateGain = .025f;
                return room;
            }

            float volume = room.VolumeCubicMetres = x * y * z;
            float area = room.SurfaceSquareMetres = 2f * (x * y + x * z + y * z);
            // SPEC_02 provides two bands. Use the 1 kHz measurement for low and mid.
            room.AbsorptionLow = room.AbsorptionMid = absorbed.x / area;
            room.AbsorptionHigh = absorbed.y / area;
            room.Rt60Low = room.Rt60Mid = Decay(volume, area, room.AbsorptionMid);
            room.Rt60High = Decay(volume, area, room.AbsorptionHigh);
            room.PreDelay = math.clamp(math.min(x, math.min(y, z)) / 343f, .001f, .12f);
            room.EarlyGain = .45f;
            room.LateGain = .18f;
            return room;
        }

        public static KlangObstruction FromRays(NativeArray<KlangScanRay> rays, int start)
        {
            float2 energy = default;
            for (int i = 0; i < 5; i++)
            {
                var r = rays[start + i];
                float2 loss = math.clamp(new float2(r.Loss1k, r.Loss4k), 0f, 80f);
                float2 power = math.all(loss == 0f) ? new float2(1f) :
                    math.all(loss == 80f) ? new float2(1e-8f) : math.pow(new float2(10f), -.1f * loss);
                energy += (i == 0 ? .5f : .125f) * power;
            }
            float ratio = math.min(1f, math.sqrt(energy.y / energy.x));
            return new KlangObstruction
            {
                Occlusion = math.saturate(1f - math.sqrt(energy.x)),
                TransmissionLowPassHz = math.clamp(4000f * ratio / math.sqrt(math.max(1e-8f, 1f - ratio * ratio)), 180f, 20000f)
            };
        }

        public static KlangReflectionTap Mirror(int axis, in KlangScanRay wall, float3 source, float3 right)
        {
            float3 n = default;
            n[axis >> 1] = (axis & 1) == 0 ? 1f : -1f;
            float gap = wall.Distance - math.dot(source, n);
            if (wall.Distance <= 0f || gap <= 0f) return default;
            float3 image = source + 2f * gap * n;
            float length = math.length(image), direct = math.length(source);
            float delay = (length - direct) / 343f;
            if (delay < .001f || delay > .12f) return default;
            return new KlangReflectionTap
            {
                Distance = length, Direction = image / length, DelaySeconds = delay,
                Gain = .3f * Reflection(wall) * (1f + direct) / (1f + length),
                Pan = math.clamp(math.dot(image, right) / length, -1f, 1f)
            };
        }

        public static KlangObstruction Smooth(KlangObstruction previous, KlangObstruction next, float dt)
        {
            if (previous.Occlusion == next.Occlusion && previous.TransmissionLowPassHz == next.TransmissionLowPassHz)
                return previous;
            float alpha = 1f - math.exp(-math.max(0f, dt) / (next.Occlusion > previous.Occlusion ? .02f : .08f));
            float cutoff = math.clamp(previous.TransmissionLowPassHz, 180f, 20000f);
            float target = math.clamp(next.TransmissionLowPassHz, 180f, 20000f);
            float filterAlpha = 1f - math.exp(-math.max(0f, dt) / (target < cutoff ? .02f : .08f));
            return new KlangObstruction
            {
                Occlusion = math.lerp(previous.Occlusion, next.Occlusion, alpha),
                TransmissionLowPassHz = math.clamp(math.exp(math.lerp(math.log(cutoff), math.log(target), filterAlpha)), 180f, 20000f)
            };
        }
    }
}
