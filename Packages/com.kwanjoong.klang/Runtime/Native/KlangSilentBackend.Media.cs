#nullable enable
using static Klang.Native.KlangAbi;

namespace Klang.Native
{
    internal sealed unsafe partial class KlangSilentBackend
    {
        /// <summary>The bits of <see cref="NativeEngineInfo.capabilities"/> that this file makes good on.</summary>
        private const uint MediaCapabilities = 0;

        private static int ClipSlot(ulong clip) => (int)((uint)clip - 1u);

        private static int FindClip(Engine e, ulong clip)
        {
            int slot = ClipSlot(clip);
            return (uint)slot < (uint)e.Clips.Length && e.Clips[slot].Live && e.Clips[slot].Generation == (uint)(clip >> 32) ? slot : -1;
        }

        internal override int ClipCreate(ulong engine, NativeClipDesc* desc, void* pcm, out ulong clip)
        {
            clip = 0;
            Engine? e = Find(engine);
            if (e == null) return KLANG_STATUS_INVALID_ENGINE;
            if (desc->channels - 1u > 1u || desc->frame_count == 0) return KLANG_STATUS_UNSUPPORTED_FORMAT;
            for (int i = 0; i < e.Clips.Length; i++)
            {
                if (e.Clips[i].Live) continue;
                e.Clips[i] = new Clip { Generation = e.Clips[i].Generation + 1, Live = true, Frames = desc->frame_count, Rate = desc->sample_rate, UserData = desc->user_data };
                clip = ((ulong)e.Clips[i].Generation << 32) | (uint)(i + 1);
                return KLANG_STATUS_OK;
            }

            return KLANG_STATUS_CAPACITY_EXCEEDED;
        }

        internal override int ClipDestroy(ulong engine, ulong clip)
        {
            Engine? e = Find(engine);
            if (e == null) return KLANG_STATUS_INVALID_ENGINE;
            int slot = FindClip(e, clip);
            if (slot < 0) return KLANG_STATUS_INVALID_HANDLE;
            EndSource(e, KLANG_SOURCE_CLIP, clip);
            e.Clips[slot].Live = false;
            Push(e, new NativeEvent { kind = KLANG_EVENT_CLIP_RELEASED, sample_time = e.Clock, user_data = e.Clips[slot].UserData });
            return KLANG_STATUS_OK;
        }

        internal override int StreamingDefault(NativeStreamingConfig* config)
        {
            *config = default;
            return KLANG_STATUS_NOT_IMPLEMENTED;
        }

        internal override int SetStreaming(ulong engine, NativeStreamingConfig* config) => Missing(engine);

        internal override int ClipCreateEncoded(ulong engine, NativeEncodedClipDesc* desc, void* data, ulong bytes, out ulong clip)
        {
            clip = 0;
            return Missing(engine);
        }

        internal override int ClipCreateFile(ulong engine, NativeEncodedClipDesc* desc, byte* path, ulong offset, ulong bytes, out ulong clip)
        {
            clip = 0;
            return Missing(engine);
        }
    }
}
