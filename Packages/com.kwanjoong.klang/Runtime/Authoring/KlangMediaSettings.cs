#nullable enable
using System;
using System.Runtime.InteropServices;
using UnityEngine;

namespace Klang.Authoring
{
    /// <summary>Storage of one clip in a bank. Clips without a rule use <see cref="KlangClipStorage.Auto"/>.</summary>
    [Serializable] public sealed class KlangMediaRule
    {
        public AudioClip? clip;
        public KlangClipStorage storage;
        [Tooltip("Keep PCM and build octave copies for pitch above 2×")] public bool pitchMips;
        [Range(32, 320), Tooltip("Vorbis and Opus, for the whole stream")] public int kilobitsPerSecond = 128;
    }

    /// <summary>How a build stores one clip of a compiled bank. The bytes are in the media file next to it.</summary>
    [StructLayout(LayoutKind.Sequential)]
    public struct KlangCompiledMedia
    {
        /// <summary>Row in Clips.</summary>
        public int Clip;
        /// <summary>Never Auto: the baker has decided.</summary>
        public KlangClipStorage Storage;
        public byte Reserved0, Reserved1, Reserved2;
        public int KilobitsPerSecond;
    }
}
