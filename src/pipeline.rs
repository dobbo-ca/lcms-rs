//! Pipelines and their stages (cmslut.c, cmspcs.c).

use crate::curve::Curve;
use crate::interp::{Clut, MAX_CHANNELS};
use crate::matrix::{D50, Mat3, Vec3};
use crate::num::saturate_word;
use crate::pow::pow;
use crate::{Error, Result};
use std::sync::Arc;

/// `MAX_ENCODEABLE_XYZ`.
pub(crate) const MAX_XYZ: f64 = 1.0 + 32767.0 / 32768.0;

/// One value per channel.
pub(crate) type Floats = [f32; MAX_CHANNELS];
pub(crate) type Words = [u16; MAX_CHANNELS];

/// The stage signatures the optimiser looks for (`Implements`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Sig {
    Curves,
    Matrix,
    Clut,
    Identity,
    XyzToLab,
    LabToXyz,
    LabV2ToV4,
    LabV4ToV2,
}

#[derive(Debug, Clone)]
pub(crate) enum Kind {
    /// One curve per channel.
    Curves(Vec<Arc<Curve>>),
    /// `rows * cols` values in row order, at most 3 x 3.
    Matrix(Matrix),
    /// The flag selects trilinear instead of tetrahedral interpolation.
    Clut(Arc<Clut>, bool),
    XyzToLab,
    LabToXyz,
    Identity,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct Matrix {
    pub(crate) rows: usize,
    pub(crate) cols: usize,
    pub(crate) m: [f64; 9],
    pub(crate) off: Option<Vec3>,
}

impl Matrix {
    pub(crate) fn three(m: &Mat3, off: Option<Vec3>) -> Self {
        let [a, b, c] = *m;
        Self {
            rows: 3,
            cols: 3,
            m: [a[0], a[1], a[2], b[0], b[1], b[2], c[0], c[1], c[2]],
            off,
        }
    }

    /// The 3 x 3 form.
    pub(crate) fn mat3(&self) -> Option<Mat3> {
        let m = &self.m;
        (self.rows == 3 && self.cols == 3).then_some([
            [m[0], m[1], m[2]],
            [m[3], m[4], m[5]],
            [m[6], m[7], m[8]],
        ])
    }
}

#[derive(Debug, Clone)]
pub(crate) struct Stage {
    pub(crate) kind: Kind,
    pub(crate) implements: Sig,
    pub(crate) inputs: usize,
    pub(crate) outputs: usize,
}

impl Stage {
    pub(crate) fn curves(c: Vec<Arc<Curve>>) -> Self {
        Self {
            implements: Sig::Curves,
            inputs: c.len(),
            outputs: c.len(),
            kind: Kind::Curves(c),
        }
    }

    pub(crate) fn matrix(m: Matrix) -> Self {
        Self {
            implements: Sig::Matrix,
            inputs: m.cols,
            outputs: m.rows,
            kind: Kind::Matrix(m),
        }
    }

    pub(crate) fn clut(c: Clut) -> Self {
        Self {
            implements: Sig::Clut,
            inputs: c.inputs,
            outputs: c.outputs,
            kind: Kind::Clut(Arc::new(c), false),
        }
    }

    fn three(kind: Kind, implements: Sig) -> Self {
        Self {
            kind,
            implements,
            inputs: 3,
            outputs: 3,
        }
    }

    pub(crate) fn xyz_to_lab() -> Self {
        Self::three(Kind::XyzToLab, Sig::XyzToLab)
    }

    pub(crate) fn lab_to_xyz() -> Self {
        Self::three(Kind::LabToXyz, Sig::LabToXyz)
    }

    /// An identity that the optimiser always removes (`cmsSigIdentityElemType`).
    pub(crate) fn identity() -> Self {
        Self::three(Kind::Identity, Sig::Identity)
    }

    fn scale(k: f64, implements: Sig) -> Self {
        let m = [[k, 0.0, 0.0], [0.0, k, 0.0], [0.0, 0.0, k]];
        Self::three(Kind::Matrix(Matrix::three(&m, None)), implements)
    }

    /// `_cmsStageAllocLabV2ToV4`.
    pub(crate) fn lab_v2_to_v4() -> Self {
        Self::scale(65535.0 / 65280.0, Sig::LabV2ToV4)
    }

