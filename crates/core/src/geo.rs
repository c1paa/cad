//! Model state after a feature, and the language of references and selectors.
//!
//! A reference is a string: `XY`, `X`, `f2` (datum or sketch), `f1.e3` (sketch entity), `f3.end` (face),
//! `f3.end|f3.e2` (edge between two faces), `a&b&c` (vertex). Objects `{"ref": name, "at": [x,y,z]}` add a
//! position that rescues the reference when names change; `{"ref", "hist", "sig"}` add the history key and the
//! last known shape of the edge or face, which decide when the name is ambiguous or gone (decisions/0019). Selectors such as
//! `{"edges": {"parallel": "Z", "convex": true}}` are evaluated again on every rebuild.
use crate::sketch::Solved;
use glam::DVec3;
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex, OnceLock};
use tenon_kernel::{BoolOp, Frame, Region, Shape, Topology};

#[derive(Clone, Debug)]
pub struct Body {
    pub id: String,
    pub name: String,
    pub shape: Shape,
    /// feature that created it
    pub by: String,
    /// triangles only: can be shown, measured and exported, but not modelled
    pub mesh: bool,
    /// a copy of a neighbour in the assembly to build against: not part of this part's mass, drawings or exports
    pub reference: bool,
    /// faces that bound no volume: a sheet to shape, stitch or thicken into a solid
    pub surface: bool,
}

impl Body {
    /// A solid that boolean operations, mass and strength work on.
    pub fn solid(&self) -> bool {
        !self.mesh && !self.surface
    }
}

#[derive(Debug)]
pub struct SketchOut {
    pub frame: Frame,
    pub solved: Solved,
    pub regions: OnceLock<Result<(Shape, Vec<Region>), String>>,
}

impl SketchOut {
    pub fn regions(&self) -> Result<&(Shape, Vec<Region>), String> {
        self.regions.get_or_init(|| Shape::regions(&self.frame, &self.solved.curves())).as_ref().map_err(|e| e.clone())
    }
}

#[derive(Clone, Copy, Debug)]
pub enum Datum {
    Plane(Frame),
    Axis(DVec3, DVec3),
    Point(DVec3),
}

/// What a feature added or removed, so that it can be patterned.
#[derive(Clone, Debug)]
pub struct Tool {
    pub shapes: Vec<Shape>,
    pub op: Option<BoolOp>,
}

#[derive(Clone, Debug, Default)]
pub struct State {
    pub bodies: Vec<Body>,
    pub sketches: BTreeMap<String, Arc<SketchOut>>,
    pub datums: BTreeMap<String, Datum>,
    pub tools: HashMap<String, Tool>,
    /// names of features, so that messages and lookups can use them
    pub names: HashMap<String, String>,
    /// features that did not rebuild in this pass, with the reason, so that what depends on them can say so
    pub failed: HashMap<String, String>,
    /// how many bodies were ever made, for default names
    pub made: usize,
    /// what references found while the current feature was computed
    pub refs: RefLog,
}

/// The history key and signature of an element that a named reference found (decisions/0019).
#[derive(Clone, Debug, PartialEq)]
pub struct Pin {
    /// the name as written in the reference
    pub r: String,
    pub faces: bool,
    pub hist: Option<String>,
    pub sig: Value,
}

/// Collected while one feature is computed: pins of references and warnings about references that moved.
#[derive(Debug, Default)]
pub struct RefLog(Mutex<(Vec<Pin>, Vec<String>)>);

impl Clone for RefLog {
    /// a copy of the state starts a new feature with an empty log
    fn clone(&self) -> Self {
        RefLog::default()
    }
}

impl RefLog {
    pub fn take_pins(&self) -> Vec<Pin> {
        std::mem::take(&mut self.0.lock().unwrap_or_else(|e| e.into_inner()).0)
    }
    pub fn take_warnings(&self) -> Vec<String> {
        std::mem::take(&mut self.0.lock().unwrap_or_else(|e| e.into_inner()).1)
    }
    fn pin(&self, p: Pin) {
        let mut g = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if !g.0.contains(&p) {
            g.0.push(p);
        }
    }
    fn warn(&self, w: String) {
        let mut g = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if !g.1.contains(&w) {
            g.1.push(w);
        }
    }
}

fn r4(v: f64) -> f64 {
    let x = (v * 1e4).round() / 1e4;
    if x == 0.0 { 0.0 } else { x }
}
fn jv(v: DVec3) -> Value {
    json!([r4(v.x), r4(v.y), r4(v.z)])
}
/// `[x, y, z]` rounded for messages
pub fn fmt_pt(v: DVec3) -> String {
    let f = |x: f64| {
        let x = (x * 1000.0).round() / 1000.0;
        format!("{}", if x == 0.0 { 0.0 } else { x })
    };
    format!("[{}, {}, {}]", f(v.x), f(v.y), f(v.z))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct At {
    pub body: usize,
    pub idx: usize,
}

/// Splits a name at a separator that is not inside parentheses.
fn top_level(n: &str, sep: char) -> bool {
    let mut d = 0;
    for c in n.chars() {
        match c {
            '(' => d += 1,
            ')' => d -= 1,
            c if c == sep && d == 0 => return true,
            _ => {}
        }
    }
    false
}
pub fn kind_of(n: &str) -> &'static str {
    if top_level(n, '|') {
        "edge"
    } else if top_level(n, '&') {
        "vertex"
    } else {
        "face"
    }
}
fn base(n: &str) -> &str {
    match n.rfind('#') {
        Some(i) if n[i + 1..].chars().all(|c| c.is_ascii_digit()) && i + 1 < n.len() => &n[..i],
        _ => n,
    }
}

