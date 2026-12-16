//! Geometric constraint solver for sketches.
//!
//! Damped Newton with minimum-norm steps: geometry moves as little as possible, which is what people
//! expect when they drag a point or change a dimension. Derivatives come from dual numbers, so a new
//! constraint is just a residual formula. Independent parts of a sketch are solved separately.
use std::ops::{Add, Div, Mul, Neg, Sub};

/// Most variables one residual may touch: the widest are the tangency of a cubic B-spline with an ellipse away from
/// the ends (8 poles, the parameter, the point, the ellipse's 5) and of two cubic splines at a shared end (decisions/0048).
pub const W: usize = 16;

#[derive(Clone, Copy)]
struct D {
    v: f64,
    d: [f64; W],
}
impl D {
    fn c(v: f64) -> D {
        D { v, d: [0.0; W] }
    }
    fn map(self, v: f64, k: f64) -> D {
        let mut d = self.d;
        d.iter_mut().for_each(|x| *x *= k);
        D { v, d }
    }
    fn sqrt(self) -> D {
        let s = self.v.max(0.0).sqrt();
        self.map(s, 0.5 / s.max(1e-9))
    }
    fn atan2(self, x: D) -> D {
        let q = (self.v * self.v + x.v * x.v).max(1e-18);
        let mut d = [0.0; W];
        for i in 0..W {
            d[i] = (x.v * self.d[i] - self.v * x.d[i]) / q;
        }
        D { v: self.v.atan2(x.v), d }
    }
    fn sin(self) -> D {
        self.map(self.v.sin(), self.v.cos())
    }
    fn cos(self) -> D {
        self.map(self.v.cos(), -self.v.sin())
    }
}
impl Add for D {
    type Output = D;
    fn add(mut self, o: D) -> D {
        self.v += o.v;
        for i in 0..W {
            self.d[i] += o.d[i];
        }
        self
    }
}
impl Sub for D {
    type Output = D;
    fn sub(mut self, o: D) -> D {
        self.v -= o.v;
        for i in 0..W {
            self.d[i] -= o.d[i];
        }
        self
    }
}
impl Mul for D {
    type Output = D;
    fn mul(self, o: D) -> D {
        let mut d = [0.0; W];
        for i in 0..W {
            d[i] = self.d[i] * o.v + self.v * o.d[i];
        }
        D { v: self.v * o.v, d }
    }
}
impl Div for D {
    type Output = D;
    fn div(self, o: D) -> D {
        let q = if o.v.abs() < 1e-12 { 1e-12 } else { o.v };
        let mut d = [0.0; W];
        for i in 0..W {
            d[i] = (self.d[i] - self.v / q * o.d[i]) / q;
        }
        D { v: self.v / q, d }
    }
}
impl Neg for D {
    type Output = D;
    fn neg(self) -> D {
        self.map(-self.v, -1.0)
    }
}

#[derive(Clone, Copy)]
struct V2(D, D);
impl V2 {
    fn sub(self, o: V2) -> V2 {
        V2(self.0 - o.0, self.1 - o.1)
    }
    fn dot(self, o: V2) -> D {
        self.0 * o.0 + self.1 * o.1
    }
    fn cross(self, o: V2) -> D {
        self.0 * o.1 - self.1 * o.0
    }
    fn len(self) -> D {
        self.dot(self).sqrt()
    }
    fn add(self, o: V2) -> V2 {
        V2(self.0 + o.0, self.1 + o.1)
    }
    fn scale(self, k: D) -> V2 {
        V2(self.0 * k, self.1 * k)
    }
    /// turned a quarter counter-clockwise
    fn perp(self) -> V2 {
        V2(-self.1, self.0)
    }
}

/// Index of the x variable of a point; y follows it.
pub type Pt = usize;

#[derive(Clone, Copy, Debug)]
pub enum Rad {
    /// radius is a variable (circle)
    Var(usize),
    /// radius is the distance from the centre to a point (arc)
    To(Pt, Pt),
}

/// A curve for the residuals that work with any kind of curve (decisions/0007): each kind knows its point at a
/// parameter and its normal at a point, the idea of `Curve` in FreeCAD's planegcs/Geo.cpp.
#[derive(Clone, Copy, Debug)]
pub enum Curve2 {
    /// the whole line through a and b; parameter 0 at a, 1 at b
    Line(Pt, Pt),
    /// centre and radius; parameter is the angle
    Circle(Pt, Rad),
    /// centre, start and end, counter-clockwise; the radius is the distance from the centre to the start
    Arc(Pt, Pt, Pt),
    /// centre, the end of the major semi-axis and the variable of the minor semi-axis; parameter is the eccentric angle
    Ellipse { c: Pt, m: Pt, rb: usize },
    /// the B-spline `s` of the system (`System::splines`) with the variable of its parameter `u`: its point is taken at
    /// the parameter given, its normal at `u` (a spline has no equation of its own to find the parameter of a point)
    BSpline { s: usize, u: usize },
}

/// A B-spline (decisions/0007, 0048): its poles are points of the system, the weights and knots are numbers.
#[derive(Clone, Debug)]
pub struct Spline {
    pub poles: Vec<Pt>,
    /// one per pole; empty when all are 1
    pub weights: Vec<f64>,
    /// flat, `poles + degree + 1` of them
    pub knots: Vec<f64>,
    pub degree: usize,
}
impl Spline {
    /// The range of the parameter.
    pub fn range(&self) -> (f64, f64) {
        (self.knots[self.degree], self.knots[self.poles.len()])
    }
    /// The span `k` of a parameter, `knots[k] <= u < knots[k + 1]` with `degree <= k < poles`; a parameter outside
    /// the range takes the first or the last span. Only `degree + 1` poles, `k - degree ..= k`, shape the curve there.
    pub fn span(&self, u: f64) -> usize {
        let (p, n, t) = (self.degree, self.poles.len(), &self.knots);
        let mut k = None;
        for j in p..n {
            if t[j] < t[j + 1] && (k.is_none() || t[j] <= u) {
                k = Some(j);
            }
        }
        k.unwrap_or(p)
    }
    fn weight(&self, i: usize) -> f64 {
        self.weights.get(i).copied().unwrap_or(1.0)
    }
}

/// de Boor's algorithm on homogeneous points (x·w, y·w, w): `d` holds the `p + 1` poles of span `k` and ends with the point.
fn de_boor(d: &mut [[D; 3]], t: &[f64], k: usize, p: usize, u: D) {
    for r in 1..=p {
        for j in (r..=p).rev() {
            let i = j + k - p;
            let a = (u - D::c(t[i])) / D::c(t[i + p + 1 - r] - t[i]);
            let b = D::c(1.0) - a;
            for q in 0..3 {
                d[j][q] = d[j - 1][q] * b + d[j][q] * a;
            }
        }
    }
}

/// Where a curve's normal is wanted: a point of the system, registered only by the curves that need it, or a place.
#[derive(Clone, Copy)]
enum At {
    Var(Pt),
    Val(V2),
}

/// Residuals. Signs and branches are fixed when the system is built, from the starting geometry.
#[derive(Clone, Debug)]
pub enum Res {
    EqX(Pt, Pt),
    EqY(Pt, Pt),
    OnLine(Pt, Pt, Pt),
    OnCircle(Pt, Pt, Rad),
    Parallel(Pt, Pt, Pt, Pt),
    Perp(Pt, Pt, Pt, Pt),
    /// line a b touches circle (centre, radius), sign says on which side the centre is
    TangentLine(Pt, Pt, Pt, Rad, f64),
    /// circles touch: +1 outside, -1 inside
    TangentCircles(Pt, Rad, Pt, Rad, f64),
    EqLen(Pt, Pt, Pt, Pt),
    EqRad(Rad, Rad),
    EqLenRad(Pt, Pt, Rad),
    Mid(Pt, Pt, Pt),
    Symmetric(Pt, Pt, Pt, Pt),
    Dist(Pt, Pt, f64),
    DistX(Pt, Pt, f64),
    DistY(Pt, Pt, f64),
    DistLine(Pt, Pt, Pt, f64),
    /// distance between a point and a circle outline
    DistCircle(Pt, Pt, Rad, f64),
    /// directed angle between a->b and c->d, degrees
    Angle(Pt, Pt, Pt, Pt, f64),
    Radius(Rad, f64),
    Diameter(Rad, f64),
    /// pulls a point towards a target with a small weight (dragging)
    Pull(Pt, f64, f64, f64),
    /// pulls the outline of a circle (centre, radius) through a target: dragging an edge changes the size
    PullOn(Pt, Rad, f64, f64, f64),
    /// pulls a line a b through a target: dragging a line moves it sideways
    PullLine(Pt, Pt, f64, f64, f64),
    /// holds a radius near its value while something else is dragged
    KeepRad(Rad, f64, f64),
    /// a point on a curve. With a parameter variable `u` the point is the curve's point at `u` (two rows); without it
    /// one row of the curve's own equation. For an ellipse that is |PF1| + |PF2| = 2a through the foci, as planegcs's
    /// `ConstraintPointOnEllipse`: it is close to twice the distance to the outline everywhere, where the implicit
    /// (x/a)² + (y/b)² = 1 grows with the square of the distance and flattens out near the centre.
    OnCurve(Pt, Curve2, Option<usize>),
    /// the directed angle from the normal of the first curve to the normal of the second, both taken at the point,
    /// degrees: 0 or 180 is tangency, ±90 perpendicularity (planegcs `ConstraintAngleViaPoint`)
    AngleViaPoint(Curve2, Curve2, Pt, f64),
    /// a point is a focus of an ellipse (centre, end of the major semi-axis, minor semi-axis): +1 the one towards the
    /// end of the major semi-axis, -1 the other
    Focus(Pt, Pt, Pt, usize, f64),
}

/// What a solution must still look like, checked after the residuals vanish (decisions/0005). A check that does not
/// hold at the start of a solve is not enforced: the solver did not break it.
#[derive(Clone, Debug)]
pub enum Check {
    /// a segment keeps a length
    MinLen(Pt, Pt),
    /// a circle, an arc or an ellipse keeps a radius
    MinRad(Rad),
    /// an arc (centre, start, end, counter-clockwise from start to end) keeps its sweep, in radians, as built:
    /// a jump of more than half a turn means its ends passed each other and it turned inside out
    ArcSense(Pt, Pt, Pt, f64),
    /// the directed angle from a->b to c->d stays on the branch of `Res::Angle` with this target, degrees
    AngleBranch(Pt, Pt, Pt, Pt, f64),
}

#[derive(Default, Clone)]
pub struct System {
    pub x: Vec<f64>,
    pub fixed: Vec<bool>,
    alias: Vec<usize>,
    /// residual and the constraint it came from
    pub res: Vec<(Res, usize)>,
    /// checks of the geometry; `Report::invalid` refers to them by index
    pub checks: Vec<Check>,
    /// only the first algorithm, no fallbacks: dragging, where speed matters more
    pub quick: bool,
    /// the B-splines that `Curve2::BSpline` refers to
    pub splines: Vec<Spline>,
    /// the sparse linear algebra for every component (`Some(true)`) or for none (`Some(false)`); `None` takes it for
    /// components of `SPARSE_MIN_VARS` free variables or more. For tests and benchmarks.
    pub sparse: Option<bool>,
}

#[derive(Debug, Clone, Default)]
pub struct Report {
    pub solved: bool,
    pub error: f64,
    pub dof: usize,
    /// constraints that say nothing new
    pub redundant: Vec<usize>,
    /// constraints that cannot be satisfied together with the others
    pub conflicting: Vec<usize>,
    /// per variable: nothing can move it any more
    pub determined: Vec<bool>,
    pub iterations: usize,
    /// constraints (owners) that depend on each other: each group is linearly dependent
    pub groups: Vec<Vec<usize>>,
    /// what to remove, one per group, without repeats; also listed in `redundant` or `conflicting`
    pub suggest: Vec<usize>,
    /// the algorithm that solved the hardest component: "lm", "dogleg", "bfgs" or "augmented"; "" when something failed.
    /// For tests and the log, never shown.
    pub method: &'static str,
    /// checks (indices into `System::checks`) that every solution found broke, in components left unsolved
    pub invalid: Vec<usize>,
}

/// The algorithms in the order they are tried (decisions/0005).
const METHODS: [&str; 4] = ["lm", "dogleg", "bfgs", "augmented"];

struct Loc {
    vars: [usize; W],
    n: usize,
}

