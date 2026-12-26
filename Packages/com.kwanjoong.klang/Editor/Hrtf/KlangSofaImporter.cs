#nullable enable
using System;
using System.Collections.Generic;
using System.IO;
using Klang.Native;
using UnityEditor;
using UnityEditor.AssetImporters;
using UnityEngine;

namespace Klang.Editor.Hrtf
{
    /// <summary>
    /// Imports a measured head, a SOFA file of the convention SimpleFreeFieldHRIR, as the asset that
    /// <see cref="KlangEngine.SetHead(TextAsset)"/> takes. The asset has one small table for each sample rate and order, so that
    /// it fits whatever device the player has. The SOFA file itself does not get into a build.
    /// </summary>
    [ScriptedImporter(1, "sofa")]
    public sealed class KlangSofaImporter : ScriptedImporter
    {
        public enum FilterLength { Short = 64, Normal = 128, Long = 256 }

        internal const int MostRates = 8;

        [Tooltip("Longer filters follow the measurements more closely in the bass and cost more time. Counted in samples at 48 kHz")]
        public FilterLength filterLength = FilterLength.Normal;
        [Tooltip("Devices of players run at one of these. On any other the built-in head is heard")]
        public int[] sampleRates = { 44100, 48000 };

        public override void OnImportAsset(AssetImportContext ctx)
        {
            ctx.DependsOnCustomDependency(KlangBakeTool.Dependency);
            var rates = new SortedSet<int>(sampleRates);
            if (rates.Count == 0 || rates.Count > MostRates || rates.Min < 22050 || rates.Max > 192000)
            {
                ctx.LogImportError("A head needs 1 to " + MostRates + " sample rates between 22050 and 192000 Hz.");
                return;
            }

            string source = FileUtil.GetPhysicalPath(ctx.assetPath), table = FileUtil.GetUniqueTempPathInProject() + ".klhr";
            using var tables = new MemoryStream();
            try
            {
                foreach (int rate in rates)
                {
                    for (int order = 1; order <= KlangAbi.KLANG_MAX_SOUNDFIELD_ORDER; order++)
                    {
                        if (!KlangBakeTool.Run(Arguments(Path.GetFullPath(source), Path.GetFullPath(table), rate, order), out string message))
                        {
                            ctx.LogImportError(message);
                            return;
                        }

                        byte[] bytes = File.ReadAllBytes(table);
                        tables.Write(bytes, 0, bytes.Length);
                    }
                }
            }
            finally
            {
                File.Delete(table);
            }

            KlangHeadAsset.Add(ctx, tables.ToArray());
        }

        private string[] Arguments(string source, string table, int rate, int order)
        {
            // As long in time at every rate, in steps of 16 and as far as a table goes.
            int taps = Mathf.Min((int)KlangAbi.KLANG_MAX_HRTF_TAPS, Mathf.CeilToInt((int)filterLength * (rate / 48000f) / 16f) * 16);
            return new[] { "hrtf", source, table, "--rate", rate.ToString(), "--order", order.ToString(), "--taps", taps.ToString() };
        }
    }
}
