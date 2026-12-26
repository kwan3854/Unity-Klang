#nullable enable
using Unity.Burst;
using Unity.Collections;
using Unity.Jobs;
using Unity.Mathematics;
using UnityEngine;

namespace Klang.Acoustics
{
    /// <summary>Only integer collider IDs cross into Burst. Hits of a ray are unordered and terminate at the first null.</summary>
    [BurstCompile(CompileSynchronously = true)]
    internal struct KlangReduceScanJob : IJob
    {
        [ReadOnly] public NativeArray<RaycastCommand> Commands;
        [ReadOnly] public NativeArray<RaycastHit> Hits;
        [ReadOnly] public NativeArray<float3> Positions;
        [ReadOnly] public NativeArray<int> Bodies;
        [ReadOnly] public NativeHashMap<int, AcousticSurfaceData> Materials;
        public int ListenerId, Count;
        public float3 Listener, Right;
        public uint Sequence;
        public NativeArray<KlangScanRay> Rays;
        [WriteOnly] public NativeArray<KlangAcousticProbeSnapshot> Room;
        [WriteOnly] public NativeArray<KlangReflectionTap> Taps;
        [WriteOnly] public NativeArray<KlangObstruction> Paths;
        [WriteOnly] public NativeArray<int> Missing;

        public void Execute()
        {
            int4 unknown = default;
            int misses = 0;
            int length = KlangScanLayout.RayCount(Count);
            for (int i = 0; i < length; i++)
            {
                var command = Commands[i];
                bool axis = i < 6;
                int emitter = axis ? 0 : Bodies[(i - 6) / 5];
                var ray = new KlangScanRay
                {
                    Origin = Listener, End = command.from + command.direction * command.distance,
                    Absorption1k = 1f, Absorption4k = 1f
                };
                int4 seen = default;
                for (int j = 0; j < 4 && command.distance > 0f; j++)
                {
                    int index = i * 4 + j;
                    var hit = Hits[index];
#if UNITY_6000_3_OR_NEWER
                    int id = hit.colliderEntityId;
#else
                    int id = hit.colliderInstanceID;
#endif
                    if (id == 0) break;
                    if (id == ListenerId || id == emitter || math.any(seen == id) ||
                        math.dot(hit.normal, command.direction) > 0f) continue;
                    seen[j] = id;
                    if (!Materials.TryGetValue(id, out var surface))
                    {
                        if (misses < 4 && !math.any(unknown == id))
                        {
                            unknown[misses] = id;
                            Missing[misses++] = index;
                        }
                        surface = AcousticSurfaceData.Default(KlangMaterialKind.StoneConcrete);
                    }
                    if (surface.BodyId != 0 && (surface.BodyId == ListenerId || surface.BodyId == emitter)) continue;
                    ray.HitCount++;
                    if (!axis)
                    {
                        ray.Loss1k = math.min(80f, ray.Loss1k + surface.Loss1k);
                        ray.Loss4k = math.min(80f, ray.Loss4k + surface.Loss4k);
                    }
                    if (ray.Blocked && ray.Distance <= hit.distance) continue;
                    ray.ColliderId = id;
                    ray.HitPoint = hit.point;
                    ray.Normal = hit.normal;
                    ray.Distance = axis ? math.max(.05f, hit.distance) : hit.distance;
                    ray.Absorption1k = surface.Absorption1k;
                    ray.Absorption4k = surface.Absorption4k;
                    ray.Scattering = surface.Scattering;
                }
                Rays[i] = ray;
            }
            if (misses < 4) Missing[misses] = -1;
            Room[0] = KlangProbeMath.Estimate(Rays, Listener, Sequence);
            for (int e = 0; e <= Count; e++)
            {
                float3 offset = e == 0 ? default : Positions[e - 1] - Listener;
                if (e > 0) Paths[e - 1] = KlangProbeMath.FromRays(Rays, 6 + (e - 1) * 5);
                for (int i = 0; i < 6; i++) Taps[e * 6 + i] = KlangProbeMath.Mirror(i, Rays[i], offset, Right);
            }
        }
    }
}
