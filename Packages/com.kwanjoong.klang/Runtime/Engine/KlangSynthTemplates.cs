#nullable enable
using Klang.Authoring;
using Klang.Native;
using UnityEngine;

namespace Klang
{
    /// <summary>Turns authored synth nodes into the structs of the ABI, and holds the two SPEC_02 columns playback needs.</summary>
    internal static class KlangSynthTemplates
    {
        /// <summary>Speed of a normalized velocity of 1 (SPEC_02: v = speed / 6).</summary>
        internal const float FullSpeed = 6f;

        /// <summary>SPEC_02 "kg ref": the target mass at which the material's modes are in tune.</summary>
        internal static readonly float[] ReferenceMass = { 1.2f, 1.5f, 2.4f, 0.85f, 0.32f, 8f, 0.42f, 0.55f, 1.8f, 0.2f, 12f, 30f, 0.35f, 0.1f, 0.4f, 1f };
        internal static readonly float[] Hardness = { 0.44f, 0.78f, 0.6f, 0.9f, 0.83f, 0.98f, 0.71f, 0.16f, 0.31f, 0.06f, 0.72f, 0.94f, 0.96f, 0.12f, 0.53f, 0.1f };

        internal static KlangModalData Modal(KlangModalSynthNode node, int customPatch) => new KlangModalData
        {
            CustomPatch = customPatch,
            Patch = BuiltInPatch(node.target),
            Trigger = new NativeModalTrigger
            {
                striker_material = (uint)node.striker, target_material = (uint)node.target, mass_kg = ReferenceMass[(int)node.target & 15],
                hardness = Mathf.Clamp01(node.hardness), strike_position = Mathf.Clamp01(node.strikePosition),
                size_scale = Mathf.Max(0.1f, node.sizeScale), damping_scale = Mathf.Max(0.1f, node.dampingScale),
                brightness = Mathf.Max(0.1f, node.brightness), gain = 1f,
            },
        };

        internal static ulong BuiltInPatch(KlangMaterialKind material) => KlangAbi.KLANG_SYNTH_BUILTIN_BASE + (ulong)material;

        internal static NativeContinuousSynthParams Continuous(KlangContinuousSynthNode node) => new NativeContinuousSynthParams
        {
            model = (uint)node.model, body_material = (uint)node.body, surface_material = (uint)node.surface,
            roughness = Mathf.Clamp01(node.roughness), tension = Mathf.Clamp01(node.tension), turbulence = Mathf.Clamp01(node.turbulence),
            flow_rate_lps = Mathf.Max(0f, node.flowLitresPerSecond), nozzle_pressure_kpa = Mathf.Max(0f, node.nozzlePressureKpa),
            pitch_hz = Mathf.Max(0f, node.pitchHz), syllable_rate_hz = Mathf.Max(0f, node.syllablesPerSecond),
            formant_shift = Mathf.Max(0.1f, node.formantShift), breathiness = Mathf.Clamp01(node.breathiness),
            slide_speed_mps = 0.5f, normal_force_n = 10f, smoothing_ms = 10f, gain = 1f,
        };

        /// <summary>A custom modal body. Mode gains are relative; extra modes beyond the ABI limit are dropped.</summary>
        internal static unsafe NativeSynthPatchDesc Patch(System.Collections.Generic.List<KlangModalSynthNode.Mode> modes, KlangMaterialKind material)
        {
            var desc = new NativeSynthPatchDesc
            {
                struct_size = (uint)sizeof(NativeSynthPatchDesc), base_material = (uint)material, contact_ms = 1f, noise_gain = 0.2f,
                mode_count = (uint)Mathf.Min(modes.Count, (int)KlangAbi.KLANG_MAX_MODES), reference_mass_kg = ReferenceMass[(int)material & 15], body_gain = 1f,
            };
            for (int i = 0; i < desc.mode_count; i++)
            {
                desc.freq_hz[i] = Mathf.Clamp(modes[i].frequencyHz, 20f, 20000f);
                desc.gain[i] = Mathf.Clamp(modes[i].relativeGain, 0f, 4f);
                desc.t60_s[i] = Mathf.Clamp(modes[i].t60Seconds, 0.005f, 20f);
            }

            return desc;
        }
    }
}
