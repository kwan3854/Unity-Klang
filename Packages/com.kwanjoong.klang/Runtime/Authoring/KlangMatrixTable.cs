#nullable enable
using System;
using System.Runtime.CompilerServices;
using System.Runtime.InteropServices;
using UnityEngine;
using Mode = Klang.Authoring.KlangModalSynthNode.Mode;

namespace Klang.Authoring
{
    /// <summary>Where a matrix entry came from, best first.</summary>
    public enum KlangMatrixSource : byte
    {
        /// <summary>Nobody authored this pair: the procedural default.</summary>
        PairDefault = 0,
        /// <summary>The Dry cell of the pair, plus the procedural sound of the modifier.</summary>
        DryCell = 1,
        /// <summary>A cell authored for exactly this pair and modifier.</summary>
        ExactCell = 2,
    }

    /// <summary>Everything one contact needs: three layers and their tuning. 88 bytes, blittable, no padding.</summary>
    [StructLayout(LayoutKind.Sequential)]
    public struct KlangMatrixEntry
    {
        public KlangMaterialKind Striker, Target;
        public KlangSurfaceModifier Modifier;
        public KlangMatrixSource Source;
        /// <summary>Never 0. The base of the random variant choice.</summary>
        public uint Seed;
        /// <summary>Clip variants of each layer. Empty: filtered impulse, no sample tail, procedural surface.</summary>
        public KlangSlice Transients, Tails, Surface;
        /// <summary>Always filled: the authored modes, or the 8 built-in modes of the target.</summary>
        public KlangSlice Modes;
        /// <summary>The native patch (0x100 + target) while the modes are built in, otherwise 0.</summary>
        public int BuiltInPatch;
        public float TransientGain, BodyGain, SurfaceGain;
        public float StrikerHardness, ReferenceMassKg;
        public float SizeScale, DampingScale, Brightness;
        public float MinSpeed;
        public float Roughness, Tension;
    }

    /// <summary>
    /// The fixed table of SPEC_02: 6 modifiers x 16 strikers x 16 targets. A lookup is one array read; it never allocates,
    /// fails or returns an empty entry.
    /// </summary>
    public sealed class KlangMatrixTable
    {
        public const int Materials = 16, Modifiers = 6, Length = Modifiers * Materials * Materials;
        /// <summary>From this wetness up a contact counts as wet, whatever its surface is tagged as.</summary>
        public const float WetThreshold = 0.2f;

        private readonly KlangMatrixEntry[] _entries;
        private readonly int[] _links;
        private readonly Mode[] _modes;
        private readonly AudioClip?[] _clips;

        internal KlangMatrixTable(KlangMatrixEntry[] entries, int[] links, Mode[] modes, AudioClip?[] clips)
        {
            _entries = entries; _links = links; _modes = modes; _clips = clips;
        }

        /// <summary><c>(modifier * 16 + striker) * 16 + target</c>: ordered, a mallet on a pot is not a pot on a mallet.</summary>
        [MethodImpl(MethodImplOptions.AggressiveInlining)]
        public static int Index(KlangMaterialKind striker, KlangMaterialKind target, KlangSurfaceModifier modifier)
            => ((int)modifier * Materials + (int)striker) * Materials + (int)target;

        public static bool IsValid(KlangMaterialKind striker, KlangMaterialKind target, KlangSurfaceModifier modifier)
            => (int)striker < Materials && (int)target < Materials && (int)modifier < Modifiers;

        public ReadOnlySpan<KlangMatrixEntry> Entries => _entries;

        /// <summary>An unknown material reads StoneConcrete and an unknown modifier reads Dry, like an untagged collider.</summary>
        [MethodImpl(MethodImplOptions.AggressiveInlining)]
        public ref readonly KlangMatrixEntry Get(KlangMaterialKind striker, KlangMaterialKind target, KlangSurfaceModifier modifier = KlangSurfaceModifier.Dry)
        {
            if ((int)striker >= Materials) striker = KlangMaterialKind.StoneConcrete;
            if ((int)target >= Materials) target = KlangMaterialKind.StoneConcrete;
            if ((int)modifier >= Modifiers) modifier = KlangSurfaceModifier.Dry;
            return ref _entries[Index(striker, target, modifier)];
        }

        /// <summary>The entry of a contact, with the wetness rule applied.</summary>
        public ref readonly KlangMatrixEntry Get(in KlangImpact impact)
            => ref Get(impact.Striker, impact.Target, impact.Wetness >= WetThreshold ? KlangSurfaceModifier.Wet : impact.Modifier);

