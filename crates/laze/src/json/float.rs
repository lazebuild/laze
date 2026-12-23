//! The shortest digits of a float (`spec/json.md` Floats). This is a port of `shortFloat` and
//! `uscale` of Go's `internal/strconv`, which <https://research.swtch.com/fp> explains.
//!
//! The numbers that read back as a float are an interval around it. The interval is scaled by a
//! power of ten to a width of at least 1 and less than 10, so it holds a whole number, and at most
//! one that ends in 0. The one that ends in 0 has the fewest digits. Without one, all have the same
//! number of digits, and the nearest to the float is written.

/// The digits of a finite float without its sign, `0.d₁d₂d₃… × 10^point`.
pub(crate) struct Decimal {
    /// `len` digits, and then zeros. The first and the last digit are not 0, except in the float 0.
    pub(crate) digits: [u8; 32],
    pub(crate) len: usize,
    pub(crate) point: i32,
}

/// The shortest digits that read back as the finite float `bits`, an `f32` if `single`. Of several,
/// they are the nearest to the float, and of two equally near, the even ones, as in ECMAScript.
pub(crate) fn shortest(bits: u64, single: bool) -> Decimal {
    let bits = bits & !(1 << if single { 31 } else { 63 });
    let mut digits = [b'0'; 32];
    if bits == 0 {
        return Decimal { digits, len: 1, point: 1 };
    }
    let (d, exp) = scaled(bits, single);
    // `count` is the number of digits of `d`, from its number of bits.
    let count = log10_pow2(64 - d.leading_zeros() as i32, false) as usize;
    let count = count + (d >= TEN[count]) as usize;
    // As 17 digits, `d` is one digit and two groups of 8.
    let d = d * TEN[17 - count];
    let (first, rest) = (d / TEN[16], d % TEN[16]);
    let (high, low) = (unpack(rest / TEN[8]), rest % TEN[8]);
    digits[0] += first as u8;
    digits[1..9].copy_from_slice(&(high | ZEROS).to_be_bytes());
    let mut len = 9 - high.trailing_zeros() as usize / 8;
    if low != 0 {
        let low = unpack(low);
        digits[9..17].copy_from_slice(&(low | ZEROS).to_be_bytes());
        len = 17 - low.trailing_zeros() as usize / 8;
    }
    Decimal { digits, len, point: exp + count as i32 }
}

/// The digits of [`shortest`] as a number `d` of at most 17 digits, which may end in zeros, and the
/// exponent of `d × 10^exp`. The float is not 0.
fn scaled(bits: u64, single: bool) -> (u64, i32) {
    let (size, bias) = if single { (23, 150) } else { (52, 1075) };
    let (fraction, exp) = (bits & ((1 << size) - 1), (bits >> size) as i32);
    // The float is `m × 2^q`, and `x` is `m` moved to the top bits.
    let q = exp.max(1) - bias;
    let up = 63 - size;
    let x = (fraction | ((exp != 0) as u64) << size) << up;
    // The gap below a power of two is half of the gap above it.
    let narrow = fraction == 0 && exp > 1;
    let p = -log10_pow2(q, narrow);
    let ten = POW10[(p - MIN) as usize];
    // With this shift `scale(x, ten, s)` is 4 times the float, times `10^p`.
    let s = (up - 3 - q - log2_pow10(p)) as u32;
    // The ends of the interval read back as the float only if `m` is even.
    let odd = fraction & 1;
    let half = 1 << (up - 1);
    let min = (scale(x - (half >> narrow as u32), ten, s) + odd).div_ceil(4);
    let max = (scale(x + half, ten, s) - odd) / 4;
    let tens = max / 10;
    if tens * 10 >= min {
        return (tens, 1 - p);
    }
    if min == max {
        return (min, -p);
    }
    let d = scale(x, ten, s);
    ((d + 1 + ((d / 4) & 1)) / 4, -p)
}

/// `4 × x × ten / 2^(128 + s)`, rounded down to a whole number. If that drops a fraction, the lowest
/// bit is set, so the result still tells on which side of a quarter, a half or a whole it was.
///
/// `ten` is a power of ten from [`POW10`]. Rounding it up makes the product too large by less than
/// `2^64`. For every float the fraction is either 0 or at least 7 times further than that from a
/// whole number.
fn scale(x: u64, (hi, lo): (u64, u64), s: u32) -> u64 {
    let (mid, top) = x.carrying_mul(hi, 0);
    if top & ((1 << s) - 1) != 0 {
        // `lo` can't change the bits that are left.
        return top >> s | 1;
    }
    let (_, less) = x.carrying_mul(lo, 0);
    (top - (mid < less) as u64) >> s | (mid.wrapping_sub(less) > 1) as u64
}

/// `log10(2^q)` rounded down, or `log10(3/4 × 2^q)` if `narrow`, for any exponent of an `f64`.
/// `log10(2)` is about `631305 / 2^21`, and `log10(4/3)` about `261663 / 2^21`.
fn log10_pow2(q: i32, narrow: bool) -> i32 {
    (q * 631_305 - narrow as i32 * 261_663) >> 21
}

/// `log2(10^p)` rounded down, for any `p` of [`POW10`]. `log2(10)` is about `108853 / 2^15`.
fn log2_pow10(p: i32) -> i32 {
    (p * 108_853) >> 15
}

/// The digit `0` in each byte.
const ZEROS: u64 = u64::from_ne_bytes([b'0'; 8]);

