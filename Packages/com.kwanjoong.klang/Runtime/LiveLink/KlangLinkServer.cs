#nullable enable
#pragma warning disable UAC0009 // Unity 7 has no DEVELOPMENT_BUILD: there UNITY_ENABLE_CHECKS decides
#if DEVELOPMENT_BUILD || UNITY_ENABLE_CHECKS || UNITY_EDITOR
using System;
using System.Net;
using System.Net.Sockets;
using System.Runtime.InteropServices;
using System.Text;
using System.Threading;
using Klang.Native;

namespace Klang.LiveLink
{
    /// <summary>What a server needs to know before it starts.</summary>
    internal sealed class KlangLinkOptions
    {
        internal KlangLiveLinkMode Mode = KlangLiveLinkMode.Local;
        /// <summary>0 lets the system choose, for tests.</summary>
        internal int Port = KlangLinkRules.Port;
        internal string Secret = "", Project = "", Device = "", Platform = "";
        internal ulong BuildId;
        internal bool Announce = true;
        /// <summary>How long the port stays closed after three wrong secrets.</summary>
        internal double LockSeconds = 30.0;
        internal double HandshakeSeconds = 5.0, SilenceSeconds = 10.0;
        /// <summary>How long changes stay after the client has gone.</summary>
        internal double KeepSeconds = 5.0;
        internal IPEndPoint BeaconTarget = new IPEndPoint(IPAddress.Broadcast, KlangLinkRules.BeaconPort);
    }

    /// <summary>
    /// The player's end. One thread of its own has the sockets, so neither a slow network nor a game that hangs gets in the
    /// way of the other. The main thread hands it telemetry in three buffers and takes the messages of the client from a
    /// fourth. It serves one client at a time. Once that one is in, nothing here allocates.
    /// </summary>
    internal sealed class KlangLinkServer : IDisposable
    {
        internal const int TickBytes = 65536, Ticks = 3, InboxBytes = 32768, MaxFailures = 3;

        private readonly KlangLinkOptions _options;
        private readonly KlangLinkWriter[] _ticks = new KlangLinkWriter[Ticks];
        private readonly int[] _tickEpochs = new int[Ticks]; // 0 = free
        private readonly KlangLinkWriter _answers = new KlangLinkWriter(4096);
        private readonly KlangLinkReader _reader = new KlangLinkReader(16384);
        private readonly object _inboxLock = new object();
        private KlangLinkWriter _inbox = new KlangLinkWriter(InboxBytes), _taken = new KlangLinkWriter(InboxBytes);
        private readonly KlangLinkBeacon? _beacon;
        private Socket? _listener, _client;
        private Thread? _thread;
        private byte[] _nonce = Array.Empty<byte>();
        private volatile bool _stopping;
        private volatile int _epoch; // of the client that is in; 0 = none
        private volatile int _engineRate;
        private int _epochs, _failures, _fill, _next, _sent;
        private bool _sending; // in the middle of the tick _next
        private int _answersSent, _answersNumbered;
        private uint _sequence;
        private double _closedUntil, _greetedAt, _heardAt;

        private KlangLinkServer(KlangLinkOptions options)
        {
            _options = options;
            for (int i = 0; i < Ticks; i++) _ticks[i] = new KlangLinkWriter(TickBytes);
            if (options.Mode == KlangLiveLinkMode.Network && options.Announce) _beacon = new KlangLinkBeacon(options);
        }

        /// <summary>Opens the port and starts the thread. The reason of a refusal is for the log of the player.</summary>
        internal static KlangLinkServer? Start(KlangLinkOptions options, out string problem)
        {
            problem = "";
            if (options.Mode == KlangLiveLinkMode.Off) { problem = "Live link is off."; return null; }
            if (options.Mode == KlangLiveLinkMode.Network && !KlangLinkSecret.IsStrong(options.Secret))
            {
                problem = "Live link over the network needs a shared secret of at least " + KlangLinkAuth.MinSecretLength + " characters. Set it in Klang Studio and build again.";
                return null;
            }

            var server = new KlangLinkServer(options);
            try { server.Open(); }
            catch (SocketException error)
            {
                problem = "Live link cannot open port " + options.Port + ": " + error.SocketErrorCode + ". Another game with live link may be running.";
                server.Dispose();
                return null;
            }

            server._thread = new Thread(server.Run) { IsBackground = true, Name = "Klang LiveLink" };
            server._thread.Start();
            return server;
        }

