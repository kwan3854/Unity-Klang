#nullable enable
using System.Collections.Generic;
using UnityEngine;

namespace Klang.Authoring
{
    /// <summary>
    /// Which material a surface is, and how it absorbs and transmits sound. Resolved per collider: component override,
    /// then PhysicsMaterial, then layer, then StoneConcrete.
    /// </summary>
    [CreateAssetMenu(menuName = "Klang/Acoustic Material", fileName = "KlangAcousticMaterial")]
    public sealed class KlangAcousticMaterialSO : KlangAssetSO
    {
        public KlangMaterialKind material = KlangMaterialKind.StoneConcrete;
        public KlangSurfaceModifier modifier = KlangSurfaceModifier.Dry;
        [Tooltip("Off: use the SPEC_02 table for this material")] public bool overrideAcoustics;
        [Header("At 1 kHz and 4 kHz")] [Range(0f, 1f)] public float absorption1k = 0.03f, absorption4k = 0.045f;
        [Range(0f, 80f), Tooltip("dB")] public float transmissionLoss1k = 48f, transmissionLoss4k = 56f;
        [Range(0f, 1f)] public float scattering = 0.26f;
        [Header("Applies to")] public List<PhysicsMaterial> physicsMaterials = new List<PhysicsMaterial>();
        public LayerMask layers;

        /// <summary>The values in effect: the override, or the SPEC_02 row of the material.</summary>
        public KlangSurfaceAcoustics Acoustics
        {
            get
            {
                KlangSurfaceAcoustics preset = KlangMaterialPresets.Get(material).Acoustics;
                if (!overrideAcoustics) return preset;
                return new KlangSurfaceAcoustics
                {
                    Absorption1k = KlangUnits.Clamp(absorption1k, 0f, 1f, preset.Absorption1k), Absorption4k = KlangUnits.Clamp(absorption4k, 0f, 1f, preset.Absorption4k),
                    TransmissionLossDb1k = KlangUnits.Clamp(transmissionLoss1k, 0f, 80f, preset.TransmissionLossDb1k),
                    TransmissionLossDb4k = KlangUnits.Clamp(transmissionLoss4k, 0f, 80f, preset.TransmissionLossDb4k),
                    Scattering = KlangUnits.Clamp(scattering, 0f, 1f, preset.Scattering),
                };
            }
        }

        protected override void CollectIssues(KlangReport report)
        {
            if (!KlangMatrixTable.IsValid(material, material, modifier)) report.Error(KlangIssueCode.OutOfRange, "material", "unknown material or modifier");
            report.Range("absorption1k", absorption1k, 0f, 1f);
            report.Range("absorption4k", absorption4k, 0f, 1f);
            report.Range("transmissionLoss1k", transmissionLoss1k, 0f, 80f);
            report.Range("transmissionLoss4k", transmissionLoss4k, 0f, 80f);
            report.Range("scattering", scattering, 0f, 1f);
            for (int i = 0; i < physicsMaterials.Count; i++)
                if (physicsMaterials[i] == null) report.Error(KlangIssueCode.MissingReference, "physicsMaterials[" + i + "]", "the physics material is missing");
        }
    }
}
