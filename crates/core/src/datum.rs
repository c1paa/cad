//! Datum planes, axes and points placed on curves and faces: tangent and normal planes, normals of faces, points along
//! curves, crossings with planes, centres of mass (decisions/0042). Which cases exist follows the attachment modes of
//! FreeCAD (src/Mod/Part/App/Attacher.cpp); the code is our own.
use crate::expr::Scope;
use crate::geo::*;
use glam::DVec3;
use serde_json::Value;
use std::f64::consts::{PI, TAU};
use tenon_kernel::{Curve, Frame, Xf};

type R<T> = Result<T, String>;

/// A curve in space, evaluated at a fraction of its length: 0 is its start, 1 its end.
#[derive(Clone, Debug)]
pub enum Curve3 {
    Line(DVec3, DVec3),
    /// centre, the axis it turns about (counter-clockwise), the radius vector at the start, the swept angle in radians
    Arc { c: DVec3, n: DVec3, u: DVec3, sweep: f64 },
    /// an endless straight line: a datum axis or X, Y, Z; "fractions" are distances from its origin
    Axis(DVec3, DVec3),
    /// densely sampled chain, the length from the start at each sample, the normal of its plane when known
    Poly(Vec<DVec3>, Vec<f64>, Option<DVec3>),
}

impl Curve3 {
    pub fn len(&self) -> f64 {
        match self {
            Curve3::Line(a, b) => a.distance(*b),
            Curve3::Arc { u, sweep, .. } => u.length() * sweep,
            Curve3::Axis(..) => f64::INFINITY,
            Curve3::Poly(_, acc, _) => *acc.last().unwrap_or(&0.0),
        }
    }

    /// The point and the unit tangent at fraction `t`.
    pub fn at(&self, t: f64) -> (DVec3, DVec3) {
        match self {
            Curve3::Line(a, b) => (a.lerp(*b, t), (*b - *a).normalize()),
            Curve3::Arc { c, n, u, sweep } => {
                let (s, co) = (sweep * t).sin_cos();
                let v = n.cross(*u);
                (*c + *u * co + v * s, (v * co - *u * s).normalize())
            }
            Curve3::Axis(o, d) => (*o + *d * t, *d),
            Curve3::Poly(l, acc, _) => {
                let len = *acc.last().unwrap();
                let s = (t * len).clamp(0.0, len);
                let i = acc.partition_point(|a| *a <= s).clamp(1, acc.len() - 1);
                let (a, b) = (acc[i - 1], acc[i]);
                let k = if b - a > 1e-15 { (s - a) / (b - a) } else { 0.0 };
                (l[i - 1].lerp(l[i], k), (l[i] - l[i - 1]).normalize_or_zero())
            }
        }
    }

    /// Normal of the plane the curve lies in, when it has one.
    pub fn plane_normal(&self) -> Option<DVec3> {
        match self {
            Curve3::Arc { n, .. } => Some(*n),
            Curve3::Poly(_, _, n) => *n,
            _ => None,
        }
    }

    /// The fraction of the place on the curve nearest to `p`.
    pub fn nearest(&self, p: DVec3) -> f64 {
        match self {
            Curve3::Line(a, b) => ((p - *a).dot(*b - *a) / a.distance_squared(*b)).clamp(0.0, 1.0),
            Curve3::Axis(o, d) => (p - *o).dot(*d),
            Curve3::Arc { c, n, u, sweep } => {
                let w = p - *c;
                let w = w - *n * w.dot(*n);
                let ang = w.dot(n.cross(*u)).atan2(w.dot(*u)).rem_euclid(TAU);
                if ang <= *sweep {
                    return ang / sweep;
                }
                // past the end: whichever end is nearer
                if self.at(0.0).0.distance(p) <= self.at(1.0).0.distance(p) {
                    0.0
                } else {
                    1.0
                }
            }
            Curve3::Poly(l, acc, _) => {
                let len = *acc.last().unwrap();
                let mut best = (f64::INFINITY, 0.0);
                for i in 1..l.len() {
                    let (a, b) = (l[i - 1], l[i]);
                    let k = if a.distance_squared(b) > 1e-30 { ((p - a).dot(b - a) / a.distance_squared(b)).clamp(0.0, 1.0) } else { 0.0 };
                    let d = a.lerp(b, k).distance(p);
                    if d < best.0 {
                        best = (d, (acc[i - 1] + k * (acc[i] - acc[i - 1])) / len);
                    }
                }
                best.1
            }
        }
    }

