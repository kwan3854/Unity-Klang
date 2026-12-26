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
    }
}