pub fn vec3(v: &Value) -> Option<DVec3> {
    let a = v.as_array().filter(|a| a.len() == 3)?;
    Some(DVec3::new(a[0].as_f64()?, a[1].as_f64()?, a[2].as_f64()?))
}

pub fn named_dir(s: &str) -> Option<DVec3> {
    Some(match s.trim_start_matches('+').to_ascii_uppercase().as_str() {
        "X" | "RIGHT" => DVec3::X,
        "Y" | "BACK" => DVec3::Y,
        "Z" | "UP" | "TOP" => DVec3::Z,
        "-X" | "LEFT" => -DVec3::X,
        "-Y" | "FRONT" => -DVec3::Y,
        "-Z" | "DOWN" | "BOTTOM" => -DVec3::Z,
        _ => return None,
    })
}

fn short(l: Vec<String>, n: usize) -> String {
    let k = l.len();
    let mut s = l.into_iter().take(n).collect::<Vec<_>>().join(", ");
    if k > n {
        s += &format!(" and {} more", k - n);
    }
    if s.is_empty() {
        "none".into()
    } else {
        s
    }
}

impl State {
    pub fn topo(&self, b: usize) -> Arc<Topology> {
        self.bodies[b].shape.topo()
    }

    /// A feature id given by id or by name.
    pub fn fid<'a>(&'a self, r: &'a str) -> &'a str {
        if self.names.contains_key(r) {
            return r;
        }
        let mut it = self.names.iter().filter(|(_, n)| n.eq_ignore_ascii_case(r));
        match (it.next(), it.next()) {
            (Some((id, _)), None) => id,
            _ => r,
        }
    }

    pub fn sketch(&self, r: &str) -> Result<&Arc<SketchOut>, String> {
        let id = self.fid(r);
        self.sketches.get(id).ok_or_else(|| {
            if self.names.contains_key(id) {
                format!("'{r}' is not a usable sketch: it is another kind of feature, or it has an error")
            } else {
                format!("no sketch '{r}' before this feature. Sketches: {}", short(self.sketches.keys().map(|k| format!("{k} ({})", self.names.get(k).map_or("", |s| s))).collect(), 20))
            }
        })
    }

    // --- bodies
    pub fn body(&self, r: &str) -> Result<usize, String> {
        if let Some(i) = self.bodies.iter().position(|b| b.id == r) {
            return Ok(i);
        }
        let m: Vec<usize> = (0..self.bodies.len()).filter(|i| self.bodies[*i].name.eq_ignore_ascii_case(r) || self.bodies[*i].by == self.fid(r)).collect();
        match m.len() {
            1 => Ok(m[0]),
            0 => Err(format!("no body '{r}'. Bodies: {}", short(self.bodies.iter().map(|b| format!("{} ({})", b.id, b.name)).collect(), 20))),
            _ => Err(format!("several bodies match '{r}': {}", m.iter().map(|i| self.bodies[*i].id.clone()).collect::<Vec<_>>().join(", "))),
        }
    }
    pub fn bodies_of(&self, v: &Value) -> Result<Vec<usize>, String> {
        let mut r = vec![];
        match v {
            Value::Null => r.extend(0..self.bodies.len()),
            Value::String(s) if s == "all" || s == "*" => r.extend(0..self.bodies.len()),
            Value::String(s) => r.push(self.body(s)?),
            Value::Array(a) => {
                for x in a {
                    for i in self.bodies_of(x)? {
                        if !r.contains(&i) {
                            r.push(i);
                        }
                    }
                }
            }
            _ => return Err(format!("bodies must be ids or names, got {v}")),
        }
        Ok(r)
    }