        /// <summary>The port in use. It stays the same when the server opens it again.</summary>
        internal int Port { get; private set; }
        /// <summary>Which client is in, counted from 1. 0 while there is none.</summary>
        internal int Epoch => _epoch;
        internal int EngineRate { set => _engineRate = value; }

        // ---- Main thread ----

        /// <summary>A buffer for the telemetry of this frame, or null while the network has not taken the last three.</summary>
        internal KlangLinkWriter? BeginTick()
        {
            if (Volatile.Read(ref _tickEpochs[_fill]) != 0) return null;
            _ticks[_fill].Clear();
            return _ticks[_fill];
        }

        internal void CommitTick(int epoch)
        {
            if (_ticks[_fill].IsEmpty || epoch == 0) return;
            Volatile.Write(ref _tickEpochs[_fill], epoch);
            _fill = (_fill + 1) % Ticks;
        }

        /// <summary>The messages since the last call, whole and checked, one after another. Good until the next call.</summary>
        internal ReadOnlySpan<byte> TakeInbox(out int epoch)
        {
            lock (_inboxLock)
            {
                epoch = _epoch;
                (_inbox, _taken) = (_taken, _inbox);
                _inbox.Clear();
            }

            return _taken.Buffer.AsSpan(0, _taken.Length);
        }

        public void Dispose()
        {
            _stopping = true;
            if (_thread != null && _thread != Thread.CurrentThread) _thread.Join(1000);
            Drop();
            _listener?.Close();
            _listener = null;
            _beacon?.Dispose();
        }

        // ---- Socket thread ----

        private void Open()
        {
            var listener = new Socket(AddressFamily.InterNetwork, SocketType.Stream, ProtocolType.Tcp);
            try
            {
                // After a restart of the game its old connections would hold the port for a minute.
                listener.SetSocketOption(SocketOptionLevel.Socket, SocketOptionName.ReuseAddress, true);
                listener.Bind(new IPEndPoint(_options.Mode == KlangLiveLinkMode.Network ? IPAddress.Any : IPAddress.Loopback, Port != 0 ? Port : _options.Port));
                listener.Listen(4);
            }
            catch (SocketException) { listener.Close(); throw; }
            Port = ((IPEndPoint)listener.LocalEndPoint!).Port;
            _listener = listener;
        }

        private void Run()
        {
            while (!_stopping)
            {
                try { Step(KlangLinkClock.Seconds); }
                catch (Exception)
                {
                    // The network went away, or the phone changed it. Whatever it was: a tool must not end the game with an
                    // exception on a thread of its own. Start over in a moment.
                    Drop();
                    _listener?.Close();
                    _listener = null;
                    _closedUntil = KlangLinkClock.Seconds + 0.5;
                }
            }

            if (_client != null) End(KlangLinkBye.Closed, "The game has ended.");
        }

        private void Step(double now)
        {
            if (_listener == null)
            {
                if (now < _closedUntil) { Thread.Sleep(10); return; }
                Open();
            }

            // With a client the wait is below, for what it says.
            if (_listener!.Poll(_client == null ? 20000 : 0, SelectMode.SelectRead)) Accept(_listener, now);
            if (_client == null) { _beacon?.Tick(now, Port); return; }
            if (_client.Poll(3000, SelectMode.SelectRead)) Receive(now);
            if (_client == null) return;
            if (_epoch == 0 && now - _greetedAt > _options.HandshakeSeconds) End(KlangLinkBye.Timeout, "There was no answer to the greeting.");
            else if (_epoch != 0 && now - _heardAt > _options.SilenceSeconds) End(KlangLinkBye.Timeout, "Nothing was heard for " + _options.SilenceSeconds + " s.");
            else Send();
        }

        private void Accept(Socket listener, double now)
        {
            Socket? socket = null;
            try
            {
                socket = listener.Accept();
                socket.Blocking = false;
                socket.NoDelay = true;
                socket.SendBufferSize = 2 * TickBytes;
            }
            catch (Exception error) when (error is SocketException || error is ArgumentException || error is ObjectDisposedException)
            {
                // It has gone again already. macOS then refuses the options, which Mono reports as a wrong argument.
                socket?.Close();
                return;
            }

            if (_client != null) Refuse(socket);
            else Greet(socket, now);
        }

