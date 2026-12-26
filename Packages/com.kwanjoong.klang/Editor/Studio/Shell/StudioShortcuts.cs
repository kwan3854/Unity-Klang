#nullable enable
using UnityEngine;
using UnityEngine.UIElements;

namespace Klang.Editor.Studio
{
    internal enum StudioKey { None, Audition, Loop, Search, Cancel, Tab1, Tab2, Tab3, Tab4, Tab5 }

    /// <summary>The key map, free of any window, so it can be tested.</summary>
    internal static class StudioShortcuts
    {
        /// <param name="action">Ctrl, or Cmd on macOS.</param>
        /// <param name="typing">A text field has the focus. Only combinations with Ctrl/Cmd work then.</param>
        public static StudioKey Map(KeyCode key, bool action, bool shiftOrAlt, bool typing)
        {
            if (shiftOrAlt || typing && !action) return StudioKey.None;
            switch (key)
            {
                case KeyCode.Alpha1: case KeyCode.Keypad1: return StudioKey.Tab1;
                case KeyCode.Alpha2: case KeyCode.Keypad2: return StudioKey.Tab2;
                case KeyCode.Alpha3: case KeyCode.Keypad3: return StudioKey.Tab3;
                case KeyCode.Alpha4: case KeyCode.Keypad4: return StudioKey.Tab4;
                case KeyCode.Alpha5: case KeyCode.Keypad5: return StudioKey.Tab5;
                case KeyCode.F when action: return StudioKey.Search;
            }
            if (action) return StudioKey.None;
            return key switch { KeyCode.Space => StudioKey.Audition, KeyCode.L => StudioKey.Loop, KeyCode.Escape => StudioKey.Cancel, _ => StudioKey.None };
        }

        public static bool IsTyping(IEventHandler? target)
        {
            for (VisualElement? e = target as VisualElement; e != null; e = e.parent)
                if (e.ClassListContains("unity-base-text-field")) return true;
            return false;
        }
    }
}
