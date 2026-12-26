#nullable enable

// FROZEN CONTRACT (Phase 1). Every Phase 2 track compiles against this file; change it only through the coordinator.
// C# 9.0, no UnityEngine dependency, no allocation, no throw. Types marked "blittable" cross the C ABI by value.
// Rules and rationale: docs/SPEC_03_UNITY_API_EDITOR_BENCH.md, section 2.

using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.Runtime.CompilerServices;
using System.Runtime.InteropServices;

namespace Klang
{
    /// <summary>
    /// Why a call failed. Values are stable: append only. Native statuses (SPEC_01 <c>KlangStatus</c>) are mapped by
    /// <see cref="KlangResult.FromNative"/>, not cast. <see cref="Uninitialized"/> is 0 on purpose, so <c>default(KlangResult)</c> is a failure nobody can mistake for success.
    /// </summary>
    public enum KlangError
    {
        /// <summary>The result was never assigned (<c>default</c>).</summary>
        Uninitialized = 0,
        /// <summary>No error. Only a successful result carries it.</summary>
        None = 1,

        // 10-29: engine lifetime
        EngineNotRunning = 10,
        EngineAlreadyRunning = 11,
        NativeLibraryMissing = 12,
        AbiVersionMismatch = 13,
        AudioDeviceUnavailable = 14,
        PlatformNotSupported = 15,
        InvalidState = 16,
        RenderBusy = 17,
        NotImplemented = 18,

        // 30-49: arguments
        InvalidArgument = 30,
        NotFinite = 31,
        InvalidId = 32,
        UnknownEvent = 33,
        UnknownParameter = 34,
        UnknownBus = 35,
        UnknownSnapshot = 36,

        // 50-69: handles and voices
        StaleHandle = 50,
        ForeignHandle = 51,
        VoiceLimitReached = 52,
        PolyphonyLimitReached = 53,
        CooldownActive = 54,
        /// <summary>Too quiet or too far away to be worth a voice.</summary>
        Culled = 55,

        // 70-89: capacity
        CommandQueueFull = 70,
        CapacityExceeded = 71,
        OutOfMemory = 72,
        BufferTooSmall = 73,

        // 90-109: content
        BankNotLoaded = 90,
        AssetNotBaked = 91,
        CorruptAsset = 92,
        UnsupportedFormat = 93,

        /// <summary>The native side reported a code this build does not know.</summary>
        NativeFailure = 1000,
    }

