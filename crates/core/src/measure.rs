//! Live measurements kept in the document (decisions/0026): a distance, angle, length, area, radius, position,
//! centre of mass or volume of references in one component. The value is never stored: it is measured again on
//! every evaluation, is available to expressions as `m.<name>` and shows `lost` when a reference is gone.
//! The idea of one measurement object whose kind follows the selection is FreeCAD's (`src/Mod/Measure/App/MeasureBase.h`).
use crate::doc::{Component, View};
use crate::engine::{Sets, Snap};
use crate::eval::CompResult;
use crate::expr::{idents, Scope};
use crate::geo::{kind_of, vec3, At, State};
use crate::V3;
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;
use tenon_kernel::{Kind, Shape};

/// Kinds a measurement can have; `auto` picks one from the references.
pub const KINDS: &[&str] = &["auto", "distance", "angle", "length", "area", "radius", "diameter", "position", "com", "volume"];

/// Prefix of measurements in expressions: `m.gap`, `m.corner.x`.
pub const PREFIX: &str = "m.";

/// One measured value.
#[derive(Clone, Debug)]
pub struct Reading {
    /// the kind it was measured as (never `auto`)
    pub kind: &'static str,
    /// scalar kinds
    pub value: Option<f64>,
    /// position and com
    pub vec: Option<V3>,
    pub unit: &'static str,
    /// points to draw it in the view: one (a label) or two (a dimension line)
    pub points: Vec<V3>,
    /// references found by history or position rather than by name
    pub warnings: Vec<String>,
}

/// Why a measurement has no value. `lost`: a reference was not found; otherwise the kind does not fit the references.
#[derive(Clone, Debug)]
pub struct Fail {
    pub lost: bool,
    pub msg: String,
}

impl Reading {
    /// Names and values it gives to expressions.
    pub fn vars(&self, name: &str) -> Vec<(String, f64)> {
        match (self.value, self.vec) {
            (Some(v), _) => vec![(format!("{PREFIX}{name}"), v)],
            (None, Some(p)) => vec![(format!("{PREFIX}{name}.x"), p.x), (format!("{PREFIX}{name}.y"), p.y), (format!("{PREFIX}{name}.z"), p.z)],
            _ => vec![],
        }
    }
    pub fn json(&self) -> Value {
        let r4 = crate::tools::r4;
        let mut o = json!({"kind": self.kind, "unit": self.unit, "points": self.points.iter().map(|p| crate::tools::v3(*p)).collect::<Vec<_>>()});
        if let Some(v) = self.value {
            o["value"] = json!(r4(v));
        }
        if let Some(p) = self.vec {
            o["value"] = crate::tools::v3(p);
        }
        if !self.warnings.is_empty() {
            o["warnings"] = json!(self.warnings);
        }
        o
    }
}

/// A valid measurement name: a letter or `_`, then letters, digits or `_`.
pub fn valid_name(n: &str) -> bool {
    let mut c = n.chars();
    c.next().is_some_and(|x| x.is_alphabetic() || x == '_') && c.all(|x| x.is_alphanumeric() || x == '_')
}

/// The measurement name and the coordinate an expression name asks for: `m.gap` → (gap, None), `m.p.x` → (p, Some(x)).
pub fn split_ident(i: &str) -> Option<(&str, Option<&str>)> {
    let r = i.strip_prefix(PREFIX)?;
    Some(match r.split_once('.') {
        Some((n, c)) => (n, Some(c)),
        None => (r, None),
    })
}

enum El {
    Point(V3),
    Edge(At),
    Face(At),
    Body(usize),
}

