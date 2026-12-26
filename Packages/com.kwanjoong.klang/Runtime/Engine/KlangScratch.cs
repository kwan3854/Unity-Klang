#nullable enable
using System;
using Klang.Native;
using Unity.Collections;
using Unity.Collections.LowLevel.Unsafe;

namespace Klang
{
    /// <summary>Unmanaged buffers for the calls of one frame. Allocated once, so nothing is pinned and nothing is collected.</summary>
    internal sealed unsafe class KlangScratch : IDisposable
    {
        internal const int CommandCapacity = 128, EventCapacity = 256, VoiceCapacity = (int)KlangAbi.KLANG_MAX_VIRTUAL_VOICES;

        private NativeArray<byte> _memory;
        internal readonly NativeVoiceCommand* Commands;
        internal readonly NativeSpatialParams* Spatial;
        internal readonly ulong* VoiceIds;
        internal readonly NativeEvent* Events;
        internal readonly NativeMeterFrame* Meters;
        internal readonly NativeVoiceEnvelope* Envelopes;

        internal KlangScratch()
        {
            // Every size is a multiple of 8, so each block starts aligned.
            int size = CommandCapacity * sizeof(NativeVoiceCommand) + VoiceCapacity * (sizeof(NativeSpatialParams) + sizeof(ulong) + sizeof(NativeVoiceEnvelope))
                + EventCapacity * sizeof(NativeEvent) + (int)KlangAbi.KLANG_MAX_BUSES * sizeof(NativeMeterFrame);
            _memory = new NativeArray<byte>(size, Allocator.Persistent);
            byte* at = (byte*)_memory.GetUnsafePtr();
            Commands = (NativeVoiceCommand*)at; at += CommandCapacity * sizeof(NativeVoiceCommand);
            VoiceIds = (ulong*)at; at += VoiceCapacity * sizeof(ulong);
            Envelopes = (NativeVoiceEnvelope*)at; at += VoiceCapacity * sizeof(NativeVoiceEnvelope);
            Events = (NativeEvent*)at; at += EventCapacity * sizeof(NativeEvent);
            Meters = (NativeMeterFrame*)at; at += KlangAbi.KLANG_MAX_BUSES * sizeof(NativeMeterFrame);
            Spatial = (NativeSpatialParams*)at;
        }

        public void Dispose() { if (_memory.IsCreated) _memory.Dispose(); }
    }
}
