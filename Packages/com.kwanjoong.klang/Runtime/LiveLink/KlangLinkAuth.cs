#nullable enable
#pragma warning disable UAC0009 // Unity 7 has no DEVELOPMENT_BUILD: there UNITY_ENABLE_CHECKS decides
#if DEVELOPMENT_BUILD || UNITY_ENABLE_CHECKS || UNITY_EDITOR
using System;
using System.IO;
using System.IO.Compression;
using System.Security.Cryptography;
using System.Text;
using UnityEngine;

namespace Klang.LiveLink
{
    /// <summary>
    /// Both sides prove that they know the secret, and neither sends it. Each answers with an HMAC-SHA256 over the random
    /// numbers of both, under a label of its own, so no answer can be sent back or used again. The link is authenticated,
    /// but not encrypted: it is a tool for a trusted network.
    /// </summary>
    internal static class KlangLinkAuth
    {
        internal const int NonceBytes = 16, MacBytes = 32, MinSecretLength = 16;
        private static readonly byte[] ClientLabel = Encoding.ASCII.GetBytes("klang-link-1 client"), ServerLabel = Encoding.ASCII.GetBytes("klang-link-1 server");

        internal static byte[] NewNonce()
        {
            var nonce = new byte[NonceBytes];
            using RandomNumberGenerator random = RandomNumberGenerator.Create();
            random.GetBytes(nonce);
            return nonce;
        }

        internal static byte[] ClientMac(string secret, ReadOnlySpan<byte> serverNonce, ReadOnlySpan<byte> clientNonce) => Mac(secret, ClientLabel, serverNonce, clientNonce);
        internal static byte[] ServerMac(string secret, ReadOnlySpan<byte> clientNonce, ReadOnlySpan<byte> serverNonce) => Mac(secret, ServerLabel, clientNonce, serverNonce);

        private static byte[] Mac(string secret, byte[] label, ReadOnlySpan<byte> first, ReadOnlySpan<byte> second)
        {
            var message = new byte[label.Length + first.Length + second.Length];
            label.CopyTo(message, 0);
            first.CopyTo(message.AsSpan(label.Length));
            second.CopyTo(message.AsSpan(label.Length + first.Length));
            using var hmac = new HMACSHA256(Encoding.UTF8.GetBytes(secret));
            return hmac.ComputeHash(message);
        }

        /// <summary>Takes the same time wherever the first difference is, so the time tells nothing about the right answer.</summary>
        internal static bool Matches(ReadOnlySpan<byte> expected, ReadOnlySpan<byte> actual) => CryptographicOperations.FixedTimeEquals(expected, actual);
    }

    /// <summary>
    /// The shared secret. Klang Studio keeps it in UserSettings/, which is not part of the project. A development build gets
    /// a copy as a plain file, because it has to know it, too: do not hand such a build to somebody who may not connect.
    /// </summary>
    internal static class KlangLinkSecret
    {
        /// <summary>Below StreamingAssets of the player.</summary>
        internal const string PlayerFile = "Klang/livelink.txt";

        internal static bool IsStrong(string secret) => secret.Length >= KlangLinkAuth.MinSecretLength;

        /// <summary>What the build put into this player, or an empty text.</summary>
        internal static string ReadFromPlayer()
        {
            try
            {
                string root = Application.streamingAssetsPath;
                const string scheme = "jar:file://";
                if (!root.StartsWith(scheme, StringComparison.Ordinal))
                {
                    string path = Path.Combine(root, PlayerFile);
                    return File.Exists(path) ? File.ReadAllText(path).Trim() : "";
                }

                // Android keeps them inside the package, which is a zip file that the app may read.
                int inside = root.IndexOf("!/", StringComparison.Ordinal);
                if (inside < 0) return "";
                using ZipArchive package = ZipFile.OpenRead(root.Substring(scheme.Length, inside - scheme.Length));
                ZipArchiveEntry? entry = package.GetEntry(root.Substring(inside + 2).TrimEnd('/') + "/" + PlayerFile);
                if (entry == null) return "";
                using var reader = new StreamReader(entry.Open());
                return reader.ReadToEnd().Trim();
            }
            catch (Exception error) when (error is IOException || error is UnauthorizedAccessException || error is InvalidDataException) { return ""; }
        }
    }
}
#endif
