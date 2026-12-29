#nullable enable
using System;
using System.Collections.Generic;
using System.IO;
using System.Reflection;
using System.Runtime.InteropServices;
using System.Text.RegularExpressions;
using Klang.Acoustics;
using Klang.Authoring;
using Klang.Components;
using Klang.Native;
using Klang.Output;
using NUnit.Framework;
using Unity.Collections.LowLevel.Unsafe;
using UnityEditor;
using UnityEngine;
using UnityEngine.TestTools;
using UnityEngine.TestTools.Constraints;
using Is = UnityEngine.TestTools.Constraints.Is;
using Object = UnityEngine.Object;

namespace Klang.Tests
{
    /// <summary>
    /// Gate U7 (the binding equals klang.h), gate U5 (nothing survives a lifecycle), the rules that keep the audio thread
    /// free of managed code, and 0 B per frame. Everything runs without the native library; the tests that need it are
    /// ignored with a message when it was not built.
    /// </summary>
    public sealed unsafe class KlangEngineLifecycleTests
    {
        private const float Tick = 1f / 60f;
        private readonly List<Object> _assets = new List<Object>();
        private readonly List<KlangEngine> _engines = new List<KlangEngine>();
        private float[] _pcm = Array.Empty<float>();

        [TearDown]
        public void TearDown()
        {
            foreach (KlangEngine engine in _engines) engine.Dispose();
            _engines.Clear();
            foreach (Object asset in _assets) if (asset != null) Object.DestroyImmediate(asset);
            _assets.Clear();
            Assert.That(KlangSilentBackend.Instance.LiveEngines, Is.Zero, "a test left a silent engine behind");
        }

        // ---- Gate U7: the binding and the header ------------------------------------------------------------------

        private static string Header()
        {
            string? package = UnityEditor.PackageManager.PackageInfo.FindForAssembly(typeof(KlangEngine).Assembly)?.resolvedPath;
            string path = Path.GetFullPath(Path.Combine(package ?? ".", "..", "..", "native", "klang-ffi", "include", "klang.h"));
            if (!File.Exists(path)) Assert.Ignore("klang.h is only in the repository, not in an installed package: " + path);
            return Regex.Replace(File.ReadAllText(path), @"/\*.*?\*/", "", RegexOptions.Singleline);
        }

        private static readonly Dictionary<string, (int size, Type type)> Scalars = new Dictionary<string, (int, Type)>
        {
            ["uint32_t"] = (4, typeof(uint)), ["int32_t"] = (4, typeof(int)), ["float"] = (4, typeof(float)), ["uint64_t"] = (8, typeof(ulong)), ["double"] = (8, typeof(double)),
            ["KlangEngineHandle"] = (8, typeof(ulong)), ["KlangVoiceId"] = (8, typeof(ulong)), ["KlangClipId"] = (8, typeof(ulong)), ["KlangSynthId"] = (8, typeof(ulong)),
            ["KlangPcmStreamId"] = (8, typeof(ulong)), ["KlangMusicTrackId"] = (8, typeof(ulong)), ["KlangInstanceId"] = (8, typeof(ulong)), ["KlangBusId"] = (4, typeof(uint)),
        };

        private static Type Mirror(string cName)
            => typeof(KlangNative).Assembly.GetType("Klang.Native.Native" + cName.Substring("Klang".Length)) ?? throw new AssertionException("no C# struct for " + cName);

        [Test]
        public void U7_EveryStructHasTheSizeFieldsAndOffsetsOfTheHeader()
        {
            string header = Header();
            var sizes = new Dictionary<string, int>();
            foreach (Match m in Regex.Matches(header, @"KLANG_ASSERT_SIZE\((Klang\w+),\s*(\d+)\)")) sizes[m.Groups[1].Value] = int.Parse(m.Groups[2].Value);
            MatchCollection structs = Regex.Matches(header, @"typedef struct (Klang\w+) \{(.*?)\} \1;", RegexOptions.Singleline);
            Assert.That(structs.Count, Is.EqualTo(41));
            Assert.That(KlangNativeBackend.StructSizes.Length, Is.EqualTo(structs.Count));

            for (int s = 0; s < structs.Count; s++)
            {
                string name = structs[s].Groups[1].Value;
                Type type = Mirror(name);
                Assert.That(type.IsLayoutSequential, name);
                Assert.That(UnsafeUtility.IsBlittable(type), name + " must be blittable");
                var expected = new List<string>();
                int offset = 0;
                foreach (Match field in Regex.Matches(structs[s].Groups[2].Value, @"(\w+)\s+(\w+)(?:\[(\w+)\])?;"))
                {
                    (int size, Type scalar) = Scalars[field.Groups[1].Value];
                    int count = !field.Groups[3].Success ? 1 : int.TryParse(field.Groups[3].Value, out int literal) ? literal : (int)Constant(field.Groups[3].Value);
                    Assert.That(offset % size, Is.Zero, name + "." + field.Groups[2].Value + " would need padding");
                    expected.Add(field.Groups[2].Value + " " + scalar.Name + "[" + count + "] @" + offset);
                    offset += size * count;
                }

                var actual = new List<string>();
                foreach (FieldInfo field in type.GetFields(BindingFlags.Instance | BindingFlags.Public | BindingFlags.NonPublic))
                {
                    var array = field.GetCustomAttribute<System.Runtime.CompilerServices.FixedBufferAttribute>();
                    actual.Add(field.Name + " " + (array != null ? array.ElementType : field.FieldType).Name + "[" + (array != null ? array.Length : 1) + "] @" + UnsafeUtility.GetFieldOffset(field));
                }

                Assert.That(actual, Is.EqualTo(expected), name);
                Assert.That(sizes[name], Is.EqualTo(offset), name + " in klang.h");
                Assert.That(UnsafeUtility.SizeOf(type), Is.EqualTo(offset), name + " in C#");
                Assert.That(KlangNativeBackend.StructSizes[s], Is.EqualTo(offset), name + ": StructSizes is not in header order");
            }
        }

        private static long Constant(string name)
        {
            FieldInfo field = typeof(KlangAbi).GetField(name, BindingFlags.Static | BindingFlags.NonPublic | BindingFlags.Public) ?? throw new AssertionException("KlangAbi has no " + name);
            return Convert.ToInt64(field.GetRawConstantValue());
        }