impl System {
    pub fn var(&mut self, v: f64) -> usize {
        self.x.push(v);
        self.fixed.push(false);
        self.alias.push(self.x.len() - 1);
        self.x.len() - 1
    }
    pub fn point(&mut self, p: [f64; 2]) -> Pt {
        let i = self.var(p[0]);
        self.var(p[1]);
        i
    }
    /// Moves the starting position of `q` to the other side of `p`, or of `p` when `q` is held.
    pub fn mirror(&mut self, p: Pt, q: Pt) {
        for k in 0..2 {
            let (a, b) = (self.root(p + k), self.root(q + k));
            if !self.fixed[b] {
                self.x[b] = 2.0 * self.x[a] - self.x[b];
            } else if !self.fixed[a] {
                self.x[a] = 2.0 * self.x[b] - self.x[a];
            }
        }
    }
    pub fn fix(&mut self, v: usize) {
        let r = self.root(v);
        self.fixed[r] = true;
    }
    pub fn root(&self, mut v: usize) -> usize {
        while self.alias[v] != v {
            v = self.alias[v];
        }
        v
    }
    /// Makes two points one. Returns false when they already are, or when both are fixed elsewhere.
    pub fn merge(&mut self, a: Pt, b: Pt) -> Result<bool, ()> {
        let mut any = false;
        for k in 0..2 {
            let (ra, rb) = (self.root(a + k), self.root(b + k));
            if ra == rb {
                continue;
            }
            match (self.fixed[ra], self.fixed[rb]) {
                (true, true) => {
                    if (self.x[ra] - self.x[rb]).abs() > 1e-6 {
                        return Err(());
                    }
                    self.alias[rb] = ra;
                }
                (false, true) => self.alias[ra] = rb,
                _ => self.alias[rb] = ra,
            }
            any = true;
        }
        Ok(any)
    }
    pub fn same_point(&self, a: Pt, b: Pt) -> bool {
        self.root(a) == self.root(b) && self.root(a + 1) == self.root(b + 1)
    }
    pub fn val(&self, v: usize) -> f64 {
        self.x[self.root(v)]
    }
    pub fn pt(&self, p: Pt) -> [f64; 2] {
        [self.val(p), self.val(p + 1)]
    }
    pub fn rad(&self, r: Rad) -> f64 {
        match r {
            Rad::Var(v) => self.val(v),
            Rad::To(c, p) => {
                let (a, b) = (self.pt(c), self.pt(p));
                (a[0] - b[0]).hypot(a[1] - b[1])
            }
        }
    }
    pub fn add(&mut self, r: Res, owner: usize) {
        self.res.push((r, owner));
    }
    pub fn spline(&mut self, s: Spline) -> usize {
        self.splines.push(s);
        self.splines.len() - 1
    }

    fn d(&self, v: usize, l: &mut Loc) -> D {
        let r = self.root(v);
        let mut d = D::c(self.x[r]);
        if self.fixed[r] {
            return d;
        }
        let k = match l.vars[..l.n].iter().position(|x| *x == r) {
            Some(k) => k,
            None => {
                l.vars[l.n] = r;
                l.n += 1;
                l.n - 1
            }
        };
        d.d[k] = 1.0;
        d
    }
    fn v2(&self, p: Pt, l: &mut Loc) -> V2 {
        V2(self.d(p, l), self.d(p + 1, l))
    }
    fn r(&self, r: Rad, l: &mut Loc) -> D {
        match r {
            Rad::Var(v) => self.d(v, l),
            Rad::To(c, p) => self.v2(c, l).sub(self.v2(p, l)).len(),
        }
    }

    fn eval(&self, r: &Res, l: &mut Loc, out: &mut [D; 2]) -> usize {
        let dist_line = |s: &Self, p: Pt, a: Pt, b: Pt, l: &mut Loc| {
            let (p, a, b) = (s.v2(p, l), s.v2(a, l), s.v2(b, l));
            let u = b.sub(a);
            u.cross(p.sub(a)) / u.len()
        };
        match *r {
            Res::EqX(p, q) => out[0] = self.d(p, l) - self.d(q, l),
            Res::EqY(p, q) => out[0] = self.d(p + 1, l) - self.d(q + 1, l),
            Res::OnLine(p, a, b) => out[0] = dist_line(self, p, a, b, l),
            Res::OnCircle(p, c, r) => out[0] = self.v2(p, l).sub(self.v2(c, l)).len() - self.r(r, l),
            Res::Parallel(a, b, c, d) | Res::Perp(a, b, c, d) => {
                let u = self.v2(b, l).sub(self.v2(a, l));
                let v = self.v2(d, l).sub(self.v2(c, l));
                let k = u.len() * v.len();
                // scaled to the size of the geometry, so that the error is a length
                let s = D::c(u.len().v.max(v.len().v).clamp(1.0, 1e4));
                out[0] = if matches!(r, Res::Parallel(..)) { u.cross(v) / k * s } else { u.dot(v) / k * s };
            }
            Res::TangentLine(a, b, c, r, s) => out[0] = dist_line(self, c, a, b, l) * D::c(s) - self.r(r, l),
            Res::TangentCircles(c1, r1, c2, r2, s) => {
                let d = self.v2(c1, l).sub(self.v2(c2, l)).len();
                let (a, b) = (self.r(r1, l), self.r(r2, l));
                out[0] = if s > 0.0 { d - (a + b) } else if a.v > b.v { d - (a - b) } else { d - (b - a) };
            }
            Res::EqLen(a, b, c, d) => out[0] = self.v2(a, l).sub(self.v2(b, l)).len() - self.v2(c, l).sub(self.v2(d, l)).len(),
            Res::EqRad(a, b) => out[0] = self.r(a, l) - self.r(b, l),
            Res::EqLenRad(a, b, r) => out[0] = self.v2(a, l).sub(self.v2(b, l)).len() - self.r(r, l),
            Res::Mid(p, a, b) => {
                let (p, a, b) = (self.v2(p, l), self.v2(a, l), self.v2(b, l));
                out[0] = p.0 - (a.0 + b.0) * D::c(0.5);
                out[1] = p.1 - (a.1 + b.1) * D::c(0.5);
                return 2;
            }
            Res::Symmetric(p, q, a, b) => {
                let (p, q, a, b) = (self.v2(p, l), self.v2(q, l), self.v2(a, l), self.v2(b, l));
                let u = b.sub(a);
                let m = V2((p.0 + q.0) * D::c(0.5), (p.1 + q.1) * D::c(0.5));
                out[0] = u.cross(m.sub(a)) / u.len();
                out[1] = u.dot(p.sub(q)) / u.len();
                return 2;
            }
            Res::Dist(p, q, d) => out[0] = self.v2(p, l).sub(self.v2(q, l)).len() - D::c(d),
            Res::DistX(p, q, d) => out[0] = self.d(q, l) - self.d(p, l) - D::c(d),
            Res::DistY(p, q, d) => out[0] = self.d(q + 1, l) - self.d(p + 1, l) - D::c(d),
            Res::DistLine(p, a, b, d) => out[0] = dist_line(self, p, a, b, l) - D::c(d),
            Res::DistCircle(p, c, r, d) => out[0] = self.v2(p, l).sub(self.v2(c, l)).len() - self.r(r, l) - D::c(d),
            Res::Angle(a, b, c, d, deg) => {
                let u = self.v2(b, l).sub(self.v2(a, l));
                let v = self.v2(d, l).sub(self.v2(c, l));
                let (s, co) = deg.to_radians().sin_cos();
                // rotate v back by the target angle; then u and v have to be aligned
                let w = V2(v.0 * D::c(co) + v.1 * D::c(s), v.1 * D::c(co) - v.0 * D::c(s));
                let k = D::c(u.len().v.max(v.len().v).clamp(1.0, 1e4));
                out[0] = u.cross(w).atan2(u.dot(w)) * k;
            }
            Res::Radius(r, v) => out[0] = self.r(r, l) - D::c(v),
            Res::Diameter(r, v) => out[0] = self.r(r, l) * D::c(2.0) - D::c(v),
            Res::Pull(p, x, y, w) => {
                out[0] = (self.d(p, l) - D::c(x)) * D::c(w);
                out[1] = (self.d(p + 1, l) - D::c(y)) * D::c(w);
                return 2;
            }
            Res::PullOn(c, r, x, y, w) => {
                let c = self.v2(c, l);
                out[0] = (V2(D::c(x) - c.0, D::c(y) - c.1).len() - self.r(r, l)) * D::c(w);
            }
            Res::KeepRad(r, v, w) => out[0] = (self.r(r, l) - D::c(v)) * D::c(w),
            Res::PullLine(a, b, x, y, w) => {
                let (a, b) = (self.v2(a, l), self.v2(b, l));
                let u = b.sub(a);
                out[0] = u.cross(V2(D::c(x) - a.0, D::c(y) - a.1)) / u.len() * D::c(w);
            }
            Res::OnCurve(p, c, u) => {
                let p = self.v2(p, l);
                // a spline is held through its own parameter
                let u = u.or(match c {
                    Curve2::BSpline { u, .. } => Some(u),
                    _ => None,
                });
                match u {
                    Some(u) => {
                        let q = self.curve_at(c, self.d(u, l), l);
                        out[0] = p.0 - q.0;
                        out[1] = p.1 - q.1;
                        return 2;
                    }
                    None => out[0] = self.off_curve(c, p, l),
                }
            }
            Res::AngleViaPoint(c1, c2, p, deg) => {
                // the point only counts for the curves whose normal depends on it, so that a spline fits in `W`
                let (n1, k1) = self.normal(c1, At::Var(p), l);
                let (n2, k2) = self.normal(c2, At::Var(p), l);
                let (s, co) = deg.to_radians().sin_cos();
                // as in `Angle`: the second normal turned back by the target has to lie along the first
                let w = V2(n2.0 * D::c(co) + n2.1 * D::c(s), n2.1 * D::c(co) - n2.0 * D::c(s));
                out[0] = n1.cross(w).atan2(n1.dot(w)) * D::c(k1.max(k2).clamp(1.0, 1e4));
            }
            Res::Focus(p, c, m, rb, sgn) => {
                let (p, f) = (self.v2(p, l), self.focus(c, m, rb, sgn, l));
                out[0] = p.0 - f.0;
                out[1] = p.1 - f.1;
                return 2;
            }
        }
        1
    }

    /// The point of a curve at a parameter, with the values as they are now.
    pub fn curve_point(&self, c: Curve2, u: f64) -> [f64; 2] {
        let q = self.curve_at(c, D::c(u), &mut Loc { vars: [0; W], n: 0 });
        [q.0.v, q.1.v]
    }
    /// How far a place is off a curve now, as `OnCurve` without a parameter measures it.
    pub fn off(&self, c: Curve2, p: [f64; 2]) -> f64 {
        self.off_curve(c, V2(D::c(p[0]), D::c(p[1])), &mut Loc { vars: [0; W], n: 0 }).v
    }
    /// The directed angle from the normal of one curve to that of another at a point now, degrees in (-180, 180]:
    /// what picks the branch of `AngleViaPoint` when a constraint is built.
    pub fn normals_angle(&self, c1: Curve2, c2: Curve2, p: Pt) -> f64 {
        let l = &mut Loc { vars: [0; W], n: 0 };
        let p = At::Val(V2(D::c(self.val(p)), D::c(self.val(p + 1))));
        let (n1, n2) = (self.normal(c1, p, l).0, self.normal(c2, p, l).0);
        n1.cross(n2).v.atan2(n1.dot(n2).v).to_degrees()
    }
    /// The normal of a curve at a place now (not of unit length).
    pub fn normal_now(&self, c: Curve2, p: [f64; 2]) -> [f64; 2] {
        let n = self.normal(c, At::Val(V2(D::c(p[0]), D::c(p[1]))), &mut Loc { vars: [0; W], n: 0 }).0;
        [n.0.v, n.1.v]
    }

    /// The frame of an ellipse: centre, unit vector along the major semi-axis, its length, the minor semi-axis.
    fn ellipse(&self, c: Pt, m: Pt, rb: usize, l: &mut Loc) -> (V2, V2, D, D) {
        let c = self.v2(c, l);
        let u = self.v2(m, l).sub(c);
        let a = u.len();
        (c, u.scale(D::c(1.0) / a), a, self.d(rb, l))
    }

    fn focus(&self, c: Pt, m: Pt, rb: usize, sgn: f64, l: &mut Loc) -> V2 {
        let (c, e, a, b) = self.ellipse(c, m, rb, l);
        let f = (a * a - b * b).sqrt();
        c.add(e.scale(f * D::c(sgn)))
    }

    /// The point of a curve at a parameter.
    fn curve_at(&self, c: Curve2, u: D, l: &mut Loc) -> V2 {
        match c {
            Curve2::Line(a, b) => {
                let a = self.v2(a, l);
                a.add(self.v2(b, l).sub(a).scale(u))
            }
            Curve2::Circle(c, r) => {
                let r = self.r(r, l);
                self.v2(c, l).add(V2(u.cos() * r, u.sin() * r))
            }
            Curve2::Arc(c, a, _) => self.curve_at(Curve2::Circle(c, Rad::To(c, a)), u, l),
            Curve2::Ellipse { c, m, rb } => {
                let (c, e, a, b) = self.ellipse(c, m, rb, l);
                c.add(e.scale(a * u.cos())).add(e.perp().scale(b * u.sin()))
            }
            Curve2::BSpline { s, .. } => {
                let ([x, y, w], _) = self.spline_at(s, u, false, l);
                V2(x / w, y / w)
            }
        }
    }

