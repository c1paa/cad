//! Evaluation of single features on a model state.
use crate::doc::Feature;
use crate::expr::Scope;
use crate::geo::*;
use crate::sketch;
use crate::spec;
use glam::DVec3;
use serde_json::{json, Map, Value};
use std::collections::BTreeMap;
use std::sync::{Arc, OnceLock};
use tenon_kernel::{BoolOp, Curve, Frame, Shape, Xf};

pub struct Ctx<'a> {
    pub scope: &'a Scope,
    pub blobs: &'a BTreeMap<String, Arc<Vec<u8>>>,
    pub plugins: &'a BTreeMap<String, (String, String)>,
    /// nesting of custom features
    pub depth: usize,
}

type R<T> = Result<T, String>;

/// Parameters of a feature with defaults from the catalogue.
struct P<'a> {
    spec: &'static spec::Spec,
    p: &'a Map<String, Value>,
    cx: &'a Ctx<'a>,
}

impl P<'_> {
    fn raw(&self, k: &str) -> Value {
        if let Some(v) = self.p.get(k).filter(|v| !v.is_null()) {
            return v.clone();
        }
        let d = self.spec.params.iter().find(|q| q.name == k).map_or("", |q| q.default);
        if d.is_empty() {
            Value::Null
        } else {
            serde_json::from_str(d).unwrap_or(Value::Null)
        }
    }
    /// Set in the feature itself, not taken from the catalogue default.
    fn given(&self, k: &str) -> bool {
        self.p.get(k).is_some_and(|v| !v.is_null())
    }
    fn has(&self, k: &str) -> bool {
        !self.raw(k).is_null()
    }
    fn num(&self, k: &str) -> R<f64> {
        let v = self.raw(k);
        if v.is_null() {
            return Err(format!("'{k}' is missing"));
        }
        self.cx.scope.num(&v).map_err(|e| format!("{k}: {e}"))
    }
    fn opt(&self, k: &str) -> R<Option<f64>> {
        if self.has(k) {
            self.num(k).map(Some)
        } else {
            Ok(None)
        }
    }
    fn pos(&self, k: &str) -> R<f64> {
        let v = self.num(k)?;
        if v <= 1e-7 {
            return Err(format!("'{k}' must be greater than zero, it is {v}"));
        }
        Ok(v)
    }
    fn int(&self, k: &str) -> R<usize> {
        let v = self.num(k)?;
        if !(1.0..=2000.0).contains(&v) {
            return Err(format!("'{k}' must be from 1 to 2000, it is {v}"));
        }
        Ok(v.round() as usize)
    }
    fn flag(&self, k: &str) -> bool {
        self.raw(k).as_bool().unwrap_or(false)
    }
    fn str(&self, k: &str) -> String {
        self.raw(k).as_str().unwrap_or("").to_string()
    }
    fn vec(&self, k: &str) -> R<DVec3> {
        nums3(self.cx.scope, &self.raw(k)).map_err(|e| format!("{k}: {e}"))
    }
    fn op(&self, st: &State) -> Option<BoolOp> {
        match self.str("op").as_str() {
            "join" => Some(BoolOp::Join),
            "cut" => Some(BoolOp::Cut),
            "intersect" => Some(BoolOp::Intersect),
            "new" => None,
            _ => st.bodies.iter().any(|b| b.solid() && !b.reference).then_some(BoolOp::Join),
        }
    }
}

pub fn nums3(scope: &Scope, v: &Value) -> R<DVec3> {
    let a = v.as_array().filter(|a| a.len() == 3).ok_or("must be [x, y, z]")?;
    Ok(DVec3::new(scope.num(&a[0])?, scope.num(&a[1])?, scope.num(&a[2])?))
}

/// Points and directions inside references may be given by expressions: {"origin": [0, 0, "height"], "normal": "Z"}.
pub fn resolve(scope: &Scope, v: &Value) -> Value {
    match v {
        Value::Array(a) => {
            if (2..=3).contains(&a.len()) && a.iter().any(|x| x.is_number()) && a.iter().any(|x| x.is_string()) {
                if let Ok(n) = a.iter().map(|x| scope.num(x)).collect::<R<Vec<f64>>>() {
                    return json!(n);
                }
            }
            Value::Array(a.iter().map(|x| resolve(scope, x)).collect())
        }
        Value::Object(o) => Value::Object(o.iter().map(|(k, x)| (k.clone(), resolve(scope, x))).collect()),
        v => v.clone(),
    }
}

struct Profile {
    shape: Shape,
    normal: DVec3,
    /// points that are certainly inside, one per face
    pts: Vec<DVec3>,
}

fn inside_point(f: &Shape) -> DVec3 {
    let c = f.topo().faces.first().map_or(DVec3::ZERO, |f| f.center);
    let Ok(m) = f.mesh(0.5, 0.5) else { return c };
    let v = |i: u32| {
        let p = m.pos[i as usize];
        DVec3::new(p[0] as f64, p[1] as f64, p[2] as f64)
    };
    m.idx.chunks(3).map(|t| (v(t[0]), v(t[1]), v(t[2]))).max_by(|a, b| (a.1 - a.0).cross(a.2 - a.0).length().total_cmp(&(b.1 - b.0).cross(b.2 - b.0).length())).map_or(c, |t| (t.0 + t.1 + t.2) / 3.0)
}

fn pick_regions(name: &str, k: &SketchOut, sel: &Value, scope: &Scope) -> R<Vec<usize>> {
    let (_, regs) = k.regions()?;
    if regs.is_empty() {
        if k.solved.curves().is_empty() {
            return Err(format!("sketch {name} has no curves"));
        }
        // which ends do not meet and the call that joins them
        let a = crate::sketch_check::analyse(&k.solved, crate::sketch_check::default_tol(&k.solved));
        return Err(crate::sketch_check::no_region_message(name, &a));
    }
    let hit = |p: [f64; 2]| -> R<usize> {
        // smallest region whose outline contains the point
        let inside = |i: usize| -> bool {
            let mut odd = false;
            let names = &regs[i].loops;
            for (_, c) in k.solved.curves().iter().filter(|(n, _)| names.iter().any(|l| l.contains(n))) {
                for w in c.sample().windows(2) {
                    let (a, b) = (w[0], w[1]);
                    if (a[1] > p[1]) != (b[1] > p[1]) && p[0] < (b[0] - a[0]) * (p[1] - a[1]) / (b[1] - a[1]) + a[0] {
                        odd = !odd;
                    }
                }
            }
            odd
        };
        let (shape, _) = k.regions()?;
        // exact test: distance from the point to the region face is zero
        let w = k.frame.at(p[0], p[1]);
        let probe = Shape::plane_face(&Frame { o: w, ..k.frame }, 1e-5)?;
        for i in 0..regs.len() {
            if Shape::distance(&shape.face(i)?, tenon_kernel::Kind::Body, 0, &probe, tenon_kernel::Kind::Body, 0).is_ok_and(|d| d.0 < 1e-6) {
                return Ok(i);
            }
        }
        (0..regs.len()).filter(|i| inside(*i)).min_by(|a, b| regs[*a].area.total_cmp(&regs[*b].area)).ok_or_else(|| format!("no closed region contains the point [{}, {}]", p[0], p[1]))
    };
    let xy = |v: &Value| -> R<[f64; 2]> {
        let a = v.as_array().filter(|a| a.len() == 2).ok_or("a region point must be [x, y]")?;
        Ok([scope.num(&a[0])?, scope.num(&a[1])?])
    };
    let one = |v: &Value| -> R<Vec<usize>> {
        if let Some(i) = v.as_u64() {
            return if (i as usize) < regs.len() { Ok(vec![i as usize]) } else { Err(format!("the sketch has {} region(s), there is no number {i}", regs.len())) };
        }
        if let Some(b) = v["bounded_by"].as_array() {
            let mut want: Vec<&str> = b.iter().filter_map(|x| x.as_str()).collect();
            want.sort();
            let m: Vec<usize> = (0..regs.len()).filter(|i| regs[*i].loops.first().is_some_and(|l| l.iter().map(|s| s.as_str()).eq(want.iter().copied()))).collect();
            return match (m.len(), v["at"].is_array()) {
                (1, _) => Ok(m),
                (n, true) => {
                    let p = xy(&v["at"])?;
                    if n == 0 {
                        return hit(p).map(|i| vec![i]);
                    }
                    let d = |i: &usize| (regs[*i].point[0] - p[0]).hypot(regs[*i].point[1] - p[1]);
                    Ok(m.into_iter().min_by(|a, b| d(a).total_cmp(&d(b))).into_iter().collect())
                }
                (0, _) => Err(format!("no region is bounded by {}", want.join(", "))),
                _ => Ok(m),
            };
        }
        if v["at"].is_array() {
            return hit(xy(&v["at"])?).map(|i| vec![i]);
        }
        hit(xy(v)?).map(|i| vec![i])
    };
    let mut r = match sel {
        Value::Null => (0..regs.len()).filter(|i| regs[*i].depth % 2 == 0).collect(),
        Value::String(s) if s == "outer" => (0..regs.len()).filter(|i| regs[*i].depth % 2 == 0).collect::<Vec<_>>(),
        Value::String(s) if s == "all" => (0..regs.len()).collect(),
        Value::Array(a) if a.len() == 2 && a.iter().all(|x| x.is_number() || x.is_string()) && !a.iter().all(|x| x.as_u64().is_some_and(|i| (i as usize) < regs.len()) && false) => one(sel)?,
        Value::Array(a) => {
            let mut r = vec![];
            for v in a {
                r.extend(one(v)?);
            }
            r
        }
        v => one(v)?,
    };
    r.sort();
    r.dedup();
    if r.is_empty() {
        return Err("no region is selected".into());
    }
    Ok(r)
}

fn profile(st: &State, v: &Value, regions: &Value, scope: &Scope, prefix: &str) -> R<Profile> {
    // a sketch
    let name = v.as_str().or(v["sketch"].as_str());
    if let Some(s) = name {
        if st.sketches.contains_key(st.fid(s)) || v["sketch"].is_string() || (!s.contains('.') && !s.contains('(')) {
            let k = st.sketch(s)?;
            let sel = if v["regions"].is_null() { regions } else { &v["regions"] };
            let idx = pick_regions(st.names.get(st.fid(s)).map_or(s, |n| n.as_str()), k, sel, scope)?;
            let (shape, regs) = k.regions()?;
            let faces = idx.iter().map(|i| shape.face(*i)).collect::<R<Vec<_>>>()?;
            let pts = idx.iter().map(|i| k.frame.at(regs[*i].point[0], regs[*i].point[1])).collect();
            return Ok(Profile { shape: Shape::compound(&faces)?.merge_faces()?, normal: k.frame.z, pts });
        }
    }
    let l = st.faces(v)?;
    let mut parts = vec![];
    let mut pts = vec![];
    let mut normal = None;
    for a in &l {
        let t = st.topo(a.body);
        let f = &t.faces[a.idx];
        if f.kind != "plane" {
            return Err(format!("face '{}' is not flat", f.name));
        }
        if normal.is_some_and(|n: DVec3| n.dot(f.normal) < 0.9999) {
            return Err("the faces point in different directions".into());
        }
        normal = Some(f.normal);
        parts.push(st.bodies[a.body].shape.face_profile(a.idx, prefix)?);
        pts.push(inside_point(&st.bodies[a.body].shape.face(a.idx)?));
    }
    Ok(Profile { shape: if parts.len() == 1 { parts.pop().unwrap() } else { Shape::compound(&parts)? }, normal: normal.unwrap(), pts })
}

fn overlap(a: &Shape, b: &Shape, gap: f64) -> bool {
    let (p, q) = (a.props(), b.props());
    p.min.cmple(q.max + gap).all() && q.min.cmple(p.max + gap).all()
}

fn face_names(s: &Shape) -> std::collections::HashSet<String> {
    s.topo().faces.iter().map(|f| f.name.split('#').next().unwrap_or("").to_string()).collect()
}

fn add_bodies(st: &mut State, id: &str, shape: &Shape, name: Option<&str>) -> R<usize> {
    let solids = shape.solids()?;
    let n = solids.len();
    for (i, s) in solids.into_iter().enumerate() {
        st.made += 1;
        let k = st.bodies.iter().filter(|b| b.by == id).count() + 1;
        st.bodies.push(Body {
            id: format!("{id}/{k}"),
            name: match name {
                Some(x) if n == 1 => x.to_string(),
                Some(x) => format!("{x} {}", i + 1),
                None => format!("Body{}", st.made),
            },
            shape: s,
            by: id.into(),
            mesh: false,
            reference: false,
            surface: false,
        });
    }
    Ok(n)
}

/// Puts pieces of a changed body back: the piece that shares most faces keeps the identity.
fn replace_body(st: &mut State, i: usize, shape: &Shape, id: &str) -> R<()> {
    let solids = shape.solids()?;
    match solids.len() {
        0 => {
            st.bodies.remove(i);
        }
        1 => st.bodies[i].shape = solids.into_iter().next().unwrap(),
        _ => {
            let mut v = solids;
            v.sort_by(|a, b| b.props().volume.total_cmp(&a.props().volume));
            let mut it = v.into_iter();
            st.bodies[i].shape = it.next().unwrap();
            let name = st.bodies[i].name.clone();
            for (k, s) in it.enumerate() {
                st.made += 1;
                let n = st.bodies.iter().filter(|b| b.by == id).count() + 1;
                st.bodies.push(Body { id: format!("{id}/{n}"), name: format!("{name}.{}", k + 2), shape: s, by: id.into(), mesh: false, reference: false, surface: false });
            }
        }
    }
    Ok(())
}

pub(crate) const NO_INTERSECTION_SOLID: &str = "the extrusion does not overlap a target solid. Change the direction, distance, start or target bodies";

/// Adds tool shapes to the model: as new bodies, or joined with, cut from, intersected with existing ones.
fn apply(st: &mut State, id: &str, tools: Vec<Shape>, op: Option<BoolOp>, targets: &Value, warn: &mut Vec<String>) -> R<()> {
    apply_solid(st, id, tools, op, targets, warn, false)
}