        [Test]
        public void U7_EveryConstantOfTheHeaderExistsWithTheSameValue()
        {
            string header = Header();
            var seen = new HashSet<string>();
            foreach (Match block in Regex.Matches(header, @"\benum\b[^{;]*\{(.*?)\}", RegexOptions.Singleline))
            {
                foreach (string entry in block.Groups[1].Value.Split(','))
                {
                    Match m = Regex.Match(entry, @"^\s*(KLANG_\w+)\s*=\s*(.+?)\s*$", RegexOptions.Singleline);
                    if (!m.Success) { Assert.That(entry.Trim(), Is.Empty, "an entry without a value"); continue; }
                    Match shift = Regex.Match(m.Groups[2].Value, @"^1u?\s*<<\s*(\d+)$");
                    string literal = m.Groups[2].Value.TrimEnd('u', 'U');
                    long value = shift.Success ? 1L << int.Parse(shift.Groups[1].Value) : literal.StartsWith("0x", StringComparison.Ordinal) ? Convert.ToInt64(literal, 16) : long.Parse(literal);
                    Assert.That(Constant(m.Groups[1].Value), Is.EqualTo(value), m.Groups[1].Value);
                    seen.Add(m.Groups[1].Value);
                }
            }

            var extra = new List<string>();
            foreach (FieldInfo field in typeof(KlangAbi).GetFields(BindingFlags.Static | BindingFlags.NonPublic | BindingFlags.Public)) if (field.IsLiteral && !seen.Contains(field.Name)) extra.Add(field.Name);
            Assert.That(extra, Is.Empty, "constants that klang.h does not have");
            Assert.That(seen.Count, Is.EqualTo(376));
            Assert.That(seen, Does.Contain("KLANG_CAP_OUTPUT_RATE"));
            Assert.That(seen, Does.Contain("KLANG_CAP_CLIP_END_FADE"));
            Assert.That(seen, Does.Contain("KLANG_VOICE_FLAG_FADE_AT_END"));
        }

        [Test]
        public void U7_EveryFunctionOfTheHeaderIsBoundWithTheSameSignature()
        {
            string header = Header();
            var expected = new SortedDictionary<string, string>();
            foreach (Match m in Regex.Matches(header, @"^KLANG_API\s+([^\n(]+?)\s*(\w+)\(([^)]*)\);", RegexOptions.Multiline))
            {
                string signature = CType(m.Groups[1].Value);
                if (m.Groups[3].Value.Trim() != "void") foreach (string argument in m.Groups[3].Value.Split(',')) signature += ", " + CType(Regex.Replace(argument.Trim(), @"\s*\w+$", ""));
                expected.Add(m.Groups[2].Value, signature);
            }

            Assert.That(expected.Count, Is.EqualTo(81));
            Assert.That(expected.ContainsKey("klang_engine_set_output_rate"), Is.True);
            var actual = new SortedDictionary<string, string>();
            foreach (MethodInfo method in typeof(KlangNative).GetMethods(BindingFlags.Static | BindingFlags.NonPublic | BindingFlags.Public | BindingFlags.DeclaredOnly))
            {
                var import = method.GetCustomAttribute<DllImportAttribute>();
                if (import == null || method.Name.StartsWith("klang_unity_plugin_", StringComparison.Ordinal)) continue;
                Assert.That(import.Value, Is.EqualTo("audioplugin_klang"));
                string signature = Width(method.ReturnType);
                foreach (ParameterInfo parameter in method.GetParameters())
                {
                    Assert.That(typeof(Delegate).IsAssignableFrom(parameter.ParameterType), Is.False, method.Name + " would hand managed code to native threads");
                    signature += ", " + Width(parameter.ParameterType);
                }

                actual.Add(method.Name, signature);
            }

            Assert.That(actual, Is.EqualTo(expected));
        }

        private static string CType(string c)
        {
            c = c.Replace("const", "").Trim();
            if (c.EndsWith("*", StringComparison.Ordinal)) return "pointer";
            if (c == "void") return "void";
            return c == "KlangStatus" ? "i4" : c == "float" ? "f4" : c == "int32_t" ? "i4" : "u" + Scalars[c].size;
        }

        private static string Width(Type type)
        {
            if (type.IsPointer || type.IsByRef || type == typeof(IntPtr)) return "pointer";
            if (type == typeof(void)) return "void";
            return type == typeof(int) ? "i4" : type == typeof(uint) ? "u4" : type == typeof(ulong) ? "u8" : type == typeof(float) ? "f4" : type.Name;
        }

        [Test]
        public void U7_PublicEnumsAndStatusMappingFollowTheHeader()
        {
            foreach (KlangCapabilityTier tier in Enum.GetValues(typeof(KlangCapabilityTier))) Assert.That(Constant("KLANG_TIER_" + Snake(tier.ToString())), Is.EqualTo((long)tier));
            foreach (KlangMaterialKind material in Enum.GetValues(typeof(KlangMaterialKind))) Assert.That(Constant("KLANG_MATERIAL_" + Snake(material.ToString())), Is.EqualTo((long)material));
            Assert.That(Enum.GetValues(typeof(KlangMaterialKind)).Length, Is.EqualTo((int)KlangAbi.KLANG_MATERIAL_COUNT));
            foreach (KlangBusKind bus in Enum.GetValues(typeof(KlangBusKind))) Assert.That(Constant("KLANG_BUS_" + Snake(bus.ToString())), Is.EqualTo((long)bus));
            foreach (KlangQuantize grid in Enum.GetValues(typeof(KlangQuantize))) Assert.That(Constant("KLANG_QUANTIZE_" + Snake(grid.ToString())), Is.EqualTo((long)grid));
            foreach (KlangContinuousSynthNode.Model model in Enum.GetValues(typeof(KlangContinuousSynthNode.Model))) Assert.That(Constant("KLANG_CONTINUOUS_" + Snake(model.ToString())), Is.EqualTo((long)model));
            Assert.That((long)KlangSpatialMode.Flat2D, Is.EqualTo(KlangAbi.KLANG_SPATIAL_2D));
            Assert.That((long)KlangSpatialMode.StereoPan, Is.EqualTo(KlangAbi.KLANG_SPATIAL_STEREO_PAN));
            Assert.That((long)KlangSpatialMode.Hrtf, Is.EqualTo(KlangAbi.KLANG_SPATIAL_HRTF));
            Assert.That((long)KlangAttenuationSO.Model.Curve, Is.EqualTo(KlangAbi.KLANG_ROLLOFF_CUSTOM));

            var statuses = new Dictionary<int, KlangError>
            {
                [KlangAbi.KLANG_STATUS_INVALID_ENGINE] = KlangError.EngineNotRunning, [KlangAbi.KLANG_STATUS_INVALID_ARGUMENT] = KlangError.InvalidArgument,
                [KlangAbi.KLANG_STATUS_NULL_POINTER] = KlangError.InvalidArgument, [KlangAbi.KLANG_STATUS_INVALID_HANDLE] = KlangError.StaleHandle,
                [KlangAbi.KLANG_STATUS_COMMAND_RING_FULL] = KlangError.CommandQueueFull, [KlangAbi.KLANG_STATUS_VOICE_LIMIT] = KlangError.VoiceLimitReached,
                [KlangAbi.KLANG_STATUS_CAPACITY_EXCEEDED] = KlangError.CapacityExceeded, [KlangAbi.KLANG_STATUS_UNSUPPORTED_FORMAT] = KlangError.UnsupportedFormat,
                [KlangAbi.KLANG_STATUS_ABI_MISMATCH] = KlangError.AbiVersionMismatch, [KlangAbi.KLANG_STATUS_RENDER_BUSY] = KlangError.RenderBusy,
                [KlangAbi.KLANG_STATUS_OUT_OF_MEMORY] = KlangError.OutOfMemory, [KlangAbi.KLANG_STATUS_INVALID_STATE] = KlangError.InvalidState,
                [KlangAbi.KLANG_STATUS_NOT_IMPLEMENTED] = KlangError.NotImplemented,
            };
            int declared = 0;
            foreach (FieldInfo field in typeof(KlangAbi).GetFields(BindingFlags.Static | BindingFlags.NonPublic | BindingFlags.Public)) if (field.Name.StartsWith("KLANG_STATUS_", StringComparison.Ordinal)) declared++;
            Assert.That(statuses.Count, Is.EqualTo(declared - 2), "every status except OK and FORCE_I32");
            foreach (KeyValuePair<int, KlangError> status in statuses) Assert.That(KlangResult.FromNative(status.Key).Error, Is.EqualTo(status.Value));
            Assert.That(KlangResult.FromNative(KlangAbi.KLANG_STATUS_OK).IsOk);
            Assert.That(KlangResult.FromNative(-999).Error, Is.EqualTo(KlangError.NativeFailure));
        }

