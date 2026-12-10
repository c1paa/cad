//! Strength analysis: linear elasticity on a regular grid of quadratic cells that need not follow the shape.
//!
//! The body is laid into a box of cells. Cells that the surface crosses are integrated only over their material, along
//! lines cut exactly at the surface, so there is nothing to mesh and every solid that can be drawn can be computed.
//! Supports and loads act on the triangles of the faces themselves. Parts that touch share the cells and are therefore
//! bonded. The equations are solved by conjugate gradients with a direct solver on the linear part of the cells.
use crate::tri::Tris;
use glam::DVec3;
use rayon::prelude::*;
use serde::Serialize;
use std::sync::Arc;
use tenon_kernel::{Mesh, Xf};

type R<T> = Result<T, String>;

/// MPa and g/cm³
#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct Material {
    pub name: String,
    pub e: f64,
    pub nu: f64,
    /// where the material yields or breaks
    pub strength: f64,
    pub density: f64,
    /// heat conductivity, W/(m K)
    pub conduct: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Hold {
    Fixed,
    /// cannot leave the face, may slide along it
    Slide,
    /// heat: the face is kept at this temperature, °C
    Temp(f64),
    /// heat: the face gives heat to the air around it; W/(m² K) and the temperature of the air
    Film(f64, f64),
}
#[derive(Clone, Debug)]
pub enum Push {
    /// newtons, spread over the faces
    Force(DVec3),
    /// MPa against the face
    Pressure(f64),
    /// N mm about an axis
    Moment(DVec3, DVec3, f64),
    /// heat: watts flowing in through the faces
    Heat(f64),
}
/// (part, face)
pub type Faces = Vec<(u32, u32)>;

pub struct Problem {
    pub parts: Vec<(Arc<Mesh>, Xf, Material)>,
    pub holds: Vec<(Faces, Hold)>,
    pub pushes: Vec<(Faces, Push)>,
    /// m/s², acts on the mass
    pub gravity: DVec3,
    /// wanted number of cells
    pub cells: usize,
    /// how many natural frequencies to find; 0 for the static answer to the loads
    pub modes: usize,
    /// steady heat flow instead of strength: the field holds temperatures, holds are temperatures and air, pushes are heat
    pub heat: bool,
    pub watch: Arc<Watch>,
}

/// Lets others see how far a solve has come and stop it.
#[derive(Default, Debug)]
pub struct Watch {
    pub stop: std::sync::atomic::AtomicBool,
    /// rounds of the solver so far
    pub rounds: std::sync::atomic::AtomicUsize,
}

/// Surface with results in every point, for pictures and for finding the worst place.
#[derive(Default, Clone)]
pub struct Field {
    pub pos: Vec<[f32; 3]>,
    pub nrm: Vec<[f32; 3]>,
    pub idx: Vec<u32>,
    /// part and face of each triangle
    pub of: Vec<(u32, u32)>,
    /// part of each point
    pub part: Vec<u32>,
    /// displacement in mm
    pub u: Vec<[f32; 3]>,
    /// von Mises stress in MPa; for heat the temperature in °C
    pub s: Vec<f32>,
    /// closer to a support than one cell: stress there depends on the idealisation
    pub near: Vec<bool>,
}

pub struct Answer {
    pub field: Field,
    pub cell: DVec3,
    pub cells: usize,
    pub unknowns: usize,
    pub rounds: usize,
    /// newtons held by each support; for heat, the watts leaving through it along x
    pub reactions: Vec<DVec3>,
    pub applied: DVec3,
    /// N mm, work of the loads: grows towards the exact value when the grid is refined
    pub energy: f64,
    /// natural frequencies in Hz, lowest first, with how the surface moves in each (largest movement 1)
    pub modes: Vec<(f64, Vec<[f32; 3]>)>,
}

const N: usize = 27;
const M: usize = 81;

/// Quadratic functions on 0..1 with nodes at 0, 1/2, 1, and their slopes.
fn q(t: f64) -> ([f64; 3], [f64; 3]) {
    ([(1.0 - t) * (1.0 - 2.0 * t), 4.0 * t * (1.0 - t), t * (2.0 * t - 1.0)], [4.0 * t - 3.0, 4.0 - 8.0 * t, 4.0 * t - 1.0])
}
const G3: [(f64, f64); 3] = [(0.1127016653792583, 5.0 / 18.0), (0.5, 8.0 / 18.0), (0.8872983346207417, 5.0 / 18.0)];

struct Shape27 {
    n: [f64; N],
    d: [[f64; N]; 3],
}
fn shape(p: [f64; 3], h: DVec3) -> Shape27 {
    let (x, y, z) = (q(p[0]), q(p[1]), q(p[2]));
    let mut s = Shape27 { n: [0.0; N], d: [[0.0; N]; 3] };
    for k in 0..3 {
        for j in 0..3 {
            for i in 0..3 {
                let a = i + 3 * j + 9 * k;
                s.n[a] = x.0[i] * y.0[j] * z.0[k];
                s.d[0][a] = x.1[i] * y.0[j] * z.0[k] / h.x;
                s.d[1][a] = x.0[i] * y.1[j] * z.0[k] / h.y;
                s.d[2][a] = x.0[i] * y.0[j] * z.1[k] / h.z;
            }
        }
    }
    s
}

/// Sums of products of slopes, from which the stiffness of any isotropic material follows.
struct Slopes {
    /// weighted slopes, rows of 81: function and direction
    rows: Vec<f64>,
}
impl Slopes {
    fn add(&mut self, s: &Shape27, w: f64) {
        let w = w.sqrt();
        for a in 0..N {
            for c in 0..3 {
                self.rows.push(s.d[c][a] * w);
            }
        }
    }
    fn stiffness(&self, m: &Material, heat: bool, out: &mut [f64]) {
        let mut g = vec![0.0; M * M];
        for r in self.rows.chunks_exact(M) {
            for i in 0..M {
                let x = r[i];
                let row = &mut g[i * M..i * M + M];
                for j in i..M {
                    row[j] += x * r[j];
                }
            }
        }
        for i in 0..M {
            for j in 0..i {
                g[i * M + j] = g[j * M + i];
            }
        }
        if heat {
            // the same conduction in each of the three unknowns of a node: only the first carries heat, the others stay 0
            let k = m.conduct * 1e-3;
            for i in 0..N {
                for j in 0..N {
                    let tr = (0..3).map(|c| g[(3 * i + c) * M + 3 * j + c]).sum::<f64>() * k;
                    (0..3).for_each(|a| out[(3 * i + a) * M + 3 * j + a] += tr);
                }
            }
            return;
        }
        let mu = m.e / (2.0 * (1.0 + m.nu));
        let la = m.e * m.nu / ((1.0 + m.nu) * (1.0 - 2.0 * m.nu));
        for i in 0..N {
            for j in 0..N {
                let tr = (0..3).map(|c| g[(3 * i + c) * M + 3 * j + c]).sum::<f64>() * mu;
                for a in 0..3 {
                    for b in 0..3 {
                        out[(3 * i + a) * M + 3 * j + b] += la * g[(3 * i + a) * M + 3 * j + b] + mu * g[(3 * i + b) * M + 3 * j + a] + if a == b { tr } else { 0.0 };
                    }
                }
            }
        }
    }
}

enum Stiff {
    /// all material of one kind: shared
    Full(usize),
    Own(Box<[f64]>),
}
struct Cell {
    at: [usize; 3],
    k: Stiff,
    nodes: [u32; N],
    /// share of the cell that is material
    part: f64,
    mat: usize,
    /// points inside the material where the stress is best known, with their share; none means the usual eight
    spots: Vec<([f64; 3], f64, usize)>,
}

struct Grid {
    lo: DVec3,
    h: DVec3,
    n: [usize; 3],
}
impl Grid {
    fn id(&self, c: [usize; 3]) -> usize {
        c[0] + self.n[0] * (c[1] + self.n[1] * c[2])
    }
    fn corner(&self, c: [usize; 3]) -> DVec3 {
        self.lo + self.h * DVec3::new(c[0] as f64, c[1] as f64, c[2] as f64)
    }
    fn find(&self, p: DVec3) -> ([usize; 3], [f64; 3]) {
        let t = (p - self.lo) / self.h;
        let f = |v: f64, n: usize| {
            let i = (v.floor().max(0.0) as usize).min(n - 1);
            (i, (v - i as f64).clamp(0.0, 1.0))
        };
        let (a, b, c) = (f(t.x, self.n[0]), f(t.y, self.n[1]), f(t.z, self.n[2]));
        ([a.0, b.0, c.0], [a.1, b.1, c.1])
    }
}

/// Splits long edges at their middle until none is longer than `most`. Neighbours decide alike, so nothing tears.
fn refine(t: &mut Vec<([DVec3; 3], [DVec3; 3], (u32, u32))>, most: f64, limit: usize) {
    loop {
        let m2 = most * most;
        if t.len() > limit || !t.iter().any(|x| (0..3).any(|i| x.0[i].distance_squared(x.0[(i + 1) % 3]) > m2)) {
            return;
        }
        *t = t
            .par_iter()
            .flat_map_iter(|(p, n, f)| {
                let cut: Vec<bool> = (0..3).map(|i| p[i].distance_squared(p[(i + 1) % 3]) > m2).collect();
                let mid = |i: usize| ((p[i] + p[(i + 1) % 3]) / 2.0, (n[i] + n[(i + 1) % 3]).normalize_or_zero());
                let v = |i: usize| (p[i % 3], n[i % 3]);
                let l: Vec<[(DVec3, DVec3); 3]> = match cut.iter().filter(|c| **c).count() {
                    0 => vec![[v(0), v(1), v(2)]],
                    1 => {
                        let i = cut.iter().position(|c| *c).unwrap();
                        vec![[v(i), mid(i), v(i + 2)], [mid(i), v(i + 1), v(i + 2)]]
                    }
                    2 => {
                        let i = cut.iter().position(|c| !*c).unwrap();
                        // the uncut edge goes from i to i+1
                        let (a, b) = (mid((i + 1) % 3), mid((i + 2) % 3));
                        vec![[v(i), v(i + 1), a], [v(i), a, b], [b, a, v(i + 2)]]
                    }
                    _ => vec![[v(0), mid(0), mid(2)], [mid(0), v(1), mid(1)], [mid(2), mid(1), v(2)], [mid(0), mid(1), mid(2)]],
                };
                let f = *f;
                l.into_iter().map(move |x| ([x[0].0, x[1].0, x[2].0], [x[0].1, x[1].1, x[2].1], f))
            })
            .collect();
    }
}