    /// Fractions where the curve crosses the plane, from its start.
    pub fn crossings(&self, pl: &Frame) -> Vec<f64> {
        let f = |t: f64| (self.at(t).0 - pl.o).dot(pl.z);
        let ts: Vec<f64> = match self {
            Curve3::Line(..) => vec![0.0, 1.0],
            Curve3::Axis(o, d) => {
                let k = d.dot(pl.z);
                return if k.abs() < 1e-12 { vec![] } else { vec![(pl.o - *o).dot(pl.z) / k] };
            }
            Curve3::Arc { sweep, .. } => {
                let n = ((sweep / 0.5f64.to_radians()).ceil() as usize).max(4);
                (0..=n).map(|i| i as f64 / n as f64).collect()
            }
            Curve3::Poly(_, acc, _) => {
                let len = *acc.last().unwrap();
                acc.iter().map(|a| a / len).collect()
            }
        };
        let mut out: Vec<f64> = vec![];
        let mut push = |t: f64| {
            if out.last().is_none_or(|l| (t - l).abs() > 1e-9) {
                out.push(t);
            }
        };
        for w in ts.windows(2) {
            let (fa, fb) = (f(w[0]), f(w[1]));
            if fa.abs() < 1e-9 {
                push(w[0]);
            } else if fa * fb < 0.0 {
                let (mut a, mut b, mut va) = (w[0], w[1], fa);
                for _ in 0..80 {
                    let m = (a + b) / 2.0;
                    let vm = f(m);
                    if vm * va <= 0.0 {
                        b = m;
                    } else {
                        (a, va) = (m, vm);
                    }
                }
                push((a + b) / 2.0);
            }
        }
        if let Some(l) = ts.last() {
            if f(*l).abs() < 1e-9 {
                push(*l);
            }
        }
        out
    }
}

/// A curve from a reference: a sketch curve `f1.e2`, a sketch with one chain of curves, sketch curves `["f1.e1","f1.e2"]`,
/// edges of a body, a datum axis or X, Y, Z. Lines and circular arcs are exact, everything else densely sampled.
pub fn curve_of(st: &State, v: &Value, what: &str) -> R<Curve3> {
    let hint = "give an edge, a sketch curve such as f1.e2, a sketch with one chain of curves, or a datum axis";
    if let Some(s) = v.as_str().or(v["ref"].as_str()) {
        if let Some(d) = named_dir(s) {
            return Ok(Curve3::Axis(DVec3::ZERO, d));
        }
        match st.datums.get(st.fid(s)) {
            Some(Datum::Axis(o, d)) => return Ok(Curve3::Axis(*o, *d)),
            Some(_) => return Err(format!("{what}: '{s}' is a datum plane or point, not a curve; {hint}")),
            None => {}
        }
        if let Some((f, e)) = s.split_once('.') {
            if let Some(k) = st.sketches.get(st.fid(f)) {
                let en = k.solved.ent(e).ok_or_else(|| format!("{what}: sketch '{f}' has no curve '{e}'"))?;
                let fr = &k.frame;
                if let [c] = en.curves.as_slice() {
                    match c {
                        Curve::Line { a, b } => return Ok(Curve3::Line(fr.at(a[0], a[1]), fr.at(b[0], b[1]))),
                        Curve::Circle { c, r } => return Ok(Curve3::Arc { c: fr.at(c[0], c[1]), n: fr.z, u: fr.x * *r, sweep: TAU }),
                        Curve::Arc { c, r, a0, a1 } => {
                            let mut sweep = (a1 - a0).rem_euclid(TAU);
                            if sweep < 1e-12 {
                                sweep = TAU;
                            }
                            return Ok(Curve3::Arc { c: fr.at(c[0], c[1]), n: fr.z, u: (fr.x * a0.cos() + fr.y * a0.sin()) * *r, sweep });
                        }
                        _ => {}
                    }
                }
                return poly(st, &Value::Array(vec![Value::String(s.into())]), what);
            }
        }
        if st.sketches.contains_key(st.fid(s)) {
            return poly(st, v, what);
        }
    }
    let sketch_list = v.as_array().is_some_and(|a| a.iter().any(|x| x.as_str().and_then(|s| s.split_once('.')).is_some_and(|(f, _)| st.sketches.contains_key(st.fid(f)))));
    if !sketch_list {
        let l = st.edges(v).map_err(|e| format!("{what}: {e}; {hint}"))?;
        if let [a] = l.as_slice() {
            let e = &st.topo(a.body).edges[a.idx];
            match (e.kind.as_str(), e.origin, e.dir, e.radius) {
                ("line", ..) => return Ok(Curve3::Line(e.start, e.end)),
                ("circle", Some(o), Some(d), Some(_)) => return Ok(Curve3::Arc { c: o, n: d, u: e.start - o, sweep: TAU }),
                ("arc", Some(o), Some(d), Some(_)) => {
                    let (u, m) = (e.start - o, e.mid - o);
                    let th = d.dot(u.cross(m)).atan2(u.dot(m)).rem_euclid(TAU);
                    let (n, sweep) = if th <= PI { (d, 2.0 * th) } else { (-d, 2.0 * (TAU - th)) };
                    return Ok(Curve3::Arc { c: o, n, u, sweep });
                }
                _ => {}
            }
        }
    }
    poly(st, v, what)
}