        /// <summary>The clip rows of a layer; read them with <see cref="Clip"/>.</summary>
        public ReadOnlySpan<int> ClipRows(in KlangSlice layer) => new ReadOnlySpan<int>(_links, layer.First, layer.Count);
        public ReadOnlySpan<Mode> Modes(in KlangSlice modes) => new ReadOnlySpan<Mode>(_modes, modes.First, modes.Count);
        public AudioClip? Clip(int row) => (uint)row < (uint)_clips.Length ? _clips[row] : null;

        /// <summary>Fills all 1,536 entries. Null gives the pure procedural table.</summary>
        internal static KlangMatrixEntry[] Compile(KlangMaterialMatrixSO? matrix, KlangTableBuilder tables)
        {
            var authored = new KlangMaterialMatrixSO.Cell?[Length];
            if (matrix != null)
            {
                foreach (KlangMaterialMatrixSO.Cell? cell in matrix.cells)
                    if (cell != null && IsValid(cell.striker, cell.target, cell.modifier)) authored[Index(cell.striker, cell.target, cell.modifier)] ??= cell;
            }

            var builtIn = new KlangSlice[Materials];
            for (int i = 0; i < Materials; i++) builtIn[i] = tables.AddModes(KlangMaterialPresets.Modes((KlangMaterialKind)i));

            uint salt = matrix == null ? 0u : unchecked((uint)(matrix.Id.Value ^ (matrix.Id.Value >> 32)));
            var procedural = new KlangMaterialMatrixSO.Cell();
            var entries = new KlangMatrixEntry[Length];
            for (int index = 0; index < Length; index++)
            {
                int pair = index % (Materials * Materials);
                KlangMaterialMatrixSO.Cell? exact = authored[index];
                KlangMatrixEntry entry;
                if (exact != null || index == pair)
                {
                    entry = Layers(exact ?? procedural, (KlangMaterialKind)(pair / Materials), (KlangMaterialKind)(pair % Materials), builtIn, tables);
                    entry.Source = exact != null ? KlangMatrixSource.ExactCell : KlangMatrixSource.PairDefault;
                }
                else
                {
                    entry = entries[pair];
                    entry.Surface = default;
                    if (entry.Source == KlangMatrixSource.ExactCell) entry.Source = KlangMatrixSource.DryCell;
                }

                entry.Modifier = (KlangSurfaceModifier)(index / (Materials * Materials));
                entry.Seed = unchecked((salt ^ (uint)index) * 2654435761u) | 1u;
                entries[index] = entry;
            }

            return entries;
        }

        private static KlangMatrixEntry Layers(KlangMaterialMatrixSO.Cell cell, KlangMaterialKind striker, KlangMaterialKind target, KlangSlice[] builtIn, KlangTableBuilder tables)
        {
            bool custom = cell.modes.Count > 0;
            return new KlangMatrixEntry
            {
                Striker = striker, Target = target,
                Transients = tables.AddClips(cell.transients), Tails = tables.AddClips(cell.tails), Surface = tables.AddClips(cell.surface),
                Modes = custom ? tables.AddModes(cell.modes) : builtIn[(int)target],
                BuiltInPatch = custom ? 0 : KlangMaterialPresets.BuiltInPatchBase + (int)target,
                TransientGain = KlangUnits.Gain(cell.layerGainDb.x), BodyGain = KlangUnits.Gain(cell.layerGainDb.y), SurfaceGain = KlangUnits.Gain(cell.layerGainDb.z),
                StrikerHardness = KlangMaterialPresets.Get(striker).Hardness, ReferenceMassKg = KlangMaterialPresets.Get(target).ReferenceMassKg,
                SizeScale = KlangUnits.Clamp(cell.sizeScale, 0.1f, 10f, 1f), DampingScale = KlangUnits.Clamp(cell.dampingScale, 0.1f, 10f, 1f),
                Brightness = KlangUnits.Clamp(cell.brightness, 0.1f, 10f, 1f), MinSpeed = KlangUnits.Clamp(cell.minSpeed, 0f, 100f, 0.15f),
                Roughness = KlangUnits.Clamp(cell.roughness, 0f, 1f, 0.5f), Tension = KlangUnits.Clamp(cell.tension, 0f, 1f, 0.3f),
            };
        }
    }
}