    /// The homogeneous point (x·w, y·w, w) of a spline at a parameter and, if asked, its derivative by the parameter.
    fn spline_at(&self, s: usize, u: D, deriv: bool, l: &mut Loc) -> ([D; 3], [D; 3]) {
        let sp = &self.splines[s];
        let (p, t) = (sp.degree, &sp.knots);
        let k = sp.span(u.v);
        let mut d: Vec<[D; 3]> = (k - p..=k)
            .map(|i| {
                let (q, w) = (self.v2(sp.poles[i], l), sp.weight(i));
                [q.0 * D::c(w), q.1 * D::c(w), D::c(w)]
            })
            .collect();
        // the derivative is a spline of one degree less over the differences of the same poles
        let mut e: Vec<[D; 3]> = vec![];
        if deriv && p > 0 {
            e = (0..p)
                .map(|j| {
                    let i = k - p + j;
                    let f = D::c(p as f64 / (t[i + p + 1] - t[i + 1]));
                    [0, 1, 2].map(|q| (d[j + 1][q] - d[j][q]) * f)
                })
                .collect();
            de_boor(&mut e, &t[1..], k - 1, p - 1, u);
        }
        de_boor(&mut d, t, k, p, u);
        (d[p], e.last().copied().unwrap_or([D::c(0.0); 3]))
    }

    /// The normal of a curve at a point near it (its length does not matter) and the size of the curve.
    fn normal(&self, c: Curve2, at: At, l: &mut Loc) -> (V2, f64) {
        let p = |s: &Self, l: &mut Loc| match at {
            At::Var(p) => s.v2(p, l),
            At::Val(v) => v,
        };
        match c {
            Curve2::Line(a, b) => {
                let a = self.v2(a, l);
                let u = self.v2(b, l).sub(a);
                (u.perp(), u.len().v)
            }
            // the size is a plain number: the radius need not take a place in `Loc`
            Curve2::Circle(c, r) => (p(self, l).sub(self.v2(c, l)), self.rad(r)),
            Curve2::Arc(c, a, _) => self.normal(Curve2::Circle(c, Rad::To(c, a)), at, l),
            Curve2::Ellipse { c, m, rb } => {
                // the gradient of (x/a)² + (y/b)² in the frame of the ellipse
                let (c, e, a, b) = self.ellipse(c, m, rb, l);
                let q = p(self, l).sub(c);
                let (x, y) = (q.dot(e), q.dot(e.perp()));
                (e.scale(x / (a * a)).add(e.perp().scale(y / (b * b))), a.v)
            }
            Curve2::BSpline { s, u } => {
                // along the derivative of x/w, y/w: A'·w − w'·A has its direction, A = (x·w, y·w)
                let ([x, y, w], [dx, dy, dw]) = self.spline_at(s, self.d(u, l), true, l);
                let tan = V2(dx * w - dw * x, dy * w - dw * y);
                // its size: the diagonal of the box round its poles
                let (mut lo, mut hi) = ([f64::MAX; 2], [f64::MIN; 2]);
                for q in &self.splines[s].poles {
                    let q = self.pt(*q);
                    for k in 0..2 {
                        lo[k] = lo[k].min(q[k]);
                        hi[k] = hi[k].max(q[k]);
                    }
                }
                (tan.perp(), (hi[0] - lo[0]).hypot(hi[1] - lo[1]))
            }
        }
    }

    /// How far a point is off a curve, as a length (signed for lines and circles).
    fn off_curve(&self, c: Curve2, p: V2, l: &mut Loc) -> D {
        match c {
            Curve2::Line(a, b) => {
                let a = self.v2(a, l);
                let u = self.v2(b, l).sub(a);
                u.cross(p.sub(a)) / u.len()
            }
            Curve2::Circle(c, r) => p.sub(self.v2(c, l)).len() - self.r(r, l),
            Curve2::Arc(c, a, _) => self.off_curve(Curve2::Circle(c, Rad::To(c, a)), p, l),
            Curve2::Ellipse { c, m, rb } => {
                let (c0, e, a, b) = self.ellipse(c, m, rb, l);
                // the foci lie on the longer axis; `m` names the major one, but the minor radius may grow past it
                let (f, ax, big) = if a.v >= b.v { ((a * a - b * b).sqrt(), e, a) } else { ((b * b - a * a).sqrt(), e.perp(), b) };
                let (f1, f2) = (c0.add(ax.scale(f)), c0.sub(ax.scale(f)));
                (p.sub(f1).len() + p.sub(f2).len()) * D::c(0.5) - big
            }
            // no equation of its own: the distance to its point at its parameter
            Curve2::BSpline { u, .. } => p.sub(self.curve_at(c, self.d(u, l), l)).len(),
        }
    }

    /// Whether a component of `n` free variables takes the sparse path.
    fn is_sparse(&self, n: usize) -> bool {
        self.sparse.unwrap_or(n >= SPARSE_MIN_VARS)
    }

    fn rows(&self, which: &[usize], col: &[usize], n: usize) -> (Jac, Vec<f64>, Vec<usize>) {
        if self.is_sparse(n) {
            return self.rows_sparse(which, col, n);
        }
        let (mut j, mut r, mut own) = (vec![], vec![], vec![]);
        for &i in which {
            let mut l = Loc { vars: [0; W], n: 0 };
            let mut o = [D::c(0.0); 2];
            let k = self.eval(&self.res[i].0, &mut l, &mut o);
            for e in &o[..k] {
                let st = j.len();
                j.resize(st + n, 0.0);
                for q in 0..l.n {
                    j[st + col[l.vars[q]]] = e.d[q];
                }
                r.push(e.v);
                own.push(self.res[i].1);
            }
        }
        (Jac::Dense(j), r, own)
    }

    /// The rows of `rows` kept sparse: only the entries of the variables each residual touches, by column.
    fn rows_sparse(&self, which: &[usize], col: &[usize], n: usize) -> (Jac, Vec<f64>, Vec<usize>) {
        let mut c = Csr { n, ptr: vec![0], idx: vec![], val: vec![] };
        let (mut r, mut own) = (vec![], vec![]);
        for &i in which {
            let mut l = Loc { vars: [0; W], n: 0 };
            let mut o = [D::c(0.0); 2];
            let k = self.eval(&self.res[i].0, &mut l, &mut o);
            for e in &o[..k] {
                let mut row: Vec<(usize, f64)> = (0..l.n).map(|q| (col[l.vars[q]], e.d[q])).collect();
                row.sort_by_key(|x| x.0);
                c.push(&row);
                r.push(e.v);
                own.push(self.res[i].1);
            }
        }
        (Jac::Sparse(c), r, own)
    }

    pub fn check(&mut self, c: Check) -> usize {
        self.checks.push(c);
        self.checks.len() - 1
    }

    fn check_pts(c: &Check) -> Vec<Pt> {
        let rad = |r: Rad| match r {
            Rad::Var(_) => vec![],
            Rad::To(c, p) => vec![c, p],
        };
        match *c {
            Check::MinLen(a, b) => vec![a, b],
            Check::MinRad(r) => rad(r),
            Check::ArcSense(c, a, b, _) => vec![c, a, b],
            Check::AngleBranch(a, b, c, d, _) => vec![a, b, c, d],
        }
    }

    /// The free variables a check looks at.
    fn check_vars(&self, c: &Check) -> Vec<usize> {
        let mut v: Vec<usize> = Self::check_pts(c).into_iter().flat_map(|p| [p, p + 1]).collect();
        if let Check::MinRad(Rad::Var(r)) = c {
            v.push(*r);
        }
        let mut v: Vec<usize> = v.into_iter().map(|x| self.root(x)).filter(|x| !self.fixed[*x]).collect();
        v.sort();
        v.dedup();
        v
    }

    /// Whether the geometry passes a check now. Tolerance 1e-6, as for the residuals.
    pub fn holds(&self, c: &Check) -> bool {
        let sub = |p: Pt, q: Pt| {
            let (p, q) = (self.pt(p), self.pt(q));
            [q[0] - p[0], q[1] - p[1]]
        };
        match *c {
            Check::MinLen(a, b) => {
                let d = sub(a, b);
                d[0].hypot(d[1]) > 1e-6
            }
            Check::MinRad(r) => self.rad(r) > 1e-6,
            Check::ArcSense(c, a, b, s0) => (sweep(self.pt(c), self.pt(a), self.pt(b)) - s0).abs() <= std::f64::consts::PI,
            Check::AngleBranch(a, b, c, d, deg) => {
                let (u, v) = (sub(a, b), sub(c, d));
                let (s, co) = deg.to_radians().sin_cos();
                let w = [v[0] * co + v[1] * s, v[1] * co - v[0] * s];
                u[0] * w[0] + u[1] * w[1] > 0.0
            }
        }
    }

    /// Solves everything and analyses freedom and redundancy.
    pub fn solve(&mut self) -> Report {
        let nv = self.x.len();
        let mut rep = Report { solved: true, determined: vec![true; nv], ..Default::default() };
        // connected components over free variables
        let mut comp: Vec<usize> = (0..nv).collect();
        fn find(c: &mut Vec<usize>, mut a: usize) -> usize {
            while c[a] != a {
                c[a] = c[c[a]];
                a = c[a];
            }
            a
        }
        let mut touch = vec![];
        for (r, _) in &self.res {
            let mut l = Loc { vars: [0; W], n: 0 };
            self.eval(r, &mut l, &mut [D::c(0.0); 2]);
            for k in 1..l.n {
                let (a, b) = (find(&mut comp, l.vars[0]), find(&mut comp, l.vars[k]));
                comp[a] = b;
            }
            touch.push((l.n > 0).then(|| l.vars[0]));
        }
        let mut groups: std::collections::BTreeMap<usize, (Vec<usize>, Vec<usize>, Vec<usize>)> = Default::default();
        for v in 0..nv {
            if self.root(v) == v && !self.fixed[v] {
                groups.entry(find(&mut comp, v)).or_default().0.push(v);
            }
        }
        let mut col = vec![usize::MAX; nv];
        for (i, t) in touch.iter().enumerate() {
            match t {
                Some(v) => groups.get_mut(&find(&mut comp, *v)).unwrap().1.push(i),
                None => {
                    // only fixed geometry involved: it holds or it does not
                    let mut o = [D::c(0.0); 2];
                    let k = self.eval(&self.res[i].0, &mut Loc { vars: [0; W], n: 0 }, &mut o);
                    let e = o[..k].iter().map(|d| d.v.abs()).fold(0.0, f64::max);
                    let o = self.res[i].1;
                    if e > 1e-6 {
                        rep.solved = false;
                        rep.error = rep.error.max(e);
                        rep.conflicting.push(o);
                    } else {
                        rep.redundant.push(o);
                    }
                    if o < HELD && !rep.suggest.contains(&o) {
                        rep.groups.push(vec![o]);
                        rep.suggest.push(o);
                    }
                }
            }
        }
        // a check belongs to the component of its variables; one on fixed geometry cannot change
        for (i, c) in self.checks.iter().enumerate() {
            if let Some(v) = self.check_vars(c).first() {
                groups.get_mut(&find(&mut comp, *v)).unwrap().2.push(i);
            }
        }
        let mut best = 0;
        for (_, (vars, eqs, checks)) in groups {
            for (k, v) in vars.iter().enumerate() {
                col[*v] = k;
            }
            if let Some(m) = self.solve_group(&vars, &eqs, &checks, &col, &mut rep) {
                best = best.max(m);
            }
        }
        rep.method = if rep.solved && rep.invalid.is_empty() { METHODS[best] } else { "" };
        for v in 0..nv {
            rep.determined[v] = rep.determined[self.root(v)];
        }
        rep.redundant.sort();
        rep.redundant.dedup();
        rep.conflicting.sort();
        rep.conflicting.dedup();
        rep.suggest.sort();
        rep.suggest.dedup();
        rep.invalid.sort();
        rep.invalid.dedup();
        rep
    }

    fn take(&self, vars: &[usize]) -> Vec<f64> {
        vars.iter().map(|v| self.x[*v]).collect()
    }
    fn put(&mut self, vars: &[usize], x: &[f64]) {
        for (k, v) in vars.iter().enumerate() {
            self.x[*v] = x[k];
        }
    }

    /// Rows of the residuals, and with `anchor` one more row per variable, `w (x - x0)`, owned by nothing.
    fn rows_a(&self, vars: &[usize], eqs: &[usize], col: &[usize], anchor: Option<(&[f64], f64)>) -> (Jac, Vec<f64>, Vec<usize>) {
        let n = vars.len();
        let (mut j, mut r, mut own) = self.rows(eqs, col, n);
        if let Some((x0, w)) = anchor {
            for (k, v) in vars.iter().enumerate() {
                match &mut j {
                    Jac::Dense(j) => {
                        let st = j.len();
                        j.resize(st + n, 0.0);
                        j[st + k] = w;
                    }
                    Jac::Sparse(c) => c.push(&[(k, w)]),
                }
                r.push(w * (self.x[*v] - x0[k]));
                own.push(usize::MAX);
            }
        }
        (j, r, own)
    }

