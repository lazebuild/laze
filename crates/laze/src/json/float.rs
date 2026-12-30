//! The float nearest to a text, and the shortest digits of a float (`spec/json.md` Floats).
//!
//! [`shortest`] is a port of `shortFloat` and `uscale` of Go's `internal/strconv`, which
//! <https://research.swtch.com/fp> explains. The numbers that read back as a float are an interval
//! around it. The interval is scaled by a power of ten to a width of at least 1 and less than 10,
//! so it holds a whole number, and at most one that ends in 0. The one that ends in 0 has the
//! fewest digits. Without one, all have the same number of digits, and the nearest to the float is
//! written.

use core::cmp::Ordering;

/// The first digits that [`nearest`] reads of a number that it does not give to `parse` whole. One
/// more unit of the last has at most 19 digits too.
const LEAD: u32 = 18;

/// The float nearest to `text`, an `f32` if `single`. The text is digits with an optional sign,
/// point and exponent. A tie goes to the even float, and a number past the largest float is an
/// infinity.
///
/// `parse` is fast for up to 19 digits, not counting the zeros before them. With more it takes up to
/// 12 µs for a number near halfway between two floats, and in a text of 655,360 bytes or more it can
/// misread the exponent. Of such a number this reads only the first digits, and the others decide
/// which of two floats is nearer.
pub(crate) fn nearest(text: &str, single: bool) -> f64 {
    let b = text.as_bytes();
    // Most numbers are too short for 20 digits, so there is no need to count.
    if b.len() <= 19 {
        return parse(text, single);
    }
    let end = b.iter().position(|&c| c | 0x20 == b'e').unwrap_or(b.len());
    let mantissa = &b[..end];
    let digits = mantissa.iter().filter(|&&c| c >= b'0').skip_while(|&&c| c == b'0').count();
    if digits <= 19 && text.len() < 655_360 {
        return parse(text, single);
    }
    // The magnitude is `lead × 10^exp`, or less than `10^exp` more if `more` is set.
    let (mut lead, mut exp, mut n) = (0, 0i64, 0);
    let (mut point, mut more) = (false, false);
    for &c in mantissa {
        point |= c == b'.';
        if c < b'0' {
            continue;
        }
        exp -= point as i64;
        if n < LEAD {
            lead = lead * 10 + (c - b'0') as u64;
            n += (lead != 0) as u32;
        } else {
            exp += 1;
            more |= c != b'0';
        }
    }
    let power = b.get(end + 1..).unwrap_or_default();
    let e = power.iter().filter(|&&c| c >= b'0').fold(0, |e, c| (e * 10 + (c - b'0') as i64).min(1 << 40));
    exp += if power.first() == Some(&b'-') { -e } else { e };
    let mut x = scaled_by_ten(lead, exp, single);
    if more {
        // The floats of both ends are the same, or one follows the other.
        let next = scaled_by_ten(lead + 1, exp, single);
        if x != next && past_half(mantissa, exp + LEAD as i64, x, single) {
            x = next;
        }
    }
    if b[0] == b'-' { -x } else { x }
}

fn parse(text: &str, single: bool) -> f64 {
    if single { text.parse::<f32>().expect("a number") as f64 } else { text.parse().expect("a number") }
}

/// The float nearest to `m × 10^exp`, or an infinity past the largest. `m` has at most 19 digits.
fn scaled_by_ten(mut m: u64, exp: i64, single: bool) -> f64 {
    let mut text = *b"0000000000000000000e+0000";
    for c in text[..19].iter_mut().rev() {
        *c += (m % 10) as u8;
        m /= 10;
    }
    if exp < 0 {
        text[20] = b'-';
    }
    let mut e = exp.unsigned_abs().min(9999);
    for c in text[21..].iter_mut().rev() {
        *c += (e % 10) as u8;
        e /= 10;
    }
    parse(str::from_utf8(&text).expect("ASCII"), single)
}

/// Whether a number rounds up from the float `x`, an `f32` if `single`, to the next: whether it is
/// past halfway, or halfway and `x` is odd. The number is `0.d₁d₂d₃… × 10^exp` with the digits of
/// `mantissa` from the first that is not 0.
fn past_half(mantissa: &[u8], exp: i64, x: f64, single: bool) -> bool {
    let (mut number, mut half) = (Natural::default(), Natural::default());
    let mut digits = mantissa.iter().filter(|&&c| c != b'.').skip_while(|&&c| c <= b'0');
    // `part` holds the digits after those in `number`, and `unit` is 10 to the power of their count.
    let (mut part, mut unit, mut n) = (0, 1, 0);
    for c in digits.by_ref().take(HALF_DIGITS) {
        (part, unit, n) = (part * 10 + (c - b'0') as u64, unit * 10, n + 1);
        if n % 19 == 0 {
            number.mul_add(unit, part);
            (part, unit) = (0, 1);
        }
    }
    number.mul_add(unit, part);
    let more = digits.any(|&c| c != b'0');
    // `x` is `m × 2^q`.
    let (bits, size, bias) = if single { ((x as f32).to_bits() as u64, 23, 150) } else { (x.to_bits(), 52, 1075) };
    let (fraction, biased) = (bits & ((1 << size) - 1), (bits >> size) as i64);
    let (m, q) = (fraction | ((biased != 0) as u64) << size, biased.max(1) - bias);
    half.mul_add(0, 2 * m + 1);
    // Each side takes the negative powers of the other, so both are whole numbers.
    number.scale(10, exp - n);
    half.scale(10, n - exp);
    half.scale(2, q - 1);
    number.scale(2, 1 - q);
    match number.words.iter().rev().cmp(half.words.iter().rev()) {
        Ordering::Less => false,
        Ordering::Equal => more || m & 1 == 1,
        Ordering::Greater => true,
    }
}

