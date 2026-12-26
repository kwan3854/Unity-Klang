#nullable enable
#pragma warning disable UAC0009 // Unity 7 has no DEVELOPMENT_BUILD: there UNITY_ENABLE_CHECKS decides
#if DEVELOPMENT_BUILD || UNITY_ENABLE_CHECKS || UNITY_EDITOR
using System;
using System.Runtime.CompilerServices;
using System.Runtime.InteropServices;
using Klang.Native;

[assembly: InternalsVisibleTo("Klang.Editor")]
[assembly: InternalsVisibleTo("Klang.Tests.EditMode")]
[assembly: InternalsVisibleTo("Klang.Tests.PlayMode")]

namespace Klang.LiveLink
{
    // What follows a KlangLinkHeader, little-endian and without padding. Texts are UTF-8. Records of the engine travel as
    // the structs of the ABI, and both ends compare the sizes of those first.

    /// <summary>Why a session ended. The text next to it says more.</summary>
    internal enum KlangLinkBye : uint { Closed = 0, Busy = 1, WrongSecret = 2, Mismatch = 3, Malformed = 4, Timeout = 5, NotAuthenticated = 6 }

    /// <summary>Followed by the struct sizes, then by the project, device and platform names, one per line.</summary>
    [StructLayout(LayoutKind.Sequential)]
    internal unsafe struct KlangLinkHello
    {
        internal const uint NeedsSecret = 1;
        public uint Protocol, Abi;
        public ulong BuildId;
        public uint EngineRate, Flags;
        public fixed byte Nonce[KlangLinkAuth.NonceBytes];
        public uint StructCount, TextBytes;
    }

    [StructLayout(LayoutKind.Sequential)]
    internal unsafe struct KlangLinkAuthMessage
    {
        public fixed byte Nonce[KlangLinkAuth.NonceBytes];
        public fixed byte Mac[KlangLinkAuth.MacBytes];
        /// <summary>The client's side of the comparison that it made with <see cref="KlangLinkHello"/>.</summary>
        public uint Abi, StructCrc;
    }

    [Flags]
    internal enum KlangLinkTopics : uint { None = 0, Stats = 1, Meters = 2, Voices = 4, Events = 8, Paths = 16, Portals = 32, Names = 64, StageTimes = 128, All = 255 }

    /// <summary>What the client wants to see. The newest one counts.</summary>
    [StructLayout(LayoutKind.Sequential)]
    internal unsafe struct KlangLinkSubscribe
    {
        internal const int MaxSelected = 8;
        public KlangLinkTopics Topics;
        /// <summary>Per second, at most 60. Paths and portals have their own.</summary>
        public ushort Rate, PathRate;
        public uint MaxVoices, SelectedCount;
        /// <summary>Voices whose paths are sent.</summary>
        public fixed ulong Selected[MaxSelected];

        internal static KlangLinkSubscribe Default => new KlangLinkSubscribe { Topics = KlangLinkTopics.All, Rate = 30, PathRate = 10, MaxVoices = 64 };
    }

    /// <summary>Followed by the <see cref="NativeParamValue"/>s. A parameter of an event is named by its number in Names.</summary>
    [StructLayout(LayoutKind.Sequential)]
    internal struct KlangLinkSetParams { public float RampMs; public uint Count; }

    [StructLayout(LayoutKind.Sequential)]
    internal struct KlangLinkSetDsp { public uint Bus, Slot; public NativeDspParams Values; }

    [StructLayout(LayoutKind.Sequential)]
    internal struct KlangLinkSetBusFlags { public uint Bus, Flags; public float RampMs; public uint Reserved; }

    [StructLayout(LayoutKind.Sequential)]
    internal struct KlangLinkApplySnapshot { public uint Index, Reserved; public NativeSnapshotTransition Transition; }

    [StructLayout(LayoutKind.Sequential)]
    internal struct KlangLinkPortalOpenness { public uint Portal; public float Openness; }

    [StructLayout(LayoutKind.Sequential)]
    internal struct KlangLinkResult { public uint Sequence; public int Status; }

    [StructLayout(LayoutKind.Sequential)]
    internal struct KlangLinkPath { public ulong Voice; public NativePathInfo Path; }