    /// `_cmsStageAllocLabV4ToV2`.
    pub(crate) fn lab_v4_to_v2() -> Self {
        Self::scale(65280.0 / 65535.0, Sig::LabV4ToV2)
    }

    fn eval(&self, input: &Floats, out: &mut Floats) {
        match &self.kind {
            Kind::Identity => *out = *input,
            Kind::Curves(c) => {
                for ((o, &v), c) in out.iter_mut().zip(input).zip(c) {
                    *o = c.eval_float(v);
                }
            }
            Kind::Matrix(m) => {
                for (i, o) in out[..m.rows].iter_mut().enumerate() {
                    let mut t = 0.0;
                    for (v, k) in input.iter().zip(&m.m[i * m.cols..(i + 1) * m.cols]) {
                        t += f64::from(*v) * k;
                    }
                    if let Some(off) = &m.off {
                        t += off[i];
                    }
                    *o = t as f32;
                }
            }
            Kind::Clut(c, trilinear) => {
                let mut i16 = [0; MAX_CHANNELS];
                let mut o16 = [0; MAX_CHANNELS];
                for (d, &v) in i16[..c.inputs].iter_mut().zip(input) {
                    *d = saturate_word(f64::from(v) * 65535.0);
                }
                c.eval16(*trilinear, &i16, &mut o16);
                for (o, &v) in out.iter_mut().zip(&o16[..c.outputs]) {
                    *o = f32::from(v) / 65535.0;
                }
            }
            Kind::XyzToLab => {
                let lab = xyz_to_lab(&[
                    f64::from(input[0]) * MAX_XYZ,
                    f64::from(input[1]) * MAX_XYZ,
                    f64::from(input[2]) * MAX_XYZ,
                ]);
                out[0] = (lab[0] / 100.0) as f32;
                out[1] = ((lab[1] + 128.0) / 255.0) as f32;
                out[2] = ((lab[2] + 128.0) / 255.0) as f32;
            }
            Kind::LabToXyz => {
                let xyz = lab_to_xyz(&[
                    f64::from(input[0]) * 100.0,
                    f64::from(input[1]) * 255.0 - 128.0,
                    f64::from(input[2]) * 255.0 - 128.0,
                ]);
                for (o, v) in out.iter_mut().zip(xyz) {
                    *o = (v / MAX_XYZ) as f32;
                }
            }
        }
    }
}

/// `_LUTevalFloat` of some stages. The result is in one of the two buffers.
fn eval_stages<'a>(
    stages: &[Stage],
    mut from: &'a mut Floats,
    mut to: &'a mut Floats,
) -> &'a Floats {
    for s in stages {
        s.eval(from, to);
        std::mem::swap(&mut from, &mut to);
    }
    from
}

/// The same for stages from 3 to at least 3 channels.
pub(crate) fn eval_three(stages: &[Stage], input: [f32; 3]) -> [f32; 3] {
    let mut a = [0.0; MAX_CHANNELS];
    let mut b = [0.0; MAX_CHANNELS];
    [a[0], a[1], a[2]] = input;
    let o = eval_stages(stages, &mut a, &mut b);
    [o[0], o[1], o[2]]
}

/// `cmsPipeline`.
#[derive(Debug, Clone, Default)]
pub(crate) struct Pipeline {
    pub(crate) stages: Vec<Stage>,
    pub(crate) inputs: usize,
    pub(crate) outputs: usize,
}

impl Pipeline {
    /// `cmsPipelineAlloc`.
    pub(crate) fn new(inputs: usize, outputs: usize) -> Result<Self> {
        if inputs >= MAX_CHANNELS || outputs >= MAX_CHANNELS {
            return Err(Error::Profile("too many channels"));
        }
        Ok(Self {
            stages: Vec::new(),
            inputs,
            outputs,
        })
    }

    /// `BlessLUT`: the channels follow the stages, and the stages must fit.
    fn bless(&mut self) -> Result<()> {
        if let (Some(first), Some(last)) = (self.stages.first(), self.stages.last()) {
            self.inputs = first.inputs;
            self.outputs = last.outputs;
        }
        if self.stages.windows(2).all(|w| w[0].outputs == w[1].inputs) {
            Ok(())
        } else {
            Err(Error::Profile("stage channels"))
        }
    }

    /// `cmsPipelineInsertStage` at the end.
    pub(crate) fn push(&mut self, s: Stage) -> Result<()> {
        self.stages.push(s);
        self.bless()
    }

