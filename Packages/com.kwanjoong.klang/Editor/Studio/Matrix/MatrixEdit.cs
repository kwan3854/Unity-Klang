#nullable enable
using System.Collections.Generic;
using Klang.Authoring;
using UnityEngine;

namespace Klang.Editor.Studio
{
    /// <summary>One place in the matrix: what hits what, and what lies in between.</summary>
    internal readonly struct MatrixKey
    {
        public readonly KlangMaterialKind Striker, Target;
        public readonly KlangSurfaceModifier Modifier;
        public MatrixKey(KlangMaterialKind striker, KlangMaterialKind target, KlangSurfaceModifier modifier) { Striker = striker; Target = target; Modifier = modifier; }
        public MatrixKey Mirrored => new MatrixKey(Target, Striker, Modifier);
        public MatrixKey Dry => new MatrixKey(Striker, Target, KlangSurfaceModifier.Dry);
        public string Title => Striker + " × " + Target;
    }

    /// <summary>Cell edits. Only authored cells are stored, so a cell is created the first time something in it changes.</summary>
    internal static class MatrixEdit
    {
        public const int MaxModes = 16;
        private static KlangMaterialMatrixSO.Cell? s_copied;

        public static bool HasCopy => s_copied != null;

        public static int IndexOf(KlangMaterialMatrixSO? matrix, in MatrixKey key)
        {
            if (matrix == null) return -1;
            for (int i = 0; i < matrix.cells.Count; i++)
                if (matrix.cells[i].striker == key.Striker && matrix.cells[i].target == key.Target && matrix.cells[i].modifier == key.Modifier) return i;
            return -1;
        }

        public static KlangMaterialMatrixSO.Cell? Find(KlangMaterialMatrixSO? matrix, in MatrixKey key) => IndexOf(matrix, key) is int i && i >= 0 ? matrix!.cells[i] : null;

        /// <summary>
        /// Creates the cell. It starts as what is heard now: a copy of the Dry cell when there is one, otherwise the
        /// built-in modes, so authoring a cell never changes its sound by itself.
        /// </summary>
        public static KlangMaterialMatrixSO.Cell Author(KlangMaterialMatrixSO matrix, MatrixKey key)
        {
            if (Find(matrix, key) is { } existing) return existing;
            KlangMaterialMatrixSO.Cell cell = Find(matrix, key.Dry) is { } dry ? Clone(dry) : new KlangMaterialMatrixSO.Cell();
            if (cell.modes.Count == 0) cell.modes.AddRange(PreviewMaterial.Of(key.Target).Modes);
            Put(matrix, key, cell, "Author Cell");
            return cell;
        }

        public static void Remove(KlangMaterialMatrixSO matrix, MatrixKey key)
        {
            int index = IndexOf(matrix, key);
            if (index >= 0) EventGraph.Edit(matrix, "Reset Cell", () => matrix.cells.RemoveAt(index));
        }

        public static bool Copy(KlangMaterialMatrixSO? matrix, in MatrixKey key)
        {
            // An untouched cell can be copied too: it carries its built-in modes.
            KlangMaterialMatrixSO.Cell cell = PreviewEngine.Resolve(matrix, key.Striker, key.Target, key.Modifier) is { } found ? Clone(found) : new KlangMaterialMatrixSO.Cell();
            if (cell.modes.Count == 0) cell.modes.AddRange(PreviewMaterial.Of(key.Target).Modes);
            s_copied = cell;
            return true;
        }

        public static bool Paste(KlangMaterialMatrixSO? matrix, MatrixKey key)
        {
            if (matrix == null || s_copied == null) return false;
            Put(matrix, key, Clone(s_copied), "Paste Cell");
            return true;
        }

        /// <summary>Copies a cell to the pair with the roles swapped. The table is ordered, so this is never automatic.</summary>
        public static bool Mirror(KlangMaterialMatrixSO? matrix, MatrixKey key)
        {
            if (matrix == null || key.Striker == key.Target || !(Find(matrix, key) is { } cell)) return false;
            Put(matrix, key.Mirrored, Clone(cell), "Mirror Cell");
            return true;
        }