    // --- faces and edges
    fn by_name<T>(&self, r: &str, at: Option<DVec3>, kind: &str, get: impl Fn(&Topology) -> Vec<(String, DVec3)>) -> Result<Vec<At>, String>
    where
        T: Sized,
    {
        let want = base(r);
        let (mut exact, mut same, mut all) = (vec![], vec![], vec![]);
        for b in 0..self.bodies.len() {
            let t = self.topo(b);
            for (idx, (n, p)) in get(&t).into_iter().enumerate() {
                if n.is_empty() {
                    continue;
                }
                let a = At { body: b, idx };
                if n == r {
                    exact.push((a, p));
                } else if base(&n) == want {
                    same.push((a, p));
                }
                all.push((a, n, p));
            }
        }
        let near = |l: &[(At, DVec3)], p: DVec3| l.iter().min_by(|a, b| a.1.distance(p).total_cmp(&b.1.distance(p))).map(|x| x.0);
        if let Some(p) = at {
            // numbering may shift when pieces appear or vanish: the position decides between equal names
            if exact.len() + same.len() > 1 {
                let l: Vec<_> = exact.iter().chain(&same).cloned().collect();
                return Ok(near(&l, p).into_iter().collect());
            }
        }
        if !exact.is_empty() {
            return Ok(exact.into_iter().map(|x| x.0).collect());
        }
        if !same.is_empty() {
            // "f3.end" while the face was split into f3.end#1 and f3.end#2: take them all
            return Ok(same.into_iter().map(|x| x.0).collect());
        }
        if let Some(p) = at {
            let l: Vec<_> = all.iter().map(|(a, _, q)| (*a, *q)).collect();
            if let Some(a) = near(&l, p) {
                let q = l.iter().find(|x| x.0 == a).unwrap().1;
                if q.distance(p) < 0.5 {
                    return Ok(vec![a]);
                }
            }
        }
        let root = want.split(['.', '(', '|', '&']).next().unwrap_or("");
        let mut sug: Vec<String> = all.iter().filter(|(_, n, _)| n.contains(root) && !root.is_empty()).map(|x| x.1.clone()).collect();
        if sug.is_empty() {
            sug = all.iter().map(|x| x.1.clone()).collect();
        }
        if r.contains('{') {
            return Err(format!("'{r}': names in braces are filled in only inside a batch. Put the id itself here"));
        }
        let head = r.split(['.', '(', '|', '&']).next().unwrap_or("");
        if r.contains('.') && !self.names.contains_key(self.fid(head)) {
            let l: Vec<String> = self.names.iter().map(|(i, n)| format!("{i} ({n})")).collect();
            return Err(format!("no {kind} '{r}', because this component has no feature '{head}'. Its features: {}. Names given by 'as' in a batch are gone when the batch ends", short(l, 16)));
        }
        // where it used to be tells which one most likely took its place
        let nearest = at.and_then(|p| all.iter().min_by(|a, b| a.2.distance(p).total_cmp(&b.2.distance(p))).map(|x| (x.1.clone(), x.2.distance(p))));
        if let Some((n, d)) = nearest {
            return Err(format!("no {kind} '{r}': it is gone after a change before this feature. The nearest one to where it was is '{n}', {} mm away: put that in its place if it is the right one. Candidates: {}", (d * 100.0).round() / 100.0, short(sug, 12)));
        }
        Err(format!("no {kind} '{r}'. Candidates: {}. Use find_geometry to list them", short(sug, 12)))
    }

    /// The signature of an edge or face: where it is and how big, to find it again when its name is gone.
    pub fn sig(&self, a: At, faces: bool) -> Value {
        let t = self.topo(a.body);
        if faces {
            let f = &t.faces[a.idx];
            json!({"c": jv(f.center), "n": jv(f.normal), "area": r4(f.area)})
        } else {
            let e = &t.edges[a.idx];
            let mut o = json!({"c": jv(e.mid), "len": r4(e.length)});
            if let Some(d) = e.dir {
                o["dir"] = jv(d);
            }
            o
        }
    }

    /// How far an element is from a signature, or None when it is out of tolerance.
    fn sig_distance(&self, a: At, faces: bool, sig: &Value) -> Option<f64> {
        let c0 = vec3(&sig["c"])?;
        let t = self.topo(a.body);
        if faces {
            let f = &t.faces[a.idx];
            let area0 = sig["area"].as_f64().unwrap_or(f.area);
            let d = f.center.distance(c0);
            let ok = d <= (0.25 * area0.max(0.0).sqrt()).max(0.5)
                && vec3(&sig["n"]).is_none_or(|n| n.length() < 1e-9 || f.normal.dot(n.normalize()) > 0.98)
                && (f.area - area0).abs() <= 0.25 * area0 + 0.25;
            ok.then_some(d)
        } else {
            let e = &t.edges[a.idx];
            if matches!(e.kind.as_str(), "seam" | "degenerate") {
                return None;
            }
            let len0 = sig["len"].as_f64().unwrap_or(e.length);
            let d = e.mid.distance(c0);
            let ok = d <= (0.25 * len0).max(0.5)
                && match (vec3(&sig["dir"]), e.dir) {
                    (Some(a), Some(b)) if a.length() > 1e-9 => a.normalize().dot(b).abs() > 0.98,
                    (Some(_), None) => false,
                    _ => true,
                }
                && (e.length - len0).abs() <= 0.25 * len0 + 0.5;
            ok.then_some(d)
        }
    }

    /// The one element closest to a signature: alone in tolerance, or at least twice as close as the next.
    fn by_sig(&self, l: &[At], faces: bool, sig: &Value) -> Option<At> {
        let mut m: Vec<(At, f64)> = l.iter().filter_map(|a| self.sig_distance(*a, faces, sig).map(|d| (*a, d))).collect();
        m.sort_by(|a, b| a.1.total_cmp(&b.1));
        match m.as_slice() {
            [one] => Some(one.0),
            [a, b, ..] if b.1 >= 2.0 * a.1 + 1e-6 => Some(a.0),
            _ => None,
        }
    }

    fn all_of(&self, faces: bool) -> Vec<At> {
        (0..self.bodies.len())
            .flat_map(|b| {
                let t = self.topo(b);
                let n = if faces { t.faces.len() } else { t.edges.len() };
                (0..n).map(move |idx| At { body: b, idx })
            })
            .collect()
    }
    fn name_of(&self, a: At, faces: bool) -> String {
        let t = self.topo(a.body);
        if faces { t.faces[a.idx].name.clone() } else { t.edges[a.idx].name.clone() }
    }
    fn hist_of(&self, a: At, faces: bool) -> Option<String> {
        if faces { None } else { self.topo(a.body).edges[a.idx].hist.clone() }
    }

