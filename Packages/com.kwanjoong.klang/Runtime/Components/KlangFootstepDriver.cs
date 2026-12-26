#nullable enable
using Klang.Acoustics;
using Klang.Authoring;
using Unity.Profiling;
using UnityEngine;

namespace Klang.Components
{
    [DisallowMultipleComponent, DefaultExecutionOrder(120)]
    public sealed class KlangFootstepDriver : MonoBehaviour
    {
        private static readonly ProfilerMarker Marker = new("Klang.Footstep");
        public static readonly KlangRtpcId ShoePitch = KlangRtpcId.From("ShoePitch");
        public static readonly KlangRtpcId ThudGain = KlangRtpcId.From("ThudGain");
        public KlangBankSO? bank;
        public Transform? leftHeel, leftToe, rightHeel, rightToe;
        public KlangShoe shoe = KlangShoe.RubberSole;
        public LayerMask groundMask = Physics.DefaultRaycastLayers;
        public bool automaticStride;
        [Min(.1f)] public float strideLength = 1.4f;
        [Min(1f)] public float actorMassKg = 70f;
        [Min(0f)] public float carriedMassKg;
        [Range(0f, 1f)] public float squat;
        public KlangFootfall LastFootfall { get; private set; }
        public float StridePhase01 => _phase;

        private struct Foot
        {
            internal bool Sampled, Armed, Planted;
            internal float Heel, Toe;
            internal Vector3 HeelPoint, ToePoint;
            internal uint Id;
            internal AcousticSurfaceData Surface;
            internal Collider? Support;
            internal KlangShoe Shoe;
            internal KlangHandle Skid;
        }

        private readonly RaycastHit[] _hits = new RaycastHit[8];
        private Foot _left, _right;
        private IKlangEngine? _engine;
        private IKlangFoley? _foley;
        private IKlangEngine? Engine => _engine ?? KlangComponentServices.Current;
        private float _phase;
        private uint _nextId;
        private Vector3 _previous;
        private bool _sampled;

        public void Construct(IKlangEngine engine, IKlangFoley? foley = null)
        {
            ResetFeet();
            _engine = engine;
            _foley = foley ?? engine as IKlangFoley;
        }

        private void OnDisable() => ResetFeet();
        private void OnDestroy() => ResetFeet();
        public void ResetFeet()
        {
            Release(ref _left);
            Release(ref _right);
            _sampled = false;
            _phase = 0;
        }

        private void Release(ref Foot foot)
        {
            if (foot.Skid.IsAssigned) Engine?.Stop(foot.Skid);
            foot = default;
        }

        private float Cast(Vector3 sole, out RaycastHit best)
        {
            const float lift = .04f;
            int count = Physics.RaycastNonAlloc(sole + lift * Vector3.up, Vector3.down, _hits, .12f,
                groundMask, QueryTriggerInteraction.Ignore);
            float distance = .12f;
            best = default;
            for (int i = 0; i < count; i++)
            {
                var hit = _hits[i];
                if (hit.distance > distance || hit.collider.transform.IsChildOf(transform)) continue;
                best = hit;
                distance = hit.distance;
            }
            return distance - lift;
        }

        /// <summary>Animation or two-bone IK callback. speed01 maps to 0–6 m/s.</summary>
        public KlangResult<KlangHandle> TriggerFootfall(bool isLeft, Vector3 footPos, float speed01, float carryMassKg)
        {
            using var scope = Marker.Auto();
            if (!KlangComponentServices.Finite(footPos) || !float.IsFinite(speed01) || !float.IsFinite(carryMassKg))
                return KlangError.NotFinite;
            Cast(footPos, out var hit);
            if (!hit.collider) return KlangError.InvalidState;
            ref var foot = ref (isLeft ? ref _left : ref _right);
            bool ik = isLeft ? leftHeel && leftToe : rightHeel && rightToe;
            if (ik && foot.Planted) return KlangError.CooldownActive;
            Latch(ref foot, hit);
            var result = Emit(ref foot, isLeft, false, hit.point, Mathf.Clamp01(speed01) * 6f, carryMassKg, 1f, 0f);
            if (!ik) Release(ref foot);
            return result;
        }

        private void Latch(ref Foot foot, RaycastHit hit)
        {
            foot.Support = hit.collider;
            foot.Surface = KlangSurface.Resolve(hit.collider, bank);
            foot.Shoe = shoe;
            foot.Id = ++_nextId;
            foot.Planted = true;
            foot.Armed = false;
        }

        private KlangResult<KlangHandle> Emit(ref Foot foot, bool left, bool toe, Vector3 position,
            float speed, float carry, float fraction, float dt)
        {
            float mass = Mathf.Max(1f, actorMassKg) + Mathf.Max(0f, carry);
            var step = new KlangFootfall(foot.Shoe, foot.Surface, left, toe, position, speed, mass,
                squat, foot.Id, fraction, AudioSettings.dspTime - (1f - fraction) * dt);
            LastFootfall = step;
            var engine = Engine;
            var foley = _foley ?? engine as IKlangFoley;
            if (foley is IKlangFootstepSink sink) return sink.StrikeFoot(step);
            if (engine is IKlangFootstepSink host) return host.StrikeFoot(step);
            if (foley == null || engine == null) return KlangError.EngineNotRunning;
            var result = foley.Strike(step.Impact);
            if (result.TryGetValue(out var handle))
            {
                engine.SetRtpc(handle, ShoePitch, step.PitchRatio);
                engine.SetRtpc(handle, ThudGain, step.ThudGain);
                engine.SetRtpc(handle, KlangRtpcId.Mass, mass);
            }
            return result;
        }