fn mul(k: &[f64], x: &[f64; M], y: &mut [f64; M]) {
    for i in 0..M {
        let r = &k[i * M..i * M + M];
        let mut s = 0.0;
        for j in 0..M {
            s += r[j] * x[j];
        }
        y[i] = s;
    }
}

struct System {
    cells: Vec<Cell>,
    full: Vec<Vec<f64>>,
    /// cells of one colour share no node
    colours: Vec<Vec<usize>>,
    n: usize,
}
impl System {
    fn k<'a>(&'a self, c: &'a Cell) -> &'a [f64] {
        match &c.k {
            Stiff::Full(m) => &self.full[*m][..],
            Stiff::Own(k) => &k[..],
        }
    }
    fn apply(&self, x: &[f64], y: &mut [f64]) {
        y.par_iter_mut().for_each(|v| *v = 0.0);
        struct P(*mut f64);
        unsafe impl Sync for P {}
        let p = P(y.as_mut_ptr());
        for col in &self.colours {
            col.par_iter().for_each(|i| {
                let p = &p;
                let c = &self.cells[*i];
                let (mut a, mut b) = ([0.0; M], [0.0; M]);
                for (l, n) in c.nodes.iter().enumerate() {
                    a[3 * l..3 * l + 3].copy_from_slice(&x[3 * *n as usize..3 * *n as usize + 3]);
                }
                mul(self.k(c), &a, &mut b);
                for (l, n) in c.nodes.iter().enumerate() {
                    for d in 0..3 {
                        // cells of one colour have no common node
                        unsafe { *p.0.add(3 * *n as usize + d) += b[3 * l + d] };
                    }
                }
            });
        }
    }
}

fn inv3(m: [f64; 9]) -> [f64; 9] {
    let c = |a: usize, b: usize, c: usize, d: usize| m[a] * m[b] - m[c] * m[d];
    let (x, y, z) = (c(4, 8, 5, 7), c(5, 6, 3, 8), c(3, 7, 4, 6));
    let det = m[0] * x + m[1] * y + m[2] * z;
    let k = if det.abs() > 0.0 { 1.0 / det } else { 0.0 };
    [x * k, c(2, 7, 1, 8) * k, c(1, 5, 2, 4) * k, y * k, c(0, 8, 2, 6) * k, c(2, 3, 0, 5) * k, z * k, c(1, 6, 0, 7) * k, c(0, 4, 1, 3) * k]
}

/// Inverse of a symmetric positive matrix in place.
fn invert(a: &mut [f64]) {
    for k in 0..M {
        let p = a[k * M + k];
        let ip = if p.abs() > 1e-300 { 1.0 / p } else { 0.0 };
        let row: [f64; M] = std::array::from_fn(|j| a[k * M + j]);
        for i in 0..M {
            if i == k {
                continue;
            }
            let f = a[i * M + k] * ip;
            if f != 0.0 {
                let r = &mut a[i * M..i * M + M];
                for j in 0..M {
                    r[j] -= f * row[j];
                }
                r[k] = -f;
            }
        }
        for j in 0..M {
            a[k * M + j] = row[j] * ip;
        }
        a[k * M + k] = ip;
    }
}

/// Eigenvalues and vectors of a small symmetric matrix (Jacobi rotations).
fn eigen<const K: usize>(mut a: [[f64; K]; K]) -> ([f64; K], [[f64; K]; K]) {
    let mut v = [[0.0; K]; K];
    (0..K).for_each(|i| v[i][i] = 1.0);
    for _ in 0..60 {
        let off: f64 = (0..K).flat_map(|i| (0..i).map(move |j| (i, j))).map(|(i, j)| a[i][j] * a[i][j]).sum();
        if off < 1e-30 {
            break;
        }
        for p in 0..K {
            for r in p + 1..K {
                if a[p][r].abs() < 1e-300 {
                    continue;
                }
                let th = (a[r][r] - a[p][p]) / (2.0 * a[p][r]);
                let t = th.signum() / (th.abs() + (th * th + 1.0).sqrt());
                let t = if th == 0.0 { 1.0 } else { t };
                let c = 1.0 / (t * t + 1.0).sqrt();
                let s = t * c;
                for k in 0..K {
                    let (x, y) = (a[k][p], a[k][r]);
                    a[k][p] = c * x - s * y;
                    a[k][r] = s * x + c * y;
                }
                for k in 0..K {
                    let (x, y) = (a[p][k], a[r][k]);
                    a[p][k] = c * x - s * y;
                    a[r][k] = s * x + c * y;
                    let (x, y) = (v[k][p], v[k][r]);
                    v[k][p] = c * x - s * y;
                    v[k][r] = s * x + c * y;
                }
            }
        }
    }
    (std::array::from_fn(|i| a[i][i]), v)
}

/// Points of a triangle for integration of degree 2, as weights of the corners.
const T3: [[f64; 3]; 3] = [[2.0 / 3.0, 1.0 / 6.0, 1.0 / 6.0], [1.0 / 6.0, 2.0 / 3.0, 1.0 / 6.0], [1.0 / 6.0, 1.0 / 6.0, 2.0 / 3.0]];

