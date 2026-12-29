#nullable enable
using Klang.Native;
using UnityEngine;

namespace Klang
{
    internal enum KlangInstanceKind : byte { Free, Event, Strike, Scrape, Track, Stream, Stinger }

    /// <summary>How a voice was reached in an event graph, from the root down. Blend weights and node curves need it.</summary>
    internal unsafe struct KlangVoicePath
    {
        internal const int MaxDepth = 8;
        internal int Count;
        internal fixed int Node[MaxDepth];
        internal fixed int Child[MaxDepth]; // which child of Node was taken

        internal void Push(int node, int child)
        {
            Node[Count] = node;
            Child[Count++] = child;
        }

        internal int Find(int node)
        {
            for (int i = 0; i < Count; i++) if (Node[i] == node) return i;
            return -1;
        }
    }

    /// <summary>One playing event, contact, stream, stinger or track: what a <see cref="KlangHandle"/> points to.</summary>
    internal struct KlangInstance
    {
        internal KlangInstanceKind Kind;
        internal KlangBusKind Bus;
        internal byte Priority;
        internal bool Paused, Stopping, HasPosition, HasObstruction, FixedSeed;
        /// <summary>Work for the next flush.</summary>
        internal bool MotionDirty, ParametersDirty, AcousticsDirty, ScrapeDirty;
        internal int Generation;
        internal KlangEventData? Event;
        internal int FirstVoice, FirstProgram;
        internal int ActiveSlot;
        internal int Previous, Next; // instances of the same event, oldest first; Next also links free ones
        internal int StartedFrame;
        internal uint ParameterMask, Rng;
        internal ulong PausedAt;
        internal Vector3 Position, Velocity, Forward;
        internal KlangObstruction Obstruction, SentObstruction;
        internal float GainDb, PitchSemitones, ReverbSendDb, StopFadeMs, MinDistance, MaxDistance;
        internal int Order; // contacts: which one is older
        internal NativeContinuousSynthParams Scrape;
        internal KlangId Id; // stinger or track
        internal float DuckDb;
        internal ulong Stream;
        internal KlangSpatialMode StreamMode;
        /// <summary>The object it plays for, the key of limits per emitter.</summary>
        internal ulong Emitter;
        /// <summary>Its id in the native engine, 0 without one. KeepOpen: that one only ends when it is told to.</summary>
        internal ulong Native;
        internal bool KeepOpen;
    }

    internal struct KlangVoiceMix { internal float Gain, Pitch, LowPass, HighPass, Reverb, RampMs; }

    /// <summary>A native voice that belongs to an instance.</summary>
    internal struct KlangVoiceSlot
    {
        internal int Instance, Next; // Next: the instance's list, or the free list
        internal ulong Id;
        internal int Leaf;           // node, or -1 outside event graphs
        internal int StartedFrame;
        internal float LayerDb;
        internal bool Fading, Endless;
        internal KlangVoicePath Path;
        internal KlangVoiceMix Sent;
    }

    /// <summary>A timeline or continuous sequence that still has something to start.</summary>
    internal struct KlangProgram
    {
        internal int Instance, Next, Node, NextChild, Loops;
        internal ulong Origin; // engine sample of time 0, or of the next step in a sequence
        internal KlangVoicePath Path;
    }

    /// <summary>What a branch of the graph needs to know while it starts.</summary>
    internal struct KlangStart
    {
        internal int Instance;
        internal ulong At, Stop; // engine samples: 0 is now, and never
        internal float FadeInMs, FadeOutMs;
        internal uint Quantize;
        internal bool CatchUp;
        internal int Voices;
        internal KlangError Error;
    }
}