fn apply_solid(st: &mut State, id: &str, tools: Vec<Shape>, op: Option<BoolOp>, targets: &Value, warn: &mut Vec<String>, require_overlap: bool) -> R<()> {
    if tools.is_empty() {
        return Err("the feature makes no solid".into());
    }
    let Some(op) = op else {
        let one = if tools.len() == 1 { tools[0].clone() } else { Shape::boolean(BoolOp::Join, &tools[..1], &tools[1..], true)? };
        st.tools.insert(id.into(), Tool { shapes: tools, op: None });
        if add_bodies(st, id, &one, None)? == 0 {
            return Err("the feature makes no solid".into());
        }
        return Ok(());
    };
    let explicit = !targets.is_null() && targets.as_str() != Some("all");
    let mut cand: Vec<usize> = st.bodies_of(targets)?;
    if let Some(m) = cand.iter().find(|i| st.bodies[**i].mesh).filter(|_| explicit) {
        return Err(format!("'{}' is a mesh body and cannot be modelled", st.bodies[*m].name));
    }
    if let Some(m) = cand.iter().find(|i| st.bodies[**i].surface).filter(|_| explicit) {
        return Err(format!("'{}' is a surface: thicken it or stitch it into a solid first", st.bodies[*m].name));
    }
    if let Some(m) = cand.iter().find(|i| st.bodies[**i].reference).filter(|_| explicit) {
        return Err(format!("'{}' is a reference copied from the assembly: change the part it comes from, or make a body of your own", st.bodies[*m].name));
    }
    cand.retain(|i| st.bodies[*i].solid() && !st.bodies[*i].reference);
    if cand.is_empty() {
        return Err(match op {
            BoolOp::Join => "there is no body to join: use op \"new\"".into(),
            _ => "there is no body to change".into(),
        });
    }
    let touching: Vec<usize> = cand.iter().copied().filter(|i| tools.iter().any(|t| overlap(&st.bodies[*i].shape, t, 1e-4))).collect();
    match op {
        BoolOp::Join => {
            let tg = if explicit { cand } else { touching };
            if tg.is_empty() {
                warn.push("it touches no body, so it became a separate body".into());
                return apply(st, id, tools, None, &Value::Null, warn);
            }
            let args: Vec<Shape> = tg.iter().map(|i| st.bodies[*i].shape.clone()).collect();
            let res = Shape::boolean(BoolOp::Join, &args, &tools, true)?.with_names(id);
            let mut solids: Vec<Option<Shape>> = res.solids()?.into_iter().map(Some).collect();
            // hand the pieces back to the bodies they came from
            let mut gone = vec![];
            for i in &tg {
                let mine = face_names(&st.bodies[*i].shape);
                let best = (0..solids.len())
                    .filter_map(|k| solids[k].as_ref().map(|s| (k, face_names(s).intersection(&mine).count())))
                    .filter(|x| x.1 > 0)
                    .max_by_key(|x| x.1);
                match best {
                    Some((k, _)) => st.bodies[*i].shape = solids[k].take().unwrap(),
                    None => gone.push(*i),
                }
            }
            let merged = gone.len();
            gone.sort();
            for i in gone.into_iter().rev() {
                st.bodies.remove(i);
            }
            let left: Vec<Shape> = solids.into_iter().flatten().collect();
            let before = st.bodies.len();
            for s in &left {
                add_bodies(st, id, s, None)?;
            }
            if st.bodies.len() > before {
                warn.push("part of it touches no body, so it became a separate body".into());
            } else if merged > 0 {
                warn.push(format!("it joined {} bodies into one", merged + 1));
            }
        }
        BoolOp::Cut | BoolOp::Intersect => {
            let tg = if op == BoolOp::Intersect || explicit { cand } else { touching };
            let mut changed = false;
            let mut work: Vec<(usize, Shape)> = vec![];
            let mut common_solid = false;
            for i in tg {
                let s = &st.bodies[i].shape;
                let v0 = s.props().volume;
                let r = if op == BoolOp::Cut {
                    Shape::boolean(op, &[s.clone()], &tools, false)?
                } else {
                    let t = if tools.len() == 1 { tools[0].clone() } else { Shape::boolean(BoolOp::Join, &tools[..1], &tools[1..], true)? };
                    Shape::boolean(op, &[s.clone()], &[t], false)?
                }
                .with_names(id);
                let v1 = r.props().volume;
                if require_overlap && op == BoolOp::Intersect && v1 > 0.0 && r.solid_count() > 0 {
                    common_solid = true;
                }
                if (v1 - v0).abs() > v0.abs() * 1e-9 + 1e-9 {
                    changed = true;
                    work.push((i, r));
                }
            }
            if require_overlap && op == BoolOp::Intersect && !common_solid {
                return Err(NO_INTERSECTION_SOLID.into());
            }
            if !changed {
                return Err(if op == BoolOp::Cut { "the cut removes nothing: the tool does not reach any body. Check the direction ('reverse') and the plane, and whether the same cut was already made".into() } else { "the intersection changes nothing".into() });
            }
            work.sort_by_key(|x| std::cmp::Reverse(x.0));
            for (i, r) in work {
                if r.solid_count() == 0 {
                    warn.push(format!("body '{}' was removed completely", st.bodies[i].name));
                }
                replace_body(st, i, &r, id)?;
            }
        }
    }
    st.tools.insert(id.into(), Tool { shapes: tools, op: Some(op) });
    Ok(())
}

/// The thread that a ring between these two diameters belongs to (a screw in a hole drilled for tapping).
pub fn thread_between(inner: f64, outer: f64) -> Option<&'static str> {
    crate::threads::between(inner, outer).map(|t| t.name)
}

/// The thread a hole takes its sizes from, and whether it is drilled for tapping by default: `screw` (any designation,
/// with `series` for a bare size), else `thread` when no diameter is given.
pub fn hole_thread(screw: &str, thread: &str, series: &str, has_d: bool) -> Result<Option<(&'static crate::threads::Thread, bool)>, String> {
    let se = if series.is_empty() {
        None
    } else {
        Some(crate::threads::Series::from_id(series).ok_or_else(|| format!("unknown thread series '{series}'. Series: {}", crate::threads::Series::ids()))?)
    };
    if !screw.trim().is_empty() {
        // a hole for an R taper pipe thread is cut Rc
        let t = crate::threads::lookup(screw, se)?.side(true)?;
        return Ok(Some((t, t.clearance.is_none())));
    }
    if !thread.trim().is_empty() && !has_d {
        return Ok(Some((crate::threads::lookup(thread, se)?.side(true)?, true)));
    }
    Ok(None)
}

/// Diameter where a hole drilled for tapping opens: the drill, or for a taper thread the wide end of the cone drilled
/// 1:16 from `cone_drill` at the depth of the thread length (`depth` caps it no further: the cone keeps its mouth).
pub fn hole_mouth(t: &crate::threads::Thread, drill: f64) -> f64 {
    match t.length() {
        Some(l) if t.taper > 0.0 => t.cone_drill() + l * t.taper,
        _ => drill,
    }
}

/// The cutter of a modelled thread (decisions/0038). `fr`: origin on the axis where the thread starts, z along the thread
/// (into the material), x across. The groove of `Thread::groove` is swept along one helix on the pitch cone from one
/// pitch before the start to `len`; unless the thread runs out of the material (`exits`), it fades out over the last
/// two turns, so that no sharp step is left in the material. Faces are named `prefix.thread` and `prefix.runout`.
pub fn thread_cutter(t: &crate::threads::Thread, internal: bool, fr: &Frame, len: f64, exits: bool, left: bool, prefix: &str) -> R<Shape> {
    let p = t.pitch;
    // pitch radius at z
    let rp = |z: f64| if internal { t.pitch_d_in(z) / 2.0 } else { t.pitch_d_out(z) / 2.0 };
    let g = t.groove(internal);
    let (lo, hi) = (g[0][0], g[1][0]);
    let z0 = -p;
    let z1 = len + p;
    let slope = (rp(1.0) - rp(0.0)).atan().to_degrees();
    let hf = Frame::from_zx(fr.o + fr.z * z0, fr.z, fr.x);
    let spine = Shape::helix(&hf, rp(z0), p, (z1 - z0) / p, slope, left)?;
    let sf = Frame { o: hf.o + hf.x * rp(z0), x: hf.x, y: hf.z, z: hf.x.cross(hf.z) };
    let cs: Vec<(String, Curve)> = (0..g.len()).map(|i| ("thread".to_string(), Curve::Line { a: g[i], b: g[(i + 1) % g.len()] })).collect();
    let groove = Shape::regions(&sf, &cs)?.0.sweep(&spine, 1, prefix).map_err(|e| format!("the thread could not be swept along its helix ({e}); try a shorter length"))?;
    if exits {
        return Ok(groove);
    }
    // what stays uncut: outside a cone that closes in on the groove over the last turns (internal), or inside one
    // that grows through it (external)
    let lr = (2.0 * p).min(len / 2.0);
    let (a, b) = (-3.0 * p, len + 3.0 * p);
    let e = 0.05 * p;
    let poly: Vec<[f64; 2]> = if internal {
        let big = rp(a).max(rp(b)) + hi + 2.0 * p;
        vec![[big, a], [rp(a) + hi + e, a], [rp(len - lr) + hi + e, len - lr], [rp(len) + lo - e, len], [rp(len) + lo - e, b], [big, b]]
    } else {
        vec![[0.0, a], [rp(a) + lo - e, a], [rp(len - lr) + lo - e, len - lr], [rp(len) + hi + e, len], [rp(len) + hi + e, b], [0.0, b]]
    };
    let af = Frame { o: fr.o, x: fr.x, y: fr.z, z: fr.x.cross(fr.z) };
    let cs: Vec<(String, Curve)> = (0..poly.len()).map(|i| ("runout".to_string(), Curve::Line { a: poly[i], b: poly[(i + 1) % poly.len()] })).collect();
    let keep = Shape::regions(&af, &cs)?.0.revolve(fr.o, fr.z, 360.0, prefix)?;
    Shape::boolean(BoolOp::Cut, &[groove], &[keep], false).map_err(|e| format!("the end of the thread could not be faded out ({e}); try a longer length"))
}

/// For an external thread on a shaft wider than the thread's crest (a taper thread on a parallel pipe): the ring
/// outside the crest cone up to `len`, to be cut with the groove. None when the shaft is not wider.
pub fn thread_crest(t: &crate::threads::Thread, fr: &Frame, len: f64, shaft_r: f64, prefix: &str) -> R<Option<Shape>> {
    let f = t.form();
    let major = |z: f64| t.pitch_d_out(z) / 2.0 + f.h_v / 2.0 - f.t_major;
    if shaft_r <= major(0.0).min(major(len)) + 0.01 * t.pitch {
        return Ok(None);
    }
    let a = -3.0 * t.pitch;
    let big = shaft_r + 2.0 * t.pitch;
    let poly = [[major(a), a], [big, a], [big, len], [major(len), len]];
    let af = Frame { o: fr.o, x: fr.x, y: fr.z, z: fr.x.cross(fr.z) };
    let cs: Vec<(String, Curve)> = (0..4).map(|i| ("crest".to_string(), Curve::Line { a: poly[i], b: poly[(i + 1) % 4] })).collect();
    Ok(Some(Shape::regions(&af, &cs)?.0.revolve(fr.o, fr.z, 360.0, prefix)?))
}

/// The standard thread for a shaft of diameter `d` (its major diameter), or for a hole drilled `d` for tapping; metric
/// coarse first.
pub fn thread_for(d: f64, internal: bool) -> Option<&'static crate::threads::Thread> {
    use crate::threads::Series;
    crate::threads::all()
        .iter()
        .filter(|t| if internal { t.series != Series::R && (t.tap_drill - d).abs() <= 0.02 * d } else { !matches!(t.series, Series::Rc | Series::Rp) && (t.d - d).abs() <= 0.01 * d })
        .min_by(|a, b| (a.series != Series::IsoCoarse).cmp(&(b.series != Series::IsoCoarse)).then(if internal { (a.tap_drill - d).abs().total_cmp(&(b.tap_drill - d).abs()) } else { (a.d - d).abs().total_cmp(&(b.d - d).abs()) }))
}

/// How far a ray along `dir` from `q` stays in solid bodies before it leaves them for good.
fn through_len(st: &State, q: DVec3, dir: DVec3, far: f64) -> f64 {
    st.bodies.iter().filter(|b| b.solid() && !b.reference).filter_map(|b| b.shape.ray(q + dir * far, -dir).map(|h| far - h.0)).fold(0.0, f64::max)
}

fn far(st: &State, o: DVec3) -> f64 {
    let (lo, hi) = st.bounds();
    ((hi - lo).length() + (o - (lo + hi) / 2.0).length()) * 1.5 + 10.0
}

/// What a sketch `ref` entity brings in, given the whole entity (decisions/0050): the projection of an edge, a vertex
/// or a curve of another sketch (`mode: "projection"`, the default), or every curve where the sketch plane cuts a body
/// or a face (`mode: "intersection"`).
pub fn sketch_ext(st: &State, fr: &Frame, e: &Value) -> R<Vec<Curve>> {
    let r = e.get("ref").unwrap_or(&Value::Null);
    match e.get("mode").and_then(|m| m.as_str()).unwrap_or("projection") {
        "projection" => Ok(vec![external(st, fr, r)?]),
        "intersection" => section(st, fr, r),
        m => Err(format!("unknown ref mode '{m}': use \"projection\" (the default) or \"intersection\"")),
    }
}

/// The curves where the sketch plane cuts a body or faces, arcs of one circle joined.
fn section(st: &State, fr: &Frame, r: &Value) -> R<Vec<Curve>> {
    let s = r.as_str().or(r["ref"].as_str()).ok_or("mode intersection needs 'ref': a body such as \"f2/1\" or a face of it")?;
    let shapes: Vec<Shape> = match st.body(s) {
        Ok(i) => vec![st.bodies[i].shape.clone()],
        Err(no_body) => match st.faces(r) {
            Ok(l) => l.iter().map(|a| st.bodies[a.body].shape.face(a.idx)).collect::<R<_>>()?,
            Err(_) => return Err(no_body),
        },
    };
    let mut out = vec![];
    for x in &shapes {
        out.extend(x.section_curves(fr)?);
    }
    if out.is_empty() {
        return Err(format!("the sketch plane does not cut {s}; move the sketch plane or take another body"));
    }
    Ok(join_arcs(out))
}

/// Arcs of one circle that follow each other become one arc, or the circle when they close it.
fn join_arcs(l: Vec<Curve>) -> Vec<Curve> {
    use std::f64::consts::TAU;
    let (mut arcs, mut out): (Vec<([f64; 2], f64, f64, f64)>, Vec<Curve>) = (vec![], vec![]);
    for c in l {
        match c {
            Curve::Arc { c, r, a0, a1 } => arcs.push((c, r, a0, a1)),
            c => out.push(c),
        }
    }
    let same = |x: &([f64; 2], f64, f64, f64), y: &([f64; 2], f64, f64, f64)| (x.0[0] - y.0[0]).hypot(x.0[1] - y.0[1]) < 1e-7 && (x.1 - y.1).abs() < 1e-7;
    let meets = |a: f64, b: f64| ((a - b).rem_euclid(TAU) < 1e-7) || ((b - a).rem_euclid(TAU) < 1e-7);
    'grow: loop {
        for i in 0..arcs.len() {
            for j in 0..arcs.len() {
                if i != j && same(&arcs[i], &arcs[j]) && meets(arcs[i].3, arcs[j].2) {
                    let b = arcs.remove(j);
                    let i = if j < i { i - 1 } else { i };
                    arcs[i].3 += (b.3 - b.2).max(0.0);
                    continue 'grow;
                }
            }
        }
        break;
    }
    for (c, r, a0, a1) in arcs {
        out.push(if a1 - a0 >= TAU - 1e-7 { Curve::Circle { c, r } } else { Curve::Arc { c, r, a0, a1 } });
    }
    out
}

/// Geometry of the model projected into a sketch plane.
pub fn external(st: &State, fr: &Frame, v: &Value) -> R<Curve> {
    if let Some(s) = v.as_str().or(v["ref"].as_str()) {
        // geometry of another sketch
        if let Some((a, e)) = s.split_once('.') {
            if let Some(k) = st.sketches.get(st.fid(a)) {
                if let Some(en) = k.solved.ent(e) {
                    if let Some(Curve::Line { a, b }) = en.curves.first() {
                        let (x, y) = (fr.to2d(k.frame.at(a[0], a[1])), fr.to2d(k.frame.at(b[0], b[1])));
                        return Ok(Curve::Line { a: [x.0, x.1], b: [y.0, y.1] });
                    }
                    if k.frame.z.dot(fr.z).abs() > 0.9999 {
                        if let Some(Curve::Circle { c, r }) = en.curves.first() {
                            let x = fr.to2d(k.frame.at(c[0], c[1]));
                            return Ok(Curve::Circle { c: [x.0, x.1], r: *r });
                        }
                    }
                }
                let q = st.point(v)?;
                let x = fr.to2d(q);
                return Ok(Curve::Line { a: [x.0, x.1], b: [x.0, x.1] });
            }
        }
        if kind_of(s) == "vertex" {
            let x = fr.to2d(st.vertex(s, v.get("at").and_then(vec3))?);
            return Ok(Curve::Line { a: [x.0, x.1], b: [x.0, x.1] });
        }
    }
    let a = st.edges(v)?[0];
    st.bodies[a.body].shape.project_edge(a.idx, fr)
}

