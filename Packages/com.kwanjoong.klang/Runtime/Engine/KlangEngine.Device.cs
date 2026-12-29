#nullable enable
using System;
using Klang.Native;

namespace Klang
{
    public sealed unsafe partial class KlangEngine
    {
        /// <summary>Rate of the current device. SampleRate and scheduled commands use the mix clock.</summary>
        public int OutputSampleRate { get; private set; }

        /// <summary>Raised after reconnecting, including changes that preserve playback and handles.</summary>
        public event Action<int>? OutputChanged;

        // Unity detaches the mixer first. The rate converter belongs to the final output so
        // every stem, pending transition and sample still shares exactly one engine clock.
        internal void RebindDevice(int rate)
        {
            if (_disposed || _engine == 0) return;
            bool changed = rate > 0 && rate != OutputSampleRate;
            if (changed)
            {
                // Preserve the existing cold-start behaviour and support older native plug-ins.
                if (!Has(KlangAbi.KLANG_CAP_OUTPUT_RATE) || (_activeCount == 0 && _music == null && _output != null))
                {
                    if (Rebuild() == KlangError.None) OutputChanged?.Invoke(OutputSampleRate);
                    return;
                }

                if (_output != null) _output.Release();
                int status = _api.SetOutputRate(_engine, (uint)rate);
                // A managed filter can still be finishing its last callback. Keep the
                // output detached and try on the next frame without blocking either thread.
                if (status == KlangAbi.KLANG_STATUS_RENDER_BUSY && _output != null)
                {
                    _output.RetryDeviceChange();
                    return;
                }
                if (status != KlangAbi.KLANG_STATUS_OK)
                {
                    _state = KlangEngineState.Faulted;
                    KlangLog.Failure(KlangResult.FromNative(status).Error, "SetOutputRate");
                    return;
                }

                OutputSampleRate = rate;
                NativeEngineInfo info;
                if (_api.Info(_engine, &info) == KlangAbi.KLANG_STATUS_OK) _nativeBytes = (long)info.memory_bytes;
            }

            if (_state != KlangEngineState.Suspended && _output != null && _output.Rebind() != KlangError.None)
            {
                _state = KlangEngineState.Faulted;
                return;
            }
            OutputChanged?.Invoke(OutputSampleRate);
        }
    }
}