fn element(st: &State, v: &Value) -> Result<El, String> {
    if let Some(p) = vec3(v) {
        return Ok(El::Point(p));
    }
    let s = v.as_str().or(v["ref"].as_str()).unwrap_or("");
    if s.is_empty() && !v["edges"].is_object() && !v["faces"].is_object() {
        return Err(format!("{v} is not a reference: give a face, edge, vertex, body id or [x,y,z]"));
    }
    if !s.is_empty() {
        if let Ok(b) = st.body(s) {
            return Ok(El::Body(b));
        }
    }
    let one = |l: Vec<At>, what: &str| -> Result<At, String> {
        if l.len() == 1 {
            Ok(l[0])
        } else {
            Err(format!("'{s}' matches {} {what}s; a measurement takes one per reference", l.len()))
        }
    };
    if v["edges"].is_object() || kind_of(s) == "edge" {
        return Ok(El::Edge(one(st.edges(v)?, "edge")?));
    }
    if kind_of(s) == "vertex" {
        return st.point(v).map(El::Point);
    }
    match st.faces(v) {
        Ok(l) => Ok(El::Face(one(l, "face")?)),
        Err(e) => st.point(v).map(El::Point).map_err(|_| e),
    }
}

fn anchor(st: &State, e: &El) -> V3 {
    match e {
        El::Point(p) => *p,
        El::Edge(a) => st.topo(a.body).edges[a.idx].mid,
        El::Face(a) => st.topo(a.body).faces[a.idx].center,
        El::Body(b) => st.bodies[*b].shape.mass_props().com,
    }
}

/// Direction of an element, and whether it is the normal of a plane (rather than an axis or a line).
fn direction(st: &State, e: &El) -> Option<(V3, bool)> {
    match e {
        El::Face(a) => {
            let f = &st.topo(a.body).faces[a.idx];
            f.axis.map(|x| (x, false)).or((f.kind == "plane").then_some((f.normal, true)))
        }
        El::Edge(a) => st.topo(a.body).edges[a.idx].dir.map(|d| (d, false)),
        _ => None,
    }
}

fn shape_of(st: &State, e: &El) -> Result<(Shape, Kind, usize), String> {
    match e {
        El::Point(p) => Ok((Shape::sphere(&tenon_kernel::Frame { o: *p, ..tenon_kernel::Frame::XY }, 1e-6, "p")?, Kind::Body, 0)),
        El::Edge(a) => Ok((st.bodies[a.body].shape.clone(), Kind::Edge, a.idx)),
        El::Face(a) => Ok((st.bodies[a.body].shape.clone(), Kind::Face, a.idx)),
        El::Body(b) => Ok((st.bodies[*b].shape.clone(), Kind::Body, 0)),
    }
}

fn distance(st: &State, a: &El, b: &El) -> Result<(f64, V3, V3), String> {
    let (p, q) = (shape_of(st, a)?, shape_of(st, b)?);
    let (d, p1, p2) = Shape::distance(&p.0, p.1, p.2, &q.0, q.1, q.2)?;
    // the stand-in sphere of a point has a radius of 1e-6
    let pts = matches!(a, El::Point(_)) as u8 + matches!(b, El::Point(_)) as u8;
    Ok((d + pts as f64 * 1e-6, p1, p2))
}

fn angle(st: &State, a: &El, b: &El) -> Option<f64> {
    let ((u, fu), (w, fw)) = (direction(st, a)?, direction(st, b)?);
    let mut ang = u.dot(w).clamp(-1.0, 1.0).acos().to_degrees();
    if ang > 90.0 {
        ang = 180.0 - ang;
    }
    // a line against a plane: the angle to the plane, not to its normal
    if fu != fw {
        ang = 90.0 - ang;
    }
    Some(ang)
}