/// Bodies that `to_body` names: solids only, since the pieces of the long prism are told apart by being inside them.
fn to_body_stops(st: &State, v: &Value) -> R<Vec<usize>> {
    if v.is_null() || v.as_array().is_some_and(|a| a.is_empty()) {
        return Err("extent to_body needs 'to_body': the body that stops the extrusion, for example \"to_body\": \"f2/1\"".into());
    }
    let l = st.bodies_of(v)?;
    if let Some(i) = l.iter().find(|i| !st.bodies[**i].solid()) {
        return Err(format!("'{}' is not a solid: stitch it into a solid first, or use extent \"to\" with one of its faces", st.bodies[*i].name));
    }
    Ok(l)
}

/// Extrusion up to the surface of bodies, for the extents `next` and `to_body` (decisions/0030). A long prism is split by the
/// bodies (moved by `offset` along the extrusion); the pieces that begin at the profile are the tool. For a cut with `next`
/// the pieces of the first layer of material behind them are added, so the cut ends where the whole profile is out of it.
struct UpTo<'a> {
    id: &'a str,
    n: DVec3,
    start: f64,
    taper: f64,
    l: f64,
    offset: f64,
    cut: bool,
    next: bool,
}

impl UpTo<'_> {
    fn run(&self, st: &State, base: &Shape, pts: &[DVec3], dir: DVec3, may_flip: bool, stops: &[usize]) -> R<Vec<Shape>> {
        if let Some(t) = self.towards(st, base, pts, dir, stops)? {
            return Ok(t);
        }
        if may_flip {
            if let Some(t) = self.towards(st, base, pts, -dir, stops)? {
                return Ok(t);
            }
        }
        Err(if self.next {
            "nothing in front of the profile; use through or a distance".into()
        } else {
            let names: Vec<&str> = stops.iter().map(|i| st.bodies[*i].name.as_str()).collect();
            format!("the extrusion does not reach body '{}' on either side of the profile; check the profile and the body, or use through or a distance", names.join("', '"))
        })
    }

    /// The tool going in `dir`, or None when no body is in the way.
    fn towards(&self, st: &State, base: &Shape, pts: &[DVec3], dir: DVec3, stops: &[usize]) -> R<Option<Vec<Shape>>> {
        use tenon_kernel::Kind;
        let long = base.prism(dir * self.l, self.taper, self.id)?;
        let common = |a: &Shape, b: &Shape| -> f64 {
            if !overlap(a, b, 1e-6) {
                return 0.0;
            }
            Shape::boolean(BoolOp::Intersect, &[a.clone()], &[b.clone()], false).map_or(0.0, |x| x.props().volume)
        };
        let mv = Xf::translate(dir * self.offset);
        let mut walls = vec![];
        for i in stops {
            let s = if self.offset != 0.0 { st.bodies[*i].shape.transform(&mv)? } else { st.bodies[*i].shape.clone() };
            if common(&long, &s) > 1e-9 {
                walls.push(s);
            }
        }
        if walls.is_empty() {
            return Ok(None);
        }
        let pieces = long.split(&walls, &format!("{}.end", self.id))?.solids()?;
        let inside: Vec<bool> = pieces
            .iter()
            .map(|q| {
                let v = q.props().volume;
                walls.iter().any(|w| common(q, w) > 0.5 * v)
            })
            .collect();
        let mut keep: Vec<usize> = (0..pieces.len()).filter(|k| pts.iter().any(|x| pieces[*k].contains(*x + self.n * self.start + dir * 1e-3))).collect();
        if keep.is_empty() {
            return Err("the extrusion could not find where the profile starts; check that the profile is a closed region".into());
        }
        let touching = |a: &Shape, b: &Shape| Shape::distance(a, Kind::Body, 0, b, Kind::Body, 0).is_ok_and(|d| d.0 < 1e-6);
        let in_material = keep.iter().any(|k| inside[*k]);
        if self.cut && self.next {
            if !in_material {
                // from empty space: through the first layer of material that the empty piece leads into
                let layer: Vec<usize> = (0..pieces.len()).filter(|k| inside[*k] && keep.iter().any(|s| touching(&pieces[*k], &pieces[*s]))).collect();
                if layer.is_empty() {
                    return Ok(None);
                }
                keep.extend(layer);
            }
        } else if in_material {
            return Err(if self.cut {
                "the profile starts inside the body that should stop the cut; move the profile out of it, or use reverse".into()
            } else {
                "the profile starts inside a body, so there is no empty space to fill up to the next one; use reverse, or a cut".into()
            });
        }
        // a part of the profile that meets nothing runs on to the end of the long prism
        let far = Shape::plane_face(&Frame::from_normal(pts[0] + self.n * self.start + dir * self.l, dir), self.l * 4.0)?;
        if keep.iter().any(|k| !inside[*k] && touching(&pieces[*k], &far)) {
            return Err(if self.next {
                "part of the profile has nothing in front of it, so the extrusion would never end; use through or a distance, or make the profile fit the body in front".into()
            } else {
                "part of the profile misses the body to_body, so the extrusion would never end there; make the profile fit the body, or use through or a distance".into()
            });
        }
        Ok(Some(keep.into_iter().map(|k| pieces[k].clone()).collect()))
    }
}

/// Plane of a sketch feature.
pub fn sketch_frame(st: &State, p: &Map<String, Value>, scope: &Scope) -> R<Frame> {
    let fr = st.plane(&resolve(scope, p.get("plane").unwrap_or(&Value::Null)))?;
    let o = p.get("offset").filter(|v| !v.is_null()).map_or(Ok(0.0), |v| scope.num(v)).map_err(|e| format!("offset: {e}"))?;
    Ok(fr.offset(o))
}

/// Runs a feature. Returns warnings. What its references found stays in `st.refs` (decisions/0019).
pub fn run(st: &mut State, f: &Feature, cx: &Ctx) -> R<Vec<String>> {
    match run_inner(st, f, cx) {
        Ok(mut w) => {
            w.extend(st.refs.take_warnings());
            Ok(w)
        }
        Err(e) if e.contains(" is lost (last at ") && !e.starts_with(&format!("{} ", f.ty)) => Err(format!("{} {}: {e}", f.ty, f.id)),
        Err(e) => Err(e),
    }
}

