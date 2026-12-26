#nullable enable
using Unity.Burst;
using Unity.Collections;
using Unity.Jobs;
using Unity.Mathematics;
using UnityEngine;

namespace Klang.Acoustics
{
    /// <summary>Ray layout of one scan. The reducer reads hits with the same indices.</summary>
    public static class KlangScanLayout
    {
        public const int AxisRays = 6, RaysPerEmitter = 5, MaxHitsPerRay = 4;
        public const float AxisDistance = 40f, ShoulderOffset = 0.12f;
        public static int RayCount(int emitters) => AxisRays + emitters * RaysPerEmitter;
    }

    /// <summary>Writes all commands of one scan. Schedule it, then RaycastCommand.ScheduleBatch with MaxHitsPerRay hits.</summary>
    [BurstCompile(CompileSynchronously = true)]
    public struct KlangBuildScanJob : IJobParallelFor
    {
        [ReadOnly] public NativeArray<float3> Emitters;
        public float3 Listener;
        public float MaxDistance;
        public QueryParameters Query;
        [WriteOnly] public NativeArray<RaycastCommand> Commands;

        public void Execute(int i)
        {
            if (i < KlangScanLayout.AxisRays)
            {
                float3 axis = default;
                axis[i >> 1] = (i & 1) == 0 ? 1f : -1f;
                Commands[i] = new RaycastCommand(Listener, axis, Query,
                    MaxDistance > 0f ? math.min(MaxDistance, KlangScanLayout.AxisDistance) : KlangScanLayout.AxisDistance);
                return;
            }

            int ray = (i - KlangScanLayout.AxisRays) % KlangScanLayout.RaysPerEmitter;
            float3 path = Emitters[(i - KlangScanLayout.AxisRays) / KlangScanLayout.RaysPerEmitter] - Listener;
            float distance = math.length(path);
            // An emitter on the listener is clear: a zero-length ray hits nothing.
            float3 forward = distance > 1e-3f ? path / distance : new float3(0f, 0f, 1f);
            float3 side = math.normalize(math.cross(forward, math.abs(forward.y) > 0.99f ? new float3(1f, 0f, 0f) : new float3(0f, 1f, 0f)));
            float3 up = math.cross(side, forward);
            float3 offset = ray == 0 ? default : (ray <= 2 ? side : up) * ((ray & 1) == 0 ? -KlangScanLayout.ShoulderOffset : KlangScanLayout.ShoulderOffset);
            float3 toPoint = path + offset;
            float length = distance > 1e-3f ? math.length(toPoint) : 0f;
            Commands[i] = new RaycastCommand(Listener, math.normalizesafe(toPoint, forward), Query, length);
        }
    }
}
