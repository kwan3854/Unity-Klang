#nullable enable
using System.Collections.Generic;
using System.IO;
using System.Text;
using Klang.Authoring;
using UnityEditor.Build;

namespace Klang.Editor.Baking
{
    /// <summary>
    /// Bakes all banks for a player build and adds them to its StreamingAssets as <c>Klang/&lt;id&gt;.klangbank</c>, without a
    /// file in the project. A bank with an error stops the build and names every problem.
    /// </summary>
    internal sealed class KlangBankBuildProcessor : BuildPlayerProcessor
    {
        internal const string PlayerFolder = "Library/Klang/Player";

        public override void PrepareForBuild(BuildPlayerContext context)
        {
            var baked = new List<KlangBakeResult>();
            var report = new KlangReport();
            // Not the folder of Klang Studio: files of deleted banks would stay in it and ship.
            if (Directory.Exists(PlayerFolder)) Directory.Delete(PlayerFolder, true);
            if (KlangBankBaker.BakeAll(baked, PlayerFolder, report).IsError) throw new BuildFailedException(Describe(report));
            foreach (KlangBakeResult bank in baked)
            {
                context.AddAdditionalPathToStreamingAssets(bank.BinaryPath, KlangBankFiles.Folder + "/" + Path.GetFileName(bank.BinaryPath));
                string media = Path.ChangeExtension(bank.BinaryPath, KlangBankFiles.MediaExtension);
                if (!File.Exists(media)) continue;
                context.AddAdditionalPathToStreamingAssets(media, KlangBankFiles.Folder + "/" + Path.GetFileName(media));
#if UNITY_ANDROID
                using var hash = System.Security.Cryptography.SHA256.Create();
                using var stream = File.OpenRead(media);
                string digest = BitConverter.ToString(hash.ComputeHash(stream)).Replace("-", "");
                File.WriteAllText(media + ".sha256", digest);
                context.AddAdditionalPathToStreamingAssets(media + ".sha256", KlangBankFiles.Folder + "/" + Path.GetFileName(media) + ".sha256");
#endif
            }
        }

        internal static string Describe(KlangReport report)
        {
            var text = new StringBuilder("Klang found " + report.ErrorCount + " errors in the banks of this project:");
            foreach (KlangIssue issue in report.Issues)
                if (issue.Severity == KlangSeverity.Error) text.Append("\n- ").Append(issue);
            return text.ToString();
        }
    }
}
