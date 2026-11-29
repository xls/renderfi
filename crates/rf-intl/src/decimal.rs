//! Exact decimal digits of a number, and rounding them the ways Intl does.

/// How to round (`roundingMode` of Intl.NumberFormat).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum RoundingMode {
    /// Toward +infinity.
    Ceil,
    /// Toward -infinity.
    Floor,
    /// Away from zero.
    Expand,
    /// Toward zero.
    Trunc,
    /// Halves toward +infinity.
    HalfCeil,
    /// Halves toward -infinity.
    HalfFloor,
    /// Halves away from zero (the default).
    #[default]
    HalfExpand,
    /// Halves toward zero.
    HalfTrunc,
    /// Halves to the even digit.
    HalfEven,
}

impl RoundingMode {
    pub const NAMES: &[(&'static str, RoundingMode)] = &[
        ("ceil", RoundingMode::Ceil),
        ("floor", RoundingMode::Floor),
        ("expand", RoundingMode::Expand),
        ("trunc", RoundingMode::Trunc),
        ("halfCeil", RoundingMode::HalfCeil),
        ("halfFloor", RoundingMode::HalfFloor),
        ("halfExpand", RoundingMode::HalfExpand),
        ("halfTrunc", RoundingMode::HalfTrunc),
        ("halfEven", RoundingMode::HalfEven),
    ];
}

/// A number that is not negative, as decimal digits: the value is
/// `0.d1 d2 d3... × 10^point`. No zeros at the start or the end of
/// `digits`; zero has no digits.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Decimal {
    pub digits: Vec<u8>,
    /// The number of digits before the point (can be 0 or negative).
    pub point: i32,
}

/// What rounding does with the part it drops.
#[derive(Clone, Copy, PartialEq)]
enum Unsigned {
    Zero,
    Infinity,
    HalfZero,
    HalfInfinity,
    HalfEven,
}

fn unsigned(mode: RoundingMode, negative: bool) -> Unsigned {
    use RoundingMode::*;
    match (mode, negative) {
        (Ceil, false) | (Floor, true) | (Expand, _) => Unsigned::Infinity,
        (Ceil, true) | (Floor, false) | (Trunc, _) => Unsigned::Zero,
        (HalfCeil, false) | (HalfFloor, true) | (HalfExpand, _) => Unsigned::HalfInfinity,
        (HalfCeil, true) | (HalfFloor, false) | (HalfTrunc, _) => Unsigned::HalfZero,
        (HalfEven, _) => Unsigned::HalfEven,
    }
}

impl Decimal {
    pub fn zero() -> Decimal {
        Decimal { digits: Vec::new(), point: 1 }
    }

    /// The shortest digits that read back as `v` (as JavaScript prints numbers). `v` must be finite.
    pub fn from_f64(v: f64) -> Decimal {
        let v = v.abs();
        if v == 0.0 || !v.is_finite() {
            return Decimal::zero();
        }
        let s = format!("{v:e}");
        let (mantissa, exp) = s.split_once('e').unwrap_or((&s, "0"));
        let exp: i32 = exp.parse().unwrap_or(0);
        let digits: Vec<u8> = mantissa.bytes().filter(u8::is_ascii_digit).map(|b| b - b'0').collect();
        let mut d = Decimal { digits, point: exp + 1 };
        d.trim();
        d
    }

    /// Read plain decimal text (`"1234.50"`, `"-0.5"`, `"1e21"`). The sign is ignored.
    pub fn parse(text: &str) -> Option<Decimal> {
        let t = text.trim().trim_start_matches(['-', '+']);
        let (m, e) = match t.find(['e', 'E']) {
            Some(i) => (&t[..i], t[i + 1..].parse::<i32>().ok()?),
            None => (t, 0),
        };
        let (int, frac) = m.split_once('.').unwrap_or((m, ""));
        if int.is_empty() && frac.is_empty() || !int.bytes().chain(frac.bytes()).all(|b| b.is_ascii_digit()) {
            return None;
        }
        let digits: Vec<u8> = int.bytes().chain(frac.bytes()).map(|b| b - b'0').collect();
        let mut d = Decimal { digits, point: int.len() as i32 + e };
        d.trim();
        Some(d)
    }

    fn trim(&mut self) {
        let lead = self.digits.iter().take_while(|&&d| d == 0).count();
        self.digits.drain(..lead);
        self.point -= lead as i32;
        while self.digits.last() == Some(&0) {
            self.digits.pop();
        }
        if self.digits.is_empty() {
            self.point = 1;
        }
    }

