#nullable enable
using System;
using Unity.Collections;
using Unity.Collections.LowLevel.Unsafe;
using Unity.IO.LowLevel.Unsafe;

namespace Klang
{
    /// <summary>Batch resident rows through Unity's asynchronous I/O. Only the rows being uploaded
    /// need a staging buffer. Stream payloads never pass through it.</summary>
    internal sealed unsafe class KlangMediaReader
    {
        private const int Commands = 64;
        private readonly KlangMediaSource _source;
        private NativeArray<byte> _buffer;
        private ReadHandle _read;
        private int _first, _limit;
        private readonly int[] _offsets = new int[Commands];

        internal KlangMediaReader(KlangMediaSource source, int largest)
        {
            _source = source;
            long total = 0;
            foreach (var row in source.Rows) if (row.Storage <= 2) total += (long)row.Bytes;
            int capacity = Math.Max(largest, (int)Math.Min(total, 256 * 1024));
            _buffer = new NativeArray<byte>(capacity, Allocator.Persistent, NativeArrayOptions.UninitializedMemory);
            Request(0);
        }

        private void Request(int first)
        {
            if (_read.IsValid()) _read.Dispose();
            ReadCommand* commands = stackalloc ReadCommand[Commands];
            byte* buffer = (byte*)_buffer.GetUnsafePtr();
            int used = 0, row = first;
            uint count = 0;
            for (; row < _source.Rows.Length; row++)
            {
                ref readonly var entry = ref _source.Rows[row];
                if (entry.Storage > 2) continue;
                int bytes = (int)entry.Bytes;
                if (count == Commands || bytes > _buffer.Length - used) break;
                if (count == 0) _first = row;
                if (row - _first >= Commands) break;
                _offsets[row - _first] = used;
                commands[count++] = new ReadCommand { Offset = (long)entry.Offset, Size = bytes, Buffer = buffer + used };
                used += bytes;
            }
            _limit = row;
            // Read copies the commands before returning. The data buffer lives through completion.
            _read = AsyncReadManager.Read(_source.FilePath!, commands, count);
        }

        internal bool Pending => _read.IsValid() && _read.Status == ReadStatus.InProgress;

        internal int Get(int row, out byte* data)
        {
            data = null;
            if (Pending) return 0;
            if (!_read.IsValid() || _read.Status != ReadStatus.Complete) return -1;
            if (row >= _limit) { Request(row); return 0; }
            data = (byte*)_buffer.GetUnsafeReadOnlyPtr() + _offsets[row - _first];
            return 1;
        }

        internal void Cancel() { if (Pending) _read.Cancel(); }

        internal void Close()
        {
            if (_read.IsValid())
            {
                // Only engine teardown can reach this with I/O pending. A normal
                // cancellation drains asynchronously in KlangMediaUpload.Drain.
                if (Pending) { _read.Cancel(); _read.JobHandle.Complete(); }
                _read.Dispose();
            }
            if (_buffer.IsCreated) _buffer.Dispose();
        }
    }
}
