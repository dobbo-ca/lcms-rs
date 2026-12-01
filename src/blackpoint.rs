//! Black point detection (cmssamp.c), for RGB profiles.

use crate::budget::Budget;
use crate::interp::{CLUT_INPUTS, MAX_CHANNELS};
use crate::link::{Link, PCS_TO_DEVICE, is_clut, is_intent_supported, is_v4, link, soft};
use crate::matrix::{Vec3, solve};
use crate::opt::pre_optimize;
use crate::pipeline::{Pipeline, lab_to_xyz, xyz_to_lab};
use crate::profile::{Profile, RGB};
use crate::{Error, Intent, Result};

/// `cmsPERCEPTUAL_BLACK_X`, `_Y`, `_Z`.
const PERCEPTUAL_BLACK: Vec3 = [0.00336, 0.0034731, 0.00287];

/// `cmsmin`, `cmsmax`: the second operand when the comparison is false, so NaN behaves as in C.
fn c_min(a: f64, b: f64) -> f64 {
    if a < b { a } else { b }
}

fn c_max(a: f64, b: f64) -> f64 {
    if a > b { a } else { b }
}

/// A chain without optimisation (but with the stage cleanup, which `cmsFLAGS_NOOPTIMIZE` keeps).
/// Both ends have 3 channels.
///
/// A CLUT with other than 1 or 3 inputs fails here as in C: it does not fit between the 3 channels
/// of RGB or Lab around it. (A round trip through 4 channels could; the transform that asks for it
/// uses the same output tag and is rejected for its channels.)
fn chain(links: &[(Link<'_>, Intent)], b: &Budget) -> Result<Pipeline> {
    let mut p = match link(links, false, b) {
        Err(CLUT_INPUTS) => Err(Error::Profile("channel count")),
        r => r,
    }?;
    if p.inputs != 3 || p.outputs != 3 {
        return Err(Error::Profile("channel count"));
    }
    pre_optimize(&mut p);
    Ok(p)
}

/// `CreateRoundtripXForm`: Lab to the device and back, as floats.
fn roundtrip(p: &Profile, intent: Intent, b: &Budget) -> Result<Pipeline> {
    let rel = Intent::RelativeColorimetric;
    chain(
        &[
            (Link::Lab4, rel),
            (Link::Icc(p), intent),
            (Link::Icc(p), rel),
            (Link::Lab4, rel),
        ],
        b,
    )
}

/// `cmsDoTransform` of one `TYPE_Lab_DBL` pixel.
fn eval_lab(p: &Pipeline, lab: &Vec3) -> Vec3 {
    let mut f = [0.0; MAX_CHANNELS];
    f[0] = (lab[0] / 100.0) as f32;
    f[1] = ((lab[1] + 128.0) / 255.0) as f32;
    f[2] = ((lab[2] + 128.0) / 255.0) as f32;
    let o = p.eval_float(&f);
    [
        f64::from(o[0]) * 100.0,
        f64::from(o[1]) * 255.0 - 128.0,
        f64::from(o[2]) * 255.0 - 128.0,
    ]
}

/// `BlackPointAsDarkerColorant`. `None` when it fails; its result is (0, 0, 0) then.
fn darker_colorant(p: &Profile, intent: Intent, b: &Budget) -> Result<Option<Vec3>> {
    if !is_intent_supported(p, intent) || p.space != RGB {
        return Ok(None);
    }
    let Some(lut) = soft(chain(&[(Link::Icc(p), intent), (Link::Lab2, intent)], b))? else {
        return Ok(None);
    };
    // Black is (0, 0, 0); PackLabDoubleFrom16 gives the v4 encoding.
    let w = lut.eval16(&[0; MAX_CHANNELS]);
    let l = f64::from(w[0]) / 655.35;
    let l = if l > 50.0 { 50.0 } else { l };
    Ok(Some(lab_to_xyz(&[l, 0.0, 0.0])))
}

/// The part that `cmsDetectBlackPoint` and `cmsDetectDestinationBlackPoint` share: v4 profiles with
/// the perceptual and saturation intents.
fn v4_black(p: &Profile, intent: Intent, b: &Budget) -> Result<Option<Vec3>> {
    if !is_v4(p) || !matches!(intent, Intent::Perceptual | Intent::Saturation) {
        return Ok(None);
    }
    if p.is_matrix_shaper() {
        let v = darker_colorant(p, Intent::RelativeColorimetric, b)?;
        return Ok(Some(v.unwrap_or_default()));
    }
    Ok(Some(PERCEPTUAL_BLACK))
}

/// `cmsDetectBlackPoint`.
pub(crate) fn detect(p: &Profile, intent: Intent, b: &Budget) -> Result<Vec3> {
    match v4_black(p, intent, b)? {
        Some(v) => Ok(v),
        None => Ok(darker_colorant(p, intent, b)?.unwrap_or_default()),
    }
}

/// `RootOfLeastSquaresFitQuadraticCurve`.
fn root_of_fit(x: &[f64], y: &[f64]) -> f64 {
    if x.len() < 4 {
        return 0.0;
    }
    let (mut sx, mut sx2, mut sx3, mut sx4) = (0.0, 0.0, 0.0, 0.0);
    let (mut sy, mut syx, mut syx2) = (0.0, 0.0, 0.0);
    for (&xn, &yn) in x.iter().zip(y) {
        sx += xn;
        sx2 += xn * xn;
        sx3 += xn * xn * xn;
        sx4 += xn * xn * xn * xn;
        sy += yn;
        syx += yn * xn;
        syx2 += yn * xn * xn;
    }
    let m = [[x.len() as f64, sx, sx2], [sx, sx2, sx3], [sx2, sx3, sx4]];
    let Some([c, b, a]) = solve(&m, &[sy, syx, syx2]) else {
        return 0.0;
    };
    if a.abs() < 1.0E-10 {
        return c_min(0.0, c_max(50.0, -c / b));
    }
    let d = b * b - 4.0 * a * c;
    if d <= 0.0 {
        return 0.0;
    }
    let rt = (-b + d.sqrt()) / (2.0 * a);
    c_max(0.0, c_min(50.0, rt))
}

/// `cmsDetectDestinationBlackPoint`. Where lcms2 leaves the result unset (no black point of the
/// profile as a source, or no round trip), this gives (0, 0, 0).
pub(crate) fn detect_destination(p: &Profile, intent: Intent, b: &Budget) -> Result<Vec3> {
    if let Some(v) = v4_black(p, intent, b)? {
        return Ok(v);
    }
    if !is_clut(p, &PCS_TO_DEVICE, intent) || p.space != RGB {
        return detect(p, intent, b);
    }
    let relative = intent == Intent::RelativeColorimetric;
    let initial = if relative {
        match darker_colorant(p, intent, b)? {
            Some(v) => xyz_to_lab(&v),
            None => return Ok([0.0; 3]),
        }
    } else {
        [0.0; 3]
    };
    let Some(rt) = soft(roundtrip(p, intent, b))? else {
        return Ok([0.0; 3]);
    };
    let mut in_ramp = [0.0; 256];
    let mut out_ramp = [0.0; 256];
    let ab = |v: f64| c_min(50.0, c_max(-50.0, v));
    for (l, (i, o)) in in_ramp.iter_mut().zip(&mut out_ramp).enumerate() {
        let lab = [(l as f64 * 100.0) / 255.0, ab(initial[1]), ab(initial[2])];
        *i = lab[0];
        *o = eval_lab(&rt, &lab)[0];
    }
    for l in (1..255).rev() {
        out_ramp[l] = c_min(out_ramp[l], out_ramp[l + 1]);
    }
    let (min_l, max_l) = (out_ramp[0], out_ramp[255]);
    if min_l.partial_cmp(&max_l) != Some(std::cmp::Ordering::Less) {
        return Ok([0.0; 3]);
    }
    if relative {
        let straight = in_ramp.iter().zip(&out_ramp).all(|(&i, &o): (&f64, &f64)| {
            i <= min_l + 0.2 * (max_l - min_l) || (i - o).abs() < 4.0
        });
        if straight {
            return Ok(lab_to_xyz(&initial));
        }
    }
    let (lo, hi) = if relative { (0.1, 0.5) } else { (0.03, 0.25) };
    let mut x = [0.0; 256];
    let mut y = [0.0; 256];
    let mut n = 0;
    for (&i, &o) in in_ramp.iter().zip(&out_ramp) {
        let ff = (o - min_l) / (max_l - min_l);
        if ff >= lo && ff < hi {
            x[n] = i;
            y[n] = ff;
            n += 1;
        }
    }
    if n < 3 {
        return Ok([0.0; 3]);
    }
    let l = root_of_fit(&x[..n], &y[..n]);
    let l = if l < 0.0 { 0.0 } else { l };
    Ok(lab_to_xyz(&[l, initial[1], initial[2]]))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Limits;

    #[test]
    fn srgb_black_is_zero() {
        let b = Budget::new(1 << 24);
        let p = Profile::srgb(&Limits::default()).unwrap();
        for i in [Intent::Perceptual, Intent::RelativeColorimetric] {
            for v in [
                detect(&p, i, &b).unwrap(),
                detect_destination(&p, i, &b).unwrap(),
            ] {
                assert!(v.iter().all(|v| v.abs() < 1e-9), "{v:?}");
            }
        }
    }

    #[test]
    fn fit() {
        // Roots 5 and 10; the larger one is the answer.
        let x: [f64; 20] = std::array::from_fn(|i| 20.0 + i as f64);
        let y = x.map(|x| (x - 10.0) * (x - 5.0) / 100.0);
        assert!((root_of_fit(&x, &y) - 10.0).abs() < 1e-3);
        assert_eq!(root_of_fit(&x[..3], &y[..3]), 0.0);
    }
}
