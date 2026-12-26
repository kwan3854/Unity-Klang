#nullable enable
using System;
using System.IO;
using System.Security.Cryptography;
using Klang.LiveLink;
using UnityEditor;
using UnityEditor.Build;
using UnityEngine;

namespace Klang.Editor.Studio
{
    /// <summary>
    /// The shared secret of this user for this project. It is a file in UserSettings/, which version control ignores, and
    /// never part of an asset.
    /// </summary>
    internal static class StudioSecret
    {
        internal const string DefaultPath = "UserSettings/KlangLiveLink.txt";

        /// <summary>Tests use a file of their own.</summary>
        internal static string FilePath { get; set; } = DefaultPath;

        internal static string Read()
        {
            try { return File.Exists(FilePath) ? File.ReadAllText(FilePath).Trim() : ""; }
            catch (Exception error) when (error is IOException || error is UnauthorizedAccessException) { return ""; }
        }

        internal static void Write(string secret)
        {
            secret = secret.Trim();
            if (secret == Read()) return;
            if (secret.Length == 0) { File.Delete(FilePath); return; }
            Directory.CreateDirectory(Path.GetDirectoryName(Path.GetFullPath(FilePath))!);
            File.WriteAllText(FilePath, secret);
        }

        /// <summary>192 random bits as 32 letters and digits that survive being typed into a command line.</summary>
        internal static string Generate()
        {
            var bytes = new byte[24];
            using RandomNumberGenerator random = RandomNumberGenerator.Create();
            random.GetBytes(bytes);
            return Convert.ToBase64String(bytes).Replace('+', '-').Replace('/', '_');
        }
    }

    /// <summary>
    /// Gives a development build its copy of the secret, because it has to know it, too. A release build gets nothing: it has
    /// no live link either.
    /// </summary>
    internal sealed class LiveLinkBuild : BuildPlayerProcessor
    {
        private const string TemporaryFile = "Temp/Klang/livelink.txt";

        public override void PrepareForBuild(BuildPlayerContext context)
        {
            KlangSettings? settings = KlangSettings.Load();
            string secret = StudioSecret.Read();
            string? warning = Problem(context.BuildPlayerOptions.options, settings != null ? settings.liveLink : KlangLiveLinkMode.Off, secret, out bool copy);
            if (warning != null) Debug.LogWarning(warning);
            if (!copy) return;
            Directory.CreateDirectory(Path.GetDirectoryName(TemporaryFile)!);
            File.WriteAllText(TemporaryFile, secret);
            context.AddAdditionalPathToStreamingAssets(Path.GetFullPath(TemporaryFile), KlangLinkSecret.PlayerFile);
        }

        /// <summary>What to say about this build, and whether it gets the secret.</summary>
        internal static string? Problem(BuildOptions options, KlangLiveLinkMode mode, string secret, out bool copy)
        {
            copy = (options & BuildOptions.Development) != 0 && mode != KlangLiveLinkMode.Off && secret.Length > 0;
            if ((options & BuildOptions.Development) == 0 || mode != KlangLiveLinkMode.Network || KlangLinkSecret.IsStrong(secret)) return null;
            return "Klang: live link in the network needs a secret of at least " + KlangLinkAuth.MinSecretLength + " characters, so this build will not open its port. Set one in Klang Studio, under the name of the device.";
        }
    }
}
