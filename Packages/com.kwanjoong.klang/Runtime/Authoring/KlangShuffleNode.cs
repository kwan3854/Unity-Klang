#nullable enable
using System;
using UnityEngine;

namespace Klang.Authoring
{
    /// <summary>Plays every child once before any repeats, and never one of the last <see cref="noRepeat"/> picks.</summary>
    [Serializable] public sealed class KlangShuffleNode : KlangNode
    {
        [Range(0, 8), Tooltip("Also applies across the end of a round. Limited to the number of children minus one")] public int noRepeat = 1;
        [Tooltip("One bag for all emitters, or one per emitter")] public bool sharedByAllEmitters = true;
    }
}
