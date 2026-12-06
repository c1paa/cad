//! Triangles in a bounding volume tree: rays, distances, collisions, and the exact cuts of axis-parallel lines that the
//! strength analysis integrates along.
use glam::DVec3;
use tenon_kernel::{Mesh, Shape, Xf};

#[derive(Clone, Copy)]
struct Node {
    lo: DVec3,
    hi: DVec3,
    /// leaf: first triangle; inner node: index of the right child (the left one follows directly)
    a: u32,
    /// number of triangles, 0 for inner nodes
    n: u32,
}

#[derive(Clone, Default)]
pub struct Tris {
    pub v: Vec<[DVec3; 3]>,
    /// body and face of each triangle
    pub of: Vec<(u32, u32)>,
    nodes: Vec<Node>,
}

/// Closest points of two segments, squared distance.
fn seg_seg(p: DVec3, p2: DVec3, q: DVec3, q2: DVec3) -> (f64, DVec3, DVec3) {
    let (d1, d2, r) = (p2 - p, q2 - q, p - q);
    let (a, e, f) = (d1.length_squared(), d2.length_squared(), d2.dot(r));
    let (c, b) = (d1.dot(r), d1.dot(d2));
    let den = a * e - b * b;
    let mut s = if den > 1e-14 * a * e {
        ((b * f - c * e) / den).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let mut t = if e > 0.0 { (b * s + f) / e } else { 0.0 };
    if t < 0.0 {
        t = 0.0;
        s = if a > 0.0 {
            (-c / a).clamp(0.0, 1.0)
        } else {
            0.0
        };
    } else if t > 1.0 {
        t = 1.0;
        s = if a > 0.0 {
            ((b - c) / a).clamp(0.0, 1.0)
        } else {
            0.0
        };
    }
    let (x, y) = (p + d1 * s, q + d2 * t);
    (x.distance_squared(y), x, y)
}

/// Closest point of a triangle (Ericson, Real-Time Collision Detection).
pub fn closest_on(p: DVec3, t: &[DVec3; 3]) -> DVec3 {
    let [a, b, c] = *t;
    let (ab, ac, ap) = (b - a, c - a, p - a);
    let (d1, d2) = (ab.dot(ap), ac.dot(ap));
    if d1 <= 0.0 && d2 <= 0.0 {
        return a;
    }
    let bp = p - b;
    let (d3, d4) = (ab.dot(bp), ac.dot(bp));
    if d3 >= 0.0 && d4 <= d3 {
        return b;
    }
    let vc = d1 * d4 - d3 * d2;
    if vc <= 0.0 && d1 >= 0.0 && d3 <= 0.0 {
        return a + ab * (d1 / (d1 - d3));
    }
    let cp = p - c;
    let (d5, d6) = (ab.dot(cp), ac.dot(cp));
    if d6 >= 0.0 && d5 <= d6 {
        return c;
    }
    let vb = d5 * d2 - d1 * d6;
    if vb <= 0.0 && d2 >= 0.0 && d6 <= 0.0 {
        return a + ac * (d2 / (d2 - d6));
    }
    let va = d3 * d6 - d5 * d4;
    if va <= 0.0 && (d4 - d3) >= 0.0 && (d5 - d6) >= 0.0 {
        return b + (c - b) * ((d4 - d3) / ((d4 - d3) + (d5 - d6)));
    }
    let k = 1.0 / (va + vb + vc);
    a + ab * (vb * k) + ac * (vc * k)
}

/// Does segment pq pass through the triangle?
fn pierces(p: DVec3, q: DVec3, t: &[DVec3; 3]) -> Option<DVec3> {
    let n = (t[1] - t[0]).cross(t[2] - t[0]);
    let (a, b) = ((p - t[0]).dot(n), (q - t[0]).dot(n));
    if a * b > 0.0 || a == b {
        return None;
    }
    let x = p + (q - p) * (a / (a - b));
    (0..3)
        .all(|i| (t[(i + 1) % 3] - t[i]).cross(x - t[i]).dot(n) >= 0.0)
        .then_some(x)
}

/// Squared distance of two triangles and where; zero when they cross.
fn tri_tri(a: &[DVec3; 3], b: &[DVec3; 3]) -> (f64, DVec3, DVec3) {
    for i in 0..3 {
        if let Some(x) =
            pierces(a[i], a[(i + 1) % 3], b).or_else(|| pierces(b[i], b[(i + 1) % 3], a))
        {
            return (0.0, x, x);
        }
    }
    let mut best = (f64::INFINITY, DVec3::ZERO, DVec3::ZERO);
    for i in 0..3 {
        for j in 0..3 {
            let s = seg_seg(a[i], a[(i + 1) % 3], b[j], b[(j + 1) % 3]);
            if s.0 < best.0 {
                best = s;
            }
        }
        for (x, y, flip) in [(a[i], b, false), (b[i], a, true)] {
            let c = closest_on(x, y);
            let d = c.distance_squared(x);
            if d < best.0 {
                best = if flip { (d, c, x) } else { (d, x, c) };
            }
        }
    }
    best
}

impl Tris {
    pub fn new(parts: &[(&Mesh, Xf)]) -> Tris {
        let (mut v, mut of) = (vec![], vec![]);
        for (bi, (m, x)) in parts.iter().enumerate() {
            let p: Vec<DVec3> = m
                .pos
                .iter()
                .map(|p| x.pt(DVec3::new(p[0] as f64, p[1] as f64, p[2] as f64)))
                .collect();
            for f in 0..m.face_start.len().saturating_sub(1) {
                for t in
                    m.idx[m.face_start[f] as usize..m.face_start[f + 1] as usize].chunks_exact(3)
                {
                    let q = [p[t[0] as usize], p[t[1] as usize], p[t[2] as usize]];
                    if (q[1] - q[0]).cross(q[2] - q[0]).length_squared() > 1e-24 {
                        v.push(q);
                        of.push((bi as u32, f as u32));
                    }
                }
            }
        }
        Tris::from_list(v, of)
    }
    pub fn from_shape(s: &Shape, lin: f64, ang: f64) -> Result<Tris, String> {
        Ok(Tris::new(&[(&*s.mesh(lin, ang)?, Xf::IDENTITY)]))
    }
    fn from_list(v: Vec<[DVec3; 3]>, of: Vec<(u32, u32)>) -> Tris {
        let mut ord: Vec<u32> = (0..v.len() as u32).collect();
        let mid: Vec<DVec3> = v.iter().map(|t| (t[0] + t[1] + t[2]) / 3.0).collect();
        let mut nodes = vec![];
        fn go(
            ord: &mut [u32],
            first: usize,
            v: &[[DVec3; 3]],
            mid: &[DVec3],
            nodes: &mut Vec<Node>,
        ) {
            let (lo, hi) = ord
                .iter()
                .flat_map(|i| v[*i as usize])
                .fold((DVec3::INFINITY, DVec3::NEG_INFINITY), |(l, h), p| {
                    (l.min(p), h.max(p))
                });
            let me = nodes.len();
            nodes.push(Node {
                lo,
                hi,
                a: first as u32,
                n: ord.len() as u32,
            });
            if ord.len() <= 4 {
                return;
            }
            let (l, h) = ord
                .iter()
                .fold((DVec3::INFINITY, DVec3::NEG_INFINITY), |(l, h), i| {
                    (l.min(mid[*i as usize]), h.max(mid[*i as usize]))
                });
            let e = h - l;
            let ax = if e.x >= e.y && e.x >= e.z {
                0
            } else if e.y >= e.z {
                1
            } else {
                2
            };
            let k = ord.len() / 2;
            ord.select_nth_unstable_by(k, |a, b| {
                mid[*a as usize][ax].total_cmp(&mid[*b as usize][ax])
            });
            nodes[me].n = 0;
            let (x, y) = ord.split_at_mut(k);
            go(x, first, v, mid, nodes);
            nodes[me].a = nodes.len() as u32;
            go(y, first + k, v, mid, nodes);
        }
        if !ord.is_empty() {
            go(&mut ord, 0, &v, &mid, &mut nodes);
        }
        Tris {
            v: ord.iter().map(|i| v[*i as usize]).collect(),
            of: ord.iter().map(|i| of[*i as usize]).collect(),
            nodes,
        }
    }
    /// Only the triangles of some faces.
    pub fn only(&self, f: &[(u32, u32)]) -> Tris {
        let k: Vec<usize> = (0..self.v.len())
            .filter(|i| f.contains(&self.of[*i]))
            .collect();
        Tris::from_list(
            k.iter().map(|i| self.v[*i]).collect(),
            k.iter().map(|i| self.of[*i]).collect(),
        )
    }
    /// Distance of a point to the surface, when it is not more than `upto`.
    pub fn distance_to(&self, p: DVec3, upto: f64) -> Option<(f64, usize)> {
        let mut best = (upto * upto, usize::MAX);
        let mut st = if self.nodes.is_empty() {
            vec![]
        } else {
            vec![0usize]
        };
        while let Some(i) = st.pop() {
            let n = &self.nodes[i];
            if (n.lo - p).max(p - n.hi).max(DVec3::ZERO).length_squared() > best.0 {
                continue;
            }
            if n.n == 0 {
                st.extend([n.a as usize, i + 1]);
                continue;
            }
            for k in n.a as usize..(n.a + n.n) as usize {
                let d = closest_on(p, &self.v[k]).distance_squared(p);
                if d <= best.0 {
                    best = (d, k);
                }
            }
        }
        (best.1 != usize::MAX).then(|| (best.0.sqrt(), best.1))
    }
    pub fn is_empty(&self) -> bool {
        self.v.is_empty()
    }
    pub fn bounds(&self) -> (DVec3, DVec3) {
        self.nodes
            .first()
            .map_or((DVec3::ZERO, DVec3::ZERO), |n| (n.lo, n.hi))
    }
    pub fn normal(&self, i: usize) -> DVec3 {
        let t = &self.v[i];
        (t[1] - t[0]).cross(t[2] - t[0]).normalize_or_zero()
    }

    /// All places where the line parallel to an axis through (u, v) enters (+1) or leaves (-1) a body, in order.
    /// Neighbouring triangles never both claim or both miss a line through their common edge.
    pub fn line(&self, ax: usize, u: f64, v: f64, out: &mut Vec<(f64, u32, i8)>) {
        out.clear();
        if self.nodes.is_empty() {
            return;
        }
        let (a, b) = ((ax + 1) % 3, (ax + 2) % 3);
        let mut st = vec![0usize];
        while let Some(i) = st.pop() {
            let n = &self.nodes[i];
            if u < n.lo[a] || u > n.hi[a] || v < n.lo[b] || v > n.hi[b] {
                continue;
            }
            if n.n == 0 {
                st.extend([n.a as usize, i + 1]);
                continue;
            }
            for k in n.a as usize..(n.a + n.n) as usize {
                let t = &self.v[k];
                let mut w = [0.0; 3];
                let mut sg = 0i32;
                let mut inside = true;
                for e in 0..3 {
                    let (mut p, mut q) =
                        ((t[e][a], t[e][b]), (t[(e + 1) % 3][a], t[(e + 1) % 3][b]));
                    // the same arithmetic for both owners of an edge
                    let sw = p > q;
                    if sw {
                        std::mem::swap(&mut p, &mut q);
                    }
                    let mut x = (q.0 - p.0) * (v - p.1) - (q.1 - p.1) * (u - p.0);
                    let mut s = if x > 0.0 {
                        1
                    } else if x < 0.0 {
                        -1
                    } else {
                        1
                    };
                    if sw {
                        x = -x;
                        s = -s;
                    }
                    w[(e + 2) % 3] = x;
                    if sg == 0 {
                        sg = s;
                    } else if s != sg {
                        inside = false;
                        break;
                    }
                }
                let sum = w[0] + w[1] + w[2];
                if inside && sum != 0.0 {
                    let z = (w[0] * t[0][ax] + w[1] * t[1][ax] + w[2] * t[2][ax]) / sum;
                    // a positive area in (a, b) means that the normal points along the axis: the line leaves
                    out.push((z, self.of[k].0, if sg > 0 { -1 } else { 1 }));
                }
            }
        }
        out.sort_by(|x, y| x.0.total_cmp(&y.0));
    }

    /// First hit of a ray beyond `from`: distance and triangle.
    pub fn ray(&self, o: DVec3, d: DVec3, from: f64, to: f64) -> Option<(f64, usize)> {
        let inv = DVec3::new(1.0 / d.x, 1.0 / d.y, 1.0 / d.z);
        let mut best: Option<(f64, usize)> = None;
        let mut st = if self.nodes.is_empty() {
            vec![]
        } else {
            vec![0usize]
        };
        while let Some(i) = st.pop() {
            let n = &self.nodes[i];
            let (p, q) = ((n.lo - o) * inv, (n.hi - o) * inv);
            let (t0, t1) = (p.min(q).max_element(), p.max(q).min_element());
            if t0.is_nan() || t1.is_nan() || t0.max(from) > t1.min(best.map_or(to, |b| b.0)) {
                if !(t0.is_nan() || t1.is_nan()) {
                    continue;
                }
            }
            if n.n == 0 {
                st.extend([n.a as usize, i + 1]);
                continue;
            }
            for k in n.a as usize..(n.a + n.n) as usize {
                let [a, b, c] = self.v[k];
                let (e1, e2) = (b - a, c - a);
                let h = d.cross(e2);
                let det = e1.dot(h);
                if det.abs() < 1e-14 {
                    continue;
                }
                let s = (o - a) / det;
                let u = s.dot(h);
                let r = s.cross(e1);
                let v = d.dot(r);
                let t = e2.dot(r);
                if u >= -1e-9
                    && v >= -1e-9
                    && u + v <= 1.0 + 1e-9
                    && t > from
                    && t < best.map_or(to, |b| b.0)
                {
                    best = Some((t, k));
                }
            }
        }
        best
    }

    pub fn inside(&self, p: DVec3) -> bool {
        // a skew direction meets no edge in practice; three of them vote
        let dirs = [
            DVec3::new(0.5371, 0.3127, 0.7834),
            DVec3::new(-0.2873, 0.8129, 0.5066),
            DVec3::new(0.6913, -0.5581, -0.4587),
        ];
        dirs.iter()
            .filter(|d| {
                let d = d.normalize();
                let mut t = 0.0;
                let mut n = 0;
                while let Some((x, _)) = self.ray(p, d, t, f64::INFINITY) {
                    n += 1;
                    t = x + 1e-9;
                    if n > 400 {
                        break;
                    }
                }
                n % 2 == 1
            })
            .count()
            >= 2
    }

    /// Smallest distance to another set placed by `x`, looking no further than `upto`. Zero when surfaces cross.
    pub fn distance(&self, o: &Tris, x: &Xf, upto: f64) -> Option<(f64, DVec3, DVec3)> {
        if self.nodes.is_empty() || o.nodes.is_empty() {
            return None;
        }
        // boxes of the other set in our coordinates
        let place = |n: &Node| -> (DVec3, DVec3) {
            let (c, h) = (x.pt((n.lo + n.hi) / 2.0), (n.hi - n.lo) / 2.0);
            let e = x.dir(DVec3::X).abs() * h.x
                + x.dir(DVec3::Y).abs() * h.y
                + x.dir(DVec3::Z).abs() * h.z;
            (c - e, c + e)
        };
        let gap = |a: &Node, b: &(DVec3, DVec3)| {
            (b.0 - a.hi)
                .max(a.lo - b.1)
                .max(DVec3::ZERO)
                .length_squared()
        };
        let mut best = (upto * upto, DVec3::ZERO, DVec3::ZERO);
        let mut found = false;
        let b0 = place(&o.nodes[0]);
        let mut st = vec![(gap(&self.nodes[0], &b0), 0usize, 0usize, b0)];
        while let Some((g, i, j, bj)) = st.pop() {
            if g > best.0 || (found && g >= best.0) {
                continue;
            }
            let (a, b) = (self.nodes[i], o.nodes[j]);
            if a.n > 0 && b.n > 0 {
                for q in b.a as usize..(b.a + b.n) as usize {
                    let t = o.v[q].map(|p| x.pt(p));
                    for p in a.a as usize..(a.a + a.n) as usize {
                        let r = tri_tri(&self.v[p], &t);
                        if r.0 < best.0 || (!found && r.0 <= best.0) {
                            best = r;
                            found = true;
                            if r.0 == 0.0 {
                                return Some((0.0, r.1, r.2));
                            }
                        }
                    }
                }
                continue;
            }
            let split_a = b.n > 0
                || (a.n == 0 && (a.hi - a.lo).length_squared() >= (b.hi - b.lo).length_squared());
            let mut next: Vec<_> = if split_a {
                [i + 1, a.a as usize]
                    .into_iter()
                    .map(|k| (gap(&self.nodes[k], &bj), k, j, bj))
                    .collect()
            } else {
                [j + 1, b.a as usize]
                    .into_iter()
                    .map(|k| {
                        let p = place(&o.nodes[k]);
                        (gap(&a, &p), i, k, p)
                    })
                    .collect()
            };
            // the nearer one is looked at first
            next.sort_by(|p, q| q.0.total_cmp(&p.0));
            st.extend(next);
        }
        found.then(|| (best.0.sqrt(), best.1, best.2))
    }

    /// Do two bodies share space? Touching within `tol` does not count.
    pub fn collides(&self, o: &Tris, x: &Xf) -> Option<DVec3> {
        match self.distance(o, x, 1e-9) {
            Some((d, p, _)) if d <= 1e-9 => Some(p),
            _ => {
                // one inside the other
                let q = x.pt(o.v.first()?[0]);
                let (l, h) = self.bounds();
                if q.cmpge(l).all() && q.cmple(h).all() && self.inside(q) {
                    return Some(q);
                }
                let y = x.inv();
                let p = y.pt(self.v.first()?[0]);
                let (l, h) = o.bounds();
                (p.cmpge(l).all() && p.cmple(h).all() && o.inside(p)).then(|| x.pt(p))
            }
        }
    }

    /// Thickness of the material below the middle of triangles: smallest value, where, and the face.
    pub fn thinnest(&self, most: usize) -> Option<(f64, DVec3, (u32, u32))> {
        use rayon::prelude::*;
        let step = (self.v.len() / most.max(1)).max(1);
        (0..self.v.len())
            .into_par_iter()
            .step_by(step)
            .filter_map(|i| {
                let t = &self.v[i];
                let (p, n) = ((t[0] + t[1] + t[2]) / 3.0, self.normal(i));
                let (d, k) = self.ray(p, -n, 1e-6, f64::INFINITY)?;
                // only walls: the other side looks away
                (self.normal(k).dot(n) < -0.94).then_some((d, p - n * (d / 2.0), self.of[i]))
            })
            .min_by(|a, b| a.0.total_cmp(&b.0))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tenon_kernel::Frame;

    #[test]
    fn rays_lines_distances() {
        tenon_kernel::init();
        let b = Tris::from_shape(
            &Shape::cuboid(&Frame::XY, DVec3::new(10.0, 8.0, 3.0), "a").unwrap(),
            0.1,
            0.3,
        )
        .unwrap();
        let mut l = vec![];
        b.line(2, 5.0, 4.0, &mut l); // through the diagonal of both faces
        assert_eq!(
            l.iter().map(|x| (x.0, x.2)).collect::<Vec<_>>(),
            [(0.0, 1), (3.0, -1)]
        );
        b.line(0, 4.0, 1.0, &mut l);
        assert_eq!(
            l.iter().map(|x| (x.0, x.2)).collect::<Vec<_>>(),
            [(0.0, 1), (10.0, -1)]
        );
        assert!(b.inside(DVec3::new(1.0, 1.0, 1.0)) && !b.inside(DVec3::new(1.0, 1.0, 4.0)));
        let (t, _) = b
            .ray(DVec3::new(2.0, 2.0, 9.0), DVec3::NEG_Z, 0.0, 100.0)
            .unwrap();
        assert!((t - 6.0).abs() < 1e-9);
        let far = Xf::translate(DVec3::new(14.0, 11.0, 0.0));
        assert!((b.distance(&b, &far, 100.0).unwrap().0 - 5.0).abs() < 1e-9);
        assert!(b.distance(&b, &far, 4.0).is_none());
        assert!(
            b.collides(&b, &far).is_none()
                && b.collides(&b, &Xf::translate(DVec3::new(3.0, 1.0, 1.0)))
                    .is_some()
        );
        let s = Tris::from_shape(
            &Shape::cuboid(
                &Frame {
                    o: DVec3::ONE,
                    ..Frame::XY
                },
                DVec3::ONE,
                "a",
            )
            .unwrap(),
            0.1,
            0.3,
        )
        .unwrap();
        assert!(
            b.collides(&s, &Xf::IDENTITY).is_some(),
            "a small body inside a large one"
        );
        assert!((b.thinnest(1000).unwrap().0 - 3.0).abs() < 1e-9);
        let c = Tris::from_shape(
            &Shape::cylinder(&Frame::XY, 5.0, 5.0, 10.0, "c").unwrap(),
            0.01,
            0.1,
        )
        .unwrap();
        for i in 0..40 {
            c.line(2, 0.137 * i as f64 - 2.7, 0.05 * i as f64 - 1.0, &mut l);
            assert_eq!(l.len(), 2, "{i}");
        }
    }
}
