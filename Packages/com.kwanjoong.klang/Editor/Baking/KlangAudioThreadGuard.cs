#nullable enable
using System;
using System.Collections.Generic;
using System.IO;
using System.Reflection;
using System.Text.RegularExpressions;
using System.Threading.Tasks;
using Klang.Authoring;
using UnityEditor;
using UnityEditor.Compilation;
using UnityEngine;

namespace Klang.Editor.Baking
{
    public enum KlangAudioCallbackKind : byte { FilterRead = 0, PcmReader = 1, AudioGenerator = 2 }

    /// <summary>A place where C# code runs on Unity's audio thread.</summary>
    public readonly struct KlangAudioCallback
    {
        /// <summary>The script, or the DLL that contains <see cref="Type"/>.</summary>
        public readonly string Path;
        /// <summary>1-based. 0 for a type in a DLL.</summary>
        public readonly int Line;
        public readonly KlangAudioCallbackKind Kind;
        /// <summary>Only set for a type in a DLL.</summary>
        public readonly string Type;

        internal KlangAudioCallback(string path, int line, KlangAudioCallbackKind kind, string type = "") { Path = path; Line = line; Kind = kind; Type = type; }

        public KlangIssue ToIssue()
        {
            string what = Kind switch
            {
                KlangAudioCallbackKind.FilterRead => "defines OnAudioFilterRead",
                KlangAudioCallbackKind.PcmReader => "uses a PCMReaderCallback",
                _ => "implements IAudioGenerator",
            };
            return new KlangIssue(KlangSeverity.Warning, KlangIssueCode.ManagedAudioCallback, Path, Line > 0 ? "line " + Line : Type,
                what + ". While it is in use, Unity stops its whole audio thread for every garbage collection, and all sound can drop out, Klang's native output included. "
                + "Remove it, or keep it out of scenes that play Klang.", AssetDatabase.LoadMainAssetAtPath(Path));
        }

        public override string ToString() => Path + (Line > 0 ? ":" + Line : " (" + Type + ")") + " " + Kind;
    }

    /// <summary>
    /// Finds C# code that Unity calls on its audio thread. One such callback ends the immunity of the native output against
    /// garbage collection (SPEC_03, section 4), for the whole project. Klang's own fallback output is the only exception.
    /// </summary>
    public static class KlangAudioThreadGuard
    {
        private const string Fallback = "com.kwanjoong.klang/Runtime/Output/KlangFilterOutput.cs";
        private const RegexOptions Options = RegexOptions.CultureInvariant | RegexOptions.ExplicitCapture;
        private static readonly Regex FilterRead = new Regex(@"\bvoid\s+OnAudioFilterRead\s*\(", Options);
        private static readonly Regex ReaderType = new Regex(@"\bPCMReaderCallback\b", Options);
        private static readonly Regex CreateClip = new Regex(@"\bAudioClip\s*\.\s*Create\s*\(", Options);
        private static readonly Regex NamedArgument = new Regex(@"^(?<name>\w+)\s*:(?!:)", Options);
        private static readonly Regex BaseList = new Regex(@"\b(class|struct|record)\s+\w+\s*(<[^{;:]*>)?\s*(\([^{;]*?\))?\s*:(?<bases>[^{;]*)", Options);
        private static readonly Regex Constraints = new Regex(@"\bwhere\b.*", Options | RegexOptions.Singleline);
        private static readonly Regex TypeArguments = new Regex(@"<[^<>]*>", Options);
        private static readonly Regex Generator = new Regex(@"\bIAudioGenerator\b", Options);

        /// <summary>True for the one file of Klang that may define such a callback.</summary>
        public static bool IsFallback(string path) => path.Replace('\\', '/').EndsWith(Fallback, StringComparison.Ordinal);

