//! One logical Ogg stream. Keep page boundaries, never decode an entire file to seek.
//! All allocations and codec calls belong to the worker or editor.
use crate::{Error, Format};
#[cfg(feature = "codec-vorbis")]
use lewton::{audio::PreviousWindowRight, header::*};
use ogg::{
    Packet,
    reading::{BasePacketReader, PageParser},
};
use std::io::{Read, Seek, SeekFrom};
#[cfg(feature = "codec-opus")]
use unsafe_libopus as unsafe_opus;

type Result<T> = std::result::Result<T, Error>;
/// Frames decoded ahead of a seek target: 80 ms at 48 kHz, as Opus asks for.
const PREROLL: u64 = 3840;

struct Pages<R> {
    input: R,
    packets: BasePacketReader,
    serial: Option<[u8; 4]>,
    offset: u64,
    // End granule and next page byte offset. Only complete packets are seek points.
    index: Vec<(u64, u64)>,
    indexed: u64,
}
impl<R: Read + Seek> Pages<R> {
    fn page(&mut self, skip: bool) -> Result<()> {
        let mut h = [0; 27];
        self.input.read_exact(&mut h)?;
        if &h[..4] != b"OggS" || h[26] == 0 || h[5] & !7 != 0 {
            return Err(Error::Invalid);
        }
        let serial = [h[14], h[15], h[16], h[17]];
        if *self.serial.get_or_insert(serial) != serial {
            return Err(Error::Unsupported);
        }
        let (mut parser, n) = PageParser::new(h).map_err(|_| Error::Invalid)?;
        let mut segments = vec![0; n];
        self.input.read_exact(&mut segments)?;
        let complete = segments[n - 1] < 255;
        let size = parser.parse_segments(segments);
        let next = self
            .offset
            .checked_add((27 + n + size) as u64)
            .ok_or(Error::Invalid)?;
        let granule = u64::from_le_bytes(h[6..14].try_into().map_err(|_| Error::Invalid)?);
        if skip {
            self.input.seek(SeekFrom::Start(next))?;
        } else {
            let mut data = vec![0; size];
            self.input.read_exact(&mut data)?;
            let page = parser.parse_packet_data(data).map_err(|_| Error::Invalid)?;
            self.packets.push_page(page).map_err(|_| Error::Invalid)?;
        }
        if self.offset == self.indexed {
            if complete && h[5] & 4 == 0 && granule != u64::MAX {
                if self.index.last().is_some_and(|&(g, _)| granule < g)
                    || self.index.len() >= 1_000_000
                {
                    return Err(Error::Invalid);
                }
                self.index.push((granule, next));
            }
            self.indexed = if h[5] & 4 == 0 { next } else { u64::MAX };
        }
        self.offset = next;
        Ok(())
    }
    fn packet(&mut self) -> Result<Packet> {
        // Bound continued packets before the demuxer can grow without limit.
        for _ in 0..=4 {
            if let Some(p) = self.packets.read_packet() {
                return Ok(p);
            }
            self.page(false)?;
        }
        Err(Error::Invalid)
    }
    fn jump(&mut self, pos: u64) -> Result<()> {
        self.input.seek(SeekFrom::Start(pos))?;
        self.offset = pos;
        self.packets.update_after_seek();
        Ok(())
    }
    /// Whether the index reaches past `granule`, or to the end of the stream.
    fn covers(&self, granule: u64) -> bool {
        self.indexed == u64::MAX || self.index.last().is_some_and(|&(g, _)| g >= granule)
    }
}

#[cfg(feature = "codec-opus")]
struct Opus(*mut unsafe_opus::OpusDecoder);
#[cfg(feature = "codec-opus")]
// SAFETY: the decoder owns its entire state, is not thread-affine and is accessed exclusively.
unsafe impl Send for Opus {}
#[cfg(feature = "codec-opus")]
impl Opus {
    fn new(ch: usize) -> Result<Self> {
        let mut status = 0;
        // SAFETY: mono/stereo checked at open, writable error code, owned until Drop.
        let p = unsafe { unsafe_opus::opus_decoder_create(48_000, ch as i32, &mut status) };
        if p.is_null() {
            return Err(Error::Invalid);
        }
        Ok(Self(p))
    }
}
#[cfg(feature = "codec-opus")]
impl Drop for Opus {
    fn drop(&mut self) {
        // SAFETY: exactly one owner of the successful decoder_create result.
        unsafe { unsafe_opus::opus_decoder_destroy(self.0) }
    }
}
enum Codec {
    #[cfg(feature = "codec-vorbis")]
    Vorbis(Box<(IdentHeader, SetupHeader, PreviousWindowRight)>),
    #[cfg(feature = "codec-opus")]
    Opus(Opus),
}

