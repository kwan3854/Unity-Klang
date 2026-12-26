#nullable enable
using System.Collections.Generic;
using Klang.Native;
using UnityEditor;
using UnityEditor.AssetImporters;
using UnityEngine;

namespace Klang.Editor.Hrtf
{
    /// <summary>Shows what is inside of a head. Without it Unity prints the bytes as text.</summary>
    internal abstract class KlangHeadEditor : ScriptedImporterEditor
    {
        private static readonly GUIContent[] Columns =
        {
            new GUIContent("Sample rate", "Of the audio device"),
            new GUIContent("Order", "Of the sound field: KlangEngineConfig.soundfieldOrder"),
            new GUIContent("Filter", "Length of the filters"),
            new GUIContent("Ears", "Whether both ears have filters of their own"),
        };

        private readonly List<NativeHrtfTableDesc> _tables = new List<NativeHrtfTableDesc>();
        private int _bytes;

        public override bool showImportedObject => false;

        public override void OnEnable()
        {
            base.OnEnable();
            ReadTables();
        }

        private void ReadTables()
        {
            _tables.Clear();
            _bytes = 0;
            if (assetTarget is not TextAsset asset) return;
            _bytes = (int)asset.dataSize;
            _tables.AddRange(KlangHeadAsset.Read(asset.GetData<byte>().AsReadOnlySpan()));
        }

        protected void DrawTables()
        {
            if (_tables.Count == 0)
            {
                EditorGUILayout.HelpBox("There is no head in this asset. The Console says why.", MessageType.Error);
                return;
            }

            EditorGUILayout.Space(2f);
            EditorGUILayout.LabelField("Head", EditorStyles.boldLabel);
            EditorGUILayout.LabelField("Radius", (_tables[0].head_radius_m * 1000f).ToString("0.0") + " mm");
            EditorGUILayout.LabelField("Size in a build", EditorUtility.FormatBytes(_bytes));
            EditorGUILayout.Space(4f);
            using (new EditorGUILayout.VerticalScope(EditorStyles.helpBox))
            {
                DrawRow(EditorStyles.miniBoldLabel, Columns);
                foreach (NativeHrtfTableDesc table in _tables)
                {
                    float milliseconds = 1000f * table.taps / table.sample_rate;
                    bool mirrored = (table.flags & KlangAbi.KLANG_HRTF_FLAG_SYMMETRIC) != 0;
                    DrawRow(EditorStyles.miniLabel, new GUIContent((table.sample_rate / 1000f).ToString("0.0##") + " kHz"), new GUIContent(table.order.ToString()),
                        new GUIContent(table.taps + " taps, " + milliseconds.ToString("0.0") + " ms"), new GUIContent(mirrored ? "mirrored" : "two"));
                }
            }

            EditorGUILayout.HelpBox("Use it with KlangEngine.SetHead while the sound field is on. Collections of measured heads have licences of their own.", MessageType.None);
        }

        private static void DrawRow(GUIStyle style, params GUIContent[] cells)
        {
            Rect row = EditorGUILayout.GetControlRect(false, EditorGUIUtility.singleLineHeight);
            row.width /= cells.Length;
            foreach (GUIContent cell in cells)
            {
                GUI.Label(row, cell, style);
                row.x += row.width;
            }
        }
    }

    [CustomEditor(typeof(KlangSofaImporter))]
    internal sealed class KlangSofaImporterEditor : KlangHeadEditor
    {
        public override void OnInspectorGUI()
        {
            if (!KlangBakeTool.Exists) EditorGUILayout.HelpBox("The tool klang-bake is missing, so SOFA files cannot be imported here. Build it with scripts/build-native.sh --tools.", MessageType.Warning);
            serializedObject.Update();
            EditorGUILayout.PropertyField(serializedObject.FindProperty(nameof(KlangSofaImporter.filterLength)));
            EditorGUILayout.PropertyField(serializedObject.FindProperty(nameof(KlangSofaImporter.sampleRates)));
            serializedObject.ApplyModifiedProperties();
            ApplyRevertGUI();
            DrawTables();
        }
    }

    [CustomEditor(typeof(KlangHeadImporter))]
    internal sealed class KlangHeadImporterEditor : KlangHeadEditor
    {
        protected override bool needsApplyRevert => false;
        public override void OnInspectorGUI() => DrawTables();
    }
}
