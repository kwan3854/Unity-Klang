#nullable enable
using Unity.Profiling;
using UnityEngine;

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
            return (_engine ?? KlangComponentServices.Current)?.SetListener(Pose) ?? KlangError.EngineNotRunning;
        }
    }
}