pub fn solve(p: &Problem) -> R<Answer> {
    if p.parts.is_empty() {
        return Err("there is nothing to analyse".into());
    }
    let heat_kind = |k: &Hold| matches!(k, Hold::Temp(_) | Hold::Film(..));
    if p.heat {
        if p.modes > 0 || p.gravity != DVec3::ZERO || p.holds.iter().any(|h| !heat_kind(&h.1)) || p.pushes.iter().any(|x| !matches!(x.1, Push::Heat(_))) {
            return Err("heat takes temperatures, air and heat flows only".into());
        }
    } else if p.holds.iter().any(|h| heat_kind(&h.1)) || p.pushes.iter().any(|x| matches!(x.1, Push::Heat(_))) {
        return Err("temperatures and heat belong to a heat study".into());
    }
    let refs: Vec<(&Mesh, Xf)> = p.parts.iter().map(|x| (&*x.0, x.1)).collect();
    let tris = Tris::new(&refs);
    let (lo, hi) = tris.bounds();
    let size = hi - lo;
    // how fine: the wanted number of cells, counting those that the surface crosses
    let area: f64 = tris.v.iter().map(|t| (t[1] - t[0]).cross(t[2] - t[0]).length() / 2.0).sum();
    let vol: f64 = tris.v.iter().map(|t| t[0].dot(t[1].cross(t[2])) / 6.0).sum::<f64>().abs();
    let mut h = size.max_element();
    while vol / h.powi(3) + 0.55 * area / (h * h) < p.cells as f64 {
        h *= 0.97;
    }
    // whole cells along every side, so that boxes are met exactly
    let n: [usize; 3] = std::array::from_fn(|i| ((size[i] / h - 0.02).ceil() as usize).max(1));
    let g = Grid { lo, h: DVec3::new(size.x / n[0] as f64, size.y / n[1] as f64, size.z / n[2] as f64), n };
    let h3 = g.h.x * g.h.y * g.h.z;
    let total = n[0] * n[1] * n[2];
    if total > 60_000_000 {
        return Err("the part is too slender for this fineness: choose a lower quality".into());
    }

    let full: Vec<Vec<f64>> = p
        .parts
        .iter()
        .map(|(_, _, m)| {
            let mut s = Slopes { rows: vec![] };
            for a in G3 {
                for b in G3 {
                    for c in G3 {
                        s.add(&shape([a.0, b.0, c.0], g.h), a.1 * b.1 * c.1 * h3);
                    }
                }
            }
            let mut k = vec![0.0; M * M];
            s.stiffness(m, p.heat, &mut k);
            k
        })
        .collect();

    // --- which cells hold material
    // triangles per cell
    let mut per: Vec<(u32, u32)> = vec![];
    for (i, t) in tris.v.iter().enumerate() {
        let (a, b) = (t[0].min(t[1]).min(t[2]), t[0].max(t[1]).max(t[2]));
        let (ca, cb) = (g.find(a - g.h * 1e-9).0, g.find(b + g.h * 1e-9).0);
        let nn = (t[1] - t[0]).cross(t[2] - t[0]);
        for z in ca[2]..=cb[2] {
            for y in ca[1]..=cb[1] {
                for x in ca[0]..=cb[0] {
                    // does the plane of the triangle pass the cell?
                    let c = g.corner([x, y, z]) + g.h / 2.0;
                    if (c - t[0]).dot(nn).abs() <= (g.h / 2.0).dot(nn.abs()) * (1.0 + 1e-9) {
                        per.push((g.id([x, y, z]) as u32, i as u32));
                    }
                }
            }
        }
        if per.len() > 80_000_000 {
            return Err("the surface is too detailed for this analysis".into());
        }
    }
    per.par_sort_unstable();
    let mut crossed: Vec<(u32, std::ops::Range<usize>)> = vec![];
    for (i, x) in per.iter().enumerate() {
        match crossed.last_mut() {
            Some(l) if l.0 == x.0 => l.1.end = i + 1,
            _ => crossed.push((x.0, i..i + 1)),
        }
    }
    let at = |id: usize| [id % n[0], id / n[0] % n[1], id / (n[0] * n[1])];
    let mut is_cut = vec![false; total];
    crossed.iter().for_each(|c| is_cut[c.0 as usize] = true);
    // rows along x tell about the cells between surfaces
    let mut cells: Vec<Cell> = (0..n[1] * n[2])
        .into_par_iter()
        .flat_map_iter(|r| {
            let (y, z) = (r % n[1], r / n[1]);
            let c = g.corner([0, y, z]) + g.h * DVec3::new(0.5, 0.4871, 0.5137);
            let mut l = vec![];
            tris.line(0, c.y, c.z, &mut l);
            let mut out = vec![];
            let (mut k, mut on) = (0, vec![0i32; p.parts.len()]);
            for x in 0..n[0] {
                let cx = g.lo.x + g.h.x * (x as f64 + 0.5);
                while k < l.len() && l[k].0 < cx {
                    on[l[k].1 as usize] += l[k].2 as i32;
                    k += 1;
                }
                if !is_cut[g.id([x, y, z])] {
                    if let Some(m) = on.iter().position(|v| *v > 0) {
                        out.push(Cell { at: [x, y, z], k: Stiff::Full(m), nodes: [0; N], part: 1.0, mat: m, spots: vec![] });
                    }
                }
            }
            out
        })
        .collect();

    // --- cells at the surface: integrate along lines that run across it as steeply as possible
    let cross: Vec<Cell> = crossed
        .par_iter()
        .filter_map(|(id, r)| {
            let c = at(*id as usize);
            let o = g.corner(c);
            let mut w = DVec3::ZERO;
            for (_, t) in &per[r.clone()] {
                let t = &tris.v[*t as usize];
                let nn = (t[1] - t[0]).cross(t[2] - t[0]);
                let a = nn.length() / 2.0;
                w += (nn / (2.0 * a)).abs() * a.min(g.h.max_element().powi(2));
            }
            let ax = if w.x >= w.y && w.x >= w.z { 0 } else if w.y >= w.z { 1 } else { 2 };
            let (a, b) = ((ax + 1) % 3, (ax + 2) % 3);
            let mut per_mat: Vec<(usize, Slopes, f64)> = vec![];
            // middle and amount of the material in each eighth
            let mut oct = vec![([0.0; 3], 0.0, 0usize); 8];
            let mut l = vec![];
            const PARTS: usize = 3;
            for u in 0..PARTS * 3 {
                for v in 0..PARTS * 3 {
                    let f = |i: usize| ((i / 3) as f64 + G3[i % 3].0) / PARTS as f64;
                    let (tu, tv) = (f(u), f(v));
                    let wt = G3[u % 3].1 * G3[v % 3].1 / (PARTS * PARTS) as f64;
                    tris.line(ax, o[a] + g.h[a] * tu, o[b] + g.h[b] * tv, &mut l);
                    let (z0, z1) = (o[ax], o[ax] + g.h[ax]);
                    let mut on = vec![0i32; p.parts.len()];
                    let mut from = f64::NEG_INFINITY;
                    for k in 0..=l.len() {
                        let to = l.get(k).map_or(f64::INFINITY, |x| x.0);
                        let (s, e) = (from.max(z0), to.min(z1));
                        if e - s > 1e-9 * g.h[ax] {
                            if let Some(m) = on.iter().position(|v| *v > 0) {
                                let i = per_mat.iter().position(|x| x.0 == m).unwrap_or_else(|| { per_mat.push((m, Slopes { rows: vec![] }, 0.0)); per_mat.len() - 1 });
                                let share = (e - s) / g.h[ax];
                                per_mat[i].2 += wt * share;
                                for (t, wz) in G3 {
                                    let mut q = [0.0; 3];
                                    q[ax] = (s + (e - s) * t - z0) / g.h[ax];
                                    q[a] = tu;
                                    q[b] = tv;
                                    let w = wt * wz * share;
                                    per_mat[i].1.add(&shape(q, g.h), w * h3);
                                    let o = &mut oct[(q[0] > 0.5) as usize + 2 * (q[1] > 0.5) as usize + 4 * (q[2] > 0.5) as usize];
                                    (0..3).for_each(|d| o.0[d] += q[d] * w);
                                    o.1 += w;
                                    o.2 = m;
                                }
                            }
                        }
                        if let Some(x) = l.get(k) {
                            on[x.1 as usize] += x.2 as i32;
                            from = x.0;
                        }
                    }
                }
            }
            let part: f64 = per_mat.iter().map(|x| x.2).sum();
            if part < 1e-7 {
                return None;
            }
            let main = per_mat.iter().max_by(|x, y| x.2.total_cmp(&y.2)).unwrap().0;
            if part > 1.0 - 1e-9 && per_mat.len() == 1 {
                return Some(Cell { at: c, k: Stiff::Full(main), nodes: [0; N], part: 1.0, mat: main, spots: vec![] });
            }
            // a trace of material outside keeps the equations solvable
            let mut k: Vec<f64> = full[main].iter().map(|x| x * 1e-6).collect();
            for (m, s, _) in &per_mat {
                s.stiffness(&p.parts[*m].2, p.heat, &mut k);
            }
            Some(Cell { at: c, k: Stiff::Own(k.into_boxed_slice()), nodes: [0; N], part, mat: main, spots: oct.into_iter().filter(|o| o.1 > 1e-9).map(|(p, w, m)| (p.map(|x| x / w), w, m)).collect() })
        })
        .collect();
    cells.extend(cross);
    if cells.is_empty() {
        return Err("the part has no volume".into());
    }

    // --- unknowns: three per node
    let nn = [2 * n[0] + 1, 2 * n[1] + 1, 2 * n[2] + 1];
    let mut node = vec![u32::MAX; nn[0] * nn[1] * nn[2]];
    let mut lat: Vec<[usize; 3]> = vec![];
    let mut cell_at = vec![u32::MAX; total];
    cells.sort_by_key(|c| g.id(c.at));
    for (ci, c) in cells.iter_mut().enumerate() {
        cell_at[c.at[0] + n[0] * (c.at[1] + n[1] * c.at[2])] = ci as u32;
        for l in 0..N {
            let q = [2 * c.at[0] + l % 3, 2 * c.at[1] + l / 3 % 3, 2 * c.at[2] + l / 9];
            let s = &mut node[q[0] + nn[0] * (q[1] + nn[1] * q[2])];
            if *s == u32::MAX {
                *s = lat.len() as u32;
                lat.push(q);
            }
            c.nodes[l] = *s;
        }
    }
    let dof = 3 * lat.len();
    let mut rhs = vec![0.0; dof];

    // --- supports and loads on the triangles themselves
    let cell_of = |x: DVec3, nrm: DVec3| -> Option<(usize, [f64; 3])> {
        // a step into the material decides on which side of a cell wall we are
        for k in [1e-5, 1e-3, 0.02, 0.1, 0.3] {
            let (c, _) = g.find(x - nrm * g.h * k);
            let ci = cell_at[g.id(c)];
            if ci != u32::MAX {
                let t = (x - g.corner(c)) / g.h;
                return Some((ci as usize, [t.x, t.y, t.z]));
            }
        }
        None
    };
    let pieces = |f: &Faces| -> Vec<([DVec3; 3], DVec3)> {
        let mut t: Vec<_> = (0..tris.v.len()).filter(|i| f.contains(&tris.of[*i])).map(|i| (tris.v[i], [tris.normal(i); 3], tris.of[i])).collect();
        refine(&mut t, g.h.min_element() * 0.6, 400_000);
        t.into_iter().map(|x| (x.0, x.1[0])).collect()
    };
    let mid = (lo + hi) / 2.0;
    let len = size.length() / 2.0;
    let held: Vec<(Vec<([DVec3; 3], DVec3)>, Hold)> = p.holds.iter().map(|(f, k)| (pieces(f), *k)).collect();
    let stiffest = p.parts.iter().map(|x| if p.heat { x.2.conduct * 1e-3 } else { x.2.e }).fold(0.0, f64::max);
    let beta = 2e3 * stiffest / g.h.min_element();
    // how strongly a support holds per mm², and what it holds to
    let grip = |k: &Hold| match k {
        Hold::Film(hc, t) => (hc * 1e-6, *t),
        Hold::Temp(t) => (beta, *t),
        _ => (beta, 0.0),
    };
    let mut extra: std::collections::HashMap<usize, Vec<f64>> = Default::default();
    for (t, k) in &held {
        for (tri, nr) in t {
            let a = (tri[1] - tri[0]).cross(tri[2] - tri[0]).length() / 2.0;
            for w in T3 {
                let x = tri[0] * w[0] + tri[1] * w[1] + tri[2] * w[2];
                let Some((ci, q)) = cell_of(x, *nr) else { continue };
                let s = shape(q, g.h);
                let e = extra.entry(ci).or_insert_with(|| vec![0.0; M * M]);
                let (gr, to) = grip(k);
                let b = gr * a / 3.0;
                for (l, nd) in cells[ci].nodes.iter().enumerate() {
                    rhs[3 * *nd as usize] += b * s.n[l] * to;
                }
                for i in 0..N {
                    for j in 0..N {
                        let v = b * s.n[i] * s.n[j];
                        for c in 0..3 {
                            if *k != Hold::Slide {
                                e[(3 * i + c) * M + 3 * j + c] += v;
                            } else {
                                for d in 0..3 {
                                    e[(3 * i + c) * M + 3 * j + d] += v * nr[c] * nr[d];
                                }
                            }
                        }
                    }
                }
            }
        }
    }
    for (ci, e) in extra {
        let mut k: Vec<f64> = match &cells[ci].k {
            Stiff::Full(m) => full[*m].clone(),
            Stiff::Own(k) => k.to_vec(),
        };
        k.iter_mut().zip(&e).for_each(|(a, b)| *a += b);
        cells[ci].k = Stiff::Own(k.into_boxed_slice());
    }
    let mut applied = DVec3::ZERO;
    for (f, push) in &p.pushes {
        let t = pieces(f);
        let area: f64 = t.iter().map(|(t, _)| (t[1] - t[0]).cross(t[2] - t[0]).length() / 2.0).sum();
        if area <= 0.0 {
            return Err("a load has no face to act on".into());
        }
        // a moment becomes forces across the radius, growing with it
        let polar: f64 = if let Push::Moment(o, d, _) = push { t.iter().map(|(t, _)| { let c = (t[0] + t[1] + t[2]) / 3.0 - *o; (c - *d * c.dot(*d)).length_squared() * (t[1] - t[0]).cross(t[2] - t[0]).length() / 2.0 }).sum() } else { 1.0 };
        if polar <= 1e-12 {
            return Err("the moment has no lever arm on its face".into());
        }
        for (tri, nr) in &t {
            let a = (tri[1] - tri[0]).cross(tri[2] - tri[0]).length() / 2.0;
            for w in T3 {
                let x = tri[0] * w[0] + tri[1] * w[1] + tri[2] * w[2];
                let tr = match push {
                    Push::Force(v) => *v / area,
                    Push::Pressure(v) => -*nr * *v,
                    Push::Moment(o, d, v) => d.cross(x - *o) * (*v / polar),
                    Push::Heat(w) => DVec3::X * (*w / area),
                } * (a / 3.0);
                applied += tr;
                let Some((ci, q)) = cell_of(x, *nr) else { continue };
                let s = shape(q, g.h);
                for (l, nd) in cells[ci].nodes.iter().enumerate() {
                    for c in 0..3 {
                        rhs[3 * *nd as usize + c] += s.n[l] * tr[c];
                    }
                }
            }
        }
    }
    // how much of a cell each node stands for: all positive for these functions, so masses can be lumped
    let w27 = { let mut w = [0.0; N]; for a in G3 { for b in G3 { for c in G3 { let s = shape([a.0, b.0, c.0], g.h); (0..N).for_each(|i| w[i] += s.n[i] * a.1 * b.1 * c.1); } } } w };
    if p.gravity != DVec3::ZERO {
        // the weight of a cell acts in its middle: exact enough for a smooth load
        for c in &cells {
            // g/cm3 to t/mm3: with mm/s2 that gives newtons
            let f = p.gravity * (p.parts[c.mat].2.density * 1e-9 * h3 * c.part);
            applied += f;
            for (l, nd) in c.nodes.iter().enumerate() {
                for d in 0..3 {
                    rhs[3 * *nd as usize + d] += w27[l] * f[d];
                }
            }
        }
    }

    // --- can something still move?
    {
        let mut up: Vec<u32> = (0..lat.len() as u32).collect();
        fn root(up: &mut [u32], mut i: u32) -> u32 {
            while up[i as usize] != i {
                up[i as usize] = up[up[i as usize] as usize];
                i = up[i as usize];
            }
            i
        }
        for c in &cells {
            let a = root(&mut up, c.nodes[0]);
            for x in &c.nodes[1..] {
                let b = root(&mut up, *x);
                up[b as usize] = a;
            }
        }
        let mut stiff: std::collections::HashMap<u32, [[f64; 6]; 6]> = Default::default();
        for (t, k) in &held {
            for (tri, nr) in t {
                let a = (tri[1] - tri[0]).cross(tri[2] - tri[0]).length() / 2.0;
                let x = (tri[0] + tri[1] + tri[2]) / 3.0;
                let Some((ci, _)) = cell_of(x, *nr) else { continue };
                let r = (x - mid) / len;
                let m = stiff.entry(root(&mut up, cells[ci].nodes[0])).or_insert([[0.0; 6]; 6]);
                for d in if *k != Hold::Slide { vec![DVec3::X, DVec3::Y, DVec3::Z] } else { vec![*nr] } {
                    let rd = r.cross(d);
                    let v = [d.x, d.y, d.z, rd.x, rd.y, rd.z];
                    for i in 0..6 {
                        for j in 0..6 {
                            m[i][j] += a * v[i] * v[j];
                        }
                    }
                }
            }
        }
        let mut groups: Vec<(u32, usize)> = vec![];
        for c in &cells {
            let r = root(&mut up, c.nodes[0]);
            match groups.iter_mut().find(|x| x.0 == r) {
                Some(x) => x.1 += 1,
                None => groups.push((r, 1)),
            }
        }
        for (r, _) in &groups {
            let Some(m) = stiff.get(r) else {
                if p.heat {
                    return Err(if groups.len() == 1 { "nothing sets the temperature: give a face a temperature or let faces give heat to the air" } else { "a part has no face with a temperature or air: parts conduct heat where they touch, so check that they do" }.into());
                }
                if groups.len() == 1 {
                    return Err("nothing holds the part: add a support".into());
                }
                // which parts the loose group is made of, as 1-based numbers the caller turns into names
                let mut loose: Vec<usize> = cells.iter().filter(|c| root(&mut up, c.nodes[0]) == *r).map(|c| c.mat + 1).collect();
                loose.sort_unstable();
                loose.dedup();
                let l = loose.iter().map(|k| k.to_string()).collect::<Vec<_>>().join(", ");
                return Err(format!("a part is connected to no support: parts are bonded where they touch, so check that they do, or add a support to each [parts: {l}]"));
            };
            if p.heat {
                continue;
            }
            let (w, v) = eigen(*m);
            let top = w.iter().fold(0.0f64, |a, b| a.max(*b));
            if let Some(i) = (0..6).find(|i| w[*i] < 1e-7 * top) {
                let (t, rr) = (DVec3::new(v[0][i], v[1][i], v[2][i]), DVec3::new(v[3][i], v[4][i], v[5][i]));
                let name = |d: DVec3| { let a = d.abs(); if a.x > 0.9 * d.length() { "X".to_string() } else if a.y > 0.9 * d.length() { "Y".into() } else if a.z > 0.9 * d.length() { "Z".into() } else { let d = d.normalize(); format!("({:.2}, {:.2}, {:.2})", d.x, d.y, d.z) } };
                return Err(format!("the part can still {}: add a support that stops it", if rr.length() > 0.3 { format!("turn about {}", name(rr)) } else { format!("move along {}", name(t)) }));
            }
        }
    }

    let mut colours = vec![vec![]; 8];
    cells.iter().enumerate().for_each(|(i, c)| colours[c.at[0] % 2 + 2 * (c.at[1] % 2) + 4 * (c.at[2] % 2)].push(i));
    // lumped masses in tonnes, for vibration
    let mass: Vec<f64> = if p.modes > 0 {
        let mut m = vec![0.0; lat.len()];
        for c in &cells {
            let w = p.parts[c.mat].2.density * 1e-9 * h3 * c.part;
            c.nodes.iter().enumerate().for_each(|(l, nd)| m[*nd as usize] += w * w27[l]);
        }
        m
    } else {
        vec![]
    };
    let sys = System { cells, full, colours, n: dof };
    let (u, rounds, eig) = cg(&sys, &lat, nn, &p.watch, |solve| {
        if p.modes == 0 {
            let (u, r) = solve(&rhs)?;
            return Ok((u, r, vec![]));
        }
        let (e, r) = vibrate(dof, &mass, p.modes, solve)?;
        Ok((vec![0.0; dof], r, e))
    })?;
    let energy: f64 = u.par_iter().zip(&rhs).map(|(a, b)| a * b).sum();

    // --- stresses: known best inside the cells, carried to the surface by a polynomial through the neighbourhood
    const S: f64 = 0.21132486540518713;
    let usual: Vec<([f64; 3], Shape27)> = (0..8).map(|i| { let p = [0, 1, 2].map(|d| if i >> d & 1 == 1 { 1.0 - S } else { S }); (p, shape(p, g.h)) }).collect();
    type Spot = (DVec3, [f64; 6], f64, usize);
    let spots: Vec<Vec<Spot>> = if p.heat { vec![] } else { sys.cells.par_iter()
        .map(|c| {
            let o = g.corner(c.at);
            let pt = |q: [f64; 3]| o + g.h * DVec3::from_array(q);
            if c.spots.is_empty() {
                usual.iter().map(|(q, s)| (pt(*q), stress(s, c, &u, &p.parts[c.mat].2), 0.125, c.mat)).collect()
            } else {
                // hardly filled cells say little about the stress
                c.spots.iter().map(|(q, w, m)| (pt(*q), stress(&shape(*q, g.h), c, &u, &p.parts[*m].2), w * c.part, *m)).collect()
            }
        })
        .collect() };
    let smooth = |x: DVec3, at: [usize; 3], part: usize| -> [f64; 6] {
        let mut a = [[0.0; 10]; 10];
        let mut b = [[0.0; 6]; 10];
        let r = |i: usize, n: usize| i.saturating_sub(1)..(i + 2).min(n);
        let mut tot = 0.0;
        for k in r(at[2], n[2]) {
            for j in r(at[1], n[1]) {
                for i in r(at[0], n[0]) {
                    let ci = cell_at[g.id([i, j, k])];
                    if ci == u32::MAX {
                        continue;
                    }
                    for (q, s, w, _) in spots[ci as usize].iter().filter(|s| s.3 == part) {
                        let d = (*q - x) / g.h;
                        let w = w * (-2.0 * d.length_squared()).exp();
                        let f = [1.0, d.x, d.y, d.z, d.x * d.x, d.y * d.y, d.z * d.z, d.x * d.y, d.y * d.z, d.z * d.x];
                        for p in 0..10 {
                            let wf = w * f[p];
                            for q in 0..=p {
                                a[p][q] += wf * f[q];
                            }
                            for q in 0..6 {
                                b[p][q] += wf * s[q];
                            }
                        }
                        tot += w;
                    }
                }
            }
        }
        if tot <= 0.0 {
            return [0.0; 6];
        }
        // thin walls do not determine all terms: these stay small
        for p in 1..10 {
            a[p][p] += tot * if p < 4 { 1e-4 } else { 1e-3 };
        }
        for p in 0..10 {
            for q in 0..=p {
                let mut v = a[p][q];
                for k in 0..q {
                    v -= a[p][k] * a[q][k];
                }
                a[p][q] = if p == q { v.max(1e-300).sqrt() } else { v / a[q][q] };
            }
            for c in 0..6 {
                let mut v = b[p][c];
                for k in 0..p {
                    v -= a[p][k] * b[k][c];
                }
                b[p][c] = v / a[p][p];
            }
        }
        let mut z = [[0.0; 6]; 10];
        for p in (0..10).rev() {
            for c in 0..6 {
                let mut v = b[p][c];
                for k in p + 1..10 {
                    v -= a[k][p] * z[k][c];
                }
                z[p][c] = v / a[p][p];
            }
        }
        z[0]
    };
    let mut surf: Vec<([DVec3; 3], [DVec3; 3], (u32, u32))> = vec![];
    for (bi, (m, x, _)) in p.parts.iter().enumerate() {
        for f in 0..m.face_start.len() - 1 {
            for t in m.idx[m.face_start[f] as usize..m.face_start[f + 1] as usize].chunks_exact(3) {
                let v = |i: u32| { let q = m.pos[i as usize]; x.pt(DVec3::new(q[0] as f64, q[1] as f64, q[2] as f64)) };
                let w = |i: u32| { let q = m.nrm[i as usize]; x.dir(DVec3::new(q[0] as f64, q[1] as f64, q[2] as f64)) };
                surf.push(([v(t[0]), v(t[1]), v(t[2])], [w(t[0]), w(t[1]), w(t[2])], (bi as u32, f as u32)));
            }
        }
    }
    refine(&mut surf, g.h.max_element() * 0.8, 300_000);
    let hold_tris = Tris::new(&refs).only(&p.holds.iter().flat_map(|h| h.0.iter().copied()).collect::<Vec<_>>());
    let mut fl = Field::default();
    let mut seen: std::collections::HashMap<([i64; 3], [i32; 3], u32), u32> = Default::default();
    let key = |p: DVec3| (p / (g.h.min_element() * 1e-4)).round().to_array().map(|v| v as i64);
    for (t, nr, of) in &surf {
        for i in 0..3 {
            let k = (key(t[i]), (nr[i] * 50.0).round().to_array().map(|v| v as i32), of.0);
            let id = *seen.entry(k).or_insert_with(|| {
                fl.pos.push(t[i].as_vec3().to_array());
                fl.nrm.push(nr[i].as_vec3().to_array());
                fl.part.push(of.0);
                fl.pos.len() as u32 - 1
            });
            fl.idx.push(id);
        }
        fl.of.push(*of);
    }
    let res: Vec<([f32; 3], f32, bool)> = (0..fl.pos.len())
        .into_par_iter()
        .map(|i| {
            let x = glam::Vec3::from_array(fl.pos[i]).as_dvec3();
            let nr = glam::Vec3::from_array(fl.nrm[i]).as_dvec3();
            let Some((ci, q)) = cell_of(x, nr) else { return ([0.0; 3], 0.0, true) };
            let c = &sys.cells[ci];
            let s = shape(q, g.h);
            let d: DVec3 = c.nodes.iter().enumerate().map(|(l, nd)| { let k = 3 * *nd as usize; DVec3::new(u[k], u[k + 1], u[k + 2]) * s.n[l] }).sum();
            let near = hold_tris.distance_to(x, 1.5 * g.h.max_element()).is_some();
            if p.heat {
                return ([0.0; 3], d.x as f32, near);
            }
            let sg = smooth(x, c.at, fl.part[i] as usize);
            (d.as_vec3().to_array(), mises(&sg) as f32, near)
        })
        .collect();
    for (d, s, b) in res {
        fl.u.push(d);
        fl.s.push(s);
        fl.near.push(b);
    }
    let modes: Vec<(f64, Vec<[f32; 3]>)> = eig
        .into_iter()
        .map(|(f, v)| {
            let mut d: Vec<[f32; 3]> = (0..fl.pos.len())
                .into_par_iter()
                .map(|i| {
                    let x = glam::Vec3::from_array(fl.pos[i]).as_dvec3();
                    let nr = glam::Vec3::from_array(fl.nrm[i]).as_dvec3();
                    let Some((ci, q)) = cell_of(x, nr) else { return [0.0; 3] };
                    let s = shape(q, g.h);
                    let d: DVec3 = sys.cells[ci].nodes.iter().enumerate().map(|(l, nd)| { let k = 3 * *nd as usize; DVec3::new(v[k], v[k + 1], v[k + 2]) * s.n[l] }).sum();
                    d.as_vec3().to_array()
                })
                .collect();
            let top = d.iter().map(|x| glam::Vec3::from_array(*x).length()).fold(0.0f32, f32::max).max(1e-30);
            d.iter_mut().for_each(|x| x.iter_mut().for_each(|c| *c /= top));
            (f, d)
        })
        .collect();
    // what the supports carry
    let reactions = held
        .iter()
        .map(|(t, k)| {
            let mut f = DVec3::ZERO;
            for (tri, nr) in t {
                let a = (tri[1] - tri[0]).cross(tri[2] - tri[0]).length() / 2.0;
                for w in T3 {
                    let x = tri[0] * w[0] + tri[1] * w[1] + tri[2] * w[2];
                    let Some((ci, q)) = cell_of(x, *nr) else { continue };
                    let s = shape(q, g.h);
                    let d: DVec3 = sys.cells[ci].nodes.iter().enumerate().map(|(l, nd)| { let k = 3 * *nd as usize; DVec3::new(u[k], u[k + 1], u[k + 2]) * s.n[l] }).sum();
                    let (gr, to) = grip(k);
                    f -= match k {
                        Hold::Fixed => d,
                        Hold::Slide => *nr * d.dot(*nr),
                        _ => DVec3::X * (to - d.x),
                    } * (gr * a / 3.0);
                }
            }
            f
        })
        .collect();
    Ok(Answer { field: fl, cell: g.h, cells: sys.cells.len(), unknowns: dof, rounds, reactions, applied, energy, modes })
}

