//! cmsmtrx.c, and the parts of cmswtpnt.c that build the sRGB colorants. The operand order is the
//! upstream one, because it decides the last bit.

pub(crate) type Vec3 = [f64; 3];
pub(crate) type Mat3 = [[f64; 3]; 3];

pub(crate) const IDENTITY: Mat3 = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];

/// `cmsD50_XYZ`.
pub(crate) const D50: Vec3 = [0.9642, 1.0, 0.8249];

/// `MATRIX_DET_TOLERANCE`.
pub(crate) const DET_TOLERANCE: f64 = 0.0001;

/// `_cmsMAT3isIdentity`.
pub(crate) fn is_identity(m: &Mat3) -> bool {
    near(m, 1.0 / 65535.0)
}

/// `isFloatMatrixIdentity` of cmsopt.c; its tolerance is a `float` constant.
pub(crate) fn is_float_identity(m: &Mat3) -> bool {
    near(m, f64::from(0.00001f32))
}

fn near(m: &Mat3, tolerance: f64) -> bool {
    m.iter()
        .flatten()
        .zip(IDENTITY.iter().flatten())
        .all(|(&a, &b)| (b - a).abs() < tolerance)
}

/// `_cmsMAT3per`: `a * b`.
pub(crate) fn per(a: &Mat3, b: &Mat3) -> Mat3 {
    let mut r = [[0.0; 3]; 3];
    for (i, row) in r.iter_mut().enumerate() {
        for (j, v) in row.iter_mut().enumerate() {
            *v = a[i][0] * b[0][j] + a[i][1] * b[1][j] + a[i][2] * b[2][j];
        }
    }
    r
}

/// `_cmsMAT3inverse`.
pub(crate) fn inverse(a: &Mat3) -> Option<Mat3> {
    let c0 = a[1][1] * a[2][2] - a[1][2] * a[2][1];
    let c1 = -a[1][0] * a[2][2] + a[1][2] * a[2][0];
    let c2 = a[1][0] * a[2][1] - a[1][1] * a[2][0];
    let det = a[0][0] * c0 + a[0][1] * c1 + a[0][2] * c2;
    if det.abs() < DET_TOLERANCE {
        return None;
    }
    Some([
        [
            c0 / det,
            (a[0][2] * a[2][1] - a[0][1] * a[2][2]) / det,
            (a[0][1] * a[1][2] - a[0][2] * a[1][1]) / det,
        ],
        [
            c1 / det,
            (a[0][0] * a[2][2] - a[0][2] * a[2][0]) / det,
            (a[0][2] * a[1][0] - a[0][0] * a[1][2]) / det,
        ],
        [
            c2 / det,
            (a[0][1] * a[2][0] - a[0][0] * a[2][1]) / det,
            (a[0][0] * a[1][1] - a[0][1] * a[1][0]) / det,
        ],
    ])
}

/// `_cmsMAT3eval`.
pub(crate) fn eval(a: &Mat3, v: &Vec3) -> Vec3 {
    a.map(|r| r[0] * v[0] + r[1] * v[1] + r[2] * v[2])
}

/// `_cmsMAT3solve`.
pub(crate) fn solve(a: &Mat3, b: &Vec3) -> Option<Vec3> {
    Some(eval(&inverse(a)?, b))
}

/// `cmsxyY2XYZ` with `Y` = 1.
fn white_xyz(x: f64, y: f64) -> Vec3 {
    [(x / y) * 1.0, 1.0, ((1.0 - x - y) / y) * 1.0]
}

/// `_cmsAdaptationMatrix` with the Bradford cone matrix.
fn adaptation(from: &Vec3, to: &Vec3) -> Option<Mat3> {
    let chad: Mat3 = [
        [0.8951, 0.2664, -0.1614],
        [-0.7502, 1.7135, 0.0367],
        [0.0389, -0.0685, 1.0296],
    ];
    let inv = inverse(&chad)?;
    let s = eval(&chad, from);
    let d = eval(&chad, to);
    let cone = [
        [d[0] / s[0], 0.0, 0.0],
        [0.0, d[1] / s[1], 0.0],
        [0.0, 0.0, d[2] / s[2]],
    ];
    Some(per(&inv, &per(&cone, &chad)))
}

/// `_cmsBuildRGB2XYZtransferMatrix`: the colorants, adapted to D50, in columns.
pub(crate) fn rgb_to_xyz(white: (f64, f64), primaries: [(f64, f64); 3]) -> Option<Mat3> {
    let (xn, yn) = white;
    let [(xr, yr), (xg, yg), (xb, yb)] = primaries;
    let p = [
        [xr, xg, xb],
        [yr, yg, yb],
        [1.0 - xr - yr, 1.0 - xg - yg, 1.0 - xb - yb],
    ];
    let inv = inverse(&p)?;
    let coef = eval(&inv, &[xn / yn, 1.0, (1.0 - xn - yn) / yn]);
    let m = [
        [coef[0] * xr, coef[1] * xg, coef[2] * xb],
        [coef[0] * yr, coef[1] * yg, coef[2] * yb],
        [
            coef[0] * (1.0 - xr - yr),
            coef[1] * (1.0 - xg - yg),
            coef[2] * (1.0 - xb - yb),
        ],
    ];
    Some(per(&adaptation(&white_xyz(xn, yn), &D50)?, &m))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inverse_and_srgb() {
        let m = [[2.0, 0.0, 0.0], [0.0, 4.0, 0.0], [1.0, 0.0, 1.0]];
        assert!(is_identity(&per(&m, &inverse(&m).unwrap())));
        assert_eq!(inverse(&[[1.0; 3]; 3]), None);
        let s = rgb_to_xyz((0.3127, 0.3290), [(0.64, 0.33), (0.30, 0.60), (0.15, 0.06)]).unwrap();
        let w = eval(&s, &[1.0; 3]);
        for (a, b) in w.iter().zip(D50) {
            assert!((a - b).abs() < 1e-4);
        }
    }
}
