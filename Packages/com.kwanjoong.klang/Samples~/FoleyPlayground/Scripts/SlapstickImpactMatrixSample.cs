#nullable enable
using UnityEngine;

namespace Klang.Samples.FoleyPlayground
{
    /// <summary>Keep the mallet constant. Change one target or one strike speed at a time.</summary>
    public sealed class SlapstickImpactMatrixSample
    {
        private readonly IKlangEngine _engine;
        private readonly IKlangFoley _foley;
        private KlangHandle _plank, _rope;

        public SlapstickImpactMatrixSample(IKlangEngine engine, IKlangFoley foley)
        {
            _engine = engine;
            _foley = foley;
        }

        /// <summary>Call once per button press, indices 0 to 14. Three speeds per target.</summary>
        public KlangResult<KlangHandle> Hit(int index, Vector3 point)
        {
            if (index < 0 || index >= 15 || !Valid(point)) return KlangError.InvalidArgument;

            // Reference masses in kg from SPEC 02. Use the measured effective mass for moving props.
            var (target, kg) = (index / 3) switch
            {
                0 => (KlangMaterialKind.ClaySkinSlap, 1.8f), // bald head
                1 => (KlangMaterialKind.EnamelPot, 0.85f),
                2 => (KlangMaterialKind.PlasticHard, 0.42f), // hard hat
                3 => (KlangMaterialKind.ThinTin, 0.32f),     // colander
                _ => (KlangMaterialKind.Rubber, 0.55f)       // plunger
            };
            float speed = (index % 3) switch { 0 => 0.6f, 1 => 2f, _ => 5.2f };
            return _foley.Strike(new KlangImpact(KlangMaterialKind.WoodHard, target, point, speed, kg));
        }

        public KlangResult DragPlank(Vector3 point, float speed, float force) =>
            Drive(ref _plank, KlangMaterialKind.StoneConcrete, KlangMaterialKind.HollowPlank,
                2.4f, point, speed, force);

        public KlangResult PullRope(Vector3 point, float speed, float force) =>
            Drive(ref _rope, KlangMaterialKind.ClothWool, KlangMaterialKind.WoodHard,
                1.5f, point, speed, force);

        // Speed is absolute tangential m/s, force is normal load in N. The cell owns roughness and tension.
        private KlangResult Drive(ref KlangHandle handle, KlangMaterialKind striker, KlangMaterialKind target,
            float kg, Vector3 point, float speed, float force)
        {
            if (!Valid(point) || !float.IsFinite(speed) || speed < 0f || !float.IsFinite(force) || force < 0f)
                return KlangError.InvalidArgument;
            if (speed == 0f || force == 0f) return Release(ref handle);

            if (!handle.IsAssigned)
            {
                var contact = new KlangImpact(striker, target, point, 0f, kg);
                var started = _foley.BeginScrape(contact);
                if (!started.TryGetValue(out handle)) return started.Error;
            }

            KlangResult updated = _foley.UpdateScrape(handle, point, speed, force);
            if (updated.Error == KlangError.StaleHandle || updated.Error == KlangError.ForeignHandle)
                handle = KlangHandle.None;
            return updated;
        }

        private static bool Valid(Vector3 p) =>
            float.IsFinite(p.x) && float.IsFinite(p.y) && float.IsFinite(p.z);

        private KlangResult Release(ref KlangHandle handle)
        {
            if (!handle.IsAssigned) return KlangResult.Ok;
            KlangResult stopped = _engine.Stop(handle, 0.05f);
            if (stopped.IsOk || stopped.Error == KlangError.StaleHandle || stopped.Error == KlangError.ForeignHandle)
                handle = KlangHandle.None;
            return stopped;
        }

        public KlangResult Stop()
        {
            // Always attempt both releases. Keep handles on queue saturation so the host can retry.
            KlangResult plank = Release(ref _plank);
            KlangResult rope = Release(ref _rope);
            return plank.IsError ? plank : rope;
        }
    }
}
