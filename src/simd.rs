//! SIMD kernels and their dispatch. The scalar code in `opt.rs` is the reference: the tests and a
//! fuzz target compare every tier with it. `LCMS_SIMD=scalar` turns the kernels off.

use crate::opt::{ClutEval, SECOND, Shaper};
use std::sync::OnceLock;

/// The kernels in use.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Tier {
    Scalar,
    #[cfg(target_arch = "x86_64")]
    Avx2,
    /// AVX-512F for the CLUT, AVX2 for the rest.
    #[cfg(target_arch = "x86_64")]
    Avx512,
    #[cfg(target_arch = "aarch64")]
    Neon,
}

/// The tiers of this host that have kernels, the best one last.
pub(crate) fn kernels() -> [Option<Tier>; 2] {
    #[cfg(target_arch = "x86_64")]
    {
        let avx2 = std::arch::is_x86_feature_detected!("avx2");
        let avx512 = avx2 && std::arch::is_x86_feature_detected!("avx512f");
        [avx2.then_some(Tier::Avx2), avx512.then_some(Tier::Avx512)]
    }
    #[cfg(target_arch = "aarch64")]
    {
        let neon = std::arch::is_aarch64_feature_detected!("neon");
        [None, neon.then_some(Tier::Neon)]
    }
    #[cfg(not(any(target_arch = "x86_64", target_arch = "aarch64")))]
    [None, None]
}

/// The best tier of this host.
pub(crate) fn detected() -> Tier {
    kernels()
        .into_iter()
        .flatten()
        .last()
        .unwrap_or(Tier::Scalar)
}

/// The tier of this process.
pub(crate) fn tier() -> Tier {
    static TIER: OnceLock<Tier> = OnceLock::new();
    *TIER.get_or_init(|| match std::env::var("LCMS_SIMD") {
        Ok(v) if v == "scalar" => Tier::Scalar,
        _ => detected(),
    })
}

/// Converts a row of `N`-byte pixels with a CLUT that has no curves after it. `false` if the tier
/// has no kernel; the row is unchanged then.
#[allow(unsafe_code)]
pub(crate) fn clut<const N: usize>(
    tier: Tier,
    e: &ClutEval,
    places: [usize; 3],
    row: &mut [u8],
) -> bool {
    match tier {
        Tier::Scalar => false,
        #[cfg(target_arch = "x86_64")]
        Tier::Avx2 => {
            // SAFETY: `Tier::Avx2` is made only by `kernels`, which found AVX2 on this host.
            unsafe { x86::clut::<N>(e, places, row) }
            true
        }
        #[cfg(target_arch = "x86_64")]
        Tier::Avx512 => {
            // SAFETY: `Tier::Avx512` is made only by `kernels`, which found AVX-512F on this host.
            unsafe { x86::clut_512::<N>(e, places, row) }
            true
        }
        #[cfg(target_arch = "aarch64")]
        Tier::Neon => {
            // SAFETY: `Tier::Neon` is made only by `kernels`, which found NEON on this host.
            unsafe { neon::clut::<N>(e, places, row) }
            true
        }
    }
}

/// Converts a row of `N`-byte pixels with the matrix-shaper. As [`clut`].
#[allow(unsafe_code)]
pub(crate) fn shaper<const N: usize>(
    tier: Tier,
    s: &Shaper,
    places: [usize; 3],
    row: &mut [u8],
) -> bool {
    let Some(t) = s.tables() else {
        return false;
    };
    match tier {
        Tier::Scalar => false,
        #[cfg(target_arch = "x86_64")]
        Tier::Avx2 | Tier::Avx512 => {
            // SAFETY: both are made only by `kernels`, which found AVX2 on this host.
            unsafe { x86::shaper::<N>(t, places, row) }
            true
        }
        #[cfg(target_arch = "aarch64")]
        Tier::Neon => {
            // SAFETY: `Tier::Neon` is made only by `kernels`, which found NEON on this host.
            unsafe { neon::shaper::<N>(t, places, row) }
            true
        }
    }
}

/// An output byte. The index is at most 16384, so it is in the table.
#[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
#[inline]
fn byte(t: &[u8; SECOND], i: u32) -> u8 {
    t.get(i as usize).copied().unwrap_or(0)
}

