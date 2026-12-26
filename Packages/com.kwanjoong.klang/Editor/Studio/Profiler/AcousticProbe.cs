#nullable enable
using System;
using System.Collections.Generic;
using Klang.Acoustics;
using Klang.Authoring;
using UnityEngine;

namespace Klang.Editor.Studio
{
    internal enum PathState { Clear, Partial, Blocked }

    internal struct AcousticAxis { public bool Hit; public Vector3 Direction, Point, Normal; public float Distance; public KlangMaterialKind Material; }

    internal sealed class AcousticPath
    {
        public string Label = "";
        public Vector3 Emitter;
        public readonly Vector3[] Ends = new Vector3[KlangScanLayout.RaysPerEmitter], Hits = new Vector3[KlangScanLayout.RaysPerEmitter];
        public readonly bool[] Blocked = new bool[KlangScanLayout.RaysPerEmitter];
        public PathState State;
        public float Distance, Occlusion, LowPassHz;
        /// <summary>Level that still arrives through the obstacles.</summary>
        public float TransmittedDb => PreviewMath.ToDb(1f - Occlusion);
    }

    /// <summary>
    /// Studio's own acoustic scan, for the overlay: the ray layout of <see cref="KlangScanLayout"/> with the room and
    /// occlusion formulas of SPEC_02. It works in Edit Mode, where no scanner runs, and never changes the engine's state.
    /// </summary>
    internal sealed class AcousticProbe
    {
        public const int MaxEmitters = 11;
        private static readonly float[] Weights = { 0.5f, 0.125f, 0.125f, 0.125f, 0.125f };
        private readonly RaycastHit[] _hits = new RaycastHit[32];
        private readonly Dictionary<PhysicsMaterial, KlangAcousticMaterialSO> _byPhysicsMaterial = new Dictionary<PhysicsMaterial, KlangAcousticMaterialSO>();
        private readonly KlangAcousticMaterialSO?[] _byLayer = new KlangAcousticMaterialSO?[32];

        public readonly AcousticAxis[] Axes = new AcousticAxis[KlangScanLayout.AxisRays];
        public readonly List<AcousticPath> Paths = new List<AcousticPath>();
        public Vector3 Listener { get; private set; }
        /// <summary>All six axes hit something. Otherwise SPEC_02 treats the place as open.</summary>
        public bool IsClosed { get; private set; }
        public float Volume { get; private set; }
        public float Surface { get; private set; }
        public float Rt60 { get; private set; }

        public void SetMaterials(IEnumerable<KlangAcousticMaterialSO> assets)
        {
            _byPhysicsMaterial.Clear();
            Array.Clear(_byLayer, 0, _byLayer.Length);
            foreach (KlangAcousticMaterialSO asset in assets)
            {
                foreach (PhysicsMaterial material in asset.physicsMaterials) if (material != null) _byPhysicsMaterial[material] = asset;
                for (int layer = 0; layer < 32; layer++) if ((asset.layers.value & (1 << layer)) != 0) _byLayer[layer] ??= asset;
            }
        }

        public void Scan(Vector3 listener, Transform? listenerObject, IReadOnlyList<(string Label, Vector3 Position, Transform? Object)> emitters, int layers = Physics.DefaultRaycastLayers)
        {
            Physics.SyncTransforms();
            Listener = listener;
            ScanRoom(listenerObject, layers);
            Paths.Clear();
            for (int e = 0; e < emitters.Count && e < MaxEmitters; e++) Paths.Add(ScanPath(emitters[e], listenerObject, layers));
        }

        private void ScanRoom(Transform? listenerObject, int layers)
        {
            float x = 0f, y = 0f, z = 0f;
            IsClosed = true;
            for (int i = 0; i < Axes.Length; i++)
            {
                Vector3 direction = default;
                direction[i >> 1] = (i & 1) == 0 ? 1f : -1f;
                var axis = new AcousticAxis { Direction = direction };
                int count = Cast(Listener, direction, KlangScanLayout.AxisDistance, layers);
                for (int h = 0; h < count; h++)
                {
                    if (Owns(listenerObject, _hits[h])) continue;
                    axis.Hit = true; axis.Point = _hits[h].point; axis.Normal = _hits[h].normal; axis.Distance = Mathf.Max(0.05f, _hits[h].distance);
                    axis.Material = MaterialOf(_hits[h].collider, out _);
                    break;
                }
                Axes[i] = axis;
                IsClosed &= axis.Hit;
                if (i < 2) x += axis.Distance; else if (i < 4) y += axis.Distance; else z += axis.Distance;
            }
            Volume = 0f; Surface = 0f; Rt60 = 0.2f;
            if (!IsClosed) return;
            Volume = x * y * z;
            Surface = 2f * (x * y + x * z + y * z);
            float absorbed = 0f;
            for (int i = 0; i < Axes.Length; i++) absorbed += (i < 2 ? y * z : i < 4 ? x * z : x * y) * PreviewMaterial.Of(Axes[i].Material).Absorption1k;
            Rt60 = ReverbTime(Volume, Surface, absorbed / Surface);
        }