        /// <summary>Checks one C# file. Comments, text and mere mentions do not count. Does not use Unity, so any thread may call it.</summary>
        public static void ScanSource(string path, string text, List<KlangAudioCallback> found)
        {
            // Most files end here.
            if (IsFallback(path) || (text.IndexOf("OnAudioFilterRead", StringComparison.Ordinal) < 0 && text.IndexOf("PCMReaderCallback", StringComparison.Ordinal) < 0
                && text.IndexOf("AudioClip", StringComparison.Ordinal) < 0 && text.IndexOf("IAudioGenerator", StringComparison.Ordinal) < 0)) return;

            int first = found.Count;
            string code = KlangCodeText.Strip(text);
            void Hit(int index, KlangAudioCallbackKind kind)
            {
                int line = KlangCodeText.LineOf(code, index);
                for (int i = first; i < found.Count; i++) if (found[i].Line == line && found[i].Kind == kind) return;
                found.Add(new KlangAudioCallback(path, line, kind));
            }

            foreach (Match match in FilterRead.Matches(code)) Hit(match.Index, KlangAudioCallbackKind.FilterRead);
            foreach (Match match in ReaderType.Matches(code)) Hit(match.Index, KlangAudioCallbackKind.PcmReader);
            foreach (Match match in CreateClip.Matches(code)) if (PassesReader(code, match.Index + match.Length - 1)) Hit(match.Index, KlangAudioCallbackKind.PcmReader);
            foreach (Match match in BaseList.Matches(code))
            {
                string bases = Constraints.Replace(match.Groups["bases"].Value, ""), before;
                do { before = bases; bases = TypeArguments.Replace(bases, ""); } while (bases != before);
                if (Generator.IsMatch(bases)) Hit(match.Index, KlangAudioCallbackKind.AudioGenerator);
            }

            found.Sort(first, found.Count - first, ByLine);
        }

        /// <summary>Unreadable files are skipped: the compiler reports those.</summary>
        public static List<KlangAudioCallback> ScanFiles(IReadOnlyList<string> paths)
        {
            var found = new List<KlangAudioCallback>();
            foreach (string path in paths)
            {
                try { ScanSource(path, File.ReadAllText(path), found); }
                catch (Exception error) when (error is IOException || error is UnauthorizedAccessException) { }
            }

            return found;
        }

        /// <summary>All scripts and DLLs in Assets and in every package, sorted by path.</summary>
        public static List<KlangAudioCallback> ScanProject()
        {
            List<KlangAudioCallback> found = ScanFiles(FullPaths(ScriptPaths(), out Dictionary<string, string> assets));
            for (int i = 0; i < found.Count; i++) found[i] = new KlangAudioCallback(assets[found[i].Path], found[i].Line, found[i].Kind);
            found.AddRange(ScanAssemblies());
            return found;
        }

        /// <summary>Types in DLLs that came without source. A PCM reader inside a DLL cannot be found this way.</summary>
        internal static List<KlangAudioCallback> ScanAssemblies()
        {
            var found = new List<KlangAudioCallback>();
            var dlls = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
            foreach (string path in CompilationPipeline.GetPrecompiledAssemblyPaths(CompilationPipeline.PrecompiledAssemblySources.UserAssembly)) dlls.Add(Path.GetFullPath(path));
            if (dlls.Count == 0) return found;

            foreach (Type type in TypeCache.GetTypesDerivedFrom<MonoBehaviour>())
            {
                if (!IsIn(dlls, type, out string path)) continue;
                const BindingFlags declared = BindingFlags.Instance | BindingFlags.Public | BindingFlags.NonPublic | BindingFlags.DeclaredOnly;
                if (type.GetMethod("OnAudioFilterRead", declared, null, new[] { typeof(float[]), typeof(int) }, null) != null)
                    found.Add(new KlangAudioCallback(path, 0, KlangAudioCallbackKind.FilterRead, type.FullName ?? type.Name));
            }

            // Exists since Unity 6000.3; the package also supports 6000.0.
            Type? generator = typeof(AudioClip).Assembly.GetType("UnityEngine.Audio.IAudioGenerator");
            if (generator != null)
                foreach (Type type in TypeCache.GetTypesDerivedFrom(generator))
                    if (!type.IsInterface && IsIn(dlls, type, out string path)) found.Add(new KlangAudioCallback(path, 0, KlangAudioCallbackKind.AudioGenerator, type.FullName ?? type.Name));

            found.Sort(static (a, b) => string.CompareOrdinal(a.Path + a.Type, b.Path + b.Type));
            return found;
        }

        /// <summary>Asset paths of all C# files that Unity knows, in a fixed order.</summary>
        internal static List<string> ScriptPaths()
        {
            var paths = new List<string>();
            foreach (string guid in AssetDatabase.FindAssets("t:MonoScript"))
            {
                string path = AssetDatabase.GUIDToAssetPath(guid);
                if (IsScript(path)) paths.Add(path);
            }

            paths.Sort(string.CompareOrdinal);
            return paths;
        }

        internal static bool IsScript(string path) => path.EndsWith(".cs", StringComparison.OrdinalIgnoreCase);

