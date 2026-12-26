#nullable enable
using System;
using System.Text;

namespace Klang.Authoring
{
    /// <summary>
    /// Rules for asset keys such as <c>Foley/Pot/Hit</c>. The hash of a key is its id, so two spellings that look the same
    /// must not hash differently: keys are stored trimmed and in Unicode form C. macOS file names decompose Hangul and
    /// accents, and a key copied from one would otherwise never match the same word typed in code.
    /// </summary>
    public static class KlangKey
    {
        public static string Normalize(string? key)
        {
            if (string.IsNullOrEmpty(key)) return "";
            string trimmed = key!.Trim();
            return HasLoneSurrogate(trimmed) ? trimmed : trimmed.Normalize(NormalizationForm.FormC);
        }

        /// <summary>Null when the key is fine, otherwise what is wrong with it.</summary>
        public static string? Problem(string key)
        {
            if (key.Length == 0) return "the key is empty";
            if (HasLoneSurrogate(key)) return "the key contains half of a surrogate pair";
            if (!string.Equals(Normalize(key), key, StringComparison.Ordinal)) return "the key has outer spaces or is not in Unicode form C; saving the asset fixes it";
            if (key[0] == '/' || key[key.Length - 1] == '/' || key.Contains("//")) return "the key has an empty path segment";
            for (int i = 0; i < key.Length; i++)
            {
                if (char.IsControl(key[i])) return "the key contains a control character";
                if (key[i] == '\\') return "the key contains a backslash; use /";
            }

            return null;
        }

        private static bool HasLoneSurrogate(string text)
        {
            for (int i = 0; i < text.Length; i++)
            {
                if (!char.IsSurrogate(text[i])) continue;
                if (i + 1 >= text.Length || !char.IsSurrogatePair(text[i], text[i + 1])) return true;
                i++;
            }

            return false;
        }
    }
}