    /// A named reference with its history key and signature: by name, then by history key, then by signature,
    /// else it is lost (decisions/0019).
    fn pick_ref(&self, s: &str, at: Option<DVec3>, hist: Option<&str>, sig: Option<&Value>, faces: bool) -> Result<Vec<At>, String> {
        let kind = if faces { "face" } else { "edge" };
        let want = base(s);
        let cands: Vec<At> = self.all_of(faces).into_iter().filter(|a| { let n = self.name_of(*a, faces); !n.is_empty() && (n == s || base(&n) == want) }).collect();
        if cands.len() > 1 {
            if let Some(h) = hist {
                let m: Vec<At> = cands.iter().copied().filter(|a| self.hist_of(*a, faces).as_deref() == Some(h)).collect();
                if m.len() == 1 {
                    return Ok(m);
                }
            }
            if let Some(a) = sig.and_then(|g| self.by_sig(&cands, faces, g)) {
                return Ok(vec![a]);
            }
        }
        if !cands.is_empty() || (hist.is_none() && sig.is_none()) {
            return self.pick_name(s, at, faces);
        }
        // the name is gone: the history key, then the signature
        if let Some(h) = hist {
            let m: Vec<At> = self.all_of(faces).into_iter().filter(|a| self.hist_of(*a, faces).as_deref() == Some(h)).collect();
            let one = if m.len() > 1 { sig.and_then(|g| self.by_sig(&m, faces, g)) } else { m.first().copied() };
            if let Some(a) = one {
                let n = self.name_of(a, faces);
                self.refs.warn(format!("{kind} {s} was not found by name; took {n} by its history key {h}. Set {kind}s to '{n}' to keep this choice"));
                return Ok(vec![a]);
            }
        }
        let Some(g) = sig else { return self.pick_name(s, at, faces) };
        let all = self.all_of(faces);
        if let Some(a) = self.by_sig(&all, faces, g) {
            let n = self.name_of(a, faces);
            self.refs.warn(format!("{kind} {s} was not found by name; took {n} by its last position. Set {kind}s to '{n}' to keep this choice"));
            return Ok(vec![a]);
        }
        let c0 = vec3(&g["c"]).unwrap_or_default();
        let near = all
            .iter()
            .filter(|a| faces || !matches!(self.topo(a.body).edges[a.idx].kind.as_str(), "seam" | "degenerate"))
            .map(|a| {
                let t = self.topo(a.body);
                (*a, if faces { t.faces[a.idx].center } else { t.edges[a.idx].mid }.distance(c0))
            })
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map_or("none".to_string(), |x| self.name_of(x.0, faces));
        Err(format!("{kind} {s} is lost (last at {}); nearest: {near}. Set {kind}s to the right one.", fmt_pt(c0)))
    }

    /// Resolves a named reference and remembers what it found, so that the document can keep its history key and signature.
    fn pick_pinned(&self, s: &str, o: Option<&serde_json::Map<String, Value>>, faces: bool) -> Result<Vec<At>, String> {
        let at = o.and_then(|o| o.get("at")).and_then(vec3);
        let hist = o.and_then(|o| o.get("hist")).and_then(|v| v.as_str());
        let sig = o.and_then(|o| o.get("sig")).filter(|v| v.is_object());
        let l = self.pick_ref(s, at, hist, sig, faces)?;
        if l.len() == 1 && kind_of(s) == if faces { "face" } else { "edge" } {
            self.refs.pin(Pin { r: s.to_string(), faces, hist: self.hist_of(l[0], faces), sig: self.sig(l[0], faces) });
        }
        Ok(l)
    }

    pub fn faces(&self, v: &Value) -> Result<Vec<At>, String> {
        let r = self.pick(v, true)?;
        if r.is_empty() {
            return Err("no face matches".into());
        }
        Ok(r)
    }
    pub fn edges(&self, v: &Value) -> Result<Vec<At>, String> {
        let r = self.pick(v, false)?;
        if r.is_empty() {
            return Err("no edge matches".into());
        }
        Ok(r)
    }

    fn pick(&self, v: &Value, faces: bool) -> Result<Vec<At>, String> {
        let mut out: Vec<At> = vec![];
        let mut push = |l: Vec<At>| {
            for a in l {
                if !out.contains(&a) {
                    out.push(a);
                }
            }
        };
        match v {
            Value::Null => return Err(format!("no {} given", if faces { "faces" } else { "edges" })),
            Value::Array(a) => {
                for x in a {
                    push(self.pick(x, faces)?);
                }
            }
            Value::String(s) => push(self.pick_pinned(s, None, faces)?),
            Value::Object(o) => {
                if let Some(s) = o.get("ref").and_then(|x| x.as_str()) {
                    push(self.pick_pinned(s, Some(o), faces)?);
                } else if let Some(f) = o.get("faces") {
                    let l = self.select_faces(f)?;
                    push(if faces { l } else { self.edges_of(&l) });
                } else if let Some(f) = o.get("edges") {
                    if faces {
                        return Err("faces are needed here, an edge selector was given".into());
                    }
                    push(self.select_edges(f)?);
                } else {
                    push(if faces { self.select_faces(v)? } else { self.select_edges(v)? });
                }
            }
            _ => return Err(format!("'{v}' is not a reference")),
        }
        Ok(out)
    }

    fn edges_of(&self, l: &[At]) -> Vec<At> {
        let mut r = vec![];
        for a in l {
            for e in &self.topo(a.body).faces[a.idx].edges {
                let x = At { body: a.body, idx: *e };
                if !r.contains(&x) {
                    r.push(x);
                }
            }
        }
        r.retain(|a| !matches!(self.topo(a.body).edges[a.idx].kind.as_str(), "seam" | "degenerate"));
        r
    }