/// More digits than a number halfway between two floats has, which is at most 768.
const HALF_DIGITS: usize = 800;

/// A natural number, in `len` words from the lowest and then zeros. 4096 bits hold `10^800` times
/// the greatest power that [`past_half`] scales it by, `2^1075` or `10^324`.
struct Natural {
    words: [u64; 64],
    len: usize,
}

impl Default for Natural {
    fn default() -> Self {
        Natural { words: [0; 64], len: 0 }
    }
}

impl Natural {
    /// Multiplies by `by`, and then adds `add`.
    fn mul_add(&mut self, by: u64, mut add: u64) {
        for w in &mut self.words[..self.len] {
            (*w, add) = w.carrying_mul(by, add);
        }
        if add != 0 {
            self.words[self.len] = add;
            self.len += 1;
        }
    }

    /// Multiplies by `base^n`, or by 1 if `n` is negative.
    fn scale(&mut self, base: u64, n: i64) {
        let mut n = n.max(0) as u32;
        while n > 0 {
            let k = n.min(u64::MAX.ilog(base));
            self.mul_add(base.pow(k), 0);
            n -= k;
        }
    }
}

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

    /// Checks [`super::nearest`] against `parse`, whose slow path is right for any text shorter than
    /// 655,360 bytes.
    fn check_nearest(text: &str) {
        for text in [text, &format!("-{text}")] {
            let (single, double) = (text.parse::<f32>().unwrap(), text.parse::<f64>().unwrap());
            assert_eq!(super::nearest(text, true).to_bits(), (single as f64).to_bits(), "f32 {text}");
            assert_eq!(super::nearest(text, false).to_bits(), double.to_bits(), "f64 {text}");
        }
    }

    /// The digits from the first that is not 0, and the point, of the number halfway between two
    /// floats.
    fn halfway(x: f64, y: f64) -> (String, i32) {
        // 319 digits, a point and 1080 digits hold any float.
        let (x, y) = (format!("{x:01400.1080}"), format!("{y:01400.1080}"));
        // Half of the sum is 5 times the sum, with the point a place further left.
        let mut carry = 0;
        let mut digits = Vec::new();
        for (a, b) in x.bytes().zip(y.bytes()).rev().filter(|&(a, _)| a != b'.') {
            carry += 5 * (a - b'0' + b - b'0');
            digits.push(b'0' + carry % 10);
            carry /= 10;
        }
        digits.reverse();
        let digits = String::from_utf8(digits).unwrap();
        let first = digits.find(|c| c != '0').unwrap();
        (digits[first..].to_string(), 318 - first as i32)
    }

    #[test]
    fn nearest_to_a_number_near_halfway() {
        // The odd steps visit each exponent.
        let doubles = (1..f64::MAX.to_bits()).step_by(0xf_3a5b_79c1_d357).map(|b| (f64::from_bits(b), f64::from_bits(b + 1)));
        let singles = (1..f32::MAX.to_bits()).step_by(0x7f_1357).map(|b| (f32::from_bits(b) as f64, f32::from_bits(b + 1) as f64));
        for (x, y) in doubles.chain(singles) {
            let (digits, point) = halfway(x, y);
            check_nearest(&format!("0.{digits}e{point}"));
            check_nearest(&format!("0.{digits}1e{point}"));
            for n in [18, 19, 20, 25, 40, 300] {
                check_nearest(&format!("0.{}e{point}", &digits[..n]));
            }
        }
    }

    #[test]
    fn nearest_at_the_bounds() {
        // Halfway between the largest float and an infinity, 0 and the least float, and others near a
        // bound of `f64` or `f32`.
        for digits in [
            "17976931348623158079372897140530341507993",
            "34028235677973366163753939545814",
            "24703282292062327208299",
            "22250738585072014",
            "70064923216240853546",
            "117549435",
            "9007199254740993",
            "99999999999999999999999",
            "6391797812843790512304",
        ] {
            for n in 1..=digits.len() {
                let (first, rest) = digits[..n].split_at(1);
                for power in ["", "e308", "E+308", "e38", "e-324", "e-308", "e-46", "e-45", "e-38", "e999", "e-999"] {
                    check_nearest(&format!("{first}.{rest}{power}"));
                    check_nearest(&format!("0.000{first}{rest}{power}"));
                }
            }
        }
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
