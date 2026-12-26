#nullable enable
using UnityEditor;
using UnityEngine;
using UnityEngine.UIElements;

namespace Klang.Editor.Studio
{
    /// <summary>Window > Klang > Klang Studio. The window only owns the lifetime; <see cref="StudioRoot"/> is the interface.</summary>
    public sealed class KlangStudioWindow : EditorWindow
    {
        private const float FocusedInterval = 1f / 60f, BackgroundInterval = 0.1f;

        private StudioSession? _session;
        private StudioRoot? _root;
        private double _nextFrame;
        private bool _dark;

        [MenuItem("Window/Klang/Klang Studio", priority = 2100)]
        public static KlangStudioWindow Open()
        {
            var window = GetWindow<KlangStudioWindow>();
            window.minSize = new Vector2(720f, 460f);
            window.Show();
            return window;
        }

        internal StudioRoot? Root => _root;

        private void OnEnable()
        {
            titleContent = new GUIContent("Klang Studio");
            EditorApplication.update += Step;
            EditorApplication.projectChanged += OnProjectChanged;
        }

        private void CreateGUI()
        {
            _session?.Link.RememberForReload();
            Release();
            rootVisualElement.Clear();
            StudioState state = StudioStateStore.instance.state;
            _session = new StudioSession(state: state);
            _root = new StudioRoot(_session, state, _dark = EditorGUIUtility.isProSkin);
            _session.Link.Resume();
            rootVisualElement.Add(_root);
            rootVisualElement.schedule.Execute(() => _root?.SetFindings(StudioDoctor.Run())).StartingIn(50);
        }

        private void Step()
        {
            if (_session == null || _root == null) return;
            if (EditorGUIUtility.isProSkin != _dark) { CreateGUI(); return; } // The Editor theme changed under an open window.
            _session.Pump();
            double now = EditorApplication.timeSinceStartup;
            if (now < _nextFrame) return;
            bool active = UnityEditorInternal.InternalEditorUtility.isApplicationActive;
            _nextFrame = now + (active ? FocusedInterval : BackgroundInterval);
            _root.Tick(now);
        }

        private void OnProjectChanged() => _root?.RefreshAll();

        private void OnDisable()
        {
            EditorApplication.update -= Step;
            EditorApplication.projectChanged -= OnProjectChanged;
            if (_root != null) StudioStateStore.instance.Store();
            Release();
        }

        private void Release()
        {
            _root?.Dispose();
            _session?.Dispose();
            _root = null;
            _session = null;
        }
    }
}
