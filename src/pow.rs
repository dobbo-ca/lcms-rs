//! `pow`, ported from musl 1.2.5 (Copyright (c) 2018 Arm Limited, MIT; see NOTICE): the variant
//! without fused multiply-add.
//!
//! The C library uses the `pow` of the host libm, and libms differ in the last bit. This one is
//! plain IEEE arithmetic, so the same profile gives the same tables on every host. The error is at
//! most 0.54 ULP, and glibc has the same algorithm. The tables in `pow/` are the table lines of
//! musl's pow_data.c and exp_data.c, unchanged, read at compile time.

/// Reads `0x1.6ap+0` at `*at` and moves past it.
const fn hex_float(s: &[u8], at: &mut usize) -> f64 {
    let mut i = *at;
    let neg = s[i] == b'-';
    if neg {
        i += 1;
    }
    assert!(s[i] == b'0' && s[i + 1] == b'x' && s[i + 3] == b'.');
    // The lead digit is 1, or 0 for the value 0.
    let lead = hex_digit(s[i + 2]);
    assert!(lead <= 1);
    i += 4;
    let mut mant = 0u64;
    let mut digits = 0;
    while s[i] != b'p' {
        mant = mant << 4 | hex_digit(s[i]);
        digits += 1;
        i += 1;
    }
    assert!(digits <= 13);
    mant <<= 4 * (13 - digits);
    i += 1;
    let eneg = s[i] == b'-';
    i += 1; // the sign is always there
    let mut e = 0i64;
    while i < s.len() && s[i].is_ascii_digit() {
        e = e * 10 + (s[i] - b'0') as i64;
        i += 1;
    }
    if eneg {
        e = -e;
    }
    *at = i;
    if lead == 0 {
        assert!(mant == 0);
        return 0.0;
    }
    f64::from_bits((neg as u64) << 63 | ((e + 1023) as u64) << 52 | mant)
}

const fn hex_digit(c: u8) -> u64 {
    assert!(c.is_ascii_hexdigit() && !c.is_ascii_uppercase());
    if c <= b'9' {
        (c - b'0') as u64
    } else {
        (c - b'a') as u64 + 10
    }
}

/// `invc`, `logc`, `logctail` per line of pow_log.txt.
const fn log_table() -> [[f64; 3]; 128] {
    let s = include_bytes!("pow/pow_log.txt");
    let mut t = [[0.0; 3]; 128];
    let mut at = 0;
    let mut i = 0;
    while i < 128 {
        assert!(s[at] == b'A' && s[at + 1] == b'(');
        at += 2;
        let mut k = 0;
        while k < 3 {
            t[i][k] = hex_float(s, &mut at);
            if k < 2 {
                assert!(s[at] == b',' && s[at + 1] == b' ');
                at += 2;
            }
            k += 1;
        }
        assert!(s[at] == b')' && s[at + 1] == b'\n');
        at += 2;
        i += 1;
    }
    assert!(at == s.len());
    t
}

/// `asuint64(T)` and `asuint64(H) - (k << 52)/N` per line of exp.txt.
const fn exp_table() -> [[u64; 2]; 128] {
    let s = include_bytes!("pow/exp.txt");
    let mut t = [[0; 2]; 128];
    let mut at = 0;
    let mut i = 0;
    while i < 128 {
        let mut k = 0;
        while k < 2 {
            assert!(s[at] == b'0' && s[at + 1] == b'x');
            at += 2;
            let mut v = 0;
            while s[at] != b',' {
                v = v << 4 | hex_digit(s[at]);
                at += 1;
            }
            t[i][k] = v;
            assert!(s[at + 1] == if k == 0 { b' ' } else { b'\n' });
            at += 2;
            k += 1;
        }
        i += 1;
    }
    assert!(at == s.len());
    t
}

static LOG_TAB: [[f64; 3]; 128] = log_table();
static EXP_TAB: [[u64; 2]; 128] = exp_table();

const fn h(s: &[u8]) -> f64 {
    let mut at = 0;
    let v = hex_float(s, &mut at);
    assert!(at == s.len());
    v
}

const LN2HI: f64 = h(b"0x1.62e42fefa3800p-1");
const LN2LO: f64 = h(b"0x1.ef35793c76730p-45");
const A: [f64; 7] = [
    -0.5,
    h(b"0x1.555555555556p-2") * -2.0,
    h(b"-0x1.0000000000006p-2") * -2.0,
    h(b"0x1.999999959554ep-3") * 4.0,
    h(b"-0x1.555555529a47ap-3") * 4.0,
    h(b"0x1.2495b9b4845e9p-3") * -8.0,
    h(b"-0x1.0002b8b263fc3p-3") * -8.0,
];
const OFF: u64 = 0x3fe6_9555_0000_0000;
const INV_LN2_N: f64 = h(b"0x1.71547652b82fep+0") * 128.0;
const NEG_LN2_HI_N: f64 = h(b"-0x1.62e42fefa0000p-8");
const NEG_LN2_LO_N: f64 = h(b"-0x1.cf79abc9e3b3ap-47");
const SHIFT: f64 = 6_755_399_441_055_744.0; // 0x1.8p52
const C2: f64 = h(b"0x1.ffffffffffdbdp-2");
const C3: f64 = h(b"0x1.555555555543cp-3");
const C4: f64 = h(b"0x1.55555cf172b91p-5");
const C5: f64 = h(b"0x1.1111167a4d017p-7");
const SIGN_BIAS: u32 = 0x800 << 7;