        private void LateUpdate() => SampleAfterIK(Time.deltaTime);

        public void SampleAfterIK(float dt)
        {
            using var scope = Marker.Auto();
            if (!(dt > 0f) || !float.IsFinite(dt)) return;
            var root = transform;
            Vector3 delta = _sampled ? root.position - _previous : default;
            if (delta.sqrMagnitude > 25f) { ResetFeet(); delta = default; }
            _previous = root.position;
            _sampled = true;
            delta.y = 0;
            float travel = delta.magnitude;
            float speed = travel / dt;
            bool left = leftHeel && leftToe, right = rightHeel && rightToe;
            if (left) TrackFoot(ref _left, true, leftHeel!.position, leftToe!.position, speed, dt);
            else if (_left.Sampled) Release(ref _left);
            if (right) TrackFoot(ref _right, false, rightHeel!.position, rightToe!.position, speed, dt);
            else if (_right.Sampled) Release(ref _right);
            if (!automaticStride || (left && right)) return;
            float next = _phase + travel / Mathf.Max(.1f, strideLength);
            if (_phase < .5f && next >= .5f && !left)
                TriggerFootfall(true, leftHeel ? leftHeel!.position : root.position - root.right * .1f, speed / 6f, carriedMassKg);
            if (next >= 1f && !right)
                TriggerFootfall(false, rightHeel ? rightHeel!.position : root.position + root.right * .1f, speed / 6f, carriedMassKg);
            _phase = Mathf.Repeat(next, 1f);
        }

        private void TrackFoot(ref Foot foot, bool left, Vector3 heel, Vector3 toe, float speed, float dt)
        {
            if ((foot.Planted && !foot.Support) || (foot.Sampled && (heel - foot.HeelPoint).sqrMagnitude > 4f))
                Release(ref foot);
            float h = Cast(heel, out var heelHit), t = Cast(toe, out var toeHit);
            if (foot.Sampled && foot.Armed)
            {
                bool heelDown = heelHit.collider && foot.Heel > .015f && h <= .015f && h - foot.Heel <= -.05f * dt;
                bool toeDown = toeHit.collider && foot.Toe > .015f && t <= .015f && t - foot.Toe <= -.05f * dt;
                if (heelDown || (h > .015f && toeDown))
                {
                    var contact = heelDown ? heelHit : toeHit;
                    float fraction = heelDown ? (.015f - foot.Heel) / (h - foot.Heel) : (.015f - foot.Toe) / (t - foot.Toe);
                    Latch(ref foot, contact);
                    Emit(ref foot, left, false, contact.point, speed, carriedMassKg, Mathf.Clamp01(fraction), dt);
                }
            }
            else if (foot.Sampled && foot.Planted)
            {
                if (foot.Toe <= .025f && t > .025f && t - foot.Toe >= .05f * dt)
                {
                    float fraction = Mathf.Clamp01((.025f - foot.Toe) / (t - foot.Toe));
                    Emit(ref foot, left, true, toeHit.collider ? toeHit.point : toe, speed, carriedMassKg, fraction, dt);
                    Release(ref foot);
                }
                else if (h > .035f && t > .035f)
                {
                    // A heel-only gait can leave the toe above the release threshold for the entire step.
                    Release(ref foot);
                }
                else
                {
                    var velocity = (toe - foot.ToePoint) / dt;
                    var body = foot.Support!.attachedRigidbody;
                    if (body) velocity -= body.GetPointVelocity(toe);
                    Skid(ref foot, toe, Vector3.ProjectOnPlane(velocity, toeHit.collider ? toeHit.normal : Vector3.up).magnitude);
                }
            }
            if (!foot.Planted && h > .035f && t > .035f) foot.Armed = true;
            foot.Heel = h;
            foot.Toe = t;
            foot.HeelPoint = heel;
            foot.ToePoint = toe;
            foot.Sampled = true;
        }

        private void Skid(ref Foot foot, Vector3 point, float speed)
        {
            var service = _foley ?? Engine as IKlangFoley;
            if (service == null) return;
            if (foot.Skid.IsAssigned && speed < .45f)
            {
                Engine?.Stop(foot.Skid);
                foot.Skid = default;
            }
            if (!foot.Skid.IsAssigned && speed >= .8f)
            {
                var step = new KlangFootfall(foot.Shoe, foot.Surface, false, false, point, speed,
                    actorMassKg + carriedMassKg, squat, foot.Id, 1f, AudioSettings.dspTime);
                foot.Skid = service.BeginScrape(step.Impact).Value;
            }
            if (foot.Skid.IsAssigned)
            {
                var result = service.UpdateScrape(foot.Skid, point, speed, (actorMassKg + carriedMassKg) * 9.81f);
                if (result.Error == KlangError.StaleHandle) foot.Skid = default;
            }
        }
    }
}
