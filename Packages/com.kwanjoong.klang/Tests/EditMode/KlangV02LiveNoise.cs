#nullable enable
using System;
using System.Net.Sockets;
using System.Runtime.InteropServices;
using System.Threading;
using Klang.LiveLink;
using Klang.Native;

namespace Klang.Tests
{
    /// <summary>
    /// An authenticated client that sends only broken messages, from a thread of its own. After each one that ends the
    /// connection it comes back. Each kind is in the mix: wrong checksums, wrong lengths, wrong values, wrong headers.
    /// </summary>
    internal sealed class KlangV02LiveNoise : IDisposable
    {
        private readonly KlangV02LiveRig _rig;
        private readonly int _count;
        private readonly Thread _thread;
        private volatile bool _stop;
        internal volatile int Sent, Connections;
        internal volatile Exception? Failure;
        internal bool Done => !_thread.IsAlive;

        internal KlangV02LiveNoise(KlangV02LiveRig rig, int count)
        {
            _rig = rig;
            _count = count;
            rig.Client!.Dispose(); // there is only one seat
            _thread = new Thread(Run) { IsBackground = true, Name = "Klang LiveLink noise" };
            _thread.Start();
        }

        public void Dispose() { _stop = true; _thread.Join(5000); }

        private void Run()
        {
            try
            {
                var random = new Random(11);
                var writer = new KlangLinkWriter(65536);
                while (Sent < _count && !_stop) Session(random, writer);
            }
            catch (Exception error) { Failure = error; }
        }

        private void Session(Random random, KlangLinkWriter writer)
        {
            using Socket socket = _rig.Raw();
            if (!Authenticate(socket, out uint sequence)) { Thread.Sleep(5); return; }
            Connections++;
            var sink = new byte[65536];
            try
            {
                while (Sent < _count && !_stop)
                {
                    // Most sessions take some thousand frames, so that the last one of each may be fatal.
                    writer.Clear();
                    int batch = random.Next(200, 1200);
                    bool fatal = random.Next(4) == 0;
                    int added = 0;
                    for (; added < batch && writer.Buffer.Length - writer.Length > 1200; added++) Add(writer, random);
                    writer.Number(ref sequence);
                    if (fatal) Break(writer, random);
                    if (random.Next(8) == 0) { socket.Send(writer.Buffer, 0, random.Next(writer.Length), SocketFlags.None); Sent += added; return; } // cut in the middle
                    for (int at = 0; at < writer.Length;) at += socket.Send(writer.Buffer, at, Math.Min(8192, writer.Length - at), SocketFlags.None);
                    Sent += added;
                    while (socket.Available > 0) socket.Receive(sink);
                    if (fatal) return;
                }
            }
            catch (SocketException) { } // it has thrown us out, as it should
        }

        private static void Add(KlangLinkWriter writer, Random random)
        {
            Span<byte> noise = stackalloc byte[1024];
            random.NextBytes(noise);
            int start = writer.Length;
            switch (random.Next(4))
            {
                case 0: // the right length and a wrong checksum
                    writer.Add(KlangLinkMessage.SetDsp, noise.Slice(0, 96));
                    MemoryMarshal.Cast<byte, KlangLinkHeader>(writer.Buffer.AsSpan(start, 24))[0].Crc32 ^= 0x5A5A5A5Au;
                    break;
                case 1: // a wrong length for the type
                    writer.Add(KlangLinkMessage.Subscribe, noise.Slice(0, random.Next(0, 80)));
                    break;
                case 2: // a frame that only the player may send, or an unknown one
                    writer.Add(random.Next(2) == 0 ? KlangLinkMessage.Result : (KlangLinkMessage)0x99, noise.Slice(0, 8));
                    break;
                default: // whole and checked, and nonsense: the engine must refuse it
                    writer.Begin(KlangLinkMessage.SetParams);
                    writer.Write(new KlangLinkSetParams { RampMs = float.NaN, Count = 3 });
                    writer.Write(noise.Slice(0, 24));
                    writer.End();
                    break;
            }
        }

        /// <summary>Spoils the last header so that nothing after it can be trusted.</summary>
        private static void Break(KlangLinkWriter writer, Random random)
        {
            int last = 0;
            for (int at = 0; at < writer.Length;)
            {
                last = at;
                at += 24 + (int)MemoryMarshal.Read<KlangLinkHeader>(writer.Buffer.AsSpan(at)).Length;
            }

            Span<KlangLinkHeader> header = MemoryMarshal.Cast<byte, KlangLinkHeader>(writer.Buffer.AsSpan(last, 24));
            switch (random.Next(4))
            {
                case 0: header[0].Magic = 0; break;
                case 1: header[0].Version = 9; break;
                case 2: header[0].Length = 0xFFFFFFFF; break;
                default: header[0].Sequence += 5; break;
            }
        }

        private static bool Authenticate(Socket socket, out uint sequence)
        {
            sequence = 0;
            var reader = new KlangLinkReader(8192);
            var writer = new KlangLinkWriter(256);
            for (int i = 0; i < 50; i++)
            {
                int count = socket.Receive(reader.Buffer, reader.FreeStart, reader.FreeLength, SocketFlags.None, out SocketError error);
                if (count <= 0 || error != SocketError.Success) return false;
                reader.Received(count);
                while (reader.Next(out KlangLinkHeader header, out ReadOnlySpan<byte> payload) == KlangLinkRead.Frame)
                {
                    if (header.Type == KlangLinkMessage.AuthOk) return true;
                    if (header.Type != KlangLinkMessage.Hello) return false;
                    writer.Add(KlangLinkMessage.Auth, Proof(MemoryMarshal.Read<KlangLinkHello>(payload)));
                    writer.Number(ref sequence);
                    socket.Send(writer.Buffer, 0, writer.Length, SocketFlags.None);
                }
            }

            return false;
        }

        private static unsafe KlangLinkAuthMessage Proof(KlangLinkHello hello)
        {
            var message = new KlangLinkAuthMessage { Abi = KlangAbi.KLANG_ABI_VERSION, StructCrc = KlangLinkRules.StructCrc() };
            KlangLinkAuth.ClientMac("", new ReadOnlySpan<byte>(hello.Nonce, 16), new ReadOnlySpan<byte>(message.Nonce, 16)).AsSpan().CopyTo(new Span<byte>(message.Mac, 32));
            return message;
        }
    }
}