fn run_inner(st: &mut State, f: &Feature, cx: &Ctx) -> R<Vec<String>> {
    let spec = spec::spec(&f.ty).ok_or_else(|| format!("unknown feature type '{}'", f.ty))?;
    for q in spec.params.iter().filter(|q| q.required) {
        if f.p.get(q.name).is_none_or(|v| v.is_null()) {
            return Err(format!("'{}' is missing: {}", q.name, q.doc));
        }
    }
    let fp: Map<String, Value> = f.p.iter().map(|(k, v)| (k.clone(), if k == "args" { v.clone() } else { resolve(cx.scope, v) })).collect();
    let p = P { spec, p: &fp, cx };
    let id = f.id.as_str();
    let mut warn = vec![];
    let targets = p.raw("targets");
    match f.ty.as_str() {
        "sketch" => {
            let fr = sketch_frame(st, &fp, cx.scope)?;
            let ext = |v: &Value| sketch_ext(st, &fr, v);
            let solved = sketch::solve(&f.ents, &f.cons, cx.scope, &ext, None);
            let errs = solved.errors.clone();
            st.sketches.insert(id.into(), Arc::new(SketchOut { frame: fr, solved, regions: OnceLock::new() }));
            if !errs.is_empty() {
                // the sketch stays usable with its last good geometry, people see what is wrong
                return Ok(errs);
            }
        }
        "extrude" => {
            let pr = profile(st, &p.raw("profile"), &p.raw("regions"), cx.scope, id)?;
            let op = p.op(st);
            let n = pr.normal;
            let start = p.num("start")?;
            let taper = p.num("taper")?;
            let ext = p.str("extent");
            let shift = |s: f64| -> R<Shape> { pr.shape.transform(&Xf::translate(n * s)) };
            let (mut below, mut above) = (false, false);
            for q in &pr.pts {
                below |= st.bodies.iter().any(|b| b.shape.contains(*q + n * (start - 1e-3)));
                above |= st.bodies.iter().any(|b| b.shape.contains(*q + n * (start + 1e-3)));
            }
            let away = !below && !above && op == Some(BoolOp::Cut);
            if away {
                // the plane is away from the material: look where the bodies are
                let (lo, hi) = st.bounds();
                let c = (lo + hi) / 2.0;
                let d = (c - pr.pts[0]).dot(n);
                if d < 0.0 {
                    below = true;
                } else {
                    above = true;
                }
            }
            let rev = p.flag("reverse");
            let mut sign = if op == Some(BoolOp::Cut) && below && !above { -1.0 } else { 1.0 };
            if rev {
                sign = -sign;
            }
            let l = far(st, pr.pts[0]);
            let tools = match ext.as_str() {
                "blind" => {
                    let d = p.num("distance")?;
                    let t = shift(start)?.prism(n * d * sign, taper, id)?;
                    let hits = |t: &Shape| st.bodies.iter().any(|b| b.solid() && overlap(&b.shape, t, -1e-6) && Shape::boolean(BoolOp::Intersect, &[b.shape.clone()], &[t.clone()], false).is_ok_and(|x| x.props().volume > 1e-9));
                    // in an open space between walls the guess above may point away from the only wall within reach
                    if away && !rev && !hits(&t) {
                        let o = shift(start)?.prism(n * -d * sign, taper, id)?;
                        vec![if hits(&o) { o } else { t }]
                    } else {
                        vec![t]
                    }
                }
                "symmetric" => {
                    let d = p.num("distance")?;
                    if taper != 0.0 {
                        let a = shift(start)?.prism(n * d / 2.0, taper, &format!("{id}.a"))?;
                        let b = shift(start)?.prism(n * -d / 2.0, taper, &format!("{id}.b"))?;
                        vec![Shape::boolean(BoolOp::Join, &[a], &[b], true)?]
                    } else {
                        vec![shift(start - d / 2.0)?.prism(n * d, 0.0, id)?]
                    }
                }
                "two_sides" => {
                    let (a, b) = (p.num("distance")?, p.num("distance2")?);
                    if taper != 0.0 {
                        let x = shift(start)?.prism(n * a * sign, taper, &format!("{id}.a"))?;
                        let y = shift(start)?.prism(n * -b * sign, taper, &format!("{id}.b"))?;
                        vec![Shape::boolean(BoolOp::Join, &[x], &[y], true)?]
                    } else {
                        vec![shift(start - b * sign)?.prism(n * (a + b) * sign, 0.0, id)?]
                    }
                }
                "through" => {
                    if st.bodies.is_empty() {
                        return Err("'through' needs an existing body".into());
                    }
                    if below && above && !rev {
                        vec![shift(start - l)?.prism(n * 2.0 * l, 0.0, id)?]
                    } else {
                        vec![shift(start)?.prism(n * l * sign, taper, id)?]
                    }
                }
                "next" | "to_body" => {
                    let off = p.num("offset")?;
                    let stops: Vec<usize> = if ext == "next" { (0..st.bodies.len()).filter(|i| st.bodies[*i].solid()).collect() } else { to_body_stops(st, &p.raw("to_body"))? };
                    let base = shift(start)?;
                    let up = UpTo { id, n, start, taper, l, offset: off, cut: op == Some(BoolOp::Cut), next: ext == "next" };
                    up.run(st, &base, &pr.pts, n * sign, !rev, &stops)?
                }
                _ => {
                    let a = st.faces(&p.raw("to"))?[0];
                    let t = st.topo(a.body);
                    let dir = if (t.faces[a.idx].center - pr.pts[0]).dot(n) >= 0.0 { n } else { -n };
                    let long = shift(start)?.prism(dir * l, taper, id)?;
                    let mut cutter = st.bodies[a.body].shape.surface_of(a.idx, l * 4.0)?;
                    let off = p.num("offset")?;
                    if off != 0.0 {
                        cutter = cutter.transform(&Xf::translate(dir * off))?;
                    }
                    let pieces = long.split(&[cutter], &format!("{id}.end"))?.solids()?;
                    if pieces.len() < 2 {
                        return Err(format!("the extrusion does not reach face '{}'", t.faces[a.idx].name));
                    }
                    let keep: Vec<Shape> = pieces.into_iter().filter(|s| pr.pts.iter().any(|q| s.contains(*q + n * start + dir * 1e-3))).collect();
                    if keep.is_empty() {
                        return Err("the target face is at the start of the extrusion".into());
                    }
                    keep
                }
            };
            apply_solid(st, id, tools, op, &targets, &mut warn, p.flag("require_overlap"))?;
        }
        "revolve" => {
            let pr = profile(st, &p.raw("profile"), &p.raw("regions"), cx.scope, id)?;
            let (o, d) = st.axis(&p.raw("axis"))?;
            let mut ang = p.num("angle")?;
            if ang.abs() < 1e-6 || ang.abs() > 360.0 + 1e-9 {
                return Err("the angle must be between 0 and 360".into());
            }
            if p.flag("reverse") {
                ang = -ang;
            }
            let mut sh = pr.shape;
            if p.flag("symmetric") && ang.abs() < 360.0 {
                sh = sh.transform(&Xf::rotate(o, d, -ang / 2.0))?;
            }
            let tool = sh.revolve(o, d, ang, id)?;
            apply(st, id, vec![tool], p.op(st), &targets, &mut warn)?;
        }
        "sweep" => {
            let pr = profile(st, &p.raw("profile"), &p.raw("regions"), cx.scope, id)?;
            let path = path_of(st, &p.raw("path"))?;
            let mode = match p.str("twist").as_str() {
                "frenet" => 1,
                "discrete" => 2,
                _ => 0,
            };
            let tool = pr.shape.sweep(&path, mode, id)?;
            apply(st, id, vec![tool], p.op(st), &targets, &mut warn)?;
        }
        "loft" => {
            let l = p.raw("sections");
            let l = l.as_array().filter(|a| a.len() >= 2).ok_or("'sections' needs at least two profiles")?;
            let sec = l.iter().map(|v| profile(st, v, &Value::Null, cx.scope, id).map(|p| p.shape)).collect::<R<Vec<_>>>()?;
            let tool = Shape::loft(&sec, p.flag("ruled"), p.flag("closed"), id)?;
            apply(st, id, vec![tool], p.op(st), &targets, &mut warn)?;
        }
        "pipe" => {
            let pts = p.raw("points");
            let pts = pts.as_array().ok_or("'points' must be a list of [x, y, z]")?.iter().enumerate().map(|(i, v)| nums3(cx.scope, v).map_err(|e| format!("point {}: {e}", i + 1))).collect::<R<Vec<_>>>()?;
            let d = p.pos("d")?;
            let wall = p.num("wall")?;
            if wall < 0.0 || wall >= d / 2.0 {
                return Err(format!("the wall must be from 0 to less than half the diameter ({}), it is {}", fmt_mm(d / 2.0), fmt_mm(wall)));
            }
            let r = match p.num("r")? {
                x if x <= 1e-7 => 1.5 * d,
                x => x,
            };
            if r < d / 2.0 {
                return Err(format!("the bend radius {} is smaller than the pipe's radius {}: the inside of the bend would fold; try r = {}", fmt_mm(r), fmt_mm(d / 2.0), fmt_mm(d)));
            }
            let path = pipe_path(&pts, r)?;
            let u0 = (pts[1] - pts[0]).normalize();
            let fr = Frame::from_normal(pts[0], u0);
            let mut curves = vec![("outer".to_string(), Curve::Circle { c: [0., 0.], r: d / 2.0 })];
            if wall > 0.0 {
                curves.push(("inner".to_string(), Curve::Circle { c: [0., 0.], r: d / 2.0 - wall }));
            }
            let (sh, regs) = Shape::regions(&fr, &curves)?;
            let i = regs.iter().position(|g| g.depth == 0).ok_or("the section of the pipe could not be made")?;
            let tool = sh.face(i)?.sweep(&path, 0, id)?;
            apply(st, id, vec![tool], p.op(st), &targets, &mut warn)?;
        }
        "coil" => {
            let (o, d) = st.axis(&p.raw("axis"))?;
            let at = p.vec("at")?;
            let fr = Frame::from_normal(o + d * (at - o).dot(d) + (at - o - d * (at - o).dot(d)), d);
            let (r, pitch, turns, s) = (p.pos("diameter")? / 2.0, p.pos("pitch")?, p.pos("turns")?, p.pos("size")?);
            if turns > 200.0 {
                return Err("at most 200 turns".into());
            }
            let taper = p.num("taper")?;
            let spine = Shape::helix(&fr, r, pitch, turns, taper, p.flag("left"))?;
            let sf = Frame { o: fr.o + fr.x * r, x: fr.x, y: fr.z, z: fr.x.cross(fr.z) };
            let poly = |v: &[[f64; 2]]| -> Vec<(String, Curve)> { (0..v.len()).map(|i| (format!("s{}", i + 1), Curve::Line { a: v[i], b: v[(i + 1) % v.len()] })).collect() };
            let h = s / 2.0;
            let t = s * 0.75f64.sqrt();
            let curves = match p.str("section").as_str() {
                "square" => poly(&[[-h, -h], [h, -h], [h, h], [-h, h]]),
                "triangle_out" => poly(&[[0., -h], [t, 0.], [0., h]]),
                "triangle_in" => poly(&[[0., -h], [0., h], [-t, 0.]]),
                _ => vec![("wire".to_string(), Curve::Circle { c: [0., 0.], r: h })],
            };
            let tool = Shape::regions(&sf, &curves)?.0.sweep(&spine, 1, id)?;
            apply(st, id, vec![tool], p.op(st), &targets, &mut warn)?;
        }
        "box" | "cylinder" | "torus" => {
            let fr = st.plane(&p.raw("plane"))?;
            let at = p.vec("at")?;
            let mut f2 = Frame { o: fr.at3(at), ..fr };
            let tool = match f.ty.as_str() {
                "box" => {
                    let s = p.vec("size")?;
                    if s.min_element() <= 1e-7 {
                        return Err("every side of the box must be positive".into());
                    }
                    if p.flag("centered") {
                        f2.o -= fr.x * s.x / 2.0 + fr.y * s.y / 2.0;
                    }
                    Shape::cuboid(&f2, s, id)?
                }
                "cylinder" => {
                    let r = p.pos("d")? / 2.0;
                    let r2 = p.opt("d2")?.map_or(r, |d| d / 2.0);
                    Shape::cylinder(&f2, r, r2.max(0.0), p.pos("h")?, id)?
                }
                _ => {
                    let (a, b) = (p.pos("d")? / 2.0, p.pos("d2")? / 2.0);
                    if b >= a {
                        return Err("the tube must be thinner than the ring".into());
                    }
                    Shape::torus(&f2, a, b, id)?
                }
            };
            apply(st, id, vec![tool], p.op(st), &targets, &mut warn)?;
        }
        "sphere" => {
            let fr = Frame { o: p.vec("at")?, ..Frame::XY };
            let tool = Shape::sphere(&fr, p.pos("d")? / 2.0, id)?;
            apply(st, id, vec![tool], p.op(st), &targets, &mut warn)?;
        }
        "hole" => {
            let fr = st.plane(&p.raw("on"))?;
            let at = p.raw("at");
            let mut pts: Vec<DVec3> = vec![];
            if let Some(s) = at.as_str() {
                let k = st.sketch(s)?;
                for e in &k.solved.ents {
                    let q = match e.ty.as_str() {
                        "point" => e.points["p"],
                        "circle" => e.points["c"],
                        _ => continue,
                    };
                    if q == [0.0, 0.0] && e.ty == "point" && e.external {
                        continue;
                    }
                    pts.push(k.frame.at(q[0], q[1]));
                }
                if pts.is_empty() {
                    return Err("the sketch has no points or circles to mark holes".into());
                }
            } else {
                let a = at.as_array().ok_or("'at' must be a list of [x, y] or a sketch")?;
                let list: Vec<Value> = if a.len() == 2 && !a[0].is_array() { vec![at.clone()] } else { a.clone() };
                for q in &list {
                    if q.as_array().is_some_and(|a| a.len() == 2) {
                        pts.push(fr.at(cx.scope.num(&q[0])?, cx.scope.num(&q[1])?));
                    } else {
                        pts.push(st.point(q)?);
                    }
                }
            }
            let given_d = p.opt("d")?;
            let th = hole_thread(&p.str("screw"), &p.str("thread"), &p.str("series"), given_d.is_some())?;
            let tb = th.map(|x| x.0);
            // the size, and the thread when the hole is drilled for tapping it
            let (d, tapped) = match (given_d, th) {
                (Some(d), _) => (d, None),
                (None, Some((t, tap))) => {
                    let fit = p.str("fit");
                    let fit = if !p.given("fit") && tap { "tap" } else { fit.as_str() };
                    match (fit, t.clearance) {
                        // a taper thread is drilled as a cone, from the reamer drill at its small end
                        ("tap", _) if t.taper > 0.0 => (t.cone_drill(), Some(t)),
                        ("tap", _) => (t.tap_drill, Some(t)),
                        (f, Some(c)) => (c[match f { "close" => 0, "loose" => 2, _ => 1 }], None),
                        (f, None) => return Err(format!("{} is a pipe thread with no screw clearance, so fit '{f}' has no size. Use fit \"tap\" or give 'd'", t.name)),
                    }
                }
                _ => return Err("the hole needs 'd', 'screw' or 'thread' (for example \"screw\": \"M5\")".into()),
            };
            // the thread to model: the `thread` note, else the thread the hole is drilled for
            let modeled = if p.flag("modeled") {
                let note = p.str("thread");
                let se = crate::threads::Series::from_id(&p.str("series"));
                let t = if note.trim().is_empty() { tapped } else { Some(crate::threads::lookup(&note, se)?.side(true)?) };
                let t = t.ok_or("a modelled thread needs a hole drilled for tapping: give 'thread' (for example \"thread\": \"M8\") or fit \"tap\" with 'screw'")?;
                let major = t.pitch_d_in(0.0) + 2.0 * (t.form().h_v / 2.0 - t.form().t_major);
                if d >= major - 1e-6 {
                    return Err(format!("the hole is {} mm wide, as wide as the thread {} (major {} mm): nothing is left to cut. Drill it for tapping: leave out 'd', or try d = {}", fmt_mm(d), t.name, fmt_mm(major), fmt_mm(t.tap_drill)));
                }
                if d < t.pitch_d_in(0.0) - t.form().depth() * 1.5 {
                    return Err(format!("the hole is {} mm wide, too narrow for {}: the thread would not reach it. Try d = {}", fmt_mm(d), t.name, fmt_mm(t.tap_drill)));
                }
                Some(t)
            } else {
                None
            };
            let r = d / 2.0;
            if r <= 1e-6 {
                return Err("the hole diameter must be positive".into());
            }
            let l = pts.iter().map(|q| far(st, *q)).fold(0.0, f64::max);
            let depth = p.opt("depth")?;
            let dep = depth.unwrap_or(l);
            let mut v: Vec<[f64; 2]> = vec![[0., 0.]]; // x: radius, y: depth
            let mut names = vec!["open"];
            match p.str("kind").as_str() {
                "counterbore" => {
                    let cb = tb.and_then(|t| t.cbore);
                    let miss = |w: &str| match tb {
                        Some(t) => format!("{} has no socket head counterbore in the tables; give '{w}'", t.name),
                        None => format!("a counterbore needs '{w}'"),
                    };
                    let hd = p.opt("head_d")?.or(cb.map(|c| c.0)).ok_or_else(|| miss("head_d"))? / 2.0;
                    let hh = p.opt("head_depth")?.or(cb.map(|c| c.1)).ok_or_else(|| miss("head_depth"))?;
                    if hd <= r || hh <= 0.0 || hh >= dep {
                        return Err("the head must be wider than the hole and shallower than it is deep".into());
                    }
                    v.extend([[hd, 0.], [hd, hh], [r, hh]]);
                    names.extend(["head", "seat", "wall"]);
                }
                "countersink" => {
                    let hd = p.opt("head_d")?.or(tb.and_then(|t| t.csink)).ok_or_else(|| match tb {
                        Some(t) => format!("{} has no flat head screw countersink in the tables; give 'head_d'", t.name),
                        None => "a countersink needs 'head_d'".to_string(),
                    })? / 2.0;
                    let a = match tb {
                        Some(t) if !p.given("head_angle") => t.series.csink_angle(),
                        _ => p.pos("head_angle")?,
                    };
                    let hh = (hd - r) / (a / 2.0).to_radians().tan();
                    if hd <= r || hh >= dep || a >= 180.0 {
                        return Err("the countersink must be wider than the hole and shallower than it is deep".into());
                    }
                    v.extend([[hd, 0.], [r, hh]]);
                    names.extend(["cone", "wall"]);
                }
                _ => {
                    v.push([r, 0.]);
                    names.push("wall");
                }
            }
            // a taper pipe thread: a cone 1:16 over the thread length from the drill at its small end, then the drill
            let mut r_end = r;
            if let Some(t) = tapped.filter(|t| t.taper > 0.0) {
                let lt = t.length().unwrap_or(0.0);
                let (k, zs) = (v.len() - 1, v[v.len() - 1][1]);
                v[k][0] = r + lt * t.taper / 2.0;
                *names.last_mut().expect("the wall") = "taper";
                if zs + lt < dep - 1e-9 {
                    v.push([r, zs + lt]);
                    names.push("wall");
                } else {
                    r_end = r + (zs + lt - dep) * t.taper / 2.0;
                }
            }
            v.push([r_end, dep]);
            let tip = p.num("tip")?;
            if depth.is_some() && tip > 1.0 && tip < 179.0 {
                v.push([0., dep + r_end / (tip / 2.0).to_radians().tan()]);
                names.extend(["tip", "axis"]);
            } else {
                v.push([0., dep]);
                names.extend(["bottom", "axis"]);
            }
            let mut tools = vec![];
            for (i, q) in pts.iter().enumerate() {
                let pf = Frame { o: *q, x: fr.x, y: -fr.z, z: fr.x.cross(-fr.z) };
                let cs: Vec<(String, Curve)> = (0..v.len()).map(|k| (names[k].to_string(), Curve::Line { a: v[k], b: v[(k + 1) % v.len()] })).collect();
                let px = if pts.len() == 1 { id.to_string() } else { format!("{id}.h{}", i + 1) };
                tools.push(Shape::regions(&pf, &cs)?.0.revolve(*q, -fr.z, 360.0, &px)?);
                if let Some(t) = modeled {
                    let tp = t.pitch;
                    let taper_len = t.length().filter(|_| t.taper > 0.0);
                    let (len, exits) = match (p.opt("thread_depth")?, depth) {
                        (Some(x), _) if x <= 1e-6 => return Err(format!("'thread_depth' must be greater than zero, it is {x}")),
                        (Some(x), Some(dp)) if x > dp + 1e-9 => {
                            return Err(format!("the thread ({} mm) is deeper than the hole ({} mm): try thread_depth = {}", fmt_mm(x), fmt_mm(dp), fmt_mm((dp - tp).max(tp))))
                        }
                        (Some(x), Some(_)) => (x, false),
                        (Some(x), None) => {
                            let thick = through_len(st, *q, -fr.z, l);
                            if x >= thick - 1e-6 { (thick + 2.0 * tp, true) } else { (x, false) }
                        }
                        (None, Some(dp)) => {
                            let x = taper_len.map_or(dp - tp, |lt| lt.min(dp - tp));
                            if x < 2.0 * tp {
                                return Err(format!("the hole ({} mm) is too shallow for a modelled {} thread: make it at least {} mm deep or leave 'modeled' out", fmt_mm(dp), t.name, fmt_mm(3.0 * tp)));
                            }
                            (x, false)
                        }
                        (None, None) => {
                            let thick = through_len(st, *q, -fr.z, l);
                            match taper_len {
                                Some(lt) if lt < thick - 1e-6 => (lt, false),
                                _ => (thick + 2.0 * tp, true),
                            }
                        }
                    };
                    tools.push(thread_cutter(t, true, &Frame::from_zx(*q, -fr.z, fr.x), len, exits, p.flag("left"), &px)?);
                }
            }
            apply(st, id, tools, Some(BoolOp::Cut), &targets, &mut warn)?;
        }
        "thread" => {
            let a = st.faces(&p.raw("face"))?;
            if a.len() != 1 {
                return Err(format!("'face' must be one cylindrical face, it found {}", a.len()));
            }
            let a = a[0];
            need_solid(st, a.body)?;
            let topo = st.topo(a.body);
            let fc = &topo.faces[a.idx];
            let (Some(ax), Some(o), Some(rad), "cylinder") = (fc.axis, fc.origin, fc.radius, fc.kind.as_str()) else {
                return Err(format!("face '{}' is a {}: pick the cylindrical face of a shaft or of a hole", fc.name, fc.kind));
            };
            let internal = fc.inner;
            let d = 2.0 * rad;
            let note = p.str("thread");
            let t = if note.trim().is_empty() {
                thread_for(d, internal).ok_or_else(|| format!("no standard thread fits {} ⌀{}: give 'thread', for example \"thread\": \"M{}\"", if internal { "the hole" } else { "the shaft" }, fmt_mm(d), fmt_mm(d.round())))?
            } else {
                crate::threads::lookup(&note, None)?.side(internal)?
            };
            let f = t.form();
            if internal {
                let major = t.pitch_d_in(0.0) + 2.0 * (f.h_v / 2.0 - f.t_major);
                if d >= major - 1e-6 || d < t.pitch_d_in(0.0) - f.depth() * 1.5 {
                    return Err(format!("the hole is ⌀{}, but {} is tapped from ⌀{}: make the hole that size or name the thread that fits it", fmt_mm(d), t.name, fmt_mm(t.tap_drill)));
                }
            } else if (d - t.d).abs() > (0.03 * t.d).max(t.pitch / 2.0) {
                let near: Vec<&str> = {
                    let mut l: Vec<&crate::threads::Thread> = crate::threads::all().iter().filter(|x| x.series != crate::threads::Series::Rc && x.series != crate::threads::Series::Rp).collect();
                    l.sort_by(|x, y| (x.d - d).abs().total_cmp(&(y.d - d).abs()));
                    l.into_iter().take(3).map(|x| x.name).collect()
                };
                return Err(format!("the shaft is ⌀{}, but {} needs ⌀{}: make the shaft that size or name a thread for it: {}", fmt_mm(d), t.name, fmt_mm(t.d), near.join(", ")));
            }
            // where along the axis the face lies, and which end is free (a shaft end or the mouth of the hole)
            let ax = ax.normalize();
            let ts: Vec<f64> = fc.edges.iter().flat_map(|e| { let e = &topo.edges[*e]; [e.start, e.end, e.mid] }).map(|q| (q - o).dot(ax)).collect();
            let (t0, t1) = (ts.iter().copied().fold(f64::INFINITY, f64::min), ts.iter().copied().fold(f64::NEG_INFINITY, f64::max));
            let full = t1 - t0;
            if full <= 1e-6 {
                return Err(format!("face '{}' has no length along its axis", fc.name));
            }
            let free = |at: f64, out: f64| {
                fc.edges.iter().any(|e| {
                    let e = &topo.edges[*e];
                    ((e.mid - o).dot(ax) - at).abs() < 1e-6 && e.faces.iter().any(|g| *g != a.idx && topo.faces[*g].kind == "plane" && topo.faces[*g].normal.dot(ax) * out > 0.9)
                })
            };
            // a shaft is free where its end cap faces away; a hole opens where the face around it faces away
            let (f0, f1) = (free(t0, -1.0), free(t1, 1.0));
            let mut from_top = f1 || !f0;
            if p.flag("reverse") {
                from_top = !from_top;
            }
            let (start, dir, other_free) = if from_top { (o + ax * t1, -ax, f0) } else { (o + ax * t0, ax, f1) };
            let len = match p.opt("length")? {
                Some(x) if x <= 1e-6 => return Err(format!("'length' must be greater than zero, it is {x}")),
                Some(x) if x > full + 1e-6 => return Err(format!("the thread ({} mm) is longer than the face ({} mm): try length = {}", fmt_mm(x), fmt_mm(full), fmt_mm(full))),
                Some(x) => x,
                None => t.length().filter(|_| t.taper > 0.0).map_or(full, |l| l.min(full)),
            };
            if len < 2.0 * t.pitch {
                return Err(format!("the thread is shorter ({} mm) than two turns of {} ({} mm): try length = {}", fmt_mm(len), t.name, fmt_mm(2.0 * t.pitch), fmt_mm(full.min(3.0 * t.pitch))));
            }
            if !p.flag("modeled") {
                // cosmetic: drawings write it, the body stays as it is
                return Ok(warn);
            }
            let exits = len >= full - 1e-6 && other_free;
            let fr = Frame::from_zx(start, dir, fc.center - o - ax * (fc.center - o).dot(ax));
            let px = id.to_string();
            let (len, exits) = if exits { (len + 2.0 * t.pitch, true) } else { (len, false) };
            let mut tools = vec![thread_cutter(t, internal, &fr, len, exits, p.flag("left"), &px)?];
            if !internal {
                tools.extend(thread_crest(t, &fr, len.min(full), rad, &px)?);
            }
            let b = a.body;
            let s = st.bodies[b].shape.clone();
            let v0 = s.props().volume;
            let r = Shape::boolean(BoolOp::Cut, &[s], &tools, false)?.with_names(id);
            if (r.props().volume - v0).abs() <= v0 * 1e-9 {
                return Err("the thread cuts nothing: check the face and the thread size".into());
            }
            if let Some(e) = r.check() {
                return Err(format!("the threaded body is not valid ({e}): try a shorter length or a cosmetic thread (modeled false)"));
            }
            replace_body(st, b, &r, id)?;
        }
        "fillet" | "chamfer" => {
            let l = st.edges(&p.raw("edges"))?;
            for (b, es) in State::group(&l) {
                need_solid(st, b)?;
                let t = st.topo(b);
                let es: Vec<usize> = es.into_iter().filter(|e| !matches!(t.edges[*e].kind.as_str(), "seam" | "degenerate") && t.edges[*e].faces.len() == 2).collect();
                if es.is_empty() {
                    return Err("none of the edges lies between two faces".into());
                }
                let s = st.bodies[b].shape.clone();
                let r = if f.ty == "fillet" {
                    let r = p.pos("r")?;
                    let r2 = p.opt("r2")?.unwrap_or(r);
                    s.fillet(&es.iter().map(|e| (*e, r, r2)).collect::<Vec<_>>(), id).map_err(|e| {
                        // find out which edge is to blame, agents need more than "failed"
                        let mut m = e;
                        if es.len() > 1 && es.len() <= 24 {
                            let bad: Vec<String> = es.iter().filter(|x| s.fillet(&[(**x, r, r2)], id).is_err()).map(|x| t.edges[*x].name.clone()).collect();
                            if !bad.is_empty() {
                                m = format!("{m}. Edges that fail on their own: {}", bad.join(", "));
                            }
                        }
                        // and the size that would work, so that the fix is one call
                        if r2 == r {
                            if let Some(x) = largest_that_works(r, |x| s.fillet(&es.iter().map(|e| (*e, x, x)).collect::<Vec<_>>(), id).is_ok_and(|q| q.check().is_none())) {
                                m = format!("{m}. A radius of {r} mm does not fit here; the largest that works is about {} mm: try r = {}", fmt_mm(x), fmt_mm(x));
                            }
                        }
                        m
                    })?
                } else {
                    let (d, ang) = (p.pos("d")?, p.opt("angle")?);
                    if ang.is_some_and(|a| !(0.0 < a && a < 180.0)) {
                        return Err("chamfer: the angle must be greater than 0° and less than 180°".into());
                    }
                    // Old documents with both parameters used the angle. New inputs are mutually exclusive.
                    let d2 = if ang.is_none() && p.has("d2") { p.pos("d2")? } else { 0.0 };
                    let ang = ang.unwrap_or(0.0);
                    s.chamfer(&es, d, d2, ang, id).map_err(|e| {
                        if d2 == 0.0 && ang == 0.0 {
                            if let Some(x) = largest_that_works(d, |x| s.chamfer(&es, x, 0.0, 0.0, id).is_ok_and(|q| q.check().is_none())) {
                                return format!("{e}. A chamfer of {d} mm does not fit here; the largest that works is about {} mm: try d = {}", fmt_mm(x), fmt_mm(x));
                            }
                        }
                        e
                    })?
                };
                if let Some(e) = r.check() {
                    let h = r.heal()?;
                    if h.check().is_some() {
                        return Err(format!("the result is not a valid solid ({e}): try a smaller size"));
                    }
                    replace_body(st, b, &h, id)?;
                } else {
                    replace_body(st, b, &r, id)?;
                }
            }
        }
        "shell" => {
            let t = p.pos("t")? * if p.flag("outside") { -1.0 } else { 1.0 };
            let g = if p.has("open") { State::group(&st.faces(&p.raw("open"))?) } else { st.bodies_of(&p.raw("body"))?.into_iter().map(|b| (b, vec![])).collect() };
            if g.is_empty() {
                return Err("there is no body to hollow".into());
            }
            for (b, fs) in g {
                need_solid(st, b)?;
                let sh = &st.bodies[b].shape;
                let works = |x: f64| sh.shell(&fs, x * t.signum(), id).is_ok_and(|q| q.check().is_none());
                let hint = |m: String| match largest_that_works(t.abs(), works) {
                    Some(x) => format!("{m}. A wall of {} mm does not fit; the thickest that works is about {} mm: try t = {}", t.abs(), fmt_mm(x), fmt_mm(x)),
                    None => m,
                };
                let r = sh.shell(&fs, t, id).map_err(hint)?;
                if let Some(e) = r.check() {
                    return Err(hint(format!("the shell is not a valid solid ({e})")));
                }
                replace_body(st, b, &r, id)?;
            }
        }
        "draft" => {
            let n = st.plane(&p.raw("neutral"))?;
            let a = p.num("angle")? * if p.flag("reverse") { -1.0 } else { 1.0 };
            for (b, fs) in State::group(&st.faces(&p.raw("faces"))?) {
                need_solid(st, b)?;
                let r = st.bodies[b].shape.draft(&fs, n.o, n.z, a)?;
                replace_body(st, b, &r, id)?;
            }
        }
        "sheet_metal" => {
            let (k, plan) = sheet_plan(st, &p)?;
            let (sh, regs) = Shape::regions(&k.frame, &plan.curves)?;
            // the section is the one region that is not inside another
            let i = (0..regs.len()).filter(|i| regs[*i].depth == 0).max_by(|a, b| regs[*a].area.total_cmp(&regs[*b].area)).ok_or("the section of the sheet did not close")?;
            let w = p.num("width")?;
            let face = sh.face(i)?;
            let base = if p.flag("symmetric") { face.transform(&Xf::translate(k.frame.z * (-w / 2.0)))? } else { face };
            let body = base.prism(k.frame.z * w, 0.0, id)?;
            apply(st, id, vec![body], p.op(st), &targets, &mut warn)?;
        }
        "flange" => {
            let len = p.pos("length")?;
            let ang = p.num("angle")?;
            for (b, es) in State::group(&st.edges(&p.raw("edges"))?) {
                need_solid(st, b)?;
                let t = st.topo(b);
                let mut tools = vec![];
                let mut by_end: BTreeMap<usize, Vec<String>> = BTreeMap::new();
                for e in es {
                    let ed = &t.edges[e];
                    let fl = flange_frame(&t, e)?;
                    by_end.entry(fl.end).or_default().push(ed.name.clone());
                    let r = p.opt("r")?.unwrap_or(fl.t);
                    let sec = crate::sheet::flange_section(fl.t, r, ang, len)?;
                    let (sh, regs) = Shape::regions(&fl.frame, &sec)?;
                    let i = (0..regs.len()).filter(|i| regs[*i].depth == 0).max_by(|a, b| regs[*a].area.total_cmp(&regs[*b].area)).ok_or("the section of the flange did not close")?;
                    tools.push(sh.face(i)?.prism(fl.frame.z * ed.length, 0.0, id)?);
                }
                if let Some((_, l)) = by_end.iter().find(|x| x.1.len() > 1) {
                    return Err(format!("two edges of the same end face were given, the flange would bend both ways; pick one: {}", l.join(", ")));
                }
                let r = Shape::boolean(BoolOp::Join, &[st.bodies[b].shape.clone()], &tools, true)?;
                replace_body(st, b, &r, id)?;
            }
        }
        "surface_extrude" => {
            let (c, normal) = curves_of(st, &p.raw("curves"))?;
            let dir = if p.has("direction") { p.vec("direction")?.normalize_or_zero() } else { normal.ok_or("these curves lie on no sketch: give a direction")? };
            if dir.length_squared() < 0.5 {
                return Err("the direction is zero".into());
            }
            let d = p.num("distance")? * if p.flag("reverse") { -1.0 } else { 1.0 };
            let c = if p.flag("symmetric") { c.transform(&Xf::translate(dir * (-d / 2.0)))? } else { c };
            add_surface(st, id, &c.prism(dir * d, 0.0, id)?, &f.name);
        }
        "surface_revolve" => {
            let (c, _) = curves_of(st, &p.raw("curves"))?;
            let (o, d) = st.axis(&p.raw("axis"))?;
            let ang = p.num("angle")?;
            if ang.abs() < 1e-6 || ang.abs() > 360.0 + 1e-9 {
                return Err("the angle must be between 0 and 360".into());
            }
            add_surface(st, id, &c.revolve(o, d, ang, id)?, &f.name);
        }
        "surface_loft" => {
            let l = p.raw("sections");
            let l = l.as_array().filter(|a| a.len() >= 2).ok_or("'sections' needs at least two curves")?;
            let sec = l.iter().map(|v| curves_of(st, v).map(|x| x.0)).collect::<R<Vec<_>>>()?;
            add_surface(st, id, &Shape::loft_surface(&sec, p.flag("ruled"), id)?, &f.name);
        }
        "patch" => {
            let (c, _) = curves_of(st, &p.raw("boundary"))?;
            add_surface(st, id, &c.fill(id)?, &f.name);
        }
        "offset_surface" => {
            let d = p.num("distance")?;
            if d.abs() < 1e-7 {
                return Err("the distance is zero".into());
            }
            let mut l = st.bodies_of(&p.raw("surface"))?;
            if let Some(b) = l.iter().find(|b| !st.bodies[**b].surface) {
                return Err(format!("'{}' is not a surface: to offset faces of a solid use offset_face, or thicken", st.bodies[*b].name));
            }
            let made: Vec<(Shape, String)> = l.iter().map(|b| Ok((st.bodies[*b].shape.offset_surface(d, id)?, format!("{} offset", st.bodies[*b].name)))).collect::<R<_>>()?;
            if p.raw("keep").as_bool() == Some(false) {
                l.sort();
                for b in l.into_iter().rev() {
                    st.bodies.remove(b);
                }
            }
            for (s, n) in made {
                add_surface(st, id, &s, &n);
            }
        }
        "trim_surface" => {
            let b = match st.bodies_of(&p.raw("surface"))?[..] {
                [b] => b,
                _ => return Err("trim one surface at a time".into()),
            };
            if !st.bodies[b].surface {
                return Err(format!("'{}' is not a surface: to cut a solid use split", st.bodies[b].name));
            }
            let by = p.raw("by");
            let l = far(st, DVec3::ZERO) * 2.0;
            let tool = if let Ok(f) = st.plane(&by) {
                Shape::plane_face(&f, l)?
            } else if let Some(t) = by.as_str().and_then(|x| st.body(x).ok()).filter(|t| *t != b) {
                st.bodies[t].shape.clone()
            } else {
                let fs = st.faces(&by).map_err(|e| format!("by: {e}"))?;
                let a = fs.first().ok_or("by: no face")?;
                st.bodies[a.body].shape.surface_of(a.idx, l)?
            };
            let keep = if p.has("keep") { Some(p.vec("keep")?) } else { None };
            let r = st.bodies[b].shape.trim(&tool, keep, p.flag("flip"), id)?;
            st.bodies[b].shape = r;
        }
        "extend_surface" => {
            let d = p.pos("distance")?;
            for (b, es) in State::group(&st.edges(&p.raw("edges"))?) {
                if !st.bodies[b].surface {
                    return Err(format!("'{}' is not a surface: offset a face of a solid instead", st.bodies[b].name));
                }
                let r = st.bodies[b].shape.extend(&es, d, id)?;
                st.bodies[b].shape = r;
            }
        }
        "stitch" => {
            let mut l = st.bodies_of(&p.raw("bodies"))?;
            l.retain(|i| st.bodies[*i].surface);
            if l.len() < 1 {
                return Err("there are no surfaces to stitch".into());
            }
            let shapes: Vec<Shape> = l.iter().map(|i| st.bodies[*i].shape.clone()).collect();
            let tol = p.opt("tolerance")?.unwrap_or(0.01);
            let r = Shape::sew(&shapes, tol, p.raw("solid").as_bool() != Some(false), id)?;
            // what was joined: separate sheets and open edges before and after
            let (sheets0, open0) = shapes.iter().map(sheets).fold((0, 0), |a, b| (a.0 + b.0, a.1 + b.1));
            let (sheets1, open1) = sheets(&r);
            let name = st.bodies[l[0]].name.clone();
            l.sort();
            for i in l.into_iter().rev() {
                st.bodies.remove(i);
            }
            if r.solid_count() > 0 {
                add_bodies(st, id, &r, Some(&name))?;
            } else {
                add_surface(st, id, &r, &name);
                if sheets1 >= sheets0 && sheets0 > 0 {
                    warn.push(format!("nothing was stitched: no two of the {sheets0} surfaces share an edge within {tol} mm, so they stay {sheets1} separate sheets with {open1} open edges. Move them edge to edge or raise the tolerance"));
                } else if sheets1 > 1 {
                    warn.push(format!("stitched {} edge pairs, but the result is still {sheets1} separate sheets with {open1} open edges", open0.saturating_sub(open1) / 2));
                } else if p.raw("solid").as_bool() != Some(false) {
                    warn.push("the surfaces do not close up, so the result is still a surface: patch the openings or thicken it".into());
                }
            }
        }
        "thicken" => {
            let mut tools = vec![];
            for (b, fs) in State::group(&st.faces(&p.raw("faces"))?) {
                tools.push(st.bodies[b].shape.thicken(&fs, p.num("t")?, p.flag("both"), id)?);
            }
            apply(st, id, tools, p.op(st), &targets, &mut warn)?;
        }
        "offset_face" => {
            let d = p.num("d")?;
            if d.abs() < 1e-7 {
                return Err("the distance is zero".into());
            }
            for (b, fs) in State::group(&st.faces(&p.raw("faces"))?) {
                need_solid(st, b)?;
                let r = st.bodies[b].shape.offset_faces(&fs, d, id)?;
                replace_body(st, b, &r, id)?;
            }
        }
        "delete_face" => {
            for (b, fs) in State::group(&st.faces(&p.raw("faces"))?) {
                need_solid(st, b)?;
                let r = st.bodies[b].shape.delete_faces(&fs)?;
                replace_body(st, b, &r, id)?;
            }
        }
        "combine" => {
            let t = st.bodies_of(&p.raw("target"))?;
            let mut tools = st.bodies_of(&p.raw("tools"))?;
            tools.retain(|i| !t.contains(i));
            if t.len() != 1 || tools.is_empty() {
                return Err("combine needs one target and at least one other body".into());
            }
            for b in t.iter().chain(&tools) {
                need_solid(st, *b)?;
            }
            let op = p.op(st).unwrap_or(BoolOp::Join);
            let ts: Vec<Shape> = tools.iter().map(|i| st.bodies[*i].shape.clone()).collect();
            let r = Shape::boolean(op, &[st.bodies[t[0]].shape.clone()], &ts, op == BoolOp::Join)?.with_names(id);
            if r.solid_count() == 0 {
                return Err("nothing is left after the operation".into());
            }
            let tid = st.bodies[t[0]].id.clone();
            if !p.flag("keep") {
                tools.sort();
                for i in tools.into_iter().rev() {
                    st.bodies.remove(i);
                }
            }
            let i = st.body(&tid)?;
            replace_body(st, i, &r, id)?;
        }
        "split" => {
            let by = p.raw("by");
            let l = far(st, DVec3::ZERO) * 2.0;
            let plane = st.plane(&by);
            let cutter = match &plane {
                Ok(f) => Shape::plane_face(f, l)?,
                Err(e) => {
                    let a = st.faces(&by).map_err(|_| e.clone())?[0];
                    st.bodies[a.body].shape.surface_of(a.idx, l)?
                }
            };
            let mut did = false;
            let mut list = st.bodies_of(&p.raw("bodies"))?;
            list.sort();
            for b in list.into_iter().rev() {
                if !st.bodies[b].solid() {
                    continue;
                }
                let r = st.bodies[b].shape.split(&[cutter.clone()], id)?;
                let mut pieces = r.solids()?;
                if pieces.len() < 2 {
                    continue;
                }
                did = true;
                let keep = p.str("keep");
                if keep != "both" {
                    let f = plane.as_ref().map_err(|_| "keeping one side needs a flat splitting plane")?;
                    let want = if keep == "positive" { 1.0 } else { -1.0 };
                    pieces.retain(|s| (s.props().com - f.o).dot(f.z) * want > 0.0);
                }
                let c = Shape::compound(&pieces)?;
                replace_body(st, b, &c, id)?;
            }
            if !did {
                return Err("the splitting surface does not pass through any body".into());
            }
        }
        "move" => {
            let mut x = Xf::translate(p.vec("by")?);
            let a = p.num("angle")?;
            if p.has("axis") && a != 0.0 {
                let (o, d) = st.axis(&p.raw("axis"))?;
                x = x.mul(&Xf::rotate(o, d, a));
            }
            for b in st.bodies_of(&p.raw("bodies"))? {
                let s = st.bodies[b].shape.transform(&x)?;
                if p.flag("copy") {
                    let name = format!("{} copy", st.bodies[b].name);
                    add_bodies(st, id, &s.with_prefix(id), Some(&name))?;
                } else {
                    st.bodies[b].shape = s;
                }
            }
        }
        "scale" => {
            let o = st.point(&p.raw("about"))?;
            let v = p.raw("factor");
            let s = if v.is_array() { nums3(cx.scope, &v)? } else { DVec3::splat(cx.scope.num(&v)?) };
            if s.min_element() <= 1e-9 {
                return Err("the factor must be positive".into());
            }
            for b in st.bodies_of(&p.raw("bodies"))? {
                st.bodies[b].shape = st.bodies[b].shape.transform(&Xf::scale(o, s))?;
            }
        }
        "mirror" | "pattern_linear" | "pattern_circular" | "pattern_points" | "pattern_path" => {
            let mut xs: Vec<(String, Xf)> = vec![];
            match f.ty.as_str() {
                "pattern_points" => xs = points_copies(st, &p, id)?,
                "pattern_path" => xs = path_copies(st, &p, id)?,
                "mirror" => {
                    let m = st.plane(&p.raw("plane"))?;
                    xs.push((format!("{id}.m"), Xf::mirror(m.o, m.z)));
                }
                "pattern_linear" => {
                    let d = st.dir(&p.raw("dir"))?;
                    let (n, s) = (p.int("count")?, p.num("spacing")?);
                    let (n2, s2) = (p.int("count2")?, p.num("spacing2")?);
                    let d2 = if n2 > 1 { if p.has("dir2") { st.dir(&p.raw("dir2"))? } else { return Err("a second count needs 'dir2'".into()) } } else { DVec3::ZERO };
                    if n * n2 > 2000 {
                        return Err("at most 2000 copies".into());
                    }
                    let (c1, c2) = if p.flag("centered") { ((n - 1) as f64 / 2.0, (n2 - 1) as f64 / 2.0) } else { (0.0, 0.0) };
                    for j in 0..n2 {
                        for i in 0..n {
                            let t = d * (i as f64 - c1) * s + d2 * (j as f64 - c2) * s2;
                            if t.length() > 1e-9 {
                                xs.push((if n2 > 1 { format!("{id}.i{}_{}", i + 1, j + 1) } else { format!("{id}.i{}", i + 1) }, Xf::translate(t)));
                            }
                        }
                    }
                }
                _ => {
                    let (o, d) = st.axis(&p.raw("axis"))?;
                    let (n, a) = (p.int("count")?, p.num("angle")?);
                    let step = if (a.abs() - 360.0).abs() < 1e-9 { a / n as f64 } else { a / (n.max(2) - 1) as f64 };
                    for i in 1..n {
                        xs.push((format!("{id}.i{}", i + 1), Xf::rotate(o, d, step * i as f64)));
                    }
                }
            }
            let feats = p.raw("features");
            if !feats.is_null() && feats.as_array().is_none_or(|a| !a.is_empty()) {
                let list: Vec<String> = match &feats {
                    Value::Array(a) => a.iter().filter_map(|x| x.as_str()).map(|s| st.fid(s).to_string()).collect(),
                    Value::String(s) => vec![st.fid(s).to_string()],
                    _ => return Err("'features' must be a list of ids".into()),
                };
                for q in list {
                    let t = match st.tools.get(&q).cloned() {
                        Some(t) => t,
                        None => {
                            let name = st.names.get(&q).filter(|n| !n.is_empty()).cloned().unwrap_or_else(|| q.clone());
                            return Err(match st.failed.get(&q) {
                                Some(why) => format!("the source operation '{name}' did not rebuild: {why}. Fix '{name}' first; this pattern repeats what it makes"),
                                None => format!("feature '{name}' cannot be repeated on its own: only features that add or remove a shape can. Use 'bodies' instead"),
                            });
                        }
                    };
                    let mut tools = vec![];
                    for (px, x) in &xs {
                        for s in &t.shapes {
                            tools.push(s.transform(x)?.with_prefix(px));
                        }
                    }
                    if tools.is_empty() {
                        continue;
                    }
                    // a cut that reaches no body in some position is not an error, but it is said which positions and how many
                    if t.op == Some(BoolOp::Cut) {
                        let solids: Vec<_> = st.bodies.iter().filter(|b| b.solid()).map(|b| b.shape.props()).collect();
                        let mut missed: Vec<String> = vec![];
                        for (k, (px, _)) in xs.iter().enumerate() {
                            let per = t.shapes.len();
                            let hit = tools[k * per..(k + 1) * per].iter().any(|s| {
                                let q = s.props();
                                solids.iter().any(|b| q.min.cmplt(b.max - 1e-6).all() && b.min.cmplt(q.max - 1e-6).all())
                            });
                            if !hit {
                                missed.push(px.rsplit_once(".i").map_or(px.clone(), |x| x.1.to_string()));
                            }
                        }
                        if !missed.is_empty() {
                            warn.push(format!("the pattern cut material in {} of {} positions: position {} lie{} outside the body and remove{} nothing. Change the spacing or the count", xs.len() + 1 - missed.len(), xs.len() + 1, missed.join(", "), if missed.len() == 1 { "s" } else { "" }, if missed.len() == 1 { "s" } else { "" }));
                        }
                    }
                    apply(st, id, tools, t.op, &targets, &mut warn)?;
                }
            } else {
                if !p.has("bodies") {
                    return Err("give 'features' or 'bodies' to repeat".into());
                }
                for b in st.bodies_of(&p.raw("bodies"))? {
                    let s = st.bodies[b].shape.clone();
                    let copies = xs.iter().map(|(px, x)| Ok(s.transform(x)?.with_prefix(px))).collect::<R<Vec<_>>>()?;
                    if copies.is_empty() {
                        continue;
                    }
                    if p.str("op") == "new" {
                        let name = st.bodies[b].name.clone();
                        for (i, c) in copies.iter().enumerate() {
                            add_bodies(st, id, c, Some(&format!("{name} {}", i + 2)))?;
                        }
                    } else {
                        need_solid(st, b)?;
                        let t = json!(st.bodies[b].id);
                        apply(st, id, copies, Some(BoolOp::Join), &t, &mut warn)?;
                    }
                }
            }
        }
        "delete_body" => {
            let mut l = st.bodies_of(&p.raw("bodies"))?;
            l.sort();
            for i in l.into_iter().rev() {
                st.bodies.remove(i);
            }
        }
        "plane" => {
            let fr = if p.has("tangent") || p.has("normal_to") || p.has("line") {
                datum_plane(st, &p)?.offset(p.num("offset")?)
            } else if let Some(a) = p.raw("points").as_array().filter(|a| a.len() == 3) {
                let q = a.iter().map(|v| st.point(v)).collect::<R<Vec<_>>>()?;
                let n = (q[1] - q[0]).cross(q[2] - q[0]);
                if n.length() < 1e-9 {
                    return Err("the three points lie on one line".into());
                }
                Frame::from_zx(q[0], n, q[1] - q[0])
            } else {
                let mut b = st.plane(&p.raw("base"))?;
                if p.has("mid") {
                    let m = st.plane(&p.raw("mid"))?;
                    if m.z.dot(b.z).abs() < 0.9999 {
                        return Err("the two planes are not parallel".into());
                    }
                    b.o += b.z * (m.o - b.o).dot(b.z) / 2.0;
                }
                let a = p.num("angle")?;
                if p.has("axis") && a != 0.0 {
                    let (o, d) = st.axis(&p.raw("axis"))?;
                    b = Xf::rotate(o, d, a).frame_xf(&b);
                }
                b.offset(p.num("offset")?)
            };
            st.datums.insert(id.into(), Datum::Plane(fr));
        }
        "axis" => {
            let d = if p.has("normal_to") {
                let at = if p.has("at") { Some(st.point(&p.raw("at"))?) } else { None };
                let (q, n, _) = crate::datum::on_face(st, &p.raw("normal_to"), at, 0.0, "normal_to")?;
                (q, n)
            } else if p.has("tangent") {
                let c = crate::datum::curve_of(st, &p.raw("tangent"), "tangent")?;
                c.at(crate::datum::curve_t(st, cx.scope, &c, &p.raw("at"), "a tangent axis")?)
            } else if let Some(a) = p.raw("planes").as_array().filter(|a| a.len() == 2) {
                let (x, y) = (st.plane(&a[0])?, st.plane(&a[1])?);
                let d = x.z.cross(y.z);
                if d.length() < 1e-9 {
                    return Err("the planes are parallel".into());
                }
                let (h1, h2) = (x.z.dot(x.o), y.z.dot(y.o));
                let o = ((x.z * h1 - y.z * h2).cross(d) * 0.0) + (y.z.cross(d) * h1 + d.cross(x.z) * h2) / d.length_squared();
                (o, d.normalize())
            } else if p.has("to") {
                let (a, b) = (st.point(&p.raw("at"))?, st.point(&p.raw("to"))?);
                if a.distance(b) < 1e-9 {
                    return Err("the points coincide".into());
                }
                (a, (b - a).normalize())
            } else {
                if !p.has("of") {
                    return Err("the axis needs 'of', two points or two planes".into());
                }
                let (o, d) = st.axis(&p.raw("of"))?;
                (if p.has("at") { st.point(&p.raw("at"))? } else { o }, d)
            };
            st.datums.insert(id.into(), Datum::Axis(d.0, d.1));
        }
        "point" => {
            let q = if p.has("center_of") {
                center_of(st, &p.raw("center_of"))?
            } else if p.has("on") {
                let c = crate::datum::curve_of(st, &p.raw("on"), "on")?;
                if p.has("plane") {
                    let pl = st.plane(&p.raw("plane"))?;
                    let ts = c.crossings(&pl);
                    let t = match (ts.as_slice(), p.has("at")) {
                        ([], _) => {
                            let (a, b) = (c.at(0.0).0, c.at(1.0).0);
                            return Err(format!(
                                "the curve does not cross the plane: its ends are {} and {} from it; pick a plane between them or a longer curve",
                                fmt_mm((a - pl.o).dot(pl.z)),
                                fmt_mm((b - pl.o).dot(pl.z))
                            ));
                        }
                        (ts, true) => {
                            let near = st.point(&p.raw("at"))?;
                            *ts.iter().min_by(|x, y| c.at(**x).0.distance(near).total_cmp(&c.at(**y).0.distance(near))).unwrap()
                        }
                        (ts, false) => ts[0],
                    };
                    c.at(t).0
                } else {
                    c.at(crate::datum::curve_t(st, cx.scope, &c, &p.raw("at"), "a point on a curve")?).0
                }
            } else if p.has("at") {
                st.point(&p.raw("at"))?
            } else {
                return Err("the point needs 'at' (a point), 'on' (a curve) with 'at' or 'plane', or 'center_of' (faces or a body)".into());
            };
            st.datums.insert(id.into(), Datum::Point(q));
        }
        "import" => {
            let h = p.str("blob");
            let b = cx.blobs.get(&h).ok_or("the geometry of this body has not arrived yet")?;
            let s = Shape::from_brep(b)?.with_names(id);
            if s.solid_count() > 0 {
                let name = (!f.name.is_empty()).then_some(f.name.as_str());
                match p.op(st).filter(|_| p.has("op")) {
                    None => drop(add_bodies(st, id, &s.only_solids()?, name)?),
                    op => apply(st, id, s.solids()?, op, &Value::Null, &mut warn)?,
                }
            } else {
                st.made += 1;
                st.bodies.push(Body { id: format!("{id}/1"), name: f.name.clone(), shape: s, by: id.into(), mesh: true, reference: false, surface: false });
                warn.push("this is an open surface or a mesh: it can be shown, measured and exported, but not modelled".into());
            }
        }
        "reference" => {
            let h = p.str("blob");
            let b = cx.blobs.get(&h).ok_or("the geometry of this reference has not arrived yet")?;
            let s = Shape::from_brep(b)?.with_names(id);
            let l = s.solids()?;
            let n = l.len();
            for (i, x) in l.into_iter().enumerate() {
                st.made += 1;
                let name = if n == 1 { f.name.clone() } else { format!("{} {}", f.name, i + 1) };
                st.bodies.push(Body { id: format!("{id}/{}", i + 1), name, shape: x, by: id.into(), mesh: false, reference: true, surface: false });
            }
        }
        "custom" => {
            let out = crate::plugin::build(&p.str("plugin"), &p.raw("args"), st, cx)?;
            let mut tools: Vec<Shape> = out.shapes.iter().map(|s| s.with_prefix(id)).collect();
            if ["plane", "at", "angle"].iter().any(|k| p.has(k)) {
                let fr = st.plane(&p.raw("plane"))?;
                let x = Xf::from_frame(&Frame { o: fr.at3(p.vec("at")?), ..fr }).mul(&Xf::rotate(DVec3::ZERO, DVec3::Z, p.num("angle")?));
                tools = tools.iter().map(|s| s.transform(&x)).collect::<Result<_, _>>()?;
            }
            warn.extend(out.warnings);
            let op = if p.has("op") { p.op(st) } else { out.op.unwrap_or(None) };
            if tools.is_empty() {
                return Err(format!("plugin '{}' made no body", p.str("plugin")));
            }
            if op.is_none() {
                for (i, t) in tools.iter().enumerate() {
                    let nm = out.names.get(i).cloned().unwrap_or_default();
                    add_bodies(st, id, t, (!nm.is_empty()).then_some(nm.as_str()))?;
                }
                st.tools.insert(id.into(), Tool { shapes: tools, op: None });
            } else {
                apply(st, id, tools, op, &targets, &mut warn)?;
            }
        }
        t => return Err(format!("feature type '{t}' cannot be evaluated")),
    }
    Ok(warn)
}