    /// <summary>Success or a <see cref="KlangError"/>, for calls without a return value. 4 bytes, blittable.</summary>
    [DebuggerDisplay("{ToString(),nq}")]
    [StructLayout(LayoutKind.Sequential)]
    public readonly struct KlangResult : IEquatable<KlangResult>
    {
        private readonly KlangError _code;

        [MethodImpl(MethodImplOptions.AggressiveInlining)]
        private KlangResult(KlangError code) => _code = code;

        /// <summary>The successful result.</summary>
        public static KlangResult Ok
        {
            [MethodImpl(MethodImplOptions.AggressiveInlining)]
            get => new KlangResult(KlangError.None);
        }

        /// <summary>A failure. <see cref="KlangError.None"/> is not a failure and becomes <see cref="KlangError.Uninitialized"/>.</summary>
        [MethodImpl(MethodImplOptions.AggressiveInlining)]
        public static KlangResult Fail(KlangError error)
            => new KlangResult(error == KlangError.None ? KlangError.Uninitialized : error);

        /// <summary>Converts a SPEC_01 <c>KlangStatus</c>: 0 is success, everything else a failure.</summary>
        [MethodImpl(MethodImplOptions.AggressiveInlining)]
        public static KlangResult FromNative(int status) => status == 0 ? Ok : new KlangResult(MapNative(status));

        public bool IsOk
        {
            [MethodImpl(MethodImplOptions.AggressiveInlining)]
            get => _code == KlangError.None;
        }

        public bool IsError
        {
            [MethodImpl(MethodImplOptions.AggressiveInlining)]
            get => _code != KlangError.None;
        }

        /// <summary><see cref="KlangError.None"/> on success. Never throws.</summary>
        public KlangError Error
        {
            [MethodImpl(MethodImplOptions.AggressiveInlining)]
            get => _code;
        }

        [MethodImpl(MethodImplOptions.AggressiveInlining)]
        public TOut Match<TOut>(Func<TOut> onOk, Func<KlangError, TOut> onError)
            => IsOk ? onOk() : onError(_code);

        /// <summary>State-passing overload: use it with <c>static</c> lambdas, so nothing is captured and nothing allocates.</summary>
        [MethodImpl(MethodImplOptions.AggressiveInlining)]
        public TOut Match<TState, TOut>(TState state, Func<TState, TOut> onOk, Func<KlangError, TState, TOut> onError)
            => IsOk ? onOk(state) : onError(_code, state);

        [MethodImpl(MethodImplOptions.AggressiveInlining)]
        public static implicit operator KlangResult(KlangError error) => Fail(error);

        public bool Equals(KlangResult other) => _code == other._code;
        public override bool Equals(object? obj) => obj is KlangResult other && Equals(other);
        public override int GetHashCode() => (int)_code;
        public static bool operator ==(KlangResult left, KlangResult right) => left._code == right._code;
        public static bool operator !=(KlangResult left, KlangResult right) => left._code != right._code;

        /// <summary>Allocates: for logs and the debugger only.</summary>
        public override string ToString() => IsOk ? "Ok" : "Error(" + _code + ")";

        internal static KlangError MapNative(int status)
        {
            switch (status)
            {
                case -1: return KlangError.EngineNotRunning;   // INVALID_ENGINE
                case -2: return KlangError.InvalidArgument;    // INVALID_ARGUMENT
                case -3: return KlangError.InvalidArgument;    // NULL_POINTER
                case -4: return KlangError.StaleHandle;        // INVALID_HANDLE
                case -5: return KlangError.CommandQueueFull;   // COMMAND_RING_FULL
                case -6: return KlangError.VoiceLimitReached;  // VOICE_LIMIT
                case -7: return KlangError.CapacityExceeded;   // CAPACITY_EXCEEDED
                case -8: return KlangError.UnsupportedFormat;  // UNSUPPORTED_FORMAT
                case -9: return KlangError.AbiVersionMismatch; // ABI_MISMATCH
                case -10: return KlangError.RenderBusy;        // RENDER_BUSY
                case -11: return KlangError.OutOfMemory;       // OUT_OF_MEMORY
                case -12: return KlangError.InvalidState;      // INVALID_STATE
                case -13: return KlangError.NotImplemented;    // NOT_IMPLEMENTED
                default: return KlangError.NativeFailure;
            }
        }
    }