    internal enum KlangLinkNameKind : ushort { Event = 0, Snapshot = 1, Parameter = 2, Engine = 3 }

    /// <summary>
    /// Followed by the text, which is empty when only the number is known. The player numbers its snapshots with these. The
    /// client numbers the parameters it is going to set. The one of an engine has the sample rate as its id: the greeting may
    /// have been sent before the game had an engine, and a game may start another one later.
    /// </summary>
    [StructLayout(LayoutKind.Sequential)]
    internal struct KlangLinkName { public ulong Id; public KlangLinkNameKind Kind; public ushort Index; public ushort Bytes, Reserved; }

    internal static class KlangLinkRules
    {
        internal const int Port = 19276, BeaconPort = 19277;

        /// <summary>
        /// Whether a payload of this length can be one of this type. It is asked before a single byte of it is read. An
        /// unknown type is not an error: a newer version of the other side may have it.
        /// </summary>
        internal static unsafe bool Accepts(KlangLinkMessage type, uint length, out bool known)
        {
            known = true;
            if (length > KlangLinkHeader.MaxPayload) return false;
            switch (type)
            {
                case KlangLinkMessage.Hello: return length >= sizeof(KlangLinkHello) && length <= 4096;
                case KlangLinkMessage.Auth: return length == sizeof(KlangLinkAuthMessage);
                case KlangLinkMessage.AuthOk: return length == KlangLinkAuth.MacBytes;
                case KlangLinkMessage.Ping: case KlangLinkMessage.Pong: return length == 8;
                case KlangLinkMessage.Bye: return length >= 4 && length <= 1024;
                case KlangLinkMessage.Stats: return length == sizeof(NativeTelemetrySnapshot) + sizeof(NativeEngineStats);
                case KlangLinkMessage.Meters: return IsArray(sizeof(NativeMeterFrame), KlangAbi.KLANG_MAX_BUSES);
                case KlangLinkMessage.Voices: return IsArray(sizeof(NativeVoiceRecord), KlangAbi.KLANG_MAX_VIRTUAL_VOICES);
                case KlangLinkMessage.Events: return IsArray(sizeof(NativeEvent), KlangAbi.KLANG_TELEMETRY_RING_CAPACITY);
                case KlangLinkMessage.Paths: return IsArray(sizeof(KlangLinkPath), KlangLinkSubscribe.MaxSelected * KlangAbi.KLANG_MAX_VOICE_PATHS);
                case KlangLinkMessage.Portals: return IsArray(sizeof(NativePortalDesc), KlangAbi.KLANG_MAX_PORTALS);
                case KlangLinkMessage.Names: return length >= sizeof(KlangLinkName) && length <= 16384;
                case KlangLinkMessage.Subscribe: return length == sizeof(KlangLinkSubscribe);
                case KlangLinkMessage.SetParams:
                    return length >= sizeof(KlangLinkSetParams) && (length - sizeof(KlangLinkSetParams)) % sizeof(NativeParamValue) == 0 && length <= sizeof(KlangLinkSetParams) + KlangLinkOverrides.MaxParams * sizeof(NativeParamValue);
                case KlangLinkMessage.SetDsp: return length == sizeof(KlangLinkSetDsp);
                case KlangLinkMessage.SetBusFlags: return length == sizeof(KlangLinkSetBusFlags);
                case KlangLinkMessage.ApplySnapshot: return length == sizeof(KlangLinkApplySnapshot);
                case KlangLinkMessage.SetHdr: return length == sizeof(NativeHdrConfig);
                case KlangLinkMessage.SetPortalOpenness: return length > 0 && IsArray(sizeof(KlangLinkPortalOpenness), KlangAbi.KLANG_MAX_PORTALS);
                case KlangLinkMessage.RevertAll: return length == 0;
                case KlangLinkMessage.Result: return length == sizeof(KlangLinkResult);
                default: known = false; return true;
            }

            bool IsArray(int size, uint most) => length % size == 0 && length / size <= most;
        }

        /// <summary>One number for all struct sizes of the ABI.</summary>
        internal static uint StructCrc()
        {
            Span<int> sizes = KlangNativeBackend.StructSizes;
            return KlangLinkCrc.Of(MemoryMarshal.AsBytes(sizes));
        }
    }
}
#endif
