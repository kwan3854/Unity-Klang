#nullable enable
using Klang.Acoustics;
using Klang.Authoring;
using Unity.Profiling;
using UnityEngine;

namespace Klang.Components
{
    [DisallowMultipleComponent]
    public sealed class KlangPhysicsImpact : MonoBehaviour
    {
        private static readonly ProfilerMarker Marker = new("Klang.Contact");
        public KlangBankSO? bank;
        public KlangAcousticMaterialSO? material, wearableOverride;
        [Range(0f, 1f)] public float wetness;
        [Min(0f)] public float minSpeed = .15f, minImpulse;
        [Min(1)] public int maxImpactsPerFrame = 8;
        [Min(.01f)] public float fallbackMass = 1f;
        [Range(0f, 1f)] public float rollingContribution = .25f;
        [Tooltip("When the foot is driven by IK, suppress its duplicate collision Foley.")]
        public bool drivenByFootstep;
        private IKlangEngine? _engine;
        private IKlangFoley? _foley;
        private Rigidbody? _body;
        private int _frame = -1, _impacts;
        private readonly Scrape[] _contacts = new Scrape[16];

        private struct Scrape
        {
            internal ulong Own, Other;
            internal KlangHandle Handle;
            internal IKlangEngine? Owner;
            internal float Quiet, Speed, Force;
            internal double LastStay;
        }

        private IKlangEngine? Engine => _engine ?? KlangComponentServices.Current;
        private void OnEnable() => _body = GetComponentInParent<Rigidbody>();

        public void Construct(IKlangEngine engine, IKlangFoley? foley = null)
        {
            StopAll();
            _engine = engine;
            _foley = foley ?? engine as IKlangFoley;
        }

        private bool Owns(Collider other)
        {
            if (!isActiveAndEnabled || drivenByFootstep) return false;
            if (!other.TryGetComponent(out KlangPhysicsImpact peer) && other.attachedRigidbody)
                other.attachedRigidbody.TryGetComponent(out peer);
            return !peer || !peer.isActiveAndEnabled || (!peer.drivenByFootstep && KlangObjectId.Of(this) < KlangObjectId.Of(peer));
        }

        // The lower ID decides who dispatches. A static support or a worn helmet remains the
        // target even when its component wins that arbitration.
        private bool IsTarget(Collider own, Collider other)
        {
            if (wearableOverride) return true;
            if (own.TryGetComponent(out KlangSurface tag) && tag.isActiveAndEnabled && tag.wearableOverride) return true;
            var body = other.attachedRigidbody;
            return (!_body || _body!.isKinematic) && body && !body.isKinematic;
        }

        private KlangImpact Contact(Collider? own, Collider other, Vector3 point, float speed, float mass)
        {
            var target = KlangSurface.Resolve(other, bank);
            if (own && IsTarget(own!, other))
            {
                var support = KlangSurface.Resolve(own!, bank);
                support.ApplyWetness(wetness);
                return new KlangImpact(target.Material, support.Material, point, speed, mass, support.Modifier, support.Wetness);
            }
            var striker = wearableOverride ? wearableOverride : material;
            var kind = striker ? striker!.material : own ? KlangSurface.Resolve(own!, bank).Material : KlangMaterialKind.StoneConcrete;
            target.ApplyWetness(wetness);
            return new KlangImpact(kind, target.Material, point, speed, mass, target.Modifier, target.Wetness);
        }

        /// <summary>Dispatch one composite transient, modal body and surface overlay through the ordered matrix.</summary>
        public KlangResult<KlangHandle> Strike(Collider other, Vector3 point, float normalSpeed, float effectiveMass,
            Collider? own = null)
        {
            using var scope = Marker.Auto();
            if (!other || effectiveMass <= 0f || normalSpeed < 0f) return KlangError.InvalidArgument;
            if (!KlangComponentServices.Finite(point) || !float.IsFinite(normalSpeed) || !float.IsFinite(effectiveMass))
                return KlangError.NotFinite;
            if (_frame != Time.frameCount) { _frame = Time.frameCount; _impacts = 0; }
            if (_impacts >= maxImpactsPerFrame || normalSpeed < minSpeed) return KlangError.CooldownActive;
            var service = _foley ?? Engine as IKlangFoley;
            if (service == null) return KlangError.EngineNotRunning;
            _impacts++;
            return service.Strike(Contact(own, other, point, normalSpeed, effectiveMass));
        }

