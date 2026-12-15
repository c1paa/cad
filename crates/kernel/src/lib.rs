//! Safe wrapper over the OpenCASCADE shim. A [`Shape`] is immutable and cheap to clone.
mod ffi;

use glam::DVec3;
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use std::ffi::{CStr, CString};
use std::sync::{Arc, OnceLock};

pub type Result<T> = std::result::Result<T, String>;

/// Right-handed coordinate frame.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Frame {
    pub o: DVec3,
    pub x: DVec3,
    pub y: DVec3,
    pub z: DVec3,
}

impl Frame {
    pub const XY: Frame = Frame { o: DVec3::ZERO, x: DVec3::X, y: DVec3::Y, z: DVec3::Z };
    /// Looking from the front: x to the right, z up, normal towards the viewer (-Y).
    pub const XZ: Frame = Frame { o: DVec3::ZERO, x: DVec3::X, y: DVec3::Z, z: DVec3::NEG_Y };
    /// Looking from the right: y to the right, z up, normal +X.
    pub const YZ: Frame = Frame { o: DVec3::ZERO, x: DVec3::Y, y: DVec3::Z, z: DVec3::X };

    pub fn from_normal(o: DVec3, z: DVec3) -> Frame {
        let z = z.normalize();
        // keep the in-plane x axis horizontal where possible, so that sketches on faces look natural
        let x = if z.z.abs() > 0.999 { (DVec3::X - z * z.x).normalize() } else { DVec3::Z.cross(z).normalize() };
        let y = z.cross(x).normalize();
        Frame { o, x, y, z }
    }
    pub fn from_zx(o: DVec3, z: DVec3, x: DVec3) -> Frame {
        let z = z.normalize();
        let x0 = x - z * x.dot(z);
        if x0.length() < 1e-9 {
            return Frame::from_normal(o, z);
        }
        let x = x0.normalize();
        Frame { o, x, y: z.cross(x), z }
    }
    pub fn at(&self, u: f64, v: f64) -> DVec3 {
        self.o + self.x * u + self.y * v
    }
    pub fn at3(&self, p: DVec3) -> DVec3 {
        self.o + self.x * p.x + self.y * p.y + self.z * p.z
    }
    pub fn dir(&self, p: DVec3) -> DVec3 {
        self.x * p.x + self.y * p.y + self.z * p.z
    }
    pub fn to2d(&self, p: DVec3) -> (f64, f64) {
        let d = p - self.o;
        (d.dot(self.x), d.dot(self.y))
    }
    pub fn local(&self, p: DVec3) -> DVec3 {
        let d = p - self.o;
        DVec3::new(d.dot(self.x), d.dot(self.y), d.dot(self.z))
    }
    pub fn offset(&self, d: f64) -> Frame {
        Frame { o: self.o + self.z * d, ..*self }
    }
    pub fn flipped(&self) -> Frame {
        Frame { o: self.o, x: self.x, y: -self.y, z: -self.z }
    }
    pub fn arr(&self) -> [f64; 12] {
        let (o, x, y, z) = (self.o, self.x, self.y, self.z);
        [o.x, o.y, o.z, x.x, x.y, x.z, y.x, y.y, y.z, z.x, z.y, z.z]
    }
}

/// Affine transform, row-major 3x4.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Xf(pub [f64; 12]);

impl Default for Xf {
    fn default() -> Self {
        Xf::IDENTITY
    }
}