fn poly(st: &State, v: &Value, what: &str) -> R<Curve3> {
    let (line, normal) = crate::feature::path_polyline(st, v).map_err(|e| format!("{what}: {e}"))?;
    let mut acc = vec![0.0];
    for w in line.windows(2) {
        acc.push(acc.last().unwrap() + w[0].distance(w[1]));
    }
    if *acc.last().unwrap() < 1e-9 {
        return Err(format!("{what}: the curve has no length"));
    }
    // a plane through the chain, when it is flat and not straight
    let normal = normal.or_else(|| {
        let (a, b) = (line[0], *line.last().unwrap());
        let far = line.iter().copied().max_by(|p, q| (*p - a).cross(b - a).length().total_cmp(&(*q - a).cross(b - a).length()))?;
        let n = (far - a).cross(b - a);
        let n = if n.length() > 1e-9 { n.normalize() } else { (line[line.len() / 2] - a).cross(b - a).normalize_or_zero() };
        (n != DVec3::ZERO && line.iter().all(|p| (*p - a).dot(n).abs() < 1e-6)).then_some(n)
    });
    Ok(Curve3::Poly(line, acc, normal))
}

/// Where on a curve: a fraction of its length (0 start, 1 end, 0.5 the middle), or a point whose nearest place is taken.
pub fn curve_t(st: &State, scope: &Scope, c: &Curve3, v: &Value, what: &str) -> R<f64> {
    if v.is_null() {
        return match c {
            Curve3::Axis(..) => Ok(0.0),
            _ => Err(format!("{what} needs 'at': a fraction of the curve length from 0 (start) to 1 (end), such as 0.5 for the middle, or a point")),
        };
    }
    let frac = |x: f64| -> R<f64> {
        if let Curve3::Axis(..) = c {
            return Err(format!("'at' = {x}: an axis has no length to take a fraction of; give a point instead, such as [0,0,{x}]"));
        }
        if !(-1e-9..=1.0 + 1e-9).contains(&x) {
            let len = c.len();
            return Err(format!(
                "'at' is a fraction of the curve length from 0 (start) to 1 (end), got {x}; the curve is {} long, so {} from its start is at = {}",
                crate::feature::fmt_mm(len),
                crate::feature::fmt_mm(x.abs().min(len)),
                ((x.abs().min(len) / len) * 1e4).round() / 1e4
            ));
        }
        Ok(x.clamp(0.0, 1.0))
    };
    if let Some(x) = v.as_f64() {
        return frac(x);
    }
    match st.point(v) {
        Ok(p) => Ok(c.nearest(p)),
        Err(e) => match v.as_str().map(|_| scope.num(v)) {
            Some(Ok(x)) => frac(x),
            _ => Err(format!("'at': {e}. Give a fraction of the curve length from 0 to 1, or a point")),
        },
    }
}

/// Plane normal to a curve at fraction `t`: z along the tangent; y is the normal of the curve's own plane when it has
/// one (for a sketch curve, the sketch normal), so a profile sketched on it stands upright.
pub fn normal_plane(c: &Curve3, t: f64) -> Frame {
    let (p, tan) = c.at(t);
    match c.plane_normal().filter(|n| n.cross(tan).length() > 1e-9) {
        Some(n) => Frame::from_zx(p, tan, n.cross(tan)),
        None => Frame::from_normal(p, tan),
    }
}