    /// <summary>
    /// A value or a <see cref="KlangError"/>. Reading <see cref="Value"/> of a failure returns <c>default</c> instead of
    /// throwing (the one deliberate difference from NOPE's <c>Result&lt;T, E&gt;</c>), because audio code must never throw.
    /// </summary>
    [DebuggerDisplay("{ToString(),nq}")]
    public readonly struct KlangResult<T> : IEquatable<KlangResult<T>>
    {
        private readonly T _value;
        private readonly KlangError _code;

        [MethodImpl(MethodImplOptions.AggressiveInlining)]
        private KlangResult(T value, KlangError code)
        {
            _value = value;
            _code = code;
        }

        [MethodImpl(MethodImplOptions.AggressiveInlining)]
        public static KlangResult<T> Ok(T value) => new KlangResult<T>(value, KlangError.None);

        [MethodImpl(MethodImplOptions.AggressiveInlining)]
        public static KlangResult<T> Fail(KlangError error)
            => new KlangResult<T>(default!, error == KlangError.None ? KlangError.Uninitialized : error);

        public bool IsOk
        {
            [MethodImpl(MethodImplOptions.AggressiveInlining)]
            get => _code == KlangError.None;
        }

        public bool IsError
        {
            [MethodImpl(MethodImplOptions.AggressiveInlining)]
            get => _code != KlangError.None;
        }

        public KlangError Error
        {
            [MethodImpl(MethodImplOptions.AggressiveInlining)]
            get => _code;
        }

        /// <summary>The value, or <c>default</c> when <see cref="IsError"/>. Never throws.</summary>
        public T Value
        {
            [MethodImpl(MethodImplOptions.AggressiveInlining)]
            get => _value;
        }

        [MethodImpl(MethodImplOptions.AggressiveInlining)]
        public bool TryGetValue(out T value)
        {
            value = _value;
            return _code == KlangError.None;
        }

        [MethodImpl(MethodImplOptions.AggressiveInlining)]
        public T ValueOr(T fallback) => IsOk ? _value : fallback;

        [MethodImpl(MethodImplOptions.AggressiveInlining)]
        public TOut Match<TOut>(Func<T, TOut> onOk, Func<KlangError, TOut> onError)
            => IsOk ? onOk(_value) : onError(_code);

        /// <summary>State-passing overload: use it with <c>static</c> lambdas, so nothing is captured and nothing allocates.</summary>
        [MethodImpl(MethodImplOptions.AggressiveInlining)]
        public TOut Match<TState, TOut>(TState state, Func<T, TState, TOut> onOk, Func<KlangError, TState, TOut> onError)
            => IsOk ? onOk(_value, state) : onError(_code, state);

        /// <summary>Drops the value and keeps the outcome.</summary>
        [MethodImpl(MethodImplOptions.AggressiveInlining)]
        public KlangResult ToResult() => IsOk ? KlangResult.Ok : KlangResult.Fail(_code);

        [MethodImpl(MethodImplOptions.AggressiveInlining)]
        public static implicit operator KlangResult<T>(T value) => Ok(value);

        [MethodImpl(MethodImplOptions.AggressiveInlining)]
        public static implicit operator KlangResult<T>(KlangError error) => Fail(error);

        public bool Equals(KlangResult<T> other)
            => _code == other._code && (IsError || EqualityComparer<T>.Default.Equals(_value, other._value));

        public override bool Equals(object? obj) => obj is KlangResult<T> other && Equals(other);

        public override int GetHashCode()
            => IsError || _value is null ? (int)_code : EqualityComparer<T>.Default.GetHashCode(_value);

        public static bool operator ==(KlangResult<T> left, KlangResult<T> right) => left.Equals(right);
        public static bool operator !=(KlangResult<T> left, KlangResult<T> right) => !left.Equals(right);

        /// <summary>Allocates: for logs and the debugger only.</summary>
        public override string ToString() => IsOk ? "Ok(" + _value + ")" : "Error(" + _code + ")";
    }

