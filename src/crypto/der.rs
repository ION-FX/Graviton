//! The few shapes of DER that keys are written in.

/// What goes into a `SEQUENCE` to name the kind of a key.
pub const RSA: &[u8] = b"\x06\x09\x2a\x86\x48\x86\xf7\x0d\x01\x01\x01\x05\x00";
pub fn kind(name: &str) -> &'static [u8] {
    match name {
        "P-256" => b"\x06\x07\x2a\x86\x48\xce\x3d\x02\x01\x06\x08\x2a\x86\x48\xce\x3d\x03\x01\x07",
        "P-384" => b"\x06\x07\x2a\x86\x48\xce\x3d\x02\x01\x06\x05\x2b\x81\x04\x00\x22",
        "P-521" => b"\x06\x07\x2a\x86\x48\xce\x3d\x02\x01\x06\x05\x2b\x81\x04\x00\x23",
        "X25519" => b"\x06\x03\x2b\x65\x6e",
        "Ed25519" => b"\x06\x03\x2b\x65\x70",
        _ => RSA,
    }
}

pub const INT: u8 = 2;
pub const BITS: u8 = 3;
pub const BYTES: u8 = 4;
pub const SEQ: u8 = 0x30;

pub fn put(tag: u8, parts: &[&[u8]]) -> Vec<u8> {
    let b = parts.concat();
    let len = b.len().to_be_bytes();
    let len = &len[len.iter().take_while(|&&b| b == 0).count().min(7)..];
    let long = if b.len() > 127 { &[0x80 | len.len() as u8][..] } else { &[] };
    [&[tag], long, len, &b].concat()
}
/// A number that is not negative.
pub fn put_int(n: &[u8]) -> Vec<u8> {
    let n = bare(n);
    put(INT, &[if n.first().is_none_or(|b| *b > 127) { &[0] } else { &[] }, n])
}
/// Without zeros in front.
pub fn bare(n: &[u8]) -> &[u8] {
    &n[n.iter().take_while(|&&b| b == 0).count()..]
}

pub struct Reader<'a>(pub &'a [u8]);
impl<'a> Reader<'a> {
    pub fn get(&mut self, tag: u8) -> Option<&'a [u8]> {
        let [t, len, rest @ ..] = self.0 else { return None };
        let (mut len, mut rest) = (*len as usize, rest);
        if len > 127 {
            let n = len & 127;
            if !(1..=4).contains(&n) || rest.len() < n || rest[0] == 0 {
                return None;
            }
            len = rest[..n].iter().fold(0, |l, b| l << 8 | *b as usize);
            rest = &rest[n..];
            if len < 128 {
                return None;
            }
        }
        if *t != tag || rest.len() < len {
            return None;
        }
        self.0 = &rest[len..];
        Some(&rest[..len])
    }
    /// A number that is not negative, without zeros in front.
    pub fn int(&mut self) -> Option<&'a [u8]> {
        match self.get(INT)? {
            [0] => Some(&[]),
            [0, b, ..] if *b < 128 => None,
            [0, n @ ..] if !n.is_empty() => Some(n),
            n @ [b, ..] if *b < 128 => Some(n),
            _ => None,
        }
    }
    pub fn end(&self) -> Option<()> {
        self.0.is_empty().then_some(())
    }
}

/// `SubjectPublicKeyInfo`.
pub fn spki(name: &str, key: &[u8]) -> Vec<u8> {
    put(SEQ, &[&put(SEQ, &[kind(name)]), &put(BITS, &[&[0], key])])
}
pub fn from_spki<'a>(name: &str, b: &'a [u8]) -> Option<&'a [u8]> {
    let mut all = Reader(b);
    let mut r = Reader(all.get(SEQ)?);
    all.end()?;
    let kind_ok = r.get(SEQ)? == kind(name);
    let key = r.get(BITS)?.strip_prefix(&[0])?;
    r.end()?;
    kind_ok.then_some(key)
}
/// `PrivateKeyInfo`.
pub fn pkcs8(name: &str, key: &[u8]) -> Vec<u8> {
    put(SEQ, &[&[INT, 1, 0], &put(SEQ, &[kind(name)]), &put(BYTES, &[key])])
}
pub fn from_pkcs8<'a>(name: &str, b: &'a [u8]) -> Option<&'a [u8]> {
    let mut all = Reader(b);
    let mut r = Reader(all.get(SEQ)?);
    all.end()?;
    // Attributes may follow, which mean nothing here.
    (r.int()?.is_empty() && r.get(SEQ)? == kind(name)).then_some(())?;
    r.get(BYTES)
}

/// `ECPrivateKey`; the public key is there for those who cannot work it out.
pub fn ec_private(d: &[u8], public: &[u8]) -> Vec<u8> {
    put(SEQ, &[&[INT, 1, 1], &put(BYTES, &[d]), &put(0xa1, &[&put(BITS, &[&[0], public])])])
}
pub fn from_ec_private<'a>(name: &str, b: &'a [u8]) -> Option<(&'a [u8], Option<&'a [u8]>)> {
    let mut all = Reader(b);
    let mut r = Reader(all.get(SEQ)?);
    all.end()?;
    (r.int()? == [1]).then_some(())?;
    let d = r.get(BYTES)?;
    if r.0.first() == Some(&0xa0) {
        // The name of the curve again.
        let c = r.get(0xa0)?;
        kind(name).ends_with(c).then_some(())?;
    }
    let mut public = None;
    if r.0.first() == Some(&0xa1) {
        let mut p = Reader(r.get(0xa1)?);
        public = Some(p.get(BITS)?.strip_prefix(&[0])?);
        p.end()?;
    }
    r.end()?;
    Some((d, public))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers() {
        for (n, d) in [(&b""[..], &b"\x02\x01\x00"[..]), (b"\0\0", b"\x02\x01\x00"), (b"\x7f", b"\x02\x01\x7f"), (b"\x80", b"\x02\x02\x00\x80"), (b"\0\x01\x02", b"\x02\x02\x01\x02")] {
            assert_eq!(put_int(n), d);
            assert_eq!(Reader(d).int(), Some(bare(n)));
        }
        // Negative, zeros in front, nothing, too short, lengths that could be written shorter.
        for d in [&b"\x02\x01\x80"[..], b"\x02\x02\x00\x7f", b"\x02\x00", b"\x02\x02\x01", b"\x02\x81\x01\x01", b"\x02\x80\x01", b"\x02", b"", b"\x02\x82\x00\x80"] {
            assert_eq!(Reader(d).int(), None, "{d:?}");
        }
        for n in [0, 127, 128, 255, 256, 70000] {
            let b = vec![5; n];
            assert_eq!(Reader(&put(BYTES, &[&b])).get(BYTES), Some(&b[..]));
        }
    }
}