/// Positions are decoded frames, excluding Opus pre-skip and encoder padding.
pub struct Decoder<R> {
    pages: Pages<R>,
    codec: Codec,
    channels: usize,
    rate: u32,
    format: Format,
    skip: u64,
    gain: f32,
    start: u64,
    packet: Vec<f32>,
    next: usize,
    position: u64,
    eos: bool,
}
impl<R> std::fmt::Debug for Decoder<R> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Decoder")
            .field("format", &self.format)
            .field("position", &self.position)
            .finish_non_exhaustive()
    }
}
impl<R: Read + Seek> Decoder<R> {
    pub fn format(&self) -> Format {
        self.format
    }
    pub fn channels(&self) -> usize {
        self.channels
    }
    pub fn rate(&self) -> u32 {
        self.rate
    }
    pub fn open(input: R) -> Result<Self> {
        let mut pages = Pages {
            input,
            packets: BasePacketReader::new(),
            serial: None,
            offset: 0,
            index: Vec::new(),
            indexed: 0,
        };
        let first = pages.packet()?;
        if !first.first_in_stream() {
            return Err(Error::Invalid);
        }
        let h = first.data;
        let (codec, channels, rate, format, skip, gain) = if h.starts_with(b"OpusHead") {
            #[cfg(not(feature = "codec-opus"))]
            return Err(Error::Unsupported);
            #[cfg(feature = "codec-opus")]
            {
                if h.len() != 19 || h[8] > 15 || !(1..=2).contains(&h[9]) || h[18] != 0 {
                    return Err(Error::Unsupported);
                }
                let ch = h[9] as usize;
                let skip = u16::from_le_bytes([h[10], h[11]]) as u64;
                let gain = 10f32.powf(i16::from_le_bytes([h[16], h[17]]) as f32 / 5120.);
                let tags = pages.packet()?;
                if !tags.data.starts_with(b"OpusTags") || !tags.last_in_page() {
                    return Err(Error::Invalid);
                }
                (
                    Codec::Opus(Opus::new(ch)?),
                    ch,
                    48000,
                    Format::Opus,
                    skip,
                    gain,
                )
            }
        } else {
            #[cfg(not(feature = "codec-vorbis"))]
            return Err(Error::Unsupported);
            #[cfg(feature = "codec-vorbis")]
            {
                let info = read_header_ident(&h).map_err(|_| Error::Invalid)?;
                let ch = info.audio_channels;
                let rate = info.audio_sample_rate;
                if !(1..=2).contains(&ch) || !(8000..=192000).contains(&rate) {
                    return Err(Error::Unsupported);
                }
                if !pages.packet()?.data.starts_with(b"\x03vorbis") {
                    return Err(Error::Invalid);
                }
                let setup = pages.packet()?;
                if !setup.last_in_page() || setup.data.len() > 65536 {
                    return Err(Error::Invalid);
                }
                crate::books::check(&setup.data).ok_or(Error::Invalid)?;
                let setup =
                    read_header_setup(&setup.data, ch, (info.blocksize_0, info.blocksize_1))
                        .map_err(|_| Error::Invalid)?;
                (
                    Codec::Vorbis(Box::new((info, setup, PreviousWindowRight::new()))),
                    ch as usize,
                    rate,
                    Format::Vorbis,
                    0,
                    1.,
                )
            }
        };
        let start = pages.offset;
        pages.index.clear();
        let mut decoder = Self {
            pages,
            codec,
            channels,
            rate,
            format,
            skip,
            gain,
            start,
            packet: Vec::new(),
            next: 0,
            position: 0,
            eos: false,
        };
        decoder.discard(skip)?;
        Ok(decoder)
    }
    /// On the first packet after a Vorbis page seek, `anchor` is the last
    /// packet of the page that established overlap and the granule position.
    fn decode(&mut self, _anchor: Option<&Packet>) -> Result<Packet> {
        let p = self.pages.packet()?;
        if p.data.is_empty() {
            return Err(Error::Invalid);
        }
        match &mut self.codec {
            #[cfg(feature = "codec-vorbis")]
            Codec::Vorbis(settings) => {
                let (info, setup, window) = settings.as_mut();
                let decoded: lewton::samples::InterleavedSamples<f32> =
                    lewton::audio::read_audio_packet_generic(info, setup, &p.data, window)
                        .map_err(|_| Error::Invalid)?;
                self.packet = decoded.samples;
                if let Some(last) = _anchor {
                    // Granules count to the block centre. Lewton emits to the start
                    // of the right overlap, further along only for long -> short.
                    // A long block emits at least (long + short) / 4 frames. Ask
                    // for the nominal count of the already validated last packet
                    // since a one-packet priming page actually emitted zero.
                    let short = 1usize << info.blocksize_0;
                    let long = 1usize << info.blocksize_1;
                    if self.packet.len() / self.channels == short / 2
                        && lewton::audio::get_decoded_sample_count(info, setup, &last.data)
                            .map_err(|_| Error::Invalid)?
                            > short / 2
                    {
                        self.position = self
                            .position
                            .checked_add(((long - short) / 4) as u64)
                            .ok_or(Error::Invalid)?;
                    }
                }
            }
            #[cfg(feature = "codec-opus")]
            Codec::Opus(opus) => {
                self.packet.resize(5760 * self.channels, 0.);
                // SAFETY: valid unique decoder, bounded nonempty packet, full 120 ms output.
                let n = unsafe {
                    unsafe_opus::opus_decode_float(
                        opus.0,
                        p.data.as_ptr(),
                        p.data.len() as i32,
                        self.packet.as_mut_ptr(),
                        5760,
                        0,
                    )
                };
                if n <= 0 {
                    return Err(Error::Invalid);
                }
                self.packet.truncate(n as usize * self.channels);
            }
        }
        if p.last_in_stream() {
            let left = p
                .absgp_page()
                .checked_sub(self.position)
                .ok_or(Error::Invalid)?;
            if left > (self.packet.len() / self.channels) as u64 {
                return Err(Error::Truncated);
            }
            self.packet.truncate(left as usize * self.channels);
            self.eos = true;
        }
        for x in &mut self.packet {
            *x *= self.gain;
            if !x.is_finite() || x.abs() > 1000. {
                return Err(Error::Invalid);
            }
            if x.is_subnormal() {
                *x = 0.;
            }
        }
        self.next = 0;
        Ok(p)
    }
    fn available(&mut self) -> Result<usize> {
        while self.next == self.packet.len() && !self.eos {
            if let Err(e) = self.decode(None) {
                self.next = 0;
                self.packet.clear();
                self.eos = true;
                return Err(e);
            }
        }
        Ok((self.packet.len() - self.next) / self.channels)
    }
    fn discard(&mut self, mut frames: u64) -> Result<()> {
        while frames > 0 {
            let n = frames.min(self.available()? as u64);
            if n == 0 {
                return Err(Error::Truncated);
            }
            self.next += n as usize * self.channels;
            frames -= n;
            self.position += n;
        }
        Ok(())
    }
    pub fn position(&self) -> u64 {
        self.position.saturating_sub(self.skip)
    }
    /// Returns complete frames, possibly short only at EOS.
    pub fn read(&mut self, out: &mut [f32]) -> Result<usize> {
        if !out.len().is_multiple_of(self.channels) {
            return Err(Error::Invalid);
        }
        let mut done = 0;
        while done < out.len() {
            let n = (out.len() - done).min(self.available()? * self.channels);
            if n == 0 {
                break;
            }
            out[done..done + n].copy_from_slice(&self.packet[self.next..self.next + n]);
            done += n;
            self.next += n;
            self.position += (n / self.channels) as u64;
        }
        Ok(done / self.channels)
    }
    /// Whether the decoder reaches `target` by reading on.
    fn is_near(&self, target: u64) -> bool {
        target >= self.position && target - self.position < 8192
    }
    /// The index grows on sequential reads. For a first forward jump scan just
    /// the missing page headers and lacing tables, at most `pages` of them per call.
    /// Returns whether `seek` can go to `frame` without a scan. Until then, and
    /// until that `seek`, there is nothing to read.
    pub fn locate(&mut self, frame: u64, pages: usize) -> Result<bool> {
        let target = frame.checked_add(self.skip).ok_or(Error::Invalid)?;
        if self.is_near(target) {
            return Ok(true);
        }
        let before = target.saturating_sub(PREROLL);
        if !self.pages.covers(before) {
            // The input leaves the packet in progress. Only a seek may resume from here.
            self.packet.clear();
            self.next = 0;
            self.eos = true;
            self.position = u64::MAX;
            self.pages.jump(self.pages.indexed)?;
            for _ in 0..pages {
                self.pages.page(true)?;
                if self.pages.covers(before) {
                    break;
                }
            }
        }
        Ok(self.pages.covers(before))
    }
    /// Bisects the index by granule, once `locate` has filled it up to the target.
    pub fn seek(&mut self, frame: u64) -> Result<()> {
        let target = frame.checked_add(self.skip).ok_or(Error::Invalid)?;
        if self.is_near(target) {
            return self.discard(target - self.position);
        }
        self.locate(frame, usize::MAX)?;
        let before = target.saturating_sub(PREROLL);
        let i = self.pages.index.partition_point(|&(g, _)| g <= before);
        let (granule, offset) = if i >= 2 {
            self.pages.index[i - 2]
        } else {
            (0, self.start)
        };
        self.pages.jump(offset)?;
        self.packet.clear();
        self.next = 0;
        self.eos = false;
        self.position = granule;
        match &mut self.codec {
            #[cfg(feature = "codec-opus")]
            Codec::Opus(state) => *state = Opus::new(self.channels)?,
            #[cfg(feature = "codec-vorbis")]
            Codec::Vorbis(settings) => {
                settings.2 = PreviousWindowRight::new();
                if offset != self.start {
                    // Establish overlap with a complete preceding page. Its last granule
                    // anchors the output even when the first window had no predecessor.
                    let boundary = self.pages.index[i - 1];
                    let last = loop {
                        let packet = self.decode(None)?;
                        self.packet.clear();
                        if packet.last_in_page() && self.pages.offset >= boundary.1 {
                            break packet;
                        }
                    };
                    self.position = boundary.0;
                    self.decode(Some(&last))?;
                }
            }
        }
        self.discard(target.checked_sub(self.position).ok_or(Error::Invalid)?)
    }
}