        private static string Snake(string name) => Regex.Replace(name, "(?<=[a-z])(?=[A-Z])", "_").ToUpperInvariant();

        // ---- Managed code and the audio thread --------------------------------------------------------------------

        [Test]
        public void NoRuntimeFileCanAttachTheAudioThreadToTheScriptingRuntime()
        {
            string runtime = Path.Combine(UnityEditor.PackageManager.PackageInfo.FindForAssembly(typeof(KlangEngine).Assembly).resolvedPath, "Runtime");
            var offenders = new List<string>();
            int scanned = 0;
            foreach (string file in Directory.GetFiles(runtime, "*.cs", SearchOption.AllDirectories))
            {
                string text = File.ReadAllText(file), name = Path.GetFileName(file);
                scanned++;
                if (name != "KlangFilterOutput.cs" && Regex.IsMatch(text, @"\bOnAudioFilterRead\b|\bPCM(Reader|SetPosition)Callback\b|\bIAudioGenerator\b")) offenders.Add(name + ": managed audio callback");
                // The same callbacks under another spelling: a stream clip, or a delegate turned into a function pointer.
                if (Regex.IsMatch(text, @"AudioClip\.Create\([^;]*,\s*true\b|GetFunctionPointerForDelegate|MonoPInvokeCallback")) offenders.Add(name + ": managed callback for native code");
                string folder = Path.GetFileName(Path.GetDirectoryName(file)!);
                if ((folder == "Engine" || folder == "Native" || folder == "Output") && text.Contains("System.Linq")) offenders.Add(name + ": System.Linq");
            }

            Assert.That(scanned, Is.GreaterThan(40));
            Assert.That(offenders, Is.Empty);
        }

        // ---- Fixtures ---------------------------------------------------------------------------------------------

        private T Asset<T>(string key) where T : KlangAssetSO
        {
            var asset = ScriptableObject.CreateInstance<T>();
            var serialized = new SerializedObject(asset);
            serialized.FindProperty("_key").stringValue = key;
            serialized.ApplyModifiedPropertiesWithoutUndo();
            asset.name = key;
            _assets.Add(asset);
            return asset;
        }

        private AudioClip Clip(string name, float seconds, float hertz = 440f)
        {
            const int rate = 48000;
            var samples = new float[(int)(seconds * rate)];
            for (int i = 0; i < samples.Length; i++) samples[i] = 0.25f * Mathf.Sin(2f * Mathf.PI * hertz * i / rate);
            AudioClip clip = AudioClip.Create(name, samples.Length, 1, rate, false);
            clip.SetData(samples, 0);
            _assets.Add(clip);
            return clip;
        }

        private KlangEventSO Event(string key, params KlangNode[] nodes)
        {
            var asset = Asset<KlangEventSO>(key);
            asset.nodes.AddRange(nodes);
            asset.rootId = nodes.Length > 0 ? nodes[0].id : 1;
            asset.gainDb = asset.pitchSemitones = default;
            return asset;
        }

        private KlangSampleNode Sample(int id, float seconds = 0.5f, bool loop = false) => new KlangSampleNode { id = id, clip = Clip("clip" + id, seconds), loop = loop };

        private KlangBankSO Bank(params KlangEventSO[] events)
        {
            var bank = Asset<KlangBankSO>("Bank");
            bank.events.AddRange(events);
            return bank;
        }

        private KlangEngine Create(KlangBankSO? bank = null, KlangBackendMode backend = KlangBackendMode.Silent, int instances = 64)
        {
            KlangEngineConfig config = KlangEngineConfig.Default;
            config.output = KlangOutputMode.Offline;
            config.backend = backend;
            config.sampleRate = 48000;
            config.maxInstances = instances;
            config.randomSeed = 7;
            KlangResult<KlangEngine> created = KlangEngine.Create(config, bank);
            Assert.That(created.Error, Is.EqualTo(KlangError.None));
            _engines.Add(created.Value);
            return created.Value;
        }

        [Test]
        public void NativeTierChangesKeepTheEngineAndSurviveRebuild()
        {
            if (KlangNativeBackend.Instance.Probe() == KlangError.NativeLibraryMissing) Assert.Ignore("audioplugin_klang is missing");
            KlangEngine engine = Create(null, KlangBackendMode.Native);
            Assert.That(engine.Tier, Is.EqualTo(KlangCapabilityTier.Full));
            ulong handle = engine.NativeHandle;
            Assert.That(engine.SetTier(KlangCapabilityTier.HandheldLite).IsOk);
            Run(engine, 0.1f);
            Assert.That(engine.NativeHandle, Is.EqualTo(handle));
            Assert.That(engine.SetTier((KlangCapabilityTier)99).Error, Is.EqualTo(KlangError.InvalidArgument));
            Assert.That(engine.Tier, Is.EqualTo(KlangCapabilityTier.HandheldLite));
            Assert.That(engine.LoadBank(Bank()).IsOk);
            Assert.That(engine.Tier, Is.EqualTo(KlangCapabilityTier.HandheldLite));
            Assert.That(engine.SetTier(KlangCapabilityTier.UltraCompact).IsOk);
            Assert.That(engine.SetTier(KlangCapabilityTier.Full).IsOk);
        }

        /// <summary>Renders and updates like a game would. Allocates nothing after the first call.</summary>
        private void Run(KlangEngine engine, float seconds)
        {
            int frames = (int)(engine.SampleRate * Tick), ticks = Mathf.Max(1, Mathf.RoundToInt(seconds / Tick));
            if (_pcm.Length != frames * 2) _pcm = new float[frames * 2];
            for (int i = 0; i < ticks; i++)
            {
                engine.RenderOffline(_pcm, 2);
                engine.Update();
            }
        }

        // ---- Gate U5: lifecycle -----------------------------------------------------------------------------------

        [Test]
        public void U5_FiftyCyclesLeaveNoEngineAndEveryOldHandleIsForeign()
        {
            KlangEventSO tone = Event("Loop", Sample(1, 0.2f, true));
            KlangBankSO bank = Bank(tone);
            var old = new List<KlangHandle>();
            for (int cycle = 0; cycle < 50; cycle++)
            {
                KlangEngine engine = Create(bank);
                foreach (KlangHandle handle in old) Assert.That(engine.Stop(handle).Error, Is.EqualTo(KlangError.ForeignHandle), "cycle " + cycle);
                KlangResult<KlangHandle> played = engine.Play(new KlangPlayRequest(tone.Id));
                Assert.That(played.Error, Is.EqualTo(KlangError.None));
                old.Add(played.Value);
                Run(engine, 0.05f);
                engine.Dispose();
                engine.Dispose(); // twice is fine
                Assert.That(engine.State, Is.EqualTo(KlangEngineState.Stopped));
                Assert.That(engine.Stop(played.Value).Error, Is.EqualTo(KlangError.EngineNotRunning));
                Assert.That(KlangSilentBackend.Instance.LiveEngines, Is.Zero);
                Assert.That(KlangEngineRegistry.Count, Is.Zero);
            }
        }