fn auto(st: &State, els: &[El]) -> Result<&'static str, String> {
    Ok(match els {
        [] => "volume",
        [El::Point(_)] => "position",
        [El::Body(_)] => "volume",
        [El::Edge(a)] => if st.topo(a.body).edges[a.idx].radius.is_some() { "radius" } else { "length" },
        [El::Face(a)] => if st.topo(a.body).faces[a.idx].radius.is_some() && st.topo(a.body).faces[a.idx].kind == "cylinder" { "radius" } else { "area" },
        [a, b] => match angle(st, a, b) {
            Some(g) if g > 1e-3 && distance(st, a, b).is_ok_and(|d| d.0 < 1e-6) => "angle",
            _ => "distance",
        },
        _ => return Err(format!("{} references: auto measures one or two; set kind to length, area or volume to add several up", els.len())),
    })
}

fn solids(st: &State) -> Vec<usize> {
    (0..st.bodies.len()).filter(|i| st.bodies[*i].solid() && !st.bodies[*i].reference).collect()
}

/// Measures references in a state. `kind` is one of KINDS.
pub fn compute(st: &State, kind: &str, of: &[Value]) -> Result<Reading, Fail> {
    let lost = |msg: String| Fail { lost: true, msg };
    let bad = |msg: String| Fail { lost: false, msg };
    let mut els = vec![];
    for v in of {
        els.push(element(st, v).map_err(lost)?);
    }
    let warnings = st.refs.take_warnings();
    let k: &'static str = match kind {
        "" | "auto" => auto(st, &els).map_err(bad)?,
        k => KINDS.iter().find(|x| **x == k).copied().ok_or_else(|| bad(format!("no kind '{k}'. Kinds: {}", KINDS.join(", "))))?,
    };
    let need = |n: usize| if els.len() == n { Ok(()) } else { Err(bad(format!("{k} needs {n} reference(s), got {}", els.len()))) };
    let mut r = Reading { kind: k, value: None, vec: None, unit: "mm", points: vec![], warnings };
    match k {
        "distance" => {
            need(2)?;
            let (d, p1, p2) = distance(st, &els[0], &els[1]).map_err(bad)?;
            r.value = Some(d);
            r.points = vec![p1, p2];
        }
        "angle" => {
            need(2)?;
            let g = angle(st, &els[0], &els[1]).ok_or_else(|| bad("angle needs two references with a direction: flat faces, straight edges or round faces (their axis)".into()))?;
            r.value = Some(g);
            r.unit = "deg";
            r.points = vec![anchor(st, &els[0]), anchor(st, &els[1])];
        }
        "length" => {
            if els.is_empty() {
                return Err(bad("length needs one or more edges".into()));
            }
            let mut sum = 0.0;
            for e in &els {
                let El::Edge(a) = e else { return Err(bad("length measures edges only; for a distance set kind to distance".into())) };
                sum += st.topo(a.body).edges[a.idx].length;
            }
            r.value = Some(sum);
            r.points = vec![anchor(st, &els[0])];
        }
        "radius" | "diameter" => {
            need(1)?;
            let (rad, c, on) = match &els[0] {
                El::Edge(a) => {
                    let e = &st.topo(a.body).edges[a.idx];
                    (e.radius, e.origin, e.mid)
                }
                El::Face(a) => {
                    let f = &st.topo(a.body).faces[a.idx];
                    (f.radius.filter(|_| matches!(f.kind.as_str(), "cylinder" | "sphere" | "cone" | "torus")), None, f.center)
                }
                _ => (None, None, V3::ZERO),
            };
            let rad = rad.ok_or_else(|| bad(format!("{k} needs a round edge or face; this one is not round")))?;
            r.value = Some(if k == "diameter" { 2.0 * rad } else { rad });
            r.points = match c {
                Some(c) if k == "diameter" => vec![2.0 * c - on, on],
                Some(c) => vec![c, on],
                None => vec![on],
            };
        }
        "area" | "volume" | "com" => {
            let bodies: Vec<usize> = if els.is_empty() { solids(st) } else { vec![] };
            if els.is_empty() && bodies.is_empty() {
                return Err(bad("the component has no solid bodies yet".into()));
            }
            let (mut sum, mut com, mut w) = (0.0, V3::ZERO, 0.0);
            for b in &bodies {
                let p = st.bodies[*b].shape.mass_props();
                sum += if k == "area" { p.area } else { p.volume };
                com += p.com * p.volume;
                w += p.volume;
            }
            for e in &els {
                match (k, e) {
                    ("area", El::Face(a)) => sum += st.topo(a.body).faces[a.idx].area,
                    (_, El::Body(b)) => {
                        let p = st.bodies[*b].shape.mass_props();
                        sum += if k == "area" { p.area } else { p.volume };
                        com += p.com * p.volume;
                        w += p.volume;
                    }
                    _ => return Err(bad(format!("{k} measures {}; leave the references out for all bodies", if k == "area" { "faces or bodies" } else { "bodies" }))),
                }
            }
            r.points = vec![if w > 0.0 { com / w } else { els.first().map_or(V3::ZERO, |e| anchor(st, e)) }];
            match k {
                "com" => r.vec = Some(r.points[0]),
                _ => r.value = Some(sum),
            }
            r.unit = match k {
                "area" => "mm2",
                "volume" => "mm3",
                _ => "mm",
            };
        }
        "position" => {
            need(1)?;
            let p = anchor(st, &els[0]);
            r.vec = Some(p);
            r.points = vec![p];
        }
        _ => unreachable!(),
    }
    Ok(r)
}

