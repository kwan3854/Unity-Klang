#nullable enable
#pragma warning disable UAC0009 // Unity 7 has no DEVELOPMENT_BUILD: there UNITY_ENABLE_CHECKS decides
#if DEVELOPMENT_BUILD || UNITY_ENABLE_CHECKS || UNITY_EDITOR
using System;
using System.Collections.Generic;
using System.Net;
using System.Net.Sockets;
using System.Runtime.InteropServices;
using System.Text;
using System.Threading.Tasks;
using Klang.Native;

namespace Klang.LiveLink
{
    internal delegate void KlangLinkFrameHandler(in KlangLinkHeader header, ReadOnlySpan<byte> payload);

    /// <summary>
    /// The Editor's end. It has no thread: <see cref="Pump"/> is called once per Editor update and never waits. After
    /// <see cref="State.Closed"/>, <see cref="Problem"/> says why in words for the user, and the object is used up.
    /// </summary>
    internal sealed class KlangLinkClient : IDisposable
    {
        internal enum State { Connecting, Greeting, Connected, Closed }

        internal const double ConnectSeconds = 2.0, HandshakeSeconds = 5.0, SilenceSeconds = 6.0, PingSeconds = 2.0, ParamSeconds = 1.0 / 60.0;
        private const float ParamRampMs = 20f;

        private readonly string _secret;
        private readonly bool _isLoopback;
        private readonly Socket _socket;
        private readonly Task _connecting;
        private readonly KlangLinkReader _reader = new KlangLinkReader(131072);
        private readonly KlangLinkWriter _out = new KlangLinkWriter(131072);
        private readonly Dictionary<uint, float> _params = new Dictionary<uint, float>();
        private readonly byte[] _nonce = KlangLinkAuth.NewNonce();
        private readonly byte[] _serverNonce = new byte[KlangLinkAuth.NonceBytes];
        private string _used = "";
        private int _sent;
        private uint _sequence;
        private double _since, _heardAt, _nextPing, _nextParams;

        internal KlangLinkClient(string host, int port, string secret)
        {
            Host = host;
            Port = port;
            _secret = secret;
            _isLoopback = host == "localhost" || (IPAddress.TryParse(host, out IPAddress? address) && IPAddress.IsLoopback(address));
            _socket = new Socket(AddressFamily.InterNetwork, SocketType.Stream, ProtocolType.Tcp) { NoDelay = true, ReceiveBufferSize = 262144 };
            _since = KlangLinkClock.Seconds;
            _connecting = _isLoopback ? _socket.ConnectAsync(IPAddress.Loopback, port) : _socket.ConnectAsync(host, port);
        }

        /// <summary>Every whole and checked frame of telemetry, and every Result.</summary>
        internal event KlangLinkFrameHandler? Received;

        internal string Host { get; }
        internal int Port { get; }
        internal State Current { get; private set; }
        internal bool IsConnected => Current == State.Connected;
        internal string Problem { get; private set; } = "";
        internal KlangLinkBye Reason { get; private set; }
        // What the player says about itself.
        internal string Project { get; private set; } = "";
        internal string Device { get; private set; } = "";
        internal string Platform { get; private set; } = "";
        internal ulong BuildId { get; private set; }
        internal int EngineRate { get; private set; }
        internal float LatencyMs { get; private set; }
        internal long BytesReceived { get; private set; }
        internal int DamagedFrames { get; private set; }

        public void Dispose() => Close(KlangLinkBye.Closed, "Disconnected.");

        internal void Pump()
        {
            if (Current == State.Closed) return;
            double now = KlangLinkClock.Seconds;
            try
            {
                if (Current == State.Connecting && !Connect(now)) return;
                Receive(now);
                if (Current == State.Closed) return;
                if (Current == State.Greeting)
                {
                    if (now - _since > HandshakeSeconds) Close(KlangLinkBye.Timeout, "Something answers at " + Host + ":" + Port + ", but it is not a game with Klang live link.");
                    else Flush();
                    return;
                }

                if (now - _heardAt > SilenceSeconds) { Close(KlangLinkBye.Timeout, "The connection to the game was lost."); return; }
                if (now >= _nextPing) { _nextPing = now + PingSeconds; Send(KlangLinkMessage.Ping, now); }
                if (_params.Count > 0 && now >= _nextParams) SendPendingParams(now);
                Flush();
            }
            catch (Exception error) when (error is SocketException || error is ObjectDisposedException) { Close(KlangLinkBye.Closed, "The connection to the game was lost."); }
        }

        // ---- Messages ----

        /// <summary>Queues a frame and returns its number, which comes back in the Result. 0 if it cannot be sent.</summary>
        internal uint Send<T>(KlangLinkMessage type, in T payload) where T : unmanaged
        {
            T copy = payload;
            return Send(type, MemoryMarshal.AsBytes(MemoryMarshal.CreateReadOnlySpan(ref copy, 1)));
        }

