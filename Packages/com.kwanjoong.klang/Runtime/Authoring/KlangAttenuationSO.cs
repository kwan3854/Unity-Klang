#nullable enable
using UnityEngine;

namespace Klang.Authoring
{
    [CreateAssetMenu(menuName = "Klang/Attenuation", fileName = "KlangAttenuation")]
    public sealed class KlangAttenuationSO : KlangAssetSO
    {
        /// <summary>The values of KLANG_ROLLOFF_*. A curve is baked to 32 points; one engine holds 16 different curves.</summary>
        public enum Model : byte { InverseSquare = 0, Log = 1, Linear = 2, Curve = 3 }
        /// <summary>KLANG_ROLLOFF_CURVES.</summary>
        public const int MaxCurves = 16;
        public Model model = Model.InverseSquare;
        [Min(0.01f)] public float minDistance = 1f, maxDistance = 60f;
        public AnimationCurve gainByDistance = AnimationCurve.EaseInOut(0f, 1f, 1f, 0f);
        [Range(0f, 360f)] public float innerCone = 360f, outerCone = 360f;
        public float outerConeGainDb = -12f;
        [Range(0f, 1f)] public float airAbsorption = 1f, doppler = 1f;

        protected override void CollectIssues(KlangReport report)
        {
            bool near = report.Range("minDistance", minDistance, 0.01f, 10000f), far = report.Range("maxDistance", maxDistance, 0.01f, 10000f);
            if (near && far && maxDistance <= minDistance) report.Error(KlangIssueCode.OutOfRange, "maxDistance", "must be greater than minDistance");
            bool inner = report.Range("innerCone", innerCone, 0f, 360f), outer = report.Range("outerCone", outerCone, 0f, 360f);
            if (inner && outer && innerCone > outerCone) report.Error(KlangIssueCode.OutOfRange, "innerCone", "must not be wider than outerCone");
            report.Range("outerConeGainDb", outerConeGainDb, -80f, 0f);
            report.Range("airAbsorption", airAbsorption, 0f, 1f);
            report.Range("doppler", doppler, 0f, 1f);
            if (model > Model.Curve) report.Error(KlangIssueCode.OutOfRange, "model", "unknown model " + (int)model);
            if (model != Model.Curve) return;
            if (gainByDistance == null || gainByDistance.length < 2) report.Error(KlangIssueCode.InvalidCurve, "gainByDistance", "the curve needs at least two keys");
            else if (KlangCurveTable.BakeRolloff(gainByDistance, stackalloc float[KlangCurveTable.RolloffPoints]))
                report.Warn(KlangIssueCode.InvalidCurve, "gainByDistance", "a rolloff starts at 1, ends at 0 and never rises; the baked curve is corrected");
        }

        internal KlangCompiledAttenuation Compile(KlangTableBuilder tables)
        {
            int curve = -1;
            if (model == Model.Curve && tables.RolloffPoints.Count < MaxCurves * KlangCurveTable.RolloffPoints)
            {
                System.Span<float> points = stackalloc float[KlangCurveTable.RolloffPoints];
                KlangCurveTable.BakeRolloff(gainByDistance, points);
                curve = tables.RolloffPoints.Count / KlangCurveTable.RolloffPoints;
                foreach (float point in points) tables.RolloffPoints.Add(point);
            }

            return new KlangCompiledAttenuation
            {
                // A 17th curve has no native slot; the bank reports it.
                Id = Id, Model = model == Model.Curve && curve < 0 ? Model.InverseSquare : model, Curve = curve,
                MinDistance = minDistance, MaxDistance = maxDistance, InnerConeDegrees = innerCone, OuterConeDegrees = outerCone,
                OuterConeGain = KlangUnits.Gain(outerConeGainDb), AirAbsorption = airAbsorption, Doppler = doppler,
            };
        }
    }
}