fn top12(x: f64) -> u32 {
    (x.to_bits() >> 52) as u32
}

/// `log(x)` as `(y, tail)`; `ix` are the bits of `x`.
#[inline]
fn log_inline(ix: u64) -> (f64, f64) {
    let tmp = ix.wrapping_sub(OFF);
    let [invc, logc, logctail] = LOG_TAB[(tmp >> 45) as usize % 128];
    let k = (tmp as i64) >> 52;
    let iz = ix.wrapping_sub(tmp & (0xfffu64 << 52));
    let z = f64::from_bits(iz);
    let kd = k as f64;
    let zhi = f64::from_bits(iz.wrapping_add(1 << 31) & (u64::MAX << 32));
    let zlo = z - zhi;
    let rhi = zhi * invc - 1.0;
    let rlo = zlo * invc;
    let r = rhi + rlo;
    let t1 = kd * LN2HI + logc;
    let t2 = t1 + r;
    let lo1 = kd * LN2LO + logctail;
    let lo2 = t1 - t2 + r;
    let ar = A[0] * r;
    let ar2 = r * ar;
    let ar3 = r * ar2;
    let arhi = A[0] * rhi;
    let arhi2 = rhi * arhi;
    let hi = t2 + arhi2;
    let lo3 = rlo * (ar + arhi);
    let lo4 = t2 - hi + arhi2;
    let p = ar3 * (A[1] + r * A[2] + ar2 * (A[3] + r * A[4] + ar2 * (A[5] + r * A[6])));
    let lo = lo1 + lo2 + lo3 + lo4 + p;
    let y = hi + lo;
    (y, hi - y + lo)
}

/// The result may over- or underflow.
#[cold]
fn special_case(tmp: f64, sbits: u64, ki: u64) -> f64 {
    if ki & 0x8000_0000 == 0 {
        let scale = f64::from_bits(sbits.wrapping_sub(1009 << 52));
        return f64::from_bits((1009 + 1023) << 52) * (scale + scale * tmp);
    }
    let sbits = sbits.wrapping_add(1022 << 52);
    let scale = f64::from_bits(sbits);
    let mut y = scale + scale * tmp;
    if y.abs() < 1.0 {
        let one = if y < 0.0 { -1.0 } else { 1.0 };
        let lo = scale - y + scale * tmp;
        let hi = one + y;
        let lo = one - hi + y + lo;
        y = (hi + lo) - one;
        if y == 0.0 {
            y = f64::from_bits(sbits & 0x8000_0000_0000_0000);
        }
    }
    f64::MIN_POSITIVE * y
}

/// `±exp(x + xtail)`.
#[inline]
fn exp_inline(x: f64, xtail: f64, sign_bias: u32) -> f64 {
    const LOW: u32 = 0x3ff - 54;
    const HIGH: u32 = 0x3ff + 9;
    let mut abstop = top12(x) & 0x7ff;
    if abstop.wrapping_sub(LOW) >= HIGH - LOW {
        if abstop.wrapping_sub(LOW) >= 0x8000_0000 {
            let one = 1.0 + x;
            return if sign_bias != 0 { -one } else { one };
        }
        if abstop >= 0x3ff + 10 {
            let v = if x.is_sign_negative() {
                0.0
            } else {
                f64::INFINITY
            };
            return if sign_bias != 0 { -v } else { v };
        }
        abstop = 0;
    }
    let z = INV_LN2_N * x;
    let kd = z + SHIFT;
    let ki = kd.to_bits();
    let kd = kd - SHIFT;
    let r = x + kd * NEG_LN2_HI_N + kd * NEG_LN2_LO_N;
    let r = r + xtail;
    let [t, hbits] = EXP_TAB[ki as usize % 128];
    let top = ki.wrapping_add(u64::from(sign_bias)) << 45;
    let tail = f64::from_bits(t);
    let sbits = hbits.wrapping_add(top);
    let r2 = r * r;
    let tmp = tail + r + r2 * (C2 + r * C3) + r2 * r2 * (C4 + r * C5);
    if abstop == 0 {
        return special_case(tmp, sbits, ki);
    }
    let scale = f64::from_bits(sbits);
    scale + scale * tmp
}

/// 0: not an integer, 1: odd, 2: even.
fn check_int(iy: u64) -> u32 {
    let e = (iy >> 52 & 0x7ff) as u32;
    if e < 0x3ff {
        return 0;
    }
    if e > 0x3ff + 52 {
        return 2;
    }
    let bit = 1u64 << (0x3ff + 52 - e);
    if iy & (bit - 1) != 0 {
        0
    } else if iy & bit != 0 {
        1
    } else {
        2
    }
}

