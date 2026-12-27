//! Independent little-endian IMA blocks. Both channels use the same layout.
use crate::Error;
use alloc::{vec, vec::Vec};
pub const FRAMES: usize = 505;
pub const BYTES: usize = 256;
const INDEX: [i32; 8] = [-1, -1, -1, -1, 2, 4, 6, 8];
const STEP: [i32; 89] = [
    7, 8, 9, 10, 11, 12, 13, 14, 16, 17, 19, 21, 23, 25, 28, 31, 34, 37, 41, 45, 50, 55, 60, 66,
    73, 80, 88, 97, 107, 118, 130, 143, 157, 173, 190, 209, 230, 253, 279, 307, 337, 371, 408, 449,
    494, 544, 598, 658, 724, 796, 876, 963, 1060, 1166, 1282, 1411, 1552, 1707, 1878, 2066, 2272,
    2499, 2749, 3024, 3327, 3660, 4026, 4428, 4871, 5358, 5894, 6484, 7132, 7845, 8630, 9493,
    10442, 11487, 12635, 13899, 15289, 16818, 18500, 20350, 22385, 24623, 27086, 29794, 32767,
];

#[derive(Clone, Copy)]
struct State {
    predictor: i32,
    index: i32,
}
impl State {
    #[inline(always)]
    fn step(self) -> i32 {
        STEP.get(self.index as usize).copied().unwrap_or(7)
    }
    #[inline(always)]
    fn read(&mut self, c: u8) -> i16 {
        let s = self.step();
        let d = (s >> 3)
            + if c & 4 != 0 { s } else { 0 }
            + if c & 2 != 0 { s >> 1 } else { 0 }
            + if c & 1 != 0 { s >> 2 } else { 0 };
        self.predictor = (self.predictor + if c & 8 == 0 { d } else { -d }).clamp(-32768, 32767);
        self.index = (self.index + INDEX[(c & 7) as usize]).clamp(0, 88);
        self.predictor as i16
    }
}

/// No allocation or unchecked input-dependent arithmetic, even for a damaged block.
#[inline]
pub fn decode(block: &[u8], out: &mut [i16; FRAMES]) -> bool {
    let [lo, hi, index, 0, tail @ ..] = block else {
        return false;
    };
    if tail.len() != BYTES - 4 || *index > 88 {
        return false;
    }
    out[0] = i16::from_le_bytes([*lo, *hi]);
    let mut state = State {
        predictor: i32::from(out[0]),
        index: i32::from(*index),
    };
    for ([a, b], &byte) in out[1..].as_chunks_mut::<2>().0.iter_mut().zip(tail) {
        *a = state.read(byte);
        *b = state.read(byte >> 4);
    }
    true
}

pub fn validate(data: &[u8], frames: u64, channels: usize) -> bool {
    (1..=2).contains(&channels)
        && frames > 0
        && frames <= u64::from(u32::MAX)
        && frames.div_ceil(FRAMES as u64) * (BYTES * channels) as u64 == data.len() as u64
        && data
            .as_chunks::<BYTES>()
            .0
            .iter()
            .all(|block| block[2] <= 88 && block[3] == 0)
}

/// Viterbi search over the 89 possible step indices. Keep the best predictor
/// per index. A small error before an attack can buy a much larger step on
/// the next sample, which a greedy encoder would miss.
fn encode_block(x: &[i16], out: &mut Vec<u8>, path: &mut [[u16; 89]]) {
    let initial = i32::from(x[0]);
    let mut states = [(0i64, initial); 89];
    for (&sample, row) in x[1..].iter().zip(path.iter_mut()) {
        let mut next = [(i64::MAX, 0); 89];
        for (index, &(cost, predictor)) in states.iter().enumerate() {
            if cost == i64::MAX {
                continue;
            }
            let diff = i32::from(sample) - predictor;
            let sign = if diff < 0 { 8 } else { 0 };
            let step = STEP[index];
            // 0..3 have the same transition, so test only the closest.
            let best = ((diff.abs() * 4) / step).min(3) as u8;
            for code in [best, 4, 5, 6, 7] {
                let mut state = State {
                    predictor,
                    index: index as i32,
                };
                let code = code | sign;
                let y = state.read(code);
                let total = cost + (i64::from(y) - i64::from(sample)).pow(2);
                let k = state.index as usize;
                if total < next[k].0 {
                    next[k] = (total, state.predictor);
                    row[k] = ((index as u16) << 4) | u16::from(code);
                }
            }
        }
        states = next;
    }
    let offset = out.len();
    out.resize(offset + BYTES, 0);
    out[offset..offset + 2].copy_from_slice(&x[0].to_le_bytes());
    let mut index = (0..89).min_by_key(|&k| states[k].0).unwrap_or(0);
    for i in (0..x.len() - 1).rev() {
        let back = path[i][index];
        out[offset + 4 + i / 2] |= ((back & 15) as u8) << (4 * (i & 1));
        index = (back >> 4) as usize;
    }
    out[offset + 2] = index as u8;
}

pub fn encode(pcm: &[i16], channels: usize) -> Result<Vec<u8>, Error> {
    if !(1..=2).contains(&channels) || pcm.is_empty() || !pcm.len().is_multiple_of(channels) {
        return Err(Error::Invalid);
    }
    let mut out = Vec::with_capacity(pcm.len().div_ceil(FRAMES * channels) * BYTES * channels);
    let mut x = [0; FRAMES];
    let mut path = vec![[0u16; 89]; FRAMES - 1];
    for block in pcm.chunks(FRAMES * channels) {
        for ch in 0..channels {
            for (dst, src) in x.iter_mut().zip(block.iter().skip(ch).step_by(channels)) {
                *dst = *src;
            }
            encode_block(&x[..block.len() / channels], &mut out, &mut path);
        }
    }
    Ok(out)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn every_index_and_code_is_bit_exact() {
        for ix in 0..89 {
            let mut b = [0; BYTES];
            b[2] = ix;
            for (i, v) in b[4..].iter_mut().enumerate() {
                *v = (i * 71 + 13) as u8;
            }
            let mut decoded = [0; FRAMES];
            assert!(decode(&b, &mut decoded));
            let mut p = 0i32;
            let mut idx = ix as i32;
            for n in 0..504 {
                let c = (b[4 + n / 2] >> (4 * (n % 2))) & 15;
                let s = STEP[idx as usize];
                let d = s / 8
                    + i32::from(c & 1) * (s / 4)
                    + i32::from((c / 2) & 1) * (s / 2)
                    + i32::from((c / 4) & 1) * s;
                p = (p + d * (1 - 2 * i32::from(c / 8))).clamp(-32768, 32767);
                idx = (idx + [-1, -1, -1, -1, 2, 4, 6, 8][usize::from(c % 8)]).clamp(0, 88);
                assert_eq!(decoded[n + 1], p as i16);
            }
        }
    }
    #[test]
    fn stereo_order_padding_and_bad_headers() {
        let mut bytes = encode(&[11, -12].repeat(506), 2).unwrap();
        assert!(validate(&bytes, 506, 2));
        assert_eq!(bytes.len(), 1024);
        assert_eq!(&bytes[768..770], &(-12i16).to_le_bytes());
        bytes[2] = 89;
        assert!(!validate(&bytes, 506, 2));
        for n in 0..=256 {
            assert!(!decode(&bytes[..n], &mut [0; FRAMES]));
        }
    }
}