        private void OnCollisionEnter(Collision collision)
        {
            if (!Owns(collision.collider) || collision.impulse.sqrMagnitude < minImpulse * minImpulse) return;
            bool hasMass = _body && !_body!.isKinematic;
            float mass = hasMass ? _body!.mass : fallbackMass;
            if (KlangContactMath.TryGetImpact(collision, mass, minSpeed, out var p, out float v, out float kg))
            {
                if (!hasMass && collision.rigidbody && !collision.rigidbody.isKinematic) kg = collision.rigidbody.mass;
                Strike(collision.collider, p, v, kg, collision.GetContact(0).thisCollider);
            }
        }

        private void OnCollisionStay(Collision collision)
        {
            if (collision.contactCount == 0 || !Owns(collision.collider)) return;
            KlangContactMath.GetSlide(collision, Time.fixedDeltaTime, out var p, out float speed, out float force);
            var own = collision.GetContact(0).thisCollider;
            if (_body && rollingContribution > 0f)
            {
                float rim = Vector3.Cross(_body!.angularVelocity, p - _body.worldCenterOfMass).magnitude;
                speed = Mathf.Max(speed, rollingContribution * rim);
            }
            Slide(own, collision.collider, p, speed, force, Time.fixedDeltaTime);
        }

        public KlangResult Slide(Collider own, Collider other, Vector3 point, float speed, float force, float dt)
        {
            using var scope = Marker.Auto();
            if (!own || !other || dt <= 0f || speed < 0f || force < 0f) return KlangError.InvalidArgument;
            if (!KlangComponentServices.Finite(point) || !float.IsFinite(speed) || !float.IsFinite(force) || !float.IsFinite(dt))
                return KlangError.NotFinite;
            var engine = Engine;
            var service = _foley ?? engine as IKlangFoley;
            if (service == null || engine == null) return KlangError.EngineNotRunning;
            ulong a = KlangObjectId.Of(own), b = KlangObjectId.Of(other);
            int index = Find(a, b, out int free);
            if (index < 0)
            {
                if (speed <= .05f || force <= 0f) return KlangResult.Ok;
                if (free < 0) return KlangError.CapacityExceeded;
                var hit = Contact(own, other, point, speed, _body ? _body!.mass : fallbackMass);
                var start = service.BeginScrape(hit);
                if (!start.TryGetValue(out var handle)) return start.Error;
                index = free;
                _contacts[index] = new Scrape { Own = a, Other = b, Handle = handle, Owner = engine };
            }
            ref var state = ref _contacts[index];
            state.LastStay = Time.fixedTimeAsDouble;
            state.Quiet = speed < .03f ? state.Quiet + dt : 0f;
            if (state.Quiet >= .08f) return End(ref state);
            float t = 1f - Mathf.Exp(-dt / .01f);
            state.Speed = Mathf.Lerp(state.Speed, speed, t);
            state.Force = Mathf.Lerp(state.Force, force, t);
            var result = service.UpdateScrape(state.Handle, point, state.Speed, state.Force);
            if (result.Error == KlangError.StaleHandle) state = default;
            return result;
        }

        private int Find(ulong a, ulong b, out int free)
        {
            free = -1;
            for (int i = 0; i < _contacts.Length; i++)
            {
                ref var s = ref _contacts[i];
                if (s.Owner == null) free = i;
                else if (s.Own == a && s.Other == b) return i;
            }
            return -1;
        }

        private static KlangResult End(ref Scrape state)
        {
            var result = state.Owner!.Stop(state.Handle, .02f);
            if (result.Error != KlangError.CommandQueueFull) state = default;
            return result;
        }

        public void Separate(Collider own, Collider other)
        {
            if (!own || !other) return;
            int slot = Find(KlangObjectId.Of(own), KlangObjectId.Of(other), out _);
            if (slot >= 0) End(ref _contacts[slot]);
        }

        private void OnCollisionExit(Collision collision)
        {
#if UNITY_6000_3_OR_NEWER
            Separate(collision.thisCollider, collision.collider);
#else
            ulong other = KlangObjectId.Of(collision.collider);
            for (int i = 0; i < _contacts.Length; i++)
                if (_contacts[i].Other == other) End(ref _contacts[i]);
#endif
        }

        // Sleeping and destroyed colliders can cease sending Stay without a matching Exit.
        private void FixedUpdate()
        {
            double now = Time.fixedTimeAsDouble;
            for (int i = 0; i < _contacts.Length; i++)
                if (_contacts[i].Owner != null && now - _contacts[i].LastStay > .08 + Time.fixedDeltaTime)
                    End(ref _contacts[i]);
        }

        private void StopAll()
        {
            for (int i = 0; i < _contacts.Length; i++)
                if (_contacts[i].Owner != null) End(ref _contacts[i]);
        }

        private void OnDisable() => StopAll();
        private void OnDestroy() => StopAll();
    }
}