fn zero_inf_nan(i: u64) -> bool {
    const INF2: u64 = 0xffe0_0000_0000_0000;
    i.wrapping_mul(2).wrapping_sub(1) >= INF2 - 1
}

/// `pow(x, y)`.
#[inline]
pub(crate) fn pow(x: f64, y: f64) -> f64 {
    const ONE: u64 = 1f64.to_bits();
    const INF: u64 = f64::INFINITY.to_bits();
    let mut sign_bias = 0;
    let mut ix = x.to_bits();
    let iy = y.to_bits();
    let mut topx = top12(x);
    let topy = top12(y);
    let wild_y = (topy & 0x7ff).wrapping_sub(0x3be) >= 0x43e - 0x3be;
    if topx.wrapping_sub(1) >= 0x7ff - 1 || wild_y {
        if zero_inf_nan(iy) {
            if iy << 1 == 0 || ix == ONE {
                return 1.0;
            }
            if ix << 1 > INF << 1 || iy << 1 > INF << 1 {
                return x + y;
            }
            if ix << 1 == ONE << 1 {
                return 1.0;
            }
            if (ix << 1 < ONE << 1) == (iy >> 63 == 0) {
                return 0.0;
            }
            return y * y;
        }
        if zero_inf_nan(ix) {
            let mut x2 = x * x;
            if ix >> 63 != 0 && check_int(iy) == 1 {
                x2 = -x2;
            }
            return if iy >> 63 != 0 { 1.0 / x2 } else { x2 };
        }
        if ix >> 63 != 0 {
            match check_int(iy) {
                0 => return f64::NAN,
                1 => sign_bias = SIGN_BIAS,
                _ => {}
            }
            ix &= 0x7fff_ffff_ffff_ffff;
            topx &= 0x7ff;
        }
        if wild_y {
            if ix == ONE {
                return 1.0;
            }
            if (topy & 0x7ff) < 0x3be {
                return if ix > ONE { 1.0 + y } else { 1.0 - y };
            }
            return if (ix > ONE) == (topy < 0x800) {
                f64::INFINITY
            } else {
                0.0
            };
        }
        if topx == 0 {
            // Normalise a subnormal x.
            ix = (x * 4_503_599_627_370_496.0).to_bits() & 0x7fff_ffff_ffff_ffff;
            ix = ix.wrapping_sub(52 << 52);
        }
    }
    let (hi, lo) = log_inline(ix);
    let yhi = f64::from_bits(iy & (u64::MAX << 27));
    let ylo = y - yhi;
    let lhi = f64::from_bits(hi.to_bits() & (u64::MAX << 27));
    let llo = hi - lhi + lo;
    let ehi = yhi * lhi;
    let elo = ylo * lhi + y * llo;
    exp_inline(ehi, elo, sign_bias)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_and_special() {
        for v in [0.0, 0.25, 1.0, 3.5, 1e-310, 1e300] {
            assert_eq!(pow(v, 1.0), v);
            assert_eq!(pow(v, 0.0), 1.0);
            assert_eq!(pow(1.0, v), 1.0);
        }
        assert_eq!(pow(0.25, 0.5), 0.5);
        assert_eq!(pow(3.0, 2.0), 9.0);
        assert_eq!(pow(-2.0, 3.0), -8.0);
        assert!(pow(-2.0, 0.5).is_nan());
        assert_eq!(pow(0.0, -1.0), f64::INFINITY);
        assert_eq!(pow(0.0, 2.2), 0.0);
        assert_eq!(pow(2.0, 2000.0), f64::INFINITY);
        assert_eq!(pow(2.0, -2000.0), 0.0);
        assert_eq!(pow(f64::INFINITY, -1.0), 0.0);
        assert_eq!(pow(0.5, f64::INFINITY), 0.0);
        assert_eq!(pow(0.5, f64::NEG_INFINITY), f64::INFINITY);
        assert!(pow(f64::NAN, 2.0).is_nan());
        assert_eq!(pow(2.0, -1074.0), f64::from_bits(1));
    }

    /// Against the host libm: never more than 1 ULP apart on the domain that colour tables use.
    #[test]
    fn close_to_host() {
        let mut differ = 0u32;
        let mut n = 0u32;
        for y in [
            1.0 / 3.0,
            1.8,
            1.0 / 1.8,
            2.2,
            2.19921875,
            1.0 / 2.4,
            2.4,
            0.45,
            5.0,
            0.01,
        ] {
            for i in 0..=4095u32 {
                for s in [1.0, 1.0 / 1.055, 3.0] {
                    let x = f64::from(i) / 4095.0 * s;
                    let (a, b) = (pow(x, y), x.powf(y));
                    let d = (a.to_bits() as i64 - b.to_bits() as i64).abs();
                    assert!(d <= 1, "{x} {y}: {a} {b}");
                    differ += u32::from(d != 0);
                    n += 1;
                }
            }
        }
        println!("{differ} of {n} differ from the host pow by 1 ULP");
        assert!(differ < n / 20);
    }
}