        internal uint Send(KlangLinkMessage type, ReadOnlySpan<byte> payload)
        {
            if (Current != State.Connected && !(Current == State.Greeting && type == KlangLinkMessage.Auth)) return 0u;
            // What was set before this message must also arrive before it.
            if (_params.Count > 0 && type != KlangLinkMessage.SetParams && type != KlangLinkMessage.Ping) SendPendingParams(KlangLinkClock.Seconds);
            int from = _out.Length;
            if (!_out.Add(type, payload)) return 0u;
            _out.Number(ref _sequence, from);
            return _sequence;
        }

        /// <summary>Sets one value, KLANG_PARAM(...). While somebody drags a fader only the newest one goes out, at most 60 times per second.</summary>
        internal void Set(uint param, float value) => _params[param] = value;

        /// <summary>Forgets values that have not been sent yet.</summary>
        internal void ClearPendingParams() => _params.Clear();

        private void SendPendingParams(double now)
        {
            _nextParams = now + ParamSeconds;
            var payload = new byte[8 + 8 * _params.Count];
            var head = new KlangLinkSetParams { RampMs = ParamRampMs, Count = (uint)_params.Count };
            MemoryMarshal.Write(payload, ref head);
            Span<NativeParamValue> values = MemoryMarshal.Cast<byte, NativeParamValue>(payload.AsSpan(8));
            int count = 0;
            foreach (KeyValuePair<uint, float> item in _params) values[count++] = new NativeParamValue { param = item.Key, value = item.Value };
            _params.Clear();
            Send(KlangLinkMessage.SetParams, payload);
        }

        internal uint SetDsp(uint bus, uint slot, in NativeDspParams values)
        {
            // The effect comes whole, so single values of it that still wait are old.
            for (uint field = 0; field <= KlangAbi.KLANG_DSP_P_WET; field++) _params.Remove(KlangAbi.Param(KlangAbi.KLANG_TARGET_DSP, bus, slot, field));
            return Send(KlangLinkMessage.SetDsp, new KlangLinkSetDsp { Bus = bus, Slot = slot, Values = values });
        }

        internal uint NameParameters(IReadOnlyList<KlangRtpcId> parameters)
        {
            var names = new KlangLinkName[parameters.Count];
            for (int i = 0; i < names.Length; i++) names[i] = new KlangLinkName { Id = parameters[i].Value, Kind = KlangLinkNameKind.Parameter, Index = (ushort)i };
            return names.Length == 0 ? 0u : Send(KlangLinkMessage.Names, MemoryMarshal.AsBytes(names.AsSpan()));
        }

        // ---- Connection ----

        private bool Connect(double now)
        {
            if (_connecting.IsCompletedSuccessfully)
            {
                _socket.Blocking = false;
                Current = State.Greeting;
                _since = _heardAt = now;
                return true;
            }

            if (_connecting.IsCompleted || now - _since > ConnectSeconds)
                Close(KlangLinkBye.Timeout, "Nothing answers at " + Host + ":" + Port + ". Is a development build with live link running there" + (_isLoopback ? "? A phone needs its port forwarded." : ", in the same network?"));
            return false;
        }

        private void Receive(double now)
        {
            // Not more than a tick or two per call, so that a fast network cannot hold up the Editor.
            for (int i = 0; i < 4 && Current != State.Closed; i++)
            {
                int count = _socket.Receive(_reader.Buffer, _reader.FreeStart, _reader.FreeLength, SocketFlags.None, out SocketError error);
                if (error == SocketError.WouldBlock) return;
                if (count <= 0 || error != SocketError.Success)
                {
                    Close(KlangLinkBye.Closed, Current == State.Greeting ? "The game closed the connection. After three wrong secrets it does not listen for 30 s." : "The connection to the game was lost.");
                    return;
                }

                _heardAt = now;
                BytesReceived += count;
                _reader.Received(count);
                while (Current != State.Closed)
                {
                    KlangLinkRead read = _reader.Next(out KlangLinkHeader header, out ReadOnlySpan<byte> payload);
                    if (read == KlangLinkRead.Nothing) break;
                    if (read == KlangLinkRead.Broken) { Close(KlangLinkBye.Malformed, "What answers there cannot be read: " + _reader.Problem + "."); return; }
                    if (read == KlangLinkRead.Damaged) { DamagedFrames++; continue; }
                    Handle(header, payload, now);
                }
            }
        }

        private void Handle(in KlangLinkHeader header, ReadOnlySpan<byte> payload, double now)
        {
            if (header.Type == KlangLinkMessage.Bye)
            {
                var reason = (KlangLinkBye)MemoryMarshal.Read<uint>(payload);
                Close(reason, KlangLinkText.Clean(payload.Slice(4), 300));
            }
            else if (Current == State.Greeting)
            {
                if (header.Type == KlangLinkMessage.Hello && _used.Length == 0 && _sequence == 0u) Answer(payload);
                else if (header.Type == KlangLinkMessage.AuthOk && _sequence > 0u) Verify(payload, now);
                else Close(KlangLinkBye.Malformed, "What answers there does not follow the protocol.");
            }
            else if (header.Type == KlangLinkMessage.Pong) LatencyMs = (float)((now - MemoryMarshal.Read<double>(payload)) * 1000.0);
            else Received?.Invoke(header, payload);
        }