    pub fn is_zero(&self) -> bool {
        self.digits.is_empty()
    }

    /// Multiply by `10^n`.
    pub fn shift(&mut self, n: i32) {
        if !self.is_zero() {
            self.point += n;
        }
    }

    /// The power of ten of the first digit (`1234.5` -> 3). 0 for zero.
    pub fn magnitude(&self) -> i32 {
        if self.is_zero() { 0 } else { self.point - 1 }
    }

    /// The power of ten of the last digit (`1234.5` -> -1).
    pub fn last_power(&self) -> i32 {
        self.point - self.digits.len() as i32
    }

    /// Digits after the point.
    pub fn fraction_len(&self) -> usize {
        (-self.last_power()).max(0) as usize
    }

    /// Round so the last digit is at power `pos` or above (`pos = -2`: two
    /// digits after the point). `negative`: the sign, for the directed modes.
    pub fn round_at(&mut self, pos: i32, mode: RoundingMode, negative: bool) {
        if self.is_zero() || self.last_power() >= pos {
            return;
        }
        let keep = self.point - pos; // digits that stay
        let (first, rest_nonzero) = if keep < 0 {
            (0, true)
        } else {
            let k = keep as usize;
            (self.digits[k], self.digits[k + 1..].iter().any(|&d| d != 0))
        };
        let last_kept_odd = keep > 0 && self.digits[keep as usize - 1] % 2 == 1;
        let up = match unsigned(mode, negative) {
            Unsigned::Zero => false,
            Unsigned::Infinity => true, // (something non-zero is dropped)
            Unsigned::HalfInfinity => first >= 5,
            Unsigned::HalfZero => first > 5 || (first == 5 && rest_nonzero),
            Unsigned::HalfEven => first > 5 || (first == 5 && (rest_nonzero || last_kept_odd)),
        };
        if keep <= 0 {
            *self = if up { Decimal { digits: vec![1], point: pos + 1 } } else { Decimal::zero() };
            return;
        }
        self.digits.truncate(keep as usize);
        if up {
            let mut i = self.digits.len();
            loop {
                if i == 0 {
                    self.digits.insert(0, 1);
                    self.point += 1;
                    break;
                }
                i -= 1;
                if self.digits[i] == 9 {
                    self.digits[i] = 0;
                } else {
                    self.digits[i] += 1;
                    break;
                }
            }
        }
        self.trim();
    }

    /// Round to `n` significant digits.
    pub fn round_significant(&mut self, n: u32, mode: RoundingMode, negative: bool) {
        if !self.is_zero() {
            self.round_at(self.point - n as i32, mode, negative);
        }
    }

    /// Round to a multiple of `increment × 10^-fraction` (`roundingIncrement`).
    /// Numbers too long for 38 digits are rounded to `fraction` digits only.
    pub fn round_increment(&mut self, fraction: u32, increment: u32, mode: RoundingMode, negative: bool) {
        let pos = -(fraction as i32);
        if increment <= 1 || self.is_zero() || self.point + fraction as i32 > 36 {
            self.round_at(pos, mode, negative);
            return;
        }
        // units of 10^-fraction: the whole part and what is below
        let units_len = self.point + fraction as i32;
        let mut units: u128 = 0;
        for i in 0..units_len.max(0) {
            units = units * 10 + u128::from(*self.digits.get(i as usize).unwrap_or(&0));
        }
        let below: Vec<u8> = if units_len >= 0 { self.digits.iter().skip(units_len as usize).copied().collect() } else { self.digits.clone() };
        let below_nonzero = below.iter().any(|&d| d != 0);
        // where the rest is in the step: compare 2 × rest with the step
        let inc = u128::from(increment);
        let rem = units % inc;
        let q = units / inc;
        let exact = rem == 0 && !below_nonzero;
        // half: rest = rem + below (below < 1 unit); 2*rest vs inc
        let twice = 2 * rem;
        let (below_first, below_more) = if units_len < 0 { (0, true) } else { (below.first().copied().unwrap_or(0), below.iter().skip(1).any(|&d| d != 0)) };
        // 2*below is 0 (below = 0), 1 (below = 0.5) or between
        let cmp = if twice + 2 <= inc || (twice + 1 == inc && below_first < 5) || (twice + 1 == inc && below_first == 5 && !below_more && false) {
            std::cmp::Ordering::Less
        } else if twice == inc && !below_nonzero || (twice + 1 == inc && below_first == 5 && !below_more) {
            std::cmp::Ordering::Equal
        } else if twice < inc && twice + 1 == inc && below_first < 5 {
            std::cmp::Ordering::Less
        } else {
            std::cmp::Ordering::Greater
        };
        let up = !exact
            && match unsigned(mode, negative) {
                Unsigned::Zero => false,
                Unsigned::Infinity => true,
                Unsigned::HalfInfinity => cmp != std::cmp::Ordering::Less,
                Unsigned::HalfZero => cmp == std::cmp::Ordering::Greater,
                Unsigned::HalfEven => cmp == std::cmp::Ordering::Greater || (cmp == std::cmp::Ordering::Equal && q % 2 == 1),
            };
        let result = (q + u128::from(up)) * inc;
        let text = result.to_string();
        let mut d = Decimal { digits: text.bytes().map(|b| b - b'0').collect(), point: text.len() as i32 - fraction as i32 };
        d.trim();
        *self = d;
    }

