#nullable enable
using UnityEngine.UIElements;

namespace Klang.Editor.Studio
{
    /// <summary>One page of the window. Tabs are built when they are first opened and only tick while they are visible.</summary>
    internal abstract class StudioTab : VisualElement
    {
        protected StudioTab(StudioSession session, StudioState state)
        {
            Session = session;
            State = state;
            AddToClassList("klang-page");
        }

        protected StudioSession Session { get; }
        protected StudioState State { get; }

        public virtual void Shown() { }
        public virtual void Hidden() { }
        /// <summary>Called up to 60 times a second.</summary>
        public virtual void Tick(double now) { }
        /// <summary>The assets may have changed: Undo, an import, or another window.</summary>
        public abstract void Refresh();
        /// <summary>False while a connected game is in charge: a link can change what it plays, but not start anything.</summary>
        public virtual bool CanAudition => !Session.IsRemote;
        /// <summary>What Space plays here. False when there is nothing to play.</summary>
        public abstract bool Audition();
        /// <summary>Escape. True when something was cancelled.</summary>
        public virtual bool Cancel() => false;
        /// <summary>Ctrl/Cmd+F.</summary>
        public virtual void FocusSearch() { }
        /// <summary>Copy and paste from the Edit menu. True when handled.</summary>
        public virtual bool Command(string name, bool execute) => false;
    }
}