    /// <summary>
    /// 64-bit FNV-1a hash of an asset key's UTF-8 bytes. 0 is reserved for "no id". Native clip, patch and track ids are
    /// different numbers; the engine maps between them.
    /// Build ids once (<c>static readonly</c>); hashing allocates nothing but still costs a loop. 8 bytes, blittable.
    /// </summary>
    [DebuggerDisplay("{ToString(),nq}")]
    [StructLayout(LayoutKind.Sequential)]
    public readonly struct KlangId : IEquatable<KlangId>
    {
        public const ulong FnvOffsetBasis = 14695981039346656037UL;
        public const ulong FnvPrime = 1099511628211UL;

        public readonly ulong Value;

        [MethodImpl(MethodImplOptions.AggressiveInlining)]
        public KlangId(ulong value) => Value = value;

        public static KlangId None => default;

        public bool IsValid
        {
            [MethodImpl(MethodImplOptions.AggressiveInlining)]
            get => Value != 0UL;
        }

        /// <summary>Hashes a name. Null or empty gives <see cref="None"/>.</summary>
        public static KlangId From(string? name) => name is null ? default : new KlangId(Hash(name.AsSpan()));

        public static KlangId From(ReadOnlySpan<char> name) => new KlangId(Hash(name));

        /// <summary>FNV-1a over the UTF-8 encoding of <paramref name="text"/>; a lone surrogate hashes as U+FFFD.</summary>
        public static ulong Hash(ReadOnlySpan<char> text)
        {
            if (text.IsEmpty) return 0UL;

            ulong hash = FnvOffsetBasis;
            for (int i = 0; i < text.Length; i++)
            {
                uint c = text[i];
                if (c < 0x80u)
                {
                    hash = Step(hash, c);
                    continue;
                }

                if (c >= 0xD800u && c <= 0xDFFFu)
                {
                    bool isPair = c <= 0xDBFFu && i + 1 < text.Length && text[i + 1] >= 0xDC00 && text[i + 1] <= 0xDFFF;
                    c = isPair ? 0x10000u + ((c - 0xD800u) << 10) + (text[++i] - 0xDC00u) : 0xFFFDu;
                }

                if (c < 0x800u)
                {
                    hash = Step(hash, 0xC0u | (c >> 6));
                }
                else
                {
                    if (c < 0x10000u)
                    {
                        hash = Step(hash, 0xE0u | (c >> 12));
                    }
                    else
                    {
                        hash = Step(hash, 0xF0u | (c >> 18));
                        hash = Step(hash, 0x80u | ((c >> 12) & 0x3Fu));
                    }

                    hash = Step(hash, 0x80u | ((c >> 6) & 0x3Fu));
                }

                hash = Step(hash, 0x80u | (c & 0x3Fu));
            }

            // 0 means "no id", so an input that hashes to 0 moves to the offset basis.
            return hash == 0UL ? FnvOffsetBasis : hash;
        }

        [MethodImpl(MethodImplOptions.AggressiveInlining)]
        private static ulong Step(ulong hash, uint utf8Byte) => unchecked((hash ^ utf8Byte) * FnvPrime);

        public bool Equals(KlangId other) => Value == other.Value;
        public override bool Equals(object? obj) => obj is KlangId other && Equals(other);
        public override int GetHashCode() => unchecked((int)(Value ^ (Value >> 32)));
        public static bool operator ==(KlangId left, KlangId right) => left.Value == right.Value;
        public static bool operator !=(KlangId left, KlangId right) => left.Value != right.Value;

        /// <summary>Allocates: for logs and the debugger only.</summary>
        public override string ToString() => "0x" + Value.ToString("X16");
    }

    /// <summary>
    /// The id of a real-time parameter (RTPC). A separate type from <see cref="KlangId"/>, so an event id cannot be passed
    /// where a parameter is expected. 8 bytes, blittable.
    /// </summary>
    [DebuggerDisplay("{ToString(),nq}")]
    [StructLayout(LayoutKind.Sequential)]
    public readonly struct KlangRtpcId : IEquatable<KlangRtpcId>
    {
        public readonly ulong Value;

        [MethodImpl(MethodImplOptions.AggressiveInlining)]
        public KlangRtpcId(ulong value) => Value = value;

        public static KlangRtpcId From(string? name) => new KlangRtpcId(KlangId.From(name).Value);

        // Built-in parameters: the components drive them and Klang Studio shows them as sliders.
        // Each literal is the FNV-1a hash of the property's own name; a unit test keeps the two equal.
        public static KlangRtpcId Velocity => new KlangRtpcId(0xDA19653EA580E9B2UL);
        public static KlangRtpcId Mass => new KlangRtpcId(0x49C558AECFEB7E91UL);
        public static KlangRtpcId Wetness => new KlangRtpcId(0xD50438A4DA2233D8UL);
        public static KlangRtpcId Tension => new KlangRtpcId(0x2153B6A1D68D08EDUL);
        public static KlangRtpcId RoomSize => new KlangRtpcId(0x1FE6160F08A40903UL);

        public bool IsValid
        {
            [MethodImpl(MethodImplOptions.AggressiveInlining)]
            get => Value != 0UL;
        }

        public bool Equals(KlangRtpcId other) => Value == other.Value;
        public override bool Equals(object? obj) => obj is KlangRtpcId other && Equals(other);
        public override int GetHashCode() => unchecked((int)(Value ^ (Value >> 32)));
        public static bool operator ==(KlangRtpcId left, KlangRtpcId right) => left.Value == right.Value;
        public static bool operator !=(KlangRtpcId left, KlangRtpcId right) => left.Value != right.Value;

        /// <summary>Allocates: for logs and the debugger only.</summary>
        public override string ToString() => "rtpc:0x" + Value.ToString("X16");
    }

