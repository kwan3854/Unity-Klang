#nullable enable
using System.Collections.Generic;
using UnityEngine;

namespace Klang.Authoring
{
    /// <summary>
    /// A text list of what loads together. It holds references only: the native data is baked into Library/ and into the
    /// player build, never into the repository.
    /// </summary>
    [CreateAssetMenu(menuName = "Klang/Bank", fileName = "KlangBank")]
    public sealed class KlangBankSO : KlangAssetSO
    {
        public KlangMixerSO? mixer;
        public KlangMaterialMatrixSO? materials;
        public List<KlangEventSO> events = new List<KlangEventSO>();
        public List<KlangMusicTrackSO> music = new List<KlangMusicTrackSO>();
        public List<KlangSnapshotSO> snapshots = new List<KlangSnapshotSO>();
        public List<KlangAcousticMaterialSO> acousticMaterials = new List<KlangAcousticMaterialSO>();
    }
}
