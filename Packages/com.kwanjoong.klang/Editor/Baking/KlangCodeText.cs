#nullable enable
using System;
using System.Text;

namespace Klang.Editor.Baking
{
    /// <summary>
    /// C# source with comments, text literals and preprocessor lines replaced by spaces, so that a search finds code only.
    /// Every character keeps its line. Code inside <c>#if</c> stays, whatever the symbols are: it may be active in a player.
    /// </summary>
    internal struct KlangCodeText
    {
        private readonly string _text;
        private readonly char[] _code;
        private int _at;

        private KlangCodeText(string text)
        {
            _text = text;
            _code = text.ToCharArray();
            _at = 0;
        }

        internal static string Strip(string text)
        {
            var scan = new KlangCodeText(text);
            scan.Code(false);
            return new string(scan._code);
        }

        /// <summary>The 1-based line of a character.</summary>
        internal static int LineOf(string text, int index)
        {
            int line = 1;
            for (int i = 0; i < index; i++) if (text[i] == '\n') line++;
            return line;
        }

        /// <summary>How many arguments the call has whose "(" is at <paramref name="open"/>, and the text of one of them.</summary>
        internal static int Arguments(string code, int open, int wanted, out string argument)
        {
            var text = new StringBuilder();
            argument = "";
            int depth = 0, count = 0;
            bool any = false;
            for (int i = open; i < code.Length; i++)
            {
                char c = code[i];
                if (c == '(' || c == '[' || c == '{') depth++;
                else if (c == ')' || c == ']' || c == '}') depth--;
                if (depth == 0 || (c == ',' && depth == 1))
                {
                    if (depth == 0 && !any) return count;
                    if (count++ == wanted) argument = text.ToString().Trim();
                    text.Clear();
                    any = c == ',';
                    if (depth == 0) return count;
                    continue;
                }

                if (i > open) { text.Append(c); any |= !char.IsWhiteSpace(c); }
            }

            return count;
        }

        private readonly char Peek(int ahead = 0) => _at + ahead < _text.Length ? _text[_at + ahead] : '\0';

        private void Blank(int count = 1)
        {
            for (; count > 0 && _at < _text.Length; count--, _at++)
                if (_code[_at] != '\n' && _code[_at] != '\r') _code[_at] = ' ';
        }

        /// <summary>Reads code to the end, or to the brace that closes a hole in an interpolated string.</summary>
        private void Code(bool hole)
        {
            int braces = 0;
            bool lineStart = !hole;
            while (_at < _text.Length)
            {
                char c = Peek();
                if (c == '\n') lineStart = !hole;
                else if (c == '#' && lineStart) { Line(); continue; }
                else if (!char.IsWhiteSpace(c)) lineStart = false;

                if (c == '/' && Peek(1) == '/') Line();
                else if (c == '/' && Peek(1) == '*') Block();
                else if (c == '\'') Character();
                else if (c == '"' || c == '$' || c == '@') Literal();
                else if (hole && c == '}' && braces == 0) return;
                else
                {
                    if (c == '{') braces++;
                    else if (c == '}') braces--;
                    _at++;
                }
            }
        }

        private void Line()
        {
            while (_at < _text.Length && Peek() != '\n') Blank();
        }

        private void Block()
        {
            Blank(2);
            while (_at < _text.Length && !(Peek() == '*' && Peek(1) == '/')) Blank();
            Blank(2);
        }

        private void Character()
        {
            Blank();
            while (_at < _text.Length && Peek() != '\'' && Peek() != '\n') Blank(Peek() == '\\' ? 2 : 1);
            if (Peek() == '\'') Blank();
        }

        private void Literal()
        {
            int dollars = 0, ahead = 0;
            bool verbatim = false;
            for (; Peek(ahead) == '$' || Peek(ahead) == '@'; ahead++)
            {
                if (Peek(ahead) == '$') dollars++;
                else verbatim = true;
            }

            // An @ in front of a name, such as @class.
            if (Peek(ahead) != '"') { _at += Math.Max(ahead, 1); return; }
            Blank(ahead);
            int quotes = 0;
            while (Peek(quotes) == '"') quotes++;
            if (!verbatim && quotes >= 3) { Raw(quotes, dollars); return; }

            Blank();
            while (_at < _text.Length)
            {
                char c = Peek();
                if (c == '"')
                {
                    if (!verbatim || Peek(1) != '"') { Blank(); return; }
                    Blank(2);
                }
                else if (c == '\\' && !verbatim) Blank(2);
                else if (c == '\n' && !verbatim) return;
                else if (dollars > 0 && (c == '{' || c == '}') && Peek(1) == c) Blank(2);
                else if (dollars > 0 && c == '{') { Blank(); Code(true); Blank(); }
                else Blank();
            }
        }

        /// <summary>A raw string ends at the same number of quotes. A hole has as many braces as the string has dollars.</summary>
        private void Raw(int quotes, int dollars)
        {
            Blank(quotes);
            while (_at < _text.Length)
            {
                int run = 0;
                char c = Peek();
                while (Peek(run) == c && run < _text.Length - _at) run++;
                if (c == '"' && run >= quotes) { Blank(run); return; }
                if (c == '{' && dollars > 0 && run >= dollars) { Blank(run); Code(true); Blank(dollars); }
                else Blank(run);
            }
        }
    }
}