    /// <summary>
    /// A playing event instance: slot index, generation and engine token. One event may own several native voices, so this
    /// is not a native <c>KlangVoiceId</c>; the engine keeps the mapping. Copy it freely; once the instance ends, the
    /// generation no longer matches and calls return <see cref="KlangError.StaleHandle"/>. The token changes on every
    /// engine start, so a handle kept across a domain reload is <see cref="KlangError.ForeignHandle"/>, never someone
    /// else's voice. 8 bytes, blittable: index in bits 0-23, generation in bits 24-47, token in bits 48-63.
    /// </summary>
    [DebuggerDisplay("{ToString(),nq}")]
    [StructLayout(LayoutKind.Sequential)]
    public readonly struct KlangHandle : IEquatable<KlangHandle>
    {
        public const int MaxIndex = 0xFFFFFF;
        private const int GenerationShift = 24;
        private const int TokenShift = 48;

        /// <summary>The packed value.</summary>
        public readonly ulong Raw;

        [MethodImpl(MethodImplOptions.AggressiveInlining)]
        public KlangHandle(ulong raw) => Raw = raw;

        /// <summary>Packs the parts; bits that do not fit are cut off. Generation 0 is never issued.</summary>
        [MethodImpl(MethodImplOptions.AggressiveInlining)]
        public static KlangHandle Create(int index, int generation, ushort engineToken)
            => new KlangHandle(((ulong)(uint)index & MaxIndex)
                | (((ulong)(uint)generation & MaxIndex) << GenerationShift)
                | ((ulong)engineToken << TokenShift));

        public static KlangHandle None => default;

        public int Index => (int)(Raw & MaxIndex);
        public int Generation => (int)((Raw >> GenerationShift) & MaxIndex);
        public ushort EngineToken => (ushort)(Raw >> TokenShift);

        /// <summary>Whether the handle was ever issued. Ask <c>IKlangEngine.IsPlaying</c> whether it is still alive.</summary>
        public bool IsAssigned
        {
            [MethodImpl(MethodImplOptions.AggressiveInlining)]
            get => Generation != 0;
        }

        public bool Equals(KlangHandle other) => Raw == other.Raw;
        public override bool Equals(object? obj) => obj is KlangHandle other && Equals(other);
        public override int GetHashCode() => unchecked((int)(Raw ^ (Raw >> 32)));
        public static bool operator ==(KlangHandle left, KlangHandle right) => left.Raw == right.Raw;
        public static bool operator !=(KlangHandle left, KlangHandle right) => left.Raw != right.Raw;

        /// <summary>Allocates: for logs and the debugger only.</summary>
        public override string ToString() => IsAssigned ? "voice " + Index + "#" + Generation + "@" + EngineToken : "voice none";
    }