/// The measurement called `name` in a component.
pub fn find<'a>(c: &'a Component, name: &str) -> Option<&'a Value> {
    c.measures.iter().find(|m| m["name"] == name)
}

/// References of a measurement as a list.
pub fn refs(m: &Value) -> Vec<Value> {
    match &m["of"] {
        Value::Array(a) => a.clone(),
        Value::Null => vec![],
        v => vec![v.clone()],
    }
}

/// Measures a kept measurement on a state. The state is copied so that pins and warnings of its references stay apart.
pub fn measure(st: &State, m: &Value) -> Result<Reading, Fail> {
    compute(&st.clone(), m["type"].as_str().unwrap_or("auto"), &refs(m))
}

/// Features a reference names by id or name, as they come in the component.
fn heads(c: &Component, of: &[Value]) -> Vec<usize> {
    let mut out = vec![];
    for v in of {
        let Some(s) = v.as_str().or(v["ref"].as_str()) else { continue };
        for part in s.split(['|', '&']) {
            let h = part.split(['.', '#', '(']).next().unwrap_or("").trim();
            if let Some(i) = c.features.iter().position(|f| f.id == h || (!f.name.is_empty() && f.name.eq_ignore_ascii_case(h))) {
                out.push(i);
            }
        }
    }
    out
}

/// Measurement names that an expression uses, directly or through parameters, each with the chain that leads to it.
fn needed(texts: &[&str], scope: &Scope) -> Vec<(String, Vec<String>)> {
    fn walk(i: &str, scope: &Scope, chain: &mut Vec<String>, seen: &mut Vec<String>, out: &mut Vec<(String, Vec<String>)>) {
        if i.starts_with(PREFIX) {
            if !out.iter().any(|o| o.0 == i) {
                out.push((i.to_string(), chain.clone()));
            }
            return;
        }
        if seen.iter().any(|s| s == i) {
            return;
        }
        seen.push(i.to_string());
        let Some((_, e)) = scope.defs.iter().find(|d| d.0 == i) else { return };
        chain.push(i.to_string());
        for j in idents(e) {
            walk(&j, scope, chain, seen, out);
        }
        chain.pop();
    }
    let (mut out, mut seen) = (vec![], vec![]);
    for t in texts {
        // references such as f2.end are not expressions; only names may lead to a measurement
        for i in idents(t) {
            walk(&i, scope, &mut vec![], &mut seen, &mut out);
        }
    }
    out
}