        private void Greet(Socket socket, double now)
        {
            _client = socket;
            _nonce = KlangLinkAuth.NewNonce();
            _reader.Reset();
            _answers.Clear();
            _answersSent = _answersNumbered = 0;
            _sequence = 0;
            _sending = false;
            _greetedAt = _heardAt = now;
            WriteHello();
            Send();
        }

        private void Refuse(Socket socket)
        {
            var bye = new KlangLinkWriter(256);
            WriteBye(bye, KlangLinkBye.Busy, "Somebody else is connected to this game.");
            uint sequence = 0;
            bye.Number(ref sequence);
            socket.Send(bye.Buffer, 0, bye.Length, SocketFlags.None, out _);
            Close(socket);
        }

        private unsafe void WriteHello()
        {
            byte[] names = Encoding.UTF8.GetBytes(Line(_options.Project) + "\n" + Line(_options.Device) + "\n" + Line(_options.Platform));
            var hello = new KlangLinkHello
            {
                Protocol = KlangLinkHeader.ProtocolVersion, Abi = KlangAbi.KLANG_ABI_VERSION, BuildId = _options.BuildId, EngineRate = (uint)_engineRate,
                Flags = _options.Secret.Length > 0 ? KlangLinkHello.NeedsSecret : 0u, StructCount = (uint)KlangNativeBackend.StructSizes.Length, TextBytes = (uint)names.Length,
            };
            _nonce.AsSpan().CopyTo(new Span<byte>(hello.Nonce, KlangLinkAuth.NonceBytes));
            _answers.Begin(KlangLinkMessage.Hello);
            _answers.Write(hello);
            _answers.Write(MemoryMarshal.AsBytes(KlangNativeBackend.StructSizes.AsSpan()));
            _answers.Write(names);
            _answers.End();
        }

        private static string Line(string text) => (text.Length > 100 ? text.Substring(0, 100) : text).Replace('\n', ' ');

        private void Receive(double now)
        {
            int count = _client!.Receive(_reader.Buffer, _reader.FreeStart, _reader.FreeLength, SocketFlags.None, out SocketError error);
            if (error == SocketError.WouldBlock) return;
            if (count <= 0 || error != SocketError.Success) { Drop(); return; }
            _heardAt = now;
            _reader.Received(count);
            while (_client != null)
            {
                switch (_reader.Next(out KlangLinkHeader header, out ReadOnlySpan<byte> payload))
                {
                    case KlangLinkRead.Nothing: return;
                    case KlangLinkRead.Broken: End(KlangLinkBye.Malformed, "The connection was closed: " + _reader.Problem + "."); return;
                    case KlangLinkRead.Damaged when _epoch == 0: End(KlangLinkBye.Malformed, "The connection was closed: " + _reader.Problem + "."); return;
                    case KlangLinkRead.Damaged: Answer(header.Sequence, KlangAbi.KLANG_STATUS_INVALID_ARGUMENT); break;
                    case KlangLinkRead.Frame when _epoch == 0: Authenticate(header, payload); break;
                    case KlangLinkRead.Frame: Handle(header, payload); break;
                }
            }
        }

        private unsafe void Authenticate(in KlangLinkHeader header, ReadOnlySpan<byte> payload)
        {
            if (header.Type == KlangLinkMessage.Bye) { Drop(); return; }
            if (header.Type != KlangLinkMessage.Auth) { End(KlangLinkBye.NotAuthenticated, "The first message has to be the answer to the greeting."); return; }
            var message = MemoryMarshal.Read<KlangLinkAuthMessage>(payload);
            var nonce = new ReadOnlySpan<byte>(message.Nonce, KlangLinkAuth.NonceBytes);
            if (!KlangLinkAuth.Matches(KlangLinkAuth.ClientMac(_options.Secret, _nonce, nonce), new ReadOnlySpan<byte>(message.Mac, KlangLinkAuth.MacBytes)))
            {
                bool last = ++_failures >= MaxFailures;
                End(KlangLinkBye.WrongSecret, last ? "The secret is wrong. The game does not listen for " + _options.LockSeconds + " s." : "The secret is wrong.");
                if (!last) return;
                _failures = 0;
                _closedUntil = KlangLinkClock.Seconds + _options.LockSeconds;
                _listener?.Close();
                _listener = null;
                return;
            }

            _failures = 0;
            if (message.Abi != KlangAbi.KLANG_ABI_VERSION || message.StructCrc != KlangLinkRules.StructCrc())
            {
                End(KlangLinkBye.Mismatch, "This game was built with another version of Klang than the Editor uses. Build it again.");
                return;
            }

            _answers.Add(KlangLinkMessage.AuthOk, KlangLinkAuth.ServerMac(_options.Secret, nonce, _nonce));
            lock (_inboxLock)
            {
                _inbox.Clear();
                _epoch = ++_epochs;
            }
        }

