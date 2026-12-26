#nullable enable
using System;
using System.Collections.Generic;
using Klang.Authoring;

namespace Klang.Editor.Studio
{
    /// <summary>
    /// One row of the SPEC_02 material table. The numbers are copied from <c>MATERIALS</c> in native/klang-synth, which
    /// stays the authority: they only drive the built-in preview, the matrix colours and the Scene view overlay.
    /// </summary>
    internal sealed class PreviewMaterial
    {
        public readonly KlangMaterialKind Kind;
        public readonly float Absorption1k, Absorption4k, TransmissionLoss1k, TransmissionLoss4k, Scattering, ReferenceMassKg, Hardness;
        public readonly KlangModalSynthNode.Mode[] Modes = new KlangModalSynthNode.Mode[8];

        private PreviewMaterial(KlangMaterialKind kind, float a1, float a4, float t1, float t4, float scattering, float mass, float hardness, params float[] modes)
        {
            Kind = kind; Absorption1k = a1; Absorption4k = a4; TransmissionLoss1k = t1; TransmissionLoss4k = t4;
            Scattering = scattering; ReferenceMassKg = mass; Hardness = hardness;
            for (int i = 0; i < Modes.Length; i++)
                Modes[i] = new KlangModalSynthNode.Mode { frequencyHz = modes[i * 3], relativeGain = modes[i * 3 + 1], t60Seconds = modes[i * 3 + 2] };
        }

        public const int Count = 16;

        /// <summary>Column headers of the matrix: at most five letters.</summary>
        public static readonly string[] ShortNames =
        {
            "WoodS", "WoodH", "Plank", "Pot", "Tin", "Steel", "Plast", "Rubbr", "Clay", "Wool", "Wall", "Stone", "Glass", "Grass", "Gravl", "Water",
        };

        public static PreviewMaterial Of(KlangMaterialKind kind) => Table[Math.Min((int)kind, Count - 1)];

        /// <summary>The authored modes, or the material's own eight when none are authored.</summary>
        public static IReadOnlyList<KlangModalSynthNode.Mode> ModesOrDefault(IReadOnlyList<KlangModalSynthNode.Mode>? authored, KlangMaterialKind target)
            => authored != null && authored.Count > 0 ? authored : Of(target).Modes;

