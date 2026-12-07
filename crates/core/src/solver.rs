//! Geometric constraint solver for sketches.
//!
//! Damped Newton with minimum-norm steps: geometry moves as little as possible, which is what people
//! expect when they drag a point or change a dimension. Derivatives come from dual numbers, so a new
//! constraint is just a residual formula. Independent parts of a sketch are solved separately.
use std::ops::{Add, Div, Mul, Neg, Sub};

const W: usize = 14; // most variables one residual may touch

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
}

#[derive(Default, Clone)]
pub struct System {
    pub x: Vec<f64>,
    pub fixed: Vec<bool>,
    alias: Vec<usize>,
    /// residual and the constraint it came from
    pub res: Vec<(Res, usize)>,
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
}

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
        }
        1
    }

    fn rows(&self, which: &[usize], col: &[usize], n: usize) -> (Vec<f64>, Vec<f64>, Vec<usize>) {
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
        (j, r, own)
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
        let mut groups: std::collections::BTreeMap<usize, (Vec<usize>, Vec<usize>)> = Default::default();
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
                    if e > 1e-6 {
                        rep.solved = false;
                        rep.error = rep.error.max(e);
                        rep.conflicting.push(self.res[i].1);
                    } else {
                        rep.redundant.push(self.res[i].1);
                    }
                }
            }
        }
        for (_, (vars, eqs)) in groups {
            for (k, v) in vars.iter().enumerate() {
                col[*v] = k;
            }
            self.solve_group(&vars, &eqs, &col, &mut rep);
        }
        for v in 0..nv {
            rep.determined[v] = rep.determined[self.root(v)];
        }
        rep.redundant.sort();
        rep.redundant.dedup();
        rep.conflicting.sort();
        rep.conflicting.dedup();
        rep
    }

    fn solve_group(&mut self, vars: &[usize], eqs: &[usize], col: &[usize], rep: &mut Report) {
        let n = vars.len();
        if eqs.is_empty() {
            rep.dof += n;
            vars.iter().for_each(|v| rep.determined[*v] = false);
            return;
        }
        let norm = |r: &[f64]| r.iter().map(|x| x * x).sum::<f64>();
        let (mut j, mut r, mut own) = self.rows(eqs, col, n);
        let mut e = norm(&r);
        let mut lam = 1e-9;
        let start: Vec<f64> = vars.iter().map(|v| self.x[*v]).collect();
        let hard = |r: &[f64]| r.iter().map(|x| x.abs()).fold(0.0, f64::max);
        for _ in 0..200 {
            rep.iterations += 1;
            if hard(&r) < 1e-11 {
                break;
            }
            let dx = step(&j, &r, n, lam);
            let old: Vec<f64> = vars.iter().map(|v| self.x[*v]).collect();
            for (k, v) in vars.iter().enumerate() {
                self.x[*v] = old[k] - dx[k];
            }
            let (j2, r2, o2) = self.rows(eqs, col, n);
            let e2 = norm(&r2);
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
                for (k, v) in vars.iter().enumerate() {
                    self.x[*v] = old[k];
                }
                lam = (lam * 30.0).max(1e-8);
                if lam > 1e8 {
                    break;
                }
            }
            if small {
                break;
            }
        }
        if eqs.iter().any(|i| matches!(self.res[*i].0, Res::Pull(..) | Res::PullOn(..) | Res::PullLine(..) | Res::KeepRad(..))) {
            return; // dragging: the pull is never satisfied exactly, the caller solves again without it
        }
        let err = hard(&r);
        rep.error = rep.error.max(err);
        let ok = err < 1e-6;
        if !ok {
            rep.solved = false;
        }
        // rank analysis with ordered Gram-Schmidt: later constraints are the redundant ones
        let m = r.len();
        let mut q: Vec<Vec<f64>> = vec![];
        let mut dep_rows = vec![];
        for i in 0..m {
            let mut v: Vec<f64> = j[i * n..(i + 1) * n].to_vec();
            let l0 = norm(&v).sqrt();
            if l0 < 1e-12 {
                dep_rows.push(i);
                continue;
            }
            v.iter_mut().for_each(|x| *x /= l0);
            for _ in 0..2 {
                for b in &q {
                    let d: f64 = b.iter().zip(&v).map(|(a, b)| a * b).sum();
                    v.iter_mut().zip(b).for_each(|(x, y)| *x -= d * y);
                }
            }
            let l = norm(&v).sqrt();
            if l < 1e-6 {
                dep_rows.push(i);
            } else {
                v.iter_mut().for_each(|x| *x /= l);
                q.push(v);
            }
        }
        rep.dof += n - q.len();
        for (k, v) in vars.iter().enumerate() {
            let p: f64 = q.iter().map(|b| b[k] * b[k]).sum();
            rep.determined[*v] = p > 1.0 - 1e-6;
        }
        if ok {
            for i in dep_rows {
                rep.redundant.push(own[i]);
            }
        } else {
            // blame the dependent rows first, then whatever is violated most
            for i in &dep_rows {
                rep.conflicting.push(own[*i]);
            }
            if dep_rows.is_empty() {
                let mut idx: Vec<usize> = (0..m).collect();
                idx.sort_by(|a, b| r[*b].abs().total_cmp(&r[*a].abs()));
                for i in idx.into_iter().take(3) {
                    if r[i].abs() > 1e-6 {
                        rep.conflicting.push(own[i]);
                    }
                }
            }
            for (k, v) in vars.iter().enumerate() {
                self.x[*v] = start[k];
            }
        }
    }
}

/// Minimum-norm or least-squares step of J dx = r, whichever system is smaller.
fn step(j: &[f64], r: &[f64], n: usize, lam: f64) -> Vec<f64> {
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
}