fn stress(s: &Shape27, c: &Cell, u: &[f64], m: &Material) -> [f64; 6] {
    let mut g = [[0.0; 3]; 3];
    for (l, nd) in c.nodes.iter().enumerate() {
        let k = 3 * *nd as usize;
        for a in 0..3 {
            for b in 0..3 {
                g[a][b] += u[k + a] * s.d[b][l];
            }
        }
    }
    let mu = m.e / (2.0 * (1.0 + m.nu));
    let la = m.e * m.nu / ((1.0 + m.nu) * (1.0 - 2.0 * m.nu)) * (g[0][0] + g[1][1] + g[2][2]);
    [la + 2.0 * mu * g[0][0], la + 2.0 * mu * g[1][1], la + 2.0 * mu * g[2][2], mu * (g[0][1] + g[1][0]), mu * (g[1][2] + g[2][1]), mu * (g[0][2] + g[2][0])]
}
fn mises(s: &[f64; 6]) -> f64 {
    (0.5 * ((s[0] - s[1]).powi(2) + (s[1] - s[2]).powi(2) + (s[2] - s[0]).powi(2)) + 3.0 * (s[3] * s[3] + s[4] * s[4] + s[5] * s[5])).sqrt()
}

/// Conjugate gradients. The linear functions of the cells are solved directly in every round, which carries forces
/// through the whole part at once; the rest is smoothed node by node.
/// The preparation is done once; `run` may then solve for as many right sides as it needs.
#[allow(clippy::type_complexity)]
fn cg<T>(a: &System, lat: &[[usize; 3]], nn: [usize; 3], watch: &Watch, run: impl FnOnce(&dyn Fn(&[f64]) -> R<(Vec<f64>, usize)>) -> R<T>) -> R<T> {
    use faer::sparse::{SparseColMat, Triplet};
    // corners of cells are the unknowns of the coarse problem
    let mut coarse = vec![u32::MAX; lat.len()];
    let mut nc = 0u32;
    for (i, l) in lat.iter().enumerate() {
        if l.iter().all(|x| x % 2 == 0) {
            coarse[i] = nc;
            nc += 1;
        }
    }
    let _ = nn;
    // every node gets its value from the corners around it
    let local: Vec<Vec<(usize, f64)>> = (0..N)
        .map(|l| {
            let q = [l % 3, l / 3 % 3, l / 9];
            let mut v = vec![(0usize, 1.0)];
            for (d, st) in [(0, 1), (1, 3), (2, 9)] {
                v = v.into_iter().flat_map(|(i, w)| if q[d] == 1 { vec![(i, w / 2.0), (i + 2 * st, w / 2.0)] } else { vec![(i + q[d] * st, w)] }).collect();
            }
            v
        })
        .collect();
    let corners: Vec<usize> = (0..N).filter(|l| [l % 3, l / 3 % 3, l / 9].iter().all(|x| x % 2 == 0)).collect();
    let cidx: Vec<usize> = { let mut m = vec![usize::MAX; N]; corners.iter().enumerate().for_each(|(i, l)| m[*l] = i); m };
    let mut up = vec![[(0u32, 0f64); 8]; lat.len()];
    for c in &a.cells {
        for l in 0..N {
            let t = &mut up[c.nodes[l] as usize];
            *t = [(0, 0.0); 8];
            for (i, (n, w)) in local[l].iter().enumerate() {
                t[i] = (coarse[c.nodes[*n] as usize], *w);
            }
        }
    }
    // the same stiffness seen through linear functions
    let kc: Vec<[f64; 576]> = a
        .cells
        .par_iter()
        .map(|c| {
            let k = a.k(c);
            let mut half = vec![0.0; 24 * M];
            for l in 0..N {
                for (n, w) in &local[l] {
                    let r = cidx[*n];
                    for d in 0..3 {
                        for j in 0..M {
                            half[(3 * r + d) * M + j] += w * k[(3 * l + d) * M + j];
                        }
                    }
                }
            }
            let mut o = [0.0; 576];
            for l in 0..N {
                for (n, w) in &local[l] {
                    let r = cidx[*n];
                    for d in 0..3 {
                        for i in 0..24 {
                            o[i * 24 + 3 * r + d] += w * half[i * M + 3 * l + d];
                        }
                    }
                }
            }
            o
        })
        .collect();
    let mut tr: Vec<Triplet<usize, usize, f64>> = Vec::with_capacity(a.cells.len() * 300);
    for (c, k) in a.cells.iter().zip(&kc) {
        for i in 0..24 {
            let gi = 3 * coarse[c.nodes[corners[i / 3]] as usize] as usize + i % 3;
            for j in 0..24 {
                let gj = 3 * coarse[c.nodes[corners[j / 3]] as usize] as usize + j % 3;
                if gi >= gj {
                    tr.push(Triplet::new(gi, gj, k[i * 24 + j]));
                }
            }
        }
    }
    drop(kc);
    let m = 3 * nc as usize;
    let mat = SparseColMat::<usize, f64>::try_new_from_triplets(m, m, &tr).map_err(|e| format!("{e:?}"))?;
    drop(tr);
    let llt = mat.sp_cholesky(faer::Side::Lower).map_err(|_| "the equations cannot be solved: is every part held?")?;
    // smoothing: the 3 x 3 block of every node
    let mut diag = vec![[0.0; 9]; lat.len()];
    for c in &a.cells {
        let k = a.k(c);
        for (l, nd) in c.nodes.iter().enumerate() {
            for i in 0..3 {
                for j in 0..3 {
                    diag[*nd as usize][3 * i + j] += k[(3 * l + i) * M + 3 * l + j];
                }
            }
        }
    }
    diag.par_iter_mut().for_each(|d| *d = inv3(*d));
    // cells that the surface cuts tie their unknowns together so tightly that they are solved as one block each
    let hard: Vec<usize> = (0..a.cells.len()).filter(|i| matches!(a.cells[*i].k, Stiff::Own(_))).collect();
    let mut around: Vec<Vec<u32>> = vec![vec![]; lat.len()];
    a.cells.iter().enumerate().for_each(|(i, c)| c.nodes.iter().for_each(|n| around[*n as usize].push(i as u32)));
    let blocks: Vec<Box<[f32]>> = hard
        .par_iter()
        .map(|i| {
            let c = &a.cells[*i];
            let mut k = a.k(c).to_vec();
            let mut nb: Vec<u32> = c.nodes.iter().flat_map(|n| around[*n as usize].iter().copied()).filter(|x| *x as usize != *i).collect();
            nb.sort_unstable();
            nb.dedup();
            for x in nb {
                let d = &a.cells[x as usize];
                let kd = a.k(d);
                let common: Vec<(usize, usize)> = (0..N).filter_map(|l| d.nodes.iter().position(|y| *y == c.nodes[l]).map(|m| (l, m))).collect();
                for (l, m) in &common {
                    for (l2, m2) in &common {
                        for p in 0..3 {
                            for q in 0..3 {
                                k[(3 * l + p) * M + 3 * l2 + q] += kd[(3 * m + p) * M + 3 * m2 + q];
                            }
                        }
                    }
                }
            }
            invert(&mut k);
            k.iter().map(|x| *x as f32).collect()
        })
        .collect();
    drop(around);
    let mut tied = vec![false; lat.len()];
    hard.iter().for_each(|i| a.cells[*i].nodes.iter().for_each(|n| tied[*n as usize] = true));
    let mut colours: Vec<Vec<usize>> = vec![vec![]; 8];
    hard.iter().enumerate().for_each(|(b, i)| { let c = &a.cells[*i]; colours[c.at[0] % 2 + 2 * (c.at[1] % 2) + 4 * (c.at[2] % 2)].push(b) });
    let smooth = |r: &[f64], z: &mut [f64], w: f64| {
        struct P(*mut f64);
        unsafe impl Sync for P {}
        let pz = P(z.as_mut_ptr());
        for col in &colours {
            col.par_iter().for_each(|b| {
                let pz = &pz;
                let c = &a.cells[hard[*b]];
                let mut x = [0f32; M];
                for (l, n) in c.nodes.iter().enumerate() {
                    (0..3).for_each(|d| x[3 * l + d] = r[3 * *n as usize + d] as f32);
                }
                for (l, n) in c.nodes.iter().enumerate() {
                    for d in 0..3 {
                        let row = &blocks[*b][(3 * l + d) * M..(3 * l + d) * M + M];
                        let s: f32 = row.chunks_exact(9).zip(x.chunks_exact(9)).map(|(a, b)| a.iter().zip(b).map(|(p, q)| p * q).sum::<f32>()).sum();
                        // cells of one colour have no common node
                        unsafe { *pz.0.add(3 * *n as usize + d) += s as f64 * 0.5 };
                    }
                }
            });
        }
        z.par_chunks_mut(3).zip(r.par_chunks(3)).zip(&diag).zip(&tied).filter(|x| !*x.1).for_each(|(((z, r), d), _)| (0..3).for_each(|i| z[i] += w * (d[3 * i] * r[0] + d[3 * i + 1] * r[1] + d[3 * i + 2] * r[2])));
    };
    let pre = |r: &[f64], z: &mut Vec<f64>| {
        use faer::linalg::solvers::Solve;
        z.iter_mut().for_each(|v| *v = 0.0);
        let mut rc = faer::Mat::<f64>::zeros(m, 1);
        for (i, t) in up.iter().enumerate() {
            for (c, w) in t.iter().filter(|x| x.1 != 0.0) {
                for d in 0..3 {
                    rc[(3 * *c as usize + d, 0)] += w * r[3 * i + d];
                }
            }
        }
        llt.solve_in_place(rc.as_mut());
        z.par_chunks_mut(3).zip(&up).for_each(|(z, t)| {
            for (c, w) in t.iter().filter(|x| x.1 != 0.0) {
                (0..3).for_each(|d| z[d] += w * rc[(3 * *c as usize + d, 0)]);
            }
        });
        smooth(r, z, 0.9);
    };
    let dot = |x: &[f64], y: &[f64]| -> f64 { x.par_chunks(4096).zip(y.par_chunks(4096)).map(|(a, b)| a.iter().zip(b).map(|(p, q)| p * q).sum::<f64>()).sum() };
    let one = |b: &[f64]| -> R<(Vec<f64>, usize)> {
    let n = a.n;
    let mut x = vec![0.0; n];
    let mut r = b.to_vec();
    let mut z = vec![0.0; n];
    pre(&r, &mut z);
    let mut d = z.clone();
    let mut rz = dot(&r, &z);
    let first = rz.abs().max(1e-300);
    let mut ad = vec![0.0; n];
    for it in 1..=4000 {
        if watch.stop.load(std::sync::atomic::Ordering::Relaxed) {
            return Err("stopped".into());
        }
        watch.rounds.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        a.apply(&d, &mut ad);
        let al = rz / dot(&d, &ad);
        if !al.is_finite() {
            return Err("the equations cannot be solved: is every part held?".into());
        }
        x.par_iter_mut().zip(&d).for_each(|(x, d)| *x += al * d);
        r.par_iter_mut().zip(&ad).for_each(|(r, d)| *r -= al * d);
        pre(&r, &mut z);
        let nz = dot(&r, &z);
        // measured as energy: what is still missing in the displacements
        if nz.abs() < 1e-12 * first {
            return Ok((x, it));
        }
        let be = nz / rz;
        rz = nz;
        d.par_iter_mut().zip(&z).for_each(|(d, z)| *d = z + be * *d);
    }
    Err("the analysis does not settle: try a finer quality, or check for extremely thin walls".into())
    };
    run(&one)
}