    /// `cmsPipelineInsertStage` at the beginning.
    pub(crate) fn push_front(&mut self, s: Stage) -> Result<()> {
        self.stages.insert(0, s);
        self.bless()
    }

    /// `cmsPipelineCat`.
    pub(crate) fn cat(&mut self, other: Self) -> Result<()> {
        if self.stages.is_empty() && other.stages.is_empty() {
            self.inputs = other.inputs;
            self.outputs = other.outputs;
        }
        for s in other.stages {
            self.push(s)?;
        }
        self.bless()
    }

    /// `ChangeInterpolationToTrilinear`.
    pub(crate) fn make_trilinear(&mut self) {
        for s in &mut self.stages {
            if let Kind::Clut(_, t) = &mut s.kind {
                *t = true;
            }
        }
    }

    /// `_LUTevalFloat`.
    pub(crate) fn eval_float(&self, input: &Floats) -> Floats {
        let mut a = *input;
        *eval_stages(&self.stages, &mut a, &mut [0.0; MAX_CHANNELS])
    }

    /// `_LUTeval16`.
    pub(crate) fn eval16(&self, input: &Words) -> Words {
        let mut f = [0.0; MAX_CHANNELS];
        for (o, &v) in f.iter_mut().zip(&input[..self.inputs]) {
            *o = f32::from(v) / 65535.0;
        }
        let f = self.eval_float(&f);
        let mut out = [0; MAX_CHANNELS];
        for (o, &v) in out[..self.outputs].iter_mut().zip(&f) {
            *o = saturate_word(f64::from(v) * 65535.0);
        }
        out
    }
}

/// `cmsXYZ2Lab` with the D50 white.
pub(crate) fn xyz_to_lab(xyz: &Vec3) -> Vec3 {
    fn f(t: f64) -> f64 {
        const LIMIT: f64 = (24.0 / 116.0) * (24.0 / 116.0) * (24.0 / 116.0);
        if t <= LIMIT {
            (841.0 / 108.0) * t + (16.0 / 116.0)
        } else {
            pow(t, 1.0 / 3.0)
        }
    }
    let fx = f(xyz[0] / D50[0]);
    let fy = f(xyz[1] / D50[1]);
    let fz = f(xyz[2] / D50[2]);
    [116.0 * fy - 16.0, 500.0 * (fx - fy), 200.0 * (fy - fz)]
}

/// `cmsLab2XYZ` with the D50 white.
pub(crate) fn lab_to_xyz(lab: &Vec3) -> Vec3 {
    fn f_1(t: f64) -> f64 {
        const LIMIT: f64 = 24.0 / 116.0;
        if t <= LIMIT {
            (108.0 / 841.0) * (t - (16.0 / 116.0))
        } else {
            t * t * t
        }
    }
    let y = (lab[0] + 16.0) / 116.0;
    let x = y + 0.002 * lab[1];
    let z = y - 0.005 * lab[2];
    [f_1(x) * D50[0], f_1(y) * D50[1], f_1(z) * D50[2]]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lab_round_trip() {
        for lab in [[0.0, 0.0, 0.0], [50.0, 20.0, -30.0], [100.0, 0.0, 0.0]] {
            let r = xyz_to_lab(&lab_to_xyz(&lab));
            for (a, b) in lab.iter().zip(r) {
                assert!((a - b).abs() < 1e-9);
            }
        }
    }

    #[test]
    fn channels_must_fit() {
        let mut p = Pipeline::new(3, 3).unwrap();
        p.push(Stage::xyz_to_lab()).unwrap();
        let m = Matrix {
            rows: 1,
            cols: 3,
            m: [0.0; 9],
            off: None,
        };
        p.push(Stage::matrix(m)).unwrap();
        assert_eq!((p.inputs, p.outputs), (3, 1));
        assert!(p.push(Stage::lab_to_xyz()).is_err());
        assert!(Pipeline::new(16, 3).is_err());
    }

    #[test]
    fn empty_pipeline_is_the_identity() {
        let p = Pipeline::new(3, 3).unwrap();
        let mut w = [0; MAX_CHANNELS];
        for v in 0..=0xffffu16 {
            w[0] = v;
            assert_eq!(p.eval16(&w)[0], v);
        }
    }
}