    /// Levenberg-Marquardt with minimum-norm steps from the current values. Returns the Jacobian, the residuals and
    /// the owner of each row.
    fn lm(&mut self, vars: &[usize], eqs: &[usize], col: &[usize], iters: &mut usize, anchor: Option<(&[f64], f64)>) -> (Jac, Vec<f64>, Vec<usize>) {
        let n = vars.len();
        let (mut j, mut r, mut own) = self.rows_a(vars, eqs, col, anchor);
        let mut e = norm2(&r);
        let mut lam = 1e-9;
        for _ in 0..200 {
            *iters += 1;
            if hard(&r) < 1e-11 {
                break;
            }
            let dx = step(&j, &r, n, lam);
            let old = self.take(vars);
            for (k, v) in vars.iter().enumerate() {
                self.x[*v] = old[k] - dx[k];
            }
            let (j2, r2, o2) = self.rows_a(vars, eqs, col, anchor);
            let e2 = norm2(&r2);
            let small = dx.iter().map(|x| x.abs()).fold(0.0, f64::max) < 1e-14;
            if e2.is_finite() && e2 < e {
                let gain = (e - e2) / e.max(1e-300);
                (j, r, own) = (j2, r2, o2);
                e = e2;
                lam = (lam * 0.2).max(1e-12);
                if gain < 1e-10 && lam <= 1e-9 {
                    break;
                }
            } else {
                self.put(vars, &old);
                lam = (lam * 30.0).max(1e-8);
                if lam > 1e8 {
                    break;
                }
            }
            if small {
                break;
            }
        }
        (j, r, own)
    }

    /// Powell's dog leg in a trust region: the Gauss-Newton step (the same minimum-norm step, almost no damping) when
    /// it fits, the steepest descent (Cauchy) step along Jᵀr when even that does not, a mix on the boundary otherwise.
    /// The idea of `solve_DL` in FreeCAD's planegcs/GCS.cpp.
    fn dogleg(&mut self, vars: &[usize], eqs: &[usize], col: &[usize], iters: &mut usize) {
        let n = vars.len();
        let (mut j, mut r, _) = self.rows(eqs, col, n);
        let mut e = norm2(&r);
        let size = self.take(vars).iter().map(|x| x.abs()).fold(0.0, f64::max);
        let mut delta = (0.1 * size).max(1.0);
        for _ in 0..200 {
            *iters += 1;
            if hard(&r) < 1e-11 || !e.is_finite() {
                break;
            }
            let m = r.len();
            let g = jt(&j, &r, n);
            let gg = norm2(&g);
            if gg < 1e-30 {
                break; // a stationary point: nothing points downhill
            }
            let jg = jv(&j, &g, m, n);
            let alpha = gg / norm2(&jg).max(1e-300);
            let gn = step(&j, &r, n, 0.0);
            let ln = norm2(&gn).sqrt();
            let h: Vec<f64> = if ln <= delta {
                gn
            } else if alpha * gg.sqrt() >= delta {
                g.iter().map(|x| x * delta / gg.sqrt()).collect()
            } else {
                // from the Cauchy point towards Gauss-Newton until the boundary
                let a: Vec<f64> = g.iter().map(|x| x * alpha).collect();
                let d: Vec<f64> = gn.iter().zip(&a).map(|(x, y)| x - y).collect();
                let (aa, ad, dd) = (norm2(&a), dot(&a, &d), norm2(&d));
                let beta = (-ad + (ad * ad + dd * (delta * delta - aa)).max(0.0).sqrt()) / dd.max(1e-300);
                a.iter().zip(&d).map(|(x, y)| x + beta * y).collect()
            };
            let jh = jv(&j, &h, m, n);
            let pred = e - norm2(&r.iter().zip(&jh).map(|(x, y)| x - y).collect::<Vec<_>>());
            let old = self.take(vars);
            for (k, v) in vars.iter().enumerate() {
                self.x[*v] = old[k] - h[k];
            }
            let (j2, r2, _) = self.rows(eqs, col, n);
            let e2 = norm2(&r2);
            let rho = if pred > 0.0 { (e - e2) / pred } else { -1.0 };
            let lh = norm2(&h).sqrt();
            if e2.is_finite() && e2 < e {
                (j, r) = (j2, r2);
                e = e2;
            } else {
                self.put(vars, &old);
            }
            if rho > 0.75 {
                delta = delta.max(3.0 * lh);
            } else if rho < 0.25 {
                delta = lh / 2.0;
            }
            if delta < 1e-12 * (1.0 + size) {
                break;
            }
        }
    }

    /// BFGS on ½‖r‖² with an Armijo backtracking line search and the inverse Hessian updated each step; the idea of
    /// `solve_BFGS` in planegcs. Slow near the end, so once the residuals are small the minimum-norm steps finish.
    fn bfgs(&mut self, vars: &[usize], eqs: &[usize], col: &[usize], iters: &mut usize) {
        let n = vars.len();
        if self.is_sparse(n) {
            return self.lbfgs(vars, eqs, col, iters);
        }
        let f = |s: &Self| -> (f64, Vec<f64>) {
            let (j, r, _) = s.rows(eqs, col, n);
            (0.5 * norm2(&r), jt(&j, &r, n))
        };
        let (mut fx, mut g) = f(self);
        let mut h = vec![0.0; n * n];
        (0..n).for_each(|i| h[i * n + i] = 1.0);
        let mut first = true;
        for _ in 0..300 {
            *iters += 1;
            if fx < 1e-16 || !fx.is_finite() || norm2(&g) < 1e-30 {
                break;
            }
            let mut d: Vec<f64> = (0..n).map(|i| -(0..n).map(|k| h[i * n + k] * g[k]).sum::<f64>()).collect();
            let mut slope = dot(&g, &d);
            if slope >= 0.0 {
                // the inverse Hessian lost its way: start again from steepest descent
                h.iter_mut().for_each(|x| *x = 0.0);
                (0..n).for_each(|i| h[i * n + i] = 1.0);
                d = g.iter().map(|x| -x).collect();
                slope = -norm2(&g);
                first = true;
            }
            let x0 = self.take(vars);
            let mut t = 1.0;
            let mut ok = false;
            for _ in 0..50 {
                let x: Vec<f64> = x0.iter().zip(&d).map(|(a, b)| a + t * b).collect();
                self.put(vars, &x);
                let (f2, _) = f(self);
                if f2.is_finite() && f2 <= fx + 1e-4 * t * slope {
                    ok = true;
                    break;
                }
                t *= 0.5;
            }
            if !ok {
                self.put(vars, &x0);
                break;
            }
            let (f2, g2) = f(self);
            let s: Vec<f64> = d.iter().map(|x| x * t).collect();
            let y: Vec<f64> = g2.iter().zip(&g).map(|(a, b)| a - b).collect();
            let sy = dot(&s, &y);
            if sy > 1e-12 * norm2(&s).sqrt() * norm2(&y).sqrt() {
                if first {
                    // scale the first guess of the inverse Hessian to the curvature just seen
                    let k = sy / norm2(&y).max(1e-300);
                    h.iter_mut().for_each(|x| *x *= k);
                    first = false;
                }
                // H = (I - ρ s yᵀ) H (I - ρ y sᵀ) + ρ s sᵀ
                let rho = 1.0 / sy;
                let hy: Vec<f64> = (0..n).map(|i| (0..n).map(|k| h[i * n + k] * y[k]).sum()).collect();
                let yhy = dot(&y, &hy);
                for a in 0..n {
                    for b in 0..n {
                        h[a * n + b] += -rho * (hy[a] * s[b] + s[a] * hy[b]) + (rho * rho * yhy + rho) * s[a] * s[b];
                    }
                }
            }
            let gain = (fx - f2) / fx.max(1e-300);
            (fx, g) = (f2, g2);
            if gain < 1e-14 {
                break;
            }
        }
        let (_, r, _) = self.rows(eqs, col, n);
        if hard(&r) < 1e-3 {
            self.lm(vars, eqs, col, iters, None);
        }
    }

    /// BFGS for large components (decisions/0049): the inverse Hessian is kept as the last ten steps and applied by
    /// the two-loop recursion instead of as an n × n matrix; the rest as in `bfgs`.
    fn lbfgs(&mut self, vars: &[usize], eqs: &[usize], col: &[usize], iters: &mut usize) {
        let n = vars.len();
        let f = |s: &Self| -> (f64, Vec<f64>) {
            let (j, r, _) = s.rows(eqs, col, n);
            (0.5 * norm2(&r), jt(&j, &r, n))
        };
        let (mut fx, mut g) = f(self);
        // (s, y, 1 / sᵀy), oldest first
        let mut mem: std::collections::VecDeque<(Vec<f64>, Vec<f64>, f64)> = Default::default();
        for _ in 0..300 {
            *iters += 1;
            if fx < 1e-16 || !fx.is_finite() || norm2(&g) < 1e-30 {
                break;
            }
            let mut q = g.clone();
            let mut al = vec![];
            for (s, y, rho) in mem.iter().rev() {
                let a = rho * dot(s, &q);
                q.iter_mut().zip(y).for_each(|(x, y)| *x -= a * y);
                al.push(a);
            }
            if let Some((s, y, _)) = mem.back() {
                let k = dot(s, y) / norm2(y).max(1e-300);
                q.iter_mut().for_each(|x| *x *= k);
            }
            for ((s, y, rho), a) in mem.iter().zip(al.iter().rev()) {
                let b = rho * dot(y, &q);
                q.iter_mut().zip(s).for_each(|(x, s)| *x += (a - b) * s);
            }
            let mut d: Vec<f64> = q.iter().map(|x| -x).collect();
            let mut slope = dot(&g, &d);
            if slope >= 0.0 {
                mem.clear();
                d = g.iter().map(|x| -x).collect();
                slope = -norm2(&g);
            }
            let x0 = self.take(vars);
            let mut t = 1.0;
            let mut ok = false;
            for _ in 0..50 {
                let x: Vec<f64> = x0.iter().zip(&d).map(|(a, b)| a + t * b).collect();
                self.put(vars, &x);
                let (f2, _) = f(self);
                if f2.is_finite() && f2 <= fx + 1e-4 * t * slope {
                    ok = true;
                    break;
                }
                t *= 0.5;
            }
            if !ok {
                self.put(vars, &x0);
                break;
            }
            let (f2, g2) = f(self);
            let s: Vec<f64> = d.iter().map(|x| x * t).collect();
            let y: Vec<f64> = g2.iter().zip(&g).map(|(a, b)| a - b).collect();
            let sy = dot(&s, &y);
            if sy > 1e-12 * norm2(&s).sqrt() * norm2(&y).sqrt() {
                mem.push_back((s, y, 1.0 / sy));
                if mem.len() > 10 {
                    mem.pop_front();
                }
            }
            let gain = (fx - f2) / fx.max(1e-300);
            (fx, g) = (f2, g2);
            if gain < 1e-14 {
                break;
            }
        }
        let (_, r, _) = self.rows(eqs, col, n);
        if hard(&r) < 1e-3 {
            self.lm(vars, eqs, col, iters, None);
        }
    }

    /// Runs one algorithm from the current values and leaves the solver where it ended.
    fn attempt(&mut self, k: usize, vars: &[usize], eqs: &[usize], col: &[usize], iters: &mut usize) {
        match METHODS[k] {
            "lm" => drop(self.lm(vars, eqs, col, iters, None)),
            "dogleg" => self.dogleg(vars, eqs, col, iters),
            "bfgs" => self.bfgs(vars, eqs, col, iters),
            _ => {
                // every variable held softly where it started, then the same without the hold from where that ended
                let x0 = self.take(vars);
                self.lm(vars, eqs, col, iters, Some((&x0, 1e-3)));
                self.lm(vars, eqs, col, iters, None);
            }
        }
    }

