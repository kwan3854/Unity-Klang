#nullable enable
using System;
using Klang.Authoring;
using Klang.Components;
using Unity.Profiling;
using UnityEngine;

namespace Klang.Acoustics
{
    [DisallowMultipleComponent, DefaultExecutionOrder(200)]
    public sealed class KlangAcousticScanner : MonoBehaviour
    {
        public const int MaxSources = 64;
        private static readonly ProfilerMarker Marker = new("Klang.Scanner");
        public KlangBankSO? bank;
        public Transform? listenerOverride;
        public LayerMask layers = Physics.DefaultRaycastLayers;
        [Range(6, 326)] public int raysPerFrame = 61;
        [Range(.05f, 40f)] public float maxDistance = KlangScanLayout.AxisDistance;
        [Min(0f), Tooltip("Scans per second. Zero scans every simulation frame.")] public float updateRate;

        private readonly KlangScanBatch?[] _batches = new KlangScanBatch?[2];
        private readonly KlangScanRay[] _rays = new KlangScanRay[KlangScanLayout.RayCount(MaxSources)];
        private readonly KlangReflectionTap[] _taps = new KlangReflectionTap[6 * (MaxSources + 1)];
        private readonly KlangHandle[] _handles = new KlangHandle[MaxSources];
        private readonly KlangObstruction[] _paths = new KlangObstruction[MaxSources];
        private IKlangEngine? _engine;
        private Transform? _lastHead;
        private ulong _headBodyId;
        private int _next;
        private uint _sequence;
        private double _due, _published;
        private KlangRoomZone.Settings _settings;
        public KlangAcousticProbeSnapshot Snapshot { get; private set; }
        public float DampingHz => _settings.DampingHz;
        public int RayCount { get; private set; }
        public int EmitterCount { get; private set; }
        public int SkippedScans { get; private set; }
        public int RejectedUpdates { get; private set; }
        /// <summary>True when at least one asynchronous batch is ready for the next Tick.</summary>
        public bool HasCompletedScan => (_batches[0] is { Pending: true } a && a.Job.IsCompleted) ||
                                        (_batches[1] is { Pending: true } b && b.Job.IsCompleted);
        /// <summary>Views of the last completed scan. Valid until the next publication. First six rays are walls.</summary>
        public ReadOnlySpan<KlangScanRay> Rays => _rays.AsSpan(0, RayCount);
        public ReadOnlySpan<KlangHandle> Handles => _handles.AsSpan(0, EmitterCount);
        public ReadOnlySpan<KlangObstruction> Obstructions => _paths.AsSpan(0, EmitterCount);
        public ReadOnlySpan<KlangReflectionTap> ListenerTaps => _taps.AsSpan(0, RayCount == 0 ? 0 : 6);
        public ReadOnlySpan<KlangReflectionTap> EmitterTaps(int index) =>
            (uint)index < EmitterCount ? _taps.AsSpan(6 * (index + 1), 6) : default;
        public KlangScanRay GetRay(int index) => (uint)index < RayCount ? _rays[index] : default;

        public void Construct(IKlangEngine engine)
        {
            if (!ReferenceEquals(_engine, engine)) Shutdown();
            _engine = engine;
            if (isActiveAndEnabled) Initialize();
        }

        private void OnEnable() => Initialize();
        private void OnDisable() => Shutdown();
        private void OnDestroy() => Shutdown();

        public void Initialize()
        {
            for (int i = 0; i < 2; i++) _batches[i] ??= new KlangScanBatch(MaxSources);
        }

        public void Shutdown()
        {
            for (int i = 0; i < 2; i++)
            {
                _batches[i]?.Dispose();
                _batches[i] = null;
            }
            Snapshot = default;
            _lastHead = null;
            _sequence = 0;
            _due = _published = 0;
            RayCount = EmitterCount = 0;
        }

        private void LateUpdate()
        {
            var listener = KlangListener.Active;
            var head = listenerOverride ? listenerOverride! : listener ? listener!.Head : transform;
            if (!ReferenceEquals(_lastHead, head))
            {
                _lastHead = head;
                _headBodyId = KlangComponentServices.BodyId(head);
            }
            Tick(head.position, head.right, Time.unscaledTimeAsDouble, _headBodyId);
        }

        /// <summary>Nonblocking scan pump. When both batches are busy the previous snapshot remains valid.</summary>
        public bool Tick(Vector3 position, Vector3 right, double time, ulong listenerId = 0UL)
        {
            using var scope = Marker.Auto();
            if (_batches[0] == null || !double.IsFinite(time)) return false;
            var engine = _engine ?? KlangComponentServices.Current;
            Consume(engine, time, false);
            if (time < _due || !KlangComponentServices.Finite(position) || !KlangComponentServices.Finite(right)) return false;
            if (_batches[_next]!.Pending) _next ^= 1;
            var batch = _batches[_next]!;
            if (batch.Pending)
            {
                SkippedScans++;
                return false;
            }
            int budget = Mathf.Clamp((raysPerFrame - 6) / 5, 0, MaxSources);
            batch.Schedule(this, engine, position, right.sqrMagnitude > .001f ? right.normalized : Vector3.right,
                listenerId, ++_sequence, budget);
            _next ^= 1;
            _due = updateRate > 0f ? time + 1.0 / updateRate : time;
            return true;
        }

        /// <summary>Explicit synchronization for offline tools and tests. Gameplay only consumes completed jobs.</summary>
        public bool CompleteOffline(double time) =>
            _batches[0] != null && Consume(_engine ?? KlangComponentServices.Current, time, true);

        private bool Consume(IKlangEngine? engine, double time, bool wait)
        {
            KlangScanBatch? newest = null;
            for (int i = 0; i < 2; i++)
            {
                var batch = _batches[i]!;
                if (!batch.Pending || (!wait && !batch.Job.IsCompleted)) continue;
                batch.Job.Complete();
                batch.Pending = false;
                uint previous = newest?.Sequence ?? Snapshot.Sequence;
                if (unchecked((int)(batch.Sequence - previous)) > 0) newest = batch;
            }
            if (newest == null) return false;
            newest.ResolveMisses();
            var room = newest.Room[0];
            var target = KlangRoomZone.Settings.Evaluate(room);
            if (RayCount == 0) _settings = target;
            else _settings.Blend(target, 1f - Mathf.Exp(-10f * (float)(time - _published)));
            _settings.Apply(ref room);
            Snapshot = room;
            _published = time;
            EmitterCount = newest.Count;
            RayCount = KlangScanLayout.RayCount(EmitterCount);
            newest.Rays.AsReadOnlySpan().Slice(0, RayCount).CopyTo(_rays);
            newest.Taps.AsReadOnlySpan().Slice(0, 6 * (1 + EmitterCount)).CopyTo(_taps);
            newest.Paths.AsReadOnlySpan().Slice(0, EmitterCount).CopyTo(_paths);
            if (engine != null && engine.SetRoom(room).IsError) RejectedUpdates++;
            var reflectionSink = engine as IKlangAcousticPaths;
            for (int i = 0; i < EmitterCount; i++)
            {
                var source = newest.Sources[i]!;
                var handle = _handles[i] = newest.Handles[i];
                if (!source || !source.autoOcclusion || source.Handle != handle || !ReferenceEquals(source.Owner, engine)) continue;
                if (source.ApplyPath(_paths[i], time).IsError) RejectedUpdates++;
                if (reflectionSink != null && reflectionSink.SetReflections(handle, room.Sequence,
                    Rays.Slice(0, 6), EmitterTaps(i), DampingHz).IsError) RejectedUpdates++;
            }
            return true;
        }
    }
}
