//! Offline, deterministic conversion of mono/stereo PCM. The only C dependency
//! is the editor's Vorbis encoder.
use crate::Failure;
use klang_codec::{Decoder, Format, adpcm};
use ogg::writing::{PacketWriteEndInfo::*, PacketWriter};
use std::{
    io::Cursor,
    num::{NonZeroU8, NonZeroU32},
};
use unsafe_libopus as unsafe_opus;
use vorbis_rs::{VorbisBitrateManagementStrategy, VorbisEncoderBuilder};

pub const USAGE: &str = "encode IN.wav OUT [adpcm|vorbis|opus] [kbps] [serial]";
fn fail(e: impl std::fmt::Debug) -> Failure {
    Failure::Failed(format!("{e:?}"))
}

#[derive(Debug)]
pub struct Audio {
    pub pcm: Vec<f32>,
    pub channels: usize,
    pub rate: u32,
}
impl Audio {
    pub fn wav(bytes: &[u8]) -> Result<Self, Failure> {
        let bad = || fail("expected PCM16 or float32 RIFF WAV");
        if !bytes.starts_with(b"RIFF") || bytes.get(8..12) != Some(b"WAVE") {
            return Err(bad());
        }
        let mut chunks = &bytes[12..];
        let mut fmt = None;
        let mut data = None;
        while chunks.len() >= 8 {
            let n = u32::from_le_bytes(chunks[4..8].try_into().map_err(fail)?) as usize;
            let chunk = chunks[8..].get(..n).ok_or_else(bad)?;
            match &chunks[..4] {
                b"fmt " if n >= 16 => fmt = Some(chunk),
                b"data" => data = Some(chunk),
                _ => (),
            }
            chunks = chunks[8..].get(n + (n & 1)..).unwrap_or_default();
        }
        let f = fmt.ok_or_else(bad)?;
        let bytes = data.ok_or_else(bad)?;
        let channels = u16::from_le_bytes([f[2], f[3]]) as usize;
        let rate = u32::from_le_bytes(f[4..8].try_into().map_err(fail)?);
        let pcm: Vec<_> = match (
            u16::from_le_bytes([f[0], f[1]]),
            u16::from_le_bytes([f[14], f[15]]),
        ) {
            (1, 16) if bytes.len().is_multiple_of(2) => bytes
                .as_chunks::<2>()
                .0
                .iter()
                .map(|b| f32::from(i16::from_le_bytes([b[0], b[1]])) / 32768.)
                .collect(),
            (3, 32) if bytes.len().is_multiple_of(4) => bytes
                .as_chunks::<4>()
                .0
                .iter()
                .map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]]))
                .collect(),
            _ => return Err(bad()),
        };
        let audio = Self {
            pcm,
            channels,
            rate,
        };
        audio.validate()?;
        Ok(audio)
    }
    fn validate(&self) -> Result<(), Failure> {
        if !(1..=2).contains(&self.channels)
            || !(8000..=192000).contains(&self.rate)
            || self.pcm.is_empty()
            || !self.pcm.len().is_multiple_of(self.channels)
            || self.pcm.iter().any(|s| !s.is_finite() || s.abs() > 1000.)
        {
            return Err(fail("invalid samples, rate or channels"));
        }
        Ok(())
    }
    /// Return the score from the actual integer decoder, including clipping and quantization.
    pub fn adpcm(&self) -> Result<(Vec<u8>, f64), Failure> {
        self.validate()?;
        let samples: Vec<i16> = self
            .pcm
            .iter()
            .map(|&s| (s * 32768.).round() as i16)
            .collect();
        let bytes = adpcm::encode(&samples, self.channels).map_err(fail)?;
        let (mut energy, mut noise) = (0., 0.);
        for (index, block) in bytes.as_chunks::<{ adpcm::BYTES }>().0.iter().enumerate() {
            let mut decoded = [0; adpcm::FRAMES];
            if !adpcm::decode(block, &mut decoded) {
                return Err(fail("invalid ADPCM output"));
            }
            let start =
                index / self.channels * adpcm::FRAMES * self.channels + index % self.channels;
            for (sample, x) in self.pcm[start..].iter().step_by(self.channels).zip(decoded) {
                let actual = f64::from(*sample);
                energy += actual * actual;
                noise += (actual - f64::from(x) / 32768.).powi(2);
            }
        }
        Ok((
            bytes,
            if noise == 0. {
                200.
            } else {
                10. * (energy / noise).log10()
            },
        ))
    }
    pub fn encode(&self, format: Format, kbps: u32, serial: u32) -> Result<Vec<u8>, Failure> {
        self.validate()?;
        if !(32..=320).contains(&kbps) {
            return Err(fail("kbps outside 32..320"));
        }
        let bytes = match format {
            Format::Vorbis => self.vorbis(kbps * 1000, serial)?,
            Format::Opus => self.opus(kbps * 1000, serial)?,
        };
        let mut d = Decoder::open(Cursor::new(&bytes)).map_err(fail)?;
        let mut buf = [0.; 8192];
        while d.read(&mut buf).map_err(fail)? > 0 {}
        if d.position() != (self.pcm.len() / self.channels) as u64
            || d.channels() != self.channels
            || d.rate() != self.rate
            || d.format() != format
        {
            return Err(fail("codec round-trip changed duration or format"));
        }
        Ok(bytes)
    }
    fn vorbis(&self, bitrate: u32, serial: u32) -> Result<Vec<u8>, Failure> {
        let mut enc = VorbisEncoderBuilder::new_with_serial(
            NonZeroU32::new(self.rate).ok_or_else(|| fail("rate"))?,
            NonZeroU8::new(self.channels as u8).ok_or_else(|| fail("channels"))?,
            Vec::new(),
            serial as i32,
        )
        .bitrate_management_strategy(VorbisBitrateManagementStrategy::Vbr {
            target_bitrate: NonZeroU32::new(bitrate).ok_or_else(|| fail("bitrate"))?,
        })
        .build()
        .map_err(fail)?;
        for part in self.pcm.chunks(4096 * self.channels) {
            let planar: Vec<Vec<f32>> = (0..self.channels)
                .map(|ch| part[ch..].iter().step_by(self.channels).copied().collect())
                .collect();
            enc.encode_audio_block(&planar).map_err(fail)?;
        }
        enc.finish().map_err(fail)
    }
    fn opus(&self, bitrate: u32, serial: u32) -> Result<Vec<u8>, Failure> {
        if self.rate != 48000 {
            return Err(fail("Opus requires 48000 Hz"));
        }
        struct Encoder(*mut unsafe_opus::OpusEncoder);
        impl Drop for Encoder {
            fn drop(&mut self) {
                // SAFETY: sole owner of encoder_create result.
                unsafe { unsafe_opus::opus_encoder_destroy(self.0) }
            }
        }
        let mut status = 0;
        // SAFETY: rate and channels validated and error code is writable.
        let ptr = unsafe {
            unsafe_opus::opus_encoder_create(
                48000,
                self.channels as i32,
                unsafe_opus::OPUS_APPLICATION_AUDIO,
                &mut status,
            )
        };
        if ptr.is_null() {
            return Err(fail(status));
        }
        let enc = Encoder(ptr);
        let mut skip = 0i32;
        // SAFETY: valid encoder and request-specific i32 arguments.
        unsafe {
            if unsafe_opus::opus_encoder_ctl!(
                enc.0,
                unsafe_opus::OPUS_SET_BITRATE_REQUEST,
                bitrate as i32
            ) != 0
                || unsafe_opus::opus_encoder_ctl!(
                    enc.0,
                    unsafe_opus::OPUS_GET_LOOKAHEAD_REQUEST,
                    &mut skip
                ) != 0
            {
                return Err(fail("encoder settings"));
            }
        }
        let mut head = b"OpusHead".to_vec();
        head.extend([1, self.channels as u8]);
        head.extend((skip as u16).to_le_bytes());
        head.extend(self.rate.to_le_bytes());
        head.extend([0; 3]);
        let mut ogg = PacketWriter::new(Vec::new());
        ogg.write_packet(head.into(), serial, EndPage, 0)
            .map_err(fail)?;
        ogg.write_packet(
            b"OpusTags\x05\0\0\0Klang\0\0\0\0".to_vec().into(),
            serial,
            EndPage,
            0,
        )
        .map_err(fail)?;
        let end = self.pcm.len() / self.channels + skip as usize;
        for frame in (0..end).step_by(960) {
            let mut x = [0.; 1920];
            let part = self.pcm.get(frame * self.channels..).unwrap_or_default();
            let n = part.len().min(960 * self.channels);
            x[..n].copy_from_slice(&part[..n]);
            let mut packet = [0u8; 4000];
            // SAFETY: 960 complete frames and space for the indicated packet capacity.
            let len = unsafe {
                unsafe_opus::opus_encode_float(
                    enc.0,
                    x.as_ptr(),
                    960,
                    packet.as_mut_ptr(),
                    packet.len() as i32,
                )
            };
            if len <= 0 {
                return Err(fail(len));
            }
            let mode = if frame + 960 >= end {
                EndStream
            } else if (frame + 960) % 12000 == 0 {
                EndPage
            } else {
                NormalPacket
            };
            ogg.write_packet(
                packet[..len as usize].into(),
                serial,
                mode,
                (frame + 960).min(end) as u64,
            )
            .map_err(fail)?;
        }
        Ok(ogg.into_inner())
    }
}
pub fn run(args: &[String]) -> Result<(), Failure> {
    let usage = || Failure::Usage(USAGE.into());
    if !(2..=5).contains(&args.len()) {
        return Err(usage());
    }
    let audio = Audio::wav(&std::fs::read(&args[0]).map_err(fail)?)?;
    let kbps = args
        .get(3)
        .map_or(Ok(128), |s| s.parse())
        .map_err(|_| usage())?;
    let serial = args
        .get(4)
        .map_or(Ok(1), |s| s.parse())
        .map_err(|_| usage())?;
    let bytes = match args.get(2).map_or("adpcm", String::as_str) {
        "adpcm" => {
            let (bytes, snr) = audio.adpcm()?;
            println!("{snr:.6}");
            bytes
        }
        "vorbis" => audio.encode(Format::Vorbis, kbps, serial)?,
        "opus" => audio.encode(Format::Opus, kbps, serial)?,
        _ => return Err(usage()),
    };
    std::fs::write(&args[1], bytes).map_err(fail)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn failed_opus_seek_cannot_leave_a_stale_packet_offset() {
        // Truncate the granule, then replace the final full-sized packet with
        // a valid shorter Opus packet. The failed seek used to leave next past
        // the end of the shortened packet on a subsequent read.
        let audio = Audio {
            rate: 48000,
            channels: 2,
            pcm: vec![0.; 9600],
        };
        let data = audio.encode(Format::Opus, 128, 9).unwrap();
        let mut input = ogg::reading::PacketReader::new(Cursor::new(data));
        let mut output = PacketWriter::new(Vec::new());
        while let Some(packet) = input.read_packet().unwrap() {
            let last = packet.last_in_stream();
            let mode = if last {
                EndStream
            } else if packet.last_in_page() {
                EndPage
            } else {
                NormalPacket
            };
            let granule = if last { 20000 } else { packet.absgp_page() };
            // A 10ms stereo CELT packet followed by a bogus final granule.
            let data = if last {
                vec![0xf4, 0xff, 0xfe]
            } else {
                packet.data
            };
            output.write_packet(data.into(), 9, mode, granule).unwrap();
        }
        let mut d = Decoder::open(Cursor::new(output.into_inner())).unwrap();
        assert!(d.seek(4700).is_err());
        assert_eq!(d.read(&mut [0.; 128]).unwrap(), 0);
    }

    #[test]
    fn deterministic_duration_and_seek() {
        let audio = Audio {
            rate: 48000,
            channels: 2,
            pcm: (0..293746)
                .map(|i| (i as f32 * 0.021).sin() * 0.35)
                .collect(),
        };
        for format in [Format::Vorbis, Format::Opus] {
            let data = audio.encode(format, 128, 678).unwrap();
            assert_eq!(data, audio.encode(format, 128, 678).unwrap());
            let mut decoder = Decoder::open(Cursor::new(data)).unwrap();
            let mut all = vec![0.; audio.pcm.len()];
            assert_eq!(decoder.read(&mut all).unwrap(), all.len() / 2);
            for position in [131723, 46781, 3, 87654, 0] {
                decoder.seek(position).unwrap();
                let mut x = [0.; 1200];
                decoder.read(&mut x).unwrap();
                let error = x
                    .into_iter()
                    .zip(&all[position as usize * 2..])
                    .map(|(a, b)| (a - b).abs())
                    .fold(0., f32::max);
                assert!(
                    error <= if format == Format::Vorbis { 0. } else { 0.001 },
                    "{format:?} {position} {error}"
                );
            }
        }
    }
}