/// The four entries of a node as one word.
#[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
#[inline]
fn pack([a, b, c, d]: [u16; 4]) -> u64 {
    u64::from(a) | u64::from(b) << 16 | u64::from(c) << 32 | u64::from(d) << 48
}

#[cfg(target_arch = "x86_64")]
mod x86 {
    use super::{byte, pack};
    use crate::opt::{ClutEval, ShaperTables};
    use std::arch::x86_64::{
        __m128i, _mm_add_epi32, _mm_and_si128, _mm_cvtsi64_si128, _mm_cvtsi128_si32,
        _mm_cvtsi128_si64, _mm_extract_epi32, _mm_max_epi32, _mm_min_epi32, _mm_set_epi32,
        _mm_set1_epi32, _mm_setr_epi8, _mm_setzero_si128, _mm_shuffle_epi8, _mm_slli_epi32,
        _mm_srai_epi32, _mm_srli_epi32, _mm_sub_epi32, _mm_unpacklo_epi64, _mm256_add_epi32,
        _mm256_blend_epi32, _mm256_castsi256_si128, _mm256_cvtepu16_epi32,
        _mm256_extracti128_si256, _mm256_mullo_epi32, _mm256_set_epi64x, _mm256_set1_epi32,
        _mm512_castsi128_si512, _mm512_castsi512_si128, _mm512_castsi512_si256,
        _mm512_cvtepu16_epi32, _mm512_extracti64x4_epi64, _mm512_mullo_epi32,
        _mm512_permutexvar_epi32, _mm512_set_epi32,
    };

    #[target_feature(enable = "avx2")]
    #[inline]
    fn load(&[a, b, c, d]: &[i32; 4]) -> __m128i {
        _mm_set_epi32(d, c, b, a)
    }

    #[target_feature(enable = "avx2")]
    pub(super) fn shaper<const N: usize>(
        (first, off, second): ShaperTables<'_>,
        [r, g, b]: [usize; 3],
        row: &mut [u8],
    ) {
        let off = load(off);
        let (low, high) = (_mm_setzero_si128(), _mm_set1_epi32(16384));
        for p in row.as_chunks_mut::<N>().0 {
            let l = _mm_add_epi32(
                _mm_add_epi32(
                    load(&first[0][usize::from(p[r])]),
                    load(&first[1][usize::from(p[g])]),
                ),
                _mm_add_epi32(load(&first[2][usize::from(p[b])]), off),
            );
            let l = _mm_min_epi32(_mm_max_epi32(_mm_srai_epi32::<14>(l), low), high);
            let two = _mm_cvtsi128_si64(l) as u64;
            [p[r], p[g], p[b]] = [
                byte(second[0], two as u32),
                byte(second[1], (two >> 32) as u32),
                byte(second[2], _mm_extract_epi32::<2>(l) as u32),
            ];
        }
    }

    /// [`clut`] with the four nodes in one register.
    #[target_feature(enable = "avx512f,avx2")]
    pub(super) fn clut_512<const N: usize>(e: &ClutEval, [r, g, b]: [usize; 3], row: &mut [u8]) {
        let lanes = _mm512_set_epi32(3, 3, 3, 3, 2, 2, 2, 2, 1, 1, 1, 1, 0, 0, 0, 0);
        for p in row.as_chunks_mut::<N>().0 {
            let (n, w) = e.path([p[r], p[g], p[b]]);
            let nodes = _mm512_cvtepu16_epi32(_mm256_set_epi64x(
                pack(n[3]) as i64,
                pack(n[2]) as i64,
                pack(n[1]) as i64,
                pack(n[0]) as i64,
            ));
            let w = _mm512_permutexvar_epi32(lanes, _mm512_castsi128_si512(load(&w)));
            let sum = _mm512_mullo_epi32(nodes, w);
            let sum = _mm256_add_epi32(
                _mm512_castsi512_si256(sum),
                _mm512_extracti64x4_epi64::<1>(sum),
            );
            let rest = _mm_add_epi32(
                _mm_add_epi32(
                    _mm256_castsi256_si128(sum),
                    _mm256_extracti128_si256::<1>(sum),
                ),
                _mm_set1_epi32(0x8001),
            );
            let rest = _mm_srai_epi32::<16>(_mm_add_epi32(rest, _mm_srai_epi32::<16>(rest)));
            let v = _mm_and_si128(
                _mm_add_epi32(_mm512_castsi512_si128(nodes), rest),
                _mm_set1_epi32(0xffff),
            );
            // FROM_16_TO_8: v * 65281 + 8388608, the high byte.
            let v = _mm_add_epi32(
                _mm_sub_epi32(_mm_slli_epi32::<16>(v), _mm_slli_epi32::<8>(v)),
                _mm_add_epi32(v, _mm_set1_epi32(0x80_0000)),
            );
            let v = _mm_shuffle_epi8(
                _mm_srli_epi32::<24>(v),
                _mm_setr_epi8(0, 4, 8, 12, -1, -1, -1, -1, -1, -1, -1, -1, -1, -1, -1, -1),
            );
            let [a, c, d, _] = _mm_cvtsi128_si32(v).to_le_bytes();
            [p[r], p[g], p[b]] = [a, c, d];
        }
    }