    fn pick_name(&self, s: &str, at: Option<DVec3>, faces: bool) -> Result<Vec<At>, String> {
        let k = kind_of(s);
        let face = |s: &str| self.by_name::<()>(s, at, "face", |t| t.faces.iter().map(|f| (f.name.clone(), f.center)).collect());
        if faces {
            if k != "face" {
                return Err(format!("'{s}' is a {k}, a face is needed"));
            }
            return face(s);
        }
        match k {
            "edge" => self.by_name::<()>(s, at, "edge", |t| t.edges.iter().map(|e| (e.name.clone(), e.mid)).collect()),
            "face" if !faces && self.bodies.iter().any(|b| b.shape.topo().edges.iter().any(|e| e.hist.as_deref() == Some(s))) => {
                // a history key such as f2.e1.a names the edge that sketch vertex swept out
                let l: Vec<(At, DVec3)> = (0..self.bodies.len()).flat_map(|b| self.topo(b).edges.iter().enumerate().filter(|(_, e)| e.hist.as_deref() == Some(s)).map(|(idx, e)| (At { body: b, idx }, e.mid)).collect::<Vec<_>>()).collect();
                Ok(match at {
                    Some(p) if l.len() > 1 => l.iter().min_by(|a, b| a.1.distance(p).total_cmp(&b.1.distance(p))).map(|x| x.0).into_iter().collect(),
                    _ => l.into_iter().map(|x| x.0).collect(),
                })
            }
            "face" => {
                // an open edge of a surface is named after its only face (f2.face#3): its exact name means that one edge,
                // not every edge around the face of the same base name
                let exact: Vec<(At, DVec3)> = (0..self.bodies.len()).flat_map(|b| self.topo(b).edges.iter().enumerate().filter(|(_, e)| e.name == s).map(|(idx, e)| (At { body: b, idx }, e.mid)).collect::<Vec<_>>()).collect();
                if !exact.is_empty() {
                    return Ok(match at {
                        Some(p) if exact.len() > 1 => exact.iter().min_by(|a, b| a.1.distance(p).total_cmp(&b.1.distance(p))).map(|x| x.0).into_iter().collect(),
                        _ => exact.into_iter().map(|x| x.0).collect(),
                    });
                }
                let l = self.edges_of(&face(s)?); // all edges around a face
                // with a point: the edge of that face nearest to it
                Ok(match at {
                    Some(p) => l.into_iter().min_by(|a, b| self.topo(a.body).edges[a.idx].mid.distance(p).total_cmp(&self.topo(b.body).edges[b.idx].mid.distance(p))).into_iter().collect(),
                    None => l,
                })
            }
            _ => Err(format!("'{s}' is a vertex, an edge is needed")),
        }
    }

    pub fn vertex(&self, s: &str, at: Option<DVec3>) -> Result<DVec3, String> {
        let l = self.by_name::<()>(s, at, "vertex", |t| t.verts.iter().map(|v| (v.name.clone(), v.pos)).collect())?;
        Ok(self.topo(l[0].body).verts[l[0].idx].pos)
    }

    /// Direction given as `X`, `-Z`, `[x,y,z]` or any reference with an axis.
    pub fn dir(&self, v: &Value) -> Result<DVec3, String> {
        if let Some(d) = v.as_str().and_then(named_dir) {
            return Ok(d);
        }
        if let Some(d) = vec3(v) {
            return if d.length() > 1e-9 { Ok(d.normalize()) } else { Err("the direction is zero".into()) };
        }
        self.axis(v).map(|x| x.1)
    }

    fn common(&self, q: &Value, used: &mut Vec<&'static str>) -> Result<Vec<usize>, String> {
        used.extend(["body", "bodies", "feature", "of", "type", "nearest", "count", "max", "min", "limit", "radius", "parallel", "inside", "tol", "touching"]);
        let b = if !q["body"].is_null() { &q["body"] } else { &q["bodies"] };
        self.bodies_of(b)
    }

    fn finish(&self, q: &Value, mut l: Vec<(At, DVec3)>) -> Result<Vec<At>, String> {
        let tol = q["tol"].as_f64().unwrap_or(1e-3);
        for (k, sign) in [("max", 1.0), ("min", -1.0)] {
            if !q[k].is_null() {
                let d = self.dir(&q[k])? * sign;
                let m = l.iter().map(|x| x.1.dot(d)).fold(f64::NEG_INFINITY, f64::max);
                l.retain(|x| x.1.dot(d) > m - tol);
            }
        }
        if let Some(a) = q["inside"].as_array().filter(|a| a.len() == 2) {
            let (lo, hi) = (vec3(&a[0]).ok_or("'inside' is [[x,y,z],[x,y,z]]")?, vec3(&a[1]).ok_or("'inside' is [[x,y,z],[x,y,z]]")?);
            l.retain(|x| x.1.cmpge(lo - tol).all() && x.1.cmple(hi + tol).all());
        }
        if !q["nearest"].is_null() {
            let p = vec3(&q["nearest"]).ok_or("'nearest' must be [x, y, z]")?;
            l.sort_by(|a, b| a.1.distance(p).total_cmp(&b.1.distance(p)));
            l.truncate(q["count"].as_u64().unwrap_or(1) as usize);
        }
        if let Some(n) = q["limit"].as_u64() {
            l.truncate(n as usize);
        }
        Ok(l.into_iter().map(|x| x.0).collect())
    }

    fn check_keys(q: &Value, used: &[&str]) -> Result<(), String> {
        if let Some(o) = q.as_object() {
            for k in o.keys() {
                if !used.contains(&k.as_str()) {
                    return Err(format!("unknown selector key '{k}'. Known: {}", used.join(", ")));
                }
            }
        }
        Ok(())
    }

