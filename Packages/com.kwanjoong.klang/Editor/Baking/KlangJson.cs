#nullable enable
using System;
using System.Collections.Generic;
using System.Globalization;
using System.Text;

namespace Klang.Editor.Baking
{
    internal sealed class KlangJsonException : Exception
    {
        internal KlangJsonException(string message, int line, int column) : base(message + " (line " + line + ", column " + column + ")") { }
    }

    /// <summary>
    /// A small JSON tree. Object members keep their order and numbers keep their text, so writing what was read changes
    /// nothing. The layout is fixed and made for diffs: one member per line, except for short objects and lists of numbers.
    /// </summary>
    internal sealed class KlangJson
    {
        internal enum Kind : byte { Null, Bool, Number, String, Array, Object }

        private const int InlineWidth = 110;

        internal readonly Kind Type;
        /// <summary>The string, the number as written, or "true" and "false".</summary>
        internal readonly string Text;
        internal readonly List<KlangJson> Items = new List<KlangJson>();
        /// <summary>Member names, parallel to <see cref="Items"/>.</summary>
        internal readonly List<string> Names = new List<string>();

        private KlangJson(Kind type, string text = "") { Type = type; Text = text; }

        internal static KlangJson Null() => new KlangJson(Kind.Null);
        internal static KlangJson Array() => new KlangJson(Kind.Array);
        internal static KlangJson Object() => new KlangJson(Kind.Object);
        internal static KlangJson Of(string value) => new KlangJson(Kind.String, value);
        internal static KlangJson Of(bool value) => new KlangJson(Kind.Bool, value ? "true" : "false");
        internal static KlangJson Of(long value) => new KlangJson(Kind.Number, value.ToString(CultureInfo.InvariantCulture));

        /// <summary>The shortest text that reads back as the same float. The sign of -0 is kept; Mono drops it.</summary>
        internal static KlangJson Of(float value)
        {
            bool negativeZero = value == 0f && BitConverter.SingleToInt32Bits(value) != 0;
            return new KlangJson(Kind.Number, negativeZero ? "-0" : value.ToString("R", CultureInfo.InvariantCulture));
        }

        internal KlangJson Add(string name, KlangJson value) { Names.Add(name); Items.Add(value); return this; }
        internal KlangJson Add(string name, string value) => Add(name, Of(value));
        internal KlangJson Add(string name, long value) => Add(name, Of(value));
        internal KlangJson Add(string name, bool value) => Add(name, Of(value));

        internal KlangJson? Find(string name)
        {
            int index = Names.IndexOf(name);
            return index < 0 ? null : Items[index];
        }

        internal bool TryFloat(out float value)
        {
            value = 0f;
            if (Type != Kind.Number || !float.TryParse(Text, NumberStyles.Float, CultureInfo.InvariantCulture, out value) || float.IsInfinity(value)) return false;
            if (value == 0f && Text[0] == '-') value = -0f;
            return true;
        }

        internal bool TryInteger(out long value)
        {
            value = 0;
            return Type == Kind.Number && long.TryParse(Text, NumberStyles.AllowLeadingSign, CultureInfo.InvariantCulture, out value);
        }

        /// <summary>UTF-8 text with \n line ends and one at the end.</summary>
        internal string Write()
        {
            var text = new StringBuilder();
            Write(text, 0);
            return text.Append('\n').ToString();
        }

        private void Write(StringBuilder text, int indent)
        {
            switch (Type)
            {
                case Kind.Null: text.Append("null"); return;
                case Kind.String: Quote(text, Text); return;
                case Kind.Bool: case Kind.Number: text.Append(Text); return;
            }

            bool isObject = Type == Kind.Object;
            string inline = Inline();
            if (inline.Length > 0) { text.Append(inline); return; }
            text.Append(isObject ? '{' : '[');
            for (int i = 0; i < Items.Count; i++)
            {
                text.Append(i == 0 ? "\n" : ",\n").Append(' ', indent + 2);
                if (isObject) { Quote(text, Names[i]); text.Append(": "); }
                Items[i].Write(text, indent + 2);
            }

            text.Append('\n').Append(' ', indent).Append(isObject ? '}' : ']');
        }

        /// <summary>The one-line form, or "" when the value needs several lines.</summary>
        private string Inline()
        {
            bool isObject = Type == Kind.Object;
            if (Items.Count == 0) return isObject ? "{}" : "[]";
            foreach (KlangJson item in Items)
                if (item.Type >= Kind.Array || !isObject && item.Type != Kind.Number) return "";
            var text = new StringBuilder(isObject ? "{ " : "[");
            for (int i = 0; i < Items.Count; i++)
            {
                if (i > 0) text.Append(", ");
                if (isObject) { Quote(text, Names[i]); text.Append(": "); }
                Items[i].Write(text, 0);
            }

            text.Append(isObject ? " }" : "]");
            return isObject && text.Length > InlineWidth ? "" : text.ToString();
        }