        public static int CountDry(KlangMaterialMatrixSO? matrix)
        {
            if (matrix == null) return 0;
            var pairs = new HashSet<int>();
            foreach (KlangMaterialMatrixSO.Cell cell in matrix.cells) if (cell.modifier == KlangSurfaceModifier.Dry) pairs.Add((int)cell.striker * PreviewMaterial.Count + (int)cell.target);
            return pairs.Count;
        }

        public static int ClipCount(KlangMaterialMatrixSO.Cell cell) => cell.transients.Count + cell.tails.Count + cell.surface.Count;

        private static void Put(KlangMaterialMatrixSO matrix, MatrixKey key, KlangMaterialMatrixSO.Cell cell, string undo) => EventGraph.Edit(matrix, undo, () =>
        {
            cell.striker = key.Striker; cell.target = key.Target; cell.modifier = key.Modifier;
            int index = IndexOf(matrix, key);
            if (index >= 0) matrix.cells[index] = cell; else matrix.cells.Add(cell);
        });

        private static KlangMaterialMatrixSO.Cell Clone(KlangMaterialMatrixSO.Cell cell) => JsonUtility.FromJson<KlangMaterialMatrixSO.Cell>(JsonUtility.ToJson(cell));
    }

    /// <summary>
    /// How bright a cell sounds: the energy-weighted centre of its modes after the contact pulse, from the same formulas
    /// as the modal preview. It is computed, not measured, so all 256 cells are ready at once. Clips are not included.
    /// </summary>
    internal static class MatrixTone
    {
        public const float DullHz = 90f, BrightHz = 3200f;

        public static float CentroidHz(KlangMaterialMatrixSO? matrix, in MatrixKey key, float velocity01 = 0.53f)
        {
            KlangMaterialMatrixSO.Cell? cell = PreviewEngine.Resolve(matrix, key.Striker, key.Target, key.Modifier);
            float hard = Mathf.Sqrt(PreviewMaterial.Of(key.Striker).Hardness * PreviewMaterial.Of(key.Target).Hardness);
            float b = Mathf.Clamp01((0.25f + 0.75f * Mathf.Sqrt(velocity01)) * hard * (cell?.brightness ?? 1f));
            float cutoff = 1f / (0.0001f * Mathf.Pow(80f, 1f - b)), size = Mathf.Max(0.1f, cell?.sizeScale ?? 1f);
            double energy = 0.0, weighted = 0.0;
            IReadOnlyList<KlangModalSynthNode.Mode> modes = PreviewMaterial.ModesOrDefault(cell?.modes, key.Target);
            for (int i = 0; i < modes.Count; i++)
            {
                float hz = modes[i].frequencyHz / size, gain = modes[i].relativeGain * Mathf.Pow(0.25f + 0.75f * b, i / (float)Mathf.Max(1, modes.Count - 1));
                double e = gain * gain * Mathf.Max(0.005f, modes[i].t60Seconds) / (1.0 + hz * hz / (cutoff * cutoff));
                Add(hz, e);
            }
            // The surface layer is short but broad: it counts with its weight in SPEC_02.
            (float surfaceHz, float share) = key.Modifier switch
            {
                KlangSurfaceModifier.Wet => (900f, 0.10f), KlangSurfaceModifier.Gravel => (3600f, 0.26f), KlangSurfaceModifier.Snow => (620f, 0.21f),
                KlangSurfaceModifier.Grass => (2300f, 0.17f), KlangSurfaceModifier.Dust => (950f, 0.11f), _ => (0f, 0f),
            };
            if (share > 0f) Add(surfaceHz, energy * share);
            return energy > 0.0 ? (float)(weighted / energy) : DullHz;

            void Add(float hz, double e) { energy += e; weighted += e * hz; }
        }

        /// <summary>0 is dull, 1 is bright, on a logarithmic scale.</summary>
        public static float Normalize(float hz) => Mathf.Clamp01(Mathf.Log(Mathf.Max(1f, hz) / DullHz) / Mathf.Log(BrightHz / DullHz));
    }
}