/// The lowest natural frequencies by subspace iteration: a few vectors are pushed through the inverse of the
/// stiffness again and again, and the best combinations of them are taken each round (Rayleigh-Ritz).
/// Returns (Hz, the movement of every unknown) and the rounds of the solver in all.
#[allow(clippy::type_complexity)]
fn vibrate(dof: usize, mass: &[f64], modes: usize, solve: &dyn Fn(&[f64]) -> R<(Vec<f64>, usize)>) -> R<(Vec<(f64, Vec<f64>)>, usize)> {
    let nv = (modes * 2).min(modes + 6).max(modes + 2);
    let m = |i: usize| mass[i / 3];
    let dot = |x: &[f64], y: &[f64]| -> f64 { x.par_iter().zip(y).map(|(a, b)| a * b).sum() };
    // a fixed spread of starting vectors
    let mut seed = 0x9e3779b97f4a7c15u64;
    let mut x: Vec<Vec<f64>> = (0..nv)
        .map(|_| {
            (0..dof)
                .map(|_| {
                    seed ^= seed << 13;
                    seed ^= seed >> 7;
                    seed ^= seed << 17;
                    (seed >> 11) as f64 / (1u64 << 53) as f64 - 0.5
                })
                .collect()
        })
        .collect();
    let (mut rounds, mut old) = (0, vec![f64::INFINITY; nv]);
    for _ in 0..40 {
        let y: Vec<Vec<f64>> = x.iter().map(|v| v.par_iter().enumerate().map(|(i, a)| a * m(i)).collect()).collect();
        let mut z = vec![];
        for v in &y {
            let (s, r) = solve(v)?;
            rounds += r;
            z.push(s);
        }
        let mz: Vec<Vec<f64>> = z.iter().map(|v| v.par_iter().enumerate().map(|(i, a)| a * m(i)).collect()).collect();
        let mut kr = vec![vec![0.0; nv]; nv];
        let mut mr = vec![vec![0.0; nv]; nv];
        for i in 0..nv {
            for j in 0..=i {
                let k = (dot(&z[i], &y[j]) + dot(&z[j], &y[i])) / 2.0;
                let mm = dot(&z[i], &mz[j]);
                kr[i][j] = k;
                kr[j][i] = k;
                mr[i][j] = mm;
                mr[j][i] = mm;
            }
        }
        let (lam, q) = general_eigen(&kr, &mr)?;
        x = (0..nv).map(|c| (0..dof).into_par_iter().map(|i| (0..nv).map(|r| z[r][i] * q[r][c]).sum()).collect()).collect();
        let done = (0..modes).all(|i| ((lam[i] - old[i]) / lam[i]).abs() < 1e-6);
        old = lam;
        if done {
            break;
        }
    }
    Ok(((0..modes).map(|i| (old[i].max(0.0).sqrt() / std::f64::consts::TAU, x[i].clone())).collect(), rounds))
}

