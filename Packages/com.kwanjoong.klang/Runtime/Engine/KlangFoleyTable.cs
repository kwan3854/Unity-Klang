#nullable enable
using System;
using Klang.Authoring;

namespace Klang
{
    /// <summary>
    /// The 16 x 16 x 6 material table of SPEC_02 as the compiler resolved it: the exact cell, else the Dry cell with the
    /// procedural modifier, else the built-in body of the target. Here it only gets the ids of the native engine.
    /// </summary>
    internal sealed class KlangFoleyTable
    {
        internal readonly KlangBusKind Bus;
        internal readonly int MaxInstances;
        internal ref readonly KlangBankInfo Limits => ref _bank._info[0];
        private readonly KlangCompiledBank _bank;
        private readonly int[] _clipOfRow;
        /// <summary>Per entry: the custom body in the list of the event compiler, or -1 for the body of the target.</summary>
        internal readonly int[] CustomPatches = new int[KlangMatrixTable.Length];
        internal readonly ulong[] Patches = new ulong[KlangMatrixTable.Length];

        internal KlangFoleyTable(KlangCompiledBank bank, KlangClipStore clips, KlangEventCompiler compiler)
        {
            _bank = bank;
            _clipOfRow = clips.AddAll(bank);
            Bus = bank.FoleyBus;
            MaxInstances = Math.Max(1, bank.FoleyMaxInstances);
            ReadOnlySpan<KlangMatrixEntry> entries = bank.Materials.Entries;
            for (int i = 0; i < entries.Length; i++) CustomPatches[i] = compiler.AddPatch(bank, entries[i].BuiltInPatch, entries[i].Modes, entries[i].Target);
        }

        internal ref readonly KlangMatrixEntry Resolve(KlangMaterialKind striker, KlangMaterialKind target, KlangSurfaceModifier modifier, out ulong patch)
        {
            patch = Patches[KlangMatrixTable.Index(striker, target, modifier)];
            return ref _bank.Materials.Get(striker, target, modifier);
        }

        /// <summary>One variant of a layer, as an index into the clip store.</summary>
        internal int Clip(in KlangSlice layer, int variant) => _clipOfRow[_bank.Materials.ClipRows(layer)[variant]];
    }
}