/// The scope a feature is computed with when its expressions use measurements: each measured on the state just before
/// the feature. None when it uses none. A measurement of the feature itself or of a later one is a circle.
pub fn scope_for(c: &Component, at: usize, texts: &[&str], st: &State, scope: &Scope) -> Option<Result<Scope, String>> {
    if c.measures.is_empty() && !texts.iter().any(|t| t.contains(PREFIX)) && !scope.defs.iter().any(|d| d.1.contains(PREFIX)) {
        return None;
    }
    let need = needed(texts, scope);
    if need.is_empty() {
        return None;
    }
    let f = &c.features[at];
    let who = if f.name.is_empty() { f.id.clone() } else { format!("{} ({})", f.name, f.id) };
    let mut defs = scope.defs.clone();
    let mut done: Vec<&str> = vec![];
    for (ident, chain) in &need {
        let Some((name, part)) = split_ident(ident) else { continue };
        let path = || chain.iter().map(|x| format!(" -> {x}")).collect::<String>();
        let Some(m) = find(c, name) else {
            let have: Vec<&str> = c.measures.iter().filter_map(|m| m["name"].as_str()).collect();
            return Some(Err(format!("{who}{} uses {ident}, but this component has no measurement '{name}'. Measurements here: {}. A feature can use only measurements of its own component; keep one with measure {{a, b, keep: \"{name}\"}}", path(), if have.is_empty() { "none".into() } else { have.join(", ") })));
        };
        let of = refs(m);
        if let Some(&late) = heads(c, &of).iter().filter(|i| **i >= at).max() {
            let r = of.iter().find(|v| heads(c, std::slice::from_ref(*v)).contains(&late)).and_then(|v| v.as_str().or(v["ref"].as_str()).map(String::from)).unwrap_or_default();
            let lf = &c.features[late];
            return Some(Err(format!(
                "circular reference: {who}{} -> {PREFIX}{name} -> {r}{}. A measurement used by a feature may only measure what is built before it: measure earlier faces, or use a parameter instead",
                path(),
                if late == at { String::new() } else { format!(" (made by {}, after this feature)", if lf.name.is_empty() { lf.id.clone() } else { lf.name.clone() }) }
            )));
        }
        if done.contains(&name) {
            continue;
        }
        done.push(name);
        let r = match measure(st, m) {
            Ok(r) => r,
            Err(e) => return Some(Err(format!("{who}{} uses {PREFIX}{name}, which {}: {}. Fix its references with measure {{keep: \"{name}\", a, b}} or remove it", path(), if e.lost { "is lost" } else { "cannot be measured" }, e.msg))),
        };
        if r.vec.is_some() && part.is_none() {
            return Some(Err(format!("{who}{} uses {ident}, which is a point: use {ident}.x, {ident}.y or {ident}.z", path())));
        }
        for (n, v) in r.vars(name) {
            defs.retain(|d| d.0 != n);
            defs.push((n, format!("{v}")));
        }
    }
    Some(Ok(Scope::new(&defs)))
}

/// Every measurement of a view measured on the final geometry of its component, in document order.
pub fn all_readings<'a>(view: &'a View, results: &HashMap<String, Arc<CompResult>>) -> Vec<(&'a Component, &'a Value, Result<Reading, Fail>)> {
    let mut out = vec![];
    for c in view.comps.values() {
        for m in &c.measures {
            let r = match results.get(&c.id) {
                Some(res) => measure(&res.state, m),
                None => Err(Fail { lost: false, msg: "the component is not computed yet".into() }),
            };
            out.push((c, m, r));
        }
    }
    out
}

