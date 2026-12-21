//! 与 Python 行为一致的小工具：浮点 repr / 格式化 / round、取模、Mersenne Twister
//! （random.Random，同一种子得到同一序列）、urlencode。命令行输出与 --seed 依赖这些规则。

use std::fmt::Write as _;

// ------------------------------------------------------------------
// 浮点数
// ------------------------------------------------------------------

/// Python 的 `x % y`（浮点）：结果与除数同号，0 结果带除数的符号。
pub fn fmod(x: f64, y: f64) -> f64 {
    let mut m = x % y;
    if m != 0.0 {
        if (y < 0.0) != (m < 0.0) {
            m += y;
        }
    } else {
        m = 0.0f64.copysign(y);
    }
    m
}

/// `repr(float)`：最短往返表示，指数在 [-4, 16) 之外用科学计数法（e+XX / e-XX）。
pub fn repr(x: f64) -> String {
    if x.is_nan() {
        return "nan".into();
    }
    if x.is_infinite() {
        return if x > 0.0 { "inf".into() } else { "-inf".into() };
    }
    // Rust 的 {:e} 给出最短往返的有效数字，例如 "-1.2345e4"、"0e0"
    let s = format!("{:e}", x);
    let (mant, exp) = s.split_once('e').unwrap();
    let exp: i32 = exp.parse().unwrap();
    let neg = mant.starts_with('-');
    let digits: String = mant.chars().filter(|c| c.is_ascii_digit()).collect();
    let mut out = String::new();
    if neg {
        out.push('-');
    }
    if x == 0.0 {
        out.push_str("0.0");
        return out;
    }
    if (-4..16).contains(&exp) {
        let nd = digits.len() as i32;
        if exp < 0 {
            out.push_str("0.");
            for _ in 0..(-exp - 1) {
                out.push('0');
            }
            out.push_str(&digits);
        } else if exp + 1 >= nd {
            out.push_str(&digits);
            for _ in 0..(exp + 1 - nd) {
                out.push('0');
            }
            out.push_str(".0");
        } else {
            out.push_str(&digits[..(exp + 1) as usize]);
            out.push('.');
            out.push_str(&digits[(exp + 1) as usize..]);
        }
    } else {
        out.push_str(&digits[..1]);
        if digits.len() > 1 {
            out.push('.');
            out.push_str(&digits[1..]);
        }
        let _ = write!(out, "e{}{:02}", if exp < 0 { '-' } else { '+' }, exp.abs());
    }
    out
}

/// `f"{x:.{prec}f}"`：对精确二进制值做正确舍入（逢半取偶），与 CPython 一致。
pub fn fixed(x: f64, prec: usize) -> String {
    if x.is_nan() {
        return "nan".into();
    }
    if x.is_infinite() {
        return if x > 0.0 { "inf".into() } else { "-inf".into() };
    }
    format!("{:.*}", prec, x)
}

/// `round(x, n)`（n ≥ 0）：先按十进制正确舍入，再取最近的 double。
pub fn round_to(x: f64, n: usize) -> f64 {
    if !x.is_finite() || x == 0.0 {
        return x;
    }
    fixed(x, n).parse().unwrap()
}

/// `round(x)`（不带位数）：逢半取偶，返回整数。
pub fn round_int(x: f64) -> i64 {
    x.round_ties_even() as i64
}

/// `math.hypot(x, y)`
#[inline]
pub fn hypot(x: f64, y: f64) -> f64 {
    x.hypot(y)
}

/// `math.dist(p, q)`（二维）
#[inline]
pub fn dist(p: (f64, f64), q: (f64, f64)) -> f64 {
    (p.0 - q.0).hypot(p.1 - q.1)
}

// ------------------------------------------------------------------
// urllib.parse.urlencode（quote_plus）
// ------------------------------------------------------------------

pub fn quote_plus(s: &str) -> String {
    let mut out = String::with_capacity(s.len() * 3);
    for &b in s.as_bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'_' | b'.' | b'-' | b'~' => out.push(b as char),
            b' ' => out.push('+'),
            _ => {
                let _ = write!(out, "%{:02X}", b);
            }
        }
    }
    out
}

pub fn urlencode(pairs: &[(&str, String)]) -> String {
    pairs
        .iter()
        .map(|(k, v)| format!("{}={}", quote_plus(k), quote_plus(v)))
        .collect::<Vec<_>>()
        .join("&")
}

// ------------------------------------------------------------------
// random.Random（MT19937）
// ------------------------------------------------------------------

/// `random.Random`：与 CPython 同一种子得到同一序列。
#[derive(Clone)]
pub struct Random {
    mt: Box<[u32; 624]>,
    idx: usize,
}

impl Random {
    /// `random.Random(seed)`；`None` 时用系统随机源。
    pub fn new(seed: Option<i128>) -> Self {
        let key: Vec<u32> = match seed {
            Some(s) => {
                let mut n = s.unsigned_abs();
                let mut k = Vec::new();
                if n == 0 {
                    k.push(0);
                }
                while n > 0 {
                    k.push((n & 0xffff_ffff) as u32);
                    n >>= 32;
                }
                k
            }
            None => os_entropy(624),
        };
        let mut r = Random { mt: Box::new([0u32; 624]), idx: 625 };
        r.init_by_array(&key);
        r
    }

