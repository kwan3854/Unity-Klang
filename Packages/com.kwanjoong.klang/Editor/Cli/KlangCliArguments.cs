#nullable enable
using System;
using System.Collections.Generic;

namespace Klang.Editor
{
    /// <summary>
    /// The part of a command line that belongs to Klang: everything after <c>-klang</c> up to the next option of Unity. Klang's
    /// own options start with two dashes, those of Unity with one.
    /// </summary>
    internal sealed class KlangCliArguments
    {
        /// <summary>Options that need no value.</summary>
        private static readonly HashSet<string> Flags = new HashSet<string>(StringComparer.Ordinal) { "--all" };
        private readonly Dictionary<string, string> _options = new Dictionary<string, string>(StringComparer.Ordinal);

        internal readonly List<string> Values = new List<string>();
        /// <summary>Set when the line cannot be understood.</summary>
        internal string? Problem { get; private set; }

        internal string? Option(string name) => _options.TryGetValue(name, out string? value) ? value : null;
        internal bool Has(string name) => _options.ContainsKey(name);

        /// <summary>The words after the last <c>-klang</c>. Empty when it is missing.</summary>
        internal static List<string> Extract(IReadOnlyList<string> commandLine)
        {
            var words = new List<string>();
            int start = -1;
            for (int i = 0; i < commandLine.Count; i++) if (commandLine[i] == "-klang") start = i + 1;
            for (int i = start; start >= 0 && i < commandLine.Count; i++)
            {
                string word = commandLine[i];
                if (word.Length > 1 && word[0] == '-' && word[1] != '-') break;
                words.Add(word);
            }

            return words;
        }

        internal static KlangCliArguments Parse(IReadOnlyList<string> words, params string[] known)
        {
            var result = new KlangCliArguments();
            for (int i = 0; i < words.Count; i++)
            {
                string word = words[i];
                if (!word.StartsWith("--", StringComparison.Ordinal)) { result.Values.Add(word); continue; }

                int equals = word.IndexOf('=');
                string name = equals < 0 ? word : word.Substring(0, equals);
                if (Array.IndexOf(known, name) < 0) result.Problem ??= "unknown option " + name;
                else if (Flags.Contains(name)) result._options[name] = "";
                else if (equals >= 0) result._options[name] = word.Substring(equals + 1);
                else if (i + 1 < words.Count && !words[i + 1].StartsWith("--", StringComparison.Ordinal)) result._options[name] = words[++i];
                else result.Problem ??= name + " needs a value";
            }

            return result;
        }
    }
}
