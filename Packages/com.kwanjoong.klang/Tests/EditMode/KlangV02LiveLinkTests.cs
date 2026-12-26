#nullable enable
using System;
using System.Collections.Generic;
using System.Net;
using System.Net.Sockets;
using System.Runtime.InteropServices;
using System.Text;
using System.Threading;
using Klang.LiveLink;
using Klang.Native;
using NUnit.Framework;
using UnityEngine;

namespace Klang.Tests
{
    /// <summary>The protocol of LiveLink over a real loopback socket: gate U11 without a player.</summary>
    public sealed class KlangV02LiveLinkTests
    {
        private KlangV02LiveRig? _rig;

        [TearDown] public void TearDown() { _rig?.Dispose(); _rig = null; }

        private KlangV02LiveRig Rig(KlangBackendMode backend = KlangBackendMode.Silent, Action<KlangLinkOptions>? change = null) => _rig = new KlangV02LiveRig(backend, change);

        // ---- Frames ----

        [Test] public unsafe void TheWireFormatIsTheOneOfTheSpecification()
        {
            Assert.That(KlangLinkCrc.Of(Encoding.ASCII.GetBytes("123456789")), Is.EqualTo(0xCBF43926u));
            Assert.That(sizeof(KlangLinkHeader), Is.EqualTo(24));
            var writer = new KlangLinkWriter(256);
            uint sequence = 0;
            writer.Add(KlangLinkMessage.Ping, 1.5);
            writer.Number(ref sequence);
            Assert.That(Encoding.ASCII.GetString(writer.Buffer, 0, 4), Is.EqualTo("KLNK"));
            Assert.That(writer.Buffer[4], Is.EqualTo(1), "version");
            Assert.That(writer.Buffer[5], Is.EqualTo(4), "type");
            Assert.That(BitConverter.ToUInt32(writer.Buffer, 8), Is.EqualTo(1u), "sequence");
            Assert.That(BitConverter.ToUInt32(writer.Buffer, 12), Is.EqualTo(8u), "length");
            Assert.That(BitConverter.ToUInt32(writer.Buffer, 16), Is.EqualTo(KlangLinkCrc.Of(writer.Buffer.AsSpan(24, 8))), "checksum");
            Assert.That(sizeof(KlangLinkHello), Is.EqualTo(48));
            Assert.That(sizeof(KlangLinkAuthMessage), Is.EqualTo(56));
            Assert.That(sizeof(KlangLinkSubscribe), Is.EqualTo(80));
            Assert.That(sizeof(KlangLinkSetParams), Is.EqualTo(8));
            Assert.That(sizeof(KlangLinkSetDsp), Is.EqualTo(96));
            Assert.That(sizeof(KlangLinkPath), Is.EqualTo(112));
            Assert.That(sizeof(KlangLinkName), Is.EqualTo(16));
            Assert.That(sizeof(KlangLinkBeaconHeader), Is.EqualTo(12));
        }

        [Test] public void AFrameThatDoesNotFitLeavesNoTrace()
        {
            var writer = new KlangLinkWriter(80);
            Assert.That(writer.Add(KlangLinkMessage.Ping, 1.0));
            Assert.That(writer.Add(KlangLinkMessage.Names, new byte[64]), Is.False);
            Assert.That(writer.Length, Is.EqualTo(32));
            Assert.That(writer.Add(KlangLinkMessage.Pong, 2.0));
            Assert.That(writer.Length, Is.EqualTo(64));
        }

        [Test] public void AReaderFindsTheSameFramesHoweverTheBytesArrive([Values(1, 7, 24, 1000)] int piece)
        {
            var writer = new KlangLinkWriter(4096);
            uint sequence = 0;
            for (int i = 0; i < 20; i++) writer.Add(KlangLinkMessage.Ping, (double)i);
            writer.Begin((KlangLinkMessage)0x77); // a message of a later version is skipped
            writer.Write(new byte[300]);
            writer.End();
            writer.Add(KlangLinkMessage.Ping, 20.0);
            writer.Number(ref sequence);
            var reader = new KlangLinkReader(256);
            var seen = new List<double>();
            for (int at = 0; at < writer.Length;)
            {
                int count = Math.Min(Math.Min(piece, reader.FreeLength), writer.Length - at);
                Buffer.BlockCopy(writer.Buffer, at, reader.Buffer, reader.FreeStart, count);
                reader.Received(count);
                at += count;
                while (reader.Next(out _, out ReadOnlySpan<byte> payload) == KlangLinkRead.Frame) seen.Add(MemoryMarshal.Read<double>(payload));
            }

            Assert.That(seen.Count, Is.EqualTo(21));
            for (int i = 0; i < seen.Count; i++) Assert.That(seen[i], Is.EqualTo(i));
        }

