#nullable enable
using System.IO;
using Klang.Authoring;
using UnityEditor;
using UnityEngine;

namespace Klang.Editor.Baking
{
    /// <summary>Creates the presets as assets: all 16 materials, the matrix with the hero contacts, a mixer, and a bank with all of it.</summary>
    public static class KlangStarterSet
    {
        [MenuItem("Assets/Create/Klang/Starter Set", priority = 0)]
        private static void CreateFromMenu()
        {
            string folder = "Assets";
            foreach (Object item in Selection.GetFiltered<Object>(SelectionMode.Assets))
            {
                string path = AssetDatabase.GetAssetPath(item);
                folder = AssetDatabase.IsValidFolder(path) ? path : Path.GetDirectoryName(path)!.Replace('\\', '/');
                break;
            }

            Selection.activeObject = Create(folder + "/Klang");
        }

        /// <summary>Leaves what exists as it is: an asset with the same key is used instead of a new one.</summary>
        public static KlangBankSO Create(string folder)
        {
            KlangAssetIndex index = KlangAssetIndex.Build();
            T Add<T>(T asset) where T : KlangAssetSO
            {
                if (index.Find(asset.Key) is T existing) { Object.DestroyImmediate(asset); return existing; }
                string path = folder + "/" + KlangJsonCodec.SafePath(asset.Key) + ".asset";
                // Unity only looks for a free name in a folder that it knows.
                KlangJsonCodec.CreateFolder(Path.GetDirectoryName(path)!);
                KlangJsonCodec.CreateAsset(asset, AssetDatabase.GenerateUniqueAssetPath(path));
                index.Add(asset);
                return asset;
            }

            var bank = KlangAssetFactory.Create<KlangBankSO>("Banks/Main");
            for (int i = 0; i < KlangMaterialPresets.Count; i++) bank.acousticMaterials.Add(Add(KlangAssetFactory.AcousticMaterial((KlangMaterialKind)i)));
            bank.materials = Add(KlangAssetFactory.MaterialMatrix());
            bank.mixer = Add(KlangAssetFactory.Mixer());
            return Add(bank);
        }
    }
}
