#nullable enable
using System;
using Mode = Klang.Authoring.KlangModalSynthNode.Mode;

namespace Klang.Authoring
{
    /// <summary>One row of the SPEC_02 material table.</summary>
    public readonly struct KlangMaterialPreset
    {
        public readonly KlangMaterialKind Kind;
        public readonly KlangSurfaceAcoustics Acoustics;
        /// <summary>The mass at which the mode frequencies hold; pitch follows the cube root of the mass.</summary>
        public readonly float ReferenceMassKg;
        /// <summary>0 soft to 1 hard. A dry contact takes the hardness of the striker.</summary>
        public readonly float Hardness;

        internal KlangMaterialPreset(KlangMaterialKind kind, KlangSurfaceAcoustics acoustics, float referenceMassKg, float hardness)
        {
            Kind = kind; Acoustics = acoustics; ReferenceMassKg = referenceMassKg; Hardness = hardness;
        }
    }

    /// <summary>
    /// The 16 built-in materials. The numbers belong to SPEC_02 and are copied from <c>MATERIALS</c> in
    /// <c>native/klang-synth</c>; a test compares the two. They are art-directed starting points, not measurements.
    /// </summary>
    public static class KlangMaterialPresets
    {
        public const int Count = 16, ModesPerMaterial = 8, MaxModes = 16;
        /// <summary>KLANG_SYNTH_BUILTIN_BASE: the native engine already has a patch per material at this id plus the material.</summary>
        public const int BuiltInPatchBase = 0x100;