fn need_solid(st: &State, b: usize) -> R<()> {
    if st.bodies[b].reference {
        Err(format!("'{}' is a reference copied from the assembly: change the part it comes from; here, sketch on it, project its edges or extrude up to its faces", st.bodies[b].name))
    } else if st.bodies[b].mesh {
        Err(format!("'{}' is a mesh or surface body and cannot be modelled", st.bodies[b].name))
    } else if st.bodies[b].surface {
        Err(format!("'{}' is a surface: thicken it or stitch it into a solid first", st.bodies[b].name))
    } else {
        Ok(())
    }
}

/// Curves to make a surface from: a whole sketch, some of its curves ["f1.e2"], or edges of bodies.
/// Also gives the sketch normal when the curves lie on a sketch.
fn curves_of(st: &State, v: &Value) -> R<(Shape, Option<DVec3>)> {
    let of = |k: &SketchOut, ids: Option<Vec<String>>| -> R<(Shape, Option<DVec3>)> {
        let c: Vec<(String, Curve)> = k.solved.curves().into_iter().filter(|(n, _)| ids.as_ref().is_none_or(|i| i.contains(n))).collect();
        if c.is_empty() {
            return Err("no curves picked".into());
        }
        Ok((Shape::wires(&k.frame, &c)?, Some(k.frame.z)))
    };
    if let Some(s) = v.as_str() {
        if let Some(k) = st.sketches.get(st.fid(s)) {
            return of(k, None);
        }
    }
    if let Some(a) = v.as_array() {
        // each item is a whole sketch ("f1") or one curve of a sketch ("f1.e2"); a list of only such items is a sketch's curves
        let items: Vec<(&str, Option<&str>)> = a
            .iter()
            .filter_map(|x| x.as_str())
            .filter_map(|s| match s.split_once('.') {
                Some((f, c)) => Some((f, Some(c))),
                None => Some((s, None)),
            })
            .filter(|(f, _)| st.sketches.contains_key(st.fid(f)))
            .collect();
        if !items.is_empty() && items.len() == a.len() {
            let first = items[0].0;
            // a whole sketch among the items takes all of its curves
            let ids = if items.iter().any(|x| x.0 == first && x.1.is_none()) { None } else { Some(items.iter().filter(|x| x.0 == first).filter_map(|x| x.1.map(String::from)).collect()) };
            return of(st.sketch(first)?, ids);
        }
    }
    let l = st.edges(v).map_err(|e| format!("curves: {e}"))?;
    Ok((Shape::wire_from_edges(&l.iter().map(|a| (st.bodies[a.body].shape.clone(), a.idx)).collect::<Vec<_>>())?, None))
}

