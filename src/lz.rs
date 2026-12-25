//! A small and fast compressor for data that rests in memory: what was there in the last 64 KB is
//! replaced by a reference, as in blocks of LZ4. The result is larger than with Deflate, but both
//! directions take a fraction of the time.

const BITS: u32 = 13;

fn word(b: &[u8], i: usize) -> u32 {
    u32::from_le_bytes(b[i..i + 4].try_into().unwrap())
}

fn long(b: &[u8], i: usize) -> u64 {
    u64::from_le_bytes(b[i..i + 8].try_into().unwrap())
}

/// How many bytes are the same at `a` and at `b`, which is behind it.
fn same(s: &[u8], mut a: usize, mut b: usize) -> usize {
    let from = b;
    while b + 8 <= s.len() {
        let x = long(s, a) ^ long(s, b);
        if x != 0 {
            return b - from + x.trailing_zeros() as usize / 8;
        }
        (a, b) = (a + 8, b + 8);
    }
    while b < s.len() && s[a] == s[b] {
        (a, b) = (a + 1, b + 1);
    }
    b - from
}

struct Out<'a>(&'a mut [u8], usize);
impl Out<'_> {
    fn put(&mut self, b: &[u8]) -> Option<()> {
        self.0.get_mut(self.1..self.1 + b.len())?.copy_from_slice(b);
        self.1 += b.len();
        Some(())
    }
    /// What did not fit into four bits.
    fn rest(&mut self, mut n: usize) -> Option<()> {
        while n >= 255 {
            self.put(&[255])?;
            n -= 255;
        }
        self.put(&[n as u8])
    }
    /// `plain` bytes as they are, then `n` from `back` bytes before; `n` is 0 at the end.
    fn step(&mut self, plain: &[u8], back: usize, n: usize) -> Option<()> {
        let (p, m) = (plain.len(), n.saturating_sub(4));
        self.put(&[(p.min(15) << 4 | m.min(15)) as u8])?;
        if p >= 15 {
            self.rest(p - 15)?;
        }
        self.put(plain)?;
        if n > 0 {
            self.put(&(back as u16).to_le_bytes())?;
            if m >= 15 {
                self.rest(m - 15)?;
            }
        }
        Some(())
    }
}

/// Returns the size of the result, or `None` if it does not fit into `to`.
pub fn pack(s: &[u8], to: &mut [u8]) -> Option<usize> {
    let mut seen = [0u32; 1 << BITS];
    let mut out = Out(to, 0);
    let (mut i, mut done, mut misses) = (1, 0, 0);
    while i + 12 <= s.len() {
        let w = word(s, i);
        let slot = &mut seen[(w.wrapping_mul(2654435761) >> (32 - BITS)) as usize];
        let mut at = std::mem::replace(slot, i as u32) as usize;
        if i - at > 0xffff || word(s, at) != w {
            misses += 1;
            i += 1 + (misses >> 6);
            continue;
        }
        let mut n = 4 + same(s, at + 4, i + 4);
        while i > done && at > 0 && s[i - 1] == s[at - 1] {
            (i, at, n) = (i - 1, at - 1, n + 1);
        }
        out.step(&s[done..i], i - at, n)?;
        i += n;
        (done, misses) = (i, 0);
        if i + 4 <= s.len() {
            seen[(word(s, i - 2).wrapping_mul(2654435761) >> (32 - BITS)) as usize] = i as u32 - 2;
        }
    }
    out.step(&s[done..], 0, 0)?;
    Some(out.1)
}

/// Fills `to` completely, or returns `None`.
pub fn unpack(b: &[u8], to: &mut [u8]) -> Option<()> {
    let (mut i, mut n) = (0, 0);
    let count = |i: &mut usize, c: u8| {
        let mut c = c as usize;
        if c == 15 {
            loop {
                let x = *b.get(*i)?;
                *i += 1;
                c += x as usize;
                if x < 255 {
                    break;
                }
            }
        }
        Some(c)
    };
    loop {
        let t = *b.get(i)?;
        i += 1;
        let p = count(&mut i, t >> 4)?;
        to.get_mut(n..n + p)?.copy_from_slice(b.get(i..i + p)?);
        (i, n) = (i + p, n + p);
        if i == b.len() {
            return (n == to.len()).then_some(());
        }
        let back = u16::from_le_bytes([*b.get(i)?, *b.get(i + 1)?]) as usize;
        i += 2;
        let mut m = count(&mut i, t & 15)? + 4;
        if back == 0 || back > n || m > to.len() - n {
            return None;
        }
        let from = n - back;
        while m > 0 {
            // It can refer to what it is just writing.
            let k = m.min(n - from);
            to.copy_within(from..from + k, n);
            (n, m) = (n + k, m - k);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn there_and_back(s: &[u8]) -> usize {
        let mut to = vec![0; s.len() * 2 + 16];
        let n = pack(s, &mut to).unwrap();
        let mut back = vec![0; s.len()];
        unpack(&to[..n], &mut back).unwrap();
        assert!(back == s);
        assert!(pack(s, &mut to[..n]) == Some(n) && pack(s, &mut to[..n - 1]).is_none());
        // Damage must be noticed or harmless.
        for i in (0..n).step_by(n / 200 + 1) {
            let mut bad = to[..n].to_vec();
            bad[i] ^= 1 << (i % 8);
            let _ = unpack(&bad, &mut back);
            assert!(unpack(&bad[..i], &mut back).is_none());
        }
        assert!(unpack(&to[..n], &mut vec![0; s.len() + 1]).is_none());
        n
    }

    #[test]
    fn returns_what_was_packed() {
        let mut x = 1u32;
        let mut noise = |n: usize| (0..n).map(|_| { x ^= x << 13; x ^= x >> 17; x ^= x << 5; x as u8 }).collect::<Vec<u8>>();
        for n in (0..40).chain([254, 255, 256, 269, 270, 271, 5000]) {
            there_and_back(&vec![7; n]);
            there_and_back(&noise(n));
        }
        assert!(there_and_back(&vec![0; 100_000]) < 500);
        assert!(there_and_back(include_bytes!("lz.rs")) < include_bytes!("lz.rs").len() * 3 / 4);
        // References that reach just as far as they can, and too far.
        for gap in [0xfffa, 0xfffb, 0xfffc, 0xfffd, 0x10000, 0x10001] {
            there_and_back(&[&b"a stretch of text"[..], &noise(gap - 17), b"a stretch of text", &noise(9)].concat());
        }
        for _ in 0..300 {
            let mut v = vec![];
            for _ in 0..noise(1)[0] % 40 {
                let r = noise(3);
                let n = r[0] as usize % 60;
                if r[1] % 3 == 0 || v.len() < 100 { v.extend(noise(n)) } else { let at = r[2] as usize * (v.len() - 60) / 256; v.extend_from_within(at..at + n) }
            }
            there_and_back(&v);
        }
    }
}