    #[target_feature(enable = "avx2")]
    pub(super) fn clut<const N: usize>(e: &ClutEval, [r, g, b]: [usize; 3], row: &mut [u8]) {
        for p in row.as_chunks_mut::<N>().0 {
            let (n, w) = e.path([p[r], p[g], p[b]]);
            let n0 = _mm_cvtsi64_si128(pack(n[0]) as i64);
            let n1 = _mm_cvtsi64_si128(pack(n[1]) as i64);
            let n2 = _mm_cvtsi64_si128(pack(n[2]) as i64);
            let n3 = _mm_cvtsi64_si128(pack(n[3]) as i64);
            let lo = _mm256_cvtepu16_epi32(_mm_unpacklo_epi64(n0, n1));
            let hi = _mm256_cvtepu16_epi32(_mm_unpacklo_epi64(n2, n3));
            let (w0, w1) = (_mm256_set1_epi32(w[0]), _mm256_set1_epi32(w[1]));
            let (w2, w3) = (_mm256_set1_epi32(w[2]), _mm256_set1_epi32(w[3]));
            let sum = _mm256_add_epi32(
                _mm256_mullo_epi32(lo, _mm256_blend_epi32::<0xf0>(w0, w1)),
                _mm256_mullo_epi32(hi, _mm256_blend_epi32::<0xf0>(w2, w3)),
            );
            let rest = _mm_add_epi32(
                _mm_add_epi32(
                    _mm256_castsi256_si128(sum),
                    _mm256_extracti128_si256::<1>(sum),
                ),
                _mm_set1_epi32(0x8001),
            );
            let rest = _mm_srai_epi32::<16>(_mm_add_epi32(rest, _mm_srai_epi32::<16>(rest)));
            let v = _mm_and_si128(
                _mm_add_epi32(_mm256_castsi256_si128(lo), rest),
                _mm_set1_epi32(0xffff),
            );
            // FROM_16_TO_8: v * 65281 + 8388608, the high byte.
            let v = _mm_add_epi32(
                _mm_sub_epi32(_mm_slli_epi32::<16>(v), _mm_slli_epi32::<8>(v)),
                _mm_add_epi32(v, _mm_set1_epi32(0x80_0000)),
            );
            let v = _mm_shuffle_epi8(
                _mm_srli_epi32::<24>(v),
                _mm_setr_epi8(0, 4, 8, 12, -1, -1, -1, -1, -1, -1, -1, -1, -1, -1, -1, -1),
            );
            let [a, c, d, _] = _mm_cvtsi128_si32(v).to_le_bytes();
            [p[r], p[g], p[b]] = [a, c, d];
        }
    }
}

#[cfg(target_arch = "aarch64")]
mod neon {
    use super::{byte, pack};
    use crate::opt::{ClutEval, ShaperTables};
    use std::arch::aarch64::{
        int32x4_t, vaddq_s32, vaddq_u32, vandq_u32, vcombine_u64, vcreate_u16, vcreate_u64,
        vdupq_n_s32, vdupq_n_u32, vgetq_lane_u8, vgetq_lane_u32, vgetq_lane_u64, vmaxq_s32,
        vminq_s32, vmlaq_n_s32, vmovl_u16, vmulq_n_s32, vreinterpretq_s32_u32,
        vreinterpretq_s32_u64, vreinterpretq_u8_u32, vreinterpretq_u32_s32, vreinterpretq_u64_s32,
        vshlq_n_u32, vshrq_n_s32, vsraq_n_s32, vsubq_u32,
    };