    /// Solves one component: the algorithms in turn, each from the starting values, until one reaches a solution that
    /// passes the checks. Returns which one did; analyses rank and conflicts at the end point.
    fn solve_group(&mut self, vars: &[usize], eqs: &[usize], checks: &[usize], col: &[usize], rep: &mut Report) -> Option<usize> {
        let n = vars.len();
        if eqs.is_empty() {
            rep.dof += n;
            vars.iter().for_each(|v| rep.determined[*v] = false);
            return None;
        }
        let start = self.take(vars);
        if eqs.iter().any(|i| matches!(self.res[*i].0, Res::Pull(..) | Res::PullOn(..) | Res::PullLine(..) | Res::KeepRad(..))) {
            self.lm(vars, eqs, col, &mut rep.iterations, None);
            return None; // dragging: the pull is never satisfied exactly, the caller solves again without it
        }
        // checks that hold now are the ones a solution must keep
        let checks: Vec<usize> = checks.iter().copied().filter(|c| self.holds(&self.checks[*c])).collect();
        let broken = |s: &Self| -> Vec<usize> { checks.iter().copied().filter(|c| !s.holds(&s.checks[*c])).collect() };
        let tries = if self.quick { 1 } else { METHODS.len() };
        let mut found = None;
        let mut first_end = None; // where the first algorithm ended, for the analysis when nothing works
        let mut invalid: Vec<usize> = vec![];
        for k in 0..tries {
            self.put(vars, &start);
            self.attempt(k, vars, eqs, col, &mut rep.iterations);
            let (_, r, _) = self.rows(eqs, col, n);
            let done = hard(&r) < 1e-6;
            let bad = if done { broken(self) } else { vec![] };
            if done && bad.is_empty() {
                found = Some(k);
                break;
            }
            invalid.extend(bad);
            if k == 0 {
                first_end = Some(self.take(vars));
            }
        }
        if found.is_none() {
            self.put(vars, first_end.as_deref().unwrap_or(&start));
        }
        let (j, r, own) = self.rows(eqs, col, n);
        let mut err = hard(&r);
        let mut ok = found.is_some();
        // rank analysis of the rows, each scaled to length 1: which variables they fix, which rows depend on others
        let m = r.len();
        let (rank, determined, deps) = match &j {
            Jac::Dense(j) => {
                // QR of the transposed Jacobian, one column per residual row
                let cols: Vec<Vec<f64>> = (0..m)
                    .map(|i| {
                        let row = &j[i * n..(i + 1) * n];
                        let l = norm2(row).sqrt();
                        if l < 1e-12 {
                            vec![0.0; n]
                        } else {
                            row.iter().map(|x| x / l).collect()
                        }
                    })
                    .collect();
                let qr = Qr::new(cols, n, 1e-6);
                let det: Vec<bool> = qr.reach().iter().map(|x| *x > 1.0 - 1e-6).collect();
                let deps: Vec<(usize, Vec<(usize, f64)>)> =
                    (qr.rank..m).map(|p| (qr.piv[p], qr.combination(p).into_iter().enumerate().map(|(q, x)| (qr.piv[q], x)).collect())).collect();
                (qr.rank, det, deps)
            }
            Jac::Sparse(c) => {
                let e = Elim::new(c, 1e-6);
                (e.rank(), e.determined(), (0..e.dep.len()).map(|k| (e.dep[k].0, e.combination(k))).collect())
            }
        };
        rep.dof += n - rank;
        for (k, v) in vars.iter().enumerate() {
            rep.determined[*v] = determined[k];
        }
        // every dependent row and the independent rows it is made of form a group of constraints
        let mut groups: Vec<Vec<usize>> = vec![];
        for (p, c) in deps {
            let big = c.iter().map(|x| x.1.abs()).fold(0.0, f64::max);
            let mut g: Vec<usize> = vec![own[p]];
            g.extend(c.iter().filter(|(_, x)| x.abs() > 1e-8 * big && x.abs() > 1e-12).map(|(q, _)| own[*q]));
            g.sort();
            g.dedup();
            if !groups.contains(&g) {
                groups.push(g);
            }
        }
        let rows_of = |o: usize| own.iter().filter(|x| **x == o).count();
        let cand = pick(&groups, rows_of);
        if !cand.is_empty() && !ok {
            // without the candidates: if the rest converges and the candidates hold there, they only repeated the others
            let mut s2 = self.clone();
            s2.put(vars, &start);
            let keep: Vec<usize> = eqs.iter().copied().filter(|i| !cand.contains(&self.res[*i].1)).collect();
            let gone: Vec<usize> = eqs.iter().copied().filter(|i| cand.contains(&self.res[*i].1)).collect();
            let (_, r2, _) = s2.lm(vars, &keep, col, &mut rep.iterations, None);
            let (_, rc, _) = s2.rows(&gone, col, n);
            if hard(&r2) < 1e-6 && hard(&rc) < 1e-6 && broken(&s2).is_empty() {
                // the first attempt got stuck: the whole system holds after all
                self.put(vars, &s2.take(vars));
                err = hard(&r2).max(hard(&rc));
                ok = true;
                found = Some(0);
            }
        }
        rep.error = rep.error.max(err);
        if !ok {
            rep.solved = false;
            rep.invalid.extend(invalid);
        }
        rep.groups.extend(groups);
        rep.suggest.extend(cand.iter().copied());
        if ok {
            rep.redundant.extend(cand);
        } else {
            rep.conflicting.extend(cand.iter().copied());
            if cand.is_empty() {
                // nothing depends on anything: blame whatever is violated most
                let mut idx: Vec<usize> = (0..m).collect();
                idx.sort_by(|a, b| r[*b].abs().total_cmp(&r[*a].abs()));
                for i in idx.into_iter().take(3) {
                    if r[i].abs() > 1e-6 {
                        rep.conflicting.push(own[i]);
                    }
                }
            }
            self.put(vars, &start);
        }
        found
    }
}

/// Sweep of the arc counter-clockwise from a to b around c, in (0, 2π], as `sketch::arc_from` draws it.
pub fn sweep(c: [f64; 2], a: [f64; 2], b: [f64; 2]) -> f64 {
    let a0 = (a[1] - c[1]).atan2(a[0] - c[0]);
    let mut a1 = (b[1] - c[1]).atan2(b[0] - c[0]);
    while a1 <= a0 + 1e-9 {
        a1 += std::f64::consts::TAU;
    }
    a1 - a0
}

fn dot(a: &[f64], b: &[f64]) -> f64 {
    a.iter().zip(b).map(|(x, y)| x * y).sum()
}

/// Jᵀ r for J with `n` columns.
fn jt(j: &Jac, r: &[f64], n: usize) -> Vec<f64> {
    match j {
        Jac::Dense(j) => jt_dense(j, r, n),
        Jac::Sparse(c) => {
            let mut g = vec![0.0; n];
            for (p, rp) in r.iter().enumerate() {
                let (idx, val) = c.row(p);
                idx.iter().zip(val).for_each(|(k, v)| g[*k] += v * rp);
            }
            g
        }
    }
}

fn jt_dense(j: &[f64], r: &[f64], n: usize) -> Vec<f64> {
    let mut g = vec![0.0; n];
    for (p, rp) in r.iter().enumerate() {
        if *rp != 0.0 {
            g.iter_mut().zip(&j[p * n..(p + 1) * n]).for_each(|(x, y)| *x += y * rp);
        }
    }
    g
}

/// J v for J with `m` rows and `n` columns.
fn jv(j: &Jac, v: &[f64], m: usize, n: usize) -> Vec<f64> {
    match j {
        Jac::Dense(j) => (0..m).map(|p| dot(&j[p * n..(p + 1) * n], v)).collect(),
        Jac::Sparse(c) => (0..m)
            .map(|p| {
                let (idx, val) = c.row(p);
                idx.iter().zip(val).map(|(k, x)| x * v[*k]).sum()
            })
            .collect(),
    }
}

fn norm2(r: &[f64]) -> f64 {
    r.iter().map(|x| x * x).sum::<f64>()
}

fn hard(r: &[f64]) -> f64 {
    r.iter().map(|x| x.abs()).fold(0.0, f64::max)
}

/// Owners at or above this number belong to the geometry itself (the radius of an arc, a drag) and are never
/// suggested for removal.
pub const HELD: usize = usize::MAX - 1;

/// One constraint to remove per group, by the idea of FreeCAD's `identifyConflictingRedundantConstraints`
/// (planegcs/GCS.cpp): the one found in most groups not yet covered; then the one with fewer rows (it takes
/// fewer degrees of freedom away); then the one added last.
fn pick(groups: &[Vec<usize>], rows: impl Fn(usize) -> usize) -> Vec<usize> {
    let mut left: Vec<&Vec<usize>> = groups.iter().filter(|g| g.iter().any(|o| *o < HELD)).collect();
    let mut out = vec![];
    while !left.is_empty() {
        let mut best: Option<(usize, usize, usize)> = None; // (groups, rows, owner)
        for g in &left {
            for &o in g.iter().filter(|o| **o < HELD) {
                let k = left.iter().filter(|h| h.contains(&o)).count();
                let c = (k, rows(o), o);
                let better = match best {
                    None => true,
                    Some(b) => c.0 > b.0 || (c.0 == b.0 && (c.1 < b.1 || (c.1 == b.1 && c.2 > b.2))),
                };
                if better {
                    best = Some(c);
                }
            }
        }
        let o = best.unwrap().2;
        out.push(o);
        left.retain(|g| !g.contains(&o));
    }
    out.sort();
    out
}

/// Householder QR with column pivoting of a dense matrix given by its columns (each `n` long). Used for rank,
/// freedom and the groups of dependent constraints; small enough to keep without a library (decisions/0006).
struct Qr {
    n: usize,
    /// the columns after the reflections: rows above `rank` hold R
    cols: Vec<Vec<f64>>,
    /// column order: the first `rank` are independent
    piv: Vec<usize>,
    rank: usize,
    /// reflection vectors, the k-th acting on rows k..n
    h: Vec<Vec<f64>>,
}

impl Qr {
    fn new(mut cols: Vec<Vec<f64>>, n: usize, tol: f64) -> Qr {
        let m = cols.len();
        let mut piv: Vec<usize> = (0..m).collect();
        let mut h = vec![];
        let mut rank = 0;
        for k in 0..n.min(m) {
            // the column with most left below row k; on a tie the earlier one, so that later constraints are the dependent ones
            let mut t = k;
            let mut best = -1.0;
            for (q, &c) in piv.iter().enumerate().skip(k) {
                let s = norm2(&cols[c][k..]);
                if s > best * (1.0 + 1e-9) + 1e-300 {
                    best = s;
                    t = q;
                }
            }
            let s = best.max(0.0).sqrt();
            if s <= tol {
                break;
            }
            piv.swap(k, t);
            let mut v = cols[piv[k]][k..].to_vec();
            let alpha = if v[0] > 0.0 { -s } else { s };
            v[0] -= alpha;
            let beta = norm2(&v);
            if beta > 0.0 {
                for &c in &piv[k..] {
                    let col = &mut cols[c][k..];
                    let d: f64 = v.iter().zip(col.iter()).map(|(a, b)| a * b).sum::<f64>() * 2.0 / beta;
                    col.iter_mut().zip(&v).for_each(|(x, y)| *x -= d * y);
                }
            }
            h.push(v);
            rank += 1;
        }
        Qr { n, cols, piv, rank, h }
    }

    /// The coefficients that make the column at pivot position `p` from the independent ones (R11 c = R12).
    fn combination(&self, p: usize) -> Vec<f64> {
        let r = self.rank;
        let b = &self.cols[self.piv[p]];
        let mut c = vec![0.0; r];
        for i in (0..r).rev() {
            let mut s = b[i];
            for q in i + 1..r {
                s -= self.cols[self.piv[q]][i] * c[q];
            }
            c[i] = s / self.cols[self.piv[i]][i];
        }
        c
    }

    /// Per variable: the squared length of its unit vector projected on the space the rows span.
    /// 1 means the constraints fix that variable.
    fn reach(&self) -> Vec<f64> {
        let mut out = vec![0.0; self.n];
        for i in 0..self.rank {
            // i-th column of Q: the reflections applied to e_i in reverse order
            let mut e = vec![0.0; self.n];
            e[i] = 1.0;
            for k in (0..self.rank).rev() {
                let v = &self.h[k];
                let beta = norm2(v);
                if beta == 0.0 {
                    continue;
                }
                let d: f64 = v.iter().zip(&e[k..]).map(|(a, b)| a * b).sum::<f64>() * 2.0 / beta;
                e[k..].iter_mut().zip(v).for_each(|(x, y)| *x -= d * y);
            }
            out.iter_mut().zip(&e).for_each(|(o, x)| *o += x * x);
        }
        out
    }
}

/// Minimum-norm or least-squares step of J dx = r, whichever system is smaller.
fn step(j: &Jac, r: &[f64], n: usize, lam: f64) -> Vec<f64> {
    match j {
        Jac::Dense(j) => step_dense(j, r, n, lam),
        Jac::Sparse(c) => step_sparse(c, r, lam),
    }
}