        // absorption 1k/4k, transmission loss 1k/4k, scattering, reference mass, hardness, then 8 x (Hz, gain, T60)
        public static readonly PreviewMaterial[] Table =
        {
            new PreviewMaterial(KlangMaterialKind.WoodSoft, 0.16f, 0.24f, 18f, 24f, 0.3f, 1.2f, 0.44f,
                128f, 1f, 0.38f, 312f, 0.72f, 0.28f, 566f, 0.53f, 0.24f, 895f, 0.43f, 0.18f, 1310f, 0.31f, 0.14f, 1855f, 0.22f, 0.105f, 2470f, 0.15f, 0.08f, 3360f, 0.1f, 0.06f),
            new PreviewMaterial(KlangMaterialKind.WoodHard, 0.09f, 0.13f, 24f, 31f, 0.19f, 1.5f, 0.78f,
                224f, 1f, 0.6f, 493f, 0.8f, 0.48f, 842f, 0.63f, 0.39f, 1285f, 0.54f, 0.32f, 1870f, 0.39f, 0.24f, 2630f, 0.32f, 0.19f, 3645f, 0.23f, 0.145f, 4920f, 0.14f, 0.095f),
            new PreviewMaterial(KlangMaterialKind.HollowPlank, 0.14f, 0.18f, 15f, 21f, 0.35f, 2.4f, 0.6f,
                93f, 1f, 0.73f, 205f, 0.91f, 0.58f, 361f, 0.61f, 0.47f, 587f, 0.69f, 0.35f, 944f, 0.42f, 0.29f, 1450f, 0.31f, 0.205f, 2112f, 0.24f, 0.15f, 3025f, 0.16f, 0.092f),
            new PreviewMaterial(KlangMaterialKind.EnamelPot, 0.04f, 0.06f, 12f, 18f, 0.27f, 0.85f, 0.9f,
                391f, 0.72f, 1.18f, 622f, 1f, 1.54f, 933f, 0.84f, 1.25f, 1447f, 0.61f, 1.02f, 2206f, 0.67f, 0.84f, 3165f, 0.49f, 0.66f, 4528f, 0.34f, 0.41f, 6470f, 0.21f, 0.27f),
            new PreviewMaterial(KlangMaterialKind.ThinTin, 0.06f, 0.09f, 8f, 13f, 0.52f, 0.32f, 0.83f,
                537f, 0.47f, 0.54f, 875f, 0.82f, 0.68f, 1308f, 1f, 0.74f, 1930f, 0.75f, 0.49f, 2702f, 0.79f, 0.39f, 3788f, 0.63f, 0.32f, 5140f, 0.5f, 0.23f, 7235f, 0.35f, 0.14f),
            new PreviewMaterial(KlangMaterialKind.HeavySteel, 0.025f, 0.035f, 42f, 49f, 0.12f, 8f, 0.98f,
                164f, 0.89f, 2.68f, 369f, 1f, 3.25f, 712f, 0.73f, 2.47f, 1268f, 0.72f, 1.9f, 2141f, 0.61f, 1.54f, 3507f, 0.48f, 1.19f, 5280f, 0.37f, 0.84f, 7872f, 0.27f, 0.51f),
            new PreviewMaterial(KlangMaterialKind.PlasticHard, 0.08f, 0.12f, 16f, 23f, 0.24f, 0.42f, 0.71f,
                246f, 1f, 0.34f, 424f, 0.78f, 0.295f, 718f, 0.84f, 0.22f, 1110f, 0.49f, 0.162f, 1674f, 0.54f, 0.122f, 2410f, 0.33f, 0.09f, 3460f, 0.25f, 0.068f, 4852f, 0.17f, 0.045f),
            new PreviewMaterial(KlangMaterialKind.Rubber, 0.21f, 0.34f, 20f, 28f, 0.28f, 0.55f, 0.16f,
                85f, 1f, 0.195f, 172f, 0.88f, 0.154f, 289f, 0.57f, 0.126f, 443f, 0.35f, 0.095f, 695f, 0.3f, 0.072f, 1060f, 0.19f, 0.049f, 1618f, 0.12f, 0.038f, 2510f, 0.07f, 0.024f),
            new PreviewMaterial(KlangMaterialKind.ClaySkinSlap, 0.32f, 0.46f, 14f, 22f, 0.38f, 1.8f, 0.31f,
                156f, 0.85f, 0.117f, 323f, 1f, 0.094f, 634f, 0.71f, 0.076f, 1065f, 0.65f, 0.062f, 1720f, 0.77f, 0.048f, 2690f, 0.61f, 0.036f, 4010f, 0.46f, 0.028f, 5840f, 0.29f, 0.019f),
            new PreviewMaterial(KlangMaterialKind.ClothWool, 0.68f, 0.85f, 4f, 9f, 0.64f, 0.2f, 0.06f,
                75f, 1f, 0.088f, 159f, 0.55f, 0.061f, 304f, 0.31f, 0.046f, 561f, 0.22f, 0.032f, 950f, 0.14f, 0.024f, 1540f, 0.1f, 0.018f, 2400f, 0.06f, 0.014f, 3700f, 0.03f, 0.01f),
            new PreviewMaterial(KlangMaterialKind.PlasterWall, 0.07f, 0.09f, 35f, 44f, 0.18f, 12f, 0.72f,
                104f, 1f, 0.43f, 211f, 0.83f, 0.32f, 413f, 0.56f, 0.245f, 701f, 0.48f, 0.186f, 1146f, 0.37f, 0.144f, 1852f, 0.24f, 0.103f, 2952f, 0.17f, 0.079f, 4510f, 0.11f, 0.054f),
            new PreviewMaterial(KlangMaterialKind.StoneConcrete, 0.03f, 0.045f, 48f, 56f, 0.26f, 30f, 0.94f,
                137f, 0.92f, 0.55f, 295f, 1f, 0.45f, 572f, 0.81f, 0.34f, 1024f, 0.64f, 0.26f, 1768f, 0.59f, 0.198f, 2860f, 0.41f, 0.153f, 4460f, 0.32f, 0.11f, 6690f, 0.19f, 0.069f),
            new PreviewMaterial(KlangMaterialKind.CeramicGlass, 0.035f, 0.05f, 27f, 34f, 0.1f, 0.35f, 0.96f,
                482f, 0.59f, 1.72f, 947f, 1f, 2.4f, 1592f, 0.87f, 1.97f, 2396f, 0.71f, 1.55f, 3374f, 0.62f, 1.22f, 4621f, 0.55f, 0.94f, 6350f, 0.39f, 0.65f, 8622f, 0.28f, 0.36f),
            new PreviewMaterial(KlangMaterialKind.GrassFoliage, 0.49f, 0.72f, 3f, 8f, 0.83f, 0.1f, 0.12f,
                119f, 0.56f, 0.109f, 273f, 0.79f, 0.095f, 510f, 1f, 0.078f, 894f, 0.81f, 0.057f, 1470f, 0.63f, 0.044f, 2224f, 0.47f, 0.035f, 3527f, 0.34f, 0.025f, 5510f, 0.21f, 0.016f),
            new PreviewMaterial(KlangMaterialKind.GravelDirt, 0.38f, 0.55f, 9f, 16f, 0.89f, 0.4f, 0.53f,
                172f, 0.73f, 0.145f, 388f, 0.92f, 0.124f, 663f, 1f, 0.102f, 1104f, 0.82f, 0.085f, 1783f, 0.73f, 0.065f, 2684f, 0.61f, 0.046f, 3980f, 0.42f, 0.032f, 5960f, 0.32f, 0.021f),
            new PreviewMaterial(KlangMaterialKind.WaterSurface, 0.08f, 0.12f, 29f, 35f, 0.42f, 1f, 0.1f,
                102f, 0.82f, 0.28f, 220f, 1f, 0.224f, 381f, 0.76f, 0.19f, 637f, 0.6f, 0.154f, 1010f, 0.53f, 0.123f, 1640f, 0.42f, 0.098f, 2765f, 0.34f, 0.074f, 4310f, 0.23f, 0.048f),
        };
    }
}