/// k q = λ m q for small dense symmetric matrices with m positive: λ ascending, q in columns, m-normalised.
#[allow(clippy::type_complexity)]
fn general_eigen(k: &[Vec<f64>], m: &[Vec<f64>]) -> R<(Vec<f64>, Vec<Vec<f64>>)> {
    let n = k.len();
    // m = L Lᵀ
    let mut l = vec![vec![0.0; n]; n];
    for i in 0..n {
        for j in 0..=i {
            let s = m[i][j] - (0..j).map(|p| l[i][p] * l[j][p]).sum::<f64>();
            if i == j {
                if s <= 0.0 {
                    return Err("the vibration vectors collapsed: try another quality".into());
                }
                l[i][i] = s.sqrt();
            } else {
                l[i][j] = s / l[j][j];
            }
        }
    }
    // a = L⁻¹ k L⁻ᵀ
    let solve_l = |b: &[f64]| { let mut y = vec![0.0; n]; for i in 0..n { y[i] = (b[i] - (0..i).map(|p| l[i][p] * y[p]).sum::<f64>()) / l[i][i]; } y };
    let t: Vec<Vec<f64>> = (0..n).map(|c| solve_l(&(0..n).map(|r| k[r][c]).collect::<Vec<_>>())).collect(); // columns of L⁻¹ k
    let mut a = vec![vec![0.0; n]; n];
    for r in 0..n {
        let row = solve_l(&(0..n).map(|c| t[c][r]).collect::<Vec<_>>());
        for c in 0..n {
            a[r][c] = row[c];
        }
    }
    for r in 0..n {
        for c in 0..r {
            let v = (a[r][c] + a[c][r]) / 2.0;
            a[r][c] = v;
            a[c][r] = v;
        }
    }
    // Jacobi rotations
    let mut v: Vec<Vec<f64>> = (0..n).map(|i| (0..n).map(|j| if i == j { 1.0 } else { 0.0 }).collect()).collect();
    for _ in 0..100 {
        let off: f64 = (0..n).flat_map(|i| (0..n).filter(move |j| *j != i).map(move |j| (i, j))).map(|(i, j)| a[i][j] * a[i][j]).sum();
        let diag: f64 = (0..n).map(|i| a[i][i] * a[i][i]).sum();
        if off <= 1e-24 * diag {
            break;
        }
        for p in 0..n {
            for q in p + 1..n {
                if a[p][q].abs() < 1e-300 {
                    continue;
                }
                let th = (a[q][q] - a[p][p]) / (2.0 * a[p][q]);
                let t = th.signum() / (th.abs() + (th * th + 1.0).sqrt());
                let t = if th == 0.0 { 1.0 } else { t };
                let (c, s) = (1.0 / (t * t + 1.0).sqrt(), t / (t * t + 1.0).sqrt());
                for r in 0..n {
                    let (x, y) = (a[r][p], a[r][q]);
                    a[r][p] = c * x - s * y;
                    a[r][q] = s * x + c * y;
                }
                for r in 0..n {
                    let (x, y) = (a[p][r], a[q][r]);
                    a[p][r] = c * x - s * y;
                    a[q][r] = s * x + c * y;
                }
                for r in 0..n {
                    let (x, y) = (v[r][p], v[r][q]);
                    v[r][p] = c * x - s * y;
                    v[r][q] = s * x + c * y;
                }
            }
        }
    }
    let mut order: Vec<usize> = (0..n).collect();
    order.sort_by(|i, j| a[*i][*i].total_cmp(&a[*j][*j]));
    // back: q = L⁻ᵀ v
    let solve_lt = |b: &[f64]| { let mut y = vec![0.0; n]; for i in (0..n).rev() { y[i] = (b[i] - (i + 1..n).map(|p| l[p][i] * y[p]).sum::<f64>()) / l[i][i]; } y };
    let mut q = vec![vec![0.0; n]; n];
    for (c, o) in order.iter().enumerate() {
        let col = solve_lt(&(0..n).map(|r| v[r][*o]).collect::<Vec<_>>());
        for r in 0..n {
            q[r][c] = col[r];
        }
    }
    Ok((order.iter().map(|o| a[*o][*o]).collect(), q))
}