        [Test] public void AHundredThousandMalformedFramesNeverPassForGoodOnes()
        {
            var random = new System.Random(20260727);
            var writer = new KlangLinkWriter(1024);
            var reader = new KlangLinkReader(16384);
            KlangLinkMessage[] types = (KlangLinkMessage[])Enum.GetValues(typeof(KlangLinkMessage));
            var noise = new byte[512];
            int damaged = 0, broken = 0, waiting = 0;
            for (int i = 0; i < 100000; i++)
            {
                reader.Reset();
                writer.Clear();
                uint sequence = 0;
                random.NextBytes(noise);
                writer.Begin(types[random.Next(types.Length)]);
                writer.Write(noise.AsSpan(0, random.Next(noise.Length)));
                writer.End();
                writer.Number(ref sequence);
                Span<KlangLinkHeader> header = MemoryMarshal.Cast<byte, KlangLinkHeader>(writer.Buffer.AsSpan(0, 24));
                uint wrong = (uint)random.Next(1, int.MaxValue);
                switch (random.Next(7))
                {
                    case 0: header[0].Crc32 ^= wrong; break;
                    case 1: header[0].Length = (uint)random.Next() * 2u + 1u; break;
                    case 2: header[0].Length = (uint)random.Next(KlangLinkHeader.MaxPayload * 2); header[0].Crc32 ^= wrong; break;
                    case 3: header[0].Magic ^= wrong; break;
                    case 4: header[0].Version = (byte)random.Next(2, 256); break;
                    case 5: header[0].Sequence += wrong; break;
                    default: header[0].Crc32 ^= wrong; header[0].Type = (KlangLinkMessage)random.Next(256); break;
                }

                Buffer.BlockCopy(writer.Buffer, 0, reader.Buffer, 0, writer.Length);
                reader.Received(writer.Length);
                KlangLinkRead read = reader.Next(out _, out ReadOnlySpan<byte> payload);
                if (read == KlangLinkRead.Frame) Assert.Fail("frame " + i + " was accepted");
                if (payload.Length != 0) Assert.Fail("frame " + i + " gave out " + payload.Length + " bytes");
                if (read == KlangLinkRead.Damaged) damaged++; else if (read == KlangLinkRead.Broken) broken++; else waiting++;
            }

            TestContext.WriteLine("damaged " + damaged + ", broken " + broken + ", skipped or incomplete " + waiting);
            Assert.That(damaged, Is.GreaterThan(10000));
            Assert.That(broken, Is.GreaterThan(10000));
        }

        [Test] public void NoMessageIsAcceptedWithAnotherLength()
        {
            foreach (KlangLinkMessage type in Enum.GetValues(typeof(KlangLinkMessage)))
            {
                Assert.That(KlangLinkRules.Accepts(type, KlangLinkHeader.MaxPayload + 1u, out _), Is.False, type.ToString());
                Assert.That(KlangLinkRules.Accepts(type, uint.MaxValue, out _), Is.False, type.ToString());
                Assert.That(KlangLinkRules.Accepts(type, 1u, out bool known), Is.False, type.ToString());
                Assert.That(known, type.ToString());
            }

            Assert.That(KlangLinkRules.Accepts((KlangLinkMessage)0x77, 1u, out bool unknown));
            Assert.That(unknown, Is.False);
        }

        // ---- Handshake ----