    pub fn select_faces(&self, q: &Value) -> Result<Vec<At>, String> {
        if q.as_str() == Some("all") || q.is_null() {
            return Ok((0..self.bodies.len()).flat_map(|b| (0..self.topo(b).faces.len()).map(move |idx| At { body: b, idx })).collect());
        }
        if !q.is_object() {
            return self.pick(q, true);
        }
        let mut used = vec!["normal", "area", "hole", "not"];
        let bodies = self.common(q, &mut used)?;
        Self::check_keys(q, &used)?;
        let nrm = if q["normal"].is_null() { None } else { Some(self.dir(&q["normal"])?) };
        let par = if q["parallel"].is_null() { None } else { Some(self.dir(&q["parallel"])?) };
        let not = if q["not"].is_null() { vec![] } else { self.pick(&q["not"], true)? };
        let mut l = vec![];
        for b in bodies {
            for (idx, f) in self.topo(b).faces.iter().enumerate() {
                let ok = match_feature(&f.name, q, self)
                    && match_str(&q["type"], &f.kind)
                    && match_num(&q["radius"], f.radius)?
                    && match_num(&q["area"], Some(f.area))?
                    && q["hole"].as_bool().is_none_or(|h| h == f.inner)
                    && nrm.is_none_or(|n| f.kind == "plane" && f.normal.dot(n) > 0.9999)
                    && par.is_none_or(|n| if f.kind == "plane" { f.normal.dot(n).abs() < 1e-4 } else { f.axis.is_some_and(|a| a.dot(n).abs() > 0.9999) })
                    && !not.contains(&At { body: b, idx });
                if ok {
                    l.push((At { body: b, idx }, f.center));
                }
            }
        }
        self.finish(q, l)
    }

    pub fn select_edges(&self, q: &Value) -> Result<Vec<At>, String> {
        if q.as_str() == Some("all") || q.is_null() {
            return self.select_edges(&serde_json::json!({}));
        }
        if !q.is_object() {
            return self.pick(q, false);
        }
        let mut used = vec!["convex", "concave", "length", "between", "perpendicular", "not", "smooth"];
        let bodies = self.common(q, &mut used)?;
        Self::check_keys(q, &used)?;
        let par = if q["parallel"].is_null() { None } else { Some(self.dir(&q["parallel"])?) };
        let perp = if q["perpendicular"].is_null() { None } else { Some(self.dir(&q["perpendicular"])?) };
        let of = if q["of"].is_null() { None } else { Some(self.pick(&q["of"], true)?) };
        let between = match q["between"].as_array() {
            Some(a) if a.len() == 2 => Some((self.pick(&a[0], true)?, self.pick(&a[1], true)?)),
            Some(_) => return Err("'between' needs two face references".into()),
            None => None,
        };
        let not = if q["not"].is_null() { vec![] } else { self.pick(&q["not"], false)? };
        let mut l = vec![];
        for b in bodies {
            for (idx, e) in self.topo(b).edges.iter().enumerate() {
                if matches!(e.kind.as_str(), "seam" | "degenerate") {
                    continue;
                }
                let has = |fs: &Vec<At>| e.faces.iter().any(|f| fs.contains(&At { body: b, idx: *f }));
                let line = e.kind == "line";
                let ok = match_feature(&e.name, q, self)
                    && match_str(&q["type"], &e.kind)
                    && match_num(&q["radius"], e.radius)?
                    && match_num(&q["length"], Some(e.length))?
                    && q["convex"].as_bool().is_none_or(|c| c == (e.convexity == "convex"))
                    && q["concave"].as_bool().is_none_or(|c| c == (e.convexity == "concave"))
                    && (q["smooth"].as_bool().unwrap_or(false) || e.convexity != "smooth")
                    && par.is_none_or(|d| line && e.dir.is_some_and(|x| x.dot(d).abs() > 0.9999))
                    && perp.is_none_or(|d| e.dir.is_some_and(|x| if line { x.dot(d).abs() < 1e-4 } else { x.dot(d).abs() > 0.9999 }))
                    && of.as_ref().is_none_or(has)
                    && between.as_ref().is_none_or(|(x, y)| has(x) && has(y))
                    && !not.contains(&At { body: b, idx });
                if ok {
                    l.push((At { body: b, idx }, e.mid));
                }
            }
        }
        self.finish(q, l)
    }

