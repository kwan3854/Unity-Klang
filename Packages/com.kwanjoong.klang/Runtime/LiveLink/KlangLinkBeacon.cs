#nullable enable
#pragma warning disable UAC0009 // Unity 7 has no DEVELOPMENT_BUILD: there UNITY_ENABLE_CHECKS decides
#if DEVELOPMENT_BUILD || UNITY_ENABLE_CHECKS || UNITY_EDITOR
using System;
using System.Collections.Generic;
using System.Net;
using System.Net.Sockets;
using System.Runtime.InteropServices;
using System.Text;

namespace Klang.LiveLink
{
    /// <summary>Followed by the project and the device name, one per line.</summary>
    [StructLayout(LayoutKind.Sequential)]
    internal struct KlangLinkBeaconHeader
    {
        internal const uint MagicValue = 0x424E4C4B; // "KLNB" as bytes
        internal const int Size = 12, MaxText = 440;
        public uint Magic;
        public ushort Protocol, Port;
        public uint TextBytes;
    }

    /// <summary>
    /// Tells the local network once per second that a game waits for Klang Studio. It exists only in network mode and is
    /// silent while a client is connected. It says who the game is and nothing else.
    /// </summary>
    internal sealed class KlangLinkBeacon : IDisposable
    {
        private readonly KlangLinkOptions _options;
        private readonly Socket _socket = new Socket(AddressFamily.InterNetwork, SocketType.Dgram, ProtocolType.Udp) { EnableBroadcast = true, Blocking = false };
        private byte[] _datagram = Array.Empty<byte>();
        private int _port;
        private double _next;

        internal KlangLinkBeacon(KlangLinkOptions options) => _options = options;

        internal void Tick(double now, int port)
        {
            if (now < _next) return;
            _next = now + 1.0;
            if (_port != port)
            {
                _port = port;
                _datagram = Build(_options.Project, _options.Device, port);
            }

            // No network, or one that forbids it: the user can still enter the address.
            try { _socket.SendTo(_datagram, _options.BeaconTarget); }
            catch (SocketException) { _next = now + 5.0; }
        }

        internal static byte[] Build(string project, string device, int port)
        {
            byte[] text = Encoding.UTF8.GetBytes(KlangLinkText.Clean(project, 60) + "\n" + KlangLinkText.Clean(device, 60));
            var datagram = new byte[KlangLinkBeaconHeader.Size + text.Length];
            var header = new KlangLinkBeaconHeader { Magic = KlangLinkBeaconHeader.MagicValue, Protocol = KlangLinkHeader.ProtocolVersion, Port = (ushort)port, TextBytes = (uint)text.Length };
            MemoryMarshal.Write(datagram, ref header);
            text.CopyTo(datagram, KlangLinkBeaconHeader.Size);
            return datagram;
        }

        public void Dispose() => _socket.Close();
    }

    /// <summary>
    /// Klang Studio's list of games in the network. Anybody can send such a message, so it is a list of addresses to try and
    /// no more: only the handshake shows whether a game is genuine.
    /// </summary>
    internal sealed class KlangLinkFinder : IDisposable
    {
        internal sealed class Entry { internal string Address = "", Project = "", Device = ""; internal int Port; internal double SeenAt; }

        private const int MaxEntries = 32;
        private const double Lifetime = 5.0;
        private readonly byte[] _buffer = new byte[1024];
        private readonly Socket? _socket;

        internal KlangLinkFinder(int port = KlangLinkRules.BeaconPort)
        {
            var socket = new Socket(AddressFamily.InterNetwork, SocketType.Dgram, ProtocolType.Udp) { Blocking = false };
            try
            {
                socket.SetSocketOption(SocketOptionLevel.Socket, SocketOptionName.ReuseAddress, true); // several Editors may look
                socket.Bind(new IPEndPoint(IPAddress.Any, port));
                Port = ((IPEndPoint)socket.LocalEndPoint!).Port;
                _socket = socket;
            }
            catch (SocketException) { socket.Close(); }
        }

        internal int Port { get; }
        /// <summary>False when another program holds the port.</summary>
        internal bool IsListening => _socket != null;
        internal List<Entry> Entries { get; } = new List<Entry>();

        /// <summary>True when the list has changed.</summary>
        internal bool Pump()
        {
            if (_socket == null) return false;
            double now = KlangLinkClock.Seconds;
            bool changed = Entries.RemoveAll(entry => now - entry.SeenAt > Lifetime) > 0;
            for (int i = 0; i < 32 && _socket.Available > 0; i++)
            {
                EndPoint from = new IPEndPoint(IPAddress.Any, 0);
                int length;
                try { length = _socket.ReceiveFrom(_buffer, ref from); }
                catch (SocketException) { continue; } // longer than any of ours
                changed |= Read(_buffer.AsSpan(0, length), ((IPEndPoint)from).Address.ToString(), now);
            }

            return changed;
        }

        internal bool Read(ReadOnlySpan<byte> datagram, string address, double now)
        {
            if (datagram.Length < KlangLinkBeaconHeader.Size) return false;
            var header = MemoryMarshal.Read<KlangLinkBeaconHeader>(datagram);
            if (header.Magic != KlangLinkBeaconHeader.MagicValue || header.Protocol != KlangLinkHeader.ProtocolVersion || header.Port == 0) return false;
            if (header.TextBytes > KlangLinkBeaconHeader.MaxText || header.TextBytes != datagram.Length - KlangLinkBeaconHeader.Size) return false;
            string[] lines = Encoding.UTF8.GetString(datagram.Slice(KlangLinkBeaconHeader.Size).ToArray()).Split('\n');
            string project = KlangLinkText.Clean(lines[0], 60), device = lines.Length > 1 ? KlangLinkText.Clean(lines[1], 60) : "";
            Entry? entry = Entries.Find(item => item.Address == address && item.Port == header.Port);
            bool changed = entry == null || entry.Project != project || entry.Device != device;
            if (entry == null)
            {
                if (Entries.Count >= MaxEntries) return false;
                Entries.Add(entry = new Entry { Address = address, Port = header.Port });
            }

            entry.Project = project;
            entry.Device = device;
            entry.SeenAt = now;
            return changed;
        }

        public void Dispose() => _socket?.Close();
    }
}
#endif