fn step_dense(j: &[f64], r: &[f64], n: usize, lam: f64) -> Vec<f64> {
    let m = r.len();
    if m <= n {
        let mut a = vec![0.0; m * m];
        for p in 0..m {
            for q in 0..=p {
                let s: f64 = j[p * n..(p + 1) * n].iter().zip(&j[q * n..(q + 1) * n]).map(|(a, b)| a * b).sum();
                a[p * m + q] = s;
                a[q * m + p] = s;
            }
        }
        let y = chol(a, r.to_vec(), m, lam);
        let mut dx = vec![0.0; n];
        for p in 0..m {
            for k in 0..n {
                dx[k] += j[p * n + k] * y[p];
            }
        }
        dx
    } else {
        let mut a = vec![0.0; n * n];
        let mut b = vec![0.0; n];
        for p in 0..m {
            let row = &j[p * n..(p + 1) * n];
            for x in 0..n {
                if row[x] == 0.0 {
                    continue;
                }
                b[x] += row[x] * r[p];
                for y in 0..n {
                    a[x * n + y] += row[x] * row[y];
                }
            }
        }
        chol(a, b, n, lam)
    }
}

fn chol(mut a: Vec<f64>, mut b: Vec<f64>, n: usize, lam: f64) -> Vec<f64> {
    let dmax = (0..n).map(|i| a[i * n + i]).fold(0.0, f64::max).max(1e-12);
    for i in 0..n {
        a[i * n + i] += lam * dmax + 1e-13 * dmax;
    }
    for i in 0..n {
        for k in 0..=i {
            let mut s = a[i * n + k];
            for t in 0..k {
                s -= a[i * n + t] * a[k * n + t];
            }
            if i == k {
                a[i * n + i] = s.max(1e-14 * dmax).sqrt();
            } else {
                a[i * n + k] = s / a[k * n + k];
            }
        }
    }
    for i in 0..n {
        let mut s = b[i];
        for t in 0..i {
            s -= a[i * n + t] * b[t];
        }
        b[i] = s / a[i * n + i];
    }
    for i in (0..n).rev() {
        let mut s = b[i];
        for t in i + 1..n {
            s -= a[t * n + i] * b[t];
        }
        b[i] = s / a[i * n + i];
    }
    b
}

/// Components with at least this many free variables are solved and analysed with sparse linear algebra
/// (decisions/0006, 0049); smaller ones keep the dense code: as fast there, and their answers stay exactly as they were.
pub const SPARSE_MIN_VARS: usize = 60;

/// The Jacobian of a component: dense rows of `n` for a small one, sparse rows for a large one.
enum Jac {
    Dense(Vec<f64>),
    Sparse(Csr),
}

/// A sparse matrix by rows, the entries of each row sorted by column.
#[derive(Clone)]
struct Csr {
    /// columns
    n: usize,
    ptr: Vec<usize>,
    idx: Vec<usize>,
    val: Vec<f64>,
}

impl Csr {
    fn push(&mut self, row: &[(usize, f64)]) {
        for (k, v) in row {
            self.idx.push(*k);
            self.val.push(*v);
        }
        self.ptr.push(self.idx.len());
    }
    fn rows(&self) -> usize {
        self.ptr.len() - 1
    }
    fn row(&self, p: usize) -> (&[usize], &[f64]) {
        let (a, b) = (self.ptr[p], self.ptr[p + 1]);
        (&self.idx[a..b], &self.val[a..b])
    }
    /// Jᵀ r
    fn tmul(&self, r: &[f64]) -> Vec<f64> {
        let mut g = vec![0.0; self.n];
        for (p, rp) in r.iter().enumerate() {
            let (idx, val) = self.row(p);
            idx.iter().zip(val).for_each(|(k, v)| g[*k] += v * rp);
        }
        g
    }
    /// The transposed matrix, again by rows.
    fn t(&self) -> Csr {
        let m = self.rows();
        let mut ptr = vec![0; self.n + 1];
        self.idx.iter().for_each(|k| ptr[k + 1] += 1);
        (0..self.n).for_each(|k| ptr[k + 1] += ptr[k]);
        let (mut idx, mut val) = (vec![0; self.idx.len()], vec![0.0; self.idx.len()]);
        let mut at = ptr.clone();
        for p in 0..m {
            let (i, v) = self.row(p);
            for (k, x) in i.iter().zip(v) {
                idx[at[*k]] = p;
                val[at[*k]] = *x;
                at[*k] += 1;
            }
        }
        Csr { n: m, ptr, idx, val }
    }
}

/// The step of `step` for a sparse Jacobian: the same normal equations, J Jᵀ y = r with dx = Jᵀ y when there are no
/// more rows than variables, Jᵀ J dx = Jᵀ r otherwise, with the same damping, by the sparse Cholesky of `faer`.
/// A factorisation that fails (the matrix is not positive enough) is tried again with a hundred times more damping.
fn step_sparse(c: &Csr, r: &[f64], lam: f64) -> Vec<f64> {
    use faer::linalg::solvers::Solve;
    use faer::sparse::{SparseColMat, Triplet};
    let ct = c.t();
    let small = c.rows() <= c.n;
    // the Gram matrix of the rows of `a`: (a aᵀ)[p][q] = Σ a[p][x] a[q][x], the columns of `a` being the rows of `at`
    let (a, at) = if small { (c, &ct) } else { (&ct, c) };
    let k = a.rows();
    let (mut acc, mut on, mut list) = (vec![0.0; k], vec![false; k], vec![]);
    let (mut tri, mut diag) = (vec![], vec![0usize; k]);
    for p in 0..k {
        on[p] = true;
        list.push(p);
        let (i, v) = a.row(p);
        for (x, vx) in i.iter().zip(v) {
            let (iq, wq) = at.row(*x);
            for (q, w) in iq.iter().zip(wq) {
                if *q <= p {
                    if !on[*q] {
                        on[*q] = true;
                        list.push(*q);
                    }
                    acc[*q] += vx * w;
                }
            }
        }
        for q in list.drain(..) {
            if q == p {
                diag[p] = tri.len();
            }
            tri.push(Triplet::new(p, q, acc[q]));
            acc[q] = 0.0;
            on[q] = false;
        }
    }
    let dmax = diag.iter().map(|d| tri[*d].val).fold(0.0, f64::max).max(1e-12);
    let b: Vec<f64> = if small { r.to_vec() } else { c.tmul(r) };
    let mut damp = lam + 1e-13;
    for _ in 0..5 {
        let mut t = tri.clone();
        diag.iter().for_each(|d| t[*d].val += damp * dmax);
        let llt = SparseColMat::<usize, f64>::try_new_from_triplets(k, k, &t).ok().and_then(|m| m.sp_cholesky(faer::Side::Lower).ok());
        if let Some(llt) = llt {
            let mut y = faer::Mat::<f64>::from_fn(k, 1, |i, _| b[i]);
            llt.solve_in_place(y.as_mut());
            let y: Vec<f64> = (0..k).map(|i| y[(i, 0)]).collect();
            return if small { c.tmul(&y) } else { y };
        }
        damp *= 100.0;
    }
    vec![0.0; c.n]
}

/// Gaussian elimination of sparse rows for the rank analysis of a large component (decisions/0049): the rows, each
/// scaled to length 1, are taken in order; one that the earlier independent rows reduce to nothing (left shorter than
/// `tol`) depends on them, any other becomes independent with its largest entry as the pivot. Faer's sparse QR is not
/// rank-revealing, so this takes the place of the pivoted dense QR of `Qr` and gives the same answers.
struct Elim {
    n: usize,
    /// the independent rows reduced: pivot column, pivot value, entries by column (the pivot among them)
    u: Vec<(usize, f64, Vec<(usize, f64)>)>,
    /// the row each independent one came from
    ind: Vec<usize>,
    /// how each independent row was reduced: (earlier independent row, multiplier)
    l: Vec<Vec<(usize, f64)>>,
    /// the dependent rows and their multipliers over the independent ones
    dep: Vec<(usize, Vec<(usize, f64)>)>,
    /// per column: the independent row it is the pivot of, or `usize::MAX`
    owner: Vec<usize>,
}

impl Elim {
    fn new(c: &Csr, tol: f64) -> Elim {
        let n = c.n;
        let mut e = Elim { n, u: vec![], ind: vec![], l: vec![], dep: vec![], owner: vec![usize::MAX; n] };
        let (mut w, mut on, mut nz) = (vec![0.0; n], vec![false; n], vec![]);
        for p in 0..c.rows() {
            let (idx, val) = c.row(p);
            let len = norm2(val).sqrt();
            let mut heap = std::collections::BinaryHeap::new();
            if len >= 1e-12 {
                for (k, v) in idx.iter().zip(val) {
                    w[*k] = v / len;
                    on[*k] = true;
                    nz.push(*k);
                    if e.owner[*k] != usize::MAX {
                        heap.push(std::cmp::Reverse(e.owner[*k]));
                    }
                }
            }
            // earlier independent rows first: each has no entries in the pivot columns of those before it
            let mut mult = vec![];
            while let Some(std::cmp::Reverse(i)) = heap.pop() {
                let (pc, pv, row) = &e.u[i];
                let f = w[*pc] / pv;
                if f == 0.0 {
                    continue;
                }
                mult.push((i, f));
                for (k, v) in row {
                    if !on[*k] {
                        on[*k] = true;
                        nz.push(*k);
                        if e.owner[*k] != usize::MAX {
                            heap.push(std::cmp::Reverse(e.owner[*k]));
                        }
                    }
                    w[*k] -= f * v;
                }
                w[*pc] = 0.0;
            }
            let left: Vec<usize> = nz.iter().copied().filter(|k| e.owner[*k] == usize::MAX).collect();
            let rest = left.iter().map(|k| w[*k] * w[*k]).sum::<f64>().sqrt();
            if rest <= tol {
                e.dep.push((p, mult));
            } else {
                let big = left.iter().map(|k| w[*k].abs()).fold(0.0, f64::max);
                let pc = *left.iter().find(|k| w[**k].abs() == big).unwrap();
                let mut row: Vec<(usize, f64)> = left.iter().filter(|k| w[**k].abs() > 1e-15 * big).map(|k| (*k, w[*k])).collect();
                row.sort_by_key(|x| x.0);
                e.owner[pc] = e.u.len();
                e.u.push((pc, w[pc], row));
                e.ind.push(p);
                e.l.push(mult);
            }
            for k in nz.drain(..) {
                w[k] = 0.0;
                on[k] = false;
            }
        }
        e
    }

    fn rank(&self) -> usize {
        self.u.len()
    }

    /// The coefficients that make the k-th dependent row from the original independent rows: with A = L U for the
    /// independent rows, a = mᵀ U = mᵀ L⁻¹ A, so the coefficients solve Lᵀ c = m.
    fn combination(&self, k: usize) -> Vec<(usize, f64)> {
        let mut c = vec![0.0; self.rank()];
        self.dep[k].1.iter().for_each(|(i, f)| c[*i] = *f);
        for i in (0..self.rank()).rev() {
            if c[i] != 0.0 {
                for (j, f) in &self.l[i] {
                    c[*j] -= f * c[i];
                }
            }
        }
        c.iter().enumerate().filter(|x| *x.1 != 0.0).map(|(i, x)| (self.ind[i], *x)).collect()
    }