/// A point on a face and the face normal there (out of the material), with the axis along which the touching line runs on
/// cylinders and cones. `near` picks the place: its nearest point on the face, or on a surface of revolution the line on
/// its side; without it, the middle of the face. `turn` (degrees) turns that place about the face's axis.
pub fn on_face(st: &State, v: &Value, near: Option<DVec3>, turn: f64, what: &str) -> R<(DVec3, DVec3, Option<DVec3>)> {
    let l = st.faces(v).map_err(|e| format!("{what}: {e}"))?;
    if l.len() != 1 {
        return Err(format!("{what}: {} faces match, give one", l.len()));
    }
    let a = l[0];
    let t = st.topo(a.body);
    let f = &t.faces[a.idx];
    let sign = if f.inner { -1.0 } else { 1.0 };
    let has_axis = matches!(f.kind.as_str(), "cylinder" | "cone" | "sphere" | "torus");
    if turn != 0.0 && !has_axis {
        return Err(format!("{what}: 'angle' turns about the axis of a round face, and face '{}' is a {}; give a point 'at' instead", f.name, f.kind));
    }
    let (ax, o) = (f.axis.unwrap_or(DVec3::Z), f.origin.unwrap_or(f.center));
    // the side of the axis the place is on, and its height along the axis
    let side = |p: Option<DVec3>| -> R<(DVec3, f64)> {
        let (w, h) = match p {
            Some(p) => {
                let w = p - o;
                (w - ax * w.dot(ax), w.dot(ax))
            }
            None => (f.normal * sign - ax * (f.normal * sign).dot(ax), (f.center - o).dot(ax)),
        };
        if w.length() < 1e-9 {
            return Err(format!("{what}: the point lies on the axis of face '{}', so it does not pick a side; give a point off the axis", f.name));
        }
        Ok((Xf::rotate(DVec3::ZERO, ax, turn).dir(w.normalize()), h))
    };
    let out = match f.kind.as_str() {
        "plane" => {
            let p = near.unwrap_or(f.center);
            (p - f.normal * (p - f.center).dot(f.normal), f.normal, None)
        }
        "cylinder" => {
            let (rad, h) = side(near)?;
            (o + ax * h + rad * f.radius.unwrap_or(0.0), rad * sign, Some(ax))
        }
        "cone" => {
            // the origin of a cone is its apex; r2 is the half angle in degrees
            let alpha = f.radius2.unwrap_or(0.0).abs().to_radians();
            let (rad, h) = side(near)?;
            if h.abs() < 1e-9 {
                return Err(format!("{what}: the point is level with the apex of cone '{}'; give a point further along the axis", f.name));
            }
            let q = o + ax * h + rad * (h.abs() * alpha.tan());
            let g = (q - o).normalize();
            (q, (rad - g * rad.dot(g)).normalize() * sign, Some(g))
        }
        "sphere" => {
            let r = f.radius.unwrap_or(0.0);
            let d = match near {
                Some(p) if p.distance(o) > 1e-9 => (p - o).normalize(),
                Some(_) => return Err(format!("{what}: the point is the centre of sphere '{}'; give a point off the centre", f.name)),
                None => f.normal * sign,
            };
            let d = Xf::rotate(DVec3::ZERO, ax, turn).dir(d);
            (o + d * r, d * sign, None)
        }
        "torus" => {
            let rad = match near {
                Some(p) => (p - o) - ax * (p - o).dot(ax),
                None => f.normal - ax * f.normal.dot(ax),
            };
            if rad.length() < 1e-9 {
                return Err(format!("{what}: the point lies on the axis of torus '{}'; give a point off the axis", f.name));
            }
            let m = o + rad.normalize() * f.radius.unwrap_or(0.0);
            let d = match near {
                Some(p) if (p - m).length() > 1e-9 => (p - m).normalize(),
                _ => f.normal,
            };
            let x = Xf::rotate(o, ax, turn);
            (x.pt(m + d * f.radius2.unwrap_or(0.0)), x.dir(d), None)
        }
        _ => {
            let Some(p) = near else { return Ok((f.center, f.normal, None)) };
            // free-form face: the nearest point of its mesh, with the normal there
            let m = st.bodies[a.body].shape.mesh(0.01, 0.05)?;
            let (i0, i1) = (m.face_start[a.idx] as usize, m.face_start[a.idx + 1] as usize);
            let v3 = |q: [f32; 3]| DVec3::new(q[0] as f64, q[1] as f64, q[2] as f64);
            let k = m.idx[i0..i1].iter().map(|i| *i as usize).min_by(|x, y| v3(m.pos[*x]).distance(p).total_cmp(&v3(m.pos[*y]).distance(p))).ok_or_else(|| format!("{what}: face '{}' has no mesh", f.name))?;
            let (q, n) = (v3(m.pos[k]), v3(m.nrm[k]).normalize_or_zero());
            (p - n * (p - q).dot(n), n, None)
        }
    };
    Ok(out)
}
