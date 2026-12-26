//! Preflight allocation sizes before passing untrusted codebooks to lewton.
//! Even tiny ordered books can claim millions of entries or an enormous VQ table.
struct Bits<'a>(&'a [u8], usize);
impl Bits<'_> {
    fn skip(&mut self, n: usize) -> Option<()> {
        self.1 = self.1.checked_add(n)?;
        (self.1 <= self.0.len() * 8).then_some(())
    }
    fn get(&mut self, n: usize) -> Option<usize> {
        let start = self.1;
        self.skip(n)?;
        let mut value = 0;
        for i in (start..self.1).rev() {
            value = value * 2 + usize::from((self.0[i / 8] >> (i % 8)) & 1);
        }
        Some(value)
    }
}

pub fn check(packet: &[u8]) -> Option<()> {
    let mut bits = Bits(packet.get(7..)?, 0);
    let mut budget = 1_048_576usize;
    for _ in 0..=bits.get(8)? {
        if bits.get(24)? != 0x564342 {
            return None;
        }
        let dimensions = bits.get(16)?;
        let entries = bits.get(24)?;
        if !(1..=64).contains(&dimensions) || !(1..=65536).contains(&entries) {
            return None;
        }
        budget = budget.checked_sub(entries * dimensions)?;
        if bits.get(1)? == 1 {
            let mut remaining = entries;
            let mut length = bits.get(5)? + 1;
            while remaining != 0 {
                if length > 32 {
                    return None;
                }
                remaining = remaining.checked_sub(bits.get(remaining.ilog2() as usize + 1)?)?;
                length += 1;
            }
        } else if bits.get(1)? == 1 {
            for _ in 0..entries {
                if bits.get(1)? == 1 {
                    bits.skip(5)?
                }
            }
        } else {
            bits.skip(entries * 5)?
        }
        let ty = bits.get(4)?;
        if ty > 2 {
            return None;
        }
        if ty != 0 {
            bits.skip(64)?;
            let width = bits.get(4)? + 1;
            bits.skip(1)?;
            let count = if ty == 1 {
                let mut n = 1usize;
                while (n + 1).saturating_pow(dimensions as u32) <= entries {
                    n += 1
                }
                n
            } else {
                entries * dimensions
            };
            bits.skip(count * width)?;
        }
    }
    Some(())
}