        [Test]
        public void U5_EveryCallRejectsStaleForeignAndEmptyHandles()
        {
            KlangEventSO shot = Event("Shot", Sample(1, 0.1f));
            KlangBankSO bank = Bank(shot);
            KlangEngine engine = Create(bank), other = Create(bank);
            KlangHandle ended = engine.Play(new KlangPlayRequest(shot.Id)).Value, foreign = other.Play(new KlangPlayRequest(shot.Id)).Value;
            Assert.That(engine.IsPlaying(ended));
            Run(engine, 0.3f);
            Assert.That(engine.IsPlaying(ended), Is.False);
            Assert.That(engine.ActiveInstances, Is.Zero, "a stuck voice");

            // The slot is used again, and the old handle must not reach the new sound.
            KlangHandle next = engine.Play(new KlangPlayRequest(shot.Id)).Value;
            Assert.That(next.Index, Is.EqualTo(ended.Index));
            foreach ((KlangHandle handle, KlangError error) in new[]
            {
                (ended, KlangError.StaleHandle), (KlangHandle.None, KlangError.StaleHandle), (foreign, KlangError.ForeignHandle),
                (KlangHandle.Create(KlangHandle.MaxIndex, 1, engine.Token), KlangError.StaleHandle),
            })
            {
                Assert.That(engine.Stop(handle).Error, Is.EqualTo(error));
                Assert.That(engine.SetPaused(handle, true).Error, Is.EqualTo(error));
                Assert.That(engine.SetMotion(handle, Vector3.one, Vector3.zero).Error, Is.EqualTo(error));
                Assert.That(engine.SetObstruction(handle, new KlangObstruction { Occlusion = 1f }).Error, Is.EqualTo(error));
                Assert.That(engine.SetRtpc(handle, KlangRtpcId.Velocity, 1f).Error, Is.EqualTo(error));
                Assert.That(engine.SetSwitch(handle, KlangId.From("Surface"), KlangId.From("Wood")).Error, Is.EqualTo(error));
                Assert.That(engine.UpdateScrape(handle, Vector3.zero, 1f, 1f).Error, Is.EqualTo(error));
                Assert.That(engine.Write(handle, new float[4]).Error, Is.EqualTo(error));
                Assert.That(engine.CloseStream(handle).Error, Is.EqualTo(error));
                Assert.That(engine.TryReadLevel(handle, out _), Is.False);
                Assert.That(engine.IsPlaying(handle), Is.False);
            }

            Assert.That(engine.IsPlaying(next));
        }

        [Test]
        public void U5_ARestartOfTheNativeEngineKeepsSettingsAndRetiresHandles()
        {
            KlangEventSO tone = Event("Loop", Sample(1, 0.2f, true));
            KlangBankSO bank = Bank(tone);
            KlangEngine engine = Create(bank);
            int restarts = 0;
            engine.Restarted += () => restarts++;
            KlangHandle before = engine.Play(new KlangPlayRequest(tone.Id)).Value;
            KlangHandle stream = engine.OpenStream(48000, KlangSpatialMode.Hrtf).Value;
            Assert.That(engine.SetGlobalRtpc(KlangRtpcId.RoomSize, 12f).IsOk);
            ushort token = engine.Token;

            Assert.That(engine.LoadBank(bank).IsOk); // the same path as a device with another sample rate
            Assert.That(restarts, Is.EqualTo(1));
            Assert.That(engine.Token, Is.Not.EqualTo(token));
            Assert.That(engine.State, Is.EqualTo(KlangEngineState.Running));
            Assert.That(engine.ActiveInstances, Is.Zero);
            Assert.That(engine.Stop(before).Error, Is.EqualTo(KlangError.ForeignHandle));
            Assert.That(engine.Write(stream, new float[8]).Error, Is.EqualTo(KlangError.ForeignHandle));
            Assert.That(engine.Play(new KlangPlayRequest(tone.Id)).IsOk, "clips must be uploaded again");
            Assert.That(KlangSilentBackend.Instance.LiveEngines, Is.EqualTo(1));
        }

        [Test]
        public void U5_OneRealtimeEngineAtATimeAndPreviewGivesWay()
        {
            KlangEngineConfig config = KlangEngineConfig.Default;
            config.backend = KlangBackendMode.Silent;
            config.preview = true;
            KlangEngine preview = KlangEngine.Create(config).Value;
            _engines.Add(preview);
            Assert.That(KlangRuntimeHost.Engine, Is.SameAs(preview));
            Assert.That(Resources.FindObjectsOfTypeAll<KlangOutputDriver>().Length, Is.GreaterThan(0));
            config.preview = false;
            KlangEngine game = KlangEngine.Create(config).Value;
            _engines.Add(game);
            Assert.That(preview.State, Is.EqualTo(KlangEngineState.Stopped));
            LogAssert.Expect(LogType.Warning, new Regex("EngineAlreadyRunning"));
            Assert.That(KlangEngine.Create(config).Error, Is.EqualTo(KlangError.EngineAlreadyRunning));
            Assert.That(game.Suspend().IsOk);
            Assert.That(game.State, Is.EqualTo(KlangEngineState.Suspended));
            Assert.That(game.Resume().IsOk);
            game.OnDeviceChanged();
            Assert.That(game.State, Is.EqualTo(KlangEngineState.Running));
            game.Dispose();
            Assert.That(Resources.FindObjectsOfTypeAll<KlangOutputDriver>(), Is.Empty, "the hidden object must go with the engine");
            Assert.That(KlangRuntimeHost.Engine.State, Is.EqualTo(KlangEngineState.Stopped));
            Assert.That(KlangRuntimeHost.Engine.Play(new KlangPlayRequest(KlangId.From("x"))).Error, Is.EqualTo(KlangError.EngineNotRunning));
            foreach (Type service in new[] { typeof(IKlangFoley), typeof(IKlangMixer), typeof(IKlangMusic), typeof(IKlangVoiceChat), typeof(IKlangTelemetry) }) Assert.That(KlangRuntimeHost.Engine, Is.InstanceOf(service));
        }

        // ---- Behaviour --------------------------------------------------------------------------------------------

