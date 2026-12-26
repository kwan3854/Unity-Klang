#nullable enable
using System;
using System.Collections.Generic;
using System.IO;
using System.Text;
using Klang.Authoring;
using Klang.Editor.Baking;
using UnityEditor;

namespace Klang.Editor
{
    public static partial class KlangCli
    {
        private const string Out = "--out", Folder = "--folder", All = "--all";

        private static int ValidateCommand(List<string> words, Action<string> print)
        {
            KlangCliArguments arguments = KlangCliArguments.Parse(words, Out);
            if (arguments.Problem != null) return Usage(print, arguments.Problem);
            if (arguments.Values.Count > 0) return Usage(print, "validate always checks the whole project and takes no asset");

            var report = new KlangReport();
            KlangAssetIndex index = KlangAssetIndex.Build();
            KlangProjectValidator.ValidateProject(report, index);
            KlangDoctor.Check(report);
            return Report("validate", report, arguments, print, KlangJson.Object().Add("assets", index.Assets.Count));
        }

        private static int BakeCommand(List<string> words, Action<string> print)
        {
            KlangCliArguments arguments = KlangCliArguments.Parse(words, Out, Folder);
            if (arguments.Problem != null) return Usage(print, arguments.Problem);

            var report = new KlangReport();
            var results = new List<KlangBakeResult>();
            if (arguments.Values.Count == 0) KlangBankBaker.BakeAll(results, arguments.Option(Folder), report);
            else
            {
                KlangAssetIndex index = KlangAssetIndex.Build();
                index.CheckKeys(report);
                foreach (string name in arguments.Values)
                {
                    if (!(index.FindKeyOrPath(name) is KlangBankSO bank)) Missing(report, name, "bank");
                    else if (KlangBankBaker.Bake(bank, arguments.Option(Folder), report).TryGetValue(out KlangBakeResult result)) results.Add(result);
                }
            }

            KlangJson banks = KlangJson.Array();
            foreach (KlangBakeResult result in results)
            {
                banks.Items.Add(KlangJson.Object().Add("bank", result.BankKey).Add("file", Slashes(result.BinaryPath)).Add("manifest", Slashes(result.ManifestPath))
                    .Add("bytes", result.Bytes).Add("sha256", result.BinaryHash).Add("changed", result.Changed));
            }

            return Report("bake", report, arguments, print, KlangJson.Object().Add("banks", banks));
        }

        private static int ExportCommand(List<string> words, Action<string> print)
        {
            KlangCliArguments arguments = KlangCliArguments.Parse(words, Out, Folder, All);
            if (arguments.Problem != null) return Usage(print, arguments.Problem);
            var report = new KlangReport();
            if (arguments.Has(All))
            {
                string? folder = arguments.Option(Folder);
                if (folder == null || arguments.Values.Count > 0) return Usage(print, "export --all needs --folder and no asset");
                return ExportAll(folder, report, arguments, print);
            }

            if (arguments.Values.Count != 1 || arguments.Has(Folder)) return Usage(print, "export needs one key or path, or --all --folder <dir>");
            KlangAssetSO? asset = KlangAssetIndex.Build().FindKeyOrPath(arguments.Values[0]);
            string json = "";
            if (asset == null) Missing(report, arguments.Values[0], "asset");
            else json = KlangJsonCodec.Export(asset, report).ValueOr("");
            if (report.HasErrors) return Report("export", report, KlangCliArguments.Parse(Array.Empty<string>()), print, KlangJson.Object());

            string? file = arguments.Option(Out);
            if (file == null) print(json);
            else print("[Klang] " + (Write(file, json) ? "Wrote " : "Already up to date: ") + Slashes(file));
            return Success;
        }

        private static int ExportAll(string folder, KlangReport report, KlangCliArguments arguments, Action<string> print)
        {
            KlangJson files = KlangJson.Array();
            KlangAssetIndex index = KlangAssetIndex.Build();
            index.CheckKeys(report);
            // Two keys that differ only in case are one file on Windows and macOS.
            var used = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
            foreach (KlangAssetSO asset in index.Assets)
            {
                string? problem = KlangKey.Problem(asset.Key);
                string path = Slashes(Path.Combine(folder, KlangJsonTypes.ShortName(asset.GetType()), KlangJsonCodec.SafePath(asset.Key) + ".json"));
                if (problem != null) report.Add(new KlangIssue(KlangSeverity.Error, KlangIssueCode.InvalidKey, AssetDatabase.GetAssetPath(asset), "key", problem, asset));
                else if (!used.Add(path)) report.Add(new KlangIssue(KlangSeverity.Error, KlangIssueCode.FileAccess, asset.Key, "", path + " is already the file of another asset", asset));
                else if (KlangJsonCodec.Export(asset, report).TryGetValue(out string json))
                    files.Items.Add(KlangJson.Object().Add("key", asset.Key).Add("file", path).Add("changed", Write(path, json)));
            }

            return Report("export", report, arguments, print, KlangJson.Object().Add("files", files));
        }

