#nullable enable
using Klang.Acoustics;
using UnityEngine;

namespace Klang.Components
{
    public enum KlangShoe { Bare, LeatherBoot, RubberSole, WoodClog }

    /// <summary>Optional host hook for scheduling the complete gesture on the host clock in one command.</summary>
    public interface IKlangFootstepSink
    {
        KlangResult<KlangHandle> StrikeFoot(in KlangFootfall footfall);
    }

    /// <summary>SPEC_02 control values. The shoe and the resonating floor have independent pitches.</summary>
    public readonly struct KlangFootfall
    {
        public readonly KlangImpact Impact;
        public readonly KlangShoe Shoe;
        public readonly bool IsLeft, ToeOff;
        public readonly uint ContactId;
        public readonly float Hardness, StrikePosition, PitchRatio, ThudGain, LoadKg, CrossingFraction;
        /// <summary>Interpolated DSP time of the crossing. The host adds its scheduling lead.</summary>
        public readonly double DspTime;

        internal KlangFootfall(KlangShoe shoe, in AcousticSurfaceData surface, bool left, bool toe, Vector3 point,
            float speed, float kg, float squat, uint contactId, float fraction, double dspTime)
        {
            Shoe = shoe;
            IsLeft = left;
            ToeOff = toe;
            ContactId = contactId;
            CrossingFraction = fraction;
            DspTime = dspTime;
            LoadKg = kg;
            float load = Mathf.Clamp(kg / 70f, .2f, 4f);
            squat = Mathf.Clamp01(squat);
            PitchRatio = Mathf.Clamp(Mathf.Pow(load, -1f / 6f) * (1f - .1f * squat), .7f, 1.4f);
            ThudGain = Mathf.Min(2f, Mathf.Sqrt(load) * (1f + .4f * squat));
            speed = Mathf.Clamp(speed, 0f, 6f);
            float v = speed <= .5f ? speed * .6f : speed <= 2f ? .3f + .8f * (speed - .5f) : 1.5f + .75f * (speed - 2f);
            StrikePosition = toe ? .69f : .32f;
            KlangMaterialKind striker;
            switch (shoe)
            {
                case KlangShoe.Bare:
                    striker = KlangMaterialKind.ClaySkinSlap; Hardness = toe ? .21f : .32f; break;
                case KlangShoe.LeatherBoot:
                    striker = KlangMaterialKind.WoodSoft; Hardness = toe ? .46f : .74f; break;
                case KlangShoe.WoodClog:
                    striker = KlangMaterialKind.WoodHard; Hardness = toe ? .78f : .90f; break;
                default:
                    striker = KlangMaterialKind.Rubber; Hardness = toe ? .28f : .40f; break;
            }
            Impact = new KlangImpact(striker, surface.Material, point, v * (toe ? .48f : 1f) * (1f + .25f * squat),
                surface.ReferenceMass, surface.Modifier, surface.Wetness);
        }
    }
}