        private unsafe void Answer(ReadOnlySpan<byte> payload)
        {
            var hello = MemoryMarshal.Read<KlangLinkHello>(payload);
            ReadOnlySpan<byte> rest = payload.Slice(sizeof(KlangLinkHello));
            if (hello.StructCount > 256u || hello.TextBytes > 4096u || rest.Length != hello.StructCount * 4u + hello.TextBytes)
            {
                Close(KlangLinkBye.Malformed, "The greeting of the game cannot be read.");
                return;
            }

            ReadOnlySpan<int> sizes = MemoryMarshal.Cast<byte, int>(rest.Slice(0, (int)hello.StructCount * 4));
            string[] lines = Encoding.UTF8.GetString(rest.Slice(sizes.Length * 4).ToArray()).Split('\n');
            Project = lines.Length > 0 ? KlangLinkText.Clean(lines[0], 100) : "";
            Device = lines.Length > 1 ? KlangLinkText.Clean(lines[1], 100) : "";
            Platform = lines.Length > 2 ? KlangLinkText.Clean(lines[2], 100) : "";
            BuildId = hello.BuildId;
            EngineRate = (int)Math.Min(hello.EngineRate, 1000000u);
            if (hello.Abi != KlangAbi.KLANG_ABI_VERSION || !sizes.SequenceEqual(KlangNativeBackend.StructSizes))
            {
                Close(KlangLinkBye.Mismatch, "This game was built with another version of Klang than this project uses. Build it again.");
                return;
            }

            bool needs = (hello.Flags & KlangLinkHello.NeedsSecret) != 0;
            // Without this, anybody in the network could pose as the game.
            if (!needs && !_isLoopback) { Close(KlangLinkBye.WrongSecret, "This device does not ask for a secret, so it cannot prove that it is your game."); return; }
            if (needs && _secret.Length == 0) { Close(KlangLinkBye.WrongSecret, "This game asks for the shared secret. Enter the one it was built with."); return; }
            _used = needs ? _secret : "";
            var message = new KlangLinkAuthMessage { Abi = KlangAbi.KLANG_ABI_VERSION, StructCrc = KlangLinkRules.StructCrc() };
            new ReadOnlySpan<byte>(hello.Nonce, KlangLinkAuth.NonceBytes).CopyTo(_serverNonce);
            _nonce.AsSpan().CopyTo(new Span<byte>(message.Nonce, KlangLinkAuth.NonceBytes));
            KlangLinkAuth.ClientMac(_used, _serverNonce, _nonce).AsSpan().CopyTo(new Span<byte>(message.Mac, KlangLinkAuth.MacBytes));
            Send(KlangLinkMessage.Auth, message);
        }

        private void Verify(ReadOnlySpan<byte> payload, double now)
        {
            if (!KlangLinkAuth.Matches(KlangLinkAuth.ServerMac(_used, _nonce, _serverNonce), payload))
            {
                Close(KlangLinkBye.WrongSecret, "The other side does not know the secret. It is not the game it says it is.");
                return;
            }

            Current = State.Connected;
            _nextPing = now;
        }

        private void Flush()
        {
            while (_sent < _out.Length)
            {
                int count = _socket.Send(_out.Buffer, _sent, _out.Length - _sent, SocketFlags.None, out SocketError error);
                if (error == SocketError.WouldBlock || error == SocketError.NoBufferSpaceAvailable) return;
                if (error != SocketError.Success) { Close(KlangLinkBye.Closed, "The connection to the game was lost."); return; }
                _sent += count;
            }

            _out.Clear();
            _sent = 0;
        }

        private void Close(KlangLinkBye reason, string problem)
        {
            if (Current == State.Closed) return;
            bool polite = Current == State.Connected && reason == KlangLinkBye.Closed && _sent == 0;
            if (polite)
            {
                Send(KlangLinkMessage.Bye, (uint)KlangLinkBye.Closed);
                _socket.Send(_out.Buffer, 0, _out.Length, SocketFlags.None, out _);
            }

            Reason = reason;
            Problem = problem;
            Current = State.Closed;
            // An unfinished attempt ends with an error that nobody has to see.
            _connecting.ContinueWith(task => _ = task.Exception, TaskContinuationOptions.OnlyOnFaulted);
            _socket.Close();
        }
    }

    /// <summary>For texts that come from the network and end up in a window.</summary>
    internal static class KlangLinkText
    {
        internal static string Clean(ReadOnlySpan<byte> utf8, int most) => Clean(Encoding.UTF8.GetString(utf8.ToArray()), most);

        /// <summary>One line, no control characters, no rich text, not longer than <paramref name="most"/>.</summary>
        internal static string Clean(string text, int most)
        {
            var clean = new StringBuilder(Math.Min(text.Length, most));
            foreach (char c in text)
            {
                if (clean.Length >= most) break;
                clean.Append(char.IsControl(c) || c == '<' || c == '>' || c == '\u2028' || c == '\u2029' || (c >= '\u202A' && c <= '\u202E') || (c >= '\u2066' && c <= '\u2069') ? ' ' : c);
            }

            return clean.ToString().Trim();
        }
    }
}
#endif
