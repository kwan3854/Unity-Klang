#nullable enable
using Unity.Profiling;
using UnityEngine;
using Klang.Acoustics;

namespace Klang.Components
{
    [DefaultExecutionOrder(100), DisallowMultipleComponent]
    public sealed class KlangListener : MonoBehaviour
    {
        private static readonly ProfilerMarker Marker = new("Klang.Listener");
        public Transform? head;
        public static KlangListener? Active { get; private set; }
        public Transform Head => head ? head! : transform;
        public KlangListenerPose Pose { get; private set; }
        private IKlangEngine? _engine;
        private KlangMotion _motion;
        private bool _warned;
        private int _sentRoom;
        private IKlangEngine? _lastEngine;
        private ulong _lastHandle;

        [RuntimeInitializeOnLoadMethod(RuntimeInitializeLoadType.SubsystemRegistration)]
        private static void ResetActive() => Active = null;
        public void Construct(IKlangEngine engine) => _engine = engine;

        private void OnEnable()
        {
            _motion = default;
            if (!Active) Active = this;
            else if (!_warned)
            {
                Debug.LogWarning("Klang supports one listener. This listener will wait for the active listener to disable.", this);
                _warned = true;
            }
        }

        private void OnDisable()
        {
            if (Active == this) Active = null;
        }

        private void LateUpdate()
        {
            if (!Active) Active = this;
            if (Active == this) Sync(Time.unscaledDeltaTime);
        }

        public KlangResult Sync(float deltaTime)
        {
            using var scope = Marker.Auto();
            var target = Head;
            var position = target.position;
            if (!KlangComponentServices.Finite(position)) return KlangError.NotFinite;
            Pose = new KlangListenerPose
            {
                Position = position, Forward = target.forward, Up = target.up,
                Velocity = _motion.Sample(position, deltaTime)
            };
            var engine = _engine ?? KlangComponentServices.Current;
            if (engine == null) return KlangError.EngineNotRunning;
            var result = engine.SetListener(Pose);
            if (result.IsOk && (KlangRoomTracker.Active || _sentRoom != 0) && engine is IKlangPortals portals)
            {
                int id = KlangRoomTracker.At(gameObject, position);
                ulong native = engine is KlangEngine concrete ? concrete.NativeHandle : 0;
                if ((id != _sentRoom || !ReferenceEquals(_lastEngine, engine) || native != _lastHandle)
                    && portals.SetListenerRoom(id).IsOk)
                {
                    _sentRoom = id;
                    _lastEngine = engine;
                    _lastHandle = native;
                }
            }
            return result;
        }
    }
}
