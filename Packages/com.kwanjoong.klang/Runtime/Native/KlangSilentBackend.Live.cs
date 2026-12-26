#nullable enable
using System;
using static Klang.Native.KlangAbi;

namespace Klang.Native
{
    internal sealed unsafe partial class KlangSilentBackend
    {
        /// <summary>The bits of <see cref="NativeEngineInfo.capabilities"/> that this file makes good on.</summary>
        private const uint LiveCapabilities = KLANG_CAP_LIVE_TELEMETRY;

        private const uint LiveFlags = KLANG_LIVE_FLAG_VOICES | KLANG_LIVE_FLAG_STAGES | KLANG_LIVE_FLAG_PATHS;
        /// <summary>By slot, the engine whose voices somebody watches.</summary>
        private readonly ulong[] _watched = new ulong[KLANG_MAX_ENGINES];

        internal override int SetLiveTelemetry(ulong engine, uint flags)
        {
            if (Find(engine) == null) return KLANG_STATUS_INVALID_ENGINE;
            if ((flags & ~LiveFlags) != 0) return KLANG_STATUS_INVALID_ARGUMENT;
            _watched[(uint)engine - SlotBase] = (flags & KLANG_LIVE_FLAG_VOICES) != 0 ? engine : 0UL;
            return KLANG_STATUS_OK;
        }

        /// <summary>Nothing is rendered, so there are no stage times and nothing to count.</summary>
        internal override int Stats(ulong engine, NativeEngineStats* stats)
        {
            *stats = new NativeEngineStats { struct_size = (uint)sizeof(NativeEngineStats) };
            return Check(engine);
        }

        /// <summary>Voices in the order of their slots. All of them count as heard at full level.</summary>
        internal override int ReadVoices(ulong engine, NativeVoiceRecord* records, uint capacity, out uint count)
        {
            count = 0;
            Engine? e = Find(engine);
            if (e == null) return KLANG_STATUS_INVALID_ENGINE;
            if (capacity > 0 && records == null) return KLANG_STATUS_NULL_POINTER;
            if (_watched[(uint)engine - SlotBase] != engine) return KLANG_STATUS_OK;
            ulong now = Now(e);
            for (int i = 0; i < MaxVoices && count < capacity; i++)
            {
                ref readonly Voice voice = ref e.Voices[i];
                if (!voice.Live) continue;
                records[count++] = new NativeVoiceRecord
                {
                    voice = VoiceId(e, i), user_data = voice.UserData, source = voice.Source, source_kind = voice.SourceKind, bus = voice.Bus,
                    state = voice.Paused ? KLANG_VOICE_STATE_PAUSED : voice.Start > now ? KLANG_VOICE_STATE_PENDING : KLANG_VOICE_STATE_REAL,
                    age_s = (now - Math.Min(now, voice.Start)) / (float)e.Config.sample_rate,
                };
            }

            return KLANG_STATUS_OK;
        }
    }
}
