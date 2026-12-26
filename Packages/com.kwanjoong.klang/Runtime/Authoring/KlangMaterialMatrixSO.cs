#nullable enable
using System;
using System.Collections.Generic;
using UnityEngine;

namespace Klang.Authoring
{
    /// <summary>
    /// Striker x target x surface modifier, ordered: mallet on pot is not pot on mallet. Only authored cells are stored.
    /// At load it becomes the fixed 1,536-entry table of SPEC_02: exact cell, then the Dry cell plus the procedural
    /// modifier, then the procedural default of the pair. So an empty matrix already makes a sound for every pair.
    /// </summary>
    [CreateAssetMenu(menuName = "Klang/Material Matrix", fileName = "KlangMaterialMatrix")]
    public sealed class KlangMaterialMatrixSO : KlangAssetSO
    {
        [Serializable] public sealed class Cell
        {
            public KlangMaterialKind striker, target;
            public KlangSurfaceModifier modifier = KlangSurfaceModifier.Dry;

            [Header("Layers: transient, body, surface")]
            [Tooltip("Empty: filtered impulse")] public List<AudioClip?> transients = new List<AudioClip?>();
            [Tooltip("Empty: the target's 8 built-in modes. Up to 16")] public List<KlangModalSynthNode.Mode> modes = new List<KlangModalSynthNode.Mode>();
            [Tooltip("Optional sample tail under the modes")] public List<AudioClip?> tails = new List<AudioClip?>();
            [Tooltip("Empty: procedural splash, grit, crunch, rustle or puff")] public List<AudioClip?> surface = new List<AudioClip?>();
            public Vector3 layerGainDb;

            [Header("Tuning, 1 is unchanged")] [Min(0.1f)] public float sizeScale = 1f;
            [Min(0.1f)] public float dampingScale = 1f, brightness = 1f;
            [Min(0f), Tooltip("m/s; slower contacts are silent")] public float minSpeed = 0.15f;
            [Header("Scrape")] [Range(0f, 1f)] public float roughness = 0.5f, tension = 0.3f;
        }

        public KlangBusKind bus = KlangBusKind.Foley;
        [Range(1, 64)] public int maxInstances = 16;
        public List<Cell> cells = new List<Cell>();

        [NonSerialized] private KlangMatrixTable? _table;

        /// <summary>
        /// The 1,536 resolved entries. The first read after a change builds them and allocates; every other read is free.
        /// Call <see cref="KlangAssetSO.Invalidate"/> after changing cells from code.
        /// </summary>
        public KlangMatrixTable Table => _table ??= Build();

        /// <summary>The authored cell of exactly this pair and modifier, or null. For editing; the runtime reads <see cref="Table"/>.</summary>
        public Cell? FindCell(KlangMaterialKind striker, KlangMaterialKind target, KlangSurfaceModifier modifier = KlangSurfaceModifier.Dry)
        {
            foreach (Cell? cell in cells)
                if (cell != null && cell.striker == striker && cell.target == target && cell.modifier == modifier) return cell;
            return null;
        }

        /// <summary>Returns the authored cell, or adds one that sounds like the procedural default.</summary>
        public Cell GetOrAddCell(KlangMaterialKind striker, KlangMaterialKind target, KlangSurfaceModifier modifier = KlangSurfaceModifier.Dry)
        {
            Cell? cell = FindCell(striker, target, modifier);
            if (cell != null) return cell;
            cell = new Cell { striker = striker, target = target, modifier = modifier };
            cells.Add(cell);
            Invalidate();
            return cell;
        }

        public override void Invalidate()
        {
            base.Invalidate();
            _table = null;
        }

        public override bool Canonicalize()
        {
            bool renamed = base.Canonicalize();
            return Sort(cells, static (a, b) => Order(a) - Order(b)) || renamed;
        }

        private static int Order(Cell? cell) => cell == null ? int.MaxValue : KlangMatrixTable.Index(cell.striker, cell.target, cell.modifier);

        private KlangMatrixTable Build()
        {
            var tables = new KlangTableBuilder();
            KlangMatrixEntry[] entries = KlangMatrixTable.Compile(this, tables);
            return new KlangMatrixTable(entries, tables.Links.ToArray(), tables.Modes.ToArray(), tables.Clips.ToArray());
        }

        protected override void CollectIssues(KlangReport report)
        {
            var seen = new Dictionary<int, int>();
            for (int i = 0; i < cells.Count; i++)
            {
                Cell? cell = cells[i];
                if (cell == null) { report.Error(KlangIssueCode.MissingReference, "cells[" + i + "]", "the cell is empty"); continue; }
                string at = "cells[" + cell.striker + " x " + cell.target + " " + cell.modifier + "]";
                if (!KlangMatrixTable.IsValid(cell.striker, cell.target, cell.modifier))
                {
                    report.Error(KlangIssueCode.OutOfRange, at, "unknown material or modifier");
                    continue;
                }

                int index = KlangMatrixTable.Index(cell.striker, cell.target, cell.modifier);
                if (seen.TryGetValue(index, out int first)) report.Error(KlangIssueCode.DuplicateEntry, at, "cells " + first + " and " + i + " describe the same contact; only the first is used");
                else seen.Add(index, i);

                Clips(cell.transients, at + ".transients", report);
                Clips(cell.tails, at + ".tails", report);
                Clips(cell.surface, at + ".surface", report);
                KlangEventRules.Modes(cell.modes, at + ".modes", report);
                for (int axis = 0; axis < 3; axis++) report.Range(at + ".layerGainDb", cell.layerGainDb[axis], -80f, 12f);
                report.Range(at + ".sizeScale", cell.sizeScale, 0.1f, 10f);
                report.Range(at + ".dampingScale", cell.dampingScale, 0.1f, 10f);
                report.Range(at + ".brightness", cell.brightness, 0.1f, 10f);
                report.Range(at + ".minSpeed", cell.minSpeed, 0f, 100f);
                report.Range(at + ".roughness", cell.roughness, 0f, 1f);
                report.Range(at + ".tension", cell.tension, 0f, 1f);
            }

            report.Range("maxInstances", maxInstances, 1, 64);
        }

        private static void Clips(List<AudioClip?> clips, string field, KlangReport report)
        {
            for (int i = 0; i < clips.Count; i++)
                if (clips[i] == null) report.Error(KlangIssueCode.MissingClip, field + "[" + i + "]", "the clip is missing");
        }
    }
}