#[cfg(test)]
mod tests {
    use super::*;
    use tenon_kernel::{BoolOp, Frame, Shape};

    fn steel() -> Material {
        Material { name: "steel".into(), e: 210_000.0, nu: 0.3, strength: 235.0, density: 7.85, conduct: 50.0 }
    }
    fn problem(s: &Shape, cells: usize, hold: impl Fn(DVec3, DVec3) -> bool, push: impl Fn(DVec3, DVec3) -> bool, p: Push) -> Problem {
        let t = s.topo();
        let f = |g: &dyn Fn(DVec3, DVec3) -> bool| -> Faces { t.faces.iter().enumerate().filter(|(_, f)| f.kind == "plane" && g(f.center, f.normal)).map(|(i, _)| (0, i as u32)).collect() };
        Problem { parts: vec![(s.mesh(0.02, 0.12).unwrap(), Xf::IDENTITY, steel())], holds: vec![(f(&hold), Hold::Fixed)], pushes: vec![(f(&push), p)], gravity: DVec3::ZERO, cells, modes: 0, heat: false, watch: Default::default() }
    }
    fn near(a: f64, b: f64, tol: f64, what: &str) {
        println!("{what}: {a:.5} expected {b:.5}, {:+.2}%", (a / b - 1.0) * 100.0);
        assert!((a / b - 1.0).abs() < tol, "{what}: {a} is not {b}");
    }

    /// Bending of a cantilever, straight and turned in space so that no cell fits.
    #[test]
    fn cantilever() {
        tenon_kernel::init();
        let (l, b, h, f) = (100.0, 10.0, 8.0, 100.0);
        let i = b * h * h * h / 12.0;
        let e = 210_000.0;
        // Timoshenko: bending and shear
        let want = f * l * l * l / (3.0 * e * i) + 1.2 * f * l / (e / 2.6 * b * h);
        for (name, x) in [("straight", Xf::IDENTITY), ("turned", Xf::rotate(DVec3::ZERO, DVec3::new(1.0, 2.0, 0.5).normalize(), 31.0))] {
            let s = Shape::cuboid(&Frame { o: DVec3::new(0.0, -b / 2.0, -h / 2.0), ..Frame::XY }, DVec3::new(l, b, h), "a").unwrap().transform(&x).unwrap();
            let (d, down) = (x.dir(DVec3::X), x.dir(DVec3::Z));
            let t = std::time::Instant::now();
            let r = solve(&problem(&s, 2000, |_, n| n.dot(d) < -0.99, |_, n| n.dot(d) > 0.99, Push::Force(-down * f))).unwrap();
            println!("{name}: {} cells {} unknowns {} rounds {:?}", r.cells, r.unknowns, r.rounds, t.elapsed());
            let tip = r.field.u.iter().map(|u| glam::Vec3::from_array(*u).as_dvec3().length()).fold(0.0, f64::max);
            near(tip, want, 0.02, "deflection");
            assert!((r.reactions[0] - down * f).length() < 0.5, "{:?}", r.reactions);
            // stress half way along, on top
            let m = r.field.pos.iter().zip(&r.field.s).filter(|(p, _)| { let q = x.inv().pt(glam::Vec3::from_array(**p).as_dvec3()); (q.x - 50.0).abs() < 4.0 && q.z > h / 2.0 - 1e-3 }).map(|(p, s)| (x.inv().pt(glam::Vec3::from_array(*p).as_dvec3()).x, *s as f64)).min_by(|a, b| (a.0 - 50.0).abs().total_cmp(&(b.0 - 50.0).abs())).unwrap();
            near(m.1, f * (l - m.0) * h / 2.0 / i, 0.04, "bending stress");
        }
    }

    /// A plate with a small hole under tension: three times the stress at the hole.
    #[test]
    fn plate_with_a_hole() {
        tenon_kernel::init();
        let s = Shape::cuboid(&Frame { o: DVec3::new(-60.0, -40.0, 0.0), ..Frame::XY }, DVec3::new(120.0, 80.0, 4.0), "a").unwrap();
        let c = Shape::cylinder(&Frame { o: DVec3::new(0.0, 0.0, -1.0), ..Frame::XY }, 8.0, 8.0, 6.0, "h").unwrap();
        let s = Shape::boolean(BoolOp::Cut, &[s], &[c], false).unwrap();
        let t = std::time::Instant::now();
        let r = solve(&problem(&s, 8000, |_, n| n.x < -0.99, |_, n| n.x > 0.99, Push::Force(DVec3::new(100.0 * 320.0, 0.0, 0.0)))).unwrap();
        println!("{} cells {} unknowns {} rounds {:?}", r.cells, r.unknowns, r.rounds, t.elapsed());
        assert!((r.reactions[0].x + 32000.0).abs() < 1.0);
        let m = r.field.pos.iter().zip(&r.field.s).filter(|(p, _)| p[0].hypot(p[1]) < 8.1).map(|x| *x.1 as f64).fold(0.0, f64::max);
        // Heywood for a finite width: 3.13 times the stress of the plate without a hole
        near(m, 100.0 * (2.0 + 0.8f64.powi(3)) / 0.8, 0.03, "stress at the hole");
    }