impl Xf {
    pub const IDENTITY: Xf = Xf([1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1., 0.]);
    pub fn translate(t: DVec3) -> Xf {
        Xf([1., 0., 0., t.x, 0., 1., 0., t.y, 0., 0., 1., t.z])
    }
    pub fn from_cols(x: DVec3, y: DVec3, z: DVec3, t: DVec3) -> Xf {
        Xf([x.x, y.x, z.x, t.x, x.y, y.y, z.y, t.y, x.z, y.z, z.z, t.z])
    }
    /// Rotation by `deg` degrees about an axis.
    pub fn rotate(o: DVec3, axis: DVec3, deg: f64) -> Xf {
        let q = glam::DQuat::from_axis_angle(axis.normalize(), deg.to_radians());
        let (x, y, z) = (q * DVec3::X, q * DVec3::Y, q * DVec3::Z);
        let t = o - q * o;
        Xf::from_cols(x, y, z, t)
    }
    pub fn mirror(o: DVec3, n: DVec3) -> Xf {
        let n = n.normalize();
        let f = |v: DVec3| v - n * 2.0 * v.dot(n);
        Xf::from_cols(f(DVec3::X), f(DVec3::Y), f(DVec3::Z), n * 2.0 * o.dot(n))
    }
    pub fn scale(o: DVec3, s: DVec3) -> Xf {
        Xf([s.x, 0., 0., o.x * (1. - s.x), 0., s.y, 0., o.y * (1. - s.y), 0., 0., s.z, o.z * (1. - s.z)])
    }
    pub fn from_frame(f: &Frame) -> Xf {
        Xf::from_cols(f.x, f.y, f.z, f.o)
    }
    pub fn frame(&self) -> Frame {
        Frame { o: self.pt(DVec3::ZERO), x: self.dir(DVec3::X), y: self.dir(DVec3::Y), z: self.dir(DVec3::Z) }
    }
    pub fn pt(&self, p: DVec3) -> DVec3 {
        let m = &self.0;
        DVec3::new(
            m[0] * p.x + m[1] * p.y + m[2] * p.z + m[3],
            m[4] * p.x + m[5] * p.y + m[6] * p.z + m[7],
            m[8] * p.x + m[9] * p.y + m[10] * p.z + m[11],
        )
    }
    pub fn dir(&self, p: DVec3) -> DVec3 {
        let m = &self.0;
        DVec3::new(m[0] * p.x + m[1] * p.y + m[2] * p.z, m[4] * p.x + m[5] * p.y + m[6] * p.z, m[8] * p.x + m[9] * p.y + m[10] * p.z)
    }
    /// self after other: (self * other)(p) = self(other(p))
    pub fn mul(&self, b: &Xf) -> Xf {
        Xf::from_cols(self.dir(b.dir(DVec3::X)), self.dir(b.dir(DVec3::Y)), self.dir(b.dir(DVec3::Z)), self.pt(b.pt(DVec3::ZERO)))
    }
    /// Inverse of a rigid transform.
    pub fn inv(&self) -> Xf {
        let m = &self.0;
        let (x, y, z) = (DVec3::new(m[0], m[1], m[2]), DVec3::new(m[4], m[5], m[6]), DVec3::new(m[8], m[9], m[10]));
        let t = DVec3::new(m[3], m[7], m[11]);
        let r = Xf::from_cols(x, y, z, DVec3::ZERO);
        let t2 = -r.dir(t);
        Xf::from_cols(x, y, z, t2)
    }
    pub fn is_identity(&self) -> bool {
        self.0.iter().zip(Xf::IDENTITY.0.iter()).all(|(a, b)| (a - b).abs() < 1e-12)
    }
    pub fn frame_xf(&self, f: &Frame) -> Frame {
        Frame { o: self.pt(f.o), x: self.dir(f.x), y: self.dir(f.y), z: self.dir(f.z) }
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Face {
    #[serde(rename = "n")]
    pub name: String,
    /// plane, cylinder, cone, sphere, torus, spline...
    #[serde(rename = "t")]
    pub kind: String,
    #[serde(rename = "a")]
    pub area: f64,
    #[serde(rename = "c")]
    pub center: DVec3,
    /// outward normal in the middle of the face
    #[serde(rename = "d")]
    pub normal: DVec3,
    #[serde(rename = "ax", default)]
    pub axis: Option<DVec3>,
    #[serde(rename = "o", default)]
    pub origin: Option<DVec3>,
    #[serde(rename = "r", default)]
    pub radius: Option<f64>,
    #[serde(rename = "r2", default)]
    pub radius2: Option<f64>,
    /// material is outside of the curved face: a hole
    #[serde(rename = "in", default)]
    pub inner: bool,
    #[serde(rename = "e", default)]
    pub edges: Vec<usize>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Edge {
    #[serde(rename = "n")]
    pub name: String,
    #[serde(rename = "t")]
    pub kind: String,
    #[serde(rename = "l", default)]
    pub length: f64,
    #[serde(rename = "m", default)]
    pub mid: DVec3,
    #[serde(rename = "a", default)]
    pub start: DVec3,
    #[serde(rename = "b", default)]
    pub end: DVec3,
    #[serde(rename = "d", default)]
    pub dir: Option<DVec3>,
    #[serde(rename = "o", default)]
    pub origin: Option<DVec3>,
    #[serde(rename = "r", default)]
    pub radius: Option<f64>,
    #[serde(rename = "f", default)]
    pub faces: Vec<usize>,
    #[serde(rename = "cv", default)]
    pub convexity: String,
    /// history key: `f2.e3.a` for the edge that sketch vertex `e3.a` swept out in feature f2 (decisions/0019)
    #[serde(rename = "h", default, skip_serializing_if = "Option::is_none")]
    pub hist: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Vert {
    #[serde(rename = "n")]
    pub name: String,
    #[serde(rename = "p")]
    pub pos: DVec3,
    /// history key: `f2.e3.a@start` / `@end`, the ends of the edge `f2.e3.a`
    #[serde(rename = "h", default, skip_serializing_if = "Option::is_none")]
    pub hist: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub struct Topology {
    pub faces: Vec<Face>,
    pub edges: Vec<Edge>,
    pub verts: Vec<Vert>,
}

#[derive(Clone, Copy, Debug, Default, Serialize)]
pub struct Props {
    pub volume: f64,
    pub area: f64,
    pub com: DVec3,
    pub inertia: [f64; 9],
    pub min: DVec3,
    pub max: DVec3,
}

#[derive(Clone, Debug, Default)]
pub struct Mesh {
    pub pos: Vec<[f32; 3]>,
    pub nrm: Vec<[f32; 3]>,
    pub idx: Vec<u32>,
    /// offsets into idx, one more than there are faces
    pub face_start: Vec<u32>,
    pub epos: Vec<[f32; 3]>,
    pub edge_start: Vec<u32>,
}

/// Curve in sketch coordinates, as the kernel sees it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "t", rename_all = "lowercase")]
pub enum Curve {
    Line { a: [f64; 2], b: [f64; 2] },
    Circle { c: [f64; 2], r: f64 },
    /// counter-clockwise from a0 to a1, radians
    Arc { c: [f64; 2], r: f64, a0: f64, a1: f64 },
    Ellipse { c: [f64; 2], rx: f64, ry: f64, rot: f64 },
    EllipseArc { c: [f64; 2], rx: f64, ry: f64, rot: f64, a0: f64, a1: f64 },
    Bspline { degree: usize, poles: Vec<[f64; 2]>, weights: Vec<f64>, knots: Vec<f64> },
    Interp { pts: Vec<[f64; 2]>, closed: bool },
}

impl Curve {
    fn push(&self, i: usize, b: &mut Vec<f64>) {
        let n = i as f64;
        match self {
            Curve::Line { a, b: e } => b.extend([0., n, a[0], a[1], e[0], e[1]]),
            Curve::Circle { c, r } => b.extend([1., n, c[0], c[1], *r]),
            Curve::Arc { c, r, a0, a1 } => b.extend([2., n, c[0], c[1], *r, *a0, *a1]),
            Curve::Ellipse { c, rx, ry, rot } => b.extend([3., n, c[0], c[1], *rx, *ry, *rot]),
            Curve::EllipseArc { c, rx, ry, rot, a0, a1 } => b.extend([4., n, c[0], c[1], *rx, *ry, *rot, *a0, *a1]),
            Curve::Bspline { degree, poles, weights, knots } => {
                b.extend([5., n, *degree as f64, poles.len() as f64, knots.len() as f64, if weights.is_empty() { 0. } else { 1. }]);
                poles.iter().for_each(|p| b.extend(p));
                b.extend(weights);
                b.extend(knots);
            }
            Curve::Interp { pts, closed } => {
                b.extend([6., n, pts.len() as f64, *closed as i32 as f64]);
                pts.iter().for_each(|p| b.extend(p));
            }
        }
    }
    fn parse(b: &[f64]) -> Option<Curve> {
        Some(match b[0] as i32 {
            0 => Curve::Line { a: [b[2], b[3]], b: [b[4], b[5]] },
            1 => Curve::Circle { c: [b[2], b[3]], r: b[4] },
            2 => Curve::Arc { c: [b[2], b[3]], r: b[4], a0: b[5], a1: b[6] },
            6 => {
                let n = b[2] as usize;
                Curve::Interp { pts: (0..n).map(|i| [b[4 + 2 * i], b[5 + 2 * i]]).collect(), closed: b[3] != 0. }
            }
            _ => return None,
        })
    }
    /// Polyline for display and hit testing.
    pub fn sample(&self) -> Vec<[f64; 2]> {
        let arc = |c: &[f64; 2], rx: f64, ry: f64, rot: f64, a0: f64, a1: f64| {
            let n = (((a1 - a0).abs() / (std::f64::consts::PI / 36.0)).ceil() as usize).clamp(2, 144);
            (0..=n)
                .map(|i| {
                    let t = a0 + (a1 - a0) * i as f64 / n as f64;
                    let (x, y) = (rx * t.cos(), ry * t.sin());
                    [c[0] + x * rot.cos() - y * rot.sin(), c[1] + x * rot.sin() + y * rot.cos()]
                })
                .collect::<Vec<_>>()
        };
        const TAU: f64 = std::f64::consts::TAU;
        match self {
            Curve::Line { a, b } => vec![*a, *b],
            Curve::Circle { c, r } => arc(c, *r, *r, 0., 0., TAU),
            Curve::Arc { c, r, a0, a1 } => arc(c, *r, *r, 0., *a0, *a1),
            Curve::Ellipse { c, rx, ry, rot } => arc(c, *rx, *ry, *rot, 0., TAU),
            Curve::EllipseArc { c, rx, ry, rot, a0, a1 } => arc(c, *rx, *ry, *rot, *a0, *a1),
            Curve::Bspline { degree, poles, weights, knots } => {
                let (k0, k1) = (knots[*degree], knots[knots.len() - 1 - degree]);
                let n = (poles.len() * 8).clamp(16, 400);
                (0..=n).map(|i| deboor(*degree, poles, weights, knots, k0 + (k1 - k0) * i as f64 / n as f64)).collect()
            }
            Curve::Interp { pts, closed } => match interpolate(pts, *closed) {
                Some(c) => c.sample(),
                None => pts.clone(),
            },
        }
    }
}

fn deboor(p: usize, poles: &[[f64; 2]], w: &[f64], kn: &[f64], t: f64) -> [f64; 2] {
    let n = poles.len();
    let mut k = p;
    while k + 1 < n && t >= kn[k + 1] {
        k += 1;
    }
    let mut d: Vec<[f64; 3]> = (0..=p)
        .map(|j| {
            let i = j + k - p;
            let wi = if w.is_empty() { 1.0 } else { w[i] };
            [poles[i][0] * wi, poles[i][1] * wi, wi]
        })
        .collect();
    for r in 1..=p {
        for j in (r..=p).rev() {
            let i = j + k - p;
            let den = kn[i + p - r + 1] - kn[i];
            let a = if den.abs() < 1e-15 { 0.0 } else { (t - kn[i]) / den };
            for c in 0..3 {
                d[j][c] = (1.0 - a) * d[j - 1][c] + a * d[j][c];
            }
        }
    }
    [d[p][0] / d[p][2], d[p][1] / d[p][2]]
}

/// Cubic spline through the points, as a B-spline curve: the same numbers feed the picture on screen and
/// the kernel, so the outline that is drawn is the outline that encloses regions. Points are spaced by chord
/// length, the ends are free (open) or joined smoothly (closed).
pub fn interpolate(pts: &[[f64; 2]], closed: bool) -> Option<Curve> {
    let mut p: Vec<[f64; 2]> = vec![];
    for q in pts {
        if p.last().is_none_or(|l| (l[0] - q[0]).hypot(l[1] - q[1]) > 1e-9) {
            p.push(*q);
        }
    }
    if closed && p.len() > 1 && (p[0][0] - p[p.len() - 1][0]).hypot(p[0][1] - p[p.len() - 1][1]) <= 1e-9 {
        p.pop();
    }
    let n = p.len();
    if n < 3 {
        return None;
    }
    let segs = if closed { n } else { n - 1 };
    let d = |i: usize| -> f64 { let (a, b) = (p[i % n], p[(i + 1) % n]); (a[0] - b[0]).hypot(a[1] - b[1]) };
    let mut t = vec![0.0; segs + 1];
    for i in 0..segs {
        t[i + 1] = t[i] + d(i);
    }
    let h: Vec<f64> = (0..segs).map(|i| t[i + 1] - t[i]).collect();
    // second derivatives at the points: tridiagonal (open) or cyclic (closed), solved densely
    let m = if closed { n } else { n - 2 };
    let mut mom = [vec![0.0; n], vec![0.0; n]];
    for c in 0..2 {
        let y = |i: usize| p[i % n][c];
        let slope = |i: usize| (y(i + 1) - y(i)) / h[i % segs];
        let mut a = vec![vec![0.0; m + 1]; m];
        for r in 0..m {
            let i = if closed { r } else { r + 1 };
            let (hp, hn) = (h[(i + segs - 1) % segs], h[i % segs]);
            // column of the second derivative at point k; the free ends of an open spline are zero
            let col = |k: isize| -> Option<usize> {
                if closed { Some(k.rem_euclid(n as isize) as usize) } else if k >= 1 && k <= n as isize - 2 { Some(k as usize - 1) } else { None }
            };
            for (k, w) in [(i as isize - 1, hp), (i as isize, 2.0 * (hp + hn)), (i as isize + 1, hn)] {
                if let Some(cl) = col(k) {
                    a[r][cl] += w;
                }
            }
            a[r][m] = 6.0 * (slope(i) - slope((i + segs - 1) % segs));
        }
        for col in 0..m {
            let piv = (col..m).max_by(|x, y| a[*x][col].abs().total_cmp(&a[*y][col].abs()))?;
            if a[piv][col].abs() < 1e-14 {
                return None;
            }
            a.swap(col, piv);
            for r in 0..m {
                if r != col {
                    let f = a[r][col] / a[col][col];
                    for k in col..=m {
                        a[r][k] -= f * a[col][k];
                    }
                }
            }
        }
        for r in 0..m {
            let v = a[r][m] / a[r][r];
            if closed {
                mom[c][r] = v;
            } else {
                mom[c][r + 1] = v;
            }
        }
    }
    // every piece as a cubic Bezier, strung together with triple knots
    let mut poles: Vec<[f64; 2]> = vec![];
    for i in 0..segs {
        let (j, k) = (i % n, (i + 1) % n);
        let mut b = [[0.0; 2]; 4];
        for c in 0..2 {
            let (y0, y1, m0, m1, hh) = (p[j][c], p[k][c], mom[c][j], mom[c][k], h[i]);
            let s = (y1 - y0) / hh;
            let (d0, d1) = (s - hh * (2.0 * m0 + m1) / 6.0, s + hh * (m0 + 2.0 * m1) / 6.0);
            b[0][c] = y0;
            b[1][c] = y0 + d0 * hh / 3.0;
            b[2][c] = y1 - d1 * hh / 3.0;
            b[3][c] = y1;
        }
        if i == 0 {
            poles.push(b[0]);
        }
        poles.extend([b[1], b[2], b[3]]);
    }
    let mut knots = vec![t[0]; 4];
    for x in &t[1..segs] {
        knots.extend([*x; 3]);
    }
    knots.extend([t[segs]; 4]);
    Some(Curve::Bspline { degree: 3, poles, weights: vec![], knots })
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Region {
    pub area: f64,
    pub centroid: [f64; 2],
    /// a point that is certainly inside
    pub point: [f64; 2],
    /// how many other regions enclose this one
    pub depth: i32,
    /// curve names: outer loop first, then holes
    pub loops: Vec<Vec<String>>,
}

#[derive(Clone, Debug, Deserialize)]
pub struct CadNode {
    pub name: String,
    #[serde(default)]
    pub part: String,
    pub key: String,
    pub xf: Vec<f64>,
    #[serde(default)]
    pub shape: Option<usize>,
    #[serde(default)]
    pub color: Option<String>,
    #[serde(default)]
    pub children: Vec<CadNode>,
}

pub struct OutNode {
    pub shape: Option<Shape>,
    pub name: String,
    pub color: Option<[f64; 3]>,
    pub xf: Xf,
    pub parent: Option<usize>,
}

/// A closed path for the centre of a milling tool.
#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Ring {
    /// region
    pub g: usize,
    /// how many steps in from the walls
    pub k: usize,
    /// runs around an island
    pub h: bool,
    /// x y x y ... on the plane z, closed
    pub p: Vec<f64>,
}

/// One drawing primitive in view coordinates: kind is visible, hidden, smooth or section.
#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Draw2 {
    pub k: String,
    /// line: x1 y1 x2 y2, circle: cx cy r, arc: cx cy r a0 a1, poly: x y ...
    pub t: String,
    pub p: Vec<f64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Body = 0,
    Face = 1,
    Edge = 2,
    Vertex = 3,
}

struct Inner {
    p: *mut ffi::TnShape,
    uid: u64,
    topo: OnceLock<Arc<Topology>>,
    props: OnceLock<Props>,
    mass_props: OnceLock<Props>,
    mesh: Mutex<Option<(u64, Arc<Mesh>)>>,
}
// The kernel never changes a shape after construction, except for the triangulation cached inside
// faces. Faces are shared between shapes, so meshing is serialised by MESH_LOCK.
unsafe impl Send for Inner {}
unsafe impl Sync for Inner {}
impl Drop for Inner {
    fn drop(&mut self) {
        unsafe { ffi::tn_free(self.p) }
    }
}

#[derive(Clone)]
pub struct Shape(Arc<Inner>);

impl std::fmt::Debug for Shape {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Shape({:p})", self.0.p)
    }
}

static MESH_LOCK: Mutex<()> = Mutex::new(());

fn err<T>() -> Result<T> {
    Err(unsafe { CStr::from_ptr(ffi::tn_last_error()) }.to_string_lossy().into_owned())
}
fn cs(s: &str) -> CString {
    CString::new(s.replace('\0', "")).unwrap()
}
fn take_str(p: *mut std::os::raw::c_char) -> Result<String> {
    if p.is_null() {
        return err();
    }
    let s = unsafe { CStr::from_ptr(p) }.to_string_lossy().into_owned();
    unsafe { ffi::tn_free_str(p) };
    Ok(s)
}
fn ints(v: &[usize]) -> Vec<i32> {
    v.iter().map(|x| *x as i32).collect()
}
fn ptrs(v: &[Shape]) -> Vec<*const ffi::TnShape> {
    v.iter().map(|s| s.0.p as *const _).collect()
}

pub fn init() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| unsafe { ffi::tn_init() });
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum BoolOp {
    Join = 0,
    Cut = 1,
    Intersect = 2,
}

impl Shape {
    fn wrap(p: *mut ffi::TnShape) -> Result<Shape> {
        if p.is_null() {
            return err();
        }
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        let uid = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        Ok(Shape(Arc::new(Inner { p, uid, topo: OnceLock::new(), props: OnceLock::new(), mass_props: OnceLock::new(), mesh: Mutex::new(None) })))
    }
    fn p(&self) -> *const ffi::TnShape {
        self.0.p
    }
    /// Number that is never reused within a process: a cache key for meshes.
    pub fn uid(&self) -> u64 {
        self.0.uid
    }

    // --- inspection
    pub fn topo(&self) -> Arc<Topology> {
        self.0
            .topo
            .get_or_init(|| {
                let s = take_str(unsafe { ffi::tn_topology(self.p(), 1) }).unwrap_or_else(|_| r#"{"faces":[],"edges":[],"verts":[]}"#.into());
                Arc::new(serde_json::from_str(&s).expect("topology json"))
            })
            .clone()
    }
    /// Fast bounds and geometric estimates for intermediate modeling and interactive previews.
    pub fn props(&self) -> Props {
        *self.0.props.get_or_init(|| {
            let mut o = [0f64; 20];
            unsafe { ffi::tn_props(self.p(), o.as_mut_ptr()) };
            let mut inertia = [0.; 9];
            inertia.copy_from_slice(&o[5..14]);
            Props {
                volume: o[0],
                area: o[1],
                com: DVec3::new(o[2], o[3], o[4]),
                inertia,
                min: DVec3::new(o[14], o[15], o[16]),
                max: DVec3::new(o[17], o[18], o[19]),
            }
        })
    }
    /// Mass, volume and centroid for inspection of finished bodies. Expensive spline integration is
    /// cached separately so a preview or a boolean's geometric checks never have to request it.
    pub fn mass_props(&self) -> Props {
        *self.0.mass_props.get_or_init(|| {
            let mut p = self.props();
            let mut out = [0.; 13];
            if unsafe { ffi::tn_mass_props(self.p(), out.as_mut_ptr()) } == 1 {
                p.volume = out[0];
                p.com = DVec3::new(out[1], out[2], out[3]);
                p.inertia.copy_from_slice(&out[4..]);
            }
            p
        })
    }
    /// None when valid, otherwise what is wrong.
    pub fn check(&self) -> Option<String> {
        let mut rep: *mut std::os::raw::c_char = std::ptr::null_mut();
        if unsafe { ffi::tn_check(self.p(), &mut rep) } == 1 {
            return None;
        }
        Some(if rep.is_null() { "invalid geometry".into() } else { take_str(rep).unwrap_or_default() })
    }
    pub fn heal(&self) -> Result<Shape> {
        Shape::wrap(unsafe { ffi::tn_heal(self.p()) })
    }
    pub fn solid_count(&self) -> usize {
        unsafe { ffi::tn_count(self.p(), 2) as usize }
    }
    pub fn face_count(&self) -> usize {
        unsafe { ffi::tn_count(self.p(), 4) as usize }
    }
    pub fn is_wire(&self) -> bool {
        unsafe { ffi::tn_count(self.p(), 5) > 0 && ffi::tn_count(self.p(), 4) == 0 }
    }
    pub fn wire_count(&self) -> usize {
        unsafe { ffi::tn_count(self.p(), 5) as usize }
    }
    pub fn solids(&self) -> Result<Vec<Shape>> {
        (0..self.solid_count()).map(|i| Shape::wrap(unsafe { ffi::tn_sub(self.p(), 2, i as i32) })).collect()
    }
    pub fn face(&self, i: usize) -> Result<Shape> {
        Shape::wrap(unsafe { ffi::tn_sub(self.p(), 4, i as i32) })
    }
    pub fn wire(&self, i: usize) -> Result<Shape> {
        Shape::wrap(unsafe { ffi::tn_sub(self.p(), 5, i as i32) })
    }
    pub fn only_solids(&self) -> Result<Shape> {
        Shape::wrap(unsafe { ffi::tn_solids(self.p()) })
    }

    /// Triangulation. Tolerances are part of the cache key.
    pub fn mesh(&self, lin: f64, ang: f64) -> Result<Arc<Mesh>> {
        let key = lin.to_bits().rotate_left(21) ^ ang.to_bits();
        let mut slot = self.0.mesh.lock();
        if let Some((k, m)) = &*slot {
            if *k == key {
                return Ok(m.clone());
            }
        }
        let _g = MESH_LOCK.lock();
        let m = unsafe { ffi::tn_mesh(self.p(), lin, ang) };
        if m.is_null() {
            return err();
        }
        fn v3(p: *const f32, n: u32) -> Vec<[f32; 3]> {
            unsafe { std::slice::from_raw_parts(p as *const [f32; 3], n as usize) }.to_vec()
        }
        fn u(p: *const u32, n: u32) -> Vec<u32> {
            unsafe { std::slice::from_raw_parts(p, n as usize) }.to_vec()
        }
        let r = unsafe { &*m };
        let out = Arc::new(Mesh {
            pos: v3(r.pos, r.npos),
            nrm: v3(r.nrm, r.npos),
            idx: u(r.idx, r.nidx),
            face_start: u(r.face_start, r.nfaces + 1),
            epos: v3(r.epos, r.nepos),
            edge_start: u(r.edge_start, r.nedges + 1),
        });
        unsafe { ffi::tn_free_mesh(m) };
        *slot = Some((key, out.clone()));
        Ok(out)
    }

    pub fn distance(a: &Shape, ka: Kind, ia: usize, b: &Shape, kb: Kind, ib: usize) -> Result<(f64, DVec3, DVec3)> {
        let mut o = [0f64; 6];
        let d = unsafe { ffi::tn_distance(a.p(), ka as i32, ia as i32, b.p(), kb as i32, ib as i32, o.as_mut_ptr()) };
        if d < 0.0 {
            return err();
        }
        Ok((d, DVec3::new(o[0], o[1], o[2]), DVec3::new(o[3], o[4], o[5])))
    }
    /// Point inside the solid (the boundary counts as outside).
    pub fn contains(&self, p: DVec3) -> bool {
        unsafe { ffi::tn_contains(self.p(), p.as_ref().as_ptr()) == 1 }
    }
    /// Nearest hit: (distance, point, face index).
    pub fn ray(&self, o: DVec3, d: DVec3) -> Option<(f64, DVec3, usize)> {
        let mut out = [0f64; 4];
        let mut f = 0i32;
        let ok = unsafe { ffi::tn_ray(self.p(), o.as_ref().as_ptr(), d.as_ref().as_ptr(), out.as_mut_ptr(), &mut f) };
        (ok == 1).then(|| (out[3], DVec3::new(out[0], out[1], out[2]), f.max(0) as usize))
    }

    // --- naming (copies, shapes stay immutable)
    pub fn with_prefix(&self, prefix: &str) -> Shape {
        let c = unsafe { ffi::tn_clone(self.p()) };
        unsafe { ffi::tn_prefix_names(c, cs(prefix).as_ptr()) };
        Shape::wrap(c).unwrap()
    }
    pub fn with_names(&self, prefix: &str) -> Shape {
        let c = unsafe { ffi::tn_clone(self.p()) };
        unsafe { ffi::tn_name_rest(c, cs(prefix).as_ptr()) };
        Shape::wrap(c).unwrap()
    }
    pub fn rename_face(&self, i: usize, name: &str) -> Shape {
        let c = unsafe { ffi::tn_clone(self.p()) };
        unsafe { ffi::tn_set_name(c, i as i32, cs(name).as_ptr()) };
        Shape::wrap(c).unwrap()
    }

    // --- profiles
    /// All minimal closed regions formed by the curves. Face i of the result belongs to region i.
    pub fn regions(plane: &Frame, curves: &[(String, Curve)]) -> Result<(Shape, Vec<Region>)> {
        let (buf, names) = encode(curves);
        let ps: Vec<_> = names.iter().map(|n| n.as_ptr()).collect();
        let mut info = std::ptr::null_mut();
        let s = Shape::wrap(unsafe { ffi::tn_regions(plane.arr().as_ptr(), buf.as_ptr(), buf.len() as i32, ps.as_ptr(), &mut info) })?;
        let j = take_str(info)?;
        Ok((s, serde_json::from_str(&j).map_err(|e| e.to_string())?))
    }
    /// Connected paths formed by the curves.
    pub fn wires(plane: &Frame, curves: &[(String, Curve)]) -> Result<Shape> {
        let (buf, names) = encode(curves);
        let ps: Vec<_> = names.iter().map(|n| n.as_ptr()).collect();
        Shape::wrap(unsafe { ffi::tn_wires(plane.arr().as_ptr(), buf.as_ptr(), buf.len() as i32, ps.as_ptr()) })
    }
    pub fn compound(l: &[Shape]) -> Result<Shape> {
        Shape::wrap(unsafe { ffi::tn_compound(ptrs(l).as_ptr(), l.len() as i32) })
    }
    /// A face of a body as an extrudable profile; its edges get names made from `prefix`.
    pub fn face_profile(&self, face: usize, prefix: &str) -> Result<Shape> {
        Shape::wrap(unsafe { ffi::tn_face_profile(self.p(), face as i32, cs(prefix).as_ptr()) })
    }
    pub fn merge_faces(&self) -> Result<Shape> {
        Shape::wrap(unsafe { ffi::tn_merge_faces(self.p()) })
    }
    pub fn wire_from_edges(l: &[(Shape, usize)]) -> Result<Shape> {
        let s: Vec<_> = l.iter().map(|x| x.0.p()).collect();
        let i: Vec<_> = l.iter().map(|x| x.1 as i32).collect();
        Shape::wrap(unsafe { ffi::tn_wire_from_edges(s.as_ptr(), i.as_ptr(), l.len() as i32) })
    }
    /// Projects an edge onto a plane.
    pub fn project_edge(&self, i: usize, plane: &Frame) -> Result<Curve> {
        let mut b = [0f64; 64];
        let n = unsafe { ffi::tn_project(self.p(), 2, i as i32, plane.arr().as_ptr(), b.as_mut_ptr(), 64) };
        if n == 0 {
            return err();
        }
        Curve::parse(&b).ok_or_else(|| "the edge cannot be projected".into())
    }

    // --- solids
    /// A positive taper widens along the way.
    pub fn prism(&self, v: DVec3, taper_deg: f64, prefix: &str) -> Result<Shape> {
        if taper_deg.abs() < 1e-9 {
            Shape::wrap(unsafe { ffi::tn_prism(self.p(), v.as_ref().as_ptr(), cs(prefix).as_ptr()) })
        } else {
            Shape::wrap(unsafe { ffi::tn_prism_taper(self.p(), v.as_ref().as_ptr(), -taper_deg.to_radians(), cs(prefix).as_ptr()) })
        }
    }
    pub fn revolve(&self, o: DVec3, d: DVec3, deg: f64, prefix: &str) -> Result<Shape> {
        Shape::wrap(unsafe { ffi::tn_revolve(self.p(), o.as_ref().as_ptr(), d.as_ref().as_ptr(), deg.to_radians(), cs(prefix).as_ptr()) })
    }
    /// mode: 0 minimal twist, 1 Frenet (helices), 2 discrete
    pub fn sweep(&self, path: &Shape, mode: i32, prefix: &str) -> Result<Shape> {
        Shape::wrap(unsafe { ffi::tn_sweep(self.p(), path.p(), mode, cs(prefix).as_ptr()) })
    }
    pub fn loft(l: &[Shape], ruled: bool, closed: bool, prefix: &str) -> Result<Shape> {
        Shape::wrap(unsafe { ffi::tn_loft(ptrs(l).as_ptr(), l.len() as i32, ruled as i32, closed as i32, cs(prefix).as_ptr()) })
    }
    /// Joins faces along shared edges; a result that closes up becomes a solid when `solid`.
    pub fn sew(l: &[Shape], tol: f64, solid: bool, prefix: &str) -> Result<Shape> {
        Shape::wrap(unsafe { ffi::tn_sew(ptrs(l).as_ptr(), l.len() as i32, tol, solid as i32, cs(prefix).as_ptr()) })
    }
    /// Cuts this sheet with `tool` and keeps the pieces on the side its normal points to (the other with
    /// `flip`), or the piece nearest to `keep`.
    pub fn trim(&self, tool: &Shape, keep: Option<DVec3>, flip: bool, prefix: &str) -> Result<Shape> {
        let k = keep.unwrap_or_default();
        Shape::wrap(unsafe { ffi::tn_trim(self.p(), tool.p(), [k.x, k.y, k.z].as_ptr(), keep.is_some() as i32, flip as i32, cs(prefix).as_ptr()) })
    }
    /// Makes this sheet larger by `dist` past the given open edges.
    pub fn extend(&self, edges: &[usize], dist: f64, prefix: &str) -> Result<Shape> {
        let e: Vec<i32> = edges.iter().map(|x| *x as i32).collect();
        Shape::wrap(unsafe { ffi::tn_extend(self.p(), e.as_ptr(), e.len() as i32, dist, cs(prefix).as_ptr()) })
    }
    /// The sheet moved along its normals by `d`.
    pub fn offset_surface(&self, d: f64, prefix: &str) -> Result<Shape> {
        Shape::wrap(unsafe { ffi::tn_offset_surface(self.p(), d, cs(prefix).as_ptr()) })
    }
    /// How the two faces of each edge meet, sampled along it: [gap, angle in degrees, jump in curvature, largest
    /// curvature]; None for an edge without two faces.
    pub fn continuity(&self, edges: &[usize], samples: usize) -> Result<Vec<Option<[f64; 4]>>> {
        let e: Vec<i32> = edges.iter().map(|x| *x as i32).collect();
        let s = take_str(unsafe { ffi::tn_continuity(self.p(), e.as_ptr(), e.len() as i32, samples as i32) })?;
        serde_json::from_str(&s).map_err(|e| e.to_string())
    }
    /// A face filling the closed loop of edges in this shape.
    pub fn fill(&self, prefix: &str) -> Result<Shape> {
        Shape::wrap(unsafe { ffi::tn_fill(self.p(), cs(prefix).as_ptr()) })
    }
    /// A sheet lofted through curves, open or closed, without caps.
    pub fn loft_surface(l: &[Shape], ruled: bool, prefix: &str) -> Result<Shape> {
        Shape::wrap(unsafe { ffi::tn_loft_surface(ptrs(l).as_ptr(), l.len() as i32, ruled as i32, cs(prefix).as_ptr()) })
    }
    pub fn helix(f: &Frame, r: f64, pitch: f64, turns: f64, taper_deg: f64, left: bool) -> Result<Shape> {
        Shape::wrap(unsafe { ffi::tn_helix(f.arr().as_ptr(), r, pitch, turns, taper_deg.to_radians(), left as i32) })
    }
    pub fn cuboid(f: &Frame, s: DVec3, prefix: &str) -> Result<Shape> {
        Shape::wrap(unsafe { ffi::tn_box(f.arr().as_ptr(), s.x, s.y, s.z, cs(prefix).as_ptr()) })
    }
    pub fn cylinder(f: &Frame, r1: f64, r2: f64, h: f64, prefix: &str) -> Result<Shape> {
        Shape::wrap(unsafe { ffi::tn_cylinder(f.arr().as_ptr(), r1, r2, h, cs(prefix).as_ptr()) })
    }
    pub fn sphere(f: &Frame, r: f64, prefix: &str) -> Result<Shape> {
        Shape::wrap(unsafe { ffi::tn_sphere(f.arr().as_ptr(), r, cs(prefix).as_ptr()) })
    }
    pub fn torus(f: &Frame, r1: f64, r2: f64, prefix: &str) -> Result<Shape> {
        Shape::wrap(unsafe { ffi::tn_torus(f.arr().as_ptr(), r1, r2, cs(prefix).as_ptr()) })
    }

    // --- changes
    pub fn boolean(op: BoolOp, a: &[Shape], b: &[Shape], unify: bool) -> Result<Shape> {
        let (pa, pb) = (ptrs(a), ptrs(b));
        let run = |fuzzy: f64| Shape::wrap(unsafe { ffi::tn_boolean(op as i32, pa.as_ptr(), pa.len() as i32, pb.as_ptr(), pb.len() as i32, unify as i32, fuzzy) });
        // a slightly fuzzy second attempt rescues nearly coincident faces
        match run(0.0) {
            Ok(s) if s.check().is_none() => Ok(s),
            first => match run(1e-4) {
                Ok(s) if s.check().is_none() || first.is_err() => Ok(s),
                _ => first,
            },
        }
    }
    pub fn fillet(&self, edges: &[(usize, f64, f64)], prefix: &str) -> Result<Shape> {
        let e: Vec<i32> = edges.iter().map(|x| x.0 as i32).collect();
        let r1: Vec<f64> = edges.iter().map(|x| x.1).collect();
        let r2: Vec<f64> = edges.iter().map(|x| x.2).collect();
        Shape::wrap(unsafe { ffi::tn_fillet(self.p(), e.as_ptr(), r1.as_ptr(), r2.as_ptr(), e.len() as i32, cs(prefix).as_ptr()) })
    }
    /// d2 = 0 means equal distance; angle (degrees) overrides d2
    pub fn chamfer(&self, edges: &[usize], d1: f64, d2: f64, angle: f64, prefix: &str) -> Result<Shape> {
        let e = ints(edges);
        Shape::wrap(unsafe { ffi::tn_chamfer(self.p(), e.as_ptr(), e.len() as i32, d1, d2, angle.to_radians(), cs(prefix).as_ptr()) })
    }
    /// Positive thickness grows inwards.
    pub fn shell(&self, open: &[usize], t: f64, prefix: &str) -> Result<Shape> {
        let f = ints(open);
        Shape::wrap(unsafe { ffi::tn_shell(self.p(), f.as_ptr(), f.len() as i32, t, cs(prefix).as_ptr()) })
    }
    pub fn draft(&self, faces: &[usize], o: DVec3, d: DVec3, deg: f64) -> Result<Shape> {
        let f = ints(faces);
        Shape::wrap(unsafe { ffi::tn_draft(self.p(), f.as_ptr(), f.len() as i32, o.as_ref().as_ptr(), d.as_ref().as_ptr(), deg.to_radians()) })
    }
    pub fn thicken(&self, faces: &[usize], t: f64, both: bool, prefix: &str) -> Result<Shape> {
        let f = ints(faces);
        Shape::wrap(unsafe { ffi::tn_thicken(self.p(), f.as_ptr(), f.len() as i32, t, both as i32, cs(prefix).as_ptr()) })
    }
    pub fn offset_faces(&self, faces: &[usize], d: f64, prefix: &str) -> Result<Shape> {
        let f = ints(faces);
        Shape::wrap(unsafe { ffi::tn_offset_faces(self.p(), f.as_ptr(), f.len() as i32, d, cs(prefix).as_ptr()) })
    }
    pub fn delete_faces(&self, faces: &[usize]) -> Result<Shape> {
        let f = ints(faces);
        Shape::wrap(unsafe { ffi::tn_delete_faces(self.p(), f.as_ptr(), f.len() as i32) })
    }
    pub fn split(&self, tools: &[Shape], prefix: &str) -> Result<Shape> {
        Shape::wrap(unsafe { ffi::tn_split(self.p(), ptrs(tools).as_ptr(), tools.len() as i32, cs(prefix).as_ptr()) })
    }
    pub fn plane_face(f: &Frame, half: f64) -> Result<Shape> {
        Shape::wrap(unsafe { ffi::tn_plane_face(f.arr().as_ptr(), half) })
    }
    /// The surface under a face, large enough to cut with.
    pub fn surface_of(&self, face: usize, grow: f64) -> Result<Shape> {
        Shape::wrap(unsafe { ffi::tn_surface_extended(self.p(), face as i32, grow) })
    }
    pub fn transform(&self, m: &Xf) -> Result<Shape> {
        if m.is_identity() {
            return Ok(self.clone());
        }
        Shape::wrap(unsafe { ffi::tn_transform(self.p(), m.0.as_ptr(), 0) })
    }

    // --- drawing
    pub fn hlr(l: &[Shape], view: &Frame, tol: f64) -> Result<Vec<Draw2>> {
        let s = take_str(unsafe { ffi::tn_hlr(ptrs(l).as_ptr(), l.len() as i32, view.arr().as_ptr(), tol) })?;
        serde_json::from_str(&s).map_err(|e| e.to_string())
    }
    /// Milling rings at height `z` from sections taken at `zs`: inside `bound` and outside this part (clear),
    /// or once around the outside of this part (profile). The centre of the tool keeps `r` from the material.
    pub fn cam_rings(&self, bound: Option<&Shape>, zs: f64, z: f64, r: f64, step: f64, profile: bool, tol: f64) -> Result<Vec<Ring>> {
        let b = bound.unwrap_or(self);
        let s = take_str(unsafe { ffi::tn_cam_rings(self.p(), b.p(), zs, z, r, step, profile as i32, tol) })?;
        serde_json::from_str(&s).map_err(|e| e.to_string())
    }
    pub fn section(&self, plane: &Frame, tol: f64) -> Result<Vec<Draw2>> {
        let s = take_str(unsafe { ffi::tn_section(self.p(), plane.arr().as_ptr(), tol) })?;
        serde_json::from_str(&s).map_err(|e| e.to_string())
    }

    /// The curves where a plane cuts this shape, in the plane's coordinates: lines, circles and arcs as they are, every
    /// other curve as a B-spline (`Curve::Bspline`).
    pub fn section_curves(&self, plane: &Frame) -> Result<Vec<Curve>> {
        let s = take_str(unsafe { ffi::tn_section_curves(self.p(), plane.arr().as_ptr()) })?;
        serde_json::from_str(&s).map_err(|e| e.to_string())
    }

    // --- files
    pub fn to_brep(&self) -> Result<Vec<u8>> {
        let mut n = 0usize;
        let p = unsafe { ffi::tn_to_brep(self.p(), &mut n) };
        if p.is_null() {
            return err();
        }
        let v = unsafe { std::slice::from_raw_parts(p, n) }.to_vec();
        unsafe { ffi::tn_free_bytes(p) };
        Ok(v)
    }
    /// Reads both the binary and the text BREP flavour.
    pub fn from_brep(d: &[u8]) -> Result<Shape> {
        Shape::wrap(unsafe { ffi::tn_from_brep(d.as_ptr(), d.len()) })
    }
    /// Returns the shape and whether it is a closed solid.
    pub fn from_mesh(pos: &[[f32; 3]], idx: &[u32]) -> Result<(Shape, bool)> {
        let mut solid = 0;
        let s = Shape::wrap(unsafe { ffi::tn_from_mesh(pos.as_ptr() as *const f32, pos.len() as u32, idx.as_ptr(), idx.len() as u32, &mut solid) })?;
        Ok((s, solid == 1))
    }
    pub fn read_cad(path: &str, iges: bool) -> Result<(Vec<CadNode>, Vec<Shape>)> {
        let mut out: *mut *mut ffi::TnShape = std::ptr::null_mut();
        let mut n = 0;
        let j = take_str(unsafe { ffi::tn_read_cad(cs(path).as_ptr(), iges as i32, &mut out, &mut n) })?;
        let shapes = (0..n as usize).map(|i| Shape::wrap(unsafe { *out.add(i) })).collect::<Result<Vec<_>>>()?;
        unsafe { ffi::tn_free_list(out) };
        Ok((serde_json::from_str(&j).map_err(|e| e.to_string())?, shapes))
    }
    pub fn write_cad(path: &str, iges: bool, nodes: &[OutNode]) -> Result<()> {
        let shapes: Vec<_> = nodes.iter().map(|n| n.shape.as_ref().map_or(std::ptr::null(), |s| s.p())).collect();
        let names: Vec<_> = nodes.iter().map(|n| cs(&n.name)).collect();
        let np: Vec<_> = names.iter().map(|n| n.as_ptr()).collect();
        let col: Vec<f64> = nodes.iter().flat_map(|n| n.color.unwrap_or([-1.0; 3])).collect();
        let xf: Vec<f64> = nodes.iter().flat_map(|n| n.xf.0).collect();
        let par: Vec<i32> = nodes.iter().map(|n| n.parent.map_or(-1, |p| p as i32)).collect();
        let ok = unsafe { ffi::tn_write_cad(cs(path).as_ptr(), iges as i32, shapes.as_ptr(), np.as_ptr(), col.as_ptr(), xf.as_ptr(), par.as_ptr(), nodes.len() as i32) };
        if ok == 1 {
            Ok(())
        } else {
            err()
        }
    }
}

fn encode(curves: &[(String, Curve)]) -> (Vec<f64>, Vec<CString>) {
    let mut b = vec![];
    for (i, (_, c)) in curves.iter().enumerate() {
        c.push(i, &mut b);
    }
    (b, curves.iter().map(|c| cs(&c.0)).collect())
}

#[cfg(test)]
mod interp_tests {
    use super::*;
    #[test]
    fn spline_passes_through_its_points() {
        for closed in [false, true] {
            let pts = [[0., 0.], [10., 5.], [20., -3.], [30., 8.], [40., 0.]];
            let Some(Curve::Bspline { degree, poles, knots, .. }) = interpolate(&pts, closed) else { panic!() };
            assert_eq!(knots.len(), poles.len() + degree + 1);
            let s = Curve::Bspline { degree, poles, weights: vec![], knots }.sample();
            for p in pts {
                assert!(s.iter().any(|q| (q[0] - p[0]).hypot(q[1] - p[1]) < 0.35), "{p:?} closed={closed}");
            }
            if closed {
                let (a, b) = (s[0], s[s.len() - 1]);
                assert!((a[0] - b[0]).hypot(a[1] - b[1]) < 1e-6 || (b[0] - pts[0][0]).hypot(b[1] - pts[0][1]) < 1e-6);
            }
        }
    }
}