        private void Handle(in KlangLinkHeader header, ReadOnlySpan<byte> payload)
        {
            switch (header.Type)
            {
                case KlangLinkMessage.Ping: _answers.Add(KlangLinkMessage.Pong, payload); return;
                case KlangLinkMessage.Bye: Drop(); return;
                case KlangLinkMessage.Subscribe: case KlangLinkMessage.SetParams: case KlangLinkMessage.SetDsp: case KlangLinkMessage.SetBusFlags:
                case KlangLinkMessage.ApplySnapshot: case KlangLinkMessage.SetHdr: case KlangLinkMessage.SetPortalOpenness: case KlangLinkMessage.RevertAll: case KlangLinkMessage.Names:
                    bool fits;
                    lock (_inboxLock)
                    {
                        KlangLinkHeader copy = header;
                        fits = _inbox.Buffer.Length - _inbox.Length >= KlangLinkHeader.Size + payload.Length;
                        if (fits) { _inbox.Write(copy); _inbox.Write(payload); }
                    }

                    // The game stands still, or somebody floods it.
                    if (!fits) Answer(header.Sequence, KlangAbi.KLANG_STATUS_COMMAND_RING_FULL);
                    return;
                default: Answer(header.Sequence, KlangAbi.KLANG_STATUS_INVALID_ARGUMENT); return; // known, but not for this side
            }
        }

        private void Answer(uint sequence, int status) => _answers.Add(KlangLinkMessage.Result, new KlangLinkResult { Sequence = sequence, Status = status });

        /// <summary>
        /// Sends what the socket takes and never waits. Answers go between two ticks, never into one.
        /// </summary>
        private void Send()
        {
            while (_client != null)
            {
                if (!_sending && !_answers.IsEmpty)
                {
                    _answers.Number(ref _sequence, _answersNumbered);
                    _answersNumbered = _answers.Length;
                    if (!Push(_answers, ref _answersSent)) return;
                    _answers.Clear();
                    _answersSent = _answersNumbered = 0;
                    continue;
                }

                int epoch = Volatile.Read(ref _tickEpochs[_next]);
                if (epoch == 0) return;
                if (epoch == _epoch)
                {
                    if (!_sending) { _ticks[_next].Number(ref _sequence); _sent = 0; _sending = true; }
                    if (!Push(_ticks[_next], ref _sent)) return;
                }

                // Sent, or meant for a client that has gone.
                _sending = false;
                Volatile.Write(ref _tickEpochs[_next], 0);
                _next = (_next + 1) % Ticks;
            }
        }

        private bool Push(KlangLinkWriter from, ref int sent)
        {
            while (sent < from.Length)
            {
                int count = _client!.Send(from.Buffer, sent, from.Length - sent, SocketFlags.None, out SocketError error);
                if (error == SocketError.WouldBlock || error == SocketError.NoBufferSpaceAvailable) return false;
                if (error != SocketError.Success) { Drop(); return false; }
                sent += count;
            }

            return true;
        }

        private static void WriteBye(KlangLinkWriter into, KlangLinkBye reason, string text)
        {
            into.Begin(KlangLinkMessage.Bye);
            into.Write((uint)reason);
            into.Write(Encoding.UTF8.GetBytes(text));
            into.End();
        }

        private void End(KlangLinkBye reason, string text)
        {
            // Not into the middle of a tick: the other side could not read it.
            if (_client != null && !_sending)
            {
                WriteBye(_answers, reason, text);
                Send();
            }

            Drop();
        }

        private void Drop()
        {
            _epoch = 0;
            _sending = false;
            Socket? client = _client;
            _client = null;
            if (client != null) Close(client);
        }

        private static void Close(Socket socket)
        {
            try { socket.Shutdown(SocketShutdown.Send); }
            catch (Exception error) when (error is SocketException || error is ObjectDisposedException) { }
            socket.Close(1);
        }
    }
}
#endif
