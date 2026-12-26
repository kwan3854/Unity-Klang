#nullable enable
using Klang.Authoring;
using Klang.Native;
using UnityEngine;

namespace Klang
{
    /// <summary>Turns compiled synth nodes into the structs of the ABI.</summary>
    internal static class KlangSynthTemplates
    {
        /// <summary>Speed of a normalized velocity of 1 (SPEC_02: v = speed / 6).</summary>
        internal const float FullSpeed = 6f;

        internal static KlangModalData Modal(in KlangCompiledModal node, int customPatch) => new KlangModalData
        {
            CustomPatch = customPatch,
            Patch = BuiltInPatch((KlangMaterialKind)node.Target),
            Trigger = new NativeModalTrigger
            {
                striker_material = (uint)node.Striker, target_material = (uint)node.Target,
                mass_kg = KlangMaterialPresets.Get((KlangMaterialKind)node.Target).ReferenceMassKg,
                hardness = node.StrikerHardness, strike_position = node.StrikePosition,
                size_scale = node.SizeScale, damping_scale = node.DampingScale, brightness = node.Brightness, gain = 1f,
            },
        };

        internal static ulong BuiltInPatch(KlangMaterialKind material) => KlangAbi.KLANG_SYNTH_BUILTIN_BASE + (ulong)material;

        internal static NativeContinuousSynthParams Continuous(in KlangCompiledContinuous node) => new NativeContinuousSynthParams
        {
            model = (uint)node.Model, body_material = (uint)node.Body, surface_material = (uint)node.Surface,
            roughness = node.Roughness, tension = node.Tension, turbulence = node.Turbulence,
            flow_rate_lps = node.FlowLitresPerSecond, nozzle_pressure_kpa = node.NozzlePressureKpa,
            pitch_hz = node.PitchHz, syllable_rate_hz = node.SyllablesPerSecond, formant_shift = node.FormantShift, breathiness = node.Breathiness,
            slide_speed_mps = 0.5f, normal_force_n = 10f, smoothing_ms = 10f, gain = 1f,
        };

        /// <summary>A custom modal body. Mode gains are relative.</summary>
        internal static unsafe NativeSynthPatchDesc Patch(KlangModalSynthNode.Mode[] modes, KlangMaterialKind material)
        {
            var desc = new NativeSynthPatchDesc
            {
                struct_size = (uint)sizeof(NativeSynthPatchDesc), base_material = (uint)material, contact_ms = 1f, noise_gain = 0.2f,
                mode_count = (uint)Mathf.Min(modes.Length, (int)KlangAbi.KLANG_MAX_MODES),
                reference_mass_kg = KlangMaterialPresets.Get(material).ReferenceMassKg, body_gain = 1f,
            };
            for (int i = 0; i < desc.mode_count; i++)
            {
                desc.freq_hz[i] = modes[i].frequencyHz;
                desc.gain[i] = modes[i].relativeGain;
                desc.t60_s[i] = modes[i].t60Seconds;
            }

            return desc;
        }
    }
}
