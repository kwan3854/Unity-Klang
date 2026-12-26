#nullable enable
using static Klang.Native.KlangAbi;

namespace Klang.Native
{
    internal sealed unsafe partial class KlangSilentBackend
    {
        /// <summary>The bits of <see cref="NativeEngineInfo.capabilities"/> that this file makes good on.</summary>
        private const uint AdmissionCapabilities = 0;

        internal override int HdrDefault(NativeHdrConfig* config)
        {
            *config = default;
            return KLANG_STATUS_NOT_IMPLEMENTED;
        }

        internal override int SetHdr(ulong engine, NativeHdrConfig* config) => Missing(engine);

        internal override int RulesDefault(NativeEventRules* rules)
        {
            *rules = default;
            return KLANG_STATUS_NOT_IMPLEMENTED;
        }

        internal override int EventDefine(ulong engine, uint id, NativeEventRules* rules, NativeModRoute* routes, uint routeCount) => Missing(engine);
        internal override int GroupDefine(ulong engine, uint group, uint maxInstances, uint stealPolicy) => Missing(engine);

        internal override int InstanceBegin(ulong engine, NativeInstanceDesc* desc, NativeSpatialParams* spatial, out ulong instance, NativeAdmission* admission)
        {
            instance = 0;
            *admission = default;
            return Missing(engine);
        }

        internal override int InstanceStop(ulong engine, ulong instance, float fadeMs) => Missing(engine);
        internal override int InstanceRtpcs(ulong engine, ulong instance, NativeParamValue* values, uint count) => Missing(engine);
        internal override int CurveDefine(ulong engine, uint curve, float* points, uint count) => Missing(engine);
        internal override int RtpcDefine(ulong engine, uint rtpc, NativeRtpcDesc* desc) => Missing(engine);

        internal override int ModulatorDefault(uint kind, NativeModulatorDesc* desc)
        {
            *desc = default;
            return KLANG_STATUS_NOT_IMPLEMENTED;
        }

        internal override int ModulatorDefine(ulong engine, uint modulator, NativeModulatorDesc* desc) => Missing(engine);
    }
}