    // --- planes, axes, points
    pub fn plane(&self, v: &Value) -> Result<Frame, String> {
        if let Some(s) = v.as_str().or(v["ref"].as_str()) {
            match s.to_ascii_uppercase().as_str() {
                "XY" | "TOP" => return Ok(Frame::XY),
                "XZ" | "FRONT" => return Ok(Frame::XZ),
                "YZ" | "RIGHT" => return Ok(Frame::YZ),
                "YX" | "BOTTOM" | "-XY" => return Ok(Frame::XY.flipped()),
                "ZX" | "BACK" | "-XZ" => return Ok(Frame { o: DVec3::ZERO, x: -DVec3::X, y: DVec3::Z, z: DVec3::Y }),
                "ZY" | "LEFT" | "-YZ" => return Ok(Frame { o: DVec3::ZERO, x: -DVec3::Y, y: DVec3::Z, z: -DVec3::X }),
                _ => {}
            }
            let id = self.fid(s);
            match self.datums.get(id) {
                Some(Datum::Plane(f)) => return Ok(*f),
                Some(_) => return Err(format!("'{s}' is not a plane")),
                None => {}
            }
            if let Some(k) = self.sketches.get(id) {
                return Ok(k.frame);
            }
        }
        if let Some(o) = v.as_object() {
            if let Some(n) = o.get("normal").filter(|_| o.contains_key("origin")) {
                let z = self.dir(n)?;
                let p = vec3(&o["origin"]).ok_or("'origin' must be [x, y, z]")?;
                return Ok(match o.get("x").and_then(vec3) {
                    Some(x) => Frame::from_zx(p, z, x),
                    None => Frame::from_normal(p, z),
                });
            }
        }
        let l = self.faces(v).map_err(|e| format!("plane: {e}"))?;
        let f = &self.topo(l[0].body).faces[l[0].idx];
        if f.kind != "plane" {
            return Err(format!("face '{}' is a {}, a flat face is needed", f.name, f.kind));
        }
        // the origin is the projection of the model origin, so that coordinates on a face match the model
        let o = f.normal * f.center.dot(f.normal);
        Ok(Frame::from_normal(o, f.normal))
    }

    pub fn axis(&self, v: &Value) -> Result<(DVec3, DVec3), String> {
        if let Some(s) = v.as_str().or(v["ref"].as_str()) {
            if let Some(d) = named_dir(s) {
                return Ok((DVec3::ZERO, d));
            }
            let id = self.fid(s);
            match self.datums.get(id) {
                Some(Datum::Axis(o, d)) => return Ok((*o, *d)),
                Some(Datum::Plane(f)) => return Ok((f.o, f.z)),
                _ => {}
            }
            if let Some((f, e)) = s.split_once('.') {
                if let Some(k) = self.sketches.get(self.fid(f)) {
                    if e == "x" {
                        return Ok((k.frame.o, k.frame.x));
                    }
                    if e == "y" {
                        return Ok((k.frame.o, k.frame.y));
                    }
                    let en = k.solved.ent(e).ok_or_else(|| format!("sketch '{f}' has no entity '{e}'"))?;
                    return match en.curves.first() {
                        Some(tenon_kernel::Curve::Line { a, b }) => {
                            let (p, q) = (k.frame.at(a[0], a[1]), k.frame.at(b[0], b[1]));
                            Ok((p, (q - p).normalize()))
                        }
                        Some(tenon_kernel::Curve::Circle { c, .. } | tenon_kernel::Curve::Arc { c, .. }) => Ok((k.frame.at(c[0], c[1]), k.frame.z)),
                        _ => Err(format!("'{s}' does not define an axis")),
                    };
                }
            }
            return match kind_of(s) {
                "edge" => {
                    let l = self.pick_name(s, v.get("at").and_then(vec3), false)?;
                    let e = &self.topo(l[0].body).edges[l[0].idx];
                    match (e.kind.as_str(), e.dir) {
                        ("line", Some(d)) => Ok((e.start, d)),
                        (_, Some(d)) => Ok((e.origin.unwrap_or(e.mid), d)),
                        _ => Err(format!("edge '{s}' does not define an axis")),
                    }
                }
                _ => {
                    let l = self.pick_name(s, v.get("at").and_then(vec3), true)?;
                    self.face_axis(l[0])
                }
            };
        }
        if let Some(o) = v.as_object() {
            if let (Some(p), Some(d)) = (o.get("origin").and_then(vec3), o.get("dir")) {
                return Ok((p, self.dir(d)?));
            }
            if o.contains_key("edges") {
                let l = self.edges(v)?;
                let e = &self.topo(l[0].body).edges[l[0].idx];
                return e.dir.map(|d| (e.origin.unwrap_or(e.start), d)).ok_or_else(|| "the selected edge does not define an axis".into());
            }
            return self.face_axis(self.faces(v)?[0]);
        }
        if let Some(d) = vec3(v) {
            return Ok((DVec3::ZERO, d.normalize()));
        }
        Err(format!("'{v}' is not an axis. Use X, Y, Z, a datum axis, a sketch line like f1.e2, an edge or a cylindrical face"))
    }
    fn face_axis(&self, a: At) -> Result<(DVec3, DVec3), String> {
        let t = self.topo(a.body);
        let f = &t.faces[a.idx];
        match (f.axis, f.origin) {
            (Some(d), Some(o)) => Ok((o, d)),
            _ if f.kind == "plane" => Ok((f.center, f.normal)),
            _ => Err(format!("face '{}' ({}) does not define an axis", f.name, f.kind)),
        }
    }

    /// A point: [x,y,z], a vertex, the centre of a circular edge or hole, a sketch point, a datum.
    pub fn point(&self, v: &Value) -> Result<DVec3, String> {
        if let Some(p) = vec3(v) {
            return Ok(p);
        }
        let Some(s) = v.as_str().or(v["ref"].as_str()) else {
            if v["faces"].is_object() || v["edges"].is_object() {
                return self.frame_of(v).map(|f| f.o);
            }
            return Err(format!("'{v}' is not a point"));
        };
        if s.eq_ignore_ascii_case("origin") || s == "O" {
            return Ok(DVec3::ZERO);
        }
        if let Some(Datum::Point(p)) = self.datums.get(self.fid(s)) {
            return Ok(*p);
        }
        if let Some((f, e)) = s.split_once('.') {
            if let Some(k) = self.sketches.get(self.fid(f)) {
                let p = k.solved.point(e).ok_or_else(|| format!("sketch '{f}' has no point '{e}'"))?;
                return Ok(k.frame.at(p[0], p[1]));
            }
        }
        if kind_of(s) == "vertex" {
            return self.vertex(s, v.get("at").and_then(vec3));
        }
        self.frame_of(v).map(|f| f.o)
    }