/// The 8 digits of `x`, one in each byte, with the first in the highest byte.
///
/// Each step splits every group of digits in two, and moves the upper half up. For `n < 10^4`,
/// `n / 100` is `n × 5243 >> 19`, and for `n < 100`, `n / 10` is `n × 103 >> 10`.
fn unpack(x: u64) -> u64 {
    let x = x + (x / 10_000) * ((1 << 32) - 10_000);
    let x = x + (((x * 5243) >> 19) & 0x0000_007f_0000_007f) * ((1 << 16) - 100);
    x + (((x * 103) >> 10) & 0x000f_000f_000f_000f) * ((1 << 8) - 10)
}

/// `10^i` for `i` up to 17.
static TEN: [u64; 18] = {
    let mut t = [1; 18];
    let mut i = 1;
    while i < t.len() {
        t[i] = t[i - 1] * 10;
        i += 1;
    }
    t
};

/// The least and the greatest power of ten that scales an `f64`.
const MIN: i32 = -292;
const MAX: i32 = 324;

/// `10^p` for each `p` from [`MIN`] to [`MAX`], times the power of two that gives it 128 bits, and
/// rounded up. An entry `(hi, lo)` is `hi × 2^64 - lo`.
static POW10: [(u64, u64); (MAX - MIN + 1) as usize] = {
    let mut t = [(0, 0); (MAX - MIN + 1) as usize];
    // `5^p` has the same top bits as `10^p`. The first walk multiplies by 5 from 1, and the second
    // divides by 5 from a power of two.
    let mut n = [0; LIMBS];
    n[2] = 1;
    let mut p = 0;
    while p <= MAX {
        t[(p - MIN) as usize] = round_up(&n);
        let (mut i, mut carry) = (0, 0u64);
        while i < LIMBS {
            let limb = n[i] as u128 * 5 + carry as u128;
            (n[i], carry) = (limb as u64, (limb >> 64) as u64);
            i += 1;
        }
        p += 1;
    }
    n = [0; LIMBS];
    n[LIMBS - 1] = 1 << 63;
    p = -1;
    while p >= MIN {
        let (mut i, mut rest) = (LIMBS, 0u64);
        while i > 0 {
            i -= 1;
            let limb = (rest as u128) << 64 | n[i] as u128;
            (n[i], rest) = ((limb / 5) as u64, (limb % 5) as u64);
        }
        // Rounding each quotient up gives the same as rounding the last one up.
        n[0] += (rest != 0) as u64;
        t[(p - MIN) as usize] = round_up(&n);
        p -= 1;
    }
    t
};

/// The words that hold `5^MAX` above two words of zeros, or `5^MIN` to more than 128 bits.
const LIMBS: usize = 14;

/// The top 128 bits of `n`, rounded up, as an entry of [`POW10`].
const fn round_up(n: &[u64; LIMBS]) -> (u64, u64) {
    let mut i = LIMBS - 1;
    while n[i] == 0 {
        i -= 1;
    }
    let s = n[i].leading_zeros();
    let top = ((n[i] as u128) << 64 | n[i - 1] as u128) << s | n[i - 2] as u128 >> (64 - s);
    let mut dropped = n[i - 2] << s;
    while i > 2 {
        i -= 1;
        dropped |= n[i - 2];
    }
    let top = top + (dropped != 0) as u128;
    let (hi, lo) = ((top >> 64) as u64, top as u64);
    (hi + (lo != 0) as u64, lo.wrapping_neg())
}

#[cfg(all(test, feature = "std"))]
mod tests {
    /// The digits and the point that `{:e}` gives for `x`. It rounds a tie up, so this takes the
    /// lower digits instead if they are the even ones and `reads_back`.
    fn even(e: String, x: f64, reads_back: impl Fn(&str) -> bool) -> (String, i32) {
        let (digits, exp) = e.split_once('e').unwrap();
        let (digits, exp) = (digits.replace('.', ""), exp.parse::<i32>().unwrap());
        // No float has more than 767 digits.
        let exact = format!("{x:.767e}").split_once('e').unwrap().0.replace('.', "");
        if let Some(lower) = exact.trim_end_matches('0').strip_suffix('5')
            && lower.len() == digits.len()
            && lower.ends_with(['0', '2', '4', '6', '8'])
            && reads_back(&format!("0.{lower}e{}", exp + 1))
        {
            return (lower.to_string(), exp + 1);
        }
        (digits, exp + 1)
    }

    fn check(bits: u64, single: bool) {
        let want = if single {
            let x = f32::from_bits(bits as u32);
            even(format!("{x:e}"), x as f64, |s| s.parse() == Ok(x))
        } else {
            let x = f64::from_bits(bits);
            even(format!("{x:e}"), x, |s| s.parse() == Ok(x))
        };
        let d = super::shortest(bits, single);
        let digits = str::from_utf8(&d.digits[..d.len]).unwrap();
        assert_eq!((digits, d.point), (&*want.0, want.1), "{bits:#x} {single}");
    }

    #[test]
    fn shortest_of_each_exponent() {
        for (size, end, single) in [(52, 0x7ff, false), (23, 0xff, true)] {
            check(0, single);
            check((end << size) - 1, single);
            for exp in 0..end {
                let power = exp << size;
                check(power + 1, single);
                if exp > 0 {
                    check(power - 1, single);
                    check(power, single);
                }
            }
        }
    }

    #[test]
    fn shortest_of_binary_fractions() {
        for i in 0..20_000u32 {
            let part = i.wrapping_mul(0x9e37_79b1);
            check((part as f32 / (1u32 << (i % 16)) as f32).to_bits() as u64, true);
            check((((1u64 << 40) + part as u64) as f64 / (1u32 << (i % 16)) as f64).to_bits(), false);
        }
    }
}
