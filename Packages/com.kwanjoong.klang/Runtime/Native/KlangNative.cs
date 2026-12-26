#nullable enable
using System.Runtime.InteropServices;

namespace Klang.Native
{
    /// <summary>Raw C ABI. Read every status with <see cref="KlangResult.FromNative"/>. Engine handles are generational, 0 is none.</summary>
    internal static unsafe partial class KlangNative
    {
#if UNITY_IOS && !UNITY_EDITOR
        internal const string Lib = "__Internal";
#else
        // One library: klang-ffi is linked into the Unity plug-in, whose file name must start with "audioplugin".
        internal const string Lib = "audioplugin_klang";
#endif
        [DllImport(Lib)] internal static extern uint klang_abi_version();
        [DllImport(Lib)] internal static extern uint klang_struct_size(uint index);
        /// <summary>Audio thread. Fills the buffer with silence on every error, a stale handle included.</summary>
        [DllImport(Lib)] internal static extern int klang_engine_render_interleaved_f32(ulong engine, float* output, uint frames, uint channels);
        [DllImport(Lib)] internal static extern int klang_pcm_stream_write_f32(ulong engine, ulong stream, float* pcm, uint frames, out uint written);
        /// <summary>Connects the engine to the mixer effect and returns a token, or 0.</summary>
        [DllImport(Lib)] internal static extern ulong klang_unity_plugin_bind_engine(ulong engine);
        /// <summary>Negative: a render call is still running, so keep the engine alive and call again.</summary>
        [DllImport(Lib)] internal static extern int klang_unity_plugin_unbind_callback(ulong token);
    }
}
