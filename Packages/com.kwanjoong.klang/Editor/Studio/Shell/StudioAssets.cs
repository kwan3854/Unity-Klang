#nullable enable
using System;
using System.Collections.Generic;
using Klang.Authoring;
using UnityEditor;
using UnityEditor.UIElements;
using UnityEngine;
using UnityEngine.UIElements;

namespace Klang.Editor.Studio
{
    /// <summary>Finds, creates and edits Klang assets.</summary>
    internal static class StudioAssets
    {
        /// <summary>All assets of a type, sorted by key.</summary>
        public static List<T> FindAll<T>() where T : KlangAssetSO
        {
            var found = new List<T>();
            foreach (string guid in AssetDatabase.FindAssets("t:" + typeof(T).Name))
                if (AssetDatabase.LoadAssetAtPath<T>(AssetDatabase.GUIDToAssetPath(guid)) is { } asset) found.Add(asset);
            found.Sort(static (a, b) => string.Compare(Title(a), Title(b), StringComparison.OrdinalIgnoreCase));
            return found;
        }

        public static string Title(KlangAssetSO asset) => string.IsNullOrEmpty(asset.Key) ? asset.name : asset.Key;

        /// <summary>Creates an asset next to the selection, or in Assets/Klang, with a unique key.</summary>
        public static T Create<T>(string name, Action<T>? setup = null) where T : KlangAssetSO
        {
            string folder = Selection.activeObject != null ? AssetDatabase.GetAssetPath(Selection.activeObject) : "";
            if (folder.Length > 0 && !AssetDatabase.IsValidFolder(folder)) folder = System.IO.Path.GetDirectoryName(folder)?.Replace('\\', '/') ?? "";
            if (!folder.StartsWith("Assets", StringComparison.Ordinal))
            {
                folder = "Assets/Klang";
                if (!AssetDatabase.IsValidFolder(folder)) AssetDatabase.CreateFolder("Assets", "Klang");
            }
            string path = AssetDatabase.GenerateUniqueAssetPath(folder + "/" + name.Replace('/', ' ') + ".asset");
            var asset = ScriptableObject.CreateInstance<T>();
            SetKey(asset, UniqueKey<T>(name));
            setup?.Invoke(asset);
            AssetDatabase.CreateAsset(asset, path);
            Undo.RegisterCreatedObjectUndo(asset, "Create " + name);
            return asset;
        }

        private static string UniqueKey<T>(string wanted) where T : KlangAssetSO
        {
            var taken = new HashSet<string>(StringComparer.Ordinal);
            foreach (T asset in FindAll<T>()) taken.Add(asset.Key);
            string key = wanted;
            for (int i = 2; taken.Contains(key); i++) key = wanted + " " + i;
            return key;
        }

        /// <summary>The key is private, so it goes through the serialized field; OnValidate then drops the cached id.</summary>
        public static void SetKey(KlangAssetSO asset, string key)
        {
            using var serialized = new SerializedObject(asset);
            serialized.FindProperty("_key").stringValue = key;
            serialized.ApplyModifiedProperties();
        }

        // ---- field edits: always through SerializedObject, so Undo and the dirty flag are right ----

        public static bool Set(UnityEngine.Object asset, string path, float value) => Apply(asset, path, p => p.floatValue = value);
        public static bool Set(UnityEngine.Object asset, string path, int value) => Apply(asset, path, p => p.intValue = value);
        public static bool Set(UnityEngine.Object asset, string path, bool value) => Apply(asset, path, p => p.boolValue = value);
        public static bool Set(UnityEngine.Object asset, string path, string value) => Apply(asset, path, p => p.stringValue = value);

        private static bool Apply(UnityEngine.Object asset, string path, Action<SerializedProperty> write)
        {
            using var serialized = new SerializedObject(asset);
            SerializedProperty? property = serialized.FindProperty(path);
            if (property == null) return false;
            write(property);
            return serialized.ApplyModifiedProperties();
        }

        /// <summary>
        /// Unity's own field for one property, live-bound. Used for lists and references, where the standard field already
        /// has drag and drop, multi-select and context menus.
        /// </summary>
        public static VisualElement Field(SerializedObject serialized, string path, string label)
        {
            SerializedProperty? property = serialized.FindProperty(path);
            if (property == null) return Ui.Text("Missing property " + path, "klang-dim");
            var field = new PropertyField(property, label);
            field.BindProperty(property);
            return field;
        }
    }

    /// <summary>The first row of every tab: which asset is open, find it, make a new one.</summary>
    internal sealed class AssetPicker<T> : VisualElement where T : KlangAssetSO
    {
        private readonly ObjectField _field;

        public AssetPicker(string label, Action<T?> changed, Func<T> create)
        {
            this.Class("klang-picker");
            _field = new ObjectField { objectType = typeof(T), allowSceneObjects = false, tooltip = "The " + label + " asset to edit" };
            _field.Class("klang-picker__field");
            _field.RegisterValueChangedCallback(e => changed(e.newValue as T));
            this.With(Ui.Text(label, "klang-picker__label"), _field,
                new StudioButton(Icon.Ping, "", "Show the asset in the Project window", () => { if (_field.value != null) EditorGUIUtility.PingObject(_field.value); }),
                new StudioButton(Icon.Plus, "New", "Create a new " + label + " asset", () => { T asset = create(); _field.value = asset; }));
        }

        public void SetWithoutNotify(T? asset) => _field.SetValueWithoutNotify(asset);
    }

    /// <summary>What the window remembers: open tab, open assets and view options. Plain data, so a test can have its own.</summary>
    [Serializable] internal sealed class StudioState
    {
        public int tab;
        public KlangEventSO? openEvent;
        public KlangMaterialMatrixSO? matrix;
        public KlangMixerSO? mixer;
        public KlangMusicTrackSO? track;
        public int striker = (int)KlangMaterialKind.WoodHard, target = (int)KlangMaterialKind.EnamelPot, modifier;
        public float strikeSpeed = 3.2f;
        public bool speedFromPosition;
        public bool showOverlay = true;
        // Live link. The copy is in memory only: it outlives a script reload, but not the Editor.
        public string liveHost = "127.0.0.1";
        public int livePort = 19276;
        public KlangMixerSO? liveOriginal, liveMixer;
        public bool showStages = true;
    }

    /// <summary>Keeps the state across reloads and in UserSettings, never in an asset, so looking at things does not dirty the repository.</summary>
    [FilePath("UserSettings/KlangStudio.asset", FilePathAttribute.Location.ProjectFolder)]
    internal sealed class StudioStateStore : ScriptableSingleton<StudioStateStore>
    {
        public StudioState state = new StudioState();

        /// <summary>Tests turn this off, so they do not touch the user's window state.</summary>
        public static bool Persist { get; set; } = true;

        public void Store() { if (Persist) Save(true); }
    }
}