        /// <summary>A package may live outside of the project folder, so its asset path is not a file path.</summary>
        internal static List<string> FullPaths(List<string> assets, out Dictionary<string, string> assetByFile)
        {
            var files = new List<string>(assets.Count);
            assetByFile = new Dictionary<string, string>(assets.Count);
            var roots = new Dictionary<string, string>();
            foreach (string asset in assets)
            {
                string file = asset;
                int end = asset.StartsWith("Packages/", StringComparison.Ordinal) ? asset.IndexOf('/', 9) : -1;
                if (end > 0)
                {
                    string package = asset.Substring(0, end);
                    if (!roots.TryGetValue(package, out string? root)) roots.Add(package, root = UnityEditor.PackageManager.PackageInfo.FindForAssetPath(package)?.resolvedPath ?? package);
                    file = root + asset.Substring(end);
                }

                // Klang's own fallback keeps its name on disk only while the folder is called like the package.
                if (IsFallback(asset) || !assetByFile.TryAdd(file, asset)) continue;
                files.Add(file);
            }

            return files;
        }

        private static bool IsIn(HashSet<string> dlls, Type type, out string path)
        {
            path = "";
            if (type.Assembly.IsDynamic) return false;
#if UNITY_6000_7_OR_NEWER
            string location = type.Assembly.GetLoadedAssemblyPath() ?? ""; // Location is empty there
#else
            string location = type.Assembly.Location;
#endif
            if (location.Length == 0 || !dlls.Contains(Path.GetFullPath(location))) return false;
            path = FileUtil.GetLogicalPath(location).Replace('\\', '/');
            string project = Path.GetFullPath(".").Replace('\\', '/') + "/";
            if (path.StartsWith(project, StringComparison.Ordinal)) path = path.Substring(project.Length);
            return true;
        }

        /// <summary>
        /// The overloads with a reader have it as argument 6. In the old overload that was the bool "stream", and the argument
        /// can have a name.
        /// </summary>
        private static bool PassesReader(string code, int open)
        {
            int count = KlangCodeText.Arguments(code, open, 5, out string argument);
            if (count < 6) return false;
            Match name = NamedArgument.Match(argument);
            if (name.Success) return name.Groups["name"].Value == "pcmreadercallback";
            return argument != "true" && argument != "false";
        }

        private static readonly Comparer<KlangAudioCallback> ByLine
            = Comparer<KlangAudioCallback>.Create(static (a, b) => a.Line != b.Line ? a.Line.CompareTo(b.Line) : a.Kind.CompareTo(b.Kind));
    }

    /// <summary>Warns in the Console: about each changed script right away, and about the whole project once per Editor session.</summary>
    internal sealed class KlangAudioThreadWatch : AssetPostprocessor
    {
        private const string Scanned = "Klang.AudioThreadGuard.Scanned";

        private static void OnPostprocessAllAssets(string[] imported, string[] deleted, string[] moved, string[] movedFrom)
        {
            // The first scan covers everything.
            if (!SessionState.GetBool(Scanned, false)) return;
            var scripts = new List<string>();
            foreach (string path in imported) if (KlangAudioThreadGuard.IsScript(path)) scripts.Add(path);
            if (scripts.Count == 0) return;
            List<string> files = KlangAudioThreadGuard.FullPaths(scripts, out Dictionary<string, string> assets);
            Warn(KlangAudioThreadGuard.ScanFiles(files), assets);
        }

        [InitializeOnLoadMethod]
        private static void ScanOnce()
        {
            // In batch mode the CLI and the build ask for the scan themselves.
            if (Application.isBatchMode || SessionState.GetBool(Scanned, false)) return;
            EditorApplication.delayCall += static () =>
            {
                List<string> files = KlangAudioThreadGuard.FullPaths(KlangAudioThreadGuard.ScriptPaths(), out Dictionary<string, string> assets);
                // Reading every script takes a moment in a large project, so it does not hold up the Editor.
                Task<List<KlangAudioCallback>> scan = Task.Run(() => KlangAudioThreadGuard.ScanFiles(files));
                void Poll()
                {
                    if (!scan.IsCompleted) return;
                    EditorApplication.update -= Poll;
                    SessionState.SetBool(Scanned, true);
                    if (scan.IsFaulted) { Debug.LogException(scan.Exception); return; }
                    Warn(scan.Result, assets);
                    foreach (KlangAudioCallback found in KlangAudioThreadGuard.ScanAssemblies()) Log(found);
                }

                EditorApplication.update += Poll;
            };
        }

        private static void Warn(List<KlangAudioCallback> found, Dictionary<string, string> assets)
        {
            foreach (KlangAudioCallback callback in found) Log(new KlangAudioCallback(assets[callback.Path], callback.Line, callback.Kind));
        }

        private static void Log(in KlangAudioCallback callback)
        {
            KlangIssue issue = callback.ToIssue();
            Debug.LogWarning("[Klang] " + issue, issue.Context);
        }
    }
}