/// Separate connected sheets of faces in a shape, and its open edges (edges of one face only).
fn sheets(s: &Shape) -> (usize, usize) {
    let t = s.topo();
    let mut up: Vec<usize> = (0..t.faces.len()).collect();
    fn root(up: &mut [usize], mut i: usize) -> usize {
        while up[i] != i {
            up[i] = up[up[i]];
            i = up[i];
        }
        i
    }
    let mut open = 0;
    for e in &t.edges {
        if e.faces.len() <= 1 {
            open += (e.kind != "seam" && e.kind != "degenerate") as usize;
            continue;
        }
        for w in e.faces.windows(2) {
            let (a, b) = (root(&mut up, w[0]), root(&mut up, w[1]));
            up[a] = b;
        }
    }
    let n = (0..t.faces.len()).filter(|i| root(&mut up, *i) == *i).count();
    (n, open)
}

fn add_surface(st: &mut State, id: &str, shape: &Shape, name: &str) {
    st.made += 1;
    let k = st.bodies.iter().filter(|b| b.by == id).count() + 1;
    let name = if name.is_empty() { format!("Surface{}", st.made) } else { name.to_string() };
    st.bodies.push(Body { id: format!("{id}/{k}"), name, shape: shape.clone(), by: id.into(), mesh: false, reference: false, surface: true });
}