        private static readonly Mode[] AllModes = new Mode[Count * ModesPerMaterial];
        private static readonly KlangMaterialPreset[] Presets =
        {
            Row(KlangMaterialKind.WoodSoft, 0.16f, 0.24f, 18f, 24f, 0.3f, 1.2f, 0.44f,
                M(128f, 1f, 0.38f), M(312f, 0.72f, 0.28f), M(566f, 0.53f, 0.24f), M(895f, 0.43f, 0.18f),
                M(1310f, 0.31f, 0.14f), M(1855f, 0.22f, 0.105f), M(2470f, 0.15f, 0.08f), M(3360f, 0.1f, 0.06f)),
            Row(KlangMaterialKind.WoodHard, 0.09f, 0.13f, 24f, 31f, 0.19f, 1.5f, 0.78f,
                M(224f, 1f, 0.6f), M(493f, 0.8f, 0.48f), M(842f, 0.63f, 0.39f), M(1285f, 0.54f, 0.32f),
                M(1870f, 0.39f, 0.24f), M(2630f, 0.32f, 0.19f), M(3645f, 0.23f, 0.145f), M(4920f, 0.14f, 0.095f)),
            Row(KlangMaterialKind.HollowPlank, 0.14f, 0.18f, 15f, 21f, 0.35f, 2.4f, 0.6f,
                M(93f, 1f, 0.73f), M(205f, 0.91f, 0.58f), M(361f, 0.61f, 0.47f), M(587f, 0.69f, 0.35f),
                M(944f, 0.42f, 0.29f), M(1450f, 0.31f, 0.205f), M(2112f, 0.24f, 0.15f), M(3025f, 0.16f, 0.092f)),
            Row(KlangMaterialKind.EnamelPot, 0.04f, 0.06f, 12f, 18f, 0.27f, 0.85f, 0.9f,
                M(391f, 0.72f, 1.18f), M(622f, 1f, 1.54f), M(933f, 0.84f, 1.25f), M(1447f, 0.61f, 1.02f),
                M(2206f, 0.67f, 0.84f), M(3165f, 0.49f, 0.66f), M(4528f, 0.34f, 0.41f), M(6470f, 0.21f, 0.27f)),
            Row(KlangMaterialKind.ThinTin, 0.06f, 0.09f, 8f, 13f, 0.52f, 0.32f, 0.83f,
                M(537f, 0.47f, 0.54f), M(875f, 0.82f, 0.68f), M(1308f, 1f, 0.74f), M(1930f, 0.75f, 0.49f),
                M(2702f, 0.79f, 0.39f), M(3788f, 0.63f, 0.32f), M(5140f, 0.5f, 0.23f), M(7235f, 0.35f, 0.14f)),
            Row(KlangMaterialKind.HeavySteel, 0.025f, 0.035f, 42f, 49f, 0.12f, 8f, 0.98f,
                M(164f, 0.89f, 2.68f), M(369f, 1f, 3.25f), M(712f, 0.73f, 2.47f), M(1268f, 0.72f, 1.9f),
                M(2141f, 0.61f, 1.54f), M(3507f, 0.48f, 1.19f), M(5280f, 0.37f, 0.84f), M(7872f, 0.27f, 0.51f)),
            Row(KlangMaterialKind.PlasticHard, 0.08f, 0.12f, 16f, 23f, 0.24f, 0.42f, 0.71f,
                M(246f, 1f, 0.34f), M(424f, 0.78f, 0.295f), M(718f, 0.84f, 0.22f), M(1110f, 0.49f, 0.162f),
                M(1674f, 0.54f, 0.122f), M(2410f, 0.33f, 0.09f), M(3460f, 0.25f, 0.068f), M(4852f, 0.17f, 0.045f)),
            Row(KlangMaterialKind.Rubber, 0.21f, 0.34f, 20f, 28f, 0.28f, 0.55f, 0.16f,
                M(85f, 1f, 0.195f), M(172f, 0.88f, 0.154f), M(289f, 0.57f, 0.126f), M(443f, 0.35f, 0.095f),
                M(695f, 0.3f, 0.072f), M(1060f, 0.19f, 0.049f), M(1618f, 0.12f, 0.038f), M(2510f, 0.07f, 0.024f)),
            Row(KlangMaterialKind.ClaySkinSlap, 0.32f, 0.46f, 14f, 22f, 0.38f, 1.8f, 0.31f,
                M(156f, 0.85f, 0.117f), M(323f, 1f, 0.094f), M(634f, 0.71f, 0.076f), M(1065f, 0.65f, 0.062f),
                M(1720f, 0.77f, 0.048f), M(2690f, 0.61f, 0.036f), M(4010f, 0.46f, 0.028f), M(5840f, 0.29f, 0.019f)),
            Row(KlangMaterialKind.ClothWool, 0.68f, 0.85f, 4f, 9f, 0.64f, 0.2f, 0.06f,
                M(75f, 1f, 0.088f), M(159f, 0.55f, 0.061f), M(304f, 0.31f, 0.046f), M(561f, 0.22f, 0.032f),
                M(950f, 0.14f, 0.024f), M(1540f, 0.1f, 0.018f), M(2400f, 0.06f, 0.014f), M(3700f, 0.03f, 0.01f)),
            Row(KlangMaterialKind.PlasterWall, 0.07f, 0.09f, 35f, 44f, 0.18f, 12f, 0.72f,
                M(104f, 1f, 0.43f), M(211f, 0.83f, 0.32f), M(413f, 0.56f, 0.245f), M(701f, 0.48f, 0.186f),
                M(1146f, 0.37f, 0.144f), M(1852f, 0.24f, 0.103f), M(2952f, 0.17f, 0.079f), M(4510f, 0.11f, 0.054f)),
            Row(KlangMaterialKind.StoneConcrete, 0.03f, 0.045f, 48f, 56f, 0.26f, 30f, 0.94f,
                M(137f, 0.92f, 0.55f), M(295f, 1f, 0.45f), M(572f, 0.81f, 0.34f), M(1024f, 0.64f, 0.26f),
                M(1768f, 0.59f, 0.198f), M(2860f, 0.41f, 0.153f), M(4460f, 0.32f, 0.11f), M(6690f, 0.19f, 0.069f)),
            Row(KlangMaterialKind.CeramicGlass, 0.035f, 0.05f, 27f, 34f, 0.1f, 0.35f, 0.96f,
                M(482f, 0.59f, 1.72f), M(947f, 1f, 2.4f), M(1592f, 0.87f, 1.97f), M(2396f, 0.71f, 1.55f),
                M(3374f, 0.62f, 1.22f), M(4621f, 0.55f, 0.94f), M(6350f, 0.39f, 0.65f), M(8622f, 0.28f, 0.36f)),
            Row(KlangMaterialKind.GrassFoliage, 0.49f, 0.72f, 3f, 8f, 0.83f, 0.1f, 0.12f,
                M(119f, 0.56f, 0.109f), M(273f, 0.79f, 0.095f), M(510f, 1f, 0.078f), M(894f, 0.81f, 0.057f),
                M(1470f, 0.63f, 0.044f), M(2224f, 0.47f, 0.035f), M(3527f, 0.34f, 0.025f), M(5510f, 0.21f, 0.016f)),
            Row(KlangMaterialKind.GravelDirt, 0.38f, 0.55f, 9f, 16f, 0.89f, 0.4f, 0.53f,
                M(172f, 0.73f, 0.145f), M(388f, 0.92f, 0.124f), M(663f, 1f, 0.102f), M(1104f, 0.82f, 0.085f),
                M(1783f, 0.73f, 0.065f), M(2684f, 0.61f, 0.046f), M(3980f, 0.42f, 0.032f), M(5960f, 0.32f, 0.021f)),
            Row(KlangMaterialKind.WaterSurface, 0.08f, 0.12f, 29f, 35f, 0.42f, 1f, 0.1f,
                M(102f, 0.82f, 0.28f), M(220f, 1f, 0.224f), M(381f, 0.76f, 0.19f), M(637f, 0.6f, 0.154f),
                M(1010f, 0.53f, 0.123f), M(1640f, 0.42f, 0.098f), M(2765f, 0.34f, 0.074f), M(4310f, 0.23f, 0.048f)),
        };

