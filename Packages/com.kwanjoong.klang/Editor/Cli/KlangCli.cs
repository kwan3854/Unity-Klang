#nullable enable
using System;
using System.Collections.Generic;
using System.IO;
using UnityEditor;
using UnityEngine;

namespace Klang.Editor
{
    /// <summary>
    /// Klang without a window, for build servers, scripts and AI agents:
    /// <code>Unity -batchmode -projectPath . -executeMethod Klang.Editor.KlangCli.Run -klang validate --out report.json</code>
    /// Every command also has its own method, such as <c>KlangCli.Validate</c>, that takes its arguments after <c>-klang</c>.
    /// Exit code 0 is success, 1 means that problems were found, 2 that the command itself was wrong.
    /// </summary>
    public static partial class KlangCli
    {
        public const int Success = 0, Failed = 1, WrongUsage = 2;

        internal const string Help =
            "Klang commands, after -executeMethod Klang.Editor.KlangCli.Run -klang\n"
            + "  validate [--out report.json]                     every asset, duplicate keys and project settings; 1 on errors\n"
            + "  bake [bank ...] [--folder dir] [--out ...]       all banks or the given ones; default folder Library/Klang/Banks\n"
            + "  export <key or path> [--out file.json]           one asset as JSON\n"
            + "  export --all --folder dir [--out ...]            every asset as dir/<type>/<key>.json\n"
            + "  import <file or folder ...> [--folder Assets/..] creates assets, or updates those that have the same key\n"
            + "  audit-audio-thread [--out ...]                   C# code on the audio thread; 1 when there is any\n"
            + "  help";

        // Unity finds an entry point by its name alone, so no other method here may be called like one of these six.

        /// <summary>Entry point for <c>-executeMethod</c>: the command is the first word after <c>-klang</c>.</summary>
        public static void Run() => Finish(Execute(KlangCliArguments.Extract(Environment.GetCommandLineArgs()), Print));

        public static void Validate() => Finish("validate");
        public static void Bake() => Finish("bake");
        public static void ExportJson() => Finish("export");
        public static void ImportJson() => Finish("import");
        public static void AuditAudioThread() => Finish("audit-audio-thread");

        /// <summary>
        /// Runs one command inside of a running Editor, without ending it. <paramref name="words"/> is what follows
        /// <c>-klang</c>; the report or the help goes to <paramref name="print"/>. Returns the exit code.
        /// </summary>
        public static int Execute(IReadOnlyList<string> words, Action<string> print)
        {
            string command = words.Count == 0 ? "" : words[0];
            var rest = new List<string>(words);
            if (rest.Count > 0) rest.RemoveAt(0);
            try
            {
                switch (command)
                {
                    case "validate": return ValidateCommand(rest, print);
                    case "bake": return BakeCommand(rest, print);
                    case "export": return ExportCommand(rest, print);
                    case "import": return ImportCommand(rest, print);
                    case "audit-audio-thread": return AuditCommand(rest, print);
                    case "help": print(Help); return Success;
                    case "render":
                    case "matrix":
                        return Usage(print, "'" + command + "' needs the Klang engine, which this version of the command line does not start yet");
                    default:
                        return Usage(print, (command.Length == 0 ? "no command given" : "unknown command '" + command + "'") + "\n" + Help);
                }
            }
            catch (Exception error) when (error is IOException || error is UnauthorizedAccessException || error is ArgumentException || error is NotSupportedException)
            {
                // A wrong path. Anything else is a bug in Klang and should show its stack trace.
                return Usage(print, error.Message);
            }
        }

        private static int Usage(Action<string> print, string message)
        {
            print("[Klang] " + message);
            return WrongUsage;
        }

        private static void Finish(string command)
        {
            List<string> words = KlangCliArguments.Extract(Environment.GetCommandLineArgs());
            if (words.Count == 0 || words[0] != command) words.Insert(0, command);
            Finish(Execute(words, Print));
        }

        private static void Print(string text) => Debug.LogFormat(LogType.Log, LogOption.NoStacktrace, null, "{0}", text);

        private static void Finish(int code)
        {
            // Called from code or a menu, the Editor stays open.
            if (Application.isBatchMode && IsEntryPoint(Environment.GetCommandLineArgs())) EditorApplication.Exit(code);
            else if (code != Success) Debug.LogError("[Klang] The command failed with exit code " + code + ".");
        }

        private static bool IsEntryPoint(string[] commandLine)
        {
            int at = Array.FindIndex(commandLine, static word => string.Equals(word, "-executeMethod", StringComparison.OrdinalIgnoreCase));
            return at >= 0 && at + 1 < commandLine.Length && commandLine[at + 1].StartsWith("Klang.Editor.KlangCli.", StringComparison.Ordinal);
        }
    }
}