    /// <summary>
    /// The 16 rows and columns of the material matrix, with the ids of SPEC_02 and <c>KLANG_MATERIAL_*</c>. Values are
    /// serialized in assets and sent to native code: never renumber. Wet, gravel or snow is a modifier on top of a pair.
    /// </summary>
    public enum KlangMaterialKind : byte
    {
        WoodSoft = 0,
        /// <summary>Also the beech mallet.</summary>
        WoodHard = 1,
        HollowPlank = 2,
        EnamelPot = 3,
        ThinTin = 4,
        HeavySteel = 5,
        PlasticHard = 6,
        Rubber = 7,
        /// <summary>Also a bare hand or foot.</summary>
        ClaySkinSlap = 8,
        ClothWool = 9,
        PlasterWall = 10,
        /// <summary>What a collider without any material resolves to.</summary>
        StoneConcrete = 11,
        CeramicGlass = 12,
        GrassFoliage = 13,
        GravelDirt = 14,
        WaterSurface = 15,
    }

    /// <summary>Built-in buses, with the ids of <c>KLANG_BUS_*</c>. Custom buses run from <see cref="FirstCustom"/> to 31.</summary>
    public enum KlangBusKind : byte
    {
        Master = 0,
        Music = 1,
        Sfx = 2,
        Foley = 3,
        Voice = 4,
        Ambience = 5,
        ReverbSend = 6,
        DelaySend = 7,
        FirstCustom = 8,
    }

    /// <summary>When a scheduled start, stop or transition happens on the music clock; the values of <c>KLANG_QUANTIZE_*</c>.</summary>
    public enum KlangQuantize : byte
    {
        Immediate = 0,
        NextBeat = 1,
        NextBar = 2,
        NextMarker = 3,
    }

    /// <summary>How a voice is placed; the values of <c>KLANG_SPATIAL_*</c>. Room reflections and reverb are sends, not a mode.</summary>
    public enum KlangSpatialMode : byte
    {
        /// <summary>No position.</summary>
        Flat2D = 0,
        /// <summary>Distance attenuation and panning, for speakers.</summary>
        StereoPan = 1,
        /// <summary>Distance attenuation and binaural cues (ITD, ILD, elevation), for headphones.</summary>
        Hrtf = 2,
    }

    /// <summary>
    /// One listener-only room estimate, written by the acoustic scanner. 128 bytes, blittable, Burst-safe: explicit fields
    /// instead of arrays, so there is nothing to pin or allocate. It is not a native struct: SPEC_02's per-emitter
    /// <c>KlangAcousticProbeData</c> and SPEC_01's <c>KlangAcousticState</c> are filled from it field by field, never cast.
    /// Axis order is +X, -X, +Y, -Y, +Z, -Z in world space. Distances are metres, times are seconds.
    /// </summary>
    [StructLayout(LayoutKind.Sequential, Pack = 4)]
    public struct KlangAcousticProbeSnapshot
    {
        /// <summary>Written by the producer; the engine refuses a snapshot of another size.</summary>
        public int StructSize;
        /// <summary>Goes up with every completed scan, so the audio side can skip a snapshot it has already seen.</summary>
        public uint Sequence;

        public float ListenerX, ListenerY, ListenerZ;
        public float VolumeCubicMetres;
        public float SurfaceSquareMetres;
        /// <summary>0 = closed room, 1 = open sky.</summary>
        public float Openness;

        /// <summary>First hit on each axis; 0 is a miss.</summary>
        public float DistancePosX, DistanceNegX, DistancePosY, DistanceNegY, DistancePosZ, DistanceNegZ;

        /// <summary>Broadband reflection gain (0..1) of the first hit on each axis; 0 for a miss.</summary>
        public float ReflectPosX, ReflectNegX, ReflectPosY, ReflectNegY, ReflectPosZ, ReflectNegZ;

        /// <summary>Mean absorption (0..1): low is below 500 Hz, mid is 500 Hz to 4 kHz, high is above.</summary>
        public float AbsorptionLow, AbsorptionMid, AbsorptionHigh;
        public float Rt60Low, Rt60Mid, Rt60High;

        public float PreDelay;
        public float EarlyGain;
        public float LateGain;
        /// <summary>0..1, from how many rays agreed; the engine crossfades more slowly when it is low.</summary>
        public float Confidence;
        public float Reserved0, Reserved1;

        public const int ExpectedSize = 128;
    }
}