    /// A thick pipe under pressure inside (Lamé), a curved shape that no cell fits. Sliding supports.
    #[test]
    fn pipe_under_pressure() {
        tenon_kernel::init();
        let (a, b, p) = (10.0, 20.0, 50.0);
        let o = Shape::cylinder(&Frame::XY, b, b, 20.0, "o").unwrap();
        let i = Shape::cylinder(&Frame { o: DVec3::new(0.0, 0.0, -1.0), ..Frame::XY }, a, a, 22.0, "i").unwrap();
        let q = Shape::cuboid(&Frame { o: DVec3::new(0.0, 0.0, -1.0), ..Frame::XY }, DVec3::new(30.0, 30.0, 22.0), "q").unwrap();
        let s = Shape::boolean(BoolOp::Intersect, &[Shape::boolean(BoolOp::Cut, &[o], &[i], false).unwrap()], &[q], false).unwrap();
        let t = s.topo();
        let mut pr = problem(&s, 4000, |_, _| false, |_, _| false, Push::Pressure(p));
        pr.holds = vec![(t.faces.iter().enumerate().filter(|(_, f)| f.kind == "plane").map(|(i, _)| (0, i as u32)).collect(), Hold::Slide)];
        pr.pushes = vec![(t.faces.iter().enumerate().filter(|(_, f)| f.radius.is_some_and(|r| (r - a).abs() < 1e-6)).map(|(i, _)| (0, i as u32)).collect(), Push::Pressure(p))];
        let r = solve(&pr).unwrap();
        println!("{} cells {} unknowns {} rounds", r.cells, r.unknowns, r.rounds);
        let k = p * a * a / (b * b - a * a);
        let at = |x: f64| { // plane strain
            let (sr, st) = (k * (1.0 - b * b / (x * x)), k * (1.0 + b * b / (x * x)));
            let sz = 0.3 * (sr + st);
            ((0.5 * ((sr - st).powi(2) + (st - sz).powi(2) + (sz - sr).powi(2))).sqrt(), (st - 0.3 * (sr + sz)) / 210_000.0 * x)
        };
        for (x, name) in [(a, "inside"), (b, "outside")] {
            let l: Vec<(f64, f64)> = r.field.pos.iter().enumerate().filter(|(_, p)| ((p[0].hypot(p[1]) as f64) - x).abs() < 1e-3).map(|(i, _)| (r.field.s[i] as f64, glam::Vec3::from_array(r.field.u[i]).as_dvec3().length())).collect();
            let m = |f: &dyn Fn(&(f64, f64)) -> f64| l.iter().map(f).sum::<f64>() / l.len() as f64;
            near(m(&|v| v.0), at(x).0, 0.05, &format!("stress {name}"));
            near(m(&|v| v.1), at(x).1, 0.02, &format!("widening {name}"));
        }
    }

    /// The weight of a part pulls with its mass times g.
    #[test]
    fn weight() {
        tenon_kernel::init();
        let s = Shape::cuboid(&Frame::XY, DVec3::new(100.0, 20.0, 10.0), "a").unwrap();
        let mut p = problem(&s, 800, |_, n| n.x < -0.99, |_, _| false, Push::Force(DVec3::ZERO));
        p.pushes.clear();
        p.gravity = DVec3::new(0.0, 0.0, -9810.0);
        let r = solve(&p).unwrap();
        // 20 000 mm3 of steel: 157 g, 1.54 N
        near(-r.applied.z, 20_000.0 * 7.85e-6 * 9.81, 0.01, "weight");
    }

    /// A cantilever's first two bending frequencies (Euler-Bernoulli), across the thin and the wide side.
    #[test]
    fn natural_frequencies() {
        tenon_kernel::init();
        let (l, b, h) = (100.0, 10.0, 8.0);
        let s = Shape::cuboid(&Frame { o: DVec3::new(0.0, -b / 2.0, -h / 2.0), ..Frame::XY }, DVec3::new(l, b, h), "a").unwrap();
        let mut p = problem(&s, 2000, |_, n| n.x < -0.99, |_, _| false, Push::Force(DVec3::ZERO));
        p.pushes.clear();
        p.modes = 2;
        let t = std::time::Instant::now();
        let r = solve(&p).unwrap();
        println!("{} cells, {} rounds, {:?}", r.cells, r.rounds, t.elapsed());
        let f = |i: f64| 1.8751f64.powi(2) / std::f64::consts::TAU * (210_000.0 * i / (7.85e-9 * b * h * l.powi(4))).sqrt();
        near(r.modes[0].0, f(b * h * h * h / 12.0), 0.04, "first frequency");
        near(r.modes[1].0, f(h * b * b * b / 12.0), 0.04, "second frequency");
        // the free end moves most
        let tip = r.field.pos.iter().zip(&r.modes[0].1).filter(|(p, _)| p[0] > 99.9).map(|(_, u)| glam::Vec3::from_array(*u).length()).fold(0.0, f32::max);
        assert!(tip > 0.95, "{tip}");
    }

    /// Heat along a bar between two temperatures, straight and turned; heat into a cube that the air cools.
    #[test]
    fn steady_heat() {
        tenon_kernel::init();
        let (l, b) = (100.0, 10.0);
        for (name, x) in [("straight", Xf::IDENTITY), ("turned", Xf::rotate(DVec3::ZERO, DVec3::new(1.0, 2.0, 0.5).normalize(), 31.0))] {
            let s = Shape::cuboid(&Frame { o: DVec3::new(0.0, -b / 2.0, -b / 2.0), ..Frame::XY }, DVec3::new(l, b, b), "a").unwrap().transform(&x).unwrap();
            let d = x.dir(DVec3::X);
            let t = s.topo();
            let f = |g: &dyn Fn(DVec3) -> bool| -> Faces { t.faces.iter().enumerate().filter(|(_, f)| g(f.normal)).map(|(i, _)| (0, i as u32)).collect() };
            let mut p = problem(&s, 1500, |_, _| false, |_, _| false, Push::Heat(0.0));
            p.heat = true;
            p.pushes.clear();
            p.holds = vec![(f(&|n| n.dot(d) < -0.99), Hold::Temp(100.0)), (f(&|n| n.dot(d) > 0.99), Hold::Temp(0.0))];
            let r = solve(&p).unwrap();
            // steel 50 W/(m K): 0.05 W/(mm K) * 100 mm² * 100 K / 100 mm
            near(r.reactions[1].x, 5.0, 0.02, &format!("{name}: heat through"));
            near(-r.reactions[0].x, 5.0, 0.02, &format!("{name}: heat in"));
            let mid: Vec<f64> = r.field.pos.iter().zip(&r.field.s).filter(|(q, _)| (x.inv().pt(glam::Vec3::from_array(**q).as_dvec3()).x - 50.0).abs() < 1.0).map(|x| *x.1 as f64).collect();
            near(mid.iter().sum::<f64>() / mid.len() as f64, 50.0, 0.02, &format!("{name}: middle"));
            // heat pushed in at the far end instead
            p.holds.truncate(1);
            p.holds[0].1 = Hold::Temp(20.0);
            p.pushes = vec![(f(&|n| n.dot(d) > 0.99), Push::Heat(5.0))];
            let r = solve(&p).unwrap();
            let hot = r.field.s.iter().copied().fold(f32::MIN, f32::max) as f64;
            near(hot, 120.0, 0.01, &format!("{name}: hot end"));
        }
        // copper cube, 1 W in at the top, the other sides in still air: nearly one temperature, 1 W / (10 W/(m² K) * 2000 mm²)
        let s = Shape::cuboid(&Frame::XY, DVec3::splat(20.0), "c").unwrap();
        let t = s.topo();
        let mut p = problem(&s, 500, |_, _| false, |_, _| false, Push::Heat(1.0));
        p.parts[0].2.conduct = 390.0;
        p.heat = true;
        p.holds = vec![(t.faces.iter().enumerate().filter(|(_, f)| f.normal.z < 0.9).map(|(i, _)| (0, i as u32)).collect(), Hold::Film(10.0, 20.0))];
        p.pushes = vec![(t.faces.iter().enumerate().filter(|(_, f)| f.normal.z > 0.9).map(|(i, _)| (0, i as u32)).collect(), Push::Heat(1.0))];
        let r = solve(&p).unwrap();
        let mean = r.field.s.iter().map(|v| *v as f64).sum::<f64>() / r.field.s.len() as f64;
        near(mean, 70.0, 0.01, "cube in air");
        near(r.reactions[0].x, 1.0, 0.01, "heat to the air");
        // nothing to lose heat to
        p.holds.clear();
        assert!(solve(&p).err().unwrap().contains("nothing sets the temperature"));
    }

    #[test]
    fn tells_what_is_missing() {
        tenon_kernel::init();
        let s = Shape::cuboid(&Frame::XY, DVec3::new(20.0, 10.0, 5.0), "a").unwrap();
        let mut p = problem(&s, 300, |_, _| false, |_, n| n.z > 0.9, Push::Pressure(1.0));
        assert!(solve(&p).err().unwrap().contains("add a support"));
        p.holds = vec![(s.topo().faces.iter().enumerate().filter(|(_, f)| f.normal.z < -0.9).map(|(i, _)| (0, i as u32)).collect(), Hold::Slide)];
        let e = solve(&p).err().unwrap();
        assert!(e.contains("can still"), "{e}");
    }
}
