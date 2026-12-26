#nullable enable
#pragma warning disable UAC0009 // Unity 7 has no DEVELOPMENT_BUILD: there UNITY_ENABLE_CHECKS decides
#if DEVELOPMENT_BUILD || UNITY_ENABLE_CHECKS || UNITY_EDITOR
using System.Runtime.InteropServices;

namespace Klang.LiveLink
{
    public enum KlangLinkMessage : byte
    {
        Hello = 0x01, Auth = 0x02, AuthOk = 0x03, Ping = 0x04, Pong = 0x05, Bye = 0x06,
        Stats = 0x10, Meters = 0x11, Voices = 0x12, Events = 0x13, Paths = 0x14, Portals = 0x15, Names = 0x16,
        Subscribe = 0x20, SetParams = 0x21, ApplySnapshot = 0x22, SetBusFlags = 0x23, SetDsp = 0x24, SetHdr = 0x25,
        SetPortalOpenness = 0x26, RevertAll = 0x2E, Result = 0x2F
    }

    /// <summary>24 bytes, little-endian, in front of every payload.</summary>
    [StructLayout(LayoutKind.Sequential)]
    public struct KlangLinkHeader
    {
        public const uint MagicValue = 0x4B4E4C4B; // "KLNK" as bytes
        public const byte ProtocolVersion = 1;
        public const int Size = 24, MaxPayload = 262_144;
        public uint Magic;
        public byte Version;
        public KlangLinkMessage Type;
        public ushort Flags;
        /// <summary>Counts up by one per direction.</summary>
        public uint Sequence;
        /// <summary>Bytes after the header.</summary>
        public uint Length;
        /// <summary>CRC-32 (ISO-HDLC) of the payload.</summary>
        public uint Crc32;
        /// <summary>Milliseconds since the sender started.</summary>
        public uint TimeMs;
    }
}
#endif