        [Test] public void AClientConnectsWithinTwoSeconds([Values("", KlangV02LiveRig.Secret)] string secret)
        {
            KlangV02LiveRig rig = Rig(change: options => options.Secret = secret);
            rig.GameFrame(); // the engine tells its rate
            double start = KlangLinkClock.Seconds;
            KlangLinkClient client = rig.Connect(secret);
            double took = KlangLinkClock.Seconds - start;
            TestContext.WriteLine("connected after " + (took * 1000.0).ToString("0.0") + " ms");
            Assert.That(took, Is.LessThan(2.0));
            Assert.That(client.Project, Is.EqualTo("Loopback"));
            Assert.That(client.Device, Is.EqualTo("This machine"));
            Assert.That(client.BuildId, Is.EqualTo(42UL));
            Assert.That(client.EngineRate, Is.EqualTo(KlangV02LiveRig.Rate));
            rig.Until(() => client.LatencyMs > 0f, "an answer to the ping");
        }

        [Test] public void ThreeWrongSecretsCloseThePortForAWhile()
        {
            KlangV02LiveRig rig = Rig(change: options => { options.Secret = KlangV02LiveRig.Secret; options.LockSeconds = 0.8; });
            for (int i = 0; i < 3; i++)
            {
                KlangLinkClient wrong = rig.Open("another secret, also long");
                rig.Until(() => wrong.Current == KlangLinkClient.State.Closed, "the refusal");
                Assert.That(wrong.Reason, Is.EqualTo(KlangLinkBye.WrongSecret), wrong.Problem);
            }

            // Even the right one gets no answer now.
            KlangLinkClient locked = rig.Open(KlangV02LiveRig.Secret);
            rig.Until(() => locked.Current == KlangLinkClient.State.Closed, "the closed port");
            Assert.That(locked.Problem, Does.StartWith("Nothing answers"));
            rig.Run(0.9);
            rig.Connect(KlangV02LiveRig.Secret);
            Assert.That(new KlangLinkOptions().LockSeconds, Is.EqualTo(30.0), "what a player uses");
        }

        [Test] public void TwoWrongSecretsAreForgottenAfterARightOne()
        {
            KlangV02LiveRig rig = Rig(change: options => { options.Secret = KlangV02LiveRig.Secret; options.LockSeconds = 60.0; });
            for (int round = 0; round < 2; round++)
            {
                for (int i = 0; i < 2; i++)
                {
                    KlangLinkClient wrong = rig.Open("wrong");
                    rig.Until(() => wrong.Current == KlangLinkClient.State.Closed, "the refusal");
                }

                rig.Connect(KlangV02LiveRig.Secret);
            }
        }

        [Test] public void AClientWithoutASecretSaysSoBeforeItTries()
        {
            KlangV02LiveRig rig = Rig(change: options => options.Secret = KlangV02LiveRig.Secret);
            KlangLinkClient client = rig.Open("");
            rig.Until(() => client.Current == KlangLinkClient.State.Closed, "the end");
            Assert.That(client.Problem, Does.Contain("shared secret"));
        }

        [Test] public void AnImpostorThatDoesNotKnowTheSecretIsFound()
        {
            // It answers like a game, but cannot make the second proof.
            using var listener = new Socket(AddressFamily.InterNetwork, SocketType.Stream, ProtocolType.Tcp);
            listener.Bind(new IPEndPoint(IPAddress.Loopback, 0));
            listener.Listen(1);
            using var client = new KlangLinkClient("127.0.0.1", ((IPEndPoint)listener.LocalEndPoint!).Port, KlangV02LiveRig.Secret);
            using Socket game = listener.Accept();
            var writer = new KlangLinkWriter(1024);
            uint sequence = 0;
            writer.Begin(KlangLinkMessage.Hello);
            writer.Write(new KlangLinkHello { Protocol = 1, Abi = KlangAbi.KLANG_ABI_VERSION, Flags = KlangLinkHello.NeedsSecret, StructCount = (uint)KlangNativeBackend.StructSizes.Length });
            writer.Write(MemoryMarshal.AsBytes(KlangNativeBackend.StructSizes.AsSpan()));
            writer.End();
            writer.Add(KlangLinkMessage.AuthOk, new byte[32]);
            writer.Number(ref sequence);
            game.Send(writer.Buffer, 0, writer.Length, SocketFlags.None);
            double end = KlangLinkClock.Seconds + 3.0;
            while (client.Current != KlangLinkClient.State.Closed && KlangLinkClock.Seconds < end) { client.Pump(); Thread.Sleep(1); }
            Assert.That(client.Current, Is.EqualTo(KlangLinkClient.State.Closed));
            Assert.That(client.Problem, Does.Contain("does not know the secret"));
        }