/// Centre of the box around what a pattern repeats: the shapes of its features, or its bodies.
fn pattern_centre(st: &State, p: &P) -> R<DVec3> {
    let mut shapes: Vec<&Shape> = vec![];
    let feats = p.raw("features");
    let ids: Vec<String> = match &feats {
        Value::Array(a) => a.iter().filter_map(|x| x.as_str()).map(|s| st.fid(s).to_string()).collect(),
        Value::String(s) => vec![st.fid(s).to_string()],
        _ => vec![],
    };
    for q in &ids {
        if let Some(t) = st.tools.get(q) {
            shapes.extend(t.shapes.iter());
        }
    }
    let bodies = if ids.is_empty() && p.has("bodies") { st.bodies_of(&p.raw("bodies"))? } else { vec![] };
    shapes.extend(bodies.iter().map(|b| &st.bodies[*b].shape));
    let mut lo = DVec3::splat(f64::INFINITY);
    let mut hi = DVec3::splat(f64::NEG_INFINITY);
    for s in shapes {
        let pr = s.props();
        lo = lo.min(pr.min);
        hi = hi.max(pr.max);
    }
    if !lo.is_finite() || !hi.is_finite() {
        return Err("give 'features' that add or remove a shape, or 'bodies', to repeat".into());
    }
    Ok((lo + hi) / 2.0)
}

/// Turns direction `a` onto `b` about the point `o` by the shortest way; `side` is the axis when they are opposite.
fn turn(o: DVec3, a: DVec3, b: DVec3, side: DVec3) -> Xf {
    let (a, b) = (a.normalize(), b.normalize());
    let c = a.dot(b).clamp(-1.0, 1.0);
    let ax = a.cross(b);
    if ax.length() > 1e-9 {
        return Xf::rotate(o, ax, c.acos().to_degrees());
    }
    if c > 0.0 {
        return Xf::IDENTITY;
    }
    let s = side - a * side.dot(a);
    let s = if s.length() > 1e-9 { s } else { a.any_orthonormal_vector() };
    Xf::rotate(o, s, 180.0)
}

/// Points of a sketch that mark copies: its points and the centres of its circles and arcs.
fn sketch_marks(k: &SketchOut) -> Vec<DVec3> {
    let mut out = vec![];
    for e in &k.solved.ents {
        let q = match e.ty.as_str() {
            "point" => e.points["p"],
            "circle" => e.points["c"],
            _ => continue,
        };
        if q == [0.0, 0.0] && e.ty == "point" && e.external {
            continue;
        }
        out.push(k.frame.at(q[0], q[1]));
    }
    out
}

/// Copies of `pattern_points`: one per point, moved there from where the original sits (decisions/0030).
fn points_copies(st: &State, p: &P, id: &str) -> R<Vec<(String, Xf)>> {
    let v = p.raw("points");
    // each point with the plane of its sketch, when it has one
    let mut pts: Vec<(DVec3, Option<Frame>)> = vec![];
    let sketch_of = |s: &str| st.sketches.get(st.fid(s.split_once('.').map_or(s, |x| x.0))).map(|k| k.frame);
    if let Some(s) = v.as_str().filter(|s| st.sketches.contains_key(st.fid(s))) {
        let k = st.sketch(s)?;
        pts.extend(sketch_marks(k).into_iter().map(|q| (q, Some(k.frame))));
        if pts.is_empty() {
            return Err(format!("sketch {s} has no points or circles to mark the copies; draw points where they go"));
        }
    } else {
        let list: Vec<Value> = match &v {
            Value::Array(a) if a.len() == 3 && a.iter().all(|x| x.is_number()) => vec![v.clone()],
            Value::Array(a) => a.clone(),
            Value::String(_) => vec![v.clone()],
            _ => return Err("'points' must be a sketch or a list of points such as [\"f4.e3\", \"f4.e5.c\", [x,y,z]]".into()),
        };
        for q in &list {
            let at = st.point(q).map_err(|e| match q.as_str() {
                Some(s) if !s.contains('.') || s.split_once('.').is_some_and(|x| !st.sketches.contains_key(st.fid(x.0)) && x.0.starts_with('e')) => {
                    format!("{e}. A sketch point is written with its sketch: \"f4.{s}\"")
                }
                _ => e,
            })?;
            pts.push((at, q.as_str().and_then(sketch_of)));
        }
    }
    if pts.is_empty() {
        return Err("'points' is empty: give a sketch or a list of points".into());
    }
    let sketch = p.str("align") == "sketch";
    let given = p.has("from");
    let r = if given { st.point(&p.raw("from")).map_err(|e| format!("from: {e}"))? } else { pattern_centre(st, p)? };
    let base = if sketch {
        if !p.has("base_plane") {
            return Err("align \"sketch\" needs 'base_plane': the plane or flat face the original was made on, for example \"base_plane\": \"f2.end\"".into());
        }
        Some(st.plane(&p.raw("base_plane")).map_err(|e| format!("base_plane: {e}"))?)
    } else {
        None
    };
    let size = {
        let (lo, hi) = st.bounds();
        (hi - lo).length().max(1.0)
    };
    let mut out = vec![];
    for (q, fr) in pts {
        let x = match (&base, fr) {
            (Some(b), Some(k)) => {
                // the original's point on its plane goes to the point, its plane onto the sketch plane
                let r0 = r - b.z * (r - b.o).dot(b.z);
                Xf::translate(q - r0).mul(&turn(r0, b.z, k.z, k.x))
            }
            (Some(_), None) => return Err(format!("align \"sketch\" needs points of a sketch, and [{:.4}, {:.4}, {:.4}] is not one; use align \"none\"", q.x, q.y, q.z)),
            // without a given point the copies stay at the original's height above the sketch plane
            (None, Some(k)) if !given => Xf::translate((q - r) - k.z * (q - r).dot(k.z)),
            _ => Xf::translate(q - r),
        };
        if x.is_identity() || (x.0.iter().zip(Xf::IDENTITY.0.iter()).all(|(a, b)| (a - b).abs() < 1e-9 * size)) {
            continue; // the original is here
        }
        out.push((format!("{id}.i{}", out.len() + 2), x));
    }
    if out.len() > 2000 {
        return Err("at most 2000 copies".into());
    }
    if out.is_empty() {
        return Err("every point is where the original already is, so there is nothing to copy; give other points or 'from'".into());
    }
    Ok(out)
}

/// The datum plane modes on faces, curves and lines (decisions/0042), before `offset`.
fn datum_plane(st: &State, p: &P) -> R<Frame> {
    use crate::datum::*;
    let a = p.num("angle")?;
    let at = |what: &str| -> R<Option<DVec3>> { if p.has("at") { st.point(&p.raw("at")).map(Some).map_err(|e| format!("{what}: {e}")) } else { Ok(None) } };
    if p.has("tangent") {
        let (q, n, along) = on_face(st, &p.raw("tangent"), at("at")?, a, "tangent")?;
        return Ok(match along {
            Some(g) => Frame::from_zx(q, n, g),
            None => Frame::from_normal(q, n),
        });
    }
    if p.has("normal_to") {
        let c = curve_of(st, &p.raw("normal_to"), "normal_to")?;
        let t = curve_t(st, p.cx.scope, &c, &p.raw("at"), "a plane normal to a curve")?;
        let f = normal_plane(&c, t);
        return Ok(Xf::rotate(f.o, f.z, a).frame_xf(&f));
    }
    let (o, d) = st.axis(&p.raw("line")).map_err(|e| format!("line: {e}"))?;
    let q = at("at")?.ok_or("a plane through a line needs a point 'at' off the line; to turn a plane about a line use base, axis and angle")?;
    let n = d.cross(q - o);
    if n.length() < 1e-9 * (1.0 + (q - o).length()) {
        return Err("the point 'at' lies on the line, so the plane is not fixed; give a point off the line, or base, axis and angle".into());
    }
    let f = Frame::from_zx(o + d * (q - o).dot(d), n, d);
    Ok(Xf::rotate(f.o, d, a).frame_xf(&f))
}

/// Centre of mass of faces (by area) or of a body (by volume).
fn center_of(st: &State, v: &Value) -> R<DVec3> {
    if let Some(s) = v.as_str().filter(|s| s.contains('/')) {
        if let Ok(b) = st.bodies_of(&json!(s)) {
            return Ok(st.bodies[b[0]].shape.props().com);
        }
    }
    let l = st.faces(v).map_err(|e| format!("center_of: {e}; give faces or a body such as f1/1"))?;
    let (mut a, mut c) = (0.0, DVec3::ZERO);
    for x in l {
        let f = &st.topo(x.body).faces[x.idx];
        a += f.area;
        c += f.center * f.area;
    }
    if a < 1e-12 {
        return Err("center_of: the faces have no area".into());
    }
    Ok(c / a)
}

