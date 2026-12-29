//! The pinned codec crates build and work on this platform: each one decodes a tone that was encoded
//! a moment ago. The wrappers of this crate have their own tests.

#![allow(clippy::unwrap_used)]

use std::f32::consts::TAU;

const RATE: u32 = 48_000;

fn tone(frames: usize) -> Vec<f32> {
    (0..frames)
        .map(|n| 0.5 * (TAU * 440.0 * n as f32 / RATE as f32).sin())
        .collect()
}

/// Largest correlation of `heard` with `sent` over delays below `reach`, as a share of the energy.
/// Both are long enough that a codec that changes the level or the pitch fails.
fn likeness(sent: &[f32], heard: &[f32], reach: usize) -> f32 {
    let length = 4_800;
    let from = 4_800;
    let sent = &sent[from..from + length];
    let energy = |x: &[f32]| x.iter().map(|x| x * x).sum::<f32>();
    (0..reach)
        .map(|delay| {
            let heard = &heard[from + delay..from + delay + length];
            let product: f32 = sent.iter().zip(heard).map(|(a, b)| a * b).sum();
            product / energy(sent).max(energy(heard))
        })
        .fold(0.0, f32::max)
}

#[cfg(feature = "codec-opus")]
#[test]
fn opus_decodes_what_it_encoded() {
    use unsafe_libopus::*;

    const FRAME: usize = 960;
    let sent = tone(RATE as usize / 2);
    let mut heard = Vec::new();
    // SAFETY: both states are used by this thread only, between their creation and their release, and
    // every pointer comes with the length of its buffer.
    unsafe {
        let mut error = OPUS_OK;
        let encoder = opus_encoder_create(RATE as i32, 1, OPUS_APPLICATION_AUDIO, &raw mut error);
        assert_eq!((error, encoder.is_null()), (OPUS_OK, false));
        let decoder = opus_decoder_create(RATE as i32, 1, &raw mut error);
        assert_eq!((error, decoder.is_null()), (OPUS_OK, false));
        for frame in sent.as_chunks::<FRAME>().0 {
            let mut packet = [0u8; 1_500];
            let bytes = opus_encode_float(
                encoder,
                frame.as_ptr(),
                FRAME as i32,
                packet.as_mut_ptr(),
                packet.len() as i32,
            );
            assert!(bytes > 0, "the encoder answered {bytes}");
            let mut pcm = [0f32; FRAME];
            let frames = opus_decode_float(
                decoder,
                packet.as_ptr(),
                bytes,
                pcm.as_mut_ptr(),
                FRAME as i32,
                0,
            );
            assert_eq!(frames, FRAME as i32);
            heard.extend(pcm);
        }
        opus_encoder_destroy(encoder);
        opus_decoder_destroy(decoder);
    }
    let likeness = likeness(&sent, &heard, 480);
    assert!(likeness > 0.99, "{likeness}");
}

#[cfg(feature = "codec-vorbis")]
#[test]
fn vorbis_reads_what_the_c_encoder_wrote() {
    use lewton::audio::{PreviousWindowRight, read_audio_packet_generic};
    use lewton::header::{read_header_ident, read_header_setup};
    use ogg::PacketReader;
    use std::io::Cursor;
    use std::num::{NonZeroU8, NonZeroU32};
    use vorbis_rs::VorbisEncoderBuilder;

    let sent = tone(RATE as usize / 2);
    let encode = || {
        let rate = NonZeroU32::new(RATE).unwrap();
        let mut encoder =
            VorbisEncoderBuilder::new_with_serial(rate, NonZeroU8::MIN, Vec::new(), 1)
                .build()
                .unwrap();
        encoder.encode_audio_block([&sent]).unwrap();
        encoder.finish().unwrap()
    };
    let file = encode();
    assert!(file == encode(), "equal input gives equal files");

    let mut packets = PacketReader::new(Cursor::new(file));
    let mut next = || packets.read_packet().unwrap();
    let ident = read_header_ident(&next().unwrap().data).unwrap();
    assert_eq!((ident.audio_channels, ident.audio_sample_rate), (1, RATE));
    next().unwrap();
    let blocks = (ident.blocksize_0, ident.blocksize_1);
    let setup = read_header_setup(&next().unwrap().data, 1, blocks).unwrap();
    let mut overlap = PreviousWindowRight::new();
    let mut heard = Vec::new();
    while let Some(packet) = next() {
        let pcm: Vec<Vec<f32>> =
            read_audio_packet_generic(&ident, &setup, &packet.data, &mut overlap).unwrap();
        heard.extend(&pcm[0]);
    }
    let likeness = likeness(&sent, &heard, 1);
    assert!(likeness > 0.99, "{likeness}");
}