    /// The digits before the point (at least `min_int`, zeros in front)
    /// and after it (at least `min_frac`, zeros at the end).
    pub fn to_parts(&self, min_int: usize, min_frac: usize) -> (String, String) {
        let mut int = String::new();
        let mut frac = String::new();
        if self.point > 0 {
            for i in 0..self.point as usize {
                int.push(char::from(b'0' + self.digits.get(i).copied().unwrap_or(0)));
            }
        }
        let start = self.point.max(0) as usize;
        if self.point < 0 {
            frac.push_str(&"0".repeat((-self.point) as usize));
        }
        for &d in self.digits.iter().skip(start) {
            frac.push(char::from(b'0' + d));
        }
        if self.is_zero() {
            int.clear();
            frac.clear();
        }
        while int.len() < min_int.max(1) {
            int.insert(0, '0');
        }
        while frac.len() < min_frac {
            frac.push('0');
        }
        (int, frac)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn r(v: f64, pos: i32, mode: RoundingMode) -> String {
        let mut d = Decimal::from_f64(v);
        d.round_at(pos, mode, v < 0.0);
        let (i, f) = d.to_parts(1, 0);
        if f.is_empty() { i } else { format!("{i}.{f}") }
    }

    #[test]
    fn digits_and_rounding() {
        assert_eq!(Decimal::from_f64(1234.5), Decimal { digits: vec![1, 2, 3, 4, 5], point: 4 });
        assert_eq!(Decimal::from_f64(0.0012), Decimal { digits: vec![1, 2], point: -2 });
        assert_eq!(r(1.005, -2, RoundingMode::HalfExpand), "1.01");
        assert_eq!(r(2.5, 0, RoundingMode::HalfEven), "2");
        assert_eq!(r(3.5, 0, RoundingMode::HalfEven), "4");
        assert_eq!(r(-2.5, 0, RoundingMode::HalfCeil), "2");
        assert_eq!(r(-2.5, 0, RoundingMode::HalfFloor), "3");
        assert_eq!(r(2.1, 0, RoundingMode::Ceil), "3");
        assert_eq!(r(-2.1, 0, RoundingMode::Ceil), "2");
        assert_eq!(r(2.9, 0, RoundingMode::Trunc), "2");
        assert_eq!(r(999.96, -1, RoundingMode::HalfExpand), "1000");
        assert_eq!(r(0.0004, -3, RoundingMode::HalfExpand), "0");
        assert_eq!(r(0.0004, -3, RoundingMode::Expand), "0.001");
        assert_eq!(r(0.0005, -3, RoundingMode::HalfExpand), "0.001");
        let mut d = Decimal::from_f64(1.23);
        d.round_increment(2, 5, RoundingMode::HalfExpand, false);
        assert_eq!(d.to_parts(1, 2), ("1".into(), "25".into()));
        let mut d = Decimal::from_f64(1.22);
        d.round_increment(2, 5, RoundingMode::HalfExpand, false);
        assert_eq!(d.to_parts(1, 2), ("1".into(), "20".into()));
        let mut d = Decimal::from_f64(1.225);
        d.round_increment(2, 5, RoundingMode::HalfEven, false);
        assert_eq!(d.to_parts(1, 2), ("1".into(), "20".into()));
        assert_eq!(Decimal::parse("0012.3400"), Some(Decimal { digits: vec![1, 2, 3, 4], point: 2 }));
    }
}