    fn init_genrand(&mut self, s: u32) {
        self.mt[0] = s;
        for i in 1..624 {
            self.mt[i] = 1812433253u32
                .wrapping_mul(self.mt[i - 1] ^ (self.mt[i - 1] >> 30))
                .wrapping_add(i as u32);
        }
        self.idx = 624;
    }

    fn init_by_array(&mut self, key: &[u32]) {
        self.init_genrand(19650218);
        let n = 624usize;
        let (mut i, mut j) = (1usize, 0usize);
        let klen = key.len().max(1);
        let mut k = n.max(klen);
        while k > 0 {
            self.mt[i] = (self.mt[i] ^ (self.mt[i - 1] ^ (self.mt[i - 1] >> 30)).wrapping_mul(1664525))
                .wrapping_add(*key.get(j).unwrap_or(&0))
                .wrapping_add(j as u32);
            i += 1;
            j += 1;
            if i >= n {
                self.mt[0] = self.mt[n - 1];
                i = 1;
            }
            if j >= klen {
                j = 0;
            }
            k -= 1;
        }
        k = n - 1;
        while k > 0 {
            self.mt[i] = (self.mt[i] ^ (self.mt[i - 1] ^ (self.mt[i - 1] >> 30)).wrapping_mul(1566083941))
                .wrapping_sub(i as u32);
            i += 1;
            if i >= n {
                self.mt[0] = self.mt[n - 1];
                i = 1;
            }
            k -= 1;
        }
        self.mt[0] = 0x8000_0000;
    }

    fn genrand(&mut self) -> u32 {
        const UPPER: u32 = 0x8000_0000;
        const LOWER: u32 = 0x7fff_ffff;
        const MATRIX_A: u32 = 0x9908_b0df;
        if self.idx >= 624 {
            for kk in 0..624 {
                let y = (self.mt[kk] & UPPER) | (self.mt[(kk + 1) % 624] & LOWER);
                let mut v = self.mt[(kk + 397) % 624] ^ (y >> 1);
                if y & 1 != 0 {
                    v ^= MATRIX_A;
                }
                self.mt[kk] = v;
            }
            self.idx = 0;
        }
        let mut y = self.mt[self.idx];
        self.idx += 1;
        y ^= y >> 11;
        y ^= (y << 7) & 0x9d2c_5680;
        y ^= (y << 15) & 0xefc6_0000;
        y ^= y >> 18;
        y
    }

    /// `random()`：[0, 1) 的 53 位浮点。
    pub fn random(&mut self) -> f64 {
        let a = (self.genrand() >> 5) as f64;
        let b = (self.genrand() >> 6) as f64;
        (a * 67108864.0 + b) * (1.0 / 9007199254740992.0)
    }

    /// `uniform(a, b)`
    pub fn uniform(&mut self, a: f64, b: f64) -> f64 {
        a + (b - a) * self.random()
    }
}

/// 系统随机源（std 的 RandomState 由操作系统随机数初始化），不额外引入依赖。
fn os_entropy(words: usize) -> Vec<u32> {
    use std::collections::hash_map::RandomState;
    use std::hash::{BuildHasher, Hasher};
    let mut out = Vec::with_capacity(words);
    let t = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let mut i = 0u64;
    while out.len() < words {
        let mut h = RandomState::new().build_hasher();
        h.write_u64(i);
        h.write_u128(t);
        let v = h.finish();
        out.push(v as u32);
        out.push((v >> 32) as u32);
        i += 1;
    }
    out.truncate(words);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repr_basic() {
        assert_eq!(repr(1600.0), "1600.0");
        assert_eq!(repr(0.1), "0.1");
        assert_eq!(repr(1e16), "1e+16");
        assert_eq!(repr(1.5e-5), "1.5e-05");
        assert_eq!(repr(0.0001), "0.0001");
        assert_eq!(repr(-0.0), "-0.0");
        assert_eq!(repr(123456789012345.6), "123456789012345.6");
        assert_eq!(repr(1234567890123456.7), "1234567890123456.8");
        assert_eq!(repr(12345678901234567.0), "1.2345678901234568e+16");
    }

    #[test]
    fn mt_matches_python() {
        // python3 -c "import random;r=random.Random(1);print([r.random() for _ in range(3)])"
        let mut r = Random::new(Some(1));
        assert_eq!(repr(r.random()), "0.13436424411240122");
        assert_eq!(repr(r.random()), "0.8474337369372327");
        assert_eq!(repr(r.random()), "0.763774618976614");
    }

    #[test]
    fn fmod_python() {
        assert_eq!(fmod(-1.0, 360.0), 359.0);
        assert_eq!(fmod(-0.0, 360.0).to_bits(), 0.0f64.to_bits());
        assert_eq!(fmod(370.0, 360.0), 10.0);
    }
}
