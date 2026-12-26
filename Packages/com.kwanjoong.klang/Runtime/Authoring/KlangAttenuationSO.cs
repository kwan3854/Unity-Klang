#nullable enable
using UnityEngine;

namespace Klang.Authoring
{
    [CreateAssetMenu(menuName = "Klang/Attenuation", fileName = "KlangAttenuation")]
    public sealed class KlangAttenuationSO : KlangAssetSO
    {
        /// <summary>The values of KLANG_ROLLOFF_*. A curve is baked to 32 points; one engine holds 16 different curves.</summary>
        public enum Model : byte { InverseSquare = 0, Log = 1, Linear = 2, Curve = 3 }
        public Model model = Model.InverseSquare;
        [Min(0.01f)] public float minDistance = 1f, maxDistance = 60f;
        public AnimationCurve gainByDistance = AnimationCurve.EaseInOut(0f, 1f, 1f, 0f);
        [Range(0f, 360f)] public float innerCone = 360f, outerCone = 360f;
        public float outerConeGainDb = -12f;
        [Range(0f, 1f)] public float airAbsorption = 1f, doppler = 1f;
    }
}