    /// Frame of a mate connector: z is the outward normal or the axis, the origin is the natural centre.
    pub fn frame_of(&self, v: &Value) -> Result<Frame, String> {
        if let Some(p) = vec3(v) {
            return Ok(Frame { o: p, ..Frame::XY });
        }
        let sref = v.as_str().or(v["ref"].as_str());
        if let Some(s) = sref {
            if s.eq_ignore_ascii_case("origin") || s == "O" {
                return Ok(Frame::XY);
            }
            if let Some(d) = named_dir(s) {
                return Ok(Frame::from_normal(DVec3::ZERO, d));
            }
            match self.datums.get(self.fid(s)) {
                Some(Datum::Plane(f)) => return Ok(*f),
                Some(Datum::Axis(o, d)) => return Ok(Frame::from_normal(*o, *d)),
                Some(Datum::Point(p)) => return Ok(Frame { o: *p, ..Frame::XY }),
                None => {}
            }
            if matches!(s.to_ascii_uppercase().as_str(), "XY" | "XZ" | "YZ" | "TOP" | "FRONT" | "RIGHT" | "LEFT" | "BACK" | "BOTTOM") {
                return self.plane(v);
            }
            if let Some((f, e)) = s.split_once('.') {
                if let Some(k) = self.sketches.get(self.fid(f)) {
                    let p = k.solved.point(e).ok_or_else(|| format!("sketch '{f}' has no point '{e}'"))?;
                    return Ok(Frame { o: k.frame.at(p[0], p[1]), ..k.frame });
                }
            }
            if kind_of(s) == "vertex" {
                return Ok(Frame { o: self.vertex(s, v.get("at").and_then(vec3))?, ..Frame::XY });
            }
        }
        let is_edge = sref.is_some_and(|s| kind_of(s) == "edge") || v["edges"].is_object();
        if is_edge {
            let l = self.edges(v)?;
            let t = self.topo(l[0].body);
            let e = &t.edges[l[0].idx];
            if let (Some(o), Some(d)) = (e.origin, e.dir) {
                // circular edge: z points away from the material, along the flat neighbour
                let z = e.faces.iter().map(|f| &t.faces[*f]).find(|f| f.kind == "plane" && f.normal.dot(d).abs() > 0.999).map_or(d, |f| f.normal);
                return Ok(Frame::from_normal(o, z));
            }
            return Ok(Frame::from_normal(e.mid, e.dir.unwrap_or(DVec3::Z)));
        }
        let a = self.faces(v)?[0];
        let t = self.topo(a.body);
        let f = &t.faces[a.idx];
        Ok(match (f.kind.as_str(), f.axis, f.origin) {
            ("cylinder" | "cone", Some(d), Some(o)) => Frame::from_normal(o + d * (f.center - o).dot(d), d),
            ("sphere" | "torus", Some(d), Some(o)) => Frame::from_normal(o, d),
            _ => Frame::from_normal(f.center, f.normal),
        })
    }

    /// Groups faces or edges by body.
    pub fn group(l: &[At]) -> BTreeMap<usize, Vec<usize>> {
        let mut m: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
        for a in l {
            m.entry(a.body).or_default().push(a.idx);
        }
        m
    }

    pub fn bounds(&self) -> (DVec3, DVec3) {
        let (mut lo, mut hi) = (DVec3::splat(f64::INFINITY), DVec3::splat(f64::NEG_INFINITY));
        for b in &self.bodies {
            let p = b.shape.props();
            lo = lo.min(p.min);
            hi = hi.max(p.max);
        }
        if lo.x > hi.x {
            (DVec3::ZERO, DVec3::ZERO)
        } else {
            (lo, hi)
        }
    }
}

fn match_feature(name: &str, q: &Value, st: &State) -> bool {
    match q["feature"].as_str() {
        Some(f) => {
            let id = st.fid(f);
            name.split(['|', '&']).any(|p| p.starts_with(&format!("{id}.")) || p.starts_with(&format!("{id}(")))
        }
        None => true,
    }
}
fn match_str(q: &Value, s: &str) -> bool {
    match q {
        Value::String(x) => x == s || (x == "circle" && s == "arc" && false),
        Value::Array(a) => a.iter().any(|x| x.as_str() == Some(s)),
        _ => true,
    }
}
/// A number means equality within 0.001; `{"gt": 1, "lt": 5}` is a range.
fn match_num(q: &Value, v: Option<f64>) -> Result<bool, String> {
    match q {
        Value::Null => Ok(true),
        Value::Number(n) => Ok(v.is_some_and(|v| (v - n.as_f64().unwrap_or(0.0)).abs() < 1e-3)),
        Value::Object(o) => {
            let Some(v) = v else { return Ok(false) };
            for (k, x) in o {
                let x = x.as_f64().ok_or("range limits must be numbers")?;
                let ok = match k.as_str() {
                    "gt" | "min" | ">" => v > x - 1e-9,
                    "lt" | "max" | "<" => v < x + 1e-9,
                    _ => return Err(format!("unknown range key '{k}' (gt, lt)")),
                };
                if !ok {
                    return Ok(false);
                }
            }
            Ok(true)
        }
        _ => Err(format!("'{q}' is not a number or a range")),
    }
}