        private static void Quote(StringBuilder text, string value)
        {
            text.Append('"');
            for (int i = 0; i < value.Length; i++)
            {
                char c = value[i];
                bool pair = char.IsHighSurrogate(c) && i + 1 < value.Length && char.IsLowSurrogate(value[i + 1]);
                if (pair) text.Append(c).Append(value[++i]);
                else if (c == '"' || c == '\\') text.Append('\\').Append(c);
                else if (c == '\n') text.Append("\\n");
                else if (c == '\t') text.Append("\\t");
                else if (c < ' ' || c == '\u007f' || c == '\u2028' || c == '\u2029' || char.IsSurrogate(c)) text.Append("\\u").Append(((int)c).ToString("x4"));
                else text.Append(c);
            }

            text.Append('"');
        }

        /// <summary>Strict JSON. A comment, a trailing comma or a repeated member is an error that names its place.</summary>
        internal static KlangJson Parse(string text)
        {
            var parser = new Parser(text);
            KlangJson value = parser.Value(0);
            parser.End();
            return value;
        }

        private struct Parser
        {
            private const int MaxDepth = 100;
            private readonly string _text;
            private int _at;

            internal Parser(string text) { _text = text; _at = text.Length > 0 && text[0] == '\uFEFF' ? 1 : 0; }

            internal void End()
            {
                Space();
                if (_at < _text.Length) throw Fail("unexpected text after the value");
            }

            internal KlangJson Value(int depth)
            {
                if (depth > MaxDepth) throw Fail("nested too deeply");
                Space();
                if (_at >= _text.Length) throw Fail("the text ends too early");
                char c = _text[_at];
                if (c == '{' || c == '[') return Container(c == '{', depth);
                if (c == '"') return Of(String());
                int start = _at;
                while (_at < _text.Length && (char.IsLetterOrDigit(_text[_at]) || _text[_at] == '-' || _text[_at] == '+' || _text[_at] == '.')) _at++;
                string word = _text.Substring(start, _at - start);
                if (word == "null") return Null();
                if (word == "true" || word == "false") return Of(word == "true");
                if (IsNumber(word)) return new KlangJson(Kind.Number, word);
                _at = start;
                throw Fail(word.Length == 0 ? "unexpected '" + c + "'" : "'" + word + "' is not a JSON value");
            }

            private KlangJson Container(bool isObject, int depth)
            {
                KlangJson value = isObject ? Object() : Array();
                char close = isObject ? '}' : ']';
                _at++;
                Space();
                if (Take(close)) return value;
                while (true)
                {
                    if (isObject)
                    {
                        Space();
                        if (_at >= _text.Length || _text[_at] != '"') throw Fail("expected a member name in quotes");
                        string name = String();
                        if (value.Names.Contains(name)) throw Fail("the member '" + name + "' appears twice");
                        Space();
                        if (!Take(':')) throw Fail("expected ':'");
                        value.Names.Add(name);
                    }

                    value.Items.Add(Value(depth + 1));
                    Space();
                    if (Take(close)) return value;
                    if (!Take(',')) throw Fail("expected ',' or '" + close + "'");
                }
            }

            private string String()
            {
                var text = new StringBuilder();
                for (_at++; _at < _text.Length; _at++)
                {
                    char c = _text[_at];
                    if (c == '"') { _at++; return text.ToString(); }
                    if (c < ' ') throw Fail("a control character inside a string must be escaped");
                    if (c != '\\') { text.Append(c); continue; }
                    if (++_at >= _text.Length) break;
                    int escape = "\"\\/bfnrt".IndexOf(_text[_at]);
                    if (escape >= 0) { text.Append("\"\\/\b\f\n\r\t"[escape]); continue; }
                    if (_text[_at] != 'u' || _at + 4 >= _text.Length || !ushort.TryParse(_text.Substring(_at + 1, 4), NumberStyles.AllowHexSpecifier, CultureInfo.InvariantCulture, out ushort code))
                        throw Fail("unknown escape");
                    text.Append((char)code);
                    _at += 4;
                }

                throw Fail("the string has no end");
            }

            private static bool IsNumber(string word)
            {
                int i = word.Length > 0 && word[0] == '-' ? 1 : 0;
                int digits = Digits(word, ref i);
                if (digits == 0 || digits > 1 && word[i - digits] == '0') return false;
                if (i < word.Length && word[i] == '.') { i++; if (Digits(word, ref i) == 0) return false; }
                if (i < word.Length && (word[i] == 'e' || word[i] == 'E'))
                {
                    i++;
                    if (i < word.Length && (word[i] == '+' || word[i] == '-')) i++;
                    if (Digits(word, ref i) == 0) return false;
                }

                return i == word.Length;
            }

            private static int Digits(string word, ref int i)
            {
                int start = i;
                while (i < word.Length && word[i] >= '0' && word[i] <= '9') i++;
                return i - start;
            }

            private void Space()
            {
                while (_at < _text.Length && (_text[_at] == ' ' || _text[_at] == '\t' || _text[_at] == '\n' || _text[_at] == '\r')) _at++;
            }

            private bool Take(char c)
            {
                if (_at >= _text.Length || _text[_at] != c) return false;
                _at++;
                return true;
            }

            private readonly KlangJsonException Fail(string message)
            {
                int line = 1, column = 1;
                for (int i = 0; i < _at && i < _text.Length; i++)
                {
                    if (_text[i] == '\n') { line++; column = 1; }
                    else column++;
                }

                return new KlangJsonException(message, line, column);
            }
        }
    }
}
