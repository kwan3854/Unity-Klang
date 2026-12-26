#nullable enable
using UnityEngine;

namespace Klang.Components
{
    /// <summary>Shared fallback for scenes without explicit Construct injection.</summary>
    public static class KlangComponentServices
    {
        public static IKlangEngine? DefaultEngine { get; set; }
        internal static IKlangEngine? Current => DefaultEngine ?? KlangRuntimeHost.Engine;

        [RuntimeInitializeOnLoadMethod(RuntimeInitializeLoadType.SubsystemRegistration)]
        private static void Reset() => DefaultEngine = null;

        internal static bool Finite(Vector3 v) => float.IsFinite(v.x) && float.IsFinite(v.y) && float.IsFinite(v.z);

        internal static ulong BodyId(Transform target)
        {
            var body = target.GetComponentInParent<Rigidbody>();
            if (body) return KlangObjectId.Of(body);
            var collider = target.GetComponentInParent<Collider>();
            return collider ? KlangObjectId.Of(collider) : 0UL;
        }
    }

    internal struct KlangMotion
    {
        private bool _ready;
        private Vector3 _last;
        public Vector3 Velocity { get; private set; }

        public Vector3 Sample(Vector3 position, float dt)
        {
            Vector3 delta = position - _last;
            _last = position;
            Velocity = _ready && dt > 0f && delta.sqrMagnitude < 25f
                ? Vector3.Lerp(Velocity, delta / dt, 1f - Mathf.Exp(-dt / .03f))
                : Vector3.zero;
            _ready = true;
            return Velocity;
        }
    }
}