        [Test]
        public void Play_ReportsEachReasonInsteadOfThrowing()
        {
            LogAssert.ignoreFailingMessages = true;
            KlangEventSO shot = Event("Shot", Sample(1)), empty = Event("Empty"), limited = Event("Limited", Sample(1));
            shot.cooldownSeconds = 0.5f;
            limited.maxInstances = 2;
            limited.steal = KlangEventSO.Steal.RejectNew;
            KlangEngine none = Create();
            Assert.That(none.Play(new KlangPlayRequest(shot.Id)).Error, Is.EqualTo(KlangError.BankNotLoaded));
            KlangEngine engine = Create(Bank(shot, empty, limited), instances: 16);
            Assert.That(engine.Play(default).Error, Is.EqualTo(KlangError.InvalidId));
            Assert.That(engine.Play(new KlangPlayRequest(KlangId.From("Nope"))).Error, Is.EqualTo(KlangError.UnknownEvent));
            Assert.That(engine.Play(new KlangPlayRequest(empty.Id)).Error, Is.EqualTo(KlangError.AssetNotBaked));
            Assert.That(engine.Play(new KlangPlayRequest(shot.Id).At(new Vector3(float.NaN, 0f, 0f))).Error, Is.EqualTo(KlangError.NotFinite));
            Assert.That(engine.Play(new KlangPlayRequest(shot.Id)).IsOk);
            Assert.That(engine.Play(new KlangPlayRequest(shot.Id)).Error, Is.EqualTo(KlangError.CooldownActive));
            Assert.That(engine.Play(new KlangPlayRequest(shot.Id).With(KlangPlayFlags.IgnoreCooldown)).IsOk);
            Assert.That(engine.Play(new KlangPlayRequest(limited.Id)).IsOk);
            Assert.That(engine.Play(new KlangPlayRequest(limited.Id)).IsOk);
            Assert.That(engine.Play(new KlangPlayRequest(limited.Id)).Error, Is.EqualTo(KlangError.PolyphonyLimitReached));
            KlangHandle handle = engine.Play(new KlangPlayRequest(shot.Id).With(KlangPlayFlags.IgnoreCooldown)).Value;
            Assert.That(engine.SetRtpc(handle, KlangRtpcId.From("Unused"), 1f).Error, Is.EqualTo(KlangError.UnknownParameter));
            Assert.That(engine.SetBusGain((KlangBusKind)77, 0f).Error, Is.EqualTo(KlangError.UnknownBus));
            Assert.That(engine.SetSnapshot(KlangId.From("Nope"), 1f).Error, Is.EqualTo(KlangError.UnknownSnapshot));
            Assert.That(engine.SetRoom(default).Error, Is.EqualTo(KlangError.InvalidArgument));
            int more = 0;
            while (engine.Play(new KlangPlayRequest(shot.Id).With(KlangPlayFlags.IgnoreCooldown)).IsOk && more < 100) more++;
            Assert.That(engine.ActiveInstances, Is.LessThanOrEqualTo(16));
            Run(engine, 1.2f);
            Assert.That(engine.ActiveInstances, Is.Zero, "every instance must come back to the pool");
        }

        [Test]
        public void Play_OldestInstanceMakesRoomAndFadesOut()
        {
            KlangEventSO tone = Event("Tone", Sample(1, 0.5f, true));
            tone.maxInstances = 2;
            tone.steal = KlangEventSO.Steal.Oldest;
            KlangEngine engine = Create(Bank(tone));
            KlangHandle a = engine.Play(new KlangPlayRequest(tone.Id)).Value, b = engine.Play(new KlangPlayRequest(tone.Id)).Value, c = engine.Play(new KlangPlayRequest(tone.Id)).Value;
            Assert.That(engine.IsPlaying(a), Is.False);
            Assert.That(engine.IsPlaying(b) && engine.IsPlaying(c));
            Assert.That(engine.SetMotion(a, Vector3.one, Vector3.zero).IsOk, "a fading sound still follows its emitter");
            Run(engine, 0.1f);
            Assert.That(engine.SetMotion(a, Vector3.one, Vector3.zero).Error, Is.EqualTo(KlangError.StaleHandle));
            Assert.That(engine.ActiveInstances, Is.EqualTo(2));
        }

        [Test]
        public void Graph_TimelineSequenceSwitchAndPauseKeepTheirPromises()
        {
            var timeline = new KlangTimelineNode { id = 1, children = { 2 } };
            timeline.clips.Add(new KlangTimelineNode.Clip { nodeId = 2, durationSeconds = 0.2f });
            timeline.clips.Add(new KlangTimelineNode.Clip { nodeId = 2, startSeconds = 0.6f, durationSeconds = 0.2f });
            KlangEventSO scene = Event("Timeline", timeline, Sample(2, 0.2f));
            KlangEventSO chain = Event("Chain", new KlangSequenceNode { id = 1, advance = KlangSequenceNode.Advance.Continuous, children = { 2, 3 } }, Sample(2, 0.3f), Sample(3, 0.3f));
            KlangEventSO surface = Event("Surface", new KlangSwitchNode { id = 1, group = "Surface", values = { "Wood", "Stone" }, children = { 2, 3 } }, Sample(2, 0.5f, true), Sample(3, 0.5f, true));
            KlangEngine engine = Create(Bank(scene, chain, surface));

            KlangHandle a = engine.Play(new KlangPlayRequest(scene.Id)).Value, b = engine.Play(new KlangPlayRequest(chain.Id)).Value;
            Run(engine, 0.45f);
            Assert.That(engine.IsPlaying(a), "between two clips the timeline still runs");
            Assert.That(engine.IsPlaying(b), "the second step follows the first");
            Run(engine, 0.6f);
            Assert.That(engine.IsPlaying(a), Is.False);
            Assert.That(engine.IsPlaying(b), Is.False);

            KlangHandle loop = engine.Play(new KlangPlayRequest(surface.Id)).Value;
            Run(engine, 0.1f);
            Assert.That(Voices(), Is.EqualTo(1));
            Assert.That(engine.SetSwitch(loop, KlangId.From("Surface"), KlangId.From("Stone")).IsOk);
            Assert.That(Voices(), Is.EqualTo(2), "old and new branch overlap");
            Run(engine, 0.2f);
            Assert.That(Voices(), Is.EqualTo(1));
            Assert.That(engine.SetSwitch(loop, KlangId.From("Weather"), KlangId.From("Rain")).Error, Is.EqualTo(KlangError.UnknownParameter));

            KlangHandle paused = engine.Play(new KlangPlayRequest(scene.Id).With(KlangPlayFlags.StartPaused)).Value;
            Run(engine, 2f);
            Assert.That(engine.IsPlaying(paused), "paused sounds do not run out");
            Assert.That(engine.SetPaused(paused, false).IsOk);
            Run(engine, 0.45f);
            Assert.That(engine.IsPlaying(paused), "the pause must not eat the rest of the timeline");
            Run(engine, 0.7f);
            Assert.That(engine.IsPlaying(paused), Is.False);
            engine.StopAll();
            Assert.That(engine.ActiveInstances, Is.Zero);

            int Voices()
            {
                engine.PollTelemetry();
                engine.TryReadStats(out KlangEngineStats stats);
                return stats.VirtualVoices;
            }
        }