#[cfg(feature = "codec-vorbis")]
#[test]
fn vorbis_seeks_match_sequential_pcm_across_window_changes() {
    use klang_codec::Decoder;
    use ogg::PacketReader;
    use std::io::Cursor;
    use std::num::{NonZeroU8, NonZeroU32};
    use vorbis_rs::VorbisEncoderBuilder;

    // Transients force short windows. Small pages put the long -> short
    // transition right across a seek anchor, even in this tiny fixture.
    let mut signal = tone(144_000);
    for (i, sample) in signal.iter_mut().enumerate() {
        *sample *= if i % 6001 < 3000 { 0.01 } else { 1.0 };
    }
    let mut encoder = VorbisEncoderBuilder::new_with_serial(
        NonZeroU32::new(RATE).unwrap(),
        NonZeroU8::MIN,
        Vec::new(),
        17,
    )
    .minimum_page_data_size(Some(1))
    .build()
    .unwrap();
    encoder.encode_audio_block([&signal]).unwrap();
    let bytes = encoder.finish().unwrap();
    let mut decoder = Decoder::open(Cursor::new(&bytes)).unwrap();
    let mut pcm = vec![0.; signal.len()];
    assert_eq!(decoder.read(&mut pcm).unwrap(), pcm.len());
    let mut pages = PacketReader::new(Cursor::new(&bytes));
    let mut positions = vec![0, 1, 8192, pcm.len() - 1, pcm.len()];
    while let Some(p) = pages.read_packet().unwrap() {
        let frame = p.absgp_page() as usize + 3840;
        if p.last_in_page() && frame < pcm.len() {
            positions.push(frame);
        }
    }
    assert!(positions.len() > 20);
    // Backwards so every comparison enters via the page index.
    positions.sort_unstable();
    for &position in positions.iter().rev() {
        decoder.seek(position as u64).unwrap();
        let mut buffer = [0.; 512];
        let count = decoder.read(&mut buffer).unwrap();
        assert_eq!(count, buffer.len().min(pcm.len() - position));
        assert!(
            buffer[..count] == pcm[position..position + count],
            "seek {position}"
        );
    }
}

#[cfg(feature = "codec-vorbis")]
#[test]
fn a_seek_can_index_its_way_in_bounded_steps() {
    use klang_codec::Decoder;
    use std::io::{Cursor, Read, Seek, SeekFrom};
    use std::num::{NonZeroU8, NonZeroU32};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
    use vorbis_rs::VorbisEncoderBuilder;

    struct Counted(Cursor<Vec<u8>>, Arc<AtomicU64>);
    impl Read for Counted {
        fn read(&mut self, out: &mut [u8]) -> std::io::Result<usize> {
            let n = self.0.read(out)?;
            self.1.fetch_add(n as u64, Relaxed);
            Ok(n)
        }
    }
    impl Seek for Counted {
        fn seek(&mut self, to: SeekFrom) -> std::io::Result<u64> {
            self.0.seek(to)
        }
    }
    const PAGES: usize = 4;
    let signal = tone(20 * RATE as usize);
    let mut encoder = VorbisEncoderBuilder::new_with_serial(
        NonZeroU32::new(RATE).unwrap(),
        NonZeroU8::MIN,
        Vec::new(),
        17,
    )
    .minimum_page_data_size(Some(1))
    .build()
    .unwrap();
    encoder.encode_audio_block([&signal]).unwrap();
    let bytes = encoder.finish().unwrap();
    let mut pcm = vec![0.; signal.len()];
    let mut sequential = Decoder::open(Cursor::new(&bytes)).unwrap();
    assert_eq!(sequential.read(&mut pcm).unwrap(), pcm.len());

    let read = Arc::new(AtomicU64::new(0));
    let mut decoder = Decoder::open(Counted(Cursor::new(bytes), read.clone())).unwrap();
    let check = |decoder: &mut Decoder<Counted>, frame: usize, least: usize| {
        let mut steps = 1;
        let mut from = read.load(Relaxed);
        while !decoder.locate(frame as u64, PAGES).unwrap() {
            // Nothing stale can be heard from half way.
            assert_eq!(decoder.read(&mut [0.; 64]).unwrap(), 0);
            // A header and its lacing table are at most 27 + 255 bytes.
            let to = read.load(Relaxed);
            assert!(to - from <= (PAGES * 282) as u64, "{} bytes", to - from);
            (from, steps) = (to, steps + 1);
        }
        assert!(steps >= least, "{steps} steps to {frame}");
        decoder.seek(frame as u64).unwrap();
        let mut heard = [0.; 512];
        assert_eq!(decoder.read(&mut heard).unwrap(), heard.len());
        assert!(heard == pcm[frame..frame + heard.len()], "seek {frame}");
    };
    check(&mut decoder, 12 * RATE as usize, 10);
    // Known ground takes no step, and one that is given up half way does no harm.
    check(&mut decoder, 5 * RATE as usize + 77, 1);
    assert!(!decoder.locate(19 * u64::from(RATE), PAGES).unwrap());
    check(&mut decoder, 3 * RATE as usize + 5, 1);
    check(&mut decoder, 18 * RATE as usize, 5);
}