        [Test] public void NetworkModeNeedsAStrongSecret([Values("", "fifteen letters")] string secret)
        {
            var options = new KlangLinkOptions { Mode = KlangLiveLinkMode.Network, Port = 0, Secret = secret, Announce = false };
            Assert.That(KlangLinkServer.Start(options, out string problem), Is.Null);
            Assert.That(problem, Does.Contain("16"));
            options.Secret = "sixteen letters!";
            using KlangLinkServer? server = KlangLinkServer.Start(options, out problem);
            Assert.That(server, Is.Not.Null, problem);
        }

        [Test] public void APortInUseIsReportedAndNothingElseHappens()
        {
            using var other = new Socket(AddressFamily.InterNetwork, SocketType.Stream, ProtocolType.Tcp);
            other.Bind(new IPEndPoint(IPAddress.Loopback, 0));
            other.Listen(1);
            int port = ((IPEndPoint)other.LocalEndPoint!).Port;
            Assert.That(KlangLinkServer.Start(new KlangLinkOptions { Port = port }, out string problem), Is.Null);
            Assert.That(problem, Does.Contain(port.ToString()));
        }

        [Test] public void ASecondClientHearsThatTheGameIsBusy()
        {
            KlangV02LiveRig rig = Rig();
            KlangLinkClient first = rig.Connect();
            using var second = new KlangLinkClient("127.0.0.1", rig.Server.Port, "");
            rig.Until(() => { second.Pump(); return second.Current == KlangLinkClient.State.Closed; }, "the refusal");
            Assert.That(second.Reason, Is.EqualTo(KlangLinkBye.Busy), second.Problem);
            rig.Run(0.1);
            Assert.That(first.IsConnected);
            first.Dispose();
            rig.Until(() => !rig.Session.IsConnected, "the end of the first");
            rig.Connect();
        }

        [Test] public void NothingIsDoneForAClientThatHasNotAuthenticated()
        {
            KlangV02LiveRig rig = Rig(change: options => options.HandshakeSeconds = 0.3);
            var writer = new KlangLinkWriter(256);
            uint sequence = 0;
            writer.Add(KlangLinkMessage.RevertAll, ReadOnlySpan<byte>.Empty);
            writer.Number(ref sequence);
            using (Socket socket = rig.Raw())
            {
                socket.Send(writer.Buffer, 0, writer.Length, SocketFlags.None);
                Assert.That(ReasonOf(socket), Is.EqualTo(KlangLinkBye.NotAuthenticated));
            }

            // One that says nothing does not hold the only seat for long.
            using (Socket silent = rig.Raw()) Assert.That(ReasonOf(silent), Is.EqualTo(KlangLinkBye.Timeout));
            Assert.That(rig.Session.IsConnected, Is.False);
            rig.Connect();
        }

        /// <summary>Reads the greeting and then the goodbye.</summary>
        private static KlangLinkBye ReasonOf(Socket socket)
        {
            var reader = new KlangLinkReader(8192);
            for (int i = 0; i < 100; i++)
            {
                int count = socket.Receive(reader.Buffer, reader.FreeStart, reader.FreeLength, SocketFlags.None);
                if (count == 0) break;
                reader.Received(count);
                while (reader.Next(out KlangLinkHeader header, out ReadOnlySpan<byte> payload) == KlangLinkRead.Frame)
                    if (header.Type == KlangLinkMessage.Bye) return (KlangLinkBye)MemoryMarshal.Read<uint>(payload);
            }

            Assert.Fail("the connection ended without a goodbye");
            return default;
        }