        /// <summary>An unknown number reads StoneConcrete, like a collider without a material.</summary>
        public static ref readonly KlangMaterialPreset Get(KlangMaterialKind kind) => ref Presets[(int)Known(kind)];

        /// <summary>The 8 built-in modes of a material.</summary>
        public static ReadOnlySpan<Mode> Modes(KlangMaterialKind kind) => new ReadOnlySpan<Mode>(AllModes, (int)Known(kind) * ModesPerMaterial, ModesPerMaterial);

        public static KlangMaterialKind Known(KlangMaterialKind kind) => (int)kind < Count ? kind : KlangMaterialKind.StoneConcrete;

        /// <summary>What lies on a surface that nobody tagged: grass rustles, gravel grinds, water is wet, everything else is dry.</summary>
        public static KlangSurfaceModifier DefaultModifier(KlangMaterialKind kind) => kind switch
        {
            KlangMaterialKind.GrassFoliage => KlangSurfaceModifier.Grass,
            KlangMaterialKind.GravelDirt => KlangSurfaceModifier.Gravel,
            KlangMaterialKind.WaterSurface => KlangSurfaceModifier.Wet,
            _ => KlangSurfaceModifier.Dry,
        };

        private static KlangMaterialPreset Row(KlangMaterialKind kind, float absorption1k, float absorption4k, float loss1k, float loss4k,
            float scattering, float massKg, float hardness, params Mode[] modes)
        {
            modes.CopyTo(AllModes, (int)kind * ModesPerMaterial);
            var acoustics = new KlangSurfaceAcoustics
            {
                Absorption1k = absorption1k, Absorption4k = absorption4k,
                TransmissionLossDb1k = loss1k, TransmissionLossDb4k = loss4k, Scattering = scattering,
            };
            return new KlangMaterialPreset(kind, acoustics, massKg, hardness);
        }

        private static Mode M(float hz, float gain, float t60) => new Mode { frequencyHz = hz, relativeGain = gain, t60Seconds = t60 };
    }
}
