#nullable enable
using System;
using UnityEngine;

namespace Klang.Samples.FoleyPlayground
{
    /// <summary>One instance per foot. Call AfterIk once per frame with the final heel and toe probes.</summary>
    public sealed class FoleySurfaceWalkSample
    {
        public readonly struct Probe
        {
            public readonly Vector3 Point;
            public readonly float Clearance, NormalVelocity;
            public readonly KlangMaterialKind? Surface;

            // Metres and signed m/s, positive away from the ground. Pass null for a missed cast.
            public Probe(Vector3 point, float clearance, float normalVelocity, KlangMaterialKind? surface)
            {
                Point = point;
                Clearance = surface.HasValue ? clearance : 0.12f;
                NormalVelocity = normalVelocity;
                Surface = surface;
            }
        }

        private static readonly KlangId Wood = KlangId.From("Steps/Wood");
        private static readonly KlangId Stairs = KlangId.From("Steps/Stairs");
        private static readonly KlangId Grass = KlangId.From("Steps/Grass");
        private static readonly KlangId Gravel = KlangId.From("Steps/Gravel");
        private static readonly KlangId Concrete = KlangId.From("Steps/Concrete");
        private static readonly KlangId Puddle = KlangId.From("Steps/Puddle");

        private readonly IKlangEngine _engine;
        private bool _armed;
        private float _lastHeel, _lastToe;
        private KlangId _planted;

        public FoleySurfaceWalkSample(IKlangEngine engine) => _engine = engine;

        // Cancel a planted foot after a teleport or when the supporting object disappears.
        public void Reset()
        {
            _armed = false;
            _planted = KlangId.None;
        }

        public KlangResult AfterIk(in Probe heel, in Probe toe, float horizontalSpeed,
            float carriedKg, float squat, float actorKg = 70f)
        {
            if (!Valid(heel) || !Valid(toe) || !float.IsFinite(horizontalSpeed) || horizontalSpeed < 0f ||
                !float.IsFinite(carriedKg) || carriedKg < 0f || !float.IsFinite(actorKg) || actorKg <= 0f ||
                !float.IsFinite(squat) || squat < 0f || squat > 1f)
                return KlangError.InvalidArgument;

            bool heelDown = _armed && Lands(_lastHeel, heel);
            bool toeDown = _armed && heel.Clearance > 0.015f && Lands(_lastToe, toe);
            bool toeUp = _planted.IsValid && _lastToe <= 0.025f && toe.Clearance > 0.025f &&
                         toe.NormalVelocity >= 0.05f;
            _lastHeel = heel.Clearance;
            _lastToe = toe.Clearance;

            if (heelDown || toeDown)
            {
                Probe first = heelDown ? heel : toe;
                _armed = false;
                _planted = StepId(first.Surface);
                return Play(_planted, first.Point, horizontalSpeed, actorKg + carriedKg, squat, false);
            }

            bool airborne = heel.Clearance > 0.035f && toe.Clearance > 0.035f;
            KlangId previous = _planted;
            if (toeUp || airborne) _planted = KlangId.None;
            if (airborne) _armed = true;
            // The toe can leave the cast range or cross a material seam before lift-off.
            return toeUp ? Play(previous, toe.Point, horizontalSpeed, actorKg + carriedKg, squat, true)
                         : KlangResult.Ok;
        }

        private static bool Valid(in Probe p) =>
            float.IsFinite(p.Clearance) && float.IsFinite(p.NormalVelocity) &&
            float.IsFinite(p.Point.x) && float.IsFinite(p.Point.y) && float.IsFinite(p.Point.z);

        private static bool Lands(float previous, in Probe p) =>
            p.Surface.HasValue && previous > 0.015f && p.Clearance <= 0.015f && p.NormalVelocity <= -0.05f;

        private static KlangId StepId(KlangMaterialKind? surface) => surface switch
        {
            KlangMaterialKind.WoodSoft => Wood,
            KlangMaterialKind.HollowPlank => Stairs,
            KlangMaterialKind.GrassFoliage => Grass,
            KlangMaterialKind.GravelDirt => Gravel,
            KlangMaterialKind.WaterSurface => Puddle,
            KlangMaterialKind.StoneConcrete => Concrete,
            _ => Concrete
        };

        private KlangResult Play(KlangId step, Vector3 point, float speed, float kg, float squat, bool lift)
        {
            if (speed <= 0f) return KlangResult.Ok;
            // SPEC 02 shoes. Pitch only the sample, without changing the ground's resonating mass.
            float load = Math.Clamp(kg / 70f, 0.2f, 4f);
            float ratio = Math.Clamp(MathF.Pow(load, -1f / 6f) * (1f - 0.1f * squat), 0.7f, 1.4f);
            float strike = speed < 0.5f ? 0.6f * speed :
                           speed < 2f ? 0.3f + 0.8f * (speed - 0.5f) : 0.75f * Math.Min(6f, speed);
            strike *= (lift ? 0.48f : 1f) * (1f + 0.25f * squat);
            // sqrt(strike / 6) is linear amplitude. Floor the conversion at -80 dB.
            float gainDb = 10f * MathF.Log10(Math.Max(1e-8f, strike / 6f));
            var request = new KlangPlayRequest(step).At(point).WithPitch(12f * MathF.Log(ratio, 2f)).WithGain(gainDb);
            return _engine.Play(request).ToResult();
        }
    }
}