        [Test]
        public void Foley_EveryMaterialPairSoundsAndSlowContactsDoNot()
        {
            KlangEngine engine = Create(instances: 512);
            int failed = 0;
            foreach (KlangSurfaceModifier modifier in Enum.GetValues(typeof(KlangSurfaceModifier)))
            {
                for (int striker = 0; striker < 16; striker++)
                {
                    Run(engine, Tick); // sixteen contacts per frame
                    for (int target = 0; target < 16; target++)
                    {
                        KlangResult<KlangHandle> hit = engine.Strike(new KlangImpact((KlangMaterialKind)striker, (KlangMaterialKind)target, Vector3.forward, 3f, 0.4f, modifier));
                        if (hit.IsError || !hit.Value.IsAssigned) failed++;
                    }
                }
            }

            Assert.That(failed, Is.Zero);
            Run(engine, 2f);
            Assert.That(engine.ActiveInstances, Is.Zero);
            KlangResult<KlangHandle> touch = engine.Strike(new KlangImpact(KlangMaterialKind.WoodHard, KlangMaterialKind.EnamelPot, Vector3.zero, 0.05f, 0.4f));
            Assert.That(touch.IsOk && !touch.Value.IsAssigned, "a touch is not an error, and not a sound");
            KlangHandle scrape = engine.BeginScrape(new KlangImpact(KlangMaterialKind.HeavySteel, KlangMaterialKind.StoneConcrete, Vector3.zero, 0f, 2f)).Value;
            Assert.That(engine.UpdateScrape(scrape, Vector3.one, 1.2f, 30f).IsOk);
            Assert.That(engine.UpdateScrape(scrape, Vector3.one, float.NaN, 30f).Error, Is.EqualTo(KlangError.NotFinite));
            Run(engine, 0.5f);
            Assert.That(engine.IsPlaying(scrape));
            Assert.That(engine.Stop(scrape).IsOk);
        }

        [Test]
        public void Foley_AStepCarriesShoeFootAndLoad()
        {
            var matrix = Asset<KlangMaterialMatrixSO>("Matrix");
            matrix.cells.Add(new KlangMaterialMatrixSO.Cell { striker = KlangMaterialKind.WoodSoft, target = KlangMaterialKind.HollowPlank, transients = { Clip("heel", 0.05f) } });
            KlangBankSO bank = Bank();
            bank.materials = matrix;
            KlangEngine engine = Create(bank);
            KlangSilentBackend heard = KlangSilentBackend.Instance;
            AcousticSurfaceData floor = AcousticSurfaceData.Default(KlangMaterialKind.HollowPlank);

            Assert.That(engine.StrikeFoot(new KlangFootfall(KlangShoe.LeatherBoot, floor, true, false, Vector3.zero, 2f, 70f, 0f, 1, 1f, 0d)).IsOk);
            Assert.That(heard.LastTrigger.hardness, Is.EqualTo(0.74f).Within(1e-4f), "the boot's heel, not the material's hardness");
            Assert.That(heard.LastTrigger.strike_position, Is.EqualTo(0.32f).Within(1e-4f));
            Assert.That(heard.LastClip.pitch, Is.EqualTo(1f).Within(0.0301f));
            Assert.That(heard.LastClip.lowpass_hz, Is.GreaterThan(20000f), "nothing is added at 70 kg");
            float floorMass = heard.LastTrigger.mass_kg;

            Assert.That(engine.StrikeFoot(new KlangFootfall(KlangShoe.LeatherBoot, floor, false, true, Vector3.zero, 2f, 140f, 1f, 2, 1f, 0d)).IsOk);
            Assert.That(heard.LastTrigger.hardness, Is.EqualTo(0.46f).Within(1e-4f), "the toe is softer");
            Assert.That(heard.LastTrigger.strike_position, Is.EqualTo(0.69f).Within(1e-4f));
            Assert.That(heard.LastTrigger.mass_kg, Is.EqualTo(floorMass), "load does not detune the floor");
            Assert.That(heard.LastClip.pitch, Is.EqualTo(0.9f * Mathf.Pow(2f, -1f / 6f)).Within(0.0301f));
            Assert.That(heard.LastClip.lowpass_hz, Is.EqualTo(180f), "the added bass");
            Assert.That(heard.LastClip.gain, Is.EqualTo(heard.ClipBefore.gain * (Mathf.Sqrt(2f) * 1.4f - 1f)).Within(1e-4f));
            Assert.That(heard.LastClip.pitch, Is.EqualTo(heard.ClipBefore.pitch));

            Assert.That(engine.StrikeFoot(new KlangFootfall(KlangShoe.Bare, floor, true, false, Vector3.zero, 2f, float.NaN, 0f, 3, 1f, 0d)).Error, Is.EqualTo(KlangError.NotFinite));
        }

        [Test]
        public void VoiceChat_ReportsLevelsAndForgetsClosedStreams()
        {
            KlangEngine engine = Create();
            Assert.That(engine.OpenStream(44100, KlangSpatialMode.Hrtf).Error, Is.EqualTo(KlangError.UnsupportedFormat));
            KlangHandle stream = engine.OpenStream(16000, KlangSpatialMode.Hrtf, KlangVoiceFx.TinCan).Value;
            var block = new float[160];
            for (int i = 0; i < block.Length; i++) block[i] = (i & 1) == 0 ? 0.5f : -0.5f;
            Assert.That(engine.TryReadLevel(stream, out _), Is.False);
            int written = 0;
            var feeder = new System.Threading.Thread(() => written = engine.Write(stream, block).Value);
            feeder.Start();
            feeder.Join();
            Assert.That(written, Is.EqualTo(160));
            Run(engine, Tick);
            Assert.That(engine.TryReadLevel(stream, out KlangVoiceLevel level));
            Assert.That(level.Rms, Is.EqualTo(0.5f).Within(1e-3f));
            Assert.That(level.IsSpeaking, Is.EqualTo(1));
            Run(engine, 0.3f);
            Assert.That(engine.TryReadLevel(stream, out _), Is.False, "an old level must not hold a mouth open");
            Assert.That(engine.CloseStream(stream).IsOk);
            Assert.That(engine.Write(stream, block).Error, Is.EqualTo(KlangError.StaleHandle));
            Run(engine, 0.1f);
            Assert.That(engine.ActiveInstances, Is.Zero);
        }

        private KlangMusicTrackSO Music()
        {
            // 120 BPM in 4/4: a bar is 2 s.
            var track = Asset<KlangMusicTrackSO>("Theme");
            track.stems.Add(new KlangMusicTrackSO.Stem { name = "Drums", parameter = "Combat" });
            foreach ((string name, bool loop) in new[] { ("Calm", true), ("Bridge", false), ("Fight", true) })
            {
                track.segments.Add(new KlangMusicTrackSO.Segment { name = name, bars = 1, loop = loop, clips = { Clip(name, 2f) } });
            }

            track.transitions.Add(new KlangMusicTrackSO.Transition { from = "Calm", to = "Fight", at = KlangQuantize.NextBeat, fadeSeconds = 0.1f, via = "Bridge" });
            track.stingers.Add(new KlangMusicTrackSO.Stinger { name = "Win", clip = Clip("Win", 0.5f), duckDb = -6f });
            return track;
        }