/// A path as one polyline from its start to its end, densely sampled, for placing copies along it.
pub(crate) fn path_polyline(st: &State, v: &Value) -> R<(Vec<DVec3>, Option<DVec3>)> {
    let dense = |c: &Curve| -> Vec<[f64; 2]> {
        let arc = |c: [f64; 2], r: f64, a0: f64, a1: f64| -> Vec<[f64; 2]> {
            let n = (((a1 - a0).abs() / 0.5f64.to_radians()).ceil() as usize).max(2);
            (0..=n).map(|i| a0 + (a1 - a0) * i as f64 / n as f64).map(|t| [c[0] + r * t.cos(), c[1] + r * t.sin()]).collect()
        };
        match c {
            Curve::Circle { c, r } => arc(*c, *r, 0.0, std::f64::consts::TAU),
            Curve::Arc { c, r, a0, a1 } => arc(*c, *r, *a0, *a1),
            c => c.sample(),
        }
    };
    let mut parts: Vec<Vec<DVec3>> = vec![];
    let mut normal = None;
    let from_sketch = |k: &SketchOut, ids: Option<Vec<String>>| -> Vec<Vec<DVec3>> {
        k.solved.curves().into_iter().filter(|(n, _)| ids.as_ref().is_none_or(|i| i.contains(n))).map(|(_, c)| dense(&c).into_iter().map(|q| k.frame.at(q[0], q[1])).collect()).collect()
    };
    let sk_list: Option<(&str, Vec<String>)> = v.as_array().and_then(|a| {
        let l: Vec<(&str, &str)> = a.iter().filter_map(|x| x.as_str()).filter_map(|s| s.split_once('.')).filter(|(f, _)| st.sketches.contains_key(st.fid(f))).collect();
        (!l.is_empty() && l.len() == a.len()).then(|| (l[0].0, l.iter().map(|x| x.1.to_string()).collect()))
    });
    if let Some(k) = v.as_str().and_then(|s| st.sketches.get(st.fid(s))) {
        parts = from_sketch(k, None);
        normal = Some(k.frame.z);
    } else if let Some((s, ids)) = sk_list {
        let k = st.sketch(s)?;
        parts = from_sketch(k, Some(ids));
        normal = Some(k.frame.z);
    } else {
        let l = st.edges(v).map_err(|e| format!("path: {e}"))?;
        for a in l {
            let m = st.bodies[a.body].shape.mesh(0.01, 0.05)?;
            let (i0, i1) = (m.edge_start[a.idx] as usize, m.edge_start[a.idx + 1] as usize);
            let pl: Vec<DVec3> = m.epos[i0..i1].iter().map(|q| DVec3::new(q[0] as f64, q[1] as f64, q[2] as f64)).collect();
            if pl.len() >= 2 {
                parts.push(pl);
            }
        }
    }
    parts.retain(|x| x.len() >= 2);
    if parts.is_empty() {
        return Err("the path has no curves; give edges, a sketch with one chain of curves, or sketch curves such as [\"f4.e1\"]".into());
    }
    // join the pieces end to end, starting from a free end
    let tol = 1e-3;
    let near = |a: DVec3, b: DVec3| a.distance(b) < tol;
    let free = |i: usize, at_start: bool| {
        let q = if at_start { parts[i][0] } else { *parts[i].last().unwrap() };
        !(0..parts.len()).any(|j| j != i && (near(parts[j][0], q) || near(*parts[j].last().unwrap(), q)))
    };
    let first = (0..parts.len()).find(|i| free(*i, true)).map(|i| (i, false)).or_else(|| (0..parts.len()).find(|i| free(*i, false)).map(|i| (i, true))).unwrap_or((0, false));
    let mut used = vec![false; parts.len()];
    used[first.0] = true;
    let mut line = parts[first.0].clone();
    if first.1 {
        line.reverse();
    }
    loop {
        let end = *line.last().unwrap();
        let Some((j, rev)) = (0..parts.len()).filter(|j| !used[*j]).find_map(|j| {
            if near(parts[j][0], end) {
                Some((j, false))
            } else if near(*parts[j].last().unwrap(), end) {
                Some((j, true))
            } else {
                None
            }
        }) else {
            break;
        };
        used[j] = true;
        let mut q = parts[j].clone();
        if rev {
            q.reverse();
        }
        line.extend(q.into_iter().skip(1));
    }
    if used.iter().any(|u| !u) {
        return Err(format!("the path must be one connected chain of curves; {} of its {} pieces do not join the rest", used.iter().filter(|u| !**u).count(), parts.len()));
    }
    line.dedup_by(|a, b| a.distance(*b) < 1e-9);
    Ok((line, normal))
}

/// Copies of `pattern_path`: along the path from its start, moved, and turned with its tangent unless align is fixed (decisions/0030).
fn path_copies(st: &State, p: &P, id: &str) -> R<Vec<(String, Xf)>> {
    let (mut line, normal) = path_polyline(st, &p.raw("path"))?;
    if p.flag("reverse") {
        line.reverse();
    }
    let mut acc = vec![0.0];
    for w in line.windows(2) {
        acc.push(acc.last().unwrap() + w[0].distance(w[1]));
    }
    let len = *acc.last().unwrap();
    if len < 1e-6 {
        return Err("the path has no length".into());
    }
    let closed = line[0].distance(*line.last().unwrap()) < 1e-3;
    let at = |s: f64| -> DVec3 {
        let s = s.clamp(0.0, len);
        let i = acc.partition_point(|a| *a <= s).clamp(1, acc.len() - 1);
        let (a, b) = (acc[i - 1], acc[i]);
        let t = if b - a > 1e-15 { (s - a) / (b - a) } else { 0.0 };
        line[i - 1].lerp(line[i], t)
    };
    // tangents at the samples: central differences, exact on evenly sampled arcs; one-sided of second order at open ends
    let m = line.len();
    let tans: Vec<DVec3> = (0..m)
        .map(|i| {
            let d = match i {
                _ if closed && (i == 0 || i == m - 1) => line[1] - line[m - 2],
                0 if m > 2 => line[1] * 4.0 - line[0] * 3.0 - line[2],
                0 => line[1] - line[0],
                _ if i == m - 1 && m > 2 => line[m - 1] * 3.0 - line[m - 2] * 4.0 + line[m - 3],
                _ if i == m - 1 => line[m - 1] - line[m - 2],
                _ => line[i + 1] - line[i - 1],
            };
            d.normalize_or_zero()
        })
        .collect();
    let tangent = |s: f64| -> DVec3 {
        let s = s.clamp(0.0, len);
        let i = acc.partition_point(|a| *a <= s).clamp(1, acc.len() - 1);
        let (a, b) = (acc[i - 1], acc[i]);
        let t = if b - a > 1e-15 { (s - a) / (b - a) } else { 0.0 };
        tans[i - 1].lerp(tans[i], t).normalize_or_zero()
    };
    let n = p.int("count")?;
    if n < 2 {
        return Err("'count' must be at least 2: the original and one copy".into());
    }
    let fill = p.flag("fill") || !p.has("spacing");
    let step = if fill {
        if closed { len / n as f64 } else { len / (n - 1) as f64 }
    } else {
        p.pos("spacing")?
    };
    if !closed && step * (n - 1) as f64 > len + 1e-6 {
        return Err(format!(
            "the copies run past the end of the path: {} copies {} apart need {}, the path is {} long; try spacing = {}, or fill: true",
            n - 1,
            fmt_mm(step),
            fmt_mm(step * (n - 1) as f64),
            fmt_mm(len),
            fmt_mm(len / (n - 1) as f64)
        ));
    }
    let tangent_align = p.str("align") != "fixed";
    let (p0, t0) = (at(0.0), tangent(0.0));
    let side = normal.unwrap_or_else(|| t0.any_orthonormal_vector());
    let mut out = vec![];
    for i in 1..n {
        let s = if closed { (step * i as f64).rem_euclid(len) } else { step * i as f64 };
        let q = at(s);
        let x = if tangent_align { Xf::translate(q - p0).mul(&turn(p0, t0, tangent(s), side)) } else { Xf::translate(q - p0) };
        out.push((format!("{id}.i{}", i + 1), x));
    }
    Ok(out)
}

fn path_of(st: &State, v: &Value) -> R<Shape> {
    let only = |k: &SketchOut, ids: Option<Vec<String>>| -> R<Shape> {
        let c: Vec<(String, Curve)> = k.solved.curves().into_iter().filter(|(n, _)| ids.as_ref().is_none_or(|i| i.contains(n))).collect();
        let w = Shape::wires(&k.frame, &c)?;
        match w.wire_count() {
            1 => w.wire(0),
            n => Err(format!("the path must be one connected chain of curves, the sketch has {n}")),
        }
    };
    if let Some(s) = v.as_str() {
        if let Some(k) = st.sketches.get(st.fid(s)) {
            return only(k, None);
        }
    }
    if let Some(a) = v.as_array() {
        let sk: Vec<(&str, &str)> = a.iter().filter_map(|x| x.as_str()).filter_map(|s| s.split_once('.')).filter(|(f, _)| st.sketches.contains_key(st.fid(f))).collect();
        if !sk.is_empty() && sk.len() == a.len() {
            return only(st.sketch(sk[0].0)?, Some(sk.iter().map(|x| x.1.to_string()).collect()));
        }
    }
    let l = st.edges(v).map_err(|e| format!("path: {e}"))?;
    Shape::wire_from_edges(&l.iter().map(|a| (st.bodies[a.body].shape.clone(), a.idx)).collect::<Vec<_>>())
}

/// The largest size below `want` for which `ok` holds, by halving; None when even a tiny one fails.
/// Used to turn "the fillet failed" into "try r = 2.9".
pub fn largest_that_works(want: f64, ok: impl Fn(f64) -> bool) -> Option<f64> {
    let tiny = want * 0.02;
    if !ok(tiny) {
        return None;
    }
    let (mut lo, mut hi) = (tiny, want);
    for _ in 0..9 {
        let mid = (lo + hi) / 2.0;
        if ok(mid) {
            lo = mid;
        } else {
            hi = mid;
        }
        if hi - lo < want * 0.01 {
            break;
        }
    }
    // a little below the edge, rounded to a number people type
    let step = if lo >= 10.0 { 0.5 } else if lo >= 1.0 { 0.1 } else { 0.01 };
    let x = ((lo * 0.98) / step).floor() * step;
    (x > 0.0).then_some(x)
}

pub fn fmt_mm(x: f64) -> String {
    let s = format!("{x:.2}");
    s.trim_end_matches('0').trim_end_matches('.').to_string()
}

/// The sketch and the bend plan of a sheet metal feature.
fn sheet_plan(st: &State, p: &P) -> R<(Arc<SketchOut>, crate::sheet::Plan)> {
    let k = st.sketch(p.raw("profile").as_str().ok_or("the profile is a sketch")?)?.clone();
    let t = p.num("t")?;
    let plan = crate::sheet::from_sketch(&k, t, p.opt("r")?.unwrap_or(t), p.opt("k")?.unwrap_or(0.44), p.flag("flip"))?;
    Ok((k, plan))
}

pub struct FlangeAt {
    /// x out of the end face, y along the normal of the face the flange bends to, z along the edge, o at one end
    pub frame: Frame,
    /// the sheet's thickness: the end face's width across the edge
    pub t: f64,
    /// index of the end face
    pub end: usize,
    /// index of the face the flange bends to
    pub side: usize,
}

/// Where a flange on edge e stands: the edge must be straight and lie between a flat face of the sheet and its
/// narrow flat end face, at a right angle.
pub fn flange_frame(t: &tenon_kernel::Topology, e: usize) -> R<FlangeAt> {
    let ed = &t.edges[e];
    if ed.kind != "line" || ed.faces.len() != 2 {
        return Err(format!("{}: a flange needs a straight edge between two faces", ed.name));
    }
    let (f0, f1) = (ed.faces[0], ed.faces[1]);
    let w = |f: usize| t.faces[f].area / ed.length.max(1e-12);
    let (end, side) = if w(f0) <= w(f1) { (f0, f1) } else { (f1, f0) };
    let (fe, fs) = (&t.faces[end], &t.faces[side]);
    if fe.kind != "plane" || fs.kind != "plane" || fe.normal.dot(fs.normal).abs() > 1e-6 {
        return Err(format!("{}: a flange needs an edge where a flat face of the sheet meets its flat end at a right angle", ed.name));
    }
    let th = w(end);
    if th >= ed.length {
        return Err(format!("{}: this edge runs across the thickness of the sheet; pick a long edge of the end face", ed.name));
    }
    let (x, y) = (fe.normal, fs.normal);
    let z = x.cross(y);
    let o = if (ed.end - ed.start).dot(z) > 0.0 { ed.start } else { ed.end };
    Ok(FlangeAt { frame: Frame { o, x, y, z }, t: th, end, side })
}

/// The centre line of a pipe: straight runs joined by arcs of radius r, built piece by piece in the plane of each piece.
pub fn pipe_path(pts: &[DVec3], r: f64) -> R<Shape> {
    let pts: Vec<DVec3> = pts.iter().enumerate().filter(|(i, q)| *i == 0 || (**q - pts[i - 1]).length() > 1e-6).map(|x| *x.1).collect();
    if pts.len() < 2 {
        return Err("a pipe needs at least two different points".into());
    }
    let n = pts.len();
    let u: Vec<DVec3> = (0..n - 1).map(|i| (pts[i + 1] - pts[i]).normalize()).collect();
    // how much each corner takes from the runs on both sides
    let mut back = vec![0.0; n];
    for j in 1..n - 1 {
        let th = u[j - 1].angle_between(u[j]);
        if th > std::f64::consts::PI - 1e-3 {
            return Err(format!("the pipe turns back on itself at point {}", j + 1));
        }
        back[j] = r * (th / 2.0).tan();
    }
    for i in 0..n - 1 {
        let l = (pts[i + 1] - pts[i]).length();
        if back[i] + back[i + 1] > l + 1e-9 {
            return Err(format!("the run from point {} to point {} is {} long, too short for bends of radius {} at its ends: they take {}; move the points apart or make r smaller", i + 1, i + 2, fmt_mm(l), fmt_mm(r), fmt_mm(back[i] + back[i + 1])));
        }
    }
    let any_perp = |v: DVec3| if v.x.abs() < 0.9 { v.cross(DVec3::X).normalize() } else { v.cross(DVec3::Y).normalize() };
    let mut pieces: Vec<Shape> = vec![];
    for i in 0..n - 1 {
        let a = pts[i] + u[i] * back[i];
        let b = pts[i + 1] - u[i] * back[i + 1];
        let l = (b - a).length();
        if l > 1e-6 {
            let y = any_perp(u[i]);
            let fr = Frame { o: a, x: u[i], y, z: u[i].cross(y) };
            pieces.push(Shape::wires(&fr, &[(format!("run{}", i + 1), Curve::Line { a: [0., 0.], b: [l, 0.] })])?);
        }
        if i + 1 < n - 1 && back[i + 1] > 1e-9 {
            let (v, w) = (u[i], u[i + 1]);
            let th = v.angle_between(w);
            let side = (w - v * v.dot(w)).normalize();
            let c = b + side * r;
            let fr = Frame { o: c, x: -side, y: v, z: (-side).cross(v) };
            pieces.push(Shape::wires(&fr, &[(format!("bend{}", i + 1), Curve::Arc { c: [0., 0.], r, a0: 0.0, a1: th })])?);
        }
    }
    Shape::wire_from_edges(&pieces.iter().map(|s| (s.clone(), 0)).collect::<Vec<_>>())
}