        private static int ImportCommand(List<string> words, Action<string> print)
        {
            KlangCliArguments arguments = KlangCliArguments.Parse(words, Out, Folder);
            if (arguments.Problem != null) return Usage(print, arguments.Problem);
            if (arguments.Values.Count == 0) return Usage(print, "import needs a JSON file or a folder");
            string folder = Slashes(arguments.Option(Folder) ?? KlangJsonCodec.DefaultFolder).TrimEnd('/');
            if (folder != "Assets" && !folder.StartsWith("Assets/", StringComparison.Ordinal) && !folder.StartsWith("Packages/", StringComparison.Ordinal))
                return Usage(print, "--folder must be inside of Assets or Packages");

            var report = new KlangReport();
            var files = new List<(int Rank, string File, string Json)>();
            foreach (string value in arguments.Values)
            {
                if (File.Exists(value)) files.Add((0, Slashes(value), File.ReadAllText(value)));
                else if (Directory.Exists(value)) foreach (string file in Directory.GetFiles(value, "*.json", SearchOption.AllDirectories)) files.Add((0, Slashes(file), File.ReadAllText(file)));
                else Missing(report, value, "file or folder");
            }

            // A bank can name its events only when they exist.
            for (int i = 0; i < files.Count; i++) files[i] = (KlangJsonCodec.Rank(files[i].Json), files[i].File, files[i].Json);
            files.Sort(static (a, b) => a.Rank != b.Rank ? a.Rank.CompareTo(b.Rank) : string.CompareOrdinal(a.File, b.File));

            KlangJson imported = KlangJson.Array();
            KlangAssetIndex index = KlangAssetIndex.Build();
            foreach ((int _, string file, string json) in files)
            {
                var problems = new KlangReport();
                if (KlangJsonCodec.Import(json, folder, problems, index).TryGetValue(out KlangAssetSO asset))
                    imported.Items.Add(KlangJson.Object().Add("key", asset.Key).Add("file", file).Add("asset", AssetDatabase.GetAssetPath(asset)));
                foreach (KlangIssue issue in problems.Issues)
                    report.Add(new KlangIssue(issue.Severity, issue.Code, file, issue.Field, issue.Source.Length == 0 ? issue.Message : "'" + issue.Source + "' " + issue.Message));
            }

            return Report("import", report, arguments, print, KlangJson.Object().Add("imported", imported));
        }

        private static int AuditCommand(List<string> words, Action<string> print)
        {
            KlangCliArguments arguments = KlangCliArguments.Parse(words, Out);
            if (arguments.Problem != null) return Usage(print, arguments.Problem);
            if (arguments.Values.Count > 0) return Usage(print, "audit-audio-thread always checks the whole project");

            var report = new KlangReport();
            List<KlangAudioCallback> found = KlangAudioThreadGuard.ScanProject();
            foreach (KlangAudioCallback callback in found) report.Add(callback.ToIssue());
            int code = Report("audit-audio-thread", report, arguments, print, KlangJson.Object().Add("scripts", KlangAudioThreadGuard.ScriptPaths().Count));
            // Elsewhere this is a warning. Whoever asks for exactly this check wants to know.
            return found.Count > 0 ? Failed : code;
        }

        private static void Missing(KlangReport report, string name, string kind)
            => report.Add(new KlangIssue(KlangSeverity.Error, KlangIssueCode.MissingReference, name, "", "there is no such " + kind));

        /// <summary>The result as JSON: to the file of <c>--out</c>, or else to the log.</summary>
        private static int Report(string command, KlangReport report, KlangCliArguments arguments, Action<string> print, KlangJson result)
        {
            KlangJson issues = KlangJson.Array();
            foreach (KlangIssue issue in report.Issues)
            {
                KlangJson item = KlangJson.Object().Add("severity", issue.Severity.ToString()).Add("code", issue.Code.ToString()).Add("source", issue.Source);
                string path = issue.Context == null ? "" : AssetDatabase.GetAssetPath(issue.Context);
                if (path.Length > 0 && path != issue.Source) item.Add("path", path);
                if (issue.Field.Length > 0) item.Add("field", issue.Field);
                issues.Items.Add(item.Add("message", issue.Message));
            }

            KlangJson all = KlangJson.Object().Add("command", command);
            for (int i = 0; i < result.Items.Count; i++) all.Add(result.Names[i], result.Items[i]);
            string text = all.Add("errors", report.ErrorCount).Add("warnings", report.WarningCount).Add("issues", issues).Write();
            string? file = arguments.Option(Out);
            if (file == null) print(text);
            else
            {
                Write(file, text);
                print("[Klang] " + command + ": " + report.ErrorCount + " errors, " + report.WarningCount + " warnings. Report: " + Slashes(file));
            }

            return report.HasErrors ? Failed : Success;
        }

        private static string Slashes(string path) => path.Replace('\\', '/');

        /// <summary>False when the file has this content already; then its date does not change either.</summary>
        private static bool Write(string path, string text)
        {
            byte[] content = Encoding.UTF8.GetBytes(text);
            if (File.Exists(path) && ((ReadOnlySpan<byte>)File.ReadAllBytes(path)).SequenceEqual(content)) return false;
            string? folder = Path.GetDirectoryName(path);
            if (!string.IsNullOrEmpty(folder)) Directory.CreateDirectory(folder!);
            File.WriteAllBytes(path, content);
            return true;
        }
    }
}