        [Test]
        public void Music_BridgesOnTheGridAndCountsBeats()
        {
            KlangBankSO bank = Bank();
            bank.music.Add(Music());
            KlangEngine engine = Create(bank);
            var bars = new List<KlangBeat>();
            int beats = 0;
            engine.Bar += bar => bars.Add(bar);
            engine.Beat += _ => beats++;
            engine.Beat += _ => throw new InvalidOperationException("a broken handler");
            LogAssert.ignoreFailingMessages = true;

            KlangHandle music = engine.PlayTrack(KlangId.From("Theme")).Value;
            Assert.That(engine.IsPlaying(music));
            Run(engine, 4.25f);
            Assert.That(bars.Count, Is.EqualTo(3)); // 0 s, 2 s, 4 s
            Assert.That(beats, Is.EqualTo(9));
            Assert.That(engine.TryReadPosition(out KlangMusicPosition position));
            Assert.That((position.Segment, position.Bar, position.Beat, position.Bpm), Is.EqualTo((KlangId.From("Calm"), 2, 0, 120f)));

            Assert.That(engine.SetStemGain(KlangId.From("Drums"), -6f).IsOk);
            Assert.That(engine.SetGlobalRtpc(KlangRtpcId.From("Combat"), 0.5f).IsOk);
            Assert.That(engine.PlayStinger(KlangId.From("Win")).IsOk);
            Assert.That(engine.TransitionTo(KlangId.From("Fight")).IsOk);
            Run(engine, 0.5f); // the next beat is at 4.5 s
            engine.TryReadPosition(out position);
            Assert.That(position.Segment, Is.EqualTo(KlangId.From("Bridge")));
            Run(engine, 2.1f);
            engine.TryReadPosition(out position);
            Assert.That(position.Segment, Is.EqualTo(KlangId.From("Fight")));
            Assert.That(engine.TransitionTo(KlangId.From("Nope")).Error, Is.EqualTo(KlangError.InvalidId));
            Assert.That(engine.StopTrack().IsOk);
            Assert.That(engine.IsPlaying(music), Is.False);
        }

        [Test]
        public void Audition_PlaysAnAssetThatIsInNoBankAndFollowsEdits()
        {
            if (KlangEngineRegistry.Realtime != null) Assert.Ignore("an engine of the Editor is in use");
            KlangEngineConfig config = KlangEngineConfig.Default;
            config.backend = KlangBackendMode.Silent;
            config.preview = true;
            _engines.Add(KlangEngine.Create(config).Value);
            KlangEventSO tone = Event("Audition", Sample(1, 0.5f, true));
            KlangHandle handle = KlangEditorAuditionBridge.Play(tone).Value;
            Assert.That(KlangEditorAuditionBridge.Engine!.IsPlaying(handle));
            tone.nodes[0].gainDb = -12f;
            Assert.That(KlangEditorAuditionBridge.Refresh(tone).IsOk);
            Assert.That(KlangEditorAuditionBridge.Engine.IsPlaying(handle), "a new gain must not stop the sound");
            tone.nodes.Add(new KlangModalSynthNode { id = 2 });
            tone.nodes.Insert(0, new KlangBlendNode { id = 3, children = { 1, 2 }, positions = { 0f, 1f } });
            tone.rootId = 3;
            Assert.That(KlangEditorAuditionBridge.Refresh(tone).IsOk);
            Assert.That(KlangEditorAuditionBridge.Engine.IsPlaying(handle), Is.False, "another graph cannot continue");
            Assert.That(KlangEditorAuditionBridge.StopAll().IsOk);
            KlangEditorAuditionBridge.Shutdown();
            Assert.That(KlangEditorAuditionBridge.Engine, Is.Null);
        }

        // ---- 0 B per frame ----------------------------------------------------------------------------------------

        [Test]
        public void ABusyFrameAllocatesNothing() => MeasureBusyFrames(KlangBackendMode.Silent);

        [Test]
        public void ABusyFrameAllocatesNothingThroughTheNativeLibrary()
        {
            RequireLibrary();
            LogAssert.ignoreFailingMessages = true; // features that this build of the library does not have yet
            MeasureBusyFrames(KlangBackendMode.Native);
        }

        private void MeasureBusyFrames(KlangBackendMode backend)
        {
            KlangEventSO engineLoop = Event("Engine", new KlangBlendNode { id = 1, parameter = "Rpm", positions = { 0f, 1f }, children = { 2, 3 } }, Sample(2, 0.4f, true), Sample(3, 0.4f, true));
            engineLoop.maxInstances = 64;
            engineLoop.parameters.Add(new KlangRtpcCurve { parameter = "Rpm", target = KlangRtpcCurve.Target.PitchSemitones });
            KlangEventSO step = Event("Step", new KlangRandomNode { id = 1, children = { 2, 3 } }, Sample(2, 0.1f), Sample(3, 0.1f));
            KlangBankSO bank = Bank(engineLoop, step);
            bank.music.Add(Music());
            KlangEngine engine = Create(bank, backend, 256);
            engine.Beat += CountBeat;
            KlangRtpcId rpm = KlangRtpcId.From("Rpm");
            KlangId stepId = step.Id;
            var emitters = new KlangHandle[64];
            for (int i = 0; i < emitters.Length; i++) emitters[i] = engine.Play(new KlangPlayRequest(engineLoop.Id).At(Vector3.right * i)).Value;
            engine.PlayTrack(KlangId.From("Theme"));
            KlangHandle stream = engine.OpenStream(48000, KlangSpatialMode.Hrtf).Value;
            KlangHandle scrape = engine.BeginScrape(new KlangImpact(KlangMaterialKind.HeavySteel, KlangMaterialKind.StoneConcrete, Vector3.zero, 0f, 2f)).Value;
            var voice = new float[800];
            var block = new float[1600];
            var voices = new KlangVoiceInfo[32];
            var room = new KlangAcousticProbeSnapshot { StructSize = KlangAcousticProbeSnapshot.ExpectedSize, Rt60Mid = 0.8f, Rt60High = 0.5f, DistancePosX = 3f, ReflectPosX = 0.8f, Confidence = 1f };
            int frame = 0;
            TestDelegate frames = () =>
            {
                for (int end = frame + 100; frame < end; frame++)
                {
                    float phase = frame * 0.05f;
                    for (int i = 0; i < emitters.Length; i++) engine.SetMotion(emitters[i], new Vector3(Mathf.Sin(phase + i), 0f, i), Vector3.right);
                    for (int i = 0; i < 8; i++) engine.SetRtpc(emitters[(frame + i) % emitters.Length], rpm, 0.5f + 0.5f * Mathf.Sin(phase));
                    engine.SetObstruction(emitters[frame % emitters.Length], new KlangObstruction { Occlusion = 0.5f + 0.4f * Mathf.Sin(phase), TransmissionLowPassHz = 900f });
                    engine.SetListener(new KlangListenerPose { Position = Vector3.up * phase, Forward = Vector3.forward, Up = Vector3.up });
                    room.Sequence++;
                    engine.SetRoom(room);
                    if (frame % 7 == 0) engine.Play(new KlangPlayRequest(stepId).At(Vector3.zero));
                    if (frame % 5 == 0) engine.Strike(new KlangImpact(KlangMaterialKind.WoodHard, KlangMaterialKind.EnamelPot, Vector3.zero, 3f, 0.4f));
                    engine.UpdateScrape(scrape, Vector3.zero, Mathf.Abs(Mathf.Sin(phase)), 20f);
                    engine.Write(stream, voice);
                    engine.SetBusGain(KlangBusKind.Sfx, Mathf.Sin(phase));
                    engine.RenderOffline(block, 2);
                    engine.Update();
                    engine.TryReadLevel(stream, out _);
                    engine.TryReadMeter(KlangBusKind.Master, out _);
                    engine.TryReadStats(out _);
                    engine.TryReadCpu(out _);
                    engine.TryReadPosition(out _);
                    if (frame % 10 == 0) engine.CopyVoices(voices);
                }
            };

            frames(); // pools, delegates and generic code of the first calls
            frames();
            for (int hundred = 0; hundred < 10; hundred++) Assert.That(frames, Is.Not.AllocatingGCMemory(), "frames " + frame + " and later");
            engine.Dispose();
        }

