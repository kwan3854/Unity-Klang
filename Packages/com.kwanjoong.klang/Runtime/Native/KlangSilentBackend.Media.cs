#nullable enable
using static Klang.Native.KlangAbi;

namespace Klang.Native
{
    internal sealed unsafe partial class KlangSilentBackend
    {
        /// <summary>The bits of <see cref="NativeEngineInfo.capabilities"/> that this file makes good on.</summary>
        private const uint MediaCapabilities = KLANG_CAP_ENCODED_CLIPS | KLANG_CAP_CODEC_VORBIS | KLANG_CAP_CODEC_OPUS;
        private readonly ulong[] _streamingEngine = new ulong[KLANG_MAX_ENGINES];
        private readonly uint[] _streamLimit = new uint[KLANG_MAX_ENGINES];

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
            if (config == null) return KLANG_STATUS_NULL_POINTER;
            *config = new NativeStreamingConfig { struct_size = (uint)sizeof(NativeStreamingConfig), max_streams = 16, ring_frames = 1 << 14, refill_frames = 4096, head_ms = 200f };
            return KLANG_STATUS_OK;
        }

        internal override int SetStreaming(ulong engine, NativeStreamingConfig* config)
        {
            if (Find(engine) == null) return KLANG_STATUS_INVALID_ENGINE;
            if (config == null) return KLANG_STATUS_NULL_POINTER;
            if (config->struct_size != sizeof(NativeStreamingConfig)) return KLANG_STATUS_ABI_MISMATCH;
            uint frames = config->ring_frames;
            if (config->flags != 0 || config->max_streams > 32 || frames < 8192 || frames > 262144 || (frames & (frames - 1)) != 0 ||
                config->refill_frames < 256 || config->refill_frames > frames / 4 || !(config->head_ms >= 50 && config->head_ms <= 1000)) return KLANG_STATUS_INVALID_ARGUMENT;
            _streamingEngine[(uint)engine - SlotBase] = engine;
            _streamLimit[(uint)engine - SlotBase] = config->max_streams;
            return KLANG_STATUS_OK;
        }

        private int Encoded(ulong engine, NativeEncodedClipDesc* d, bool file, ulong bytes, out ulong clip)
        {
            clip = 0;
            Engine? e = Find(engine);
            if (e == null) return KLANG_STATUS_INVALID_ENGINE;
            if (d == null) return KLANG_STATUS_NULL_POINTER;
            if (d->struct_size != sizeof(NativeEncodedClipDesc)) return KLANG_STATUS_ABI_MISMATCH;
            if (d->storage < (file ? 2u : 1u) || d->storage > 3 || d->frame_count == 0 || d->frame_count > uint.MaxValue ||
                d->channels - 1u > 1u || d->sample_rate < 8000 || d->sample_rate > 192000 || (d->storage == 3 && d->sample_rate != 48000) ||
                d->flags > (file ? 0u : 1u) || d->loop_end_frame > d->frame_count ||
                d->loop_start_frame >= (d->loop_end_frame == 0 ? d->frame_count : d->loop_end_frame)) return KLANG_STATUS_INVALID_ARGUMENT;
            bool stream = d->storage != KLANG_STORAGE_ADPCM_RAM;
            uint slot = (uint)engine - SlotBase;
            if (stream && (_streamingEngine[slot] != engine || _streamLimit[slot] == 0)) return KLANG_STATUS_INVALID_STATE;
            if (!stream && (d->frame_count + 504) / 505 * 256 * d->channels != bytes) return KLANG_STATUS_UNSUPPORTED_FORMAT;
            var pcm = new NativeClipDesc { channels = d->channels, frame_count = d->frame_count, sample_rate = d->sample_rate, user_data = d->user_data };
            int status = ClipCreate(engine, &pcm, null, out clip);
            if (stream && status == 0) Push(e, new NativeEvent { kind = KLANG_EVENT_CLIP_READY, sample_time = e.Clock, user_data = d->user_data });
            return status;
        }

        internal override int ClipCreateEncoded(ulong engine, NativeEncodedClipDesc* desc, void* data, ulong bytes, out ulong clip)
        {
            clip = 0;
            if (data == null || bytes == 0) return KLANG_STATUS_INVALID_ARGUMENT;
            return Encoded(engine, desc, false, bytes, out clip);
        }

        internal override int ClipCreateFile(ulong engine, NativeEncodedClipDesc* desc, byte* path, ulong offset, ulong bytes, out ulong clip)
        {
            clip = 0;
            if (path == null || *path == 0 || offset + bytes < offset) return KLANG_STATUS_INVALID_ARGUMENT;
            return Encoded(engine, desc, true, bytes, out clip);
        }
    }
}
