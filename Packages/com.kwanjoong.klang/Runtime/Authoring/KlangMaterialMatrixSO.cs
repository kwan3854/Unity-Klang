#nullable enable
using System;
using System.Collections.Generic;
using UnityEngine;

namespace Klang.Authoring
{
    /// <summary>
    /// Striker x target x surface modifier, ordered: mallet on pot is not pot on mallet. Only authored cells are stored.
    /// At load it becomes the fixed 1,536-entry table of SPEC_02: exact cell, then the Dry cell plus the procedural
    /// modifier, then the procedural default of the pair. So an empty matrix already makes a sound for every pair.
    /// </summary>
    [CreateAssetMenu(menuName = "Klang/Material Matrix", fileName = "KlangMaterialMatrix")]
    public sealed class KlangMaterialMatrixSO : KlangAssetSO
    {
        [Serializable] public sealed class Cell
        {
            public KlangMaterialKind striker, target;
            public KlangSurfaceModifier modifier = KlangSurfaceModifier.Dry;

            [Header("Layers: transient, body, surface")]
            [Tooltip("Empty: filtered impulse")] public List<AudioClip?> transients = new List<AudioClip?>();
            [Tooltip("Empty: the target's 8 built-in modes. Up to 16")] public List<KlangModalSynthNode.Mode> modes = new List<KlangModalSynthNode.Mode>();
            [Tooltip("Optional sample tail under the modes")] public List<AudioClip?> tails = new List<AudioClip?>();
            [Tooltip("Empty: procedural splash, grit, crunch, rustle or puff")] public List<AudioClip?> surface = new List<AudioClip?>();
            public Vector3 layerGainDb;

            [Header("Tuning, 1 is unchanged")] [Min(0.1f)] public float sizeScale = 1f;
            [Min(0.1f)] public float dampingScale = 1f, brightness = 1f;
            [Min(0f), Tooltip("m/s; slower contacts are silent")] public float minSpeed = 0.15f;
            [Header("Scrape")] [Range(0f, 1f)] public float roughness = 0.5f, tension = 0.3f;
        }

        public KlangBusKind bus = KlangBusKind.Foley;
        [Range(1, 64)] public int maxInstances = 16;
        public List<Cell> cells = new List<Cell>();
    }
}
