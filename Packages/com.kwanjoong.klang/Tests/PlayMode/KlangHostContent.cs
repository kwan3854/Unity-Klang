#nullable enable
using Klang.Authoring;
using UnityEngine;
using UnityEngine.TestTools;
#if UNITY_EDITOR
using System.IO;
using Klang.Editor.Baking;
using UnityEditor;
#endif

namespace Klang.Tests
{
    /// <summary>
    /// A project as a user would have it, for tests that start Klang the way a game does: a settings asset in Resources, and a
    /// bank with imported clips. Made before the tests run, or before their player is built, and deleted afterwards.
    /// </summary>
    public sealed class KlangHostContent : IPrebuildSetup, IPostBuildCleanup
    {
        internal const string BankKey = "Banks/Main", LoopKey = "Host/Loop", SynthKey = "Host/Synth";
#if UNITY_EDITOR
        private const string Folder = "Assets/KlangPlayModeTests";
#endif

        public void Setup()
        {
#if UNITY_EDITOR
            Cleanup();
            Directory.CreateDirectory(Folder + "/Resources");
            WriteTone(Folder + "/Tone.wav", 48000, 440f);
            AssetDatabase.Refresh();
            KlangBankSO bank = KlangStarterSet.Create(Folder);
            bank.events.Add(Event(LoopKey, new KlangSampleNode { id = 1, clip = AssetDatabase.LoadAssetAtPath<AudioClip>(Folder + "/Tone.wav"), loop = true }));
            bank.events.Add(Event(SynthKey, new KlangModalSynthNode { id = 1, striker = KlangMaterialKind.WoodHard, target = KlangMaterialKind.EnamelPot }));
            EditorUtility.SetDirty(bank);
            var settings = ScriptableObject.CreateInstance<KlangSettings>();
            settings.bank = bank;
            settings.engine = KlangStage.Quiet(KlangOutputMode.NativeMixerEffect);
            AssetDatabase.CreateAsset(settings, Folder + "/Resources/" + KlangSettings.ResourceName + ".asset");
            AssetDatabase.SaveAssets();
#endif
        }

        public void Cleanup()
        {
#if UNITY_EDITOR
            if (AssetDatabase.IsValidFolder(Folder)) AssetDatabase.DeleteAsset(Folder);
#endif
        }

#if UNITY_EDITOR
        private static KlangEventSO Event(string key, KlangNode root)
        {
            KlangEventSO asset = KlangAssetFactory.Create<KlangEventSO>(key);
            asset.nodes.Add(root);
            asset.rootId = root.id;
            AssetDatabase.CreateAsset(asset, Folder + "/" + asset.name + ".asset");
            return asset;
        }

        /// <summary>One second, 16-bit mono.</summary>
        private static void WriteTone(string path, int rate, float hertz)
        {
            using var writer = new BinaryWriter(File.Create(path));
            writer.Write(0x46464952); // RIFF
            writer.Write(36 + 2 * rate);
            writer.Write(0x45564157); // WAVE
            writer.Write(0x20746d66); // fmt
            writer.Write(16);
            writer.Write((short)1);
            writer.Write((short)1);
            writer.Write(rate);
            writer.Write(2 * rate);
            writer.Write((short)2);
            writer.Write((short)16);
            writer.Write(0x61746164); // data
            writer.Write(2 * rate);
            for (int i = 0; i < rate; i++) writer.Write((short)(8000f * Mathf.Sin(2f * Mathf.PI * hertz * i / rate)));
        }
#endif
    }
}
