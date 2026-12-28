use super::Output;
use crate::formats::meta::Base64;

const STD_CHARS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
const URL_CHARS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";

const INVALID: u8 = 0xff;
const STD_VALUES: [u8; 256] = values(STD_CHARS);
const URL_VALUES: [u8; 256] = values(URL_CHARS);

const fn values(chars: &[u8; 64]) -> [u8; 256] {
    let mut v = [INVALID; 256];
    let mut i = 0;
    while i < 64 {
        v[chars[i] as usize] = i as u8;
        i += 1;
    }
    v
}

fn chars(b: Base64) -> (&'static [u8; 64], &'static [u8; 256]) {
    match b {
        Base64::Std | Base64::RawStd => (STD_CHARS, &STD_VALUES),
        Base64::Url | Base64::RawUrl => (URL_CHARS, &URL_VALUES),
    }
}

fn padded(b: Base64) -> bool {
    matches!(b, Base64::Std | Base64::Url)
}

pub(super) fn encode(src: &[u8], b: Base64, out: &mut impl Output) {
    let c = chars(b).0;
    let (groups, tail) = src.as_chunks::<3>();
    for g in groups {
        let x = u32::from(g[0]) << 16 | u32::from(g[1]) << 8 | u32::from(g[2]);
        out.put(&[
            c[(x >> 18) as usize],
            c[(x >> 12 & 63) as usize],
            c[(x >> 6 & 63) as usize],
            c[(x & 63) as usize],
        ]);
    }
    match *tail {
        [a] => {
            out.put(&[c[(a >> 2) as usize], c[((a & 3) << 4) as usize]]);
            if padded(b) {
                out.put(b"==");
            }
        }
        [a, d] => {
            let x = u32::from(a) << 8 | u32::from(d);
            out.put(&[c[(x >> 10) as usize], c[(x >> 4 & 63) as usize], c[((x & 15) << 2) as usize]]);
            if padded(b) {
                out.put(b"=");
            }
        }
        _ => assert!(tail.is_empty(), "a tail of at most 2 bytes"),
    }
}

pub(super) fn decode(buf: &mut [u8], b: Base64) -> Option<u32> {
    let v = chars(b).1;
    let mut n = buf.len();
    if padded(b) {
        if !n.is_multiple_of(4) {
            return None;
        }
        for _ in 0..2 {
            if n > 0 && buf[n - 1] == b'=' {
                n -= 1;
            }
        }
    }
    if n % 4 == 1 {
        return None;
    }
    let sextet = |buf: &[u8], i: usize| -> Option<u32> {
        let x = v[buf[i] as usize];
        (x != INVALID).then_some(u32::from(x))
    };
    let mut j = 0;
    for i in (0..n / 4 * 4).step_by(4) {
        let x = sextet(buf, i)? << 18 | sextet(buf, i + 1)? << 12 | sextet(buf, i + 2)? << 6 | sextet(buf, i + 3)?;
        buf[j..j + 3].copy_from_slice(&x.to_be_bytes()[1..]);
        j += 3;
    }
    let i = n / 4 * 4;
    match n % 4 {
        0 => {}
        2 => {
            let x = sextet(buf, i)? << 6 | sextet(buf, i + 1)?;
            if x & 15 != 0 {
                return None;
            }
            buf[j] = (x >> 4) as u8;
            j += 1;
        }
        3 => {
            let x = sextet(buf, i)? << 12 | sextet(buf, i + 1)? << 6 | sextet(buf, i + 2)?;
            if x & 3 != 0 {
                return None;
            }
            buf[j..j + 2].copy_from_slice(&((x >> 2) as u16).to_be_bytes());
            j += 2;
        }
        _ => unreachable!("n % 4 == 1 returned"),
    }
    assert!(j <= n);
    Some(j as u32)
}

#[cfg(test)]
mod tests {
    use alloc::vec::Vec;

    use super::*;
    use crate::codec::output::append;
    use crate::view::Arena;

    #[test]
    fn round_trip() {
        for b in [Base64::Std, Base64::RawStd, Base64::Url, Base64::RawUrl] {
            for len in 0..=7u8 {
                let src: Vec<u8> = (0..len).map(|i| 0xfb ^ i.wrapping_mul(37)).collect();
                let mut text = Vec::new();
                append(&mut Arena::new(), &mut text, |out| {
                    encode(&src, b, out);
                    Ok(())
                })
                .unwrap();
                assert_eq!(text.len() % 4 == 0, padded(b) || len % 3 == 0);
                let n = decode(&mut text, b).unwrap();
                assert_eq!(&text[..n as usize], &src[..]);
            }
        }
    }

    #[test]
    fn rejects() {
        for (text, b) in [
            ("QQ", Base64::Std),
            ("QQ==", Base64::RawStd),
            ("QR==", Base64::Std),
            ("QUJ=", Base64::Std),
            ("Q", Base64::RawStd),
            ("+/8=", Base64::Url),
            ("-_8", Base64::RawStd),
            ("Q===", Base64::Std),
            ("QQ=A", Base64::Std),
            ("QQ\n", Base64::RawStd),
        ] {
            assert_eq!(decode(&mut text.as_bytes().to_vec(), b), None, "{text}");
        }
        assert_eq!(decode(&mut b"-_8".to_vec(), Base64::RawUrl), Some(2));
        assert_eq!(decode(&mut b"+/8=".to_vec(), Base64::Std), Some(2));
    }
}