/// A scope with the values of all measurements next to the parameters; a measurement without a value is an error there.
pub fn final_scope(view: &View, results: &HashMap<String, Arc<CompResult>>, scope: Scope) -> Scope {
    let all = all_readings(view, results);
    if all.is_empty() {
        return scope;
    }
    let mut defs = scope.defs.clone();
    let mut errs = BTreeMap::new();
    for (_, m, r) in &all {
        let name = m["name"].as_str().unwrap_or("");
        match r {
            Ok(r) => {
                for (n, v) in r.vars(name) {
                    defs.retain(|d| d.0 != n);
                    defs.push((n, format!("{v}")));
                }
            }
            Err(e) => {
                errs.insert(format!("{PREFIX}{name}"), Err(format!("measurement {name} {}: {}", if e.lost { "is lost" } else { "cannot be measured" }, e.msg)));
            }
        }
    }
    let mut s = Scope::new(&defs);
    for (k, v) in errs {
        s.vals.entry(k).or_insert(v);
    }
    s
}

/// The list the window and `params_set` show.
pub fn list(snap: &Snap, comp: Option<&str>) -> Vec<Value> {
    all_readings(&snap.view, &snap.results)
        .into_iter()
        .filter(|(c, _, _)| comp.is_none_or(|x| c.id == x))
        .map(|(c, m, r)| {
            let name = m["name"].as_str().unwrap_or("");
            let of: Vec<Value> = refs(m).iter().map(|v| v.get("ref").cloned().unwrap_or_else(|| v.clone())).collect();
            let mut o = json!({"id": m["id"], "name": name, "component": c.id, "kind": m["type"], "of": of, "use": format!("{PREFIX}{name}")});
            match r {
                Ok(r) => {
                    o["state"] = json!("ok");
                    if let Value::Object(x) = r.json() {
                        for (k, v) in x {
                            if k == "kind" {
                                o["measured_as"] = v;
                            } else {
                                o[k] = v;
                            }
                        }
                    }
                    if r.vec.is_some() {
                        o["use"] = json!(format!("{PREFIX}{name}.x, .y, .z"));
                    }
                }
                Err(e) => {
                    o["state"] = json!(if e.lost { "lost" } else { "error" });
                    o["error"] = json!(e.msg);
                }
            }
            o
        })
        .collect()
}

/// New values of `of` that carry the history key and signature of what each named reference found now (decisions/0019).
pub fn pin_sets(snap: &Snap) -> Sets {
    let mut sets = vec![];
    for c in snap.view.comps.values().filter(|c| !c.measures.is_empty()) {
        let Some(res) = snap.results.get(&c.id) else { continue };
        for m in &c.measures {
            let st = res.state.as_ref().clone();
            let of = refs(m);
            if compute(&st, m["type"].as_str().unwrap_or("auto"), &of).is_err() {
                continue;
            }
            let pins = st.refs.take_pins();
            let new: Vec<Value> = of
                .iter()
                .map(|x| {
                    let (r, mut o) = match x {
                        Value::String(s) => (s.as_str(), serde_json::Map::new()),
                        Value::Object(o) => match o.get("ref").and_then(|r| r.as_str()) {
                            Some(r) => (r, o.clone()),
                            None => return x.clone(),
                        },
                        _ => return x.clone(),
                    };
                    let Some(p) = pins.iter().find(|p| p.r == r) else { return x.clone() };
                    o.insert("ref".into(), json!(r));
                    match &p.hist {
                        Some(h) => o.insert("hist".into(), json!(h)),
                        None => o.remove("hist"),
                    };
                    o.insert("sig".into(), p.sig.clone());
                    Value::Object(o)
                })
                .collect();
            if new != of {
                sets.push((m["id"].as_str().unwrap_or("").to_string(), "of".to_string(), json!(new)));
            }
        }
    }
    sets
}

/// Definitions of the measurements of a component without the pins, for the fingerprint of what its geometry depends on.
pub fn def_text(c: &Component) -> String {
    let strip = |v: &Value| v.get("ref").cloned().unwrap_or_else(|| v.clone());
    c.measures.iter().map(|m| format!("{}:{}:{}", m["name"], m["type"], Value::Array(refs(m).iter().map(strip).collect()))).collect::<Vec<_>>().join(";")
}
