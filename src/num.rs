//! The number conversions of lcms2_internal.h, cmsplugin.c and cmslut.c.

/// `_cmsQuickFloor` (the default build, without `CMS_DONT_USE_FAST_FLOOR`).
fn quick_floor(val: f64) -> i32 {
    // 2^36 * 1.5; the low half of the sum holds `val` as 15.16 fixed point.
    const MAGIC: f64 = 68_719_476_736.0 * 1.5;
    if val.is_nan() {
        // The low half of a quiet NaN that no input payload reaches is 0.
        return 0;
    }
    (((val + MAGIC).to_bits() as u32) as i32) >> 16
}

/// `_cmsQuickFloorWord`.
fn quick_floor_word(d: f64) -> u16 {
    // Wraps like the C expression, which is unsigned and then cut to 16 bits.
    (quick_floor(d - 32767.0) as u16).wrapping_add(32767)
}

/// `_cmsQuickSaturateWord`. NaN gives 32767, as in C.
#[inline]
pub(crate) fn saturate_word(d: f64) -> u16 {
    let d = d + 0.5;
    if d <= 0.0 {
        return 0;
    }
    if d >= 65535.0 {
        return 0xffff;
    }
    quick_floor_word(d)
}

/// `(int) d` for a `double`. The out-of-range and NaN cases are undefined in C; this is what the
/// hardware conversion of the target gives (`cvttsd2si`: the minimum; AArch64 `fcvtzs`: saturated,
/// NaN is 0).
pub(crate) fn c_int(d: f64) -> i32 {
    if cfg!(any(target_arch = "x86_64", target_arch = "x86")) {
        if d > -2_147_483_649.0 && d < 2_147_483_648.0 {
            d as i32
        } else {
            i32::MIN
        }
    } else {
        d as i32
    }
}

/// `FROM_8_TO_16`.
pub(crate) fn from_8_to_16(v: u8) -> u16 {
    u16::from(v) * 257
}

/// `FROM_16_TO_8`.
pub(crate) fn from_16_to_8(v: u16) -> u8 {
    // At most 65535 * 65281 + 8388608, which fits in 32 bits.
    ((u32::from(v) * 65281 + 8_388_608) >> 24) as u8
}

/// `_cmsToFixedDomain`.
pub(crate) fn to_fixed_domain(a: i32) -> i32 {
    a.wrapping_add(a.wrapping_add(0x7fff) / 0xffff)
}

/// `_cmsQuantizeVal`: node `i` of a table of `n` entries, as 16 bits.
pub(crate) fn quantize_val(i: u32, n: u32) -> u16 {
    saturate_word((f64::from(i) * 65535.0) / f64::from(n.wrapping_sub(1)))
}

/// `_cms15Fixed16toDouble`.
pub(crate) fn s15f16(v: u32) -> f64 {
    f64::from(v as i32) / 65536.0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn floor_and_saturate() {
        assert_eq!(quick_floor(0.0), 0);
        assert_eq!(quick_floor(-0.25), -1);
        assert_eq!(quick_floor(32766.999), 32766);
        assert_eq!(saturate_word(-1.0), 0);
        assert_eq!(saturate_word(f64::NEG_INFINITY), 0);
        assert_eq!(saturate_word(f64::INFINITY), 0xffff);
        assert_eq!(saturate_word(f64::NAN), 32767);
        assert_eq!(saturate_word(1e22), 0xffff);
        for v in 0..=65535u16 {
            assert_eq!(saturate_word(f64::from(v)), v);
            assert_eq!(saturate_word(f64::from(v) + 0.25), v);
        }
    }

    #[test]
    fn bytes_and_words() {
        for v in 0..=255u8 {
            assert_eq!(from_16_to_8(from_8_to_16(v)), v);
        }
        assert_eq!(from_16_to_8(0x7fff), 127);
        assert_eq!(from_16_to_8(0x8000), 128);
    }

    #[test]
    fn fixed() {
        assert_eq!(to_fixed_domain(65535 * 32), 32 << 16);
        assert_eq!(to_fixed_domain(0), 0);
        assert_eq!(s15f16(0x0001_8000), 1.5);
        assert_eq!(s15f16(0xffff_8000), -0.5);
        assert_eq!(s15f16(0x8000_0000), -32768.0);
        assert_eq!(quantize_val(32, 33), 0xffff);
    }

    #[test]
    fn int_cast() {
        assert_eq!(c_int(-3.0), -3);
        assert_eq!(c_int(2_147_483_647.0), i32::MAX);
        if cfg!(target_arch = "x86_64") {
            assert_eq!(c_int(1e22), i32::MIN);
            assert_eq!(c_int(f64::NAN), i32::MIN);
        } else {
            assert_eq!(c_int(1e22), i32::MAX);
            assert_eq!(c_int(f64::NAN), 0);
        }
        assert_eq!(c_int(-1e22), i32::MIN);
    }
}