        [Test] public void AGameWithAnotherKlangIsRefused()
        {
            KlangV02LiveRig rig = Rig();
            using Socket socket = rig.Raw();
            var reader = new KlangLinkReader(8192);
            KlangLinkHeader header;
            ReadOnlySpan<byte> payload;
            do reader.Received(socket.Receive(reader.Buffer, reader.FreeStart, reader.FreeLength, SocketFlags.None));
            while (reader.Next(out header, out payload) != KlangLinkRead.Frame);
            Assert.That(header.Type, Is.EqualTo(KlangLinkMessage.Hello));
            var writer = new KlangLinkWriter(256);
            uint sequence = 0;
            writer.Add(KlangLinkMessage.Auth, Proof(MemoryMarshal.Read<KlangLinkHello>(payload), KlangAbi.KLANG_ABI_VERSION + 1u));
            writer.Number(ref sequence);
            socket.Send(writer.Buffer, 0, writer.Length, SocketFlags.None);
            // The stream goes on with number 2, so the same reader continues.
            KlangLinkRead read;
            while ((read = reader.Next(out header, out payload)) == KlangLinkRead.Nothing) reader.Received(socket.Receive(reader.Buffer, reader.FreeStart, reader.FreeLength, SocketFlags.None));
            Assert.That(read, Is.EqualTo(KlangLinkRead.Frame));
            Assert.That(header.Type, Is.EqualTo(KlangLinkMessage.Bye));
            Assert.That((KlangLinkBye)MemoryMarshal.Read<uint>(payload), Is.EqualTo(KlangLinkBye.Mismatch));
        }

        private static unsafe KlangLinkAuthMessage Proof(KlangLinkHello hello, uint abi)
        {
            var message = new KlangLinkAuthMessage { Abi = abi, StructCrc = KlangLinkRules.StructCrc() };
            byte[] mac = KlangLinkAuth.ClientMac("", new ReadOnlySpan<byte>(hello.Nonce, 16), new ReadOnlySpan<byte>(message.Nonce, 16));
            mac.AsSpan().CopyTo(new Span<byte>(message.Mac, 32));
            return message;
        }

        // ---- Bad weather ----

        [Test] public void AHundredThousandDamagedMessagesDoNotDisturbTheGame()
        {
            KlangV02LiveRig rig = Rig();
            rig.Play();
            rig.Connect();
            rig.Subscribe();
            int before = rig.Frames[KlangLinkMessage.Result];
            // Behind the client's back, but with its connection and its numbers: every one gets as far as it can.
            using var noise = new KlangV02LiveNoise(rig, 100000);
            double end = KlangLinkClock.Seconds + 40.0;
            while (!noise.Done && KlangLinkClock.Seconds < end) { rig.GameFrame(); Thread.Sleep(1); }
            TestContext.WriteLine(noise.Sent + " malformed frames over " + noise.Connections + " connections, " + rig.Engine.Clock / KlangV02LiveRig.Block + " frames of the game");
            Assert.That(noise.Failure, Is.Null);
            Assert.That(noise.Sent, Is.GreaterThanOrEqualTo(100000));
            Assert.That(before, Is.GreaterThan(0));
            Assert.That(rig.Session.Overrides.IsEmpty, "a damaged message changed something");
            rig.Client!.Dispose();
            rig.Until(() => !rig.Session.IsConnected, "the end of the last connection");
            rig.Connect();
            rig.Subscribe();
            int stats = rig.Frames[KlangLinkMessage.Stats];
            rig.Until(() => rig.Frames[KlangLinkMessage.Stats] > stats + 5, "telemetry afterwards");
        }

        [Test] public void ConnectionsThatBreakAnywhereLeaveTheServerReady()
        {
            KlangV02LiveRig rig = Rig();
            var random = new System.Random(7);
            for (int i = 0; i < 60; i++)
            {
                using Socket socket = rig.Raw();
                var bytes = new byte[random.Next(0, 90)];
                random.NextBytes(bytes);
                if (bytes.Length > 0) socket.Send(bytes);
                if (i % 2 == 0) socket.LingerState = new LingerOption(true, 0); // a reset instead of a goodbye
                rig.GameFrame();
            }

            rig.Connect();
        }

