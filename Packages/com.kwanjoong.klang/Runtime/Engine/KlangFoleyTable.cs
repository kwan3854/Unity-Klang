#nullable enable
using System;
using System.Collections.Generic;
using Klang.Authoring;
using UnityEngine;

namespace Klang
{
    internal struct KlangFoleyCell
    {
        internal int FirstTransient, TransientCount, FirstTail, TailCount, FirstSurface, SurfaceCount; // into Clips
        internal int CustomPatch;
        internal ulong Patch;
        internal Vector3 LayerGainDb;
        internal float SizeScale, DampingScale, Brightness, MinSpeed, Roughness, Tension;
    }

    /// <summary>
    /// The 16 x 16 x 6 material table of SPEC_02. A lookup resolves in fixed time: the exact cell, else the Dry cell with the
    /// procedural modifier, else the built-in body of the target. An empty matrix therefore still sounds for every pair.
    /// </summary>
    internal sealed class KlangFoleyTable
    {
        internal const int Materials = 16, Modifiers = 6, Size = Modifiers * Materials * Materials;

        private readonly short[] _cells = new short[Size];
        internal KlangFoleyCell[] Cells;
        internal int[] Clips = Array.Empty<int>();
        internal KlangBusKind Bus = KlangBusKind.Foley;
        internal int MaxInstances = 16;

        internal KlangFoleyTable(KlangMaterialMatrixSO? matrix, KlangClipStore clips, KlangEventCompiler compiler)
        {
            var cells = new List<KlangFoleyCell>
            {
                // Cell 0 is the default of every pair that nobody authored.
                new KlangFoleyCell { CustomPatch = -1, SizeScale = 1f, DampingScale = 1f, Brightness = 1f, MinSpeed = 0.15f, Roughness = 0.5f, Tension = 0.3f },
            };
            var used = new List<int>();
            if (matrix != null)
            {
                Bus = matrix.bus;
                MaxInstances = Math.Max(1, matrix.maxInstances);
                foreach (KlangMaterialMatrixSO.Cell authored in matrix.cells)
                {
                    if (!IsValid(authored.striker, authored.target, authored.modifier)) continue;
                    var cell = new KlangFoleyCell
                    {
                        LayerGainDb = authored.layerGainDb, SizeScale = Mathf.Max(0.1f, authored.sizeScale), DampingScale = Mathf.Max(0.1f, authored.dampingScale),
                        Brightness = Mathf.Max(0.1f, authored.brightness), MinSpeed = Mathf.Max(0f, authored.minSpeed),
                        Roughness = Mathf.Clamp01(authored.roughness), Tension = Mathf.Clamp01(authored.tension),
                        CustomPatch = compiler.AddPatch(authored.modes, authored.target),
                    };
                    (cell.FirstTransient, cell.TransientCount) = AddClips(authored.transients, clips, used);
                    (cell.FirstTail, cell.TailCount) = AddClips(authored.tails, clips, used);
                    (cell.FirstSurface, cell.SurfaceCount) = AddClips(authored.surface, clips, used);
                    _cells[Index(authored.striker, authored.target, authored.modifier)] = (short)cells.Count;
                    cells.Add(cell);
                }
            }

            Cells = cells.ToArray();
            Clips = used.ToArray();
        }

        private static (int first, int count) AddClips(List<AudioClip?> authored, KlangClipStore clips, List<int> used)
        {
            int first = used.Count;
            foreach (AudioClip? clip in authored) if (clip != null) used.Add(clips.Add(clip));
            return (first, used.Count - first);
        }

        internal static bool IsValid(KlangMaterialKind striker, KlangMaterialKind target, KlangSurfaceModifier modifier)
            => (int)striker < Materials && (int)target < Materials && (int)modifier < Modifiers;

        internal static int Index(KlangMaterialKind striker, KlangMaterialKind target, KlangSurfaceModifier modifier)
            => ((int)modifier * Materials + (int)striker) * Materials + (int)target;

        internal ref readonly KlangFoleyCell Resolve(KlangMaterialKind striker, KlangMaterialKind target, KlangSurfaceModifier modifier)
        {
            short cell = _cells[Index(striker, target, modifier)];
            if (cell == 0) cell = _cells[Index(striker, target, KlangSurfaceModifier.Dry)];
            return ref Cells[cell];
        }
    }
}
