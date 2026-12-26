#nullable enable
using Klang.Authoring;
using Klang.Components;
using UnityEngine;

namespace Klang.Acoustics
{
    /// <summary>Blittable projection of one material. TL is in dB, absorption and scattering are energy fractions.</summary>
    public struct AcousticSurfaceData
    {
        public KlangMaterialKind Material;
        public KlangSurfaceModifier Modifier;
        public float Wetness, Absorption1k, Absorption4k, Loss1k, Loss4k, Scattering, ReferenceMass;
        internal ulong BodyId;

        private AcousticSurfaceData(KlangMaterialKind kind, float low, float high, float tl, float th, float scatter, float mass)
        {
            Material = kind;
            Wetness = kind == KlangMaterialKind.WaterSurface ? 1f : 0f;
            Modifier = kind switch
            {
                KlangMaterialKind.GrassFoliage => KlangSurfaceModifier.Grass,
                KlangMaterialKind.GravelDirt => KlangSurfaceModifier.Gravel,
                KlangMaterialKind.WaterSurface => KlangSurfaceModifier.Wet,
                _ => KlangSurfaceModifier.Dry
            };
            Absorption1k = low;
            Absorption4k = high;
            Loss1k = tl;
            Loss4k = th;
            Scattering = scatter;
            ReferenceMass = mass;
            BodyId = 0;
        }

        // In canonical SPEC_02 order. Safe to use inside Burst without an asset or managed table.
        public static AcousticSurfaceData Default(KlangMaterialKind kind) => kind switch
        {
            KlangMaterialKind.WoodSoft => new(kind, .16f, .24f, 18, 24, .30f, 1.2f),
            KlangMaterialKind.WoodHard => new(kind, .09f, .13f, 24, 31, .19f, 1.5f),
            KlangMaterialKind.HollowPlank => new(kind, .14f, .18f, 15, 21, .35f, 2.4f),
            KlangMaterialKind.EnamelPot => new(kind, .04f, .06f, 12, 18, .27f, .85f),
            KlangMaterialKind.ThinTin => new(kind, .06f, .09f, 8, 13, .52f, .32f),
            KlangMaterialKind.HeavySteel => new(kind, .025f, .035f, 42, 49, .12f, 8),
            KlangMaterialKind.PlasticHard => new(kind, .08f, .12f, 16, 23, .24f, .42f),
            KlangMaterialKind.Rubber => new(kind, .21f, .34f, 20, 28, .28f, .55f),
            KlangMaterialKind.ClaySkinSlap => new(kind, .32f, .46f, 14, 22, .38f, 1.8f),
            KlangMaterialKind.ClothWool => new(kind, .68f, .85f, 4, 9, .64f, .2f),
            KlangMaterialKind.PlasterWall => new(kind, .07f, .09f, 35, 44, .18f, 12),
            KlangMaterialKind.CeramicGlass => new(kind, .035f, .05f, 27, 34, .10f, .35f),
            KlangMaterialKind.GrassFoliage => new(kind, .49f, .72f, 3, 8, .83f, .1f),
            KlangMaterialKind.GravelDirt => new(kind, .38f, .55f, 9, 16, .89f, .4f),
            KlangMaterialKind.WaterSurface => new(kind, .08f, .12f, 29, 35, .42f, 1),
            _ => new(KlangMaterialKind.StoneConcrete, .03f, .045f, 48, 56, .26f, 30)
        };

        public static AcousticSurfaceData From(KlangAcousticMaterialSO asset)
        {
            var value = Default(asset.material);
            if (asset.modifier != KlangSurfaceModifier.Dry && asset.modifier <= KlangSurfaceModifier.Dust)
                value.Modifier = asset.modifier;
            if (asset.overrideAcoustics)
            {
                value.Absorption1k = Limit(asset.absorption1k, 1f, value.Absorption1k);
                value.Absorption4k = Limit(asset.absorption4k, 1f, value.Absorption4k);
                value.Scattering = Limit(asset.scattering, 1f, value.Scattering);
                value.Loss1k = Limit(asset.transmissionLoss1k, 80f, value.Loss1k);
                value.Loss4k = Limit(asset.transmissionLoss4k, 80f, value.Loss4k);
            }
            return value;
        }

        private static float Limit(float v, float max, float fallback) =>
            float.IsFinite(v) ? Mathf.Clamp(v, 0f, max) : fallback;

        internal void ApplyWetness(float wetness)
        {
            Wetness = Mathf.Max(Wetness, Limit(wetness, 1f, 0f));
            if (Wetness >= .2f) Modifier = KlangSurfaceModifier.Wet;
        }
    }

    /// <summary>Optional collider-local override. Wetness can change at runtime without changing the shared asset.</summary>
    [DisallowMultipleComponent]
    public sealed class KlangSurface : MonoBehaviour
    {
        public KlangAcousticMaterialSO? material;
        public KlangAcousticMaterialSO? wearableOverride;
        [Range(0f, 1f)] public float wetness;

        private void OnEnable() => Invalidate();
        private void OnDisable() => Invalidate();
        private void OnValidate() => Invalidate();
        internal static int Revision { get; private set; }
        /// <summary>Call after swapping a collider material, layer or bank at runtime.</summary>
        public static void Invalidate() => Revision++;

        public static AcousticSurfaceData Resolve(Collider collider, KlangBankSO? bank = null)
        {
            var asset = Override(collider, out float amount);
            if (!asset && bank)
            {
                var list = bank!.acousticMaterials;
                var physical = collider.sharedMaterial;
                int mask = 1 << collider.gameObject.layer;
                for (int i = 0; i < list.Count; i++)
                {
                    var entry = list[i];
                    if (!entry) continue;
                    if (physical && entry.physicsMaterials.Contains(physical)) { asset = entry; break; }
                    if (!asset && (entry.layers.value & mask) != 0) asset = entry;
                }
            }
            var data = asset ? AcousticSurfaceData.From(asset!) : AcousticSurfaceData.Default(KlangMaterialKind.StoneConcrete);
            data.ApplyWetness(amount);
            return data;
        }

        internal static KlangAcousticMaterialSO? Override(Collider collider, out float amount)
        {
            amount = 0f;
            bool tagged = collider.TryGetComponent(out KlangSurface surface) && surface.isActiveAndEnabled;
            if (tagged)
            {
                amount = surface.wetness;
                if (surface.wearableOverride) return surface.wearableOverride;
            }
            if (!collider.TryGetComponent(out KlangPhysicsImpact impact) && collider.attachedRigidbody)
                collider.attachedRigidbody.TryGetComponent(out impact);
            if (impact)
            {
                amount = Mathf.Max(amount, impact.wetness);
                if (impact.wearableOverride) return impact.wearableOverride;
            }
            if (tagged && surface.material) return surface.material;
            return impact ? impact.material : null;
        }
    }
}
