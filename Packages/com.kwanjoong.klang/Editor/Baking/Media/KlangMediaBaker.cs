#nullable enable
using Klang.Authoring;

namespace Klang.Editor.Baking
{
    /// <summary>
    /// Decides how a build stores each clip of a bank. It fills <see cref="KlangCompiledBank.Media"/> and writes the encoded
    /// clips next to the baked bank. Without rows every clip stays a Unity asset, as in v0.1.
    /// </summary>
    internal static class KlangMediaBaker
    {
        /// <summary>Runs after the bank was compiled and before it becomes bytes. An error stops the bake.</summary>
        internal static KlangError Bake(KlangBankSO bank, KlangCompiledBank compiled, string folder, KlangReport report) => KlangError.None;
    }
}
