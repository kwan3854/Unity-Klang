#nullable enable
using Klang.Authoring;
using Klang.Native;

namespace Klang
{
    /// <summary>
    /// The HDR window: the loudest sounds decide what is loud, and quieter ones step back instead of everything being
    /// limited. The mixer asset configures it; what the game sets replaces that until the engine is disposed.
    /// </summary>
    public sealed unsafe partial class KlangEngine
    {
        private KlangHdrSettings _hdr; // what the game asked for
        private bool _hasHdr, _hdrSent, _hdrDirty;
        private float _hdrSizeDb; // 0 while there is no window

        public KlangResult SetHdr(in KlangHdrSettings settings)
        {
            if (!Has(KlangAbi.KLANG_CAP_HDR)) return Missing;
            if (settings.Enabled && !IsFinite(settings)) return KlangError.NotFinite;
            if (settings.Enabled && !KlangModulationRules.IsValid(settings)) return KlangError.InvalidArgument;
            _hdr = settings;
            _hasHdr = true;
            return SendHdr();
        }

        private static bool IsFinite(in KlangHdrSettings s)
            => float.IsFinite(s.WindowTopDb) && float.IsFinite(s.WindowSizeDb) && float.IsFinite(s.MaxTopDb) && float.IsFinite(s.Strength)
                && float.IsFinite(s.AttackMs) && float.IsFinite(s.HoldMs) && float.IsFinite(s.ReleaseDbPerSecond) && float.IsFinite(s.KneeDb);

        private KlangResult SendHdr()
        {
            _hdrDirty = false;
            KlangHdrSettings from = _hasHdr ? _hdr : _mixer.Hdr;
            // Without a window so far there is none to take away, and the engine stays exactly as it was without HDR.
            if (!Has(KlangAbi.KLANG_CAP_HDR) || (!from.Enabled && !_hdrSent)) return KlangResult.Ok;
            NativeHdrConfig config; // names the buses that take part: effects, Foley and ambience
            _api.HdrDefault(&config);
            config.flags = from.Enabled ? KlangAbi.KLANG_HDR_FLAG_ENABLE : 0u;
            if (from.Enabled)
            {
                (config.window_top_db, config.window_size_db, config.max_top_db, config.strength) = (from.WindowTopDb, from.WindowSizeDb, from.MaxTopDb, from.Strength);
                (config.attack_ms, config.hold_ms, config.release_db_per_s, config.knee_db) = (from.AttackMs, from.HoldMs, from.ReleaseDbPerSecond, from.KneeDb);
            }

            int status = _api.SetHdr(_engine, &config);
            _hdrDirty = status == KlangAbi.KLANG_STATUS_COMMAND_RING_FULL; // the next frame sends it again
            if (status == KlangAbi.KLANG_STATUS_OK) (_hdrSent, _hdrSizeDb) = (true, from.Enabled ? from.WindowSizeDb : 0f);
            return _hdrDirty ? KlangResult.Ok : KlangResult.FromNative(status);
        }

        /// <summary>False without a window, and with a library that does not report where it is.</summary>
        public bool TryReadHdr(out float windowTopDb, out float windowBottomDb)
        {
            windowTopDb = windowBottomDb = 0f;
            if (_engine == 0UL || _hdrSizeDb <= 0f) return false;
            var stats = new NativeEngineStats { struct_size = (uint)sizeof(NativeEngineStats) };
            if (_api.Stats(_engine, &stats) != KlangAbi.KLANG_STATUS_OK) return false;
            windowTopDb = stats.hdr_window_top_db;
            windowBottomDb = windowTopDb - _hdrSizeDb;
            return true;
        }

        partial void StartHdr()
        {
            _hdrSent = _hdrDirty = false;
            _hdrSizeDb = 0f;
        }

        partial void UpdateHdr()
        {
            if (_hdrDirty) SendHdr();
        }
    }
}
