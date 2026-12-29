#nullable enable
using Klang.Acoustics;
using Unity.Profiling;
using UnityEngine;

namespace Klang.Components
{
    /// <summary>Fixed registry shared by chat and event sources. The first live source flushes all motion once.</summary>
    [DefaultExecutionOrder(150)]
    public abstract class KlangSpatialSource : MonoBehaviour
    {
        private static readonly ProfilerMarker Marker = new("Klang.Motion");
        private static readonly KlangSpatialSource?[] Sources = new KlangSpatialSource[512];
        private static int _count;
        internal static int Count => _count;
        internal static KlangSpatialSource SourceAt(int i) => Sources[i]!;
        private int _slot = -1;
        private Transform _transform = null!;
        private bool _sentMotion;
        private Vector3 _sentForward;
        private KlangMotion _motion;
        private IKlangEngine? _injected;
        protected IKlangEngine? Engine => _injected ?? KlangComponentServices.Current;
        internal IKlangEngine? Owner { get; private set; }
        internal ulong BodyId { get; private set; }
        internal uint LastScan;
        internal double LastUpdate;
        internal KlangObstruction Filter;
        internal virtual bool IsChat => false;
        internal virtual bool IsSpatial => true;
        internal virtual float Gain => 1f;
        public bool autoOcclusion = true;
        [Tooltip("Optional room override. Otherwise the highest priority containing zone wins.")]
        public KlangRoomZone? room;
        private int _sentRoom;
        protected int RoomAt(Vector3 p, bool inBatch = false) => room ? room!.RoomId : KlangRoomTracker.At(gameObject, p, inBatch);
        public KlangHandle Handle { get; private set; }
        public Vector3 Position { get; private set; }
        public Vector3 Velocity => _motion.Velocity;

        [RuntimeInitializeOnLoadMethod(RuntimeInitializeLoadType.SubsystemRegistration)]
        private static void ResetSources()
        {
            System.Array.Clear(Sources, 0, Sources.Length);
            _count = 0;
        }

        public void Construct(IKlangEngine engine)
        {
            if (Owner != null && !ReferenceEquals(Owner, engine)) Release();
            _injected = engine;
        }

        protected KlangResult Track(IKlangEngine engine, KlangHandle handle)
        {
            if (!handle.IsAssigned) return KlangError.StaleHandle;
            if (_count >= Sources.Length) return KlangError.CapacityExceeded;
            _slot = _count++;
            Sources[_slot] = this;
            Handle = handle;
            Owner = engine;
            _transform = transform;
            _sentMotion = false;
            BodyId = KlangComponentServices.BodyId(_transform);
            Position = _transform.position;
            _motion = default;
            _motion.Sample(Position, 0f);
            Filter = new KlangObstruction { TransmissionLowPassHz = 20000f };
            LastScan = 0;
            LastUpdate = Time.unscaledTimeAsDouble;
            _sentRoom = 0;
            SyncRoom();
            return KlangResult.Ok;
        }

        private void SyncRoom(bool inBatch = false)
        {
            if (Owner is not IKlangPortals portals) return;
            int id = RoomAt(Position, inBatch);
            if (id != _sentRoom && portals.SetRoom(Handle, id).IsOk) _sentRoom = id;
        }

        protected void Untrack()
        {
            if (_slot >= 0 && _slot < _count && ReferenceEquals(Sources[_slot], this))
            {
                var last = Sources[--_count]!;
                Sources[_slot] = last;
                last._slot = _slot;
                Sources[_count] = null;
            }
            _slot = -1;
            Handle = default;
            Owner = null;
        }

        protected abstract void Release();
        protected void OnDisable() => Release();
        protected void OnDestroy() => Release();

        protected void LateUpdate()
        {
            if (_slot == 0) SyncAll(Time.unscaledDeltaTime);
        }

        public static void SyncAll(float deltaTime)
        {
            using var scope = Marker.Auto();
            int count = _count;
            KlangRoomTracker.BeginFrame(count);
            for (int i = _count - 1; i >= 0; i--)
            {
                var source = Sources[i]!;
                var engine = source.Owner!;
                if (!source.IsChat && !engine.IsPlaying(source.Handle))
                {
                    source.Untrack();
                    continue;
                }
                Vector3 p = source._transform.position;
                if (!KlangComponentServices.Finite(p)) continue;
                float moved = (p - source.Position).sqrMagnitude;
                source.Position = p;
                if ((KlangRoomTracker.Active || source._sentRoom != 0) && (moved > 4f || KlangRoomTracker.Due(i, count))) source.SyncRoom(true);
                Vector3 axis = source._transform.forward;
                if (moved == 0f && source._sentMotion && source.Velocity.sqrMagnitude == 0f
                    && engine is KlangEngine && source._sentForward == axis) continue;
                Vector3 velocity = source._motion.Sample(p, deltaTime);
                source._sentMotion = engine is KlangEngine native
                    ? native.SetMotion(source.Handle, p, velocity, axis).IsOk
                    : engine.SetMotion(source.Handle, p, velocity).IsOk;
                if (source._sentMotion) source._sentForward = axis;
            }
        }

        internal KlangResult ApplyPath(in KlangObstruction target, double time)
        {
            float dt = (float)(time - LastUpdate);
            var next = KlangProbeMath.Smooth(Filter, target, dt);
            var result = Owner!.SetObstruction(Handle, next);
            if (result.IsOk)
            {
                Filter = next;
                LastUpdate = time;
            }
            return result;
        }
    }
}