        [Test] public void AClientThatDoesNotReadCostsFramesAndNotTime()
        {
            KlangV02LiveRig rig = Rig();
            for (int i = 0; i < 64; i++) rig.Play();
            rig.Connect();
            rig.Subscribe();
            double slowest = 0.0;
            // 64 voices at 60 Hz are 0.3 MB/s. The buffers of both sockets are full long before the end.
            for (int i = 0; i < 4000; i++)
            {
                double start = KlangLinkClock.Seconds;
                rig.GameFrame();
                slowest = Math.Max(slowest, KlangLinkClock.Seconds - start);
                if (i % 4 == 0) Thread.Sleep(1);
            }

            TestContext.WriteLine("slowest frame " + (slowest * 1000.0).ToString("0.00") + " ms");
            Assert.That(rig.Session.IsConnected);
            rig.Until(() => rig.Frames[KlangLinkMessage.Stats] > 10, "telemetry");
            Assert.That(slowest, Is.LessThan(0.25));
        }

        // ---- Beacon and command line ----

        [Test] public void TheBeaconIsHeardAndFalseOnesAreNot()
        {
            using var finder = new KlangLinkFinder(0);
            Assert.That(finder.IsListening);
            var target = new IPEndPoint(IPAddress.Loopback, finder.Port);
            var options = new KlangLinkOptions { Mode = KlangLiveLinkMode.Network, Port = 0, Secret = KlangV02LiveRig.Secret, Project = "Kitchen <b>1.0</b>", Device = "Phone\u202E", BeaconTarget = target };
            using KlangLinkServer? server = KlangLinkServer.Start(options, out string problem);
            Assert.That(server, Is.Not.Null, problem);
            double end = KlangLinkClock.Seconds + 3.0;
            while (finder.Entries.Count == 0 && KlangLinkClock.Seconds < end) { finder.Pump(); Thread.Sleep(5); }
            Assert.That(finder.Entries.Count, Is.EqualTo(1));
            Assert.That(finder.Entries[0].Port, Is.EqualTo(server!.Port));
            Assert.That(finder.Entries[0].Address, Is.EqualTo("127.0.0.1"));
            Assert.That(finder.Entries[0].Project, Does.Not.Contain("<"));
            Assert.That(finder.Entries[0].Device, Is.EqualTo("Phone"));

            byte[] good = KlangLinkBeacon.Build("A", "B", 1234);
            double now = KlangLinkClock.Seconds;
            var random = new System.Random(3);
            for (int i = 0; i < 2000; i++)
            {
                byte[] bad = (byte[])good.Clone();
                int at = random.Next(12); // any byte of the header
                bad[at] ^= (byte)random.Next(1, 256);
                if (at == 6 || at == 7) Array.Resize(ref bad, random.Next(good.Length)); // the port can be any number
                finder.Read(bad, "10.0.0.1", now);
            }

            Assert.That(finder.Entries.Count, Is.EqualTo(1));
            for (int i = 0; i < 1000; i++) finder.Read(good, "10.0." + i / 256 + "." + i % 256, now);
            Assert.That(finder.Entries.Count, Is.LessThanOrEqualTo(32), "a flood fills the list");
        }

        [Test] public void OnlyNetworkModeAnnouncesItself()
        {
            using var finder = new KlangLinkFinder(0);
            var options = new KlangLinkOptions { Port = 0, BeaconTarget = new IPEndPoint(IPAddress.Loopback, finder.Port) };
            using KlangLinkServer? server = KlangLinkServer.Start(options, out string problem);
            Assert.That(server, Is.Not.Null, problem);
            for (int i = 0; i < 30; i++) { finder.Pump(); Thread.Sleep(10); }
            Assert.That(finder.Entries, Is.Empty);
        }

        [TestCase("", KlangLiveLinkMode.Off, KlangLiveLinkMode.Off)]
        [TestCase("", KlangLiveLinkMode.Network, KlangLiveLinkMode.Network)]
        [TestCase("-klang-livelink", KlangLiveLinkMode.Off, KlangLiveLinkMode.Local)]
        [TestCase("-klang-livelink -batchmode", KlangLiveLinkMode.Off, KlangLiveLinkMode.Local)]
        [TestCase("-x -klang-livelink network", KlangLiveLinkMode.Off, KlangLiveLinkMode.Network)]
        [TestCase("-klang-livelink off", KlangLiveLinkMode.Network, KlangLiveLinkMode.Off)]
        public void TheCommandLineWins(string arguments, KlangLiveLinkMode setting, KlangLiveLinkMode expected)
            => Assert.That(KlangLiveLinkHost.ModeOf(arguments.Split(' '), setting), Is.EqualTo(expected));
    }
}
