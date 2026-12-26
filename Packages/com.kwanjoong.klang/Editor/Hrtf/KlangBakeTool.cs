#nullable enable
using System;
using System.Collections.Generic;
using System.ComponentModel;
using System.Diagnostics;
using System.IO;
using System.Threading.Tasks;
using UnityEditor;
using UnityEngine;
using PackageInfo = UnityEditor.PackageManager.PackageInfo;

namespace Klang.Editor.Hrtf
{
    /// <summary>Runs <c>klang-bake</c>, the command-line tool that the package keeps in <c>Editor/Tools~</c>.</summary>
    internal static class KlangBakeTool
    {
        /// <summary>What an importer depends on that runs the tool: files are imported again once it is there.</summary>
        internal const string Dependency = "Klang/klang-bake";
        private const int TimeoutMs = 300_000;

        /// <summary>Where the tool should be for this Editor. It may not exist.</summary>
        internal static string Location
        {
            get
            {
                string root = PackageInfo.FindForAssembly(typeof(KlangBakeTool).Assembly)?.resolvedPath ?? "Packages/com.kwanjoong.klang";
                (string platform, string name) = Application.platform switch
                {
                    RuntimePlatform.OSXEditor => ("macOS", "klang-bake"),
                    RuntimePlatform.WindowsEditor => ("Windows", "klang-bake.exe"),
                    _ => ("Linux", "klang-bake"),
                };
                return Path.Combine(root, "Editor", "Tools~", platform, name);
            }
        }

        internal static bool Exists => File.Exists(Location);

        [InitializeOnLoadMethod]
        private static void Register()
        {
            if (AssetDatabase.IsAssetImportWorkerProcess()) return;
            // The size tells one build from the next without reading megabytes at every domain reload.
            var tool = new FileInfo(Location);
            AssetDatabase.RegisterCustomDependency(Dependency, Hash128.Compute(tool.Exists ? tool.Length.ToString() : "missing"));
        }

        /// <summary>Runs one command to its end. False with the reason in <paramref name="message"/>, else what the tool printed.</summary>
        internal static bool Run(IEnumerable<string> arguments, out string message)
        {
            string location = Location;
            if (!File.Exists(location))
            {
                message = "The tool klang-bake is missing from " + location + ". Build it with scripts/build-native.sh --tools.";
                return false;
            }

            var start = new ProcessStartInfo(location) { UseShellExecute = false, CreateNoWindow = true, RedirectStandardOutput = true, RedirectStandardError = true };
            foreach (string argument in arguments) start.ArgumentList.Add(argument);
            try
            {
                using Process process = Process.Start(start)!;
                // Both at once: a full pipe would stop the tool.
                Task<string> output = process.StandardOutput.ReadToEndAsync(), errors = process.StandardError.ReadToEndAsync();
                if (!process.WaitForExit(TimeoutMs))
                {
                    process.Kill();
                    message = "klang-bake did not finish within " + TimeoutMs / 60_000 + " minutes.";
                    return false;
                }

                bool done = process.ExitCode == 0;
                message = (done ? output.Result : errors.Result).Trim();
                if (!done && message.Length == 0) message = "klang-bake ended with code " + process.ExitCode + ".";
                return done;
            }
            catch (Exception exception) when (exception is Win32Exception || exception is InvalidOperationException || exception is IOException)
            {
                message = "Cannot run " + location + ": " + exception.Message;
                return false;
            }
        }
    }
}
