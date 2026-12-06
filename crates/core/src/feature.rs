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
        let d = self
            .spec
            .params
            .iter()
            .find(|q| q.name == k)
            .map_or("", |q| q.default);
        if d.is_empty() {
            Value::Null
        } else {
            serde_json::from_str(d).unwrap_or(Value::Null)
        }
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
            _ => st
                .bodies
                .iter()
                .any(|b| b.solid() && !b.reference)
                .then_some(BoolOp::Join),
        }
    }
}

pub fn nums3(scope: &Scope, v: &Value) -> R<DVec3> {
    let a = v
        .as_array()
        .filter(|a| a.len() == 3)
        .ok_or("must be [x, y, z]")?;
    Ok(DVec3::new(
        scope.num(&a[0])?,
        scope.num(&a[1])?,
        scope.num(&a[2])?,
    ))
}

/// Points and directions inside references may be given by expressions: {"origin": [0, 0, "height"], "normal": "Z"}.
pub fn resolve(scope: &Scope, v: &Value) -> Value {
    match v {
        Value::Array(a) => {
            if (2..=3).contains(&a.len())
                && a.iter().any(|x| x.is_number())
                && a.iter().any(|x| x.is_string())
            {
                if let Ok(n) = a.iter().map(|x| scope.num(x)).collect::<R<Vec<f64>>>() {
                    return json!(n);
                }
            }
            Value::Array(a.iter().map(|x| resolve(scope, x)).collect())
        }
        Value::Object(o) => Value::Object(
            o.iter()
                .map(|(k, x)| (k.clone(), resolve(scope, x)))
                .collect(),
        ),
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
    m.idx
        .chunks(3)
        .map(|t| (v(t[0]), v(t[1]), v(t[2])))
        .max_by(|a, b| {
            (a.1 - a.0)
                .cross(a.2 - a.0)
                .length()
                .total_cmp(&(b.1 - b.0).cross(b.2 - b.0).length())
        })
        .map_or(c, |t| (t.0 + t.1 + t.2) / 3.0)
}

fn pick_regions(k: &SketchOut, sel: &Value, scope: &Scope) -> R<Vec<usize>> {
    let (_, regs) = k.regions()?;
    if regs.is_empty() {
        let open = if k.solved.curves().is_empty() {
            "the sketch has no curves"
        } else {
            "the sketch has no closed region: check that the curves meet at their ends"
        };
        return Err(open.into());
    }
    let hit = |p: [f64; 2]| -> R<usize> {
        // smallest region whose outline contains the point
        let inside = |i: usize| -> bool {
            let mut odd = false;
            let names = &regs[i].loops;
            for (_, c) in k
                .solved
                .curves()
                .iter()
                .filter(|(n, _)| names.iter().any(|l| l.contains(n)))
            {
                for w in c.sample().windows(2) {
                    let (a, b) = (w[0], w[1]);
                    if (a[1] > p[1]) != (b[1] > p[1])
                        && p[0] < (b[0] - a[0]) * (p[1] - a[1]) / (b[1] - a[1]) + a[0]
                    {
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
            if Shape::distance(
                &shape.face(i)?,
                tenon_kernel::Kind::Body,
                0,
                &probe,
                tenon_kernel::Kind::Body,
                0,
            )
            .is_ok_and(|d| d.0 < 1e-6)
            {
                return Ok(i);
            }
        }
        (0..regs.len())
            .filter(|i| inside(*i))
            .min_by(|a, b| regs[*a].area.total_cmp(&regs[*b].area))
            .ok_or_else(|| format!("no closed region contains the point [{}, {}]", p[0], p[1]))
    };
    let xy = |v: &Value| -> R<[f64; 2]> {
        let a = v
            .as_array()
            .filter(|a| a.len() == 2)
            .ok_or("a region point must be [x, y]")?;
        Ok([scope.num(&a[0])?, scope.num(&a[1])?])
    };
    let one = |v: &Value| -> R<Vec<usize>> {
        if let Some(i) = v.as_u64() {
            return if (i as usize) < regs.len() {
                Ok(vec![i as usize])
            } else {
                Err(format!(
                    "the sketch has {} region(s), there is no number {i}",
                    regs.len()
                ))
            };
        }
        if let Some(b) = v["bounded_by"].as_array() {
            let mut want: Vec<&str> = b.iter().filter_map(|x| x.as_str()).collect();
            want.sort();
            let m: Vec<usize> = (0..regs.len())
                .filter(|i| {
                    regs[*i]
                        .loops
                        .first()
                        .is_some_and(|l| l.iter().map(|s| s.as_str()).eq(want.iter().copied()))
                })
                .collect();
            return match (m.len(), v["at"].is_array()) {
                (1, _) => Ok(m),
                (n, true) => {
                    let p = xy(&v["at"])?;
                    if n == 0 {
                        return hit(p).map(|i| vec![i]);
                    }
                    let d = |i: &usize| (regs[*i].point[0] - p[0]).hypot(regs[*i].point[1] - p[1]);
                    Ok(m.into_iter()
                        .min_by(|a, b| d(a).total_cmp(&d(b)))
                        .into_iter()
                        .collect())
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
        Value::Null => (0..regs.len())
            .filter(|i| regs[*i].depth % 2 == 0)
            .collect(),
        Value::String(s) if s == "outer" => (0..regs.len())
            .filter(|i| regs[*i].depth % 2 == 0)
            .collect::<Vec<_>>(),
        Value::String(s) if s == "all" => (0..regs.len()).collect(),
        Value::Array(a)
            if a.len() == 2
                && a.iter().all(|x| x.is_number() || x.is_string())
                && !a
                    .iter()
                    .all(|x| x.as_u64().is_some_and(|i| (i as usize) < regs.len()) && false) =>
        {
            one(sel)?
        }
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
        if st.sketches.contains_key(st.fid(s))
            || v["sketch"].is_string()
            || (!s.contains('.') && !s.contains('('))
        {
            let k = st.sketch(s)?;
            let sel = if v["regions"].is_null() {
                regions
            } else {
                &v["regions"]
            };
            let idx = pick_regions(k, sel, scope)?;
            let (shape, regs) = k.regions()?;
            let faces = idx.iter().map(|i| shape.face(*i)).collect::<R<Vec<_>>>()?;
            let pts = idx
                .iter()
                .map(|i| k.frame.at(regs[*i].point[0], regs[*i].point[1]))
                .collect();
            return Ok(Profile {
                shape: Shape::compound(&faces)?.merge_faces()?,
                normal: k.frame.z,
                pts,
            });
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
    Ok(Profile {
        shape: if parts.len() == 1 {
            parts.pop().unwrap()
        } else {
            Shape::compound(&parts)?
        },
        normal: normal.unwrap(),
        pts,
    })
}

fn overlap(a: &Shape, b: &Shape, gap: f64) -> bool {
    let (p, q) = (a.props(), b.props());
    p.min.cmple(q.max + gap).all() && q.min.cmple(p.max + gap).all()
}

fn face_names(s: &Shape) -> std::collections::HashSet<String> {
    s.topo()
        .faces
        .iter()
        .map(|f| f.name.split('#').next().unwrap_or("").to_string())
        .collect()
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
                st.bodies.push(Body {
                    id: format!("{id}/{n}"),
                    name: format!("{name}.{}", k + 2),
                    shape: s,
                    by: id.into(),
                    mesh: false,
                    reference: false,
                    surface: false,
                });
            }
        }
    }
    Ok(())
}

/// Adds tool shapes to the model: as new bodies, or joined with, cut from, intersected with existing ones.
fn apply(
    st: &mut State,
    id: &str,
    tools: Vec<Shape>,
    op: Option<BoolOp>,
    targets: &Value,
    warn: &mut Vec<String>,
) -> R<()> {
    if tools.is_empty() {
        return Err("the feature makes no solid".into());
    }
    let Some(op) = op else {
        let one = if tools.len() == 1 {
            tools[0].clone()
        } else {
            Shape::boolean(BoolOp::Join, &tools[..1], &tools[1..], true)?
        };
        st.tools.insert(
            id.into(),
            Tool {
                shapes: tools,
                op: None,
            },
        );
        if add_bodies(st, id, &one, None)? == 0 {
            return Err("the feature makes no solid".into());
        }
        return Ok(());
    };
    let explicit = !targets.is_null() && targets.as_str() != Some("all");
    let mut cand: Vec<usize> = st.bodies_of(targets)?;
    if let Some(m) = cand
        .iter()
        .find(|i| st.bodies[**i].mesh)
        .filter(|_| explicit)
    {
        return Err(format!(
            "'{}' is a mesh body and cannot be modelled",
            st.bodies[*m].name
        ));
    }
    if let Some(m) = cand
        .iter()
        .find(|i| st.bodies[**i].surface)
        .filter(|_| explicit)
    {
        return Err(format!(
            "'{}' is a surface: thicken it or stitch it into a solid first",
            st.bodies[*m].name
        ));
    }
    if let Some(m) = cand
        .iter()
        .find(|i| st.bodies[**i].reference)
        .filter(|_| explicit)
    {
        return Err(format!("'{}' is a reference copied from the assembly: change the part it comes from, or make a body of your own", st.bodies[*m].name));
    }
    cand.retain(|i| st.bodies[*i].solid() && !st.bodies[*i].reference);
    if cand.is_empty() {
        return Err(match op {
            BoolOp::Join => "there is no body to join: use op \"new\"".into(),
            _ => "there is no body to change".into(),
        });
    }
    let touching: Vec<usize> = cand
        .iter()
        .copied()
        .filter(|i| tools.iter().any(|t| overlap(&st.bodies[*i].shape, t, 1e-4)))
        .collect();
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
                    .filter_map(|k| {
                        solids[k]
                            .as_ref()
                            .map(|s| (k, face_names(s).intersection(&mine).count()))
                    })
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
            let tg = if op == BoolOp::Intersect || explicit {
                cand
            } else {
                touching
            };
            let mut changed = false;
            let mut work: Vec<(usize, Shape)> = vec![];
            for i in tg {
                let s = &st.bodies[i].shape;
                let v0 = s.props().volume;
                let r = if op == BoolOp::Cut {
                    Shape::boolean(op, &[s.clone()], &tools, false)?
                } else {
                    let t = if tools.len() == 1 {
                        tools[0].clone()
                    } else {
                        Shape::boolean(BoolOp::Join, &tools[..1], &tools[1..], true)?
                    };
                    Shape::boolean(op, &[s.clone()], &[t], false)?
                }
                .with_names(id);
                if (r.props().volume - v0).abs() > v0.abs() * 1e-9 + 1e-9 {
                    changed = true;
                    work.push((i, r));
                }
            }
            if !changed {
                return Err(if op == BoolOp::Cut {
                    "the cut removes nothing: the tool does not reach any body. Check the direction ('reverse') and the plane, and whether the same cut was already made".into()
                } else {
                    "the intersection changes nothing".into()
                });
            }
            work.sort_by_key(|x| std::cmp::Reverse(x.0));
            for (i, r) in work {
                if r.solid_count() == 0 {
                    warn.push(format!(
                        "body '{}' was removed completely",
                        st.bodies[i].name
                    ));
                }
                replace_body(st, i, &r, id)?;
            }
        }
    }
    st.tools.insert(
        id.into(),
        Tool {
            shapes: tools,
            op: Some(op),
        },
    );
    Ok(())
}

/// Nominal, clearance (close, normal, loose), tap drill, counterbore diameter and depth, countersink diameter.
const SCREWS: [(&str, [f64; 8]); 11] = [
    ("M2", [2., 2.2, 2.4, 2.6, 1.6, 4.3, 2.3, 4.4]),
    ("M2.5", [2.5, 2.7, 2.9, 3.1, 2.05, 5., 2.9, 5.5]),
    ("M3", [3., 3.2, 3.4, 3.6, 2.5, 6.5, 3.4, 6.72]),
    ("M4", [4., 4.3, 4.5, 4.8, 3.3, 8., 4.4, 8.96]),
    ("M5", [5., 5.3, 5.5, 5.8, 4.2, 10., 5.4, 11.2]),
    ("M6", [6., 6.4, 6.6, 7., 5., 11., 6.4, 13.44]),
    ("M8", [8., 8.4, 9., 10., 6.8, 15., 8.6, 17.92]),
    ("M10", [10., 10.5, 11., 12., 8.5, 18., 10.6, 22.4]),
    ("M12", [12., 13., 13.5, 14.5, 10.2, 20., 12.6, 26.88]),
    ("M16", [16., 17., 17.5, 18.5, 14., 26., 16.6, 33.6]),
    ("M20", [20., 21., 22., 24., 17.5, 33., 20.6, 40.32]),
];
/// The thread that a ring between these two diameters belongs to.
pub fn thread_between(inner: f64, outer: f64) -> Option<&'static str> {
    SCREWS
        .iter()
        .find(|s| (s.1[0] - outer).abs() < 0.02 * outer && (0.76..0.9).contains(&(inner / outer)))
        .map(|s| s.0)
}
pub fn screw(n: &str) -> Option<[f64; 8]> {
    let n = n.trim().to_ascii_uppercase();
    let n = n.split(['X', '-', ' ']).next().unwrap_or("").to_string();
    SCREWS.iter().find(|s| s.0 == n).map(|s| s.1)
}

fn far(st: &State, o: DVec3) -> f64 {
    let (lo, hi) = st.bounds();
    ((hi - lo).length() + (o - (lo + hi) / 2.0).length()) * 1.5 + 10.0
}

/// Geometry of the model projected into a sketch plane.
pub fn external(st: &State, fr: &Frame, v: &Value) -> R<Curve> {
    if let Some(s) = v.as_str().or(v["ref"].as_str()) {
        // geometry of another sketch
        if let Some((a, e)) = s.split_once('.') {
            if let Some(k) = st.sketches.get(st.fid(a)) {
                if let Some(en) = k.solved.ent(e) {
                    if let Some(Curve::Line { a, b }) = en.curves.first() {
                        let (x, y) = (
                            fr.to2d(k.frame.at(a[0], a[1])),
                            fr.to2d(k.frame.at(b[0], b[1])),
                        );
                        return Ok(Curve::Line {
                            a: [x.0, x.1],
                            b: [y.0, y.1],
                        });
                    }
                    if k.frame.z.dot(fr.z).abs() > 0.9999 {
                        if let Some(Curve::Circle { c, r }) = en.curves.first() {
                            let x = fr.to2d(k.frame.at(c[0], c[1]));
                            return Ok(Curve::Circle {
                                c: [x.0, x.1],
                                r: *r,
                            });
                        }
                    }
                }
                let q = st.point(v)?;
                let x = fr.to2d(q);
                return Ok(Curve::Line {
                    a: [x.0, x.1],
                    b: [x.0, x.1],
                });
            }
        }
        if kind_of(s) == "vertex" {
            let x = fr.to2d(st.vertex(s, v.get("at").and_then(vec3))?);
            return Ok(Curve::Line {
                a: [x.0, x.1],
                b: [x.0, x.1],
            });
        }
    }
    let a = st.edges(v)?[0];
    st.bodies[a.body].shape.project_edge(a.idx, fr)
}

/// Plane of a sketch feature.
pub fn sketch_frame(st: &State, p: &Map<String, Value>, scope: &Scope) -> R<Frame> {
    let fr = st.plane(&resolve(scope, p.get("plane").unwrap_or(&Value::Null)))?;
    let o = p
        .get("offset")
        .filter(|v| !v.is_null())
        .map_or(Ok(0.0), |v| scope.num(v))
        .map_err(|e| format!("offset: {e}"))?;
    Ok(fr.offset(o))
}

/// Runs a feature. Returns warnings.
pub fn run(st: &mut State, f: &Feature, cx: &Ctx) -> R<Vec<String>> {
    let spec = spec::spec(&f.ty).ok_or_else(|| format!("unknown feature type '{}'", f.ty))?;
    for q in spec.params.iter().filter(|q| q.required) {
        if f.p.get(q.name).is_none_or(|v| v.is_null()) {
            return Err(format!("'{}' is missing: {}", q.name, q.doc));
        }
    }
    let fp: Map<String, Value> =
        f.p.iter()
            .map(|(k, v)| {
                (
                    k.clone(),
                    if k == "args" {
                        v.clone()
                    } else {
                        resolve(cx.scope, v)
                    },
                )
            })
            .collect();
    let p = P { spec, p: &fp, cx };
    let id = f.id.as_str();
    let mut warn = vec![];
    let targets = p.raw("targets");
    match f.ty.as_str() {
        "sketch" => {
            let fr = sketch_frame(st, &fp, cx.scope)?;
            let ext = |v: &Value| external(st, &fr, v);
            let solved = sketch::solve(&f.ents, &f.cons, cx.scope, &ext, None);
            let errs = solved.errors.clone();
            st.sketches.insert(
                id.into(),
                Arc::new(SketchOut {
                    frame: fr,
                    solved,
                    regions: OnceLock::new(),
                }),
            );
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
                below |= st
                    .bodies
                    .iter()
                    .any(|b| b.shape.contains(*q + n * (start - 1e-3)));
                above |= st
                    .bodies
                    .iter()
                    .any(|b| b.shape.contains(*q + n * (start + 1e-3)));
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
            let mut sign = if op == Some(BoolOp::Cut) && below && !above {
                -1.0
            } else {
                1.0
            };
            if rev {
                sign = -sign;
            }
            let l = far(st, pr.pts[0]);
            let tools = match ext.as_str() {
                "blind" => {
                    let d = p.num("distance")?;
                    let t = shift(start)?.prism(n * d * sign, taper, id)?;
                    let hits = |t: &Shape| {
                        st.bodies.iter().any(|b| {
                            b.solid()
                                && overlap(&b.shape, t, -1e-6)
                                && Shape::boolean(
                                    BoolOp::Intersect,
                                    &[b.shape.clone()],
                                    &[t.clone()],
                                    false,
                                )
                                .is_ok_and(|x| x.props().volume > 1e-9)
                        })
                    };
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
                _ => {
                    let a = st.faces(&p.raw("to"))?[0];
                    let t = st.topo(a.body);
                    let dir = if (t.faces[a.idx].center - pr.pts[0]).dot(n) >= 0.0 {
                        n
                    } else {
                        -n
                    };
                    let long = shift(start)?.prism(dir * l, taper, id)?;
                    let cutter = st.bodies[a.body].shape.surface_of(a.idx, l * 4.0)?;
                    let pieces = long.split(&[cutter], &format!("{id}.end"))?.solids()?;
                    if pieces.len() < 2 {
                        return Err(format!(
                            "the extrusion does not reach face '{}'",
                            t.faces[a.idx].name
                        ));
                    }
                    let keep: Vec<Shape> = pieces
                        .into_iter()
                        .filter(|s| {
                            pr.pts
                                .iter()
                                .any(|q| s.contains(*q + n * start + dir * 1e-3))
                        })
                        .collect();
                    if keep.is_empty() {
                        return Err("the target face is at the start of the extrusion".into());
                    }
                    keep
                }
            };
            apply(st, id, tools, op, &targets, &mut warn)?;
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
            let l = l
                .as_array()
                .filter(|a| a.len() >= 2)
                .ok_or("'sections' needs at least two profiles")?;
            let sec = l
                .iter()
                .map(|v| profile(st, v, &Value::Null, cx.scope, id).map(|p| p.shape))
                .collect::<R<Vec<_>>>()?;
            let tool = Shape::loft(&sec, p.flag("ruled"), p.flag("closed"), id)?;
            apply(st, id, vec![tool], p.op(st), &targets, &mut warn)?;
        }
        "pipe" => {
            let pts = p.raw("points");
            let pts = pts
                .as_array()
                .ok_or("'points' must be a list of [x, y, z]")?
                .iter()
                .enumerate()
                .map(|(i, v)| nums3(cx.scope, v).map_err(|e| format!("point {}: {e}", i + 1)))
                .collect::<R<Vec<_>>>()?;
            let d = p.pos("d")?;
            let wall = p.num("wall")?;
            if wall < 0.0 || wall >= d / 2.0 {
                return Err(format!(
                    "the wall must be from 0 to less than half the diameter ({}), it is {}",
                    fmt_mm(d / 2.0),
                    fmt_mm(wall)
                ));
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
            let mut curves = vec![(
                "outer".to_string(),
                Curve::Circle {
                    c: [0., 0.],
                    r: d / 2.0,
                },
            )];
            if wall > 0.0 {
                curves.push((
                    "inner".to_string(),
                    Curve::Circle {
                        c: [0., 0.],
                        r: d / 2.0 - wall,
                    },
                ));
            }
            let (sh, regs) = Shape::regions(&fr, &curves)?;
            let i = regs
                .iter()
                .position(|g| g.depth == 0)
                .ok_or("the section of the pipe could not be made")?;
            let tool = sh.face(i)?.sweep(&path, 0, id)?;
            apply(st, id, vec![tool], p.op(st), &targets, &mut warn)?;
        }
        "coil" => {
            let (o, d) = st.axis(&p.raw("axis"))?;
            let at = p.vec("at")?;
            let fr =
                Frame::from_normal(o + d * (at - o).dot(d) + (at - o - d * (at - o).dot(d)), d);
            let (r, pitch, turns, s) = (
                p.pos("diameter")? / 2.0,
                p.pos("pitch")?,
                p.pos("turns")?,
                p.pos("size")?,
            );
            if turns > 200.0 {
                return Err("at most 200 turns".into());
            }
            let taper = p.num("taper")?;
            let spine = Shape::helix(&fr, r, pitch, turns, taper, p.flag("left"))?;
            let sf = Frame {
                o: fr.o + fr.x * r,
                x: fr.x,
                y: fr.z,
                z: fr.x.cross(fr.z),
            };
            let poly = |v: &[[f64; 2]]| -> Vec<(String, Curve)> {
                (0..v.len())
                    .map(|i| {
                        (
                            format!("s{}", i + 1),
                            Curve::Line {
                                a: v[i],
                                b: v[(i + 1) % v.len()],
                            },
                        )
                    })
                    .collect()
            };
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
            let mut f2 = Frame {
                o: fr.at3(at),
                ..fr
            };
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
            let fr = Frame {
                o: p.vec("at")?,
                ..Frame::XY
            };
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
                let a = at
                    .as_array()
                    .ok_or("'at' must be a list of [x, y] or a sketch")?;
                let list: Vec<Value> = if a.len() == 2 && !a[0].is_array() {
                    vec![at.clone()]
                } else {
                    a.clone()
                };
                for q in &list {
                    if q.as_array().is_some_and(|a| a.len() == 2) {
                        pts.push(fr.at(cx.scope.num(&q[0])?, cx.scope.num(&q[1])?));
                    } else {
                        pts.push(st.point(q)?);
                    }
                }
            }
            let sc = p.str("screw");
            let tb = if sc.is_empty() {
                None
            } else {
                Some(screw(&sc).ok_or_else(|| {
                    format!(
                        "unknown screw '{sc}'. Known: {}",
                        SCREWS.map(|s| s.0).join(", ")
                    )
                })?)
            };
            let d = match (p.opt("d")?, tb) {
                (Some(d), _) => d,
                (None, Some(t)) => {
                    t[match p.str("fit").as_str() {
                        "close" => 1,
                        "loose" => 3,
                        "tap" => 4,
                        _ => 2,
                    }]
                }
                _ => return Err("the hole needs 'd' or 'screw'".into()),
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
                    let hd = p
                        .opt("head_d")?
                        .or(tb.map(|t| t[5]))
                        .ok_or("a counterbore needs 'head_d'")?
                        / 2.0;
                    let hh = p
                        .opt("head_depth")?
                        .or(tb.map(|t| t[6]))
                        .ok_or("a counterbore needs 'head_depth'")?;
                    if hd <= r || hh <= 0.0 || hh >= dep {
                        return Err(
                            "the head must be wider than the hole and shallower than it is deep"
                                .into(),
                        );
                    }
                    v.extend([[hd, 0.], [hd, hh], [r, hh]]);
                    names.extend(["head", "seat", "wall"]);
                }
                "countersink" => {
                    let hd = p
                        .opt("head_d")?
                        .or(tb.map(|t| t[7]))
                        .ok_or("a countersink needs 'head_d'")?
                        / 2.0;
                    let a = p.pos("head_angle")?;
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
            v.push([r, dep]);
            let tip = p.num("tip")?;
            if depth.is_some() && tip > 1.0 && tip < 179.0 {
                v.push([0., dep + r / (tip / 2.0).to_radians().tan()]);
                names.extend(["tip", "axis"]);
            } else {
                v.push([0., dep]);
                names.extend(["bottom", "axis"]);
            }
            let mut tools = vec![];
            for (i, q) in pts.iter().enumerate() {
                let pf = Frame {
                    o: *q,
                    x: fr.x,
                    y: -fr.z,
                    z: fr.x.cross(-fr.z),
                };
                let cs: Vec<(String, Curve)> = (0..v.len())
                    .map(|k| {
                        (
                            names[k].to_string(),
                            Curve::Line {
                                a: v[k],
                                b: v[(k + 1) % v.len()],
                            },
                        )
                    })
                    .collect();
                let px = if pts.len() == 1 {
                    id.to_string()
                } else {
                    format!("{id}.h{}", i + 1)
                };
                tools.push(Shape::regions(&pf, &cs)?.0.revolve(*q, -fr.z, 360.0, &px)?);
            }
            apply(st, id, tools, Some(BoolOp::Cut), &targets, &mut warn)?;
        }
        "fillet" | "chamfer" => {
            let l = st.edges(&p.raw("edges"))?;
            for (b, es) in State::group(&l) {
                need_solid(st, b)?;
                let t = st.topo(b);
                let es: Vec<usize> = es
                    .into_iter()
                    .filter(|e| {
                        !matches!(t.edges[*e].kind.as_str(), "seam" | "degenerate")
                            && t.edges[*e].faces.len() == 2
                    })
                    .collect();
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
                    let (d, d2, ang) = (
                        p.pos("d")?,
                        p.opt("d2")?.unwrap_or(0.0),
                        p.opt("angle")?.unwrap_or(0.0),
                    );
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
                        return Err(format!(
                            "the result is not a valid solid ({e}): try a smaller size"
                        ));
                    }
                    replace_body(st, b, &h, id)?;
                } else {
                    replace_body(st, b, &r, id)?;
                }
            }
        }
        "shell" => {
            let t = p.pos("t")? * if p.flag("outside") { -1.0 } else { 1.0 };
            let g = if p.has("open") {
                State::group(&st.faces(&p.raw("open"))?)
            } else {
                st.bodies_of(&p.raw("body"))?
                    .into_iter()
                    .map(|b| (b, vec![]))
                    .collect()
            };
            if g.is_empty() {
                return Err("there is no body to hollow".into());
            }
            for (b, fs) in g {
                need_solid(st, b)?;
                let sh = &st.bodies[b].shape;
                let works = |x: f64| {
                    sh.shell(&fs, x * t.signum(), id)
                        .is_ok_and(|q| q.check().is_none())
                };
                let hint = |m: String| {
                    match largest_that_works(t.abs(), works) {
                    Some(x) => format!("{m}. A wall of {} mm does not fit; the thickest that works is about {} mm: try t = {}", t.abs(), fmt_mm(x), fmt_mm(x)),
                    None => m,
                }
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
            let i = (0..regs.len())
                .filter(|i| regs[*i].depth == 0)
                .max_by(|a, b| regs[*a].area.total_cmp(&regs[*b].area))
                .ok_or("the section of the sheet did not close")?;
            let w = p.num("width")?;
            let face = sh.face(i)?;
            let base = if p.flag("symmetric") {
                face.transform(&Xf::translate(k.frame.z * (-w / 2.0)))?
            } else {
                face
            };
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
                    let i = (0..regs.len())
                        .filter(|i| regs[*i].depth == 0)
                        .max_by(|a, b| regs[*a].area.total_cmp(&regs[*b].area))
                        .ok_or("the section of the flange did not close")?;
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
            let dir = if p.has("direction") {
                p.vec("direction")?.normalize_or_zero()
            } else {
                normal.ok_or("these curves lie on no sketch: give a direction")?
            };
            if dir.length_squared() < 0.5 {
                return Err("the direction is zero".into());
            }
            let d = p.num("distance")? * if p.flag("reverse") { -1.0 } else { 1.0 };
            let c = if p.flag("symmetric") {
                c.transform(&Xf::translate(dir * (-d / 2.0)))?
            } else {
                c
            };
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
            let l = l
                .as_array()
                .filter(|a| a.len() >= 2)
                .ok_or("'sections' needs at least two curves")?;
            let sec = l
                .iter()
                .map(|v| curves_of(st, v).map(|x| x.0))
                .collect::<R<Vec<_>>>()?;
            add_surface(
                st,
                id,
                &Shape::loft_surface(&sec, p.flag("ruled"), id)?,
                &f.name,
            );
        }
        "patch" => {
            let (c, _) = curves_of(st, &p.raw("boundary"))?;
            add_surface(st, id, &c.fill(id)?, &f.name);
        }
        "trim_surface" => {
            let b = match st.bodies_of(&p.raw("surface"))?[..] {
                [b] => b,
                _ => return Err("trim one surface at a time".into()),
            };
            if !st.bodies[b].surface {
                return Err(format!(
                    "'{}' is not a surface: to cut a solid use split",
                    st.bodies[b].name
                ));
            }
            let by = p.raw("by");
            let l = far(st, DVec3::ZERO) * 2.0;
            let tool = if let Ok(f) = st.plane(&by) {
                Shape::plane_face(&f, l)?
            } else if let Some(t) = by
                .as_str()
                .and_then(|x| st.body(x).ok())
                .filter(|t| *t != b)
            {
                st.bodies[t].shape.clone()
            } else {
                let fs = st.faces(&by).map_err(|e| format!("by: {e}"))?;
                let a = fs.first().ok_or("by: no face")?;
                st.bodies[a.body].shape.surface_of(a.idx, l)?
            };
            let keep = if p.has("keep") {
                Some(p.vec("keep")?)
            } else {
                None
            };
            let r = st.bodies[b].shape.trim(&tool, keep, p.flag("flip"), id)?;
            st.bodies[b].shape = r;
        }
        "extend_surface" => {
            let d = p.pos("distance")?;
            for (b, es) in State::group(&st.edges(&p.raw("edges"))?) {
                if !st.bodies[b].surface {
                    return Err(format!(
                        "'{}' is not a surface: offset a face of a solid instead",
                        st.bodies[b].name
                    ));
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
            let name = st.bodies[l[0]].name.clone();
            l.sort();
            for i in l.into_iter().rev() {
                st.bodies.remove(i);
            }
            if r.solid_count() > 0 {
                add_bodies(st, id, &r, Some(&name))?;
            } else {
                add_surface(st, id, &r, &name);
                if p.raw("solid").as_bool() != Some(false) {
                    warn.push("the surfaces do not close up, so the result is still a surface: patch the openings or thicken it".into());
                }
            }
        }
        "thicken" => {
            let mut tools = vec![];
            for (b, fs) in State::group(&st.faces(&p.raw("faces"))?) {
                tools.push(
                    st.bodies[b]
                        .shape
                        .thicken(&fs, p.num("t")?, p.flag("both"), id)?,
                );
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
            let r = Shape::boolean(
                op,
                &[st.bodies[t[0]].shape.clone()],
                &ts,
                op == BoolOp::Join,
            )?
            .with_names(id);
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
                    let f = plane
                        .as_ref()
                        .map_err(|_| "keeping one side needs a flat splitting plane")?;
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
            let s = if v.is_array() {
                nums3(cx.scope, &v)?
            } else {
                DVec3::splat(cx.scope.num(&v)?)
            };
            if s.min_element() <= 1e-9 {
                return Err("the factor must be positive".into());
            }
            for b in st.bodies_of(&p.raw("bodies"))? {
                st.bodies[b].shape = st.bodies[b].shape.transform(&Xf::scale(o, s))?;
            }
        }
        "mirror" | "pattern_linear" | "pattern_circular" => {
            let mut xs: Vec<(String, Xf)> = vec![];
            match f.ty.as_str() {
                "mirror" => {
                    let m = st.plane(&p.raw("plane"))?;
                    xs.push((format!("{id}.m"), Xf::mirror(m.o, m.z)));
                }
                "pattern_linear" => {
                    let d = st.dir(&p.raw("dir"))?;
                    let (n, s) = (p.int("count")?, p.num("spacing")?);
                    let (n2, s2) = (p.int("count2")?, p.num("spacing2")?);
                    let d2 = if n2 > 1 {
                        if p.has("dir2") {
                            st.dir(&p.raw("dir2"))?
                        } else {
                            return Err("a second count needs 'dir2'".into());
                        }
                    } else {
                        DVec3::ZERO
                    };
                    if n * n2 > 2000 {
                        return Err("at most 2000 copies".into());
                    }
                    let (c1, c2) = if p.flag("centered") {
                        ((n - 1) as f64 / 2.0, (n2 - 1) as f64 / 2.0)
                    } else {
                        (0.0, 0.0)
                    };
                    for j in 0..n2 {
                        for i in 0..n {
                            let t = d * (i as f64 - c1) * s + d2 * (j as f64 - c2) * s2;
                            if t.length() > 1e-9 {
                                xs.push((
                                    if n2 > 1 {
                                        format!("{id}.i{}_{}", i + 1, j + 1)
                                    } else {
                                        format!("{id}.i{}", i + 1)
                                    },
                                    Xf::translate(t),
                                ));
                            }
                        }
                    }
                }
                _ => {
                    let (o, d) = st.axis(&p.raw("axis"))?;
                    let (n, a) = (p.int("count")?, p.num("angle")?);
                    let step = if (a.abs() - 360.0).abs() < 1e-9 {
                        a / n as f64
                    } else {
                        a / (n.max(2) - 1) as f64
                    };
                    for i in 1..n {
                        xs.push((
                            format!("{id}.i{}", i + 1),
                            Xf::rotate(o, d, step * i as f64),
                        ));
                    }
                }
            }
            let feats = p.raw("features");
            if !feats.is_null() && feats.as_array().is_none_or(|a| !a.is_empty()) {
                let list: Vec<String> = match &feats {
                    Value::Array(a) => a
                        .iter()
                        .filter_map(|x| x.as_str())
                        .map(|s| st.fid(s).to_string())
                        .collect(),
                    Value::String(s) => vec![st.fid(s).to_string()],
                    _ => return Err("'features' must be a list of ids".into()),
                };
                for q in list {
                    let t = st.tools.get(&q).cloned().ok_or_else(|| format!("feature '{q}' cannot be repeated on its own: only features that add or remove a shape can. Use 'bodies' instead"))?;
                    let mut tools = vec![];
                    for (px, x) in &xs {
                        for s in &t.shapes {
                            tools.push(s.transform(x)?.with_prefix(px));
                        }
                    }
                    if tools.is_empty() {
                        continue;
                    }
                    apply(st, id, tools, t.op, &targets, &mut warn)?;
                }
            } else {
                if !p.has("bodies") {
                    return Err("give 'features' or 'bodies' to repeat".into());
                }
                for b in st.bodies_of(&p.raw("bodies"))? {
                    let s = st.bodies[b].shape.clone();
                    let copies = xs
                        .iter()
                        .map(|(px, x)| Ok(s.transform(x)?.with_prefix(px)))
                        .collect::<R<Vec<_>>>()?;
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
            let fr = if let Some(a) = p.raw("points").as_array().filter(|a| a.len() == 3) {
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
            let d = if let Some(a) = p.raw("planes").as_array().filter(|a| a.len() == 2) {
                let (x, y) = (st.plane(&a[0])?, st.plane(&a[1])?);
                let d = x.z.cross(y.z);
                if d.length() < 1e-9 {
                    return Err("the planes are parallel".into());
                }
                let (h1, h2) = (x.z.dot(x.o), y.z.dot(y.o));
                let o = ((x.z * h1 - y.z * h2).cross(d) * 0.0)
                    + (y.z.cross(d) * h1 + d.cross(x.z) * h2) / d.length_squared();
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
                (
                    if p.has("at") {
                        st.point(&p.raw("at"))?
                    } else {
                        o
                    },
                    d,
                )
            };
            st.datums.insert(id.into(), Datum::Axis(d.0, d.1));
        }
        "point" => {
            let q = st.point(&p.raw("at"))?;
            st.datums.insert(id.into(), Datum::Point(q));
        }
        "import" => {
            let h = p.str("blob");
            let b = cx
                .blobs
                .get(&h)
                .ok_or("the geometry of this body has not arrived yet")?;
            let s = Shape::from_brep(b)?.with_names(id);
            if s.solid_count() > 0 {
                let name = (!f.name.is_empty()).then_some(f.name.as_str());
                match p.op(st).filter(|_| p.has("op")) {
                    None => drop(add_bodies(st, id, &s.only_solids()?, name)?),
                    op => apply(st, id, s.solids()?, op, &Value::Null, &mut warn)?,
                }
            } else {
                st.made += 1;
                st.bodies.push(Body {
                    id: format!("{id}/1"),
                    name: f.name.clone(),
                    shape: s,
                    by: id.into(),
                    mesh: true,
                    reference: false,
                    surface: false,
                });
                warn.push("this is an open surface or a mesh: it can be shown, measured and exported, but not modelled".into());
            }
        }
        "reference" => {
            let h = p.str("blob");
            let b = cx
                .blobs
                .get(&h)
                .ok_or("the geometry of this reference has not arrived yet")?;
            let s = Shape::from_brep(b)?.with_names(id);
            let l = s.solids()?;
            let n = l.len();
            for (i, x) in l.into_iter().enumerate() {
                st.made += 1;
                let name = if n == 1 {
                    f.name.clone()
                } else {
                    format!("{} {}", f.name, i + 1)
                };
                st.bodies.push(Body {
                    id: format!("{id}/{}", i + 1),
                    name,
                    shape: x,
                    by: id.into(),
                    mesh: false,
                    reference: true,
                    surface: false,
                });
            }
        }
        "custom" => {
            let out = crate::plugin::build(&p.str("plugin"), &p.raw("args"), st, cx)?;
            let mut tools: Vec<Shape> = out.shapes.iter().map(|s| s.with_prefix(id)).collect();
            if ["plane", "at", "angle"].iter().any(|k| p.has(k)) {
                let fr = st.plane(&p.raw("plane"))?;
                let x = Xf::from_frame(&Frame {
                    o: fr.at3(p.vec("at")?),
                    ..fr
                })
                .mul(&Xf::rotate(DVec3::ZERO, DVec3::Z, p.num("angle")?));
                tools = tools
                    .iter()
                    .map(|s| s.transform(&x))
                    .collect::<Result<_, _>>()?;
            }
            warn.extend(out.warnings);
            let op = if p.has("op") {
                p.op(st)
            } else {
                out.op.unwrap_or(None)
            };
            if tools.is_empty() {
                return Err(format!("plugin '{}' made no body", p.str("plugin")));
            }
            if op.is_none() {
                for (i, t) in tools.iter().enumerate() {
                    let nm = out.names.get(i).cloned().unwrap_or_default();
                    add_bodies(st, id, t, (!nm.is_empty()).then_some(nm.as_str()))?;
                }
                st.tools.insert(
                    id.into(),
                    Tool {
                        shapes: tools,
                        op: None,
                    },
                );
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
        Err(format!(
            "'{}' is a mesh or surface body and cannot be modelled",
            st.bodies[b].name
        ))
    } else if st.bodies[b].surface {
        Err(format!(
            "'{}' is a surface: thicken it or stitch it into a solid first",
            st.bodies[b].name
        ))
    } else {
        Ok(())
    }
}

/// Curves to make a surface from: a whole sketch, some of its curves ["f1.e2"], or edges of bodies.
/// Also gives the sketch normal when the curves lie on a sketch.
fn curves_of(st: &State, v: &Value) -> R<(Shape, Option<DVec3>)> {
    let of = |k: &SketchOut, ids: Option<Vec<String>>| -> R<(Shape, Option<DVec3>)> {
        let c: Vec<(String, Curve)> = k
            .solved
            .curves()
            .into_iter()
            .filter(|(n, _)| ids.as_ref().is_none_or(|i| i.contains(n)))
            .collect();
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
        let sk: Vec<(&str, &str)> = a
            .iter()
            .filter_map(|x| x.as_str())
            .filter_map(|s| s.split_once('.'))
            .filter(|(f, _)| st.sketches.contains_key(st.fid(f)))
            .collect();
        if !sk.is_empty() && sk.len() == a.len() {
            return of(
                st.sketch(sk[0].0)?,
                Some(sk.iter().map(|x| x.1.to_string()).collect()),
            );
        }
    }
    let l = st.edges(v).map_err(|e| format!("curves: {e}"))?;
    Ok((
        Shape::wire_from_edges(
            &l.iter()
                .map(|a| (st.bodies[a.body].shape.clone(), a.idx))
                .collect::<Vec<_>>(),
        )?,
        None,
    ))
}

fn add_surface(st: &mut State, id: &str, shape: &Shape, name: &str) {
    st.made += 1;
    let k = st.bodies.iter().filter(|b| b.by == id).count() + 1;
    let name = if name.is_empty() {
        format!("Surface{}", st.made)
    } else {
        name.to_string()
    };
    st.bodies.push(Body {
        id: format!("{id}/{k}"),
        name,
        shape: shape.clone(),
        by: id.into(),
        mesh: false,
        reference: false,
        surface: true,
    });
}

fn path_of(st: &State, v: &Value) -> R<Shape> {
    let only = |k: &SketchOut, ids: Option<Vec<String>>| -> R<Shape> {
        let c: Vec<(String, Curve)> = k
            .solved
            .curves()
            .into_iter()
            .filter(|(n, _)| ids.as_ref().is_none_or(|i| i.contains(n)))
            .collect();
        let w = Shape::wires(&k.frame, &c)?;
        match w.wire_count() {
            1 => w.wire(0),
            n => Err(format!(
                "the path must be one connected chain of curves, the sketch has {n}"
            )),
        }
    };
    if let Some(s) = v.as_str() {
        if let Some(k) = st.sketches.get(st.fid(s)) {
            return only(k, None);
        }
    }
    if let Some(a) = v.as_array() {
        let sk: Vec<(&str, &str)> = a
            .iter()
            .filter_map(|x| x.as_str())
            .filter_map(|s| s.split_once('.'))
            .filter(|(f, _)| st.sketches.contains_key(st.fid(f)))
            .collect();
        if !sk.is_empty() && sk.len() == a.len() {
            return only(
                st.sketch(sk[0].0)?,
                Some(sk.iter().map(|x| x.1.to_string()).collect()),
            );
        }
    }
    let l = st.edges(v).map_err(|e| format!("path: {e}"))?;
    Shape::wire_from_edges(
        &l.iter()
            .map(|a| (st.bodies[a.body].shape.clone(), a.idx))
            .collect::<Vec<_>>(),
    )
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
    let step = if lo >= 10.0 {
        0.5
    } else if lo >= 1.0 {
        0.1
    } else {
        0.01
    };
    let x = ((lo * 0.98) / step).floor() * step;
    (x > 0.0).then_some(x)
}

pub fn fmt_mm(x: f64) -> String {
    let s = format!("{x:.2}");
    s.trim_end_matches('0').trim_end_matches('.').to_string()
}

/// The sketch and the bend plan of a sheet metal feature.
fn sheet_plan(st: &State, p: &P) -> R<(Arc<SketchOut>, crate::sheet::Plan)> {
    let k = st
        .sketch(p.raw("profile").as_str().ok_or("the profile is a sketch")?)?
        .clone();
    let t = p.num("t")?;
    let plan = crate::sheet::from_sketch(
        &k,
        t,
        p.opt("r")?.unwrap_or(t),
        p.opt("k")?.unwrap_or(0.44),
        p.flag("flip"),
    )?;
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
        return Err(format!(
            "{}: a flange needs a straight edge between two faces",
            ed.name
        ));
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
    let o = if (ed.end - ed.start).dot(z) > 0.0 {
        ed.start
    } else {
        ed.end
    };
    Ok(FlangeAt {
        frame: Frame { o, x, y, z },
        t: th,
        end,
        side,
    })
}

/// The centre line of a pipe: straight runs joined by arcs of radius r, built piece by piece in the plane of each piece.
pub fn pipe_path(pts: &[DVec3], r: f64) -> R<Shape> {
    let pts: Vec<DVec3> = pts
        .iter()
        .enumerate()
        .filter(|(i, q)| *i == 0 || (**q - pts[i - 1]).length() > 1e-6)
        .map(|x| *x.1)
        .collect();
    if pts.len() < 2 {
        return Err("a pipe needs at least two different points".into());
    }
    let n = pts.len();
    let u: Vec<DVec3> = (0..n - 1)
        .map(|i| (pts[i + 1] - pts[i]).normalize())
        .collect();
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
    let any_perp = |v: DVec3| {
        if v.x.abs() < 0.9 {
            v.cross(DVec3::X).normalize()
        } else {
            v.cross(DVec3::Y).normalize()
        }
    };
    let mut pieces: Vec<Shape> = vec![];
    for i in 0..n - 1 {
        let a = pts[i] + u[i] * back[i];
        let b = pts[i + 1] - u[i] * back[i + 1];
        let l = (b - a).length();
        if l > 1e-6 {
            let y = any_perp(u[i]);
            let fr = Frame {
                o: a,
                x: u[i],
                y,
                z: u[i].cross(y),
            };
            pieces.push(Shape::wires(
                &fr,
                &[(
                    format!("run{}", i + 1),
                    Curve::Line {
                        a: [0., 0.],
                        b: [l, 0.],
                    },
                )],
            )?);
        }
        if i + 1 < n - 1 && back[i + 1] > 1e-9 {
            let (v, w) = (u[i], u[i + 1]);
            let th = v.angle_between(w);
            let side = (w - v * v.dot(w)).normalize();
            let c = b + side * r;
            let fr = Frame {
                o: c,
                x: -side,
                y: v,
                z: (-side).cross(v),
            };
            pieces.push(Shape::wires(
                &fr,
                &[(
                    format!("bend{}", i + 1),
                    Curve::Arc {
                        c: [0., 0.],
                        r,
                        a0: 0.0,
                        a1: th,
                    },
                )],
            )?);
        }
    }
    Shape::wire_from_edges(&pieces.iter().map(|s| (s.clone(), 0)).collect::<Vec<_>>())
}