        /// <summary>Sabine below a mean absorption of 0.2, Eyring above (SPEC_02).</summary>
        public static float ReverbTime(float volume, float surface, float meanAbsorption)
        {
            float m = Mathf.Clamp(meanAbsorption, 0.001f, 0.999f), loss = m < 0.2f ? m : -Mathf.Log(1f - m);
            return Mathf.Clamp(0.161f * volume / (surface * loss), 0.2f, 12f);
        }

        private AcousticPath ScanPath((string Label, Vector3 Position, Transform? Object) emitter, Transform? listenerObject, int layers)
        {
            Vector3 path = emitter.Position - Listener;
            float distance = path.magnitude;
            var result = new AcousticPath { Label = emitter.Label, Emitter = emitter.Position, Distance = distance, LowPassHz = 20000f };
            Vector3 forward = distance > 1e-3f ? path / distance : Vector3.forward;
            Vector3 side = Vector3.Cross(forward, Mathf.Abs(forward.y) > 0.99f ? Vector3.right : Vector3.up).normalized, up = Vector3.Cross(side, forward);
            float power1k = 0f, power4k = 0f;
            int blocked = 0;
            for (int ray = 0; ray < KlangScanLayout.RaysPerEmitter; ray++)
            {
                Vector3 offset = ray == 0 ? Vector3.zero : (ray <= 2 ? side : up) * ((ray & 1) == 0 ? -KlangScanLayout.ShoulderOffset : KlangScanLayout.ShoulderOffset);
                Vector3 to = path + offset;
                result.Ends[ray] = Listener + to;
                float loss1k = 0f, loss4k = 0f;
                int count = distance > 1e-3f ? Cast(Listener, to.normalized, to.magnitude, layers) : 0, blockers = 0;
                for (int h = 0; h < count && blockers < KlangScanLayout.MaxHitsPerRay; h++)
                {
                    // The emitter's and the listener's own colliders do not block their own sound.
                    if (Owns(listenerObject, _hits[h]) || Owns(emitter.Object, _hits[h]) || Contains(_hits[h].collider, emitter.Position)) continue;
                    if (blockers++ == 0) { result.Blocked[ray] = true; result.Hits[ray] = _hits[h].point; }
                    PreviewMaterial material = PreviewMaterial.Of(MaterialOf(_hits[h].collider, out KlangAcousticMaterialSO? asset));
                    loss1k += asset != null && asset.overrideAcoustics ? asset.transmissionLoss1k : material.TransmissionLoss1k;
                    loss4k += asset != null && asset.overrideAcoustics ? asset.transmissionLoss4k : material.TransmissionLoss4k;
                }
                if (result.Blocked[ray]) blocked++;
                power1k += Weights[ray] * Mathf.Pow(10f, -Mathf.Min(80f, loss1k) / 10f);
                power4k += Weights[ray] * Mathf.Pow(10f, -Mathf.Min(80f, loss4k) / 10f);
            }
            result.State = blocked == 0 ? PathState.Clear : blocked == KlangScanLayout.RaysPerEmitter ? PathState.Blocked : PathState.Partial;
            result.Occlusion = blocked == 0 ? 0f : Mathf.Clamp01(1f - Mathf.Sqrt(power1k));
            result.LowPassHz = LowPass(Mathf.Sqrt(power4k / Mathf.Max(1e-12f, power1k)));
            return result;
        }

        /// <summary>The cutoff of a one-pole low-pass that has this gain at 4 kHz.</summary>
        public static float LowPass(float ratio) => ratio >= 0.9999f ? 20000f : Mathf.Clamp(4000f * ratio / Mathf.Sqrt(1f - ratio * ratio), 180f, 20000f);

        private int Cast(Vector3 from, Vector3 direction, float length, int layers)
        {
            int count = Physics.RaycastNonAlloc(from, direction, _hits, length, layers, QueryTriggerInteraction.Ignore);
            Array.Sort(_hits, 0, count, ByDistance.Instance);
            return count;
        }

        /// <summary>A voice has a position but no object: a collider around that position is the thing that sounds.</summary>
        private static bool Contains(Collider collider, Vector3 point) => !(collider is MeshCollider { convex: false } || collider is TerrainCollider) && (collider.ClosestPoint(point) - point).sqrMagnitude < 1e-6f;

        private static bool Owns(Transform? owner, in RaycastHit hit) => owner != null && hit.transform.IsChildOf(owner);

        /// <summary>PhysicsMaterial, then layer, then stone. A component override has priority in the game, once that component exists.</summary>
        private KlangMaterialKind MaterialOf(Collider collider, out KlangAcousticMaterialSO? asset)
        {
            asset = null;
            PhysicsMaterial? physics = collider.sharedMaterial;
            if (physics != null && _byPhysicsMaterial.TryGetValue(physics, out KlangAcousticMaterialSO? found)) asset = found;
            asset ??= _byLayer[collider.gameObject.layer];
            return asset != null ? asset.material : KlangMaterialKind.StoneConcrete;
        }

        private sealed class ByDistance : IComparer<RaycastHit>
        {
            public static readonly ByDistance Instance = new ByDistance();
            public int Compare(RaycastHit a, RaycastHit b) => a.distance.CompareTo(b.distance);
        }
    }
}
