#nullable enable
using System;
using Klang.Authoring;
using Klang.Components;
using Unity.Collections;
using Unity.Jobs;
using Unity.Mathematics;
using UnityEngine;

namespace Klang.Acoustics
{
    /// <summary>One independently owned half of the pipeline. No cache writes while a job reads this half.</summary>
    internal sealed class KlangScanBatch : IDisposable
    {
        private NativeArray<float3> _positions;
        private NativeArray<ulong> _bodies;
        private NativeArray<int> _missing;
        private NativeArray<RaycastCommand> _commands;
        private NativeArray<RaycastHit> _hits;
        private NativeHashMap<ulong, AcousticSurfaceData> _materials;
        private readonly AcousticSurfaceData[] _layers = new AcousticSurfaceData[32];
        private int _revision = -1;
        private KlangBankSO? _bank;
        internal NativeArray<KlangScanRay> Rays;
        internal NativeArray<KlangReflectionTap> Taps;
        internal NativeArray<KlangAcousticProbeSnapshot> Room;
        internal NativeArray<KlangObstruction> Paths;
        internal readonly KlangSpatialSource?[] Sources;
        internal readonly KlangHandle[] Handles;
        private readonly float[] _scores;
        internal bool Pending;
        internal JobHandle Job;
        internal uint Sequence;
        internal int Count;

        internal KlangScanBatch(int capacity)
        {
            int rays = KlangScanLayout.RayCount(capacity);
            Sources = new KlangSpatialSource[capacity];
            Handles = new KlangHandle[capacity];
            _scores = new float[capacity];
            _positions = new(capacity, Allocator.Persistent);
            _bodies = new(capacity, Allocator.Persistent);
            _commands = new(rays, Allocator.Persistent);
            _hits = new(rays * 4, Allocator.Persistent);
            _missing = new(4, Allocator.Persistent);
            _materials = new(2048, Allocator.Persistent);
            Rays = new(rays, Allocator.Persistent);
            Taps = new(6 * (1 + capacity), Allocator.Persistent);
            Room = new(1, Allocator.Persistent);
            Paths = new(capacity, Allocator.Persistent);
        }

        private void LoadMaterials(KlangBankSO? bank)
        {
            _bank = bank;
            _revision = KlangSurface.Revision;
            _materials.Clear();
            for (int i = 0; i < 32; i++) _layers[i] = AcousticSurfaceData.Default(KlangMaterialKind.StoneConcrete);
            if (!bank) return;
            var assets = bank!.acousticMaterials;
            for (int i = assets.Count - 1; i >= 0; i--)
            {
                var asset = assets[i];
                if (!asset) continue;
                var data = AcousticSurfaceData.From(asset);
                for (int j = 0; j < asset.physicsMaterials.Count; j++)
                {
                    var material = asset.physicsMaterials[j];
                    if (material && _materials.Count < _materials.Capacity) _materials[KlangObjectId.Of(material)] = data;
                }
                for (int j = 0; j < 32; j++)
                    if ((asset.layers.value & (1 << j)) != 0) _layers[j] = data;
            }
        }

        internal void ResolveMisses()
        {
            for (int i = 0; i < 4 && _materials.Count < _materials.Capacity; i++)
            {
                int index = _missing[i];
                if (index < 0) break;
                var collider = _hits[index].collider;
                if (!collider) continue;
                var asset = KlangSurface.Override(collider, out _);
                var physical = collider.sharedMaterial;
                AcousticSurfaceData data;
                if (asset) data = AcousticSurfaceData.From(asset!);
                else if (!physical || !_materials.TryGetValue(KlangObjectId.Of(physical), out data))
                    data = _layers[collider.gameObject.layer];
                var body = collider.attachedRigidbody;
                data.BodyId = body ? KlangObjectId.Of(body) : 0UL;
                _materials.TryAdd(KlangObjectId.Of(collider), data);
            }
        }

        // Within each priority class older values eventually outrank nearer or faster sources.
        private void Select(Vector3 listener, IKlangEngine? engine, int budget)
        {
            Count = 0;
            for (int i = 0; i < KlangSpatialSource.Count && budget > 0; i++)
            {
                var source = KlangSpatialSource.SourceAt(i);
                if (!ReferenceEquals(source.Owner, engine) || !source.autoOcclusion || !source.IsSpatial) continue;
                float distance = (source.Position - listener).sqrMagnitude;
                uint age = source.LastScan > Sequence ? Sequence : Sequence - source.LastScan;
                float score = (source.IsChat ? 100000f : 0f) + math.min(9999u, age)
                    + (source.Velocity.sqrMagnitude > .01f ? 2f : 0f)
                    + 4f * math.saturate(source.Gain / math.sqrt(1f + distance));
                int slot = Count;
                while (slot > 0 && _scores[slot - 1] < score) slot--;
                if (slot >= budget) continue;
                if (Count < budget) Count++;
                for (int k = Count - 1; k > slot; k--)
                {
                    Sources[k] = Sources[k - 1];
                    _scores[k] = _scores[k - 1];
                }
                Sources[slot] = source;
                _scores[slot] = score;
            }
            for (int i = 0; i < Count; i++)
            {
                var source = Sources[i]!;
                Handles[i] = source.Handle;
                _positions[i] = source.Position;
                _bodies[i] = source.BodyId;
                source.LastScan = Sequence;
            }
        }

        internal void Schedule(KlangAcousticScanner scanner, IKlangEngine? engine, Vector3 listener, Vector3 right,
            ulong listenerId, uint sequence, int budget)
        {
            Sequence = sequence;
            if (_revision != KlangSurface.Revision || !ReferenceEquals(_bank, scanner.bank)) LoadMaterials(scanner.bank);
            Select(listener, engine, budget);
            int length = KlangScanLayout.RayCount(Count);
            var commands = _commands.GetSubArray(0, length);
            var build = new KlangBuildScanJob
            {
                Commands = commands, Listener = listener, Emitters = _positions, MaxDistance = scanner.maxDistance,
                Query = new QueryParameters(scanner.layers, false, QueryTriggerInteraction.Ignore, false)
            }.Schedule(length, 64);
            var cast = RaycastCommand.ScheduleBatch(commands, _hits, 16, 4, build);
            Job = new KlangReduceScanJob
            {
                Commands = commands, Hits = _hits, Listener = listener, Right = right, Positions = _positions,
                Bodies = _bodies, ListenerId = listenerId, Count = Count, Sequence = sequence, Materials = _materials,
                Missing = _missing, Rays = Rays, Taps = Taps, Room = Room, Paths = Paths
            }.Schedule(cast);
            Pending = true;
            JobHandle.ScheduleBatchedJobs();
        }

        public void Dispose()
        {
            if (Pending) Job.Complete();
            _commands.Dispose();
            _hits.Dispose();
            _positions.Dispose();
            _bodies.Dispose();
            _materials.Dispose();
            _missing.Dispose();
            Room.Dispose();
            Paths.Dispose();
            Rays.Dispose();
            Taps.Dispose();
        }
    }
}