    /// Per column: the rows fix that variable. The null space is written over the free columns (those that are no
    /// pivot) by back substitution; a variable is fixed when it does not depend on them, as `Qr::reach` near 1.
    fn determined(&self) -> Vec<bool> {
        let n = self.n;
        let mut nul: Vec<Vec<(usize, f64)>> = (0..n).map(|k| if self.owner[k] == usize::MAX { vec![(k, 1.0)] } else { vec![] }).collect();
        let (mut acc, mut on, mut list) = (vec![0.0; n], vec![false; n], vec![]);
        for (pc, pv, row) in self.u.iter().rev() {
            for (k, v) in row.iter().filter(|x| x.0 != *pc) {
                for (f, x) in &nul[*k] {
                    if !on[*f] {
                        on[*f] = true;
                        list.push(*f);
                    }
                    acc[*f] -= v * x / pv;
                }
            }
            let mut out = vec![];
            for f in list.drain(..) {
                if acc[f].abs() > 1e-12 {
                    out.push((f, acc[f]));
                }
                acc[f] = 0.0;
                on[f] = false;
            }
            nul[*pc] = out;
        }
        (0..n).map(|k| self.owner[k] != usize::MAX && nul[k].iter().map(|x| x.1 * x.1).sum::<f64>() < 1e-6).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rectangle_with_dimensions() {
        let mut s = System::default();
        let p: Vec<Pt> = [[0.1, 0.2], [9.0, -0.3], [11.0, 6.0], [-1.0, 5.0]].iter().map(|p| s.point(*p)).collect();
        s.x[p[0]] = 0.0;
        s.x[p[0] + 1] = 0.0;
        s.fix(p[0]);
        s.fix(p[0] + 1);
        s.add(Res::EqY(p[0], p[1]), 0);
        s.add(Res::EqX(p[1], p[2]), 1);
        s.add(Res::EqY(p[2], p[3]), 2);
        s.add(Res::EqX(p[3], p[0]), 3);
        let mut free = s.clone();
        assert_eq!(free.solve().dof, 2);
        s.add(Res::Dist(p[0], p[1], 20.0), 4);
        s.add(Res::Dist(p[1], p[2], 7.0), 5);
        let r = s.solve();
        assert!(r.solved && r.dof == 0 && r.redundant.is_empty(), "{r:?}");
        assert!((s.pt(p[2])[0] - 20.0).abs() < 1e-8 && (s.pt(p[2])[1] - 7.0).abs() < 1e-8);
        s.add(Res::Parallel(p[0], p[1], p[2], p[3]), 6);
        assert_eq!(s.solve().redundant, vec![6]);
        s.add(Res::Dist(p[3], p[2], 25.0), 7);
        let r = s.solve();
        assert!(!r.solved && r.conflicting.contains(&7), "{r:?}");
    }

    /// a 20 x 7 rectangle with one corner at the origin: horizontal and vertical sides, two sizes
    fn rectangle(s: &mut System, p0: [f64; 2]) -> Vec<Pt> {
        let p: Vec<Pt> = [p0, [p0[0] + 19.0, p0[1] - 0.3], [p0[0] + 21.0, p0[1] + 6.0], [p0[0] - 1.0, p0[1] + 7.5]].iter().map(|p| s.point(*p)).collect();
        s.fix(p[0]);
        s.fix(p[0] + 1);
        let o = s.res.len();
        s.add(Res::EqY(p[0], p[1]), o);
        s.add(Res::EqX(p[1], p[2]), o + 1);
        s.add(Res::EqY(p[2], p[3]), o + 2);
        s.add(Res::EqX(p[3], p[0]), o + 3);
        s.add(Res::Dist(p[0], p[1], 20.0), o + 4);
        s.add(Res::Dist(p[1], p[2], 7.0), o + 5);
        p
    }

    #[test]
    fn redundant_parallel_is_one_group() {
        let mut s = System::default();
        let p = rectangle(&mut s, [0.0, 0.0]);
        s.add(Res::Parallel(p[0], p[1], p[2], p[3]), 6);
        let r = s.solve();
        assert!(r.solved && r.dof == 0, "{r:?}");
        assert_eq!(r.groups.len(), 1, "{r:?}");
        assert!((3..=5).contains(&r.groups[0].len()) && r.groups[0].contains(&6), "{r:?}");
        assert_eq!(r.suggest, vec![6]);
        assert_eq!(r.redundant, vec![6]);
        assert!(r.conflicting.is_empty());
    }

    #[test]
    fn conflicting_size_is_suggested() {
        let mut s = System::default();
        let p = rectangle(&mut s, [0.0, 0.0]);
        s.add(Res::Dist(p[3], p[2], 25.0), 6);
        let r = s.solve();
        assert!(!r.solved, "{r:?}");
        assert_eq!(r.suggest, vec![6], "{r:?}");
        assert!(r.conflicting.contains(&6) && r.redundant.is_empty(), "{r:?}");
        let g = r.groups.iter().find(|g| g.contains(&6)).expect("a group with the conflicting size");
        assert!(g.contains(&4), "the other horizontal size is in the group: {r:?}");
    }

    #[test]
    fn two_components_two_groups() {
        let mut s = System::default();
        let a = rectangle(&mut s, [0.0, 0.0]);
        s.add(Res::Parallel(a[0], a[1], a[2], a[3]), 6);
        let b = rectangle(&mut s, [50.0, 0.0]);
        s.add(Res::Parallel(b[1], b[2], b[3], b[0]), 13);
        let r = s.solve();
        assert!(r.solved && r.dof == 0, "{r:?}");
        assert_eq!(r.groups.len(), 2, "{r:?}");
        assert_eq!(r.suggest, vec![6, 13]);
        assert_eq!(r.redundant, vec![6, 13]);
    }

    #[test]
    fn qr_rank_and_combination() {
        // columns: e0, e1, e0 + 2 e1
        let q = Qr::new(vec![vec![1.0, 0.0, 0.0], vec![0.0, 1.0, 0.0], vec![1.0, 2.0, 0.0]], 3, 1e-9);
        assert_eq!(q.rank, 2);
        let reach = q.reach();
        assert!((reach[0] - 1.0).abs() < 1e-12 && (reach[1] - 1.0).abs() < 1e-12 && reach[2].abs() < 1e-12);
        let dep = q.piv[2];
        let c = q.combination(2);
        let mut v = [0.0; 3];
        for (k, x) in c.iter().enumerate() {
            let col = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [1.0, 2.0, 0.0]][q.piv[k]];
            (0..3).for_each(|i| v[i] += x * col[i]);
        }
        let want = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [1.0, 2.0, 0.0]][dep];
        assert!((0..3).all(|i| (v[i] - want[i]).abs() < 1e-12), "{v:?} {want:?}");
    }

    #[test]
    fn circle_tangent_to_two_lines() {
        let mut s = System::default();
        let o = s.point([0., 0.]);
        let a = s.point([10., 0.]);
        let b = s.point([0., 10.]);
        for p in [o, a, b] {
            s.fix(p);
            s.fix(p + 1);
        }
        let c = s.point([3., 2.]);
        let r = s.var(1.0);
        s.add(Res::TangentLine(o, a, c, Rad::Var(r), 1.0), 0);
        s.add(Res::TangentLine(o, b, c, Rad::Var(r), -1.0), 1);
        s.add(Res::Radius(Rad::Var(r), 2.5), 2);
        let rep = s.solve();
        assert!(rep.solved && rep.dof == 0, "{rep:?}");
        assert!((s.pt(c)[0] - 2.5).abs() < 1e-8 && (s.pt(c)[1] - 2.5).abs() < 1e-8);
    }

    #[test]
    fn angle_passes_through_wrap() {
        let mut s = System::default();
        let o = s.point([0., 0.]);
        let a = s.point([10., 0.]);
        let b = s.point([10., 1.]);
        for p in [o, a] {
            s.fix(p);
            s.fix(p + 1);
        }
        s.add(Res::Angle(o, a, o, b, 120.0), 0);
        s.add(Res::Dist(o, b, 10.0), 1);
        let rep = s.solve();
        assert!(rep.solved, "{rep:?}");
        assert!((s.pt(b)[0] + 5.0).abs() < 1e-7 && s.pt(b)[1] > 8.0, "{:?}", s.pt(b));
    }

    /// An open chain of five links from the origin: every length and every turn given, the first link at 20° to x.
    fn chain(start: &[[f64; 2]]) -> System {
        let mut s = System::default();
        let x0 = s.point([0., 0.]);
        let ax = s.point([1., 0.]);
        for v in [x0, x0 + 1, ax, ax + 1] {
            s.fix(v);
        }
        let mut p = vec![x0];
        p.extend(start.iter().map(|q| s.point(*q)));
        s.add(Res::Angle(x0, ax, p[0], p[1], 20.0), 0);
        for i in 0..5 {
            s.add(Res::Dist(p[i], p[i + 1], 10.0 + 3.0 * i as f64), 1 + i);
        }
        for (i, t) in [150.0, -100.0, 120.0, 170.0].into_iter().enumerate() {
            s.add(Res::Angle(p[i], p[i + 1], p[i + 1], p[i + 2], t), 6 + i);
        }
        s
    }

    #[test]
    fn fallbacks_solve_what_lm_does_not() {
        // starts where LM stalls in a local minimum (found by random search over this chain)
        for (start, want) in [
            ([[-14.227326963156901, -21.36511638464793], [12.40213928891584, -24.22162178501955], [-9.241029790406083, 10.8642206819699], [-4.166493545561187, -0.09120194181717167], [-6.731758828782775, 29.669019001841768]], "dogleg"),
            ([[11.075526539732188, -13.863538247295992], [4.896122414619608, -6.7985960628756885], [-17.516154115063834, 1.0821494273019594], [-7.0015670406459325, 16.061419850789985], [27.507749091467264, 27.57096803939487]], "bfgs"),
            ([[1.5883863636398865, 21.482656219067138], [-18.223210230920557, 26.058416217397674], [-21.67591461135285, 2.5656429024099725], [-6.624770453854911, -15.723850679391255], [-12.167150394050392, -9.295856625868542]], "augmented"),
        ] {
            let mut quick = chain(&start);
            quick.quick = true;
            let r = quick.solve();
            assert!(!r.solved && r.method.is_empty(), "LM alone fails from here: {r:?}");
            assert_eq!(quick.x[4..].iter().zip(start.iter().flatten()).filter(|(a, b)| a != b).count(), 0, "and leaves the geometry alone");
            let mut s = chain(&start);
            let r = s.solve();
            assert!(r.solved && r.dof == 0, "{r:?}");
            assert_eq!(r.method, want);
            // the first link really is at 20° and 10 long
            let p = s.pt(4);
            assert!((p[0] - 10.0 * 20f64.to_radians().cos()).abs() < 1e-7 && (p[1] - 10.0 * 20f64.to_radians().sin()).abs() < 1e-7, "{p:?}");
        }
    }

    #[test]
    fn a_flipped_arc_is_refused() {
        // arc around a fixed centre from (10, 0) to (5, 8.66); its end has to go to (8, -6): only solution turns it inside out
        let mut s = System::default();
        let c = s.point([0., 0.]);
        s.fix(c);
        s.fix(c + 1);
        let a = s.point([10., 0.]);
        let b = s.point([5., 8.660254]);
        s.fix(a);
        s.fix(a + 1);
        s.add(Res::EqLen(c, a, c, b), HELD);
        s.add(Res::DistX(c, b, 8.0), 0);
        s.add(Res::DistY(b, c, 6.0), 1);
        let k = s.check(Check::ArcSense(c, a, b, sweep([0., 0.], [10., 0.], [5., 8.660254])));
        let r = s.solve();
        assert!(!r.solved && r.invalid == vec![k] && r.method.is_empty(), "{r:?}");
        assert_eq!(s.pt(b), [5., 8.660254]);
        // without the check the same system solves
        s.checks.clear();
        assert!(s.solve().solved);
    }

    fn fixed(s: &mut System, p: [f64; 2]) -> Pt {
        let q = s.point(p);
        s.fix(q);
        s.fix(q + 1);
        q
    }

    /// a common point of two curves, on both, where their normals make an angle (the nearer of `deg` and `deg - 180`)
    fn touch(s: &mut System, c1: Curve2, c2: Curve2, at: [f64; 2], deg: f64, o: usize) -> Pt {
        let p = s.point(at);
        s.add(Res::OnCurve(p, c1, None), o);
        s.add(Res::OnCurve(p, c2, None), o);
        let now = s.normals_angle(c1, c2, p);
        let d = if (now - deg).abs().min(360.0 - (now - deg).abs()) <= 90.0 { deg } else { deg - 180.0 };
        s.add(Res::AngleViaPoint(c1, c2, p, d), o);
        p
    }

    #[test]
    fn ellipse_tangent_to_two_lines_and_a_circle() {
        let mut s = System::default();
        let (o, x, y) = (fixed(&mut s, [0., 0.]), fixed(&mut s, [10., 0.]), fixed(&mut s, [0., 10.]));
        let cc = fixed(&mut s, [25., 3.]);
        let r = s.var(5.0);
        s.fix(r);
        let c = s.point([9., 4.]);
        let m = s.point([18., 4.5]);
        let rb = s.var(2.5);
        let e = Curve2::Ellipse { c, m, rb };
        s.add(Res::Radius(Rad::Var(rb), 3.0), 0);
        s.add(Res::EqY(c, m), 1);
        touch(&mut s, Curve2::Line(o, x), e, [9., 0.5], 0.0, 2);
        touch(&mut s, Curve2::Line(o, y), e, [0.5, 4.], 0.0, 3);
        touch(&mut s, Curve2::Circle(cc, Rad::Var(r)), e, [19., 3.5], 0.0, 4);
        let rep = s.solve();
        assert!(rep.solved && rep.dof == 0, "{rep:?}");
        let (c, m) = (s.pt(c), s.pt(m));
        assert!((c[0] - 10.).abs() < 1e-7 && (c[1] - 3.).abs() < 1e-7, "{c:?}");
        assert!((m[0] - 20.).abs() < 1e-7 && (m[1] - 3.).abs() < 1e-7, "{m:?}");
    }

    #[test]
    fn a_point_on_an_ellipse_is_dragged_along_it() {
        let mut s = System::default();
        let (c, m) = (fixed(&mut s, [0., 0.]), fixed(&mut s, [10., 0.]));
        let rb = s.var(5.0);
        s.fix(rb);
        let e = Curve2::Ellipse { c, m, rb };
        // one by the equation through the foci, one by its parameter
        let p = s.point([8., 3.]);
        s.add(Res::OnCurve(p, e, None), 0);
        let q = s.point([8., -3.]);
        let u = s.var(-0.6);
        s.add(Res::OnCurve(q, e, Some(u)), 1);
        assert!(s.solve().solved);
        assert!(s.off(e, s.pt(p)).abs() < 1e-7 && s.off(e, s.pt(q)).abs() < 1e-7);
        for (k, to) in [(p, [0., 20.]), (q, [-20., 0.])] {
            s.add(Res::Pull(k, to[0], to[1], 0.02), HELD);
            s.solve();
            s.res.pop();
            let rep = s.solve();
            assert!(rep.solved && rep.dof == 2, "{rep:?}");
        }
        // the dragged points went round to the top and to the far end
        let (p, q) = (s.pt(p), s.pt(q));
        assert!(p[0].abs() < 0.05 && (p[1] - 5.).abs() < 1e-3, "{p:?}");
        assert!((q[0] + 10.).abs() < 1e-3 && q[1].abs() < 0.1, "{q:?}");
        assert!(s.off(e, p).abs() < 1e-7 && s.off(e, q).abs() < 1e-7);
    }

    #[test]
    fn a_line_square_to_an_ellipse_at_a_shared_point() {
        let mut s = System::default();
        let (c, m) = (fixed(&mut s, [0., 0.]), fixed(&mut s, [10., 0.]));
        let rb = s.var(5.0);
        s.fix(rb);
        let e = Curve2::Ellipse { c, m, rb };
        let x6 = fixed(&mut s, [6., 0.]);
        let a = s.point([6.5, 3.5]);
        let b = s.point([8., 8.]);
        s.add(Res::OnCurve(a, e, None), 0);
        s.add(Res::EqX(a, x6), 1);
        s.add(Res::Dist(a, b, 5.0), 2);
        let now = s.normals_angle(Curve2::Line(a, b), e, a);
        assert!((now + 90.).abs() < 45.0, "{now}");
        s.add(Res::AngleViaPoint(Curve2::Line(a, b), e, a, -90.0), 3);
        let rep = s.solve();
        assert!(rep.solved && rep.dof == 0, "{rep:?}");
        let (a, b) = (s.pt(a), s.pt(b));
        assert!((a[0] - 6.).abs() < 1e-9 && (a[1] - 4.).abs() < 1e-7, "{a:?}");
        // the line runs along the normal of the ellipse there: (x/a², y/b²) = (0.06, 0.16)
        let n = s.normal_now(e, a);
        let d = [b[0] - a[0], b[1] - a[1]];
        assert!((d[0] * n[1] - d[1] * n[0]).abs() < 1e-7 && d[0] * n[0] + d[1] * n[1] > 0.0, "{d:?} {n:?}");
    }

    /// What raising `W` costs: `cargo test --release -p tenon-core --lib time_of_a_large_sketch -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn time_of_a_large_sketch() {
        let mut s = System::default();
        for k in 0..150 {
            rectangle(&mut s, [k as f64 * 30.0, (k % 7) as f64]);
        }
        let t = std::time::Instant::now();
        for _ in 0..20 {
            let mut c = s.clone();
            assert!(c.solve().solved);
        }
        println!("W = {W}: {:?} per solve", t.elapsed() / 20);
    }

    fn cubic(s: &mut System, poles: &[[f64; 2]], weights: Vec<f64>) -> usize {
        let poles = poles.iter().map(|p| s.point(*p)).collect();
        s.spline(Spline { poles, weights, knots: vec![0., 0., 0., 0., 0.5, 1., 1., 1., 1.], degree: 3 })
    }
    const POLES: [[f64; 2]; 5] = [[0., 0.], [3., 4.], [7., 5.], [10., 1.], [14., 2.]];

    #[test]
    fn spline_points_and_normals_match_the_kernel() {
        let mut s = System::default();
        let w = vec![1., 2., 0.5, 1.5, 1.];
        let sp = cubic(&mut s, &POLES, w.clone());
        let u = s.var(0.0);
        let k = Curve2::BSpline { s: sp, u };
        let c = tenon_kernel::Curve::Bspline { degree: 3, poles: POLES.to_vec(), weights: w, knots: s.splines[sp].knots.clone() };
        let pts = c.sample();
        let n = pts.len() - 1;
        for (i, q) in pts.iter().enumerate() {
            let t = i as f64 / n as f64;
            let p = s.curve_point(k, t);
            assert!((p[0] - q[0]).hypot(p[1] - q[1]) < 1e-9, "{t}: {p:?} {q:?}");
            // the normal is square to the curve
            s.x[u] = t;
            let (a, b) = (s.curve_point(k, t - 1e-6), s.curve_point(k, t + 1e-6));
            let nn = s.normal_now(k, p);
            let d = [b[0] - a[0], b[1] - a[1]];
            let cos = (d[0] * nn[0] + d[1] * nn[1]) / d[0].hypot(d[1]) / nn[0].hypot(nn[1]);
            assert!(cos.abs() < 1e-6, "{t}: {cos}");
        }
        assert!((s.curve_point(k, 0.0)[0] - POLES[0][0]).abs() < 1e-12);
        assert!((s.curve_point(k, 1.0)[0] - POLES[4][0]).abs() < 1e-12);
    }

    #[test]
    fn a_spline_end_turns_tangent_to_an_arc() {
        let mut s = System::default();
        let c = fixed(&mut s, [-5., 0.]);
        let a = fixed(&mut s, [-5., -5.]);
        let sp = cubic(&mut s, &POLES, vec![]);
        let poles = s.splines[sp].poles.clone();
        // the arc ends at the first pole; the last pole stays where it is
        let b = poles[0];
        s.fix(poles[4]);
        s.fix(poles[4] + 1);
        s.add(Res::EqLen(c, a, c, b), 0);
        let u0 = s.var(0.0);
        s.fix(u0);
        let (arc, k) = (Curve2::Arc(c, a, b), Curve2::BSpline { s: sp, u: u0 });
        let now = s.normals_angle(arc, k, b);
        let t = if now.abs() <= 90.0 { 0.0 } else { -180.0 };
        s.add(Res::AngleViaPoint(arc, k, b, t), 1);
        let rep = s.solve();
        assert!(rep.solved, "{rep:?}");
        // the arc's tangent at its end runs along the first leg of the poles
        let (pc, pb, p1) = (s.pt(c), s.pt(b), s.pt(poles[1]));
        let (r, l) = ([pb[0] - pc[0], pb[1] - pc[1]], [p1[0] - pb[0], p1[1] - pb[1]]);
        let ang = (r[0] * l[0] + r[1] * l[1]).atan2(r[0] * l[1] - r[1] * l[0]).abs();
        assert!(ang < 1e-6 || (std::f64::consts::PI - ang) < 1e-6, "{ang}");
        assert!(((pb[0] - pc[0]).hypot(pb[1] - pc[1]) - 5.).abs() < 1e-9);
    }

    #[test]
    fn a_point_on_a_spline_is_dragged_along_it() {
        let mut s = System::default();
        let sp = cubic(&mut s, &POLES, vec![1., 1., 3., 1., 1.]);
        for p in s.splines[sp].poles.clone() {
            s.fix(p);
            s.fix(p + 1);
        }
        let p = s.point([6., 3.]);
        let u = s.var(0.4);
        let k = Curve2::BSpline { s: sp, u };
        s.add(Res::OnCurve(p, k, None), 0);
        assert!(s.solve().solved);
        let mut last = s.val(u);
        for to in [[9., 8.], [12., 8.], [13., 2.5]] {
            s.add(Res::Pull(p, to[0], to[1], 0.02), HELD);
            s.solve();
            s.res.pop();
            let rep = s.solve();
            assert!(rep.solved && rep.dof == 1, "{rep:?}");
            let q = s.curve_point(k, s.val(u));
            assert!((q[0] - s.pt(p)[0]).hypot(q[1] - s.pt(p)[1]) < 1e-9);
            assert!(s.val(u) > last, "{} {last}", s.val(u));
            last = s.val(u);
        }
        assert!(s.pt(p)[0] > 12.0, "{:?}", s.pt(p));
    }

    /// `k` rectangles 20 × 12 linked into one component, as `examples/big_sketch.rs` draws them, a little off: each
    /// placed from its left or lower neighbour. Every 5th repeats a constraint (parallel sides); every 4th has no
    /// height (one degree of freedom); with `conflict` the 7th and the 23rd get diagonals that cannot hold.
    fn grid(k: usize, conflict: bool) -> System {
        let mut s = System::default();
        let o = fixed(&mut s, [0., 0.]);
        let cols = (k as f64).sqrt().ceil() as usize;
        let mut corner = vec![];
        for i in 0..k {
            let (x, y) = ((i % cols) as f64 * 30.0, (i / cols) as f64 * 20.0);
            let w = |j: usize| ((i * 7 + j * 13) % 11) as f64 * 0.05 - 0.25;
            let p: Vec<Pt> = [[x, y], [x + 20.0, y], [x + 20.0, y + 12.0], [x, y + 12.0]].iter().enumerate().map(|(j, q)| s.point([q[0] + w(j), q[1] - w(j + 1)])).collect();
            let add = |s: &mut System, r: Res| {
                let o = s.res.len();
                s.add(r, o);
            };
            add(&mut s, Res::EqY(p[0], p[1]));
            add(&mut s, Res::EqX(p[1], p[2]));
            add(&mut s, Res::EqY(p[2], p[3]));
            add(&mut s, Res::EqX(p[3], p[0]));
            add(&mut s, Res::Dist(p[0], p[1], 20.0));
            if i % 4 != 1 {
                add(&mut s, Res::Dist(p[1], p[2], 12.0));
            }
            if i == 0 {
                add(&mut s, Res::EqX(o, p[0]));
                add(&mut s, Res::EqY(o, p[0]));
            } else if i % cols > 0 {
                add(&mut s, Res::EqY(corner[i - 1], p[0]));
                add(&mut s, Res::DistX(corner[i - 1], p[0], 30.0));
            } else {
                add(&mut s, Res::EqX(corner[i - cols], p[0]));
                add(&mut s, Res::DistY(corner[i - cols], p[0], 20.0));
            }
            if i % 5 == 2 {
                add(&mut s, Res::Parallel(p[0], p[1], p[2], p[3]));
            }
            if conflict && (i == 7 || i == 23) {
                add(&mut s, Res::Dist(p[0], p[2], 25.0));
            }
            corner.push(p[0]);
        }
        s
    }

    #[test]
    fn dense_and_sparse_paths_agree() {
        for conflict in [false, true] {
            let mut dense = grid(40, conflict);
            let mut sparse = dense.clone();
            dense.sparse = Some(false);
            sparse.sparse = Some(true);
            let (a, b) = (dense.solve(), sparse.solve());
            let sorted = |g: &Vec<Vec<usize>>| {
                let mut g = g.clone();
                g.sort();
                g
            };
            assert_eq!(a.solved, !conflict, "{a:?}");
            assert_eq!((a.solved, a.dof, &a.redundant, &a.conflicting, &a.suggest), (b.solved, b.dof, &b.redundant, &b.conflicting, &b.suggest), "{conflict}");
            assert_eq!(sorted(&a.groups), sorted(&b.groups), "{conflict}");
            assert_eq!(a.determined, b.determined, "{conflict}");
            if !conflict {
                assert!(a.dof == 10 && a.redundant.len() == 8, "{a:?}");
                assert!(dense.x.iter().zip(&sparse.x).all(|(p, q)| (p - q).abs() < 1e-6));
            }
        }
    }

    #[test]
    fn sparse_step_and_rank_on_small_systems() {
        // every test sketch of this module through the sparse path: the same answers as the dense one
        let mut s = System::default();
        let p = rectangle(&mut s, [0.0, 0.0]);
        s.add(Res::Parallel(p[0], p[1], p[2], p[3]), 6);
        s.add(Res::Dist(p[3], p[2], 25.0), 7);
        let mut t = s.clone();
        t.sparse = Some(true);
        let (a, b) = (s.solve(), t.solve());
        assert_eq!(format!("{:?}", (a.solved, a.dof, &a.redundant, &a.conflicting, &a.groups, &a.suggest)), format!("{:?}", (b.solved, b.dof, &b.redundant, &b.conflicting, &b.groups, &b.suggest)));
        let mut c = chain(&[[12., 3.], [20., 9.], [25., 20.], [20., 30.], [10., 35.]]);
        c.sparse = Some(true);
        let r = c.solve();
        assert!(r.solved && r.dof == 0, "{r:?}");
    }

    /// Where the sparse path starts to pay: `cargo test --release -p tenon-core --lib sparse_threshold -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn sparse_threshold() {
        for k in [5, 10, 20, 30, 40, 50, 60, 80] {
            let t: Vec<f64> = [false, true]
                .iter()
                .map(|sp| {
                    let mut s = grid(k, false);
                    s.sparse = Some(*sp);
                    let t = std::time::Instant::now();
                    for _ in 0..10 {
                        s.clone().solve();
                    }
                    t.elapsed().as_secs_f64() * 100.0
                })
                .collect();
            println!("{:4} variables: dense {:8.2} ms, sparse {:8.2} ms", 8 * k, t[0], t[1]);
        }
    }
}