    #[target_feature(enable = "neon")]
    #[inline]
    fn load(&[a, b, c, d]: &[i32; 4]) -> int32x4_t {
        let two = |x: i32, y: i32| u64::from(x as u32) | u64::from(y as u32) << 32;
        vreinterpretq_s32_u64(vcombine_u64(vcreate_u64(two(a, b)), vcreate_u64(two(c, d))))
    }

    #[target_feature(enable = "neon")]
    pub(super) fn shaper<const N: usize>(
        (first, off, second): ShaperTables<'_>,
        [r, g, b]: [usize; 3],
        row: &mut [u8],
    ) {
        let off = load(off);
        let (low, high) = (vdupq_n_s32(0), vdupq_n_s32(16384));
        for p in row.as_chunks_mut::<N>().0 {
            let l = vaddq_s32(
                vaddq_s32(
                    load(&first[0][usize::from(p[r])]),
                    load(&first[1][usize::from(p[g])]),
                ),
                vaddq_s32(load(&first[2][usize::from(p[b])]), off),
            );
            let l = vminq_s32(vmaxq_s32(vshrq_n_s32::<14>(l), low), high);
            let two = vgetq_lane_u64::<0>(vreinterpretq_u64_s32(l));
            [p[r], p[g], p[b]] = [
                byte(second[0], two as u32),
                byte(second[1], (two >> 32) as u32),
                byte(second[2], vgetq_lane_u32::<2>(vreinterpretq_u32_s32(l))),
            ];
        }
    }

    #[target_feature(enable = "neon")]
    pub(super) fn clut<const N: usize>(e: &ClutEval, [r, g, b]: [usize; 3], row: &mut [u8]) {
        for p in row.as_chunks_mut::<N>().0 {
            let (n, [w0, w1, w2, w3]) = e.path([p[r], p[g], p[b]]);
            let n0 = vreinterpretq_s32_u32(vmovl_u16(vcreate_u16(pack(n[0]))));
            let n1 = vreinterpretq_s32_u32(vmovl_u16(vcreate_u16(pack(n[1]))));
            let n2 = vreinterpretq_s32_u32(vmovl_u16(vcreate_u16(pack(n[2]))));
            let n3 = vreinterpretq_s32_u32(vmovl_u16(vcreate_u16(pack(n[3]))));
            let rest = vmulq_n_s32(n0, w0);
            let rest = vmlaq_n_s32(rest, n1, w1);
            let rest = vmlaq_n_s32(rest, n2, w2);
            let rest = vmlaq_n_s32(rest, n3, w3);
            let rest = vaddq_s32(rest, vdupq_n_s32(0x8001));
            let rest = vshrq_n_s32::<16>(vsraq_n_s32::<16>(rest, rest));
            let v = vreinterpretq_u32_s32(vaddq_s32(n0, rest));
            let v = vandq_u32(v, vdupq_n_u32(0xffff));
            // FROM_16_TO_8: v * 65281 + 8388608, the high byte.
            let v = vaddq_u32(
                vsubq_u32(vshlq_n_u32::<16>(v), vshlq_n_u32::<8>(v)),
                vaddq_u32(v, vdupq_n_u32(0x80_0000)),
            );
            let v = vreinterpretq_u8_u32(v);
            [p[r], p[g], p[b]] = [
                vgetq_lane_u8::<3>(v),
                vgetq_lane_u8::<7>(v),
                vgetq_lane_u8::<11>(v),
            ];
        }
    }
}

#[cfg(test)]
mod tests {
    /// Says which kernels this host has. CI sets LCMS_SIMD=avx512 where AVX-512 must be there.
    #[test]
    fn kernels_of_this_host() {
        let k = super::kernels();
        println!("kernels of this host: {k:?}");
        if std::env::var("LCMS_SIMD").is_ok_and(|v| v == "avx512") {
            assert_eq!(
                format!("{:?}", super::detected()),
                "Avx512",
                "LCMS_SIMD=avx512, but the host has {k:?}"
            );
        }
    }
}
