#nullable enable
using Klang.Acoustics;
using UnityEditor;
using UnityEngine;

namespace Klang.Editor
{
    [CustomEditor(typeof(KlangPortal))]
    internal sealed class KlangPortalEditor : UnityEditor.Editor
    {
        public override void OnInspectorGUI()
        {
            DrawDefaultInspector();
            var door = (KlangPortal)target;
            if (door.roomA == door.roomB) EditorGUILayout.HelpBox("Choose two different rooms. Leave one side empty for outdoors.", MessageType.Warning);
            EditorGUILayout.LabelField("Open", door.Openness.ToString("P1"));
            EditorGUILayout.LabelField("Loss at 125 Hz / 1 kHz / 8 kHz", door.LossDb.ToString("F1") + " dB");
        }

        [DrawGizmo(GizmoType.Selected | GizmoType.NonSelected)]
        private static void Aperture(KlangPortal door, GizmoType type)
        {
            using var scope = new Handles.DrawingScope(new Color(.15f, .91f, .82f), door.transform.localToWorldMatrix);
            Handles.DrawWireCube(Vector3.zero, new Vector3(door.size.x, door.size.y, .015f));
            float x = .5f * door.size.x * door.Openness, y = .5f * door.size.y;
            Handles.DrawSolidRectangleWithOutline(new[]
            {
                new Vector3(-x, -y), new Vector3(-x, y), new Vector3(x, y), new Vector3(x, -y)
            }, new Color(.15f, .91f, .82f, .2f), new Color(.15f, .91f, .82f));
        }

        private void OnSceneGUI()
        {
            var door = (KlangPortal)target;
            using var scope = new Handles.DrawingScope(door.transform.localToWorldMatrix);
            EditorGUI.BeginChangeCheck();
            Vector3 edge = Handles.Slider(Vector3.right * (.5f * door.size.x), Vector3.right);
            Vector3 top = Handles.Slider(Vector3.up * (.5f * door.size.y), Vector3.up);
            if (!EditorGUI.EndChangeCheck()) return;
            Undo.RecordObject(door, "Resize Klang portal");
            door.size = new Vector2(Mathf.Max(.01f, 2f * edge.x), Mathf.Max(.01f, 2f * top.y));
            PrefabUtility.RecordPrefabInstancePropertyModifications(door);
        }
    }
}