        private int _beats;
        private void CountBeat(KlangBeat beat) => _beats++;

        // ---- Live native library ----------------------------------------------------------------------------------

        private static void RequireLibrary()
        {
            KlangError probe = KlangNativeBackend.Instance.Probe();
            if (probe == KlangError.NativeLibraryMissing) Assert.Ignore("audioplugin_klang is not built with klang-ffi for this Editor: run scripts/build-native.sh, then restart the Editor.");
            Assert.That(probe, Is.EqualTo(KlangError.None), "the library is there but does not fit this package");
        }

        [Test]
        public void Native_TestToneArrivesAtItsLevelAndTelemetryAgrees()
        {
            RequireLibrary();
            LogAssert.ignoreFailingMessages = true;
            KlangEngineConfig config = KlangEngineConfig.Default;
            config.output = KlangOutputMode.Offline;
            config.backend = KlangBackendMode.Native;
            config.sampleRate = 48000;
            config.testTone = true;
            KlangResult<KlangEngine> created = KlangEngine.Create(config);
            Assert.That(created.Error, Is.EqualTo(KlangError.None));
            KlangEngine engine = created.Value;
            _engines.Add(engine);
            Assert.That(engine.IsNative);
            Run(engine, 1f);

            double sum = 0d;
            float peak = 0f;
            foreach (float sample in _pcm)
            {
                Assert.That(float.IsFinite(sample));
                sum += sample * (double)sample;
                peak = Mathf.Max(peak, Mathf.Abs(sample));
            }

            // -20 dBFS peak is 0.1, and a sine has an RMS of 0.1 / sqrt(2) = 0.0707.
            Assert.That(Math.Sqrt(sum / _pcm.Length), Is.EqualTo(0.0707d).Within(0.002d));
            Assert.That(peak, Is.EqualTo(0.1f).Within(0.003f));
            Assert.That(engine.Clock, Is.EqualTo(48000UL));
            Assert.That(engine.TryReadStats(out KlangEngineStats stats));
            Assert.That((stats.Output, stats.SampleRate, stats.BlockFrames, stats.SanitizedSamples), Is.EqualTo((KlangOutputKind.Offline, 48000, 800, 0L)));
            Assert.That(stats.NativeBytes, Is.GreaterThan(0L));
            Assert.That(engine.TryReadMeter(KlangBusKind.Master, out KlangBusMeter meter));
            Assert.That(meter.RmsL, Is.EqualTo(0.0707f).Within(0.004f));
            Assert.That(engine.TryReadCpu(out KlangCpuStats cpu) && cpu.P50 > 0f && cpu.P50 <= cpu.P95 && cpu.P95 <= cpu.P99 && cpu.P99 <= cpu.Peak);
            engine.Dispose();
            Assert.That(engine.RenderOffline(_pcm, 2).Error, Is.EqualTo(KlangError.EngineNotRunning));
        }

        [Test]
        public void Native_FiftyCyclesFreeEverySlot()
        {
            RequireLibrary();
            LogAssert.ignoreFailingMessages = true;
            for (int cycle = 0; cycle < 50; cycle++)
            {
                KlangEngine engine = Create(null, KlangBackendMode.Native);
                Run(engine, Tick * 2f);
                engine.Dispose();
            }

            // The library has eight slots. One leaked engine, and the last of these fails.
            while (KlangEngineRegistry.Count < KlangAbi.KLANG_MAX_ENGINES) Create(null, KlangBackendMode.Native);
            KlangEngineConfig config = KlangEngineConfig.Default;
            config.output = KlangOutputMode.Offline;
            config.backend = KlangBackendMode.Native;
            Assert.That(KlangEngine.Create(config).Error, Is.EqualTo(KlangError.CapacityExceeded));
        }

        /// <summary>Silent on purpose: the sample clock proves that the mixer thread renders, without a tone in anyone's ears.</summary>
        [UnityTest]
        public System.Collections.IEnumerator Native_MixerOutputRunsInEditModeAndSurvivesADeviceReset()
        {
            RequireLibrary();
            LogAssert.ignoreFailingMessages = true;
            if (KlangEngineRegistry.Realtime != null) Assert.Ignore("an engine of the Editor is in use");
            KlangEngineConfig config = KlangEngineConfig.Default;
            config.backend = KlangBackendMode.Native;
            config.preview = true;
            KlangResult<KlangEngine> created = KlangEngine.Create(config);
            Assert.That(created.Error, Is.EqualTo(KlangError.None));
            KlangEngine engine = created.Value;
            _engines.Add(engine);
            engine.TryReadStats(out KlangEngineStats stats);
            Assert.That(stats.Output, Is.EqualTo(KlangOutputKind.NativeMixerEffect));

            double dsp = AudioSettings.dspTime;
            foreach (object? wait in Wait(() => engine.Clock > 24000UL)) yield return wait;
            if (AudioSettings.dspTime == dsp) Assert.Ignore("this machine has no running audio device");
            Assert.That(engine.Clock, Is.GreaterThan(24000UL), "the mixer never asked the engine for sound");

            // Reset empties procedural clips, so without a new feeder clip the clock would stop here.
            AudioConfiguration device = AudioSettings.GetConfiguration();
            Assert.That(AudioSettings.Reset(device));
            yield return null;
            ulong after = engine.Clock;
            foreach (object? wait in Wait(() => engine.Clock > after + 24000UL)) yield return wait;
            Assert.That(engine.Clock, Is.GreaterThan(after + 24000UL), "silent after AudioSettings.Reset");
            Assert.That(engine.State, Is.EqualTo(KlangEngineState.Running));

            // Another rate needs a new native engine, and every old handle must be refused.
            ushort token = engine.Token;
            int rate = engine.SampleRate;
            AudioConfiguration changed = device;
            changed.sampleRate = rate == 48000 ? 44100 : 48000;
            Assert.That(AudioSettings.Reset(changed));
            foreach (object? wait in Wait(() => engine.SampleRate != rate && engine.Clock > 24000UL)) yield return wait;
            try
            {
                Assert.That(engine.SampleRate, Is.EqualTo(changed.sampleRate));
                Assert.That(engine.Token, Is.Not.EqualTo(token));
                Assert.That(engine.Clock, Is.GreaterThan(24000UL), "silent after a change of sample rate");
                Assert.That(engine.Stop(KlangHandle.Create(0, 1, token)).Error, Is.EqualTo(KlangError.ForeignHandle));
            }
            finally
            {
                engine.Dispose();
                AudioSettings.Reset(device);
            }
        }

        private static IEnumerable<object?> Wait(Func<bool> done)
        {
            for (double end = EditorApplication.timeSinceStartup + 5d; !done() && EditorApplication.timeSinceStartup < end;) yield return null;
        }
    }
}
