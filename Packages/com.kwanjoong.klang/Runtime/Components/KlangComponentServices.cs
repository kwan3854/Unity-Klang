#nullable enable
using System;
using UnityEngine;

namespace Klang.Components
{
    /// <summary>Shared fallback for scenes without explicit Construct injection.</summary>
    public static class KlangComponentServices
    {
        // The optional host may be absent in a contracts-only package. Bind its getter once at load.
        private static readonly Func<IKlangEngine>? Host = BindHost();
        public static IKlangEngine? DefaultEngine { get; set; }
        internal static IKlangEngine? Current => DefaultEngine ?? Host?.Invoke();

        [RuntimeInitializeOnLoadMethod(RuntimeInitializeLoadType.SubsystemRegistration)]
        private static void Reset() => DefaultEngine = null;

        private static Func<IKlangEngine>? BindHost()
        {
            var assembly = typeof(IKlangEngine).Assembly;
            var host = assembly.GetType("Klang.KlangRuntimeHost") ?? assembly.GetType("Klang.Engine.KlangRuntimeHost");
            var getter = host?.GetProperty("Engine")?.GetMethod;
            return getter != null && getter.IsStatic
                ? Delegate.CreateDelegate(typeof(Func<IKlangEngine>), getter, false) as Func<IKlangEngine> : null;
        }

        internal static bool Finite(Vector3 v) => float.IsFinite(v.x) && float.IsFinite(v.y) && float.IsFinite(v.z);

        internal static int BodyId(Transform target)
        {
            var body = target.GetComponentInParent<Rigidbody>();
            if (body) return body.GetInstanceID();
            var collider = target.GetComponentInParent<Collider>();
            return collider ? collider.GetInstanceID() : 0;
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
