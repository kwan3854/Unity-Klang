#nullable enable
using System.Collections.Generic;
using Klang.Authoring;

namespace Klang.Editor.Baking
{
    /// <summary>The checks behind <c>KlangCli validate</c>, a bake and a player build.</summary>
    public static class KlangProjectValidator
    {
        /// <summary>
        /// Checks one asset: its own rules, then a trial export, which finds what the rules cannot know, such as a value that is
        /// not a number in any field or a reference to a deleted file.
        /// </summary>
        public static bool Validate(KlangAssetSO asset, KlangReport report) => Validate(asset, report, out _);

        internal static bool Validate(KlangAssetSO asset, KlangReport report, out string json)
        {
            int before = report.ErrorCount;
            asset.Validate(report);
            json = "";
            if (report.ErrorCount == before) json = KlangJsonCodec.Export(asset, report).ValueOr("");
            return report.ErrorCount == before;
        }

        /// <summary>All Klang assets of the project, and that no two share a key.</summary>
        public static void ValidateProject(KlangReport report, KlangAssetIndex? index = null)
        {
            index ??= KlangAssetIndex.Build();
            index.CheckKeys(report);
            foreach (KlangAssetSO asset in index.Assets) Validate(asset, report);
        }

        /// <summary>A bank and everything it refers to. The JSON of every asset goes to <paramref name="sources"/>, in a fixed order.</summary>
        internal static bool ValidateBank(KlangBankSO bank, KlangReport report, List<(KlangAssetSO Asset, string Json)> sources)
        {
            var assets = new List<KlangAssetSO> { bank };
            bank.CollectAssets(assets);
            assets.Sort(static (a, b) =>
            {
                int order = string.CompareOrdinal(a.GetType().Name, b.GetType().Name);
                return order != 0 ? order : string.CompareOrdinal(a.Key, b.Key);
            });

            bool valid = true;
            foreach (KlangAssetSO asset in assets)
            {
                valid &= Validate(asset, report, out string json);
                sources.Add((asset, json));
            }

            return valid;
        }
    }
}
