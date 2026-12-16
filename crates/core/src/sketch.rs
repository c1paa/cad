//! Sketches: entities and constraints as stored in the document, solved into kernel curves.
//!
//! Coordinates are numbers (free, moved by the solver) or expressions (driven, never moved).
//! Points are addressed as `e1.a`, `e1.b`, `e1.c`; `o` is the origin, `x` and `y` are the axes.
use crate::expr::Scope;
use crate::solver::*;
use serde::Serialize;
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, HashMap};
use tenon_kernel::Curve;

pub type Items = Vec<(String, Value)>;

#[derive(Clone, Debug, Serialize)]
pub struct SolvedEnt {
    pub id: String,
    #[serde(rename = "type")]
    pub ty: String,
    pub construction: bool,
    pub external: bool,
    pub curves: Vec<Curve>,
    pub points: BTreeMap<String, [f64; 2]>,
    /// nothing is left that could move it
    pub fixed: bool,
    /// the shape it is part of (a slot, a polygon, a rectangle): {id, shape, n, flats, role}
    #[serde(skip_serializing_if = "Option::is_none")]
    pub group: Option<Value>,
}

#[derive(Clone, Debug, Serialize)]
pub struct SolvedCon {
    pub id: String,
    #[serde(rename = "type")]
    pub ty: String,
    pub of: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub value: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub expr: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub problem: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub at: Option<Value>,
    pub driven: bool,
    /// false when switched off with `active: false`: kept in the document, left out of the solve (decisions/0034)
    pub active: bool,
    /// held by the program, not shown (the offsets of a pattern)
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub hidden: bool,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct Solved {
    pub ents: Vec<SolvedEnt>,
    pub cons: Vec<SolvedCon>,
    pub dof: usize,
    pub solved: bool,
    pub errors: Vec<String>,
    /// constraint ids that depend on each other, one list per dependency
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub groups: Vec<Vec<String>>,
    /// constraint ids to remove, one per group; `redundant:` ones can go with `sketch_edit {remove_redundant: true}`
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub suggest: Vec<String>,
    /// why a dragged entity did not move: it is blocked (decisions/0034)
    #[serde(skip_serializing_if = "Option::is_none")]
    pub held: Option<String>,
    /// entity values with solved coordinates, for storing back
    #[serde(skip)]
    pub store: Items,
    /// constraint fields to store back (angle branch)
    #[serde(skip)]
    pub store_cons: Items,
    /// the solver algorithm that worked ("lm", "dogleg", "bfgs", "augmented"; "" when something failed), for tests
    #[serde(skip)]
    pub method: &'static str,
}

impl Solved {
    pub fn curves(&self) -> Vec<(String, Curve)> {
        self.ents.iter().filter(|e| !e.construction).flat_map(|e| e.curves.iter().map(|c| (e.id.clone(), c.clone()))).collect()
    }
    pub fn ent(&self, id: &str) -> Option<&SolvedEnt> {
        self.ents.iter().find(|e| e.id == id)
    }
    pub fn point(&self, r: &str) -> Option<[f64; 2]> {
        if r == "o" {
            return Some([0.0; 2]);
        }
        // `e5.3.c` is a point of the curve `e5.3` of a section (decisions/0050)
        let (e, p) = match r.rsplit_once('.') {
            Some((e, p)) if self.ent(e).is_some() => (e, p),
            _ if self.ent(r).is_some() => (r, "p"),
            _ => r.split_once('.').unwrap_or((r, "p")),
        };
        let e = self.ent(e)?;
        e.points.get(p).or_else(|| e.points.get("c")).copied()
    }
}

struct Ent {
    id: String,
    ty: String,
    pts: BTreeMap<String, Pt>,
    rad: Option<Rad>,
    rv: Option<usize>,
    rb: Option<usize>,
    extra: Option<Curve>,
    /// a B-spline with its poles in the solver: its index in `System::splines`
    spl: Option<usize>,
    val: Map<String, Value>,
    external: bool,
}

struct B<'a> {
    s: System,
    ents: HashMap<String, usize>,
    list: Vec<Ent>,
    scope: &'a Scope,
    o: Pt,
    ax: Pt,
    ay: Pt,
    /// per check of the solver: what to tell when a solution would break it, or the constraint it guards
    checks: Vec<Result<String, usize>>,
    /// `ref` entities with `mode: intersection`: what they cut and how many curves came out (decisions/0050)
    sections: HashMap<String, (String, usize)>,
}

impl B<'_> {
    fn check(&mut self, c: Check, why: Result<String, usize>) {
        self.s.check(c);
        self.checks.push(why);
    }
}

fn round7(v: f64) -> Value {
    let r = (v * 1e7).round() / 1e7;
    json!(if r == 0.0 { 0.0 } else { r })
}

impl B<'_> {
    fn coord(&mut self, v: &Value, fixed: bool) -> Result<usize, String> {
        let n = self.scope.num(v)?;
        let i = self.s.var(n);
        if fixed || v.is_string() {
            self.s.fix(i);
        }
        Ok(i)
    }
    fn point(&mut self, v: &Value, fixed: bool, what: &str) -> Result<Pt, String> {
        let a = v.as_array().filter(|a| a.len() >= 2).ok_or_else(|| format!("'{what}' must be [x, y]"))?;
        let i = self.coord(&a[0], fixed)?;
        self.coord(&a[1], fixed)?;
        Ok(i)
    }
    fn fixed_point(&mut self, p: [f64; 2]) -> Pt {
        let i = self.s.point(p);
        self.s.fix(i);
        self.s.fix(i + 1);
        i
    }

    fn ent<'b>(&'b self, r: &str) -> Result<&'b Ent, String> {
        self.ents.get(r).map(|i| &self.list[*i]).ok_or_else(|| match r.split_once('.').and_then(|(s, _)| self.sections.get(s).map(|x| (s, x))) {
            // a curve of a section that is gone after the body changed: the constraints on it tell so
            Some((s, (body, n))) => {
                let has = match n {
                    0 => "nothing now".to_string(),
                    1 => format!("only {s}.0"),
                    _ => format!("{s}.0 to {s}.{}", n - 1),
                };
                format!("the section of {body} no longer has {r}; it has {has}: tie the constraint to one of them or remove it")
            }
            None => format!("no sketch entity '{r}'"),
        })
    }
    /// Splits a reference into an entity and a point: `e1.a`, `e1`, and for the curves of a section `e5.3` and `e5.3.c`.
    fn split_ref<'r>(&self, r: &'r str) -> (&'r str, &'r str) {
        if self.ents.contains_key(r) {
            return (r, "");
        }
        match r.split_once('.') {
            Some((s, k)) if self.sections.contains_key(s) => if k.contains('.') { r.rsplit_once('.').unwrap() } else { (r, "") },
            Some(x) => x,
            None => (r, ""),
        }
    }
    fn pt(&self, r: &str) -> Result<Pt, String> {
        if r == "o" || r == "origin" {
            return Ok(self.o);
        }
        let (e, p) = self.split_ref(r);
        let en = self.ent(e)?;
        if p.is_empty() {
            return match en.ty.as_str() {
                "point" => Ok(en.pts["p"]),
                "circle" | "arc" | "ellipse" => Ok(en.pts["c"]),
                _ => Err(format!("'{r}' is not a point; use {}", en.pts.keys().map(|k| format!("{e}.{k}")).collect::<Vec<_>>().join(", "))),
            };
        }
        en.pts.get(p).copied().ok_or_else(|| format!("'{e}' ({}) has no point '{p}'; it has {}", en.ty, en.pts.keys().cloned().collect::<Vec<_>>().join(", ")))
    }
    fn is_pt(&self, r: &str) -> bool {
        r == "o" || r == "origin" || !self.split_ref(r).1.is_empty() || self.ent(r).is_ok_and(|e| e.ty == "point")
    }
    fn line(&self, r: &str) -> Result<(Pt, Pt), String> {
        match r {
            "x" | "X" => Ok((self.o, self.ax)),
            "y" | "Y" => Ok((self.o, self.ay)),
            _ => {
                let e = self.ent(r)?;
                if e.ty == "line" {
                    Ok((e.pts["a"], e.pts["b"]))
                } else {
                    Err(format!("'{r}' is a {}, a line is needed", e.ty))
                }
            }
        }
    }
    fn is_line(&self, r: &str) -> bool {
        self.line(r).is_ok()
    }
    fn circle(&self, r: &str) -> Result<(Pt, Rad), String> {
        let e = self.ent(r)?;
        e.rad.map(|q| (e.pts["c"], q)).ok_or_else(|| format!("'{r}' is a {}, a circle or an arc is needed", e.ty))
    }
    /// centre, end of the major semi-axis, minor semi-axis
    fn ellipse(&self, r: &str) -> Result<(Pt, Pt, usize), String> {
        let e = self.ent(r)?;
        match (e.ty.as_str(), e.rb) {
            ("ellipse", Some(rb)) => Ok((e.pts["c"], e.pts["m"], rb)),
            _ => Err(format!("'{r}' is a {}, an ellipse is needed", e.ty)),
        }
    }
    fn is_ellipse(&self, r: &str) -> bool {
        self.ellipse(r).is_ok()
    }
    /// the radius of a circle or an arc, the minor semi-axis of an ellipse
    fn radius_of(&self, r: &str) -> Result<Rad, String> {
        match self.ellipse(r) {
            Ok((_, _, rb)) => Ok(Rad::Var(rb)),
            Err(_) => self.circle(r).map(|c| c.1).map_err(|_| format!("'{r}' is a {}, a circle, an arc or an ellipse is needed", self.ent(r).map_or("line", |e| e.ty.as_str()))),
        }
    }
    /// a B-spline whose poles are in the solver (decisions/0048)
    fn spline(&self, r: &str) -> Option<usize> {
        self.ent(r).ok().and_then(|e| e.spl)
    }
    /// The parameter of the point of a spline nearest a place.
    fn nearest_u(&self, s: usize, at: [f64; 2]) -> f64 {
        let sp = &self.s.splines[s];
        let ((t0, t1), n) = (sp.range(), (sp.poles.len() * 16).clamp(64, 4000));
        let far = |t: f64| {
            let q = self.s.curve_point(Curve2::BSpline { s, u: 0 }, t);
            (q[0] - at[0]).hypot(q[1] - at[1])
        };
        let mut t = (0..=n).map(|k| t0 + (t1 - t0) * k as f64 / n as f64).min_by(|x, y| far(*x).total_cmp(&far(*y))).unwrap();
        // closer between the neighbouring samples
        let mut h = (t1 - t0) / n as f64;
        for _ in 0..30 {
            h *= 0.5;
            t = [t - h, t, t + h].into_iter().map(|x| x.clamp(t0, t1)).min_by(|x, y| far(*x).total_cmp(&far(*y))).unwrap();
        }
        t
    }
    /// How many free values one equation of a curve takes in the solver, and whether its normal needs the point
    /// (`solver::W` bounds them; decisions/0048).
    fn width(&self, k: Curve2) -> (usize, bool) {
        match k {
            Curve2::Line(..) => (4, false),
            Curve2::Circle(..) | Curve2::Arc(..) => (2, true),
            Curve2::Ellipse { .. } => (5, true),
            Curve2::BSpline { s, u } => (2 * (self.s.splines[s].degree + 1) + !self.s.fixed[self.s.root(u)] as usize, false),
        }
    }
    /// any curve, for the residuals that take every kind (decisions/0047)
    fn curve2(&self, r: &str) -> Result<Curve2, String> {
        if let Ok((a, q)) = self.line(r) {
            return Ok(Curve2::Line(a, q));
        }
        if let Ok((c, m, rb)) = self.ellipse(r) {
            return Ok(Curve2::Ellipse { c, m, rb });
        }
        let e = self.ent(r)?;
        match e.ty.as_str() {
            "circle" => Ok(Curve2::Circle(e.pts["c"], e.rad.unwrap())),
            "arc" => Ok(Curve2::Arc(e.pts["c"], e.pts["a"], e.pts["b"])),
            t => Err(format!("'{r}' is a {t}: a line, circle, arc or ellipse is needed")),
        }
    }
}

/// The geometry a `ref` entity brings in, given the whole entity: one curve for a projection, every curve of the section
/// for `mode: intersection` (decisions/0050).
pub type Ext<'a> = &'a dyn Fn(&Value) -> Result<Vec<Curve>, String>;

pub const DIMS: [&str; 6] = ["distance", "distance_x", "distance_y", "angle", "radius", "diameter"];

/// Solves a sketch. `pull` drags a point towards a position.
pub fn solve(ents: &Items, cons: &Items, scope: &Scope, ext: Ext, pull: Option<(&str, [f64; 2])>) -> Solved {
    let mut out = Solved::default();
    let mut b = B { s: System::default(), ents: HashMap::new(), list: vec![], scope, o: 0, ax: 0, ay: 0, checks: vec![], sections: HashMap::new() };
    b.s.quick = pull.is_some();
    b.o = b.fixed_point([0., 0.]);
    b.ax = b.fixed_point([1., 0.]);
    b.ay = b.fixed_point([0., 1.]);

    for (id, v) in ents {
        if v["type"] == "ref" && v["mode"] == "intersection" {
            // every curve of the section is an entity of its own, `e5.0`, `e5.1`, ... in the order of their centres
            let what = v["ref"].as_str().or(v["ref"]["ref"].as_str()).unwrap_or("the body").to_string();
            let cs = match ext(v) {
                Ok(c) => c,
                Err(e) => {
                    out.errors.push(format!("{id}: {e}"));
                    vec![]
                }
            };
            let cs = section_order(cs);
            b.sections.insert(id.clone(), (what, cs.len()));
            for (k, c) in cs.iter().enumerate() {
                let mut e = Ent { id: format!("{id}.{k}"), ty: "ref".into(), pts: BTreeMap::new(), rad: None, rv: None, rb: None, extra: None, spl: None, val: v.as_object().cloned().unwrap_or_default(), external: true };
                ref_ent(&mut b, &mut e, c);
                b.ents.insert(e.id.clone(), b.list.len());
                b.list.push(e);
            }
            continue;
        }
        match build(&mut b, id, v, ext) {
            Ok(e) => {
                b.ents.insert(id.clone(), b.list.len());
                b.list.push(e);
            }
            Err(e) => out.errors.push(format!("{id}: {e}")),
        }
    }
    let arcs: Vec<(Pt, Pt, Pt)> = b.list.iter().filter(|e| e.ty == "arc").map(|e| (e.pts["c"], e.pts["a"], e.pts["b"])).collect();

    let of = |v: &Value| -> Vec<String> {
        match &v["of"] {
            Value::Array(a) => a.iter().filter_map(|x| x.as_str().map(String::from)).collect(),
            Value::String(s) => vec![s.clone()],
            _ => vec![],
        }
    };
    let mut problems: BTreeMap<usize, String> = BTreeMap::new();
    let mut vals: Vec<Option<f64>> = vec![None; cons.len()];
    let none = usize::MAX;

    // fixing first, then merging of points, then equations; switched-off constraints take no part at all
    for (i, (_, v)) in cons.iter().enumerate() {
        if v["type"] == "fix" && active(v) {
            for r in of(v) {
                let ids: Result<Vec<usize>, String> = if b.is_pt(&r) {
                    b.pt(&r).map(|p| vec![p, p + 1])
                } else {
                    b.ent(&r).map(|e| e.pts.values().flat_map(|p| [*p, *p + 1]).chain(e.rv).chain(e.rb).collect())
                };
                match ids {
                    Ok(l) => l.into_iter().for_each(|x| b.s.fix(x)),
                    Err(e) => drop(problems.insert(i, e)),
                }
            }
        }
    }
    // a block holds every free parameter of whole entities where they are (decisions/0034); after `fix`, so that
    // what a block alone holds is known: those are the values that move when the block's shape is dragged
    let group_of = |e: &Ent| e.val.get("group").and_then(|g| g["id"].as_str()).map(String::from);
    let dragged_group = pull.and_then(|(r, _)| r.strip_prefix("g:"));
    let mut by_block: Vec<(usize, usize)> = vec![]; // coordinates (variable, axis) a block holds in the dragged shape
    let mut blocked: HashMap<String, String> = HashMap::new(); // entity -> the block holding it
    for (i, (cid, v)) in cons.iter().enumerate() {
        if v["type"] != "block" || !active(v) {
            continue;
        }
        let o = of(v);
        if o.is_empty() {
            problems.insert(i, "'block' has no elements in 'of'; give whole entities such as [\"e3\"]".into());
        }
        for r in o {
            let e = match b.ents.get(&r) {
                Some(k) => &b.list[*k],
                None if r.contains('.') || r == "o" || r == "origin" => {
                    problems.insert(i, format!("'block' holds whole entities, '{r}' is a point; use {} or hold one point with type 'fix'", r.split('.').next().unwrap_or(&r)));
                    continue;
                }
                None => {
                    problems.insert(i, format!("no sketch entity '{r}'"));
                    continue;
                }
            };
            let moves = dragged_group.is_some() && group_of(e).as_deref() == dragged_group;
            let coords: Vec<(usize, usize)> = e.pts.values().flat_map(|p| [(*p, 0), (*p + 1, 1)]).collect();
            let sizes: Vec<usize> = e.rv.into_iter().chain(e.rb).collect();
            for (x, k) in coords {
                if moves && !b.s.fixed[b.s.root(x)] {
                    by_block.push((x, k));
                }
                b.s.fix(x);
            }
            sizes.into_iter().for_each(|x| b.s.fix(x));
            blocked.entry(e.id.clone()).or_insert_with(|| cid.clone());
        }
    }
    let mut on_circle: Vec<(Pt, Pt, String)> = vec![]; // point, circle centre, the circle
    for (i, (_, v)) in cons.iter().enumerate() {
        if !active(v) {
            continue;
        }
        let o = of(v);
        let ty = v["type"].as_str().unwrap_or("");
        let pair: Option<Result<(Pt, Pt), String>> = match ty {
            "coincident" if o.len() == 2 && b.is_pt(&o[0]) && b.is_pt(&o[1]) => Some(b.pt(&o[0]).and_then(|p| Ok((p, b.pt(&o[1])?)))),
            "concentric" if o.len() == 2 => Some(b.pt(&o[0]).and_then(|p| Ok((p, b.pt(&o[1])?)))),
            _ => None,
        };
        match pair {
            Some(Ok((p, q))) => match b.s.merge(p, q) {
                Ok(true) => {}
                Ok(false) => drop(problems.insert(i, format!("redundant: the points already coincide; remove {}", cons[i].0))),
                Err(()) => drop(problems.insert(i, "conflict: both points are fixed at different places".into())),
            },
            Some(Err(e)) => drop(problems.insert(i, e)),
            None => {}
        }
        if ty == "coincident" && o.len() == 2 {
            for (p, c) in [(&o[0], &o[1]), (&o[1], &o[0])] {
                if b.is_pt(p) && !b.is_pt(c) {
                    if let (Ok(p), Ok((q, _))) = (b.pt(p), b.circle(c)) {
                        on_circle.push((p, q, c.clone()));
                    } else if let (Ok(p), Ok((q, _, _))) = (b.pt(p), b.ellipse(c)) {
                        on_circle.push((p, q, c.clone()));
                    }
                }
            }
        }
    }
    for (c, p, q) in arcs {
        let all = [c, c + 1, p, p + 1, q, q + 1].iter().all(|v| b.s.fixed[b.s.root(*v)]);
        if !all {
            b.s.add(Res::EqLen(c, p, c, q), none);
        }
    }
    // the ends of an arc of an ellipse stay on it
    let ends: Vec<(Curve2, Pt)> = b.list.iter().filter(|e| e.ty == "ellipse" && e.pts.contains_key("a")).flat_map(|e| {
        let k = Curve2::Ellipse { c: e.pts["c"], m: e.pts["m"], rb: e.rb.unwrap() };
        [(k, e.pts["a"]), (k, e.pts["b"])]
    }).collect();
    for (k, p) in ends {
        let Curve2::Ellipse { c, m, rb } = k else { continue };
        if ![c, c + 1, m, m + 1, rb, p, p + 1].iter().all(|v| b.s.fixed[b.s.root(*v)]) {
            b.s.add(Res::OnCurve(p, k, None), none);
        }
    }
    // what a solution must not do to the geometry (decisions/0005): checked after the solver converges
    let mut checks = vec![];
    for e in &b.list {
        let id = &e.id;
        match e.ty.as_str() {
            "line" if !b.s.same_point(e.pts["a"], e.pts["b"]) => {
                checks.push((Check::MinLen(e.pts["a"], e.pts["b"]), format!("line {id} would shrink to nothing; change its length or what ties its ends")))
            }
            "circle" => checks.push((Check::MinRad(e.rad.unwrap()), format!("circle {id} would lose its radius; change r"))),
            "arc" => {
                let (c, a, q) = (e.pts["c"], e.pts["a"], e.pts["b"]);
                checks.push((Check::MinRad(Rad::To(c, a)), format!("arc {id} would shrink to a point; change r")));
                checks.push((Check::ArcSense(c, a, q, sweep(b.s.pt(c), b.s.pt(a), b.s.pt(q))), format!("arc {id} would flip; change r or the angle")));
            }
            "ellipse" => {
                checks.push((Check::MinRad(Rad::Var(e.rb.unwrap())), format!("ellipse {id} would lose its minor radius; change rb")));
                checks.push((Check::MinRad(Rad::To(e.pts["c"], e.pts["m"])), format!("ellipse {id} would lose its major radius; change the distance of {id}.c and {id}.m")));
            }
            _ => {}
        }
    }
    checks.into_iter().for_each(|(c, why)| b.check(c, Ok(why)));
    for (i, (id, v)) in cons.iter().enumerate() {
        if problems.contains_key(&i) || !active(v) {
            continue;
        }
        match equations(&mut b, v, &of(v), i, &on_circle, &mut vals[i]) {
            Ok(Some(sense)) => {
                let mut n = v.clone();
                n["sense"] = json!(sense);
                out.store_cons.push((id.clone(), n));
            }
            Ok(None) => {}
            Err(e) => drop(problems.insert(i, e)),
        }
    }

    let mut rep;
    if let Some((r, t)) = pull {
        // a point follows the pointer; the outline of a circle or an arc grows or shrinks to it; a line slides to it
        // what is dragged keeps its size if it can: the centre of a circle moves the circle, its edge resizes it
        let mut soft = vec![];
        if let Some(g) = r.strip_prefix("g:") {
            // a whole shape: every point moves by `t` from where it is now, and circles keep their size
            for e in b.list.iter().filter(|e| e.val.get("group").and_then(|v| v["id"].as_str()) == Some(g)) {
                for p in e.pts.values() {
                    let at = b.s.pt(*p);
                    soft.push(Res::Pull(*p, at[0] + t[0], at[1] + t[1], 0.02));
                }
                if let Some(q) = e.rad {
                    soft.push(Res::KeepRad(q, b.s.rad(q), 0.02));
                }
            }
        } else if b.is_pt(r) {
            if let Ok(p) = b.pt(r) {
                soft.push(Res::Pull(p, t[0], t[1], 0.02));
                if let Some(q) = r.strip_suffix(".c").and_then(|e| b.circle(e).ok()).filter(|q| q.0 == p) {
                    soft.push(Res::KeepRad(q.1, b.s.rad(q.1), 0.02));
                }
            }
        } else if let Ok((a, q)) = b.line(r) {
            soft.push(Res::PullLine(a, q, t[0], t[1], 0.02));
        } else if let Ok((c, q)) = b.circle(r) {
            let at = b.s.pt(c);
            soft.push(Res::PullOn(c, q, t[0], t[1], 0.02));
            soft.push(Res::Pull(c, at[0], at[1], 0.02));
        } else if let Ok(p) = b.pt(r) {
            soft.push(Res::Pull(p, t[0], t[1], 0.02));
        }
        if !soft.is_empty() {
            let n = soft.len();
            soft.into_iter().for_each(|x| b.s.add(x, none - 1));
            let keep = b.s.x.clone();
            // blocked entities of the dragged shape move with it: their held values are shifted, still held; the free
            // points of the shape start shifted too, so that the solver begins at the moved shape and nothing flips
            let mut roots: Vec<(usize, usize)> = by_block.iter().map(|(x, k)| (b.s.root(*x), *k)).collect();
            if !roots.is_empty() {
                for e in b.list.iter().filter(|e| dragged_group.is_some() && group_of(e).as_deref() == dragged_group) {
                    for p in e.pts.values() {
                        for k in 0..2 {
                            let x = b.s.root(*p + k);
                            if !b.s.fixed[x] {
                                roots.push((x, k));
                            }
                        }
                    }
                }
            }
            roots.sort();
            roots.dedup();
            roots.into_iter().for_each(|(x, k)| b.s.x[x] += t[k]);
            b.s.solve();
            for _ in 0..n {
                b.s.res.pop();
            }
            // the soft pull leaves a tiny error in the hard constraints: finish without it
            rep = b.s.solve();
            if !rep.solved {
                b.s.x = keep;
                rep = b.s.solve();
            }
        } else {
            rep = b.s.solve();
        }
    } else {
        rep = b.s.solve();
    }
    // points that already coincide: a group of one, removed with the other redundant ones
    let mut groups: Vec<Vec<usize>> = vec![];
    let mut suggest: Vec<usize> = vec![];
    for (i, p) in &problems {
        if p.starts_with("redundant: the points already coincide") {
            groups.push(vec![*i]);
            suggest.push(*i);
        }
    }
    let user = |g: &Vec<usize>| -> Vec<usize> { g.iter().copied().filter(|o| *o < cons.len()).collect() };
    groups.extend(rep.groups.iter().map(user).filter(|g| !g.is_empty()));
    suggest.extend(rep.suggest.iter().copied().filter(|o| *o < cons.len()));
    suggest.sort();
    suggest.dedup();
    for &c in &rep.suggest {
        if c >= cons.len() || problems.contains_key(&c) {
            continue;
        }
        let id = &cons[c].0;
        let mut others: Vec<usize> = groups.iter().filter(|g| g.contains(&c)).flatten().copied().filter(|o| *o != c).collect();
        others.sort();
        others.dedup();
        let list = others.iter().map(|o| cons[*o].0.as_str()).collect::<Vec<_>>().join(", ");
        let text = if rep.redundant.contains(&c) {
            if others.is_empty() {
                format!("redundant: {id} holds already; remove {id}")
            } else {
                format!("redundant: {id} repeats {list}; remove {id}")
            }
        } else if others.is_empty() {
            format!("conflict: {id} cannot hold, what it ties is fixed; remove {id} or change its value")
        } else {
            // the value to change: a dimension of the group if there is one
            let dim = others.iter().find(|o| cons[**o].1["type"].as_str().is_some_and(|t| DIMS.contains(&t))).unwrap_or(&others[0]);
            format!("conflict: {id} contradicts {list}; remove {id} or change {}", cons[*dim].0)
        };
        problems.insert(c, text);
    }
    out.groups = groups.iter().map(|g| g.iter().map(|o| cons[*o].0.clone()).collect()).collect();
    out.suggest = suggest.iter().map(|o| cons[*o].0.clone()).collect();
    if let Some((r, _)) = pull.filter(|(r, _)| !r.starts_with("g:")) {
        let e = r.split('.').next().unwrap_or(r);
        if let (Some(c), Some(en)) = (blocked.get(e), b.ent(e).ok()) {
            let shape = group_of(en).map_or(String::new(), |g| format!("drag its shape with point \"g:{g}\", or "));
            out.held = Some(format!("{e} is blocked by {c} and did not move; {shape}switch the block off with set:{{{c}:{{active:false}}}}"));
        }
    }
    for c in &rep.redundant {
        if *c < cons.len() {
            problems.entry(*c).or_insert_with(|| "redundant: it follows from the other constraints".into());
        }
    }
    for c in &rep.conflicting {
        if *c < cons.len() {
            problems.entry(*c).or_insert_with(|| "conflict: it cannot hold together with the other constraints".into());
        }
    }
    out.solved = rep.solved;
    out.dof = rep.dof;
    out.method = rep.method;
    // every solution found would have broken the geometry: say what and what to change
    for k in &rep.invalid {
        match &b.checks[*k] {
            Ok(why) => out.errors.push(why.clone()),
            Err(i) => out.errors.push(format!("angle {} would turn to the other side; change its value", cons[*i].0)),
        }
    }
    out.errors.dedup();

    for e in &b.list {
        let mut points: BTreeMap<String, [f64; 2]> = e.pts.iter().map(|(k, p)| (k.clone(), b.s.pt(*p))).collect();
        let curves = match curves_of(&b, e) {
            Ok(c) => c,
            Err(m) => {
                out.errors.push(format!("{}: {m}", e.id));
                vec![]
            }
        };
        if e.ty == "arc3" {
            if let Some(Curve::Arc { c, .. }) = curves.first() {
                points.insert("c".into(), *c);
            }
        }
        let vars: Vec<usize> = e.pts.values().flat_map(|p| [*p, *p + 1]).chain(e.rv).chain(e.rb).collect();
        let mut val = e.val.clone();
        // write solved numbers back, leave expressions alone
        let mut put = |key: &str, p: Pt, idx: Option<usize>| {
            let q = b.s.pt(p);
            let slot = match idx {
                Some(i) => val.get_mut(key).and_then(|a| a.get_mut(i)),
                None => val.get_mut(key),
            };
            if let Some(Value::Array(a)) = slot {
                for k in 0..2 {
                    if a.get(k).is_some_and(|x| x.is_number()) {
                        a[k] = round7(q[k]);
                    }
                }
            }
        };
        let list = if e.ty == "bspline" { "poles" } else { "pts" };
        for (k, p) in &e.pts {
            if let Some(i) = k.strip_prefix('p').and_then(|n| n.parse::<usize>().ok()) {
                put(list, *p, Some(i));
            } else {
                put(k, *p, None);
            }
        }
        for (k, v) in [("r", e.rv), ("rb", e.rb)] {
            if let Some(v) = v {
                if val.get(k).is_some_and(|x| x.is_number()) {
                    val.insert(k.into(), round7(b.s.val(v)));
                }
            }
        }
        if !e.external {
            out.store.push((e.id.clone(), Value::Object(val)));
        }
        out.ents.push(SolvedEnt {
            id: e.id.clone(),
            ty: e.ty.clone(),
            construction: e.val.get("construction").and_then(|v| v.as_bool()).unwrap_or(e.external),
            external: e.external,
            curves,
            points,
            fixed: vars.iter().all(|v| rep.determined[*v]),
            group: e.val.get("group").filter(|g| g.is_object()).cloned(),
        });
    }
    for (i, (id, v)) in cons.iter().enumerate() {
        out.cons.push(SolvedCon {
            id: id.clone(),
            ty: v["type"].as_str().unwrap_or("").into(),
            of: of(v),
            // a reference or a switched-off dimension shows what it measures now
            value: vals[i].or_else(|| (v["driven"].as_bool() == Some(true) || !active(v)).then(|| measure(&b, v, &of(v))).flatten()),
            expr: v.get("value").cloned(),
            problem: problems.get(&i).cloned(),
            at: v.get("at").cloned(),
            driven: v["driven"].as_bool().unwrap_or(false),
            active: active(v),
            hidden: v["hidden"].as_bool().unwrap_or(false),
        });
    }
    for (i, p) in &problems {
        if !p.starts_with("redundant") {
            out.errors.push(format!("{} {}: {p}", cons[*i].0, cons[*i].1["type"].as_str().unwrap_or("")));
            out.solved = false;
        }
    }
    out
}

/// Splines written before their poles moved (decisions/0048): every pole gets a `fix` (`fix_e5_p0`, ...) and the spline
/// `free_poles: true`, so the geometry stays where it was until a `fix` is removed. The new fields take the stamp of the
/// entity, so two copies of one old file come out the same.
pub fn hold_old_spline_poles(st: &mut crate::doc::Store) {
    for f in st.objs.values_mut() {
        if f.get("kind").map(|x| &x.0) != Some(&json!("feature")) {
            continue;
        }
        let old: Vec<(String, Value, crate::doc::Stamp)> = f.iter().filter(|(k, (v, _))| k.starts_with("e.") && v["type"] == "bspline" && v.get("free_poles").is_none()).map(|(k, (v, t))| (k.clone(), v.clone(), t.clone())).collect();
        for (k, mut v, t) in old {
            let id = &k[2..];
            if v["fixed"] != true {
                for i in 0..v["poles"].as_array().map_or(0, |a| a.len()) {
                    f.entry(format!("c.fix_{id}_p{i}")).or_insert((json!({"type": "fix", "of": [format!("{id}.p{i}")]}), t.clone()));
                }
            }
            v["free_poles"] = json!(true);
            f.insert(k, (v, t));
        }
    }
}

/// A constraint takes part in the solve unless it says `active: false` (decisions/0034).
pub fn active(v: &Value) -> bool {
    v.get("active").and_then(|a| a.as_bool()).unwrap_or(true)
}

fn build(b: &mut B, id: &str, v: &Value, ext: Ext) -> Result<Ent, String> {
    let m = v.as_object().ok_or("an entity must be an object")?;
    let ty = v["type"].as_str().ok_or("the entity has no type")?.to_string();
    let fx = v["fixed"].as_bool().unwrap_or(false);
    let mut e = Ent { id: id.into(), ty: ty.clone(), pts: BTreeMap::new(), rad: None, rv: None, rb: None, extra: None, spl: None, val: m.clone(), external: false };
    let pt = |b: &mut B, e: &mut Ent, k: &str| -> Result<(), String> {
        let p = b.point(&v[k], fx, k)?;
        e.pts.insert(k.into(), p);
        Ok(())
    };
    match ty.as_str() {
        "point" => pt(b, &mut e, "p")?,
        "line" => {
            pt(b, &mut e, "a")?;
            pt(b, &mut e, "b")?;
        }
        "circle" => {
            pt(b, &mut e, "c")?;
            let r = b.coord(&v["r"], fx)?;
            e.rv = Some(r);
            e.rad = Some(Rad::Var(r));
        }
        "arc" => {
            for k in ["c", "a", "b"] {
                pt(b, &mut e, k)?;
            }
            e.rad = Some(Rad::To(e.pts["c"], e.pts["a"]));
        }
        "arc3" => {
            for k in ["a", "m", "b"] {
                pt(b, &mut e, k)?;
            }
        }
        "ellipse" => {
            pt(b, &mut e, "c")?;
            pt(b, &mut e, "m")?;
            e.rb = Some(b.coord(&v["rb"], fx)?);
            // an arc of the ellipse: counter-clockwise from a to b, both held on the ellipse (decisions/0047)
            if !v["a"].is_null() || !v["b"].is_null() {
                pt(b, &mut e, "a")?;
                pt(b, &mut e, "b")?;
            }
        }
        "spline" => {
            let pts = v["pts"].as_array().filter(|a| a.len() >= 2).ok_or("a spline needs at least two points in 'pts'")?;
            for (i, p) in pts.iter().enumerate() {
                let q = b.point(p, fx, "pts")?;
                e.pts.insert(format!("p{i}"), q);
            }
            e.pts.insert("a".into(), e.pts["p0"]);
            e.pts.insert("b".into(), e.pts[&format!("p{}", pts.len() - 1)]);
        }
        "bspline" => {
            // the poles are points of the solver, `e5.p0` ... (decisions/0048); weights and knots are numbers
            let nums = |k: &str| -> Vec<f64> { v[k].as_array().map_or(vec![], |a| a.iter().filter_map(|x| x.as_f64()).collect()) };
            let poles = v["poles"].as_array().ok_or("a bspline needs 'poles': [[x, y], ...]")?;
            let degree = v["degree"].as_u64().unwrap_or(3) as usize;
            let (knots, weights) = (nums("knots"), nums("weights"));
            if degree < 1 || poles.len() < degree + 1 {
                return Err(format!("a bspline of degree {degree} needs degree 1 or more and at least degree + 1 poles, got {}", poles.len()));
            }
            if knots.len() != poles.len() + degree + 1 {
                return Err(format!("a bspline of degree {degree} with {} poles needs {} knots, got {}", poles.len(), poles.len() + degree + 1, knots.len()));
            }
            if knots.windows(2).any(|w| w[1] < w[0]) || knots[degree] >= knots[poles.len()] {
                return Err("the knots of a bspline must not decrease and must leave a range between knots[degree] and knots[poles]".into());
            }
            if !weights.is_empty() && (weights.len() != poles.len() || weights.iter().any(|w| *w <= 0.0)) {
                return Err(format!("a bspline needs one positive weight per pole in 'weights' ({}), or none", poles.len()));
            }
            let mut ps = vec![];
            for (i, p) in poles.iter().enumerate() {
                let q = b.point(p, fx, "poles")?;
                e.pts.insert(format!("p{i}"), q);
                ps.push(q);
            }
            let n = knots.len();
            let clamped = knots[..=degree].iter().all(|k| *k == knots[0]) && knots[n - degree - 1..].iter().all(|k| *k == knots[n - 1]);
            let sp = Spline { poles: ps.clone(), weights, knots, degree };
            let (t0, t1) = sp.range();
            let s = b.s.spline(sp);
            if clamped {
                // a clamped spline starts at its first pole and ends at its last
                e.pts.insert("a".into(), ps[0]);
                e.pts.insert("b".into(), ps[ps.len() - 1]);
            } else {
                // otherwise its ends are points held on it at the ends of its range
                for (k, t) in [("a", t0), ("b", t1)] {
                    let u = b.s.var(t);
                    b.s.fix(u);
                    let c = Curve2::BSpline { s, u };
                    let p = b.s.point(b.s.curve_point(c, t));
                    b.s.add(Res::OnCurve(p, c, None), usize::MAX);
                    e.pts.insert(k.into(), p);
                }
            }
            e.spl = Some(s);
        }
        "text" => {
            let p = b.point(v.get("at").unwrap_or(&json!([0, 0])), true, "at")?;
            e.pts.insert("at".into(), p);
        }
        "ref" => {
            e.external = true;
            let c = ext(v)?.into_iter().next().ok_or("the reference brings no geometry")?;
            ref_ent(b, &mut e, &c);
        }
        _ => return Err(format!("unknown entity type '{ty}' (point, line, circle, arc, arc3, ellipse, spline, bspline, text, ref)")),
    }
    Ok(e)
}

/// The curves of a section in a stable order: by the centre of their bounds, x then y, to 1e-4 (decisions/0050).
fn section_order(mut cs: Vec<Curve>) -> Vec<Curve> {
    let key = |c: &Curve| {
        let s = c.sample();
        let (mut lo, mut hi) = ([f64::MAX; 2], [f64::MIN; 2]);
        for p in &s {
            for k in 0..2 {
                lo[k] = lo[k].min(p[k]);
                hi[k] = hi[k].max(p[k]);
            }
        }
        let r = |x: f64| (x * 1e4).round() as i64;
        let m = s.get(s.len() / 2).copied().unwrap_or([0.0; 2]);
        (r((lo[0] + hi[0]) / 2.0), r((lo[1] + hi[1]) / 2.0), r(m[0]), r(m[1]))
    };
    cs.sort_by_cached_key(key);
    cs
}

/// A fixed entity for a curve of the model: a line, circle or arc the constraints can take, anything else shown as it is.
fn ref_ent(b: &mut B, e: &mut Ent, c: &Curve) {
    match c {
        Curve::Line { a, b: q } => {
            e.ty = if a == q { "point" } else { "line" }.into();
            let (pa, pb) = (b.fixed_point(*a), b.fixed_point(*q));
            e.pts.insert("a".into(), pa);
            e.pts.insert("b".into(), pb);
            if a == q {
                e.pts = [("p".to_string(), pa)].into();
            }
        }
        Curve::Circle { c, r } => {
            e.ty = "circle".into();
            let pc = b.fixed_point(*c);
            e.pts.insert("c".into(), pc);
            let r = b.s.var(*r);
            b.s.fix(r);
            e.rv = Some(r);
            e.rad = Some(Rad::Var(r));
        }
        Curve::Arc { c, r, a0, a1 } => {
            e.ty = "arc".into();
            for (k, p) in [("c", *c), ("a", [c[0] + r * a0.cos(), c[1] + r * a0.sin()]), ("b", [c[0] + r * a1.cos(), c[1] + r * a1.sin()])] {
                let q = b.fixed_point(p);
                e.pts.insert(k.into(), q);
            }
            e.rad = Some(Rad::To(e.pts["c"], e.pts["a"]));
        }
        _ => {
            e.ty = "bspline".into();
            let s = c.sample();
            let (pa, pb) = (b.fixed_point(s[0]), b.fixed_point(*s.last().unwrap()));
            e.pts.insert("a".into(), pa);
            e.pts.insert("b".into(), pb);
            e.extra = Some(c.clone());
        }
    }
}

pub fn arc_from(c: [f64; 2], a: [f64; 2], b: [f64; 2]) -> Curve {
    let r = (a[0] - c[0]).hypot(a[1] - c[1]);
    let a0 = (a[1] - c[1]).atan2(a[0] - c[0]);
    let mut a1 = (b[1] - c[1]).atan2(b[0] - c[0]);
    while a1 <= a0 + 1e-9 {
        a1 += std::f64::consts::TAU;
    }
    Curve::Arc { c, r, a0, a1 }
}

pub fn arc_through(a: [f64; 2], m: [f64; 2], b: [f64; 2]) -> Result<Curve, String> {
    let d = 2.0 * (a[0] * (m[1] - b[1]) + m[0] * (b[1] - a[1]) + b[0] * (a[1] - m[1]));
    if d.abs() < 1e-9 {
        return Err("the three arc points lie on one line".into());
    }
    let q = |p: [f64; 2]| p[0] * p[0] + p[1] * p[1];
    let c = [
        (q(a) * (m[1] - b[1]) + q(m) * (b[1] - a[1]) + q(b) * (a[1] - m[1])) / d,
        (q(a) * (b[0] - m[0]) + q(m) * (a[0] - b[0]) + q(b) * (m[0] - a[0])) / d,
    ];
    let cross = (m[0] - a[0]) * (b[1] - a[1]) - (m[1] - a[1]) * (b[0] - a[0]);
    Ok(if cross > 0.0 { arc_from(c, a, b) } else { arc_from(c, b, a) })
}

fn curves_of(b: &B, e: &Ent) -> Result<Vec<Curve>, String> {
    let p = |k: &str| b.s.pt(e.pts[k]);
    Ok(match e.ty.as_str() {
        "point" => vec![],
        "line" => {
            let (a, c) = (p("a"), p("b"));
            if (a[0] - c[0]).hypot(a[1] - c[1]) < 1e-7 {
                return Err("the line has no length".into());
            }
            vec![Curve::Line { a, b: c }]
        }
        "circle" => {
            let r = b.s.val(e.rv.unwrap());
            if r <= 1e-7 {
                return Err("the circle has no radius".into());
            }
            vec![Curve::Circle { c: p("c"), r }]
        }
        "arc" => vec![arc_from(p("c"), p("a"), p("b"))],
        "arc3" => vec![arc_through(p("a"), p("m"), p("b"))?],
        "ellipse" => {
            let (c, m) = (p("c"), p("m"));
            let (rx, ry, rot) = ((m[0] - c[0]).hypot(m[1] - c[1]), b.s.val(e.rb.unwrap()), (m[1] - c[1]).atan2(m[0] - c[0]));
            if rx <= 1e-7 || ry <= 1e-7 {
                return Err("the ellipse has no size".into());
            }
            if e.pts.contains_key("a") {
                // eccentric angles of the ends, counter-clockwise from a to b
                let t = |q: [f64; 2]| {
                    let (x, y) = (q[0] - c[0], q[1] - c[1]);
                    let (u, w) = (x * rot.cos() + y * rot.sin(), y * rot.cos() - x * rot.sin());
                    (w / ry).atan2(u / rx)
                };
                let (a0, mut a1) = (t(p("a")), t(p("b")));
                while a1 <= a0 + 1e-9 {
                    a1 += std::f64::consts::TAU;
                }
                vec![Curve::EllipseArc { c, rx, ry, rot, a0, a1 }]
            } else {
                vec![Curve::Ellipse { c, rx, ry, rot }]
            }
        }
        "spline" => {
            let mut pts = vec![];
            let mut i = 0;
            while let Some(q) = e.pts.get(&format!("p{i}")) {
                pts.push(b.s.pt(*q));
                i += 1;
            }
            let closed = e.val.get("closed").and_then(|v| v.as_bool()).unwrap_or(false);
            if pts.len() == 2 {
                vec![Curve::Line { a: pts[0], b: pts[1] }]
            } else {
                // one B-spline for the picture, the regions and the solids alike
                vec![tenon_kernel::interpolate(&pts, closed).ok_or("the spline points coincide")?]
            }
        }
        "bspline" => match e.spl {
            Some(s) => {
                let sp = &b.s.splines[s];
                vec![Curve::Bspline { degree: sp.degree, poles: sp.poles.iter().map(|p| b.s.pt(*p)).collect(), weights: sp.weights.clone(), knots: sp.knots.clone() }]
            }
            None => e.extra.iter().cloned().collect(),
        },
        "text" => {
            let g = |k: &str| e.val.get(k).and_then(|v| v.as_str()).unwrap_or("");
            let size = e.val.get("size").map_or(Ok(10.0), |v| b.scope.num(v))?;
            let ang = e.val.get("angle").map_or(Ok(0.0), |v| b.scope.num(v))?;
            crate::text::outline(g("text"), g("font"), size, p("at"), ang, g("align"))?
        }
        t => return Err(format!("unknown entity type '{t}'")),
    })
}

fn norm180(mut a: f64) -> f64 {
    while a > 180.0 {
        a -= 360.0;
    }
    while a <= -180.0 {
        a += 360.0;
    }
    a
}

fn line_angle(b: &B, l: (Pt, Pt), m: (Pt, Pt)) -> f64 {
    let d = |l: (Pt, Pt)| {
        let (p, q) = (b.s.pt(l.0), b.s.pt(l.1));
        (q[1] - p[1]).atan2(q[0] - p[0]).to_degrees()
    };
    norm180(d(m) - d(l))
}

fn side(b: &B, p: Pt, l: (Pt, Pt)) -> f64 {
    let (p, a, c) = (b.s.pt(p), b.s.pt(l.0), b.s.pt(l.1));
    let u = [c[0] - a[0], c[1] - a[1]];
    (u[0] * (p[1] - a[1]) - u[1] * (p[0] - a[0])) / u[0].hypot(u[1]).max(1e-12)
}
fn sg(v: f64) -> f64 {
    if v < 0.0 {
        -1.0
    } else {
        1.0
    }
}

fn measure(b: &B, v: &Value, o: &[String]) -> Option<f64> {
    let d = |p: Pt, q: Pt| {
        let (p, q) = (b.s.pt(p), b.s.pt(q));
        [(q[0] - p[0]).abs(), (q[1] - p[1]).abs()]
    };
    let ends = || -> Option<(Pt, Pt)> {
        match o {
            [l] if b.is_line(l) => b.line(l).ok(),
            [p] => Some((b.o, b.pt(p).ok()?)),
            [p, q] => Some((b.pt(p).ok()?, b.pt(q).ok()?)),
            _ => None,
        }
    };
    match v["type"].as_str()? {
        "distance" => {
            if let Some((p, q)) = ends() {
                let e = d(p, q);
                return Some(e[0].hypot(e[1]));
            }
            let (p, l) = if b.is_line(&o[1]) { (b.pt(&o[0]).or_else(|_| b.line(&o[0]).map(|l| l.0)).ok()?, b.line(&o[1]).ok()?) } else { (b.pt(&o[1]).ok()?, b.line(&o[0]).ok()?) };
            Some(side(b, p, l).abs())
        }
        "distance_x" => ends().map(|(p, q)| d(p, q)[0]),
        "distance_y" => ends().map(|(p, q)| d(p, q)[1]),
        "radius" => b.radius_of(o.first()?).ok().map(|q| b.s.rad(q)),
        "diameter" => b.radius_of(o.first()?).ok().map(|q| b.s.rad(q) * 2.0),
        "angle" => {
            let m = if o.len() > 1 { b.line(&o[1]).ok()? } else { (b.o, b.ax) };
            Some(line_angle(b, m, b.line(&o[0]).ok()?).abs())
        }
        _ => None,
    }
}

/// A negative distance typed into a dimension means "on the other side". The size is stored positive, as everywhere, and
/// marked so that this one solution puts the geometry across; the mark is not stored (`drop_flips`).
pub fn turn_negative(cons: &mut Items, ids: &[String], scope: &Scope) {
    for (id, c) in cons.iter_mut() {
        if !ids.contains(id) || !matches!(c["type"].as_str(), Some("distance" | "distance_x" | "distance_y")) || c["driven"] == true {
            continue;
        }
        let Some(d) = scope.num(&c["value"]).ok().filter(|d| *d < 0.0) else { continue };
        c["value"] = match c["value"].as_str() {
            None => json!(-d),
            // "-7" and "-gap" lose their minus; anything else is negated as a whole
            Some(x) => match x.trim().strip_prefix('-').map(str::trim).filter(|r| scope.num(&json!(r)).is_ok_and(|v| (v + d).abs() < 1e-9)) {
                Some(r) => json!(r),
                None => json!(format!("-({})", x.trim())),
            },
        };
        c["flip"] = json!(true);
    }
}

pub fn drop_flips(cons: &mut Items) {
    cons.iter_mut().for_each(|(_, c)| drop(c.as_object_mut().and_then(|o| o.shift_remove("flip"))));
}

/// Adds the equations of one constraint. Returns the angle branch when it had to be chosen.
fn equations(b: &mut B, v: &Value, o: &[String], i: usize, on_circle: &[(Pt, Pt, String)], val: &mut Option<f64>) -> Result<Option<i64>, String> {
    let ty = v["type"].as_str().ok_or("the constraint has no type")?;
    let need = |n: usize| if o.len() >= n { Ok(()) } else { Err(format!("'{ty}' needs {n} element(s) in 'of'")) };
    if o.is_empty() {
        return Err(format!("'{ty}' has no elements in 'of'"));
    }
    if DIMS.contains(&ty) {
        if v["driven"].as_bool().unwrap_or(false) {
            return Ok(None);
        }
        let d = b.scope.num(v.get("value").ok_or("the dimension has no value")?)?;
        *val = Some(d);
        let two = |b: &B| -> Result<(Pt, Pt), String> {
            if o.len() == 1 {
                if b.is_line(&o[0]) {
                    b.line(&o[0])
                } else {
                    Ok((b.o, b.pt(&o[0])?))
                }
            } else {
                Ok((b.pt(&o[0])?, b.pt(&o[1])?))
            }
        };
        // a negative value was just typed (`turn_negative`): solve for the other side of where the geometry is now
        let flip = v["flip"] == true;
        let side_sign = if flip { -1.0 } else { 1.0 };
        match ty {
            "distance" => {
                if d < 0.0 {
                    return Err("a distance cannot be negative".into());
                }
                let lines: Vec<bool> = o.iter().map(|r| b.is_line(r)).collect();
                if o.len() == 2 && (lines[0] || lines[1]) {
                    let (p, l) = match (lines[0], lines[1]) {
                        (true, true) => (b.line(&o[1])?.0, b.line(&o[0])?),
                        (true, false) => (b.pt(&o[1])?, b.line(&o[0])?),
                        _ => (b.pt(&o[0])?, b.line(&o[1])?),
                    };
                    let s = sg(side(b, p, l));
                    b.s.add(Res::DistLine(p, l.0, l.1, side_sign * s * d), i);
                } else {
                    let (p, q) = two(b)?;
                    if d < 1e-9 {
                        return Err("zero distance: use 'coincident'".into());
                    }
                    // a length between two points has no sign: start the solution from the mirrored point
                    if flip {
                        b.s.mirror(p, q);
                    }
                    b.s.add(Res::Dist(p, q, d), i);
                }
            }
            "distance_x" | "distance_y" => {
                let (p, q) = two(b)?;
                let k = (ty == "distance_y") as usize;
                let s = side_sign * sg(b.s.pt(q)[k] - b.s.pt(p)[k]);
                b.s.add(if k == 0 { Res::DistX(p, q, s * d.abs()) } else { Res::DistY(p, q, s * d.abs()) }, i);
            }
            "radius" | "diameter" => {
                if d <= 0.0 {
                    return Err(format!("the {ty} must be positive"));
                }
                let mut sh = None;
                for r in o {
                    let q = b.radius_of(r)?;
                    match sh {
                        None => b.s.add(if ty == "radius" { Res::Radius(q, d) } else { Res::Diameter(q, d) }, i),
                        Some(f) => b.s.add(Res::EqRad(f, q), i),
                    }
                    sh.get_or_insert(q);
                }
            }
            _ => {
                let l = b.line(&o[0])?;
                let m = if o.len() > 1 { b.line(&o[1])? } else { (b.o, b.ax) };
                let (l, m) = if o.len() > 1 { (l, m) } else { (m, l) };
                let cur = line_angle(b, l, m);
                let t = norm180(d);
                let cand = [t, -t, 180.0 - t, t - 180.0];
                let sense = v["sense"].as_i64();
                let k = sense.filter(|k| (0..4).contains(k)).unwrap_or_else(|| (0..4).min_by(|a, b| norm180(cand[*a as usize] - cur).abs().total_cmp(&norm180(cand[*b as usize] - cur).abs())).unwrap());
                b.s.add(Res::Angle(l.0, l.1, m.0, m.1, cand[k as usize]), i);
                b.check(Check::AngleBranch(l.0, l.1, m.0, m.1, cand[k as usize]), Err(i));
                return Ok(sense.is_none().then_some(k));
            }
        }
        return Ok(None);
    }
    match ty {
        "fix" | "block" | "concentric" => {}
        "coincident" => {
            need(2)?;
            let (p0, p1) = (b.is_pt(&o[0]), b.is_pt(&o[1]));
            if p0 && p1 {
                return Ok(None); // merged already
            }
            if !p0 && !p1 {
                let (l, m) = (b.line(&o[0])?, b.line(&o[1])?);
                b.s.add(Res::OnLine(m.0, l.0, l.1), i);
                b.s.add(Res::OnLine(m.1, l.0, l.1), i);
                return Ok(None);
            }
            let (p, c) = if p0 { (b.pt(&o[0])?, &o[1]) } else { (b.pt(&o[1])?, &o[0]) };
            if b.is_line(c) {
                let l = b.line(c)?;
                b.s.add(Res::OnLine(p, l.0, l.1), i);
            } else if b.is_ellipse(c) {
                let k = b.curve2(c)?;
                b.s.add(Res::OnCurve(p, k, None), i);
            } else if let Some(s) = b.spline(c) {
                // a point on a spline: through a parameter of its own, which the solver keeps to itself
                let u = b.s.var(b.nearest_u(s, b.s.pt(p)));
                let k = Curve2::BSpline { s, u };
                let n = 2 + b.width(k).0;
                if n > W {
                    return Err(too_wide(c, &b.s.splines[s], n));
                }
                b.s.add(Res::OnCurve(p, k, None), i);
            } else {
                let (c, r) = b.circle(c)?;
                b.s.add(Res::OnCircle(p, c, r), i);
            }
        }
        "horizontal" | "vertical" => {
            let pairs: Vec<(Pt, Pt)> = if o.len() == 2 && b.is_pt(&o[0]) { vec![(b.pt(&o[0])?, b.pt(&o[1])?)] } else { o.iter().map(|r| b.line(r)).collect::<Result<_, _>>()? };
            for (p, q) in pairs {
                b.s.add(if ty == "horizontal" { Res::EqY(p, q) } else { Res::EqX(p, q) }, i);
            }
        }
        "perpendicular" | "tangent" if o.len() >= 2 && [&o[0], &o[1]].iter().any(|r| b.is_ellipse(r) || b.spline(r).is_some()) => {
            via_point(b, &o[0], &o[1], if ty == "tangent" { 0.0 } else { 90.0 }, i, on_circle)?;
        }
        "parallel" | "perpendicular" | "collinear" => {
            need(2)?;
            let l = b.line(&o[0])?;
            for r in &o[1..] {
                let m = b.line(r)?;
                match ty {
                    "parallel" => b.s.add(Res::Parallel(l.0, l.1, m.0, m.1), i),
                    "perpendicular" => b.s.add(Res::Perp(l.0, l.1, m.0, m.1), i),
                    _ => {
                        b.s.add(Res::OnLine(m.0, l.0, l.1), i);
                        b.s.add(Res::OnLine(m.1, l.0, l.1), i);
                    }
                }
            }
        }
        "tangent" => {
            need(2)?;
            let ends = |b: &B, r: &str| -> Vec<Pt> { b.ent(r).map_or(vec![], |e| ["a", "b"].iter().filter_map(|k| e.pts.get(*k).copied()).collect()) };
            let shared = |b: &B| ends(b, &o[0]).into_iter().find(|p| ends(b, &o[1]).iter().any(|q| b.s.same_point(*p, *q)));
            if b.is_line(&o[0]) || b.is_line(&o[1]) {
                let (lr, cr) = if b.is_line(&o[0]) { (&o[0], &o[1]) } else { (&o[1], &o[0]) };
                let l = b.line(lr)?;
                let (c, r) = b.circle(cr)?;
                let touch = shared(b).or_else(|| on_circle.iter().find(|(p, q, k)| k == cr && b.s.same_point(*q, c) && (b.s.same_point(*p, l.0) || b.s.same_point(*p, l.1))).map(|x| x.0));
                match touch {
                    Some(p) => b.s.add(Res::Perp(c, p, l.0, l.1), i),
                    None => {
                        let s = sg(side(b, c, l));
                        b.s.add(Res::TangentLine(l.0, l.1, c, r, s), i)
                    }
                }
            } else {
                let ((c1, r1), (c2, r2)) = (b.circle(&o[0])?, b.circle(&o[1])?);
                match shared(b) {
                    Some(p) => b.s.add(Res::OnLine(p, c1, c2), i),
                    None => {
                        let (a, q) = (b.s.pt(c1), b.s.pt(c2));
                        let d = (a[0] - q[0]).hypot(a[1] - q[1]);
                        let (x, y) = (b.s.rad(r1), b.s.rad(r2));
                        let s = if (d - x - y).abs() <= (d - (x - y).abs()).abs() { 1.0 } else { -1.0 };
                        b.s.add(Res::TangentCircles(c1, r1, c2, r2, s), i)
                    }
                }
            }
        }
        "equal" => {
            need(2)?;
            for r in &o[1..] {
                match (b.line(&o[0]), b.line(r)) {
                    (Ok(l), Ok(m)) => b.s.add(Res::EqLen(l.0, l.1, m.0, m.1), i),
                    _ if b.is_ellipse(&o[0]) || b.is_ellipse(r) => {
                        // both semi-axes
                        let (x, y) = (b.ellipse(&o[0])?, b.ellipse(r).map_err(|e| format!("{e}; 'equal' pairs an ellipse with an ellipse"))?);
                        b.s.add(Res::EqLen(x.0, x.1, y.0, y.1), i);
                        b.s.add(Res::EqRad(Rad::Var(x.2), Rad::Var(y.2)), i);
                    }
                    (Err(_), Err(_)) => {
                        let (x, y) = (b.circle(&o[0])?.1, b.circle(r)?.1);
                        b.s.add(Res::EqRad(x, y), i)
                    }
                    _ => return Err("'equal' needs lines or circles, not a mix".into()),
                }
            }
        }
        "midpoint" => {
            need(2)?;
            let (p, l) = if o.len() == 3 {
                (b.pt(&o[0])?, (b.pt(&o[1])?, b.pt(&o[2])?))
            } else if b.is_pt(&o[0]) {
                (b.pt(&o[0])?, b.line(&o[1])?)
            } else {
                (b.pt(&o[1])?, b.line(&o[0])?)
            };
            b.s.add(Res::Mid(p, l.0, l.1), i);
        }
        "symmetric" => {
            need(3)?;
            let ax = b.line(&o[2])?;
            if b.is_pt(&o[0]) {
                let (p, q) = (b.pt(&o[0])?, b.pt(&o[1])?);
                b.s.add(Res::Symmetric(p, q, ax.0, ax.1), i);
            } else if let (Ok(l), Ok(m)) = (b.line(&o[0]), b.line(&o[1])) {
                // pair the ends that are closer to being mirror images
                let mirror = |p: Pt| {
                    let d = side(b, p, ax);
                    let (a, c, p) = (b.s.pt(ax.0), b.s.pt(ax.1), b.s.pt(p));
                    let n = (c[0] - a[0]).hypot(c[1] - a[1]);
                    [p[0] + 2.0 * d * (c[1] - a[1]) / n, p[1] - 2.0 * d * (c[0] - a[0]) / n]
                };
                let far = |p: [f64; 2], q: Pt| (p[0] - b.s.pt(q)[0]).hypot(p[1] - b.s.pt(q)[1]);
                let m0 = mirror(l.0);
                let (x, y) = if far(m0, m.0) <= far(m0, m.1) { (m.0, m.1) } else { (m.1, m.0) };
                b.s.add(Res::Symmetric(l.0, x, ax.0, ax.1), i);
                b.s.add(Res::Symmetric(l.1, y, ax.0, ax.1), i);
            } else {
                let ((c1, r1), (c2, r2)) = (b.circle(&o[0])?, b.circle(&o[1])?);
                b.s.add(Res::Symmetric(c1, c2, ax.0, ax.1), i);
                b.s.add(Res::EqRad(r1, r2), i);
            }
        }
        "major_axis" | "minor_axis" | "focus" => {
            // the inner ties of an ellipse, FreeCAD's InternalAlignment (decisions/0047)
            need(2)?;
            let (c, m, rb) = b.ellipse(&o[1])?;
            let near = |b: &B, p: Pt, q: Pt| {
                let (p, q) = (b.s.pt(p), b.s.pt(q));
                (p[0] - q[0]).hypot(p[1] - q[1])
            };
            if ty == "focus" {
                let p = b.pt(&o[0])?;
                let (pp, cc, mm) = (b.s.pt(p), b.s.pt(c), b.s.pt(m));
                let s = sg((pp[0] - cc[0]) * (mm[0] - cc[0]) + (pp[1] - cc[1]) * (mm[1] - cc[1]));
                b.s.add(Res::Focus(p, c, m, rb, s), i);
                return Ok(None);
            }
            let l = b.line(&o[0]).map_err(|e| format!("{e}: '{ty}' takes [line, ellipse]"))?;
            b.s.add(Res::Mid(c, l.0, l.1), i);
            if ty == "major_axis" {
                let end = if near(b, l.1, m) <= near(b, l.0, m) { l.1 } else { l.0 };
                b.s.add(Res::EqX(end, m), i);
                b.s.add(Res::EqY(end, m), i);
            } else {
                b.s.add(Res::Perp(l.0, l.1, c, m), i);
                b.s.add(Res::OnCurve(l.1, Curve2::Ellipse { c, m, rb }, None), i);
            }
        }
        _ => return Err(format!("unknown constraint type '{ty}' (coincident, horizontal, vertical, parallel, perpendicular, collinear, tangent, equal, concentric, midpoint, symmetric, fix, block, major_axis, minor_axis, focus, {})", DIMS.join(", "))),
    }
    Ok(None)
}

/// Tangency (0°) or perpendicularity (90°) of two curves, one of them an ellipse or a B-spline, as the angle between
/// their normals at a common point (decisions/0047, 0048): a shared end, an end held on the other curve, or else a point
/// the solver keeps to itself, on both curves. A spline is taken at its end there, or at a parameter of its own.
fn via_point(b: &mut B, r1: &str, r2: &str, deg: f64, i: usize, on_curve: &[(Pt, Pt, String)]) -> Result<(), String> {
    let ends = |b: &B, r: &str| -> Vec<Pt> { b.ent(r).map_or(vec![], |e| ["a", "b"].iter().filter_map(|k| e.pts.get(*k).copied()).collect()) };
    let centre = |b: &B, r: &str| b.pt(r).ok();
    let (e1, e2) = (ends(b, r1), ends(b, r2));
    let shared = e1.iter().copied().find(|p| e2.iter().any(|q| b.s.same_point(*p, *q))).or_else(|| {
        // an end of one held on the other with `coincident`
        on_curve.iter().find(|(p, c, k)| (k == r2 && centre(b, r2) == Some(*c) && e1.iter().any(|q| b.s.same_point(*p, *q))) || (k == r1 && centre(b, r1) == Some(*c) && e2.iter().any(|q| b.s.same_point(*p, *q)))).map(|x| x.0)
    });
    let (s1, s2) = (b.spline(r1), b.spline(r2));
    if s1.is_some() && s2.is_some() && shared.is_none() {
        return Err(format!("two splines touch at a shared end only: join an end of {r1} to an end of {r2} with 'coincident' first"));
    }
    // a spline at the shared end: its parameter is the end of its range, held
    let at_end = |b: &mut B, r: &str, s: usize, p: Pt| -> Curve2 {
        let (t0, t1) = b.s.splines[s].range();
        let first = b.ent(r).is_ok_and(|e| b.s.same_point(e.pts["a"], p));
        let u = b.s.var(if first { t0 } else { t1 });
        b.s.fix(u);
        Curve2::BSpline { s, u }
    };
    let (k1, k2, p) = match shared {
        Some(p) => {
            let k1 = match s1 {
                Some(s) => at_end(b, r1, s, p),
                None => b.curve2(r1)?,
            };
            let k2 = match s2 {
                Some(s) => at_end(b, r2, s, p),
                None => b.curve2(r2)?,
            };
            (k1, k2, Some(p))
        }
        None => {
            // a spline is the one sampled, else the ellipse
            let first = s1.is_some() || (s2.is_none() && b.is_ellipse(r1));
            let (r, other) = if first { (r1, r2) } else { (r2, r1) };
            let ko = b.curve2(other)?;
            let k = match b.spline(r) {
                Some(s) => Curve2::BSpline { s, u: b.s.var(0.0) },
                None => b.curve2(r)?,
            };
            if first {
                (k, ko, None)
            } else {
                (ko, k, None)
            }
        }
    };
    let (w1, w2) = (b.width(k1), b.width(k2));
    let n = w1.0 + w2.0 + if w1.1 || w2.1 { 2 } else { 0 };
    if n > W {
        let (r, s) = match (s1, s2) {
            (Some(s), _) => (r1, s),
            (_, s) => (r2, s.unwrap_or(0)),
        };
        return Err(too_wide(r, &b.s.splines[s], n));
    }
    let p = match p {
        Some(p) => p,
        None => {
            // start at the point of the ellipse or spline nearest the other curve; for a line, the point that sticks
            // out furthest towards it, where the normals already agree
            let (k, other) = if matches!(k1, Curve2::Ellipse { .. } | Curve2::BSpline { .. }) { (k1, k2) } else { (k2, k1) };
            let toward = match (other, k) {
                (Curve2::Line(..), Curve2::Ellipse { c, .. }) if deg == 0.0 => Some(sg(b.s.off(other, b.s.pt(c)))),
                (Curve2::Line(..), Curve2::BSpline { s, .. }) if deg == 0.0 => {
                    // the side of the line most of the spline is on
                    let sum: f64 = b.s.splines[s].poles.iter().map(|q| b.s.off(other, b.s.pt(*q))).sum();
                    Some(sg(sum))
                }
                _ => None,
            };
            let score = |q: [f64; 2]| match toward {
                Some(s) => s * b.s.off(other, q),
                None => b.s.off(other, q).abs(),
            };
            let (params, u): (Vec<f64>, Option<usize>) = match k {
                Curve2::BSpline { s, u } => {
                    let ((t0, t1), n) = (b.s.splines[s].range(), (b.s.splines[s].poles.len() * 16).clamp(64, 4000));
                    ((0..=n).map(|j| t0 + (t1 - t0) * j as f64 / n as f64).collect(), Some(u))
                }
                _ => ((0..360).map(|j| (j as f64).to_radians()).collect(), None),
            };
            let t = params.into_iter().min_by(|x, y| score(b.s.curve_point(k, *x)).total_cmp(&score(b.s.curve_point(k, *y)))).unwrap();
            let p = b.s.point(b.s.curve_point(k, t));
            if let Some(u) = u {
                b.s.x[u] = t;
            }
            b.s.add(Res::OnCurve(p, k1, None), i);
            b.s.add(Res::OnCurve(p, k2, None), i);
            p
        }
    };
    // the branch nearest to how the curves sit now
    let now = b.s.normals_angle(k1, k2, p);
    let t = [deg, deg - 180.0].into_iter().min_by(|x, y| norm180(x - now).abs().total_cmp(&norm180(y - now).abs())).unwrap();
    b.s.add(Res::AngleViaPoint(k1, k2, p, t), i);
    Ok(())
}

/// Why a constraint on a spline of a high degree cannot be solved (decisions/0048).
fn too_wide(r: &str, s: &Spline, n: usize) -> String {
    format!("{r} has degree {}: this constraint would tie {n} values in one equation, the solver takes at most {W}; join the curves at an end of {r}, or use a spline of a lower degree", s.degree)
}

mod ops;

// --- ready-made shapes ------------------------------------------------------------------------

/// Turns shapes such as `rect` or `slot` into entities with constraints and dimensions.
pub struct Maker<'a> {
    pub ents: Items,
    pub cons: Items,
    pub scope: &'a Scope,
    next_e: usize,
    next_c: usize,
    tag: String,
    /// what every input shape became
    pub made: Vec<Vec<String>>,
    /// the shape the entities made now belong to
    group: Option<Value>,
    /// what an operation changed that the caller should be told (a length that became a reference, an expression not scaled)
    pub notes: Vec<String>,
    /// after an in-place rotate or scale: where its points must end up, what may hold them back, and which operation it was
    targets: Vec<(String, [f64; 2])>,
    holders: Vec<String>,
    held_by: String,
}

fn ex(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        v => v.to_string(),
    }
}
fn half(v: &Value) -> Value {
    match v {
        Value::Number(n) => json!(n.as_f64().unwrap_or(0.0) / 2.0),
        v => json!(format!("({})/2", ex(v))),
    }
}

impl<'a> Maker<'a> {
    pub fn new(ents: Items, cons: Items, scope: &'a Scope, tag: &str) -> Maker<'a> {
        let max = |l: &Items| l.iter().filter_map(|(k, _)| k[1..].chars().take_while(|c| c.is_ascii_digit()).collect::<String>().parse::<usize>().ok()).max().unwrap_or(0) + 1;
        Maker { next_e: max(&ents), next_c: max(&cons), ents, cons, scope, tag: tag.into(), made: vec![], group: None, notes: vec![], targets: vec![], holders: vec![], held_by: String::new() }
    }
    pub fn ent(&mut self, v: Value) -> String {
        let id = format!("e{}{}", self.next_e, self.tag);
        self.next_e += 1;
        let mut v = v;
        if let Some(g) = &self.group {
            v["group"] = g.clone();
        }
        self.ents.push((id.clone(), v));
        id
    }
    pub fn con(&mut self, ty: &str, of: &[&str], value: Option<&Value>) -> String {
        let id = format!("c{}{}", self.next_c, self.tag);
        self.next_c += 1;
        let mut v = json!({"type": ty, "of": of});
        if let Some(x) = value {
            v["value"] = x.clone();
        }
        self.cons.push((id.clone(), v));
        id
    }
    fn num(&self, v: &Value, what: &str) -> Result<f64, String> {
        if v.is_null() {
            return Err(format!("'{what}' is missing"));
        }
        self.scope.num(v).map_err(|e| format!("'{what}': {e}"))
    }
    fn xy(&self, v: &Value, what: &str) -> Result<[f64; 2], String> {
        let a = v.as_array().filter(|a| a.len() >= 2).ok_or_else(|| format!("'{what}' must be [x, y]"))?;
        Ok([self.num(&a[0], what)?, self.num(&a[1], what)?])
    }
    /// Ties a point to given coordinates with dimensions from the origin.
    pub fn pin(&mut self, p: &str, at: &Value) -> Result<(), String> {
        let c = self.xy(at, "position")?;
        let lit0 = |v: &Value| v.as_f64() == Some(0.0);
        if lit0(&at[0]) && lit0(&at[1]) {
            self.con("coincident", &[p, "o"], None);
            return Ok(());
        }
        for (k, (dim, zero)) in [("distance_x", "vertical"), ("distance_y", "horizontal")].into_iter().enumerate() {
            if lit0(&at[k]) || c[k].abs() < 1e-9 {
                self.con(zero, &["o", p], None);
            } else {
                let v = match &at[k] {
                    Value::Number(n) => json!(n.as_f64().unwrap_or(0.0).abs()),
                    s if c[k] < 0.0 => json!(format!("-({})", ex(s))),
                    s => s.clone(),
                };
                self.con(dim, &["o", p], Some(&v));
            }
        }
        Ok(())
    }

    fn role(&mut self, id: &str, role: &str) {
        if let Some(e) = self.ents.iter_mut().find(|e| e.0 == id).filter(|e| e.1["group"].is_object()) {
            e.1["group"]["role"] = json!(role);
        }
    }
    /// What makes sides a regular polygon: joined ends, corners on one circle, equal lengths.
    fn polygon_ties(&mut self, l: &[String], k: &str) {
        let n = l.len();
        for i in 0..n {
            self.con("coincident", &[&format!("{}.b", l[i]), &format!("{}.a", l[(i + 1) % n])], None);
            self.con("coincident", &[&format!("{}.a", l[i]), k], None);
        }
        self.con("equal", &l.iter().map(|x| x.as_str()).collect::<Vec<_>>(), None);
    }

    /// Gives a polygon another number of sides. It keeps its centre, its size (the circle through the corners,
    /// or the one inside for a polygon about a circle) and the direction of its first side, with what holds them.
    pub fn polygon_sides(&mut self, group: &str, n: usize) -> Result<Vec<String>, String> {
        if !(3..=64).contains(&n) {
            return Err("a polygon has 3 to 64 sides".into());
        }
        let of = |e: &(String, Value)| e.1["group"]["id"] == group;
        let g = self.ents.iter().find(|e| of(e)).map(|e| e.1["group"].clone()).ok_or_else(|| format!("no shape '{group}'"))?;
        if g["shape"] != "polygon" {
            return Err(format!("'{group}' is a {}, not a polygon", g["shape"].as_str().unwrap_or("?")));
        }
        let role = |r: &str| self.ents.iter().find(|e| of(e) && e.1["group"]["role"] == r).cloned();
        let (k, q) = (role("vertices").ok_or("the polygon lost its circle")?, role("inscribed"));
        let lines: Vec<(String, Value)> = self.ents.iter().filter(|e| of(e) && e.1["type"] == "line").cloned().collect();
        let l0 = lines.first().ok_or("the polygon has no sides")?;
        let xy = |v: &Value| -> Result<[f64; 2], String> { self.xy(v, "point") };
        let (c, a, b) = (xy(&k.1["c"])?, xy(&l0.1["a"])?, xy(&l0.1["b"])?);
        let pi = std::f64::consts::PI;
        let rv = match &q {
            Some(q) => self.num(&q.1["r"], "r")? / (pi / n as f64).cos(),
            None => self.num(&k.1["r"], "r")?,
        };
        // the first side keeps its direction: a polygon held level stays level
        let phi = (b[1] - a[1]).atan2(b[0] - a[0]);
        let a0 = phi - pi / 2.0 - pi / n as f64;
        let old: Vec<String> = lines.iter().map(|e| e.0.clone()).collect();
        let held: Vec<Value> = self.cons.iter().filter(|x| x.1["of"].as_array().is_some_and(|o| o.iter().any(|r| r == &l0.0) && o.iter().all(|r| !old.iter().any(|l| r.as_str().is_some_and(|r| r != l0.0 && r.split('.').next() == Some(l.as_str())))) && o.len() <= 2) && matches!(x.1["type"].as_str(), Some("horizontal" | "vertical" | "angle" | "parallel" | "perpendicular"))).map(|x| x.1.clone()).collect();
        let gone = |r: &str| old.iter().any(|l| r.split('.').next() == Some(l.as_str()));
        self.ents.retain(|e| !old.contains(&e.0));
        self.cons.retain(|x| x.1["of"].as_array().is_none_or(|o| !o.iter().any(|r| r.as_str().is_some_and(gone))));
        let mut g = g;
        g["n"] = json!(n);
        g.as_object_mut().unwrap().remove("role");
        for e in self.ents.iter_mut().filter(|e| e.1["group"]["id"] == group) {
            e.1["group"]["n"] = json!(n);
        }
        if let Some(e) = self.ents.iter_mut().find(|e| e.0 == k.0) {
            if e.1["r"].is_number() {
                e.1["r"] = json!(rv);
            }
        }
        self.group = Some(g);
        let p: Vec<Value> = (0..n).map(|i| { let t = a0 + 2.0 * pi * i as f64 / n as f64; json!([c[0] + rv * t.cos(), c[1] + rv * t.sin()]) }).collect();
        let base = |v: Value| { let mut v = v; for f in ["construction", "fixed"] { if l0.1[f].as_bool() == Some(true) { v[f] = json!(true); } } v };
        let l: Vec<String> = (0..n).map(|i| self.ent(base(json!({"type": "line", "a": p[i], "b": p[(i + 1) % n]})))).collect();
        self.group = None;
        self.polygon_ties(&l, &k.0);
        if let Some(q) = &q {
            self.con("tangent", &[&l[0], &q.0], None);
        }
        for mut h in held {
            let of: Vec<Value> = h["of"].as_array().unwrap().iter().map(|r| if r == &l0.0 { json!(l[0]) } else { r.clone() }).collect();
            h["of"] = json!(of);
            let id = format!("c{}{}", self.next_c, self.tag);
            self.next_c += 1;
            self.cons.push((id, h));
        }
        Ok(l)
    }

    /// Adds one shape. Returns the ids of its entities.
    pub fn add(&mut self, s: &Value) -> Result<Vec<String>, String> {
        let ty = s["type"].as_str().ok_or("every shape needs a 'type'")?;
        let first = self.ents.len();
        // a rectangle, a polygon or a slot is one shape: its entities carry the id of the shape, so that it is
        // picked, moved and changed as a whole (its own constraints keep it what it is)
        if matches!(ty, "rect" | "rectangle" | "polygon" | "slot") {
            let shape = if ty == "rectangle" { "rect" } else { ty };
            self.group = Some(json!({"id": format!("g{}{}", self.next_e, self.tag), "shape": shape}));
        }
        let r = self.add_shape(s, ty, first);
        self.group = None;
        r
    }

    fn add_shape(&mut self, s: &Value, ty: &str, first: usize) -> Result<Vec<String>, String> {
        let dims = s["dims"].as_bool().unwrap_or(true);
        let cst = s["construction"].as_bool().unwrap_or(false);
        let get = |k: &[&str]| k.iter().map(|k| &s[*k]).find(|v| !v.is_null()).cloned().unwrap_or(Value::Null);
        let base = |v: Value| {
            let mut v = v;
            if cst {
                v["construction"] = json!(true);
            }
            if s["fixed"].as_bool() == Some(true) {
                v["fixed"] = json!(true);
            }
            v
        };
        match ty {
            "rect" | "rectangle" => {
                let (wv, hv) = (get(&["w", "width"]), get(&["h", "height"]));
                let (w, h) = (self.num(&wv, "w")?, self.num(&hv, "h")?);
                if w <= 0.0 || h <= 0.0 {
                    return Err("the rectangle needs a positive width and height".into());
                }
                let center = get(&["center", "c"]);
                let corner = get(&["corner", "at"]);
                let ang = if s["angle"].is_null() { 0.0 } else { self.num(&s["angle"], "angle")? };
                let (sn, cs) = ang.to_radians().sin_cos();
                let o = if !center.is_null() {
                    let c = self.xy(&center, "center")?;
                    [c[0] - (w * cs - h * sn) / 2.0, c[1] - (w * sn + h * cs) / 2.0]
                } else if !corner.is_null() {
                    self.xy(&corner, "corner")?
                } else {
                    return Err("the rectangle needs 'center' or 'corner'".into());
                };
                let p = |x: f64, y: f64| json!([o[0] + x * cs - y * sn, o[1] + x * sn + y * cs]);
                let c = [p(0., 0.), p(w, 0.), p(w, h), p(0., h)];
                let l: Vec<String> = (0..4).map(|i| self.ent(base(json!({"type": "line", "a": c[i], "b": c[(i + 1) % 4]})))).collect();
                for i in 0..4 {
                    self.con("coincident", &[&format!("{}.b", l[i]), &format!("{}.a", l[(i + 1) % 4])], None);
                }
                if ang == 0.0 {
                    self.con("horizontal", &[&l[0], &l[2]], None);
                    self.con("vertical", &[&l[1], &l[3]], None);
                } else {
                    self.con("parallel", &[&l[0], &l[2]], None);
                    self.con("perpendicular", &[&l[0], &l[1], &l[3]], None);
                    if dims {
                        self.con("angle", &[&l[0]], Some(&s["angle"]));
                    }
                }
                if dims {
                    self.con("distance", &[&l[3], &l[1]], Some(&wv));
                    self.con("distance", &[&l[0], &l[2]], Some(&hv));
                    if !center.is_null() {
                        let c = self.ent(json!({"type": "point", "p": self.xy(&center, "center")?}));
                        self.pin(&c, &center)?;
                        self.con("distance", &[&c, &l[3]], Some(&half(&wv)));
                        self.con("distance", &[&c, &l[0]], Some(&half(&hv)));
                    } else if s["r"].is_null() {
                        self.pin(&format!("{}.a", l[0]), &corner)?;
                    } else {
                        let c = self.ent(json!({"type": "point", "p": self.xy(&corner, "corner")?}));
                        self.pin(&c, &corner)?;
                        self.con("coincident", &[&c, &l[0]], None);
                        self.con("coincident", &[&c, &l[3]], None);
                    }
                }
                let r = get(&["r", "radius"]);
                if !r.is_null() && self.num(&r, "r")? > 0.0 {
                    let mut arc0: Option<String> = None;
                    for i in 0..4 {
                        let a = self.fillet(&l[i], &l[(i + 1) % 4], &r, arc0.is_none() && dims)?;
                        match &arc0 {
                            Some(f) => drop(self.con("equal", &[&f.clone(), &a], None)),
                            None => arc0 = Some(a),
                        }
                    }
                }
            }
            "circle" => {
                let c = get(&["center", "c", "at"]);
                let (d, r) = (get(&["d", "diameter"]), get(&["r", "radius"]));
                let rad = if !d.is_null() { self.num(&d, "d")? / 2.0 } else { self.num(&r, "r or d")? };
                if rad <= 0.0 {
                    return Err("the circle needs a positive diameter".into());
                }
                let e = self.ent(base(json!({"type": "circle", "c": self.xy(&c, "center")?, "r": rad})));
                if dims {
                    self.pin(&format!("{e}.c"), &c)?;
                    if d.is_null() {
                        self.con("radius", &[&e], Some(&r));
                    } else {
                        self.con("diameter", &[&e], Some(&d));
                    }
                }
            }
            "polyline" | "polygon_points" => {
                let pts = s["pts"].as_array().or(s["points"].as_array()).filter(|p| p.len() >= 2).ok_or("a polyline needs 'pts': [[x,y], ...]")?.clone();
                for p in &pts {
                    self.xy(p, "pts")?;
                }
                let closed = s["closed"].as_bool().unwrap_or(ty == "polygon_points");
                let n = if closed { pts.len() } else { pts.len() - 1 };
                let l: Vec<String> = (0..n).map(|i| self.ent(base(json!({"type": "line", "a": pts[i], "b": pts[(i + 1) % pts.len()]})))).collect();
                for i in 0..n {
                    if i + 1 < n || closed {
                        self.con("coincident", &[&format!("{}.b", l[i]), &format!("{}.a", l[(i + 1) % n])], None);
                    }
                    let (a, b) = (self.xy(&pts[i], "pts")?, self.xy(&pts[(i + 1) % pts.len()], "pts")?);
                    let driven = [&pts[i], &pts[(i + 1) % pts.len()]].iter().any(|p| p[0].is_string() || p[1].is_string());
                    if !driven && s["fixed"].as_bool() != Some(true) && dims {
                        if (a[1] - b[1]).abs() < 1e-9 {
                            self.con("horizontal", &[&l[i]], None);
                        } else if (a[0] - b[0]).abs() < 1e-9 {
                            self.con("vertical", &[&l[i]], None);
                        }
                    }
                }
            }
            "polygon" => {
                let c = get(&["center", "c", "at"]);
                let n = s["n"].as_u64().or(s["sides"].as_u64()).filter(|n| (3..=64).contains(n)).ok_or("a polygon needs 'n' from 3 to 64")? as usize;
                let o = self.xy(&c, "center")?;
                let (af, d) = (get(&["af", "across_flats"]), get(&["d", "diameter"]));
                let flats = !af.is_null();
                let size = if flats { self.num(&af, "af")? } else { self.num(&d, "d or af")? };
                if size <= 0.0 {
                    return Err("the polygon needs a positive size".into());
                }
                let pi = std::f64::consts::PI;
                let rv = if flats { size / 2.0 / (pi / n as f64).cos() } else { size / 2.0 };
                let ang = if s["angle"].is_null() { 0.0 } else { self.num(&s["angle"], "angle")? };
                // the first side is at the bottom, horizontal at angle 0
                let a0 = ang.to_radians() - pi / 2.0 - pi / n as f64;
                if let Some(g) = &mut self.group {
                    g["n"] = json!(n);
                    g["flats"] = json!(flats);
                }
                let p: Vec<Value> = (0..n).map(|i| { let t = a0 + 2.0 * pi * i as f64 / n as f64; json!([o[0] + rv * t.cos(), o[1] + rv * t.sin()]) }).collect();
                let l: Vec<String> = (0..n).map(|i| self.ent(base(json!({"type": "line", "a": p[i], "b": p[(i + 1) % n]})))).collect();
                // vertices on one circle with equal sides: that is what makes a polygon regular
                let k = self.ent(json!({"type": "circle", "c": o, "r": rv, "construction": true}));
                self.role(&k, "vertices");
                self.polygon_ties(&l, &k);
                // circumscribed about a circle: that circle is part of the shape, its size is what is given
                let q = if flats {
                    let q = self.ent(json!({"type": "circle", "c": o, "r": size / 2.0, "construction": true}));
                    self.role(&q, "inscribed");
                    self.con("concentric", &[&format!("{q}.c"), &format!("{k}.c")], None);
                    self.con("tangent", &[&l[0], &q], None);
                    Some(q)
                } else {
                    None
                };
                if dims {
                    self.pin(&format!("{k}.c"), &c)?;
                    if let Some(q) = q {
                        self.con("diameter", &[&q], Some(&af));
                    } else {
                        self.con("diameter", &[&k], Some(&d));
                    }
                    if ang == 0.0 {
                        self.con("horizontal", &[&l[0]], None);
                    } else {
                        self.con("angle", &[&l[0]], Some(&s["angle"]));
                    }
                }
            }
            "slot" => {
                let w = get(&["w", "width"]);
                let r = self.num(&w, "w")? / 2.0;
                let (av, bv) = if !s["a"].is_null() {
                    (s["a"].clone(), s["b"].clone())
                } else {
                    let c = get(&["center", "c", "at"]);
                    let (c2, len) = (self.xy(&c, "center")?, self.num(&get(&["length", "l"]), "length")?);
                    let t = if s["angle"].is_null() { 0.0 } else { self.num(&s["angle"], "angle")?.to_radians() };
                    let k = len / 2.0;
                    (json!([c2[0] - k * t.cos(), c2[1] - k * t.sin()]), json!([c2[0] + k * t.cos(), c2[1] + k * t.sin()]))
                };
                let (a, b) = (self.xy(&av, "a")?, self.xy(&bv, "b")?);
                let d = (b[0] - a[0]).hypot(b[1] - a[1]);
                if d < 1e-9 || r <= 0.0 {
                    return Err("the slot needs a length and a width".into());
                }
                let n = [-(b[1] - a[1]) / d * r, (b[0] - a[0]) / d * r];
                let q = |p: [f64; 2], s: f64| json!([p[0] + s * n[0], p[1] + s * n[1]]);
                let l1 = self.ent(base(json!({"type": "line", "a": q(a, -1.), "b": q(b, -1.)})));
                let a2 = self.ent(base(json!({"type": "arc", "c": b, "a": q(b, -1.), "b": q(b, 1.)})));
                let l2 = self.ent(base(json!({"type": "line", "a": q(b, 1.), "b": q(a, 1.)})));
                let a1 = self.ent(base(json!({"type": "arc", "c": a, "a": q(a, 1.), "b": q(a, -1.)})));
                let ring = [&l1, &a2, &l2, &a1];
                for i in 0..4 {
                    self.con("coincident", &[&format!("{}.b", ring[i]), &format!("{}.a", ring[(i + 1) % 4])], None);
                }
                for i in 0..4 {
                    self.con("tangent", &[ring[i], ring[(i + 1) % 4]], None);
                }
                self.con("equal", &[&a1, &a2], None);
                // the line between the centres: the slot is this segment and a radius
                let ax = self.ent(json!({"type": "line", "a": a, "b": b, "construction": true}));
                self.role(&ax, "axis");
                self.con("coincident", &[&format!("{ax}.a"), &format!("{a1}.c")], None);
                self.con("coincident", &[&format!("{ax}.b"), &format!("{a2}.c")], None);
                if dims {
                    self.pin(&format!("{a1}.c"), &av)?;
                    self.pin(&format!("{a2}.c"), &bv)?;
                    self.con("radius", &[&a1], Some(&half(&w)));
                }
            }
            "arc" if s["c"].is_null() && s["center"].is_null() => {
                let m = get(&["m", "mid", "through"]);
                let (a, b) = (self.xy(&s["a"], "a")?, self.xy(&s["b"], "b")?);
                if [&s["a"], &s["b"], &m].iter().any(|p| p[0].is_string() || p[1].is_string()) {
                    self.xy(&m, "mid")?;
                    self.ent(base(json!({"type": "arc3", "a": s["a"], "m": m, "b": s["b"]})));
                } else if !m.is_null() {
                    let Curve::Arc { c, r, a0, a1 } = arc_through(a, self.xy(&m, "mid")?, b)? else { unreachable!() };
                    let p = |t: f64| json!([c[0] + r * t.cos(), c[1] + r * t.sin()]);
                    self.ent(base(json!({"type": "arc", "c": c, "a": p(a0), "b": p(a1)})));
                } else {
                    let r = self.num(&s["r"], "r (or 'mid', or 'c')")?;
                    let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
                    let d = dx.hypot(dy);
                    if d / 2.0 > r.abs() + 1e-9 {
                        return Err("the arc radius is smaller than half the distance between its ends".into());
                    }
                    let h = (r * r - d * d / 4.0).max(0.0).sqrt() * r.signum();
                    let c = [(a[0] + b[0]) / 2.0 - dy / d * h, (a[1] + b[1]) / 2.0 + dx / d * h];
                    let (p, q) = if r > 0.0 { (a, b) } else { (b, a) };
                    self.ent(base(json!({"type": "arc", "c": c, "a": p, "b": q})));
                }
            }
            "arc" => {
                let c = get(&["c", "center"]);
                if s["a"].is_null() {
                    let o = self.xy(&c, "center")?;
                    let r = self.num(&s["r"], "r")?;
                    let (t0, t1) = (self.num(&s["start"], "start")?.to_radians(), self.num(&s["end"], "end")?.to_radians());
                    let p = |t: f64| json!([o[0] + r * t.cos(), o[1] + r * t.sin()]);
                    self.ent(base(json!({"type": "arc", "c": o, "a": p(t0), "b": p(t1)})));
                } else {
                    self.ent(base(json!({"type": "arc", "c": c, "a": s["a"], "b": s["b"]})));
                }
            }
            "ellipse" if s["m"].is_null() => {
                let c = get(&["center", "c", "at"]);
                let o = self.xy(&c, "center")?;
                let (rx, ry) = (self.num(&s["rx"], "rx")?, self.num(&s["ry"], "ry")?);
                let t = if s["angle"].is_null() { 0.0 } else { self.num(&s["angle"], "angle")?.to_radians() };
                let e = self.ent(base(json!({"type": "ellipse", "c": o, "m": [o[0] + rx * t.cos(), o[1] + rx * t.sin()], "rb": ry})));
                if dims {
                    // fully defined like the other shapes: centre, both semi-axes, and level when it is not turned
                    self.pin(&format!("{e}.c"), &c)?;
                    let (pc, pm) = (format!("{e}.c"), format!("{e}.m"));
                    self.con("distance", &[&pc, &pm], Some(&s["rx"]));
                    self.con("radius", &[&e], Some(&s["ry"]));
                    if t == 0.0 {
                        self.con("horizontal", &[&pc, &pm], None);
                    }
                }
            }
            "point" => {
                let p = get(&["p", "at", "center"]);
                let e = self.ent(json!({"type": "point", "p": self.xy(&p, "p")?}));
                if dims {
                    self.pin(&e, &p)?;
                }
            }
            "line" | "spline" | "bspline" | "text" | "ref" | "arc3" | "ellipse" => {
                let mut v = s.clone();
                if let Some(m) = v.as_object_mut() {
                    m.remove("dims");
                    if let Some(p) = m.remove("points") {
                        m.insert("pts".into(), p);
                    }
                    // a new spline's poles move (decisions/0048)
                    if ty == "bspline" {
                        m.entry("free_poles").or_insert(json!(true));
                    }
                }
                self.ent(v);
            }
            _ => return Err(format!("unknown shape '{ty}' (rect, circle, polyline, polygon, slot, line, arc, ellipse, spline, point, text, ref)")),
        }
        let ids: Vec<String> = self.ents[first..].iter().map(|e| e.0.clone()).collect();
        self.made.push(ids.clone());
        Ok(ids)
    }

    /// Removes the piece of a line, arc or circle between its crossings with other curves.
    pub fn trim(&mut self, id: &str, at: [f64; 2]) -> Result<(), String> {
        const TAU: f64 = std::f64::consts::TAU;
        let shape = |m: &Self, v: &Value| -> Option<Curve> {
            let p = |k: &str| m.xy(&v[k], k).ok();
            match v["type"].as_str()? {
                "line" => Some(Curve::Line { a: p("a")?, b: p("b")? }),
                "circle" => Some(Curve::Circle { c: p("c")?, r: m.num(&v["r"], "r").ok()? }),
                "arc" => Some(arc_from(p("c")?, p("a")?, p("b")?)),
                _ => None,
            }
        };
        let me = self.ents.iter().find(|e| e.0 == id).ok_or_else(|| format!("no sketch entity '{id}'"))?.1.clone();
        let cur = shape(self, &me).ok_or("only lines, arcs and circles can be trimmed")?;
        // parameter along the curve: 0..1 on a line, angle from the start on arcs and circles
        let (full, span) = match &cur {
            Curve::Circle { .. } => (true, TAU),
            Curve::Arc { a0, a1, .. } => (false, a1 - a0),
            _ => (false, 1.0),
        };
        let par = |q: [f64; 2]| -> f64 {
            match &cur {
                Curve::Line { a, b } => { let d = [b[0] - a[0], b[1] - a[1]]; ((q[0] - a[0]) * d[0] + (q[1] - a[1]) * d[1]) / (d[0] * d[0] + d[1] * d[1]) }
                Curve::Arc { c, a0, .. } => ((q[1] - c[1]).atan2(q[0] - c[0]) - a0).rem_euclid(TAU),
                Curve::Circle { c, .. } => (q[1] - c[1]).atan2(q[0] - c[0]).rem_euclid(TAU),
                _ => 0.0,
            }
        };
        let point = |t: f64| -> [f64; 2] {
            match &cur {
                Curve::Line { a, b } => [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t],
                Curve::Arc { c, r, a0, .. } => [c[0] + r * (a0 + t).cos(), c[1] + r * (a0 + t).sin()],
                Curve::Circle { c, r } => [c[0] + r * t.cos(), c[1] + r * t.sin()],
                _ => [0.0; 2],
            }
        };
        let mut hits: Vec<(f64, String)> = vec![];
        for (o, v) in self.ents.iter().filter(|e| e.0 != id && e.1["type"] != "point") {
            let Some(c) = shape(self, v) else { continue };
            for q in crossings(&cur, &c) {
                let t = par(q);
                if full || (t > 1e-7 && t < span - 1e-7) {
                    hits.push((t, o.clone()));
                }
            }
        }
        hits.sort_by(|a, b| a.0.total_cmp(&b.0));
        hits.dedup_by(|a, b| (a.0 - b.0).abs() < 1e-7);
        let t = par(at);
        let mut before = hits.iter().rev().find(|h| h.0 < t).cloned();
        let mut after = hits.iter().find(|h| h.0 > t).cloned();
        if full {
            if hits.len() < 2 {
                self.drop_ent(id);
                return Ok(());
            }
            before = before.or_else(|| hits.last().cloned());
            after = after.or_else(|| hits.first().cloned());
        }
        let moved = |m: &mut Self, end: &str, h: &(f64, String), p: [f64; 2]| {
            let r = format!("{id}.{end}");
            m.ents.iter_mut().find(|e| e.0 == id).unwrap().1[end] = json!(p);
            m.cons.retain(|(_, c)| !c["of"].as_array().is_some_and(|o| o.iter().any(|x| *x == r.as_str()) || (DIMS.contains(&c["type"].as_str().unwrap_or("")) && c["type"] == "distance" && o.len() == 1 && o[0] == id)));
            m.con("coincident", &[&r, &h.1], None);
        };
        match (before, after, &cur) {
            (None, None, _) => self.drop_ent(id),
            (None, Some(h), _) => moved(self, "a", &h, point(h.0)),
            (Some(h), None, _) => moved(self, "b", &h, point(h.0)),
            (Some(x), Some(y), Curve::Circle { c, .. }) => {
                // what is left runs from the later crossing round to the earlier one
                let mut v = json!({"type": "arc", "c": c, "a": point(y.0), "b": point(x.0)});
                if me["construction"] == true {
                    v["construction"] = json!(true);
                }
                let n = self.ent(v);
                for (_, k) in self.cons.iter_mut() {
                    if let Some(o) = k["of"].as_array_mut() {
                        for r in o.iter_mut() {
                            if *r == id { *r = json!(n) } else if *r == format!("{id}.c").as_str() { *r = json!(format!("{n}.c")) }
                        }
                    }
                }
                self.drop_ent(id);
                self.con("coincident", &[&format!("{n}.a"), &y.1], None);
                self.con("coincident", &[&format!("{n}.b"), &x.1], None);
            }
            (Some(x), Some(y), _) => {
                let old_b = format!("{id}.b");
                let mut v = me.clone();
                v["a"] = json!(point(y.0));
                let n = self.ent(v);
                let nb = format!("{n}.b");
                for (_, k) in self.cons.iter_mut() {
                    if let Some(o) = k["of"].as_array_mut() {
                        o.iter_mut().filter(|r| **r == old_b.as_str()).for_each(|r| *r = json!(nb));
                    }
                }
                moved(self, "b", &x, point(x.0));
                self.con("coincident", &[&format!("{n}.a"), &y.1], None);
                if matches!(cur, Curve::Line { .. }) {
                    self.con("collinear", &[id, &n], None);
                } else {
                    self.con("concentric", &[&format!("{id}.c"), &format!("{n}.c")], None);
                    self.con("equal", &[id, &n], None);
                }
            }
        }
        Ok(())
    }

    fn drop_ent(&mut self, id: &str) {
        self.ents.retain(|e| e.0 != id);
        self.cons.retain(|(_, c)| c["of"].as_array().is_none_or(|o| !o.iter().any(|r| r.as_str().is_some_and(|r| r.split('.').next() == Some(id)))));
    }

    fn ent_of(&self, id: &str) -> Result<Value, String> {
        self.ents.iter().find(|e| e.0 == id).map(|e| e.1.clone()).ok_or_else(|| format!("no sketch entity '{id}'"))
    }
    /// Two points of a line, or of the x and y axes.
    fn axis_pts(&self, axis: &str) -> Result<([f64; 2], [f64; 2]), String> {
        match axis {
            "x" | "X" => Ok(([0.0, 0.0], [1.0, 0.0])),
            "y" | "Y" => Ok(([0.0, 0.0], [0.0, 1.0])),
            _ => {
                let v = self.ent_of(axis)?;
                if v["type"] != "line" {
                    return Err(format!("the mirror line '{axis}' must be a line, or x or y"));
                }
                Ok((self.xy(&v["a"], "a")?, self.xy(&v["b"], "b")?))
            }
        }
    }

    /// Mirror images of entities about a line; each copy is tied to its original by symmetry,
    /// so it follows every change. Returns the new ids.
    /// The axes of an ellipse as construction lines and its foci as construction points, tied to it with `major_axis`,
    /// `minor_axis` and `focus` (FreeCAD's internal alignment; decisions/0047). Only what it does not have yet.
    pub fn ellipse_axes(&mut self, id: &str) -> Result<Vec<String>, String> {
        let v = self.ent_of(id)?;
        if v["type"] != "ellipse" {
            return Err(format!("'{id}' is a {}: ellipse_axes takes an ellipse", v["type"].as_str().unwrap_or("?")));
        }
        let (c, m, rb) = (self.xy(&v["c"], "c")?, self.xy(&v["m"], "m")?, self.num(&v["rb"], "rb")?);
        let a = (m[0] - c[0]).hypot(m[1] - c[1]);
        if a < 1e-9 {
            return Err(format!("'{id}' has no major radius: move {id}.m away from {id}.c"));
        }
        let (e1, e2) = ([(m[0] - c[0]) / a, (m[1] - c[1]) / a], [-(m[1] - c[1]) / a, (m[0] - c[0]) / a]);
        let at = |u: [f64; 2], k: f64| json!([c[0] + u[0] * k, c[1] + u[1] * k]);
        let has = |s: &Self, ty: &str| s.cons.iter().filter(|x| x.1["type"] == ty && x.1["of"].get(1).and_then(|o| o.as_str()) == Some(id)).count();
        let had = [has(self, "major_axis"), has(self, "minor_axis"), has(self, "focus")];
        let f = (a * a - rb * rb).abs().sqrt();
        let fa = if a >= rb { e1 } else { e2 };
        // what to add, which count of existing ties makes it unneeded
        let parts = [
            ("major_axis", json!({"type": "line", "a": at(e1, -a), "b": at(e1, a), "construction": true}), had[0] >= 1),
            ("minor_axis", json!({"type": "line", "a": at(e2, -rb), "b": at(e2, rb), "construction": true}), had[1] >= 1),
            ("focus", json!({"type": "point", "p": at(fa, f), "construction": true}), had[2] >= 2),
            ("focus", json!({"type": "point", "p": at(fa, -f), "construction": true}), had[2] >= 1),
        ];
        let mut made = vec![];
        for (ty, ent, skip) in parts {
            if skip {
                continue;
            }
            let e = self.ent(ent);
            self.con(ty, &[&e, id], None);
            made.push(e);
        }
        if made.is_empty() {
            return Err(format!("'{id}' has its axes and foci already"));
        }
        Ok(made)
    }

    pub fn mirror(&mut self, ids: &[String], axis: &str) -> Result<Vec<String>, String> {
        let (a, b) = self.axis_pts(axis)?;
        let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
        let l2 = dx * dx + dy * dy;
        if l2 < 1e-18 {
            return Err("the mirror line has no length".into());
        }
        let m = |p: [f64; 2]| {
            let t = ((p[0] - a[0]) * dx + (p[1] - a[1]) * dy) / l2;
            let f = [a[0] + t * dx, a[1] + t * dy];
            json!([2.0 * f[0] - p[0], 2.0 * f[1] - p[1]])
        };
        let mut out = vec![];
        for id in ids {
            if id == axis {
                continue;
            }
            let v = self.ent_of(id)?;
            let keep = |mut n: Value| {
                if v["construction"] == true {
                    n["construction"] = json!(true);
                }
                n
            };
            let n = match v["type"].as_str().unwrap_or("") {
                "line" => {
                    let n = self.ent(keep(json!({"type": "line", "a": m(self.xy(&v["a"], "a")?), "b": m(self.xy(&v["b"], "b")?)})));
                    self.con("symmetric", &[&format!("{id}.a"), &format!("{n}.a"), axis], None);
                    self.con("symmetric", &[&format!("{id}.b"), &format!("{n}.b"), axis], None);
                    n
                }
                "circle" => {
                    let n = self.ent(keep(json!({"type": "circle", "c": m(self.xy(&v["c"], "c")?), "r": v["r"]})));
                    self.con("symmetric", &[id, &n, axis], None);
                    n
                }
                // a mirror image runs the other way round: its start is the image of the end
                "arc" => {
                    let n = self.ent(keep(json!({"type": "arc", "c": m(self.xy(&v["c"], "c")?), "a": m(self.xy(&v["b"], "b")?), "b": m(self.xy(&v["a"], "a")?)})));
                    self.con("symmetric", &[&format!("{id}.c"), &format!("{n}.c"), axis], None);
                    self.con("symmetric", &[&format!("{id}.a"), &format!("{n}.b"), axis], None);
                    self.con("symmetric", &[&format!("{id}.b"), &format!("{n}.a"), axis], None);
                    n
                }
                "point" => {
                    let n = self.ent(keep(json!({"type": "point", "p": m(self.xy(&v["p"], "p")?)})));
                    self.con("symmetric", &[id, &n, axis], None);
                    n
                }
                t => return Err(format!("'{id}' is a {t}: mirror takes lines, arcs, circles and points")),
            };
            out.push(n);
        }
        if out.is_empty() {
            return Err("nothing to mirror".into());
        }
        Ok(out)
    }

    /// Copies of lines, arcs and circles at a distance. Lines and arcs that are joined end to end stay joined,
    /// corners meet again; a closed outline grows for a positive distance and shrinks for a negative one,
    /// an open one moves to its left. The distance becomes a dimension.
    pub fn offset(&mut self, ids: &[String], d: &Value) -> Result<Vec<String>, String> {
        let dist = self.num(d, "distance")?;
        if dist == 0.0 {
            return Err("the distance must not be 0".into());
        }
        let dim = match d {
            Value::Number(n) => json!(n.as_f64().unwrap_or(0.0).abs()),
            Value::String(x) if dist < 0.0 => json!(format!("abs({x})")),
            x => x.clone(),
        };
        #[derive(Clone)]
        struct Seg {
            id: String,
            line: bool,
            a: [f64; 2],
            b: [f64; 2],
            c: [f64; 2],
        }
        let mut segs = vec![];
        let mut out = vec![];
        for id in ids {
            let v = self.ent_of(id)?;
            match v["type"].as_str().unwrap_or("") {
                "line" => segs.push(Seg { id: id.clone(), line: true, a: self.xy(&v["a"], "a")?, b: self.xy(&v["b"], "b")?, c: [0.0; 2] }),
                "arc" => segs.push(Seg { id: id.clone(), line: false, a: self.xy(&v["a"], "a")?, b: self.xy(&v["b"], "b")?, c: self.xy(&v["c"], "c")? }),
                "circle" => {
                    let r = self.num(&v["r"], "r")? + dist;
                    if r <= 0.0 {
                        return Err(format!("the circle '{id}' is too small to shrink by {}", -dist));
                    }
                    let n = self.ent(json!({"type": "circle", "c": v["c"], "r": r}));
                    self.con("concentric", &[id, &n], None);
                    // the size follows the original's dimension when it has one
                    let size = self.cons.iter().find(|(_, c)| (c["type"] == "diameter" || c["type"] == "radius") && c["of"].as_array().is_some_and(|o| o.len() == 1 && o[0] == id.as_str())).map(|(_, c)| (c["type"] == "diameter", c["value"].clone()));
                    if let Some((dia, v)) = size {
                        let e = |v: &Value| match v { Value::String(x) => format!("({x})"), v => v.to_string() };
                        let x = if dia { format!("{} + 2 * ({})", e(&v), e(d)) } else { format!("{} + ({})", e(&v), e(d)) };
                        self.con(if dia { "diameter" } else { "radius" }, &[&n], Some(&json!(x)));
                    }
                    out.push(n);
                }
                t => return Err(format!("'{id}' is a {t}: offset takes lines, arcs and circles")),
            }
        }
        let near = |p: [f64; 2], q: [f64; 2]| (p[0] - q[0]).hypot(p[1] - q[1]) < 1e-6;
        // order the pieces into chains, each piece pointing along the chain
        let mut chains: Vec<(Vec<(Seg, bool)>, bool)> = vec![];
        let mut left: Vec<Seg> = segs;
        while let Some(s0) = left.pop() {
            let mut ch = vec![(s0, false)];
            loop {
                let end = { let (s, r) = ch.last().unwrap(); if *r { s.a } else { s.b } };
                let Some(i) = left.iter().position(|s| near(s.a, end) || near(s.b, end)) else { break };
                let s = left.remove(i);
                let r = !near(s.a, end);
                ch.push((s, r));
            }
            loop {
                let start = { let (s, r) = &ch[0]; if *r { s.b } else { s.a } };
                let Some(i) = left.iter().position(|s| near(s.a, start) || near(s.b, start)) else { break };
                let s = left.remove(i);
                let r = near(s.a, start);
                ch.insert(0, (s, r));
            }
            let (s, e) = { let (s0, r0) = &ch[0]; let (s1, r1) = ch.last().unwrap(); (if *r0 { s0.b } else { s0.a }, if *r1 { s1.a } else { s1.b }) };
            let closed = ch.len() > 1 && near(s, e);
            chains.push((ch, closed));
        }
        for (ch, closed) in chains {
            let ends = |x: &(Seg, bool)| if x.1 { (x.0.b, x.0.a) } else { (x.0.a, x.0.b) };
            // which way is out: for a closed outline from its signed area, along its direction of travel
            let mut area = 0.0;
            for x in &ch {
                let (p, q) = ends(x);
                area += p[0] * q[1] - q[0] * p[1];
                if !x.0.line {
                    // the bulge of an arc counts too
                    let m = arc_mid(x.0.c, x.0.a, x.0.b);
                    area += (p[0] * m[1] - m[0] * p[1]) + (m[0] * q[1] - q[0] * m[1]) - (p[0] * q[1] - q[0] * p[1]);
                }
            }
            // right of travel is outside of a counter-clockwise outline; an open chain goes to its left
            let k = if closed { if area >= 0.0 { dist } else { -dist } } else { -dist };
            let mut made: Vec<(String, bool, [f64; 2], [f64; 2])> = vec![];
            for x in &ch {
                let (p, q) = ends(x);
                if x.0.line {
                    let (dx, dy) = (q[0] - p[0], q[1] - p[1]);
                    let l = dx.hypot(dy).max(1e-12);
                    let n = [dy / l * k, -dx / l * k];
                    made.push((String::new(), true, [p[0] + n[0], p[1] + n[1]], [q[0] + n[0], q[1] + n[1]]));
                } else {
                    let c = x.0.c;
                    let r = (p[0] - c[0]).hypot(p[1] - c[1]);
                    // travelling counter-clockwise round the centre, the right side is outside the arc
                    let ccw = !x.1;
                    let r2 = if ccw { r + k } else { r - k };
                    if r2 <= 1e-9 {
                        return Err(format!("the arc '{}' is too small for an offset of {}", x.0.id, dist.abs()));
                    }
                    let f = |p: [f64; 2]| [c[0] + (p[0] - c[0]) * r2 / r, c[1] + (p[1] - c[1]) * r2 / r];
                    made.push((String::new(), false, f(p), f(q)));
                }
            }
            // corners meet again: sharp ones where the shifted lines cross
            let n = made.len();
            let joins = if closed { n } else { n.saturating_sub(1) };
            for i in 0..joins {
                let j = (i + 1) % n;
                let (e, s) = (made[i].3, made[j].2);
                if near(e, s) {
                    continue;
                }
                let m = if made[i].1 && made[j].1 { meet(made[i].2, made[i].3, made[j].2, made[j].3).unwrap_or([(e[0] + s[0]) / 2.0, (e[1] + s[1]) / 2.0]) } else { [(e[0] + s[0]) / 2.0, (e[1] + s[1]) / 2.0] };
                made[i].3 = m;
                made[j].2 = m;
            }
            let mut ids = vec![];
            for (x, m) in ch.iter().zip(&made) {
                // keep the direction of the original, so that its ends pair up
                let (a, b) = if x.1 { (m.3, m.2) } else { (m.2, m.3) };
                let id = if x.0.line {
                    self.ent(json!({"type": "line", "a": a, "b": b}))
                } else {
                    let c = x.0.c;
                    self.ent(json!({"type": "arc", "c": c, "a": a, "b": b}))
                };
                if x.0.line {
                    self.con("parallel", &[&x.0.id, &id], None);
                    self.con("distance", &[&x.0.id, &id], Some(&dim));
                } else {
                    self.con("concentric", &[&x.0.id, &id], None);
                }
                ids.push(id);
            }
            let end = |i: usize, start: bool| -> String { let r = ch[i].1; format!("{}.{}", ids[i], if start != r { "a" } else { "b" }) };
            for i in 0..joins {
                let j = (i + 1) % n;
                self.con("coincident", &[&end(i, false), &end(j, true)], None);
                let tang = self.cons.iter().any(|(_, c)| c["type"] == "tangent" && c["of"].as_array().is_some_and(|o| o.iter().any(|x| *x == ch[i].0.id.as_str()) && o.iter().any(|x| *x == ch[j].0.id.as_str())));
                if tang {
                    self.con("tangent", &[&ids[i], &ids[j]], None);
                }
            }
            out.extend(ids);
        }
        if out.is_empty() {
            return Err("nothing to offset".into());
        }
        Ok(out)
    }

    /// Lengths that were equal stop being so when a corner is cut: the two lines leave such a group.
    fn release_equal(&mut self, l1: &str, l2: &str) {
        for (_, c) in self.cons.iter_mut() {
            if c["type"] == "equal" {
                if let Some(o) = c["of"].as_array_mut() {
                    o.retain(|x| *x != l1 && *x != l2);
                }
            }
        }
        self.cons.retain(|(_, c)| c["type"] != "equal" || c["of"].as_array().is_some_and(|o| o.len() >= 2));
    }

    fn hidden_con(&mut self, ty: &str, of: &[&str], value: Option<f64>, hidden: bool) {
        let id = self.con(ty, of, value.map(|v| json!(v)).as_ref());
        if hidden {
            if let Some(c) = self.cons.iter_mut().find(|c| c.0 == id) {
                c.1["hidden"] = json!(true);
            }
        }
    }

    /// Position of a point reference: `o`, a point entity, or `e1.c`.
    fn ref_xy(&self, r: &str) -> Result<[f64; 2], String> {
        if r == "o" || r == "origin" {
            return Ok([0.0, 0.0]);
        }
        let (id, k) = r.split_once('.').unwrap_or((r, ""));
        let v = self.ent_of(id)?;
        let key = match (v["type"].as_str().unwrap_or(""), k) {
            ("point", _) => "p",
            (_, "") => "c",
            (_, k) => k,
        };
        self.xy(&v[key], key)
    }

    /// A copy of a line, arc, circle, point or spline with every point moved by `f`. Returns its id and the
    /// names and places of the points of the original.
    fn copy_with(&mut self, id: &str, f: &dyn Fn([f64; 2]) -> [f64; 2]) -> Result<(String, Vec<(String, [f64; 2])>), String> {
        let v = self.ent_of(id)?;
        let ty = v["type"].as_str().unwrap_or("").to_string();
        let mut pts: Vec<(String, [f64; 2])> = vec![];
        let mut n = v.clone();
        match ty.as_str() {
            "line" | "circle" | "arc" | "point" => {
                let keys: &[&str] = match ty.as_str() { "line" => &["a", "b"], "circle" => &["c"], "arc" => &["c", "a", "b"], _ => &["p"] };
                for k in keys {
                    let p = self.xy(&v[*k], k)?;
                    pts.push((k.to_string(), p));
                    n[*k] = json!(f(p));
                }
            }
            "spline" | "bspline" => {
                let key = if ty == "spline" { "pts" } else { "poles" };
                let l = v[key].as_array().ok_or_else(|| format!("a {ty} needs '{key}'"))?.clone();
                let mut moved = vec![];
                for (i, q) in l.iter().enumerate() {
                    let p = self.xy(q, key)?;
                    pts.push((format!("p{i}"), p));
                    moved.push(json!(f(p)));
                }
                n[key] = Value::Array(moved);
            }
            t => return Err(format!("'{id}' is a {t}: patterns take lines, arcs, circles, points and splines")),
        }
        if let Some(m) = n.as_object_mut() {
            m.remove("fixed");
        }
        let nid = self.ent(n);
        if ty == "circle" && !v["r"].is_string() {
            self.con("equal", &[id, &nid], None);
        }
        Ok((nid, pts))
    }

    /// `count` instances in a row, `d` apart; the copies follow the originals. Only the first copy shows
    /// its offsets as dimensions, the rest are held by hidden ones.
    pub fn pattern_linear(&mut self, ids: &[String], count: usize, d: [f64; 2]) -> Result<Vec<String>, String> {
        if !(2..=200).contains(&count) {
            return Err("a pattern needs a count from 2 to 200".into());
        }
        if d[0].hypot(d[1]) < 1e-9 {
            return Err("the pattern spacing must not be 0".into());
        }
        let mut out = vec![];
        for i in 1..count {
            let off = [d[0] * i as f64, d[1] * i as f64];
            for (n, id) in ids.iter().enumerate() {
                let t = self.ent_of(id)?["type"].as_str().unwrap_or("").to_string();
                let (nid, pts) = self.copy_with(id, &|p| [p[0] + off[0], p[1] + off[1]])?;
                for (j, (k, _)) in pts.iter().enumerate() {
                    let (p, q) = if t == "point" { (id.clone(), nid.clone()) } else { (format!("{id}.{k}"), format!("{nid}.{k}")) };
                    let shown = i == 1 && n == 0 && j == 0;
                    for (axis, (dim, same)) in [("distance_x", "vertical"), ("distance_y", "horizontal")].into_iter().enumerate() {
                        if off[axis].abs() < 1e-9 {
                            self.hidden_con(same, &[&p, &q], None, true);
                        } else {
                            self.hidden_con(dim, &[&p, &q], Some(off[axis].abs()), !shown);
                        }
                    }
                }
                out.push(nid);
            }
        }
        Ok(out)
    }

    /// `count` instances round a centre, over `angle` degrees (360 spreads them all round); the copies
    /// keep their distance to the centre and to the original.
    pub fn pattern_circular(&mut self, ids: &[String], count: usize, angle: f64, center: &str) -> Result<Vec<String>, String> {
        if !(2..=200).contains(&count) {
            return Err("a pattern needs a count from 2 to 200".into());
        }
        let c = self.ref_xy(center)?;
        let step = if (angle.abs() - 360.0).abs() < 1e-9 { angle / count as f64 } else { angle / (count - 1) as f64 };
        let mut out = vec![];
        for i in 1..count {
            let th = (step * i as f64).to_radians();
            let (sn, cs) = th.sin_cos();
            for id in ids {
                let t = self.ent_of(id)?["type"].as_str().unwrap_or("").to_string();
                let (nid, pts) = self.copy_with(id, &|p| { let (x, y) = (p[0] - c[0], p[1] - c[1]); [c[0] + x * cs - y * sn, c[1] + x * sn + y * cs] })?;
                for (k, o) in &pts {
                    let (p, q) = if t == "point" { (id.clone(), nid.clone()) } else { (format!("{id}.{k}"), format!("{nid}.{k}")) };
                    let r = (o[0] - c[0]).hypot(o[1] - c[1]);
                    if r < 1e-9 {
                        self.hidden_con("coincident", &[&q, center], None, true);
                    } else {
                        self.hidden_con("distance", &[center, &q], Some(r), true);
                        self.hidden_con("distance", &[&p, &q], Some(2.0 * r * (th / 2.0).sin().abs()), true);
                    }
                }
                out.push(nid);
            }
        }
        Ok(out)
    }

    /// Cuts the corner between two lines that share an end with a straight line, `d` from the corner along each
    /// (and `d2` along the second when given). The corner lives on as a point that the sizes measure from.
    pub fn chamfer(&mut self, l1: &str, l2: &str, d: &Value, d2: Option<&Value>) -> Result<String, String> {
        let (a1, a2) = (self.num(d, "d")?, match d2 { Some(x) => self.num(x, "d2")?, None => self.num(d, "d")? });
        let ends = |m: &Self, id: &str| -> Result<[[f64; 2]; 2], String> {
            let v = &m.ents.iter().find(|e| e.0 == id).ok_or_else(|| format!("no sketch entity '{id}'"))?.1;
            if v["type"] != "line" {
                return Err(format!("'{id}' is not a line"));
            }
            Ok([m.xy(&v["a"], "a")?, m.xy(&v["b"], "b")?])
        };
        let (p, q) = (ends(self, l1)?, ends(self, l2)?);
        let mut hit = None;
        for i in 0..2 {
            for k in 0..2 {
                if (p[i][0] - q[k][0]).hypot(p[i][1] - q[k][1]) < 1e-6 {
                    hit = Some((i, k));
                }
            }
        }
        let (i, k) = hit.ok_or("the lines do not share a corner")?;
        let c = p[i];
        let along = |e: [f64; 2], t: f64| -> Result<[f64; 2], String> {
            let v = [e[0] - c[0], e[1] - c[1]];
            let l = v[0].hypot(v[1]);
            if t >= l - 1e-9 {
                return Err(format!("a chamfer of {t} is longer than a line it cuts ({})", (l * 1000.0).round() / 1000.0));
            }
            Ok([c[0] + v[0] / l * t, c[1] + v[1] / l * t])
        };
        let (x, y) = (along(p[1 - i], a1)?, along(q[1 - k], a2)?);
        let end = ["a", "b"];
        for (id, e, at) in [(l1, end[i], x), (l2, end[k], y)] {
            self.ents.iter_mut().find(|z| z.0 == id).unwrap().1[e] = json!(at);
        }
        let (r1, r2) = (format!("{l1}.{}", end[i]), format!("{l2}.{}", end[k]));
        self.cons.retain(|(_, c)| !(c["type"] == "coincident" && { let o = &c["of"]; (o[0] == r1.as_str() && o[1] == r2.as_str()) || (o[0] == r2.as_str() && o[1] == r1.as_str()) }));
        self.release_equal(l1, l2);
        // whatever held the corner holds the point that stands for it now
        let corner = self.ent(json!({"type": "point", "p": c, "construction": true}));
        for (_, k) in self.cons.iter_mut() {
            if let Some(f) = k["of"].as_array_mut() {
                for x in f.iter_mut().filter(|x| **x == r1.as_str() || **x == r2.as_str()) {
                    *x = json!(corner);
                }
            }
        }
        // both ends are now the corner: what held each of them is one constraint, not two
        let mut seen: Vec<(String, Vec<String>)> = vec![];
        self.cons.retain(|(_, c)| {
            if c["type"] != "coincident" {
                return true;
            }
            let mut o: Vec<String> = c["of"].as_array().map_or(vec![], |o| o.iter().filter_map(|x| x.as_str().map(String::from)).collect());
            o.sort();
            let key = (c["type"].to_string(), o);
            if seen.contains(&key) { false } else { seen.push(key); true }
        });
        self.con("coincident", &[&corner, l1], None);
        self.con("coincident", &[&corner, l2], None);
        let cut = self.ent(json!({"type": "line", "a": x, "b": y}));
        self.con("coincident", &[&format!("{cut}.a"), &r1], None);
        self.con("coincident", &[&format!("{cut}.b"), &r2], None);
        self.con("distance", &[&corner, &r1], Some(d));
        self.con("distance", &[&corner, &r2], Some(d2.unwrap_or(d)));
        Ok(cut)
    }

    /// Lengthens a line from the end nearer to `at` until it meets another line, arc or circle.
    pub fn extend(&mut self, id: &str, at: [f64; 2]) -> Result<(), String> {
        let v = self.ent_of(id)?;
        if v["type"] != "line" {
            return Err(format!("'{id}' is not a line: only lines can be extended"));
        }
        let (a, b) = (self.xy(&v["a"], "a")?, self.xy(&v["b"], "b")?);
        let near_b = (at[0] - b[0]).hypot(at[1] - b[1]) <= (at[0] - a[0]).hypot(at[1] - a[1]);
        let (from, end, keep) = if near_b { (b, "b", a) } else { (a, "a", b) };
        let d = [from[0] - keep[0], from[1] - keep[1]];
        let l = d[0].hypot(d[1]).max(1e-12);
        let u = [d[0] / l, d[1] / l];
        // the line as a long ray beyond the end
        let ray = Curve::Line { a: from, b: [from[0] + u[0] * 1e6, from[1] + u[1] * 1e6] };
        let mut best: Option<([f64; 2], f64, String)> = None;
        for (o, w) in self.ents.iter().filter(|e| e.0 != id) {
            let p = |k: &str| self.xy(&w[k], k).ok();
            let c = match w["type"].as_str() {
                Some("line") => p("a").zip(p("b")).map(|(a, b)| Curve::Line { a, b }),
                Some("circle") => p("c").zip(self.num(&w["r"], "r").ok()).map(|(c, r)| Curve::Circle { c, r }),
                Some("arc") => p("c").zip(p("a")).zip(p("b")).map(|((c, a), b)| arc_from(c, a, b)),
                _ => None,
            };
            let Some(c) = c else { continue };
            for q in crossings(&ray, &c) {
                let t = (q[0] - from[0]) * u[0] + (q[1] - from[1]) * u[1];
                if t > 1e-6 && best.as_ref().is_none_or(|b| t < b.1) {
                    best = Some((q, t, o.clone()));
                }
            }
        }
        let (q, _, other) = best.ok_or("nothing lies ahead of that end of the line")?;
        self.ents.iter_mut().find(|e| e.0 == id).unwrap().1[end] = json!(q);
        // a length would hold the line back: what it meets decides now
        self.cons.retain(|(_, c)| !(c["type"] == "distance" && c["of"].as_array().is_some_and(|o| o.len() == 1 && o[0] == id)));
        self.con("coincident", &[&format!("{id}.{end}"), &other], None);
        Ok(())
    }

    /// Rounds the corner between two lines that share an end. Returns the arc.
    pub fn fillet(&mut self, l1: &str, l2: &str, r: &Value, dim: bool) -> Result<String, String> {
        self.fillet_at(l1, l2, r, dim, false)
    }

    /// A fillet that, with `keep_corner`, always leaves the sharp corner as a construction point on both lines
    /// (decisions/0046); without it the point is left only when constraints measure to the corner.
    pub fn fillet_at(&mut self, l1: &str, l2: &str, r: &Value, dim: bool, keep_corner: bool) -> Result<String, String> {
        let rad = self.num(r, "radius")?;
        let ends = |m: &Self, id: &str| -> Result<[[f64; 2]; 2], String> {
            let v = &m.ents.iter().find(|e| e.0 == id).ok_or_else(|| format!("no sketch entity '{id}'"))?.1;
            if v["type"] != "line" {
                return Err(format!("'{id}' is not a line"));
            }
            Ok([m.xy(&v["a"], "a")?, m.xy(&v["b"], "b")?])
        };
        let (p, q) = (ends(self, l1)?, ends(self, l2)?);
        let mut hit = None;
        for i in 0..2 {
            for k in 0..2 {
                if (p[i][0] - q[k][0]).hypot(p[i][1] - q[k][1]) < 1e-6 {
                    hit = Some((i, k));
                }
            }
        }
        let (i, k) = hit.ok_or("the lines do not share a corner")?;
        let c = p[i];
        let dir = |e: [f64; 2]| {
            let d = [e[0] - c[0], e[1] - c[1]];
            let l = d[0].hypot(d[1]);
            ([d[0] / l, d[1] / l], l)
        };
        let ((u, lu), (v, lv)) = (dir(p[1 - i]), dir(q[1 - k]));
        let cosv = (u[0] * v[0] + u[1] * v[1]).clamp(-1.0, 1.0);
        let th = cosv.acos();
        if th < 1e-4 || th > std::f64::consts::PI - 1e-4 {
            return Err("the lines are parallel".into());
        }
        let t = rad / (th / 2.0).tan();
        if t > lu - 1e-9 || t > lv - 1e-9 {
            return Err(format!("radius {rad} does not fit between {l1} and {l2}"));
        }
        let (a, b) = ([c[0] + u[0] * t, c[1] + u[1] * t], [c[0] + v[0] * t, c[1] + v[1] * t]);
        let bis = [u[0] + v[0], u[1] + v[1]];
        let bl = bis[0].hypot(bis[1]);
        let h = rad / (th / 2.0).sin();
        let o = [c[0] + bis[0] / bl * h, c[1] + bis[1] / bl * h];
        let end = ["a", "b"];
        for (id, e, p) in [(l1, end[i], a), (l2, end[k], b)] {
            let v = &mut self.ents.iter_mut().find(|x| x.0 == id).unwrap().1;
            v[e] = json!(p);
        }
        let (r1, r2) = (format!("{l1}.{}", end[i]), format!("{l2}.{}", end[k]));
        self.cons.retain(|(_, c)| !(c["type"] == "coincident" && { let o = &c["of"]; (o[0] == r1.as_str() && o[1] == r2.as_str()) || (o[0] == r2.as_str() && o[1] == r1.as_str()) }));
        self.release_equal(l1, l2);
        // dimensions keep measuring to the sharp corner, which lives on as a point
        let (o1, o2) = (format!("{l1}.{}", end[1 - i]), format!("{l2}.{}", end[1 - k]));
        let touches = |c: &Value| c["of"].as_array().is_some_and(|f| f.iter().any(|x| *x == r1.as_str() || *x == r2.as_str()) || (c["type"] == "distance" && f.len() == 1 && (f[0] == l1 || f[0] == l2)));
        if keep_corner || self.cons.iter().any(|(_, c)| touches(c)) {
            let mut pv = json!({"type": "point", "p": c});
            if keep_corner {
                pv["construction"] = json!(true);
            }
            let p = self.ent(pv);
            for (_, c) in self.cons.iter_mut().filter(|(_, c)| touches(c)) {
                let f = c["of"].as_array().cloned().unwrap_or_default();
                c["of"] = if c["type"] == "distance" && f.len() == 1 {
                    json!([if f[0] == l1 { &o1 } else { &o2 }, p])
                } else {
                    f.into_iter().map(|x| if x == r1.as_str() || x == r2.as_str() { json!(p) } else { x }).collect()
                };
            }
            self.con("coincident", &[&p, l1], None);
            self.con("coincident", &[&p, l2], None);
        }
        // counter-clockwise from a to b
        let cross = (a[0] - o[0]) * (b[1] - o[1]) - (a[1] - o[1]) * (b[0] - o[0]);
        let (pa, pb, ra, rb) = if cross > 0.0 { (a, b, &r1, &r2) } else { (b, a, &r2, &r1) };
        let arc = self.ent(json!({"type": "arc", "c": o, "a": pa, "b": pb}));
        self.con("coincident", &[&format!("{arc}.a"), ra], None);
        self.con("coincident", &[&format!("{arc}.b"), rb], None);
        self.con("tangent", &[l1, &arc], None);
        self.con("tangent", &[l2, &arc], None);
        if dim {
            self.con("radius", &[&arc], Some(r));
        }
        Ok(arc)
    }
}

/// Points where two lines, arcs or circles cross.
fn crossings(x: &Curve, y: &Curve) -> Vec<[f64; 2]> {
    let circ = |c: &Curve| match c {
        Curve::Circle { c, r } => Some((*c, *r)),
        Curve::Arc { c, r, .. } => Some((*c, *r)),
        _ => None,
    };
    let line = |c: &Curve| if let Curve::Line { a, b } = c { Some((*a, *b)) } else { None };
    let mut p: Vec<[f64; 2]> = vec![];
    match (line(x), line(y), circ(x), circ(y)) {
        (Some((a, b)), Some((c, d)), ..) => {
            let (u, v) = ([b[0] - a[0], b[1] - a[1]], [d[0] - c[0], d[1] - c[1]]);
            let k = u[0] * v[1] - u[1] * v[0];
            if k.abs() > 1e-12 {
                let t = ((c[0] - a[0]) * v[1] - (c[1] - a[1]) * v[0]) / k;
                p.push([a[0] + u[0] * t, a[1] + u[1] * t]);
            }
        }
        (Some((a, b)), None, None, Some((c, r))) | (None, Some((a, b)), Some((c, r)), None) => {
            let d = [b[0] - a[0], b[1] - a[1]];
            let l = d[0].hypot(d[1]).max(1e-12);
            let u = [d[0] / l, d[1] / l];
            let s = (c[0] - a[0]) * u[0] + (c[1] - a[1]) * u[1];
            let h = r * r - ((c[0] - a[0]) * u[1] - (c[1] - a[1]) * u[0]).powi(2);
            if h >= 0.0 {
                for q in [s - h.sqrt(), s + h.sqrt()] {
                    p.push([a[0] + u[0] * q, a[1] + u[1] * q]);
                }
            }
        }
        (None, None, Some((c, r)), Some((d, q))) => {
            let v = [d[0] - c[0], d[1] - c[1]];
            let l = v[0].hypot(v[1]);
            if l > 1e-9 && l <= r + q && l >= (r - q).abs() {
                let a = (l * l + r * r - q * q) / (2.0 * l);
                let h = (r * r - a * a).max(0.0).sqrt();
                for s in [h, -h] {
                    p.push([c[0] + (v[0] * a - v[1] * s) / l, c[1] + (v[1] * a + v[0] * s) / l]);
                }
            }
        }
        _ => {}
    }
    let on = |c: &Curve, q: &[f64; 2]| match c {
        Curve::Line { a, b } => { let d = [b[0] - a[0], b[1] - a[1]]; let t = ((q[0] - a[0]) * d[0] + (q[1] - a[1]) * d[1]) / (d[0] * d[0] + d[1] * d[1]).max(1e-18); (-1e-7..=1.0 + 1e-7).contains(&t) }
        Curve::Arc { c, a0, a1, .. } => ((q[1] - c[1]).atan2(q[0] - c[0]) - a0 + 1e-7).rem_euclid(std::f64::consts::TAU) <= a1 - a0 + 2e-7,
        _ => true,
    };
    p.retain(|q| on(x, q) && on(y, q));
    p
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trimming() {
        let sc = Scope::default();
        // two crossing lines and a circle: the middle of the line inside the circle goes away
        let mut m = Maker::new(vec![], vec![], &sc, "");
        let l = m.add(&json!({"type": "line", "a": [-20, 0], "b": [20, 0]})).unwrap()[0].clone();
        let c = m.add(&json!({"type": "circle", "center": [0, 0], "r": 5, "dims": false})).unwrap()[0].clone();
        m.trim(&l, [1.0, 0.0]).unwrap();
        let r = solve(&m.ents, &m.cons, &sc, &|_| Err("".into()), None);
        assert!(r.solved, "{:?}", r.errors);
        assert_eq!(r.ents.iter().filter(|e| e.ty == "line").count(), 2);
        // then the upper half of the circle
        m.trim(&c, [0.0, 5.0]).unwrap();
        let r = solve(&m.ents, &m.cons, &sc, &|_| Err("".into()), None);
        assert!(r.solved, "{:?}", r.errors);
        let a = r.ents.iter().find(|e| e.ty == "arc").unwrap();
        let Curve::Arc { a0, a1, .. } = a.curves[0] else { panic!() };
        assert!((((a0 + a1) / 2.0).sin() + 1.0).abs() < 1e-6, "the lower half is left");
        m.trim(&l, [-10.0, 0.0]).unwrap();
        assert_eq!(m.ents.iter().filter(|e| e.1["type"] == "line").count(), 1);
    }

    fn run(shapes: Value, params: &[(&str, &str)]) -> (Solved, Items, Items) {
        let sc = Scope::new(&params.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect::<Vec<_>>());
        let mut m = Maker::new(vec![], vec![], &sc, "");
        for s in shapes.as_array().unwrap() {
            m.add(s).unwrap();
        }
        let r = solve(&m.ents, &m.cons, &sc, &|_| Err("none".into()), None);
        (r, m.ents, m.cons)
    }

    #[test]
    fn shapes_come_out_fully_defined() {
        for (name, s) in [
            ("rect center", json!([{"type": "rect", "center": [0, 0], "w": "w", "h": 20}])),
            ("rect corner", json!([{"type": "rect", "corner": [5, -7], "w": "w", "h": 20}])),
            ("rect round", json!([{"type": "rect", "center": [3, 4], "w": "w", "h": 20, "r": 3}])),
            ("rect round corner", json!([{"type": "rect", "corner": [0, 0], "w": "w", "h": 20, "r": 3}])),
            ("rect turned", json!([{"type": "rect", "center": [3, 4], "w": "w", "h": 20, "angle": 30}])),
            ("circle", json!([{"type": "circle", "center": [10, "w/2"], "d": 8}])),
            ("hexagon af", json!([{"type": "polygon", "center": [0, 0], "n": 6, "af": 10}])),
            ("pentagon", json!([{"type": "polygon", "center": [1, 2], "n": 5, "d": 10, "angle": 12}])),
            ("slot", json!([{"type": "slot", "a": [0, 0], "b": [20, 0], "w": 6}])),
            ("slot diagonal", json!([{"type": "slot", "center": [3, 3], "length": 20, "angle": 35, "w": 6}])),
        ] {
            let (r, ..) = run(s, &[("w", "40 mm")]);
            assert!(r.solved && r.dof == 0 && r.errors.is_empty(), "{name}: dof {} {:?}", r.dof, r.errors);
            assert!(r.cons.iter().all(|c| c.problem.is_none()), "{name}: {:?}", r.cons.iter().filter(|c| c.problem.is_some()).collect::<Vec<_>>());
            assert!(r.ents.iter().all(|e| e.fixed), "{name}");
        }
    }

    #[test]
    fn chamfer_and_fillet_keep_a_hexagon_solvable() {
        for (what, dims) in [("chamfer", true), ("fillet", true), ("chamfer", false), ("fillet", false)] {
            let sc = Scope::default();
            let mut m = Maker::new(vec![], vec![], &sc, "");
            let ids = m.add(&json!({"type": "polygon", "center": [0, 0], "n": 6, "d": 40, "dims": dims})).unwrap();
            if what == "chamfer" {
                m.chamfer(&ids[0], &ids[1], &json!(3), None).unwrap();
            } else {
                m.fillet(&ids[0], &ids[1], &json!(3), true).unwrap();
            }
            let r = solve(&m.ents, &m.cons, &sc, &|_| Err("".into()), None);
            assert!(r.solved, "{what}: {:?}", r.errors);
            assert!(r.cons.iter().all(|c| c.problem.as_deref().is_none_or(|p| p.starts_with("redundant"))), "{what}: {:?}", r.cons.iter().filter(|c| c.problem.is_some()).collect::<Vec<_>>());
            // every corner but the cut one is still a vertex of the hexagon
            let far = r.ents.iter().filter(|e| e.ty == "line").flat_map(|e| e.points.values()).filter(|p| (p[0].hypot(p[1]) - 20.0).abs() < 1e-4).count();
            assert!(far >= 8, "{what}: {far}");
        }
    }

    #[test]
    fn patterns_follow_their_originals() {
        let sc = Scope::default();
        let mut m = Maker::new(vec![], vec![], &sc, "");
        let c = m.add(&json!({"type": "circle", "center": [5, 0], "d": 4})).unwrap();
        let made = m.pattern_linear(&c, 3, [10.0, 0.0]).unwrap();
        assert_eq!(made.len(), 2);
        let r = solve(&m.ents, &m.cons, &sc, &|_| Err("".into()), None);
        assert!(r.solved, "{:?}", r.errors);
        assert!((r.ent(&made[1]).unwrap().points["c"][0] - 25.0).abs() < 1e-6);
        let l = m.add(&json!({"type": "line", "a": [10, 0], "b": [20, 0]})).unwrap();
        let made = m.pattern_circular(&l, 4, 360.0, "o").unwrap();
        let r = solve(&m.ents, &m.cons, &sc, &|_| Err("".into()), None);
        assert!(r.solved, "{:?}", r.errors);
        let p = r.ent(&made[0]).unwrap().points["a"];
        assert!(p[0].abs() < 1e-5 && (p[1] - 10.0).abs() < 1e-5, "{p:?}");
        // the first copy shows its offsets, the rest do not
        assert_eq!(m.cons.iter().filter(|c| c.1["hidden"] == true).count() > 0, true);
    }

    #[test]
    fn a_spline_encloses_what_it_draws() {
        let sc = Scope::default();
        let mut m = Maker::new(vec![], vec![], &sc, "");
        m.add(&json!({"type": "spline", "pts": [[0, 0], [10, 8], [20, 0], [10, -8]], "closed": true})).unwrap();
        let r = solve(&m.ents, &m.cons, &sc, &|_| Err("".into()), None);
        assert!(r.solved, "{:?}", r.errors);
        assert!(matches!(r.ents[0].curves[0], Curve::Bspline { .. }));
        // and it can be repeated
        let made = m.pattern_linear(&["e1".to_string()], 2, [30.0, 0.0]).unwrap();
        let r = solve(&m.ents, &m.cons, &sc, &|_| Err("".into()), None);
        assert!(r.solved, "{:?}", r.errors);
        assert!((r.ent(&made[0]).unwrap().points["p0"][0] - 30.0).abs() < 1e-6);
    }

    #[test]
    fn dimension_change_moves_geometry() {
        let (_, e, c) = run(json!([{"type": "rect", "center": [0, 0], "w": "w", "h": 20, "r": 3}]), &[("w", "40")]);
        let sc = Scope::new(&[("w".into(), "100".into())]);
        let r = solve(&e, &c, &sc, &|_| Err("".into()), None);
        assert!(r.solved, "{:?}", r.errors);
        let xs: Vec<f64> = r.ents.iter().flat_map(|e| e.points.values().map(|p| p[0])).collect();
        assert!((xs.iter().cloned().fold(0.0, f64::max) - 50.0).abs() < 1e-6, "{xs:?}");
    }

    fn items(v: Value) -> Items {
        v.as_object().unwrap().iter().map(|(k, v)| (k.clone(), v.clone())).collect()
    }

    #[test]
    fn a_solution_that_flips_an_arc_is_refused() {
        // a 20° arc around the origin from a fixed start; its end has to go onto the line y = -6, at 217° or 323°:
        // either way its ends pass each other and it turns inside out
        let sc = Scope::default();
        let ents = items(json!({
            "e1": {"type": "line", "a": [-20, -6], "b": [20, -6], "fixed": true},
            "e2": {"type": "arc", "c": [0, 0], "a": [10, 0], "b": [9.396926, 3.420201]},
        }));
        let mut cons = items(json!({
            "c1": {"type": "coincident", "of": ["e2.c", "o"]},
            "c2": {"type": "fix", "of": ["e2.a"]},
            "c3": {"type": "coincident", "of": ["e2.b", "e1"]},
        }));
        let r = solve(&ents, &cons, &sc, &|_| Err("".into()), None);
        assert!(!r.solved && r.method.is_empty(), "{} {:?} {:?}", r.method, r.errors, r.ent("e2").unwrap().points);
        assert!(r.errors.iter().any(|e| e == "arc e2 would flip; change r or the angle"), "{:?}", r.errors);
        let b = r.ent("e2").unwrap().points["b"];
        assert!((b[0] - 9.396926).abs() < 1e-9 && (b[1] - 3.420201).abs() < 1e-9, "the arc stays as it was: {b:?}");
        // without the line the end only keeps the radius: fine
        cons.pop();
        let r = solve(&ents, &cons, &sc, &|_| Err("".into()), None);
        assert!(r.solved && r.method == "lm" && r.errors.is_empty(), "{:?}", r.errors);
    }

    #[test]
    fn dragging_keeps_constraints() {
        let sc = Scope::default();
        let mut m = Maker::new(vec![], vec![], &sc, "");
        let l = m.add(&json!({"type": "line", "a": [0, 0], "b": [10, 0]})).unwrap()[0].clone();
        m.con("coincident", &[&format!("{l}.a"), "o"], None);
        m.con("distance", &[&l], Some(&json!(10)));
        let r = solve(&m.ents, &m.cons, &sc, &|_| Err("".into()), Some((&format!("{l}.b"), [0.0, 30.0])));
        let p = r.ents[0].points["b"];
        assert!((p[0].hypot(p[1]) - 10.0).abs() < 1e-7 && p[1] > 8.0, "{p:?}");
    }

    #[test]
    fn dragging_an_outline_resizes_and_tangents_follow() {
        let sc = Scope::default();
        let mut m = Maker::new(vec![], vec![], &sc, "");
        let c = m.add(&json!({"type": "circle", "center": [0, 0], "r": 5, "dims": false})).unwrap()[0].clone();
        let l = m.add(&json!({"type": "line", "a": [-10, 5], "b": [10, 5]})).unwrap()[0].clone();
        m.con("tangent", &[&l, &c], None);
        m.con("horizontal", &[&l], None);
        m.con("coincident", &[&format!("{c}.c"), "o"], None);
        // the edge of the circle is pulled out to 8: the circle grows, the tangent line goes with it
        let r = solve(&m.ents, &m.cons, &sc, &|_| Err("".into()), Some((&c, [0.0, -8.0])));
        assert!(r.solved, "{:?}", r.errors);
        let Curve::Circle { r: rad, .. } = r.ent(&c).unwrap().curves[0] else { panic!() };
        assert!((rad - 8.0).abs() < 1e-3, "radius {rad}");
        let y = r.ent(&l).unwrap().points["a"][1];
        assert!((y.abs() - 8.0).abs() < 1e-6, "the line stays tangent: {y}");
        // the centre dragged down: the circle keeps its size and the line comes down with it
        let r = solve(&m.ents, &vec![m.cons[0].clone(), m.cons[1].clone()], &sc, &|_| Err("".into()), Some((&format!("{c}.c"), [0.0, -10.0])));
        assert!(r.solved, "{:?}", r.errors);
        let Curve::Circle { c: at, r: rad } = r.ent(&c).unwrap().curves[0] else { panic!() };
        assert!((rad - 5.0).abs() < 0.05 && (at[1] + 10.0).abs() < 0.05, "circle {at:?} r {rad}");
        assert!((r.ent(&l).unwrap().points["a"][1] + 5.0).abs() < 0.05, "the line follows");
        // a line pulled sideways moves parallel and the circle follows it
        let r = solve(&m.ents, &m.cons, &sc, &|_| Err("".into()), Some((&l, [0.0, 12.0])));
        assert!(r.solved, "{:?}", r.errors);
        let e = r.ent(&l).unwrap();
        assert!((e.points["a"][1] - 12.0).abs() < 1e-3 && (e.points["b"][1] - 12.0).abs() < 1e-3, "{:?}", e.points);
        let Curve::Circle { r: rad, .. } = r.ent(&c).unwrap().curves[0] else { panic!() };
        assert!((rad - 12.0).abs() < 1e-3, "radius {rad}");
    }

    #[test]
    fn expression_coordinates_are_driven() {
        let (r, ..) = run(json!([{"type": "polyline", "closed": true, "pts": [[0, 0], ["w", 0], ["w", "w/2"], [0, "w/2"]]}]), &[("w", "30")]);
        assert!(r.solved, "{:?}", r.errors);
        assert_eq!(r.ents[2].points["a"], [30.0, 15.0]);
    }
}

/// Where two infinite lines through p1 p2 and q1 q2 meet.
fn meet(p1: [f64; 2], p2: [f64; 2], q1: [f64; 2], q2: [f64; 2]) -> Option<[f64; 2]> {
    let (r, s) = ([p2[0] - p1[0], p2[1] - p1[1]], [q2[0] - q1[0], q2[1] - q1[1]]);
    let den = r[0] * s[1] - r[1] * s[0];
    if den.abs() < 1e-12 {
        return None;
    }
    let t = ((q1[0] - p1[0]) * s[1] - (q1[1] - p1[1]) * s[0]) / den;
    Some([p1[0] + t * r[0], p1[1] + t * r[1]])
}

fn arc_mid(c: [f64; 2], a: [f64; 2], b: [f64; 2]) -> [f64; 2] {
    let r = (a[0] - c[0]).hypot(a[1] - c[1]);
    let (t0, mut t1) = ((a[1] - c[1]).atan2(a[0] - c[0]), (b[1] - c[1]).atan2(b[0] - c[0]));
    if t1 <= t0 {
        t1 += std::f64::consts::TAU;
    }
    let t = (t0 + t1) / 2.0;
    [c[0] + r * t.cos(), c[1] + r * t.sin()]
}

#[cfg(test)]
mod shapes {
    use super::*;

    fn solved(m: &Maker) -> Solved {
        solve(&m.ents, &m.cons, m.scope, &|_| Err("".into()), None)
    }
    fn group_of(r: &Solved, id: &str) -> String {
        r.ent(id).and_then(|e| e.group.as_ref()).and_then(|g| g["id"].as_str()).unwrap_or("").to_string()
    }

    #[test]
    fn a_slot_is_a_segment_and_a_radius() {
        let sc = Scope::default();
        let mut m = Maker::new(vec![], vec![], &sc, "");
        let ids = m.add(&json!({"type": "slot", "a": [0, 0], "b": [20, 0], "w": 6, "dims": false})).unwrap();
        assert_eq!(ids.len(), 5, "4 outline pieces and the line between the centres");
        let r = solved(&m);
        assert!(r.solved && r.dof == 5, "dof {}", r.dof);
        let g = group_of(&r, &ids[0]);
        assert!(!g.is_empty() && ids.iter().all(|i| group_of(&r, i) == g));
        // the segment and the radius define it fully
        m.con("distance_x", &["o", &format!("{}.a", ids[4])], Some(&json!(0)));
        m.con("distance_y", &["o", &format!("{}.a", ids[4])], Some(&json!(0)));
        m.con("distance", &[&ids[4]], Some(&json!(20)));
        m.con("horizontal", &[&ids[4]], None);
        m.con("radius", &[&ids[1]], Some(&json!(3)));
        let r = solved(&m);
        assert!(r.solved && r.dof == 0 && r.cons.iter().all(|c| c.problem.is_none()), "dof {} {:?}", r.dof, r.errors);
    }

    #[test]
    fn a_polygon_is_a_centre_a_radius_and_a_turn() {
        for flats in [false, true] {
            let sc = Scope::default();
            let mut m = Maker::new(vec![], vec![], &sc, "");
            let s = if flats { json!({"type": "polygon", "center": [5, 5], "n": 6, "af": 20, "dims": false}) } else { json!({"type": "polygon", "center": [5, 5], "n": 6, "d": 20, "dims": false}) };
            let ids = m.add(&s).unwrap();
            let r = solved(&m);
            assert!(r.solved && r.dof == 4, "flats {flats}: dof {}", r.dof);
            let g = group_of(&r, &ids[0]);
            assert_eq!(r.ent(&ids[0]).unwrap().group.as_ref().unwrap()["n"], 6);
            // more sides: the same centre and size, still free in the same four ways
            let l = m.polygon_sides(&g, 8).unwrap();
            assert_eq!(l.len(), 8);
            let r = solved(&m);
            assert!(r.solved && r.dof == 4, "flats {flats}: dof {} {:?}", r.dof, r.errors);
            let lines: Vec<&SolvedEnt> = r.ents.iter().filter(|e| e.ty == "line").collect();
            assert_eq!(lines.len(), 8);
            let want = if flats { 10.0 } else { 10.0 };
            for e in &lines {
                let (a, b) = (e.points["a"], e.points["b"]);
                let m2 = [(a[0] + b[0]) / 2.0 - 5.0, (a[1] + b[1]) / 2.0 - 5.0];
                let d = if flats { m2[0].hypot(m2[1]) } else { (a[0] - 5.0).hypot(a[1] - 5.0) };
                assert!((d - want).abs() < 1e-6, "flats {flats}: {d} {:?} all {:?}", e.points, r.ents.iter().map(|e| (&e.id, &e.ty, &e.points)).collect::<Vec<_>>());
                assert_eq!(e.group.as_ref().unwrap()["n"], 8);
            }
        }
    }

    #[test]
    fn side_count_keeps_dimensions_and_level() {
        let sc = Scope::default();
        let mut m = Maker::new(vec![], vec![], &sc, "");
        let ids = m.add(&json!({"type": "polygon", "center": [0, 0], "n": 6, "d": 40})).unwrap();
        let g = solved(&m).ent(&ids[0]).unwrap().group.as_ref().unwrap()["id"].as_str().unwrap().to_string();
        m.polygon_sides(&g, 5).unwrap();
        let r = solved(&m);
        assert!(r.solved && r.dof == 0, "dof {} {:?} {:?}", r.dof, r.errors, r.cons.iter().filter(|c| c.problem.is_some()).collect::<Vec<_>>());
        let l0 = r.ents.iter().find(|e| e.ty == "line").unwrap();
        assert!((l0.points["a"][1] - l0.points["b"][1]).abs() < 1e-6, "the first side stays level");
        m.polygon_sides(&g, 3).unwrap();
        assert!(solved(&m).dof == 0);
    }

    #[test]
    fn a_whole_shape_moves_as_one() {
        let sc = Scope::default();
        let mut m = Maker::new(vec![], vec![], &sc, "");
        let ids = m.add(&json!({"type": "slot", "a": [0, 0], "b": [20, 0], "w": 6, "dims": false})).unwrap();
        let g = solved(&m).ent(&ids[0]).unwrap().group.as_ref().unwrap()["id"].as_str().unwrap().to_string();
        let r = solve(&m.ents, &m.cons, &sc, &|_| Err("".into()), Some((&format!("g:{g}"), [5.0, 7.0])));
        assert!(r.solved, "{:?}", r.errors);
        let ax = r.ent(&ids[4]).unwrap();
        assert!((ax.points["a"][0] - 5.0).abs() < 1e-3 && (ax.points["a"][1] - 7.0).abs() < 1e-3, "{:?}", ax.points);
        assert!((ax.points["b"][0] - 25.0).abs() < 1e-3 && (ax.points["b"][1] - 7.0).abs() < 1e-3, "{:?}", ax.points);
        let a1 = r.ent(&ids[3]).unwrap();
        assert!(((a1.points["a"][0] - a1.points["c"][0]).hypot(a1.points["a"][1] - a1.points["c"][1]) - 3.0).abs() < 1e-3);
    }

    fn off(m: &mut Maker, id: &str, on: bool) {
        let c = m.cons.iter_mut().find(|c| c.0 == id).unwrap();
        if on {
            c.1.as_object_mut().unwrap().shift_remove("active");
        } else {
            c.1["active"] = json!(false);
        }
    }

    #[test]
    fn a_switched_off_constraint_leaves_the_solve() {
        let sc = Scope::default();
        let mut m = Maker::new(vec![], vec![], &sc, "");
        let ids = m.add(&json!({"type": "rect", "corner": [0, 0], "w": 40, "h": 20})).unwrap();
        assert!(solved(&m).solved && solved(&m).dof == 0);
        let c = m.con("distance_x", &[&format!("{}.a", ids[0]), &format!("{}.b", ids[0])], Some(&json!(30)));
        let r = solved(&m);
        assert!(!r.solved && r.groups.iter().any(|g| g.contains(&c)), "{:?} {:?}", r.errors, r.groups);
        // off: the sketch solves, the dimension stays and shows what it measures, it is in no group
        off(&mut m, &c, false);
        let r = solved(&m);
        assert!(r.solved && r.errors.is_empty() && r.dof == 0, "{:?}", r.errors);
        assert!(r.groups.iter().all(|g| !g.contains(&c)) && !r.suggest.contains(&c));
        let x = r.cons.iter().find(|x| x.id == c).unwrap();
        assert!(!x.active && x.problem.is_none());
        let w = x.value.unwrap();
        assert!((w - 40.0).abs() < 1e-6 || w.abs() < 1e-6, "{w}");
        // on again: the conflict is back
        off(&mut m, &c, true);
        let r = solved(&m);
        assert!(!r.solved && r.cons.iter().find(|x| x.id == c).unwrap().active);
        // a switched-off value that could never hold says nothing either (no check of decisions/0022 for it)
        let z = m.con("radius", &[&ids[0]], Some(&json!(0)));
        off(&mut m, &c, false);
        off(&mut m, &z, false);
        let r = solved(&m);
        assert!(r.solved && r.errors.is_empty(), "{:?}", r.errors);
        // an old document has no 'active' at all: everything is on
        assert!(r.cons.iter().filter(|x| x.id != c && x.id != z).all(|x| x.active));
    }

    #[test]
    fn a_block_holds_an_entity_where_it_is() {
        let sc = Scope::default();
        let mut m = Maker::new(vec![], vec![], &sc, "");
        let l = m.add(&json!({"type": "line", "a": [1, 2], "b": [11, 5]})).unwrap()[0].clone();
        let c = m.add(&json!({"type": "circle", "center": [30, 0], "r": 4, "dims": false})).unwrap()[0].clone();
        let r = solved(&m);
        assert_eq!(r.dof, 7);
        m.con("block", &[&l, &c], None);
        let r = solved(&m);
        assert!(r.solved && r.dof == 0 && r.ent(&l).unwrap().fixed && r.ent(&c).unwrap().fixed, "dof {} {:?}", r.dof, r.errors);
        // dragging one of its points moves nothing and says why
        let r = solve(&m.ents, &m.cons, &sc, &|_| Err("".into()), Some((&format!("{l}.b"), [50.0, 50.0])));
        assert!(r.solved);
        assert_eq!(r.ent(&l).unwrap().points["b"], [11.0, 5.0]);
        assert!(r.held.as_deref().is_some_and(|h| h.starts_with(&format!("{l} is blocked by c"))), "{:?}", r.held);
        // a point is not an entity
        m.con("block", &[&format!("{l}.a")], None);
        let r = solved(&m);
        assert!(!r.solved && r.errors.iter().any(|e| e.contains("holds whole entities")), "{:?}", r.errors);
    }

    #[test]
    fn a_blocked_entity_moves_with_its_shape() {
        let sc = Scope::default();
        let mut m = Maker::new(vec![], vec![], &sc, "");
        let ids = m.add(&json!({"type": "slot", "a": [0, 0], "b": [20, 0], "w": 6, "dims": false})).unwrap();
        let g = solved(&m).ent(&ids[0]).unwrap().group.as_ref().unwrap()["id"].as_str().unwrap().to_string();
        m.con("block", &[&ids[4]], None);
        let r = solved(&m);
        assert!(r.solved && r.dof == 1, "only the width is free: dof {} {:?}", r.dof, r.errors);
        let r = solve(&m.ents, &m.cons, &sc, &|_| Err("".into()), Some((&format!("g:{g}"), [5.0, 7.0])));
        assert!(r.solved && r.held.is_none(), "{:?}", r.errors);
        let ax = r.ent(&ids[4]).unwrap();
        assert!((ax.points["a"][0] - 5.0).abs() < 1e-9 && (ax.points["a"][1] - 7.0).abs() < 1e-9, "{:?}", ax.points);
        assert!((ax.points["b"][0] - 25.0).abs() < 1e-9 && (ax.points["b"][1] - 7.0).abs() < 1e-9, "{:?}", ax.points);
        // the rest of the slot follows
        let a1 = r.ent(&ids[3]).unwrap();
        assert!(((a1.points["a"][0] - a1.points["c"][0]).hypot(a1.points["a"][1] - a1.points["c"][1]) - 3.0).abs() < 1e-3);
        // a switched-off block holds nothing
        let b = m.cons.last().unwrap().0.clone();
        off(&mut m, &b, false);
        assert_eq!(solved(&m).dof, 5);
    }

    fn ellipse_of(r: &Solved, id: &str) -> (Curve, BTreeMap<String, [f64; 2]>) {
        let e = r.ent(id).unwrap();
        (e.curves[0].clone(), e.points.clone())
    }

    #[test]
    fn an_ellipse_tangent_to_a_rectangle_is_fully_defined() {
        let sc = Scope::default();
        let mut m = Maker::new(vec![], vec![], &sc, "");
        let sides = m.add(&json!({"type": "rect", "corner": [0, 0], "w": 20, "h": 10})).unwrap();
        let e = m.add(&json!({"type": "ellipse", "center": [9, 4], "rx": 8, "ry": 4, "dims": false})).unwrap()[0].clone();
        for l in &sides {
            m.con("tangent", &[l, &e], None);
        }
        let r = solved(&m);
        assert!(r.solved && r.dof == 1, "dof {} {:?}", r.dof, r.errors);
        // the last freedom is the turn of the ellipse in the box
        m.con("horizontal", &[&format!("{e}.c"), &format!("{e}.m")], None);
        let r = solved(&m);
        assert!(r.solved && r.dof == 0 && r.ent(&e).unwrap().fixed, "dof {} {:?}", r.dof, r.errors);
        let (Curve::Ellipse { c, rx, ry, .. }, _) = ellipse_of(&r, &e) else { panic!() };
        assert!((c[0] - 10.).abs() < 1e-6 && (c[1] - 5.).abs() < 1e-6 && (rx - 10.).abs() < 1e-6 && (ry - 5.).abs() < 1e-6, "{c:?} {rx} {ry}");
    }

    #[test]
    fn points_sizes_and_equal_on_ellipses() {
        let sc = Scope::default();
        let mut m = Maker::new(vec![], vec![], &sc, "");
        let e = m.add(&json!({"type": "ellipse", "center": [0, 0], "rx": 10, "ry": 5})).unwrap()[0].clone();
        let f = m.add(&json!({"type": "ellipse", "center": [40, 0], "rx": 7, "ry": 2, "dims": false})).unwrap()[0].clone();
        let p = m.add(&json!({"type": "point", "p": [3, 7], "dims": false})).unwrap()[0].clone();
        let r = solved(&m);
        assert!(r.solved && r.dof == 5 + 2, "the ellipse shape is fully defined: dof {} {:?}", r.dof, r.errors);
        m.con("coincident", &[&p, &e], None);
        m.con("equal", &[&e, &f], None);
        let k = m.cons.iter().position(|c| c.1["type"] == "radius").unwrap();
        m.cons[k].1["value"] = json!(4);
        let r = solved(&m);
        assert!(r.solved && r.dof == 3 + 1, "dof {} {:?}", r.dof, r.errors);
        let (Curve::Ellipse { rx, ry, .. }, _) = ellipse_of(&r, &f) else { panic!() };
        assert!((rx - 10.).abs() < 1e-6 && (ry - 4.).abs() < 1e-6, "{rx} {ry}");
        let q = r.point(&p).unwrap();
        assert!(((q[0] / 10.).powi(2) + (q[1] / 4.).powi(2) - 1.0).abs() < 1e-6, "{q:?}");
        assert_eq!(r.cons[k].value, Some(4.0));
    }

    #[test]
    fn a_line_square_to_an_ellipse_and_an_arc_of_one() {
        let sc = Scope::default();
        let mut m = Maker::new(vec![], vec![], &sc, "");
        let e = m.add(&json!({"type": "ellipse", "center": [0, 0], "rx": 10, "ry": 5})).unwrap()[0].clone();
        let l = m.add(&json!({"type": "line", "a": [12, 1], "b": [20, 3]})).unwrap()[0].clone();
        m.con("perpendicular", &[&l, &e], None);
        let r = solved(&m);
        assert!(r.solved && r.dof == 3, "dof {} {:?}", r.dof, r.errors);
        // the line runs along a normal of the ellipse: through the point of it where that normal starts
        let (a, b) = (r.point(&format!("{l}.a")).unwrap(), r.point(&format!("{l}.b")).unwrap());
        let side = |t: f64| (b[0] - a[0]) * (5. * t.sin() - a[1]) - (b[1] - a[1]) * (10. * t.cos() - a[0]);
        let ts: Vec<f64> = (0..20000).map(|k| k as f64 * std::f64::consts::TAU / 20000.0).collect();
        let square = ts.windows(2).filter(|w| side(w[0]) * side(w[1]) <= 0.0).any(|w| {
            let n = [w[0].cos() / 10., w[0].sin() / 5.];
            let d = [b[0] - a[0], b[1] - a[1]];
            (d[0] * n[1] - d[1] * n[0]).abs() / (d[0].hypot(d[1]) * n[0].hypot(n[1])) < 1e-3
        });
        assert!(square, "{a:?} {b:?}");
        // an arc of an ellipse: the ends stay on it, and the curve is an arc of the kernel
        let ents = vec![("e1".to_string(), json!({"type": "ellipse", "c": [0, 0], "m": [10, 0], "rb": 5, "a": [10, 0.5], "b": [-0.5, 5]}))];
        let r = solve(&ents, &vec![], &sc, &|_| Err("".into()), None);
        assert!(r.solved && r.dof == 7, "dof {} {:?}", r.dof, r.errors);
        let Curve::EllipseArc { c, rx, ry, rot, a0, a1 } = r.ents[0].curves[0] else { panic!("{:?}", r.ents[0].curves) };
        assert!(a0.abs() < 0.2 && (a1 - std::f64::consts::FRAC_PI_2).abs() < 0.2, "{a0} {a1}");
        for k in ["a", "b"] {
            let q = r.ents[0].points[k];
            let (x, y) = (q[0] - c[0], q[1] - c[1]);
            let (u, w) = (x * rot.cos() + y * rot.sin(), y * rot.cos() - x * rot.sin());
            assert!(((u / rx).powi(2) + (w / ry).powi(2) - 1.0).abs() < 1e-6, "{q:?}");
        }
    }
}

#[cfg(test)]
mod ellipse_axes {
    use super::*;

    #[test]
    fn axes_and_foci_follow_the_ellipse() {
        let sc = Scope::default();
        let mut m = Maker::new(vec![], vec![], &sc, "");
        let e = m.add(&json!({"type": "ellipse", "center": [1, 2], "rx": 10, "ry": 6, "angle": 30})).unwrap()[0].clone();
        let made = m.ellipse_axes(&e).unwrap();
        assert_eq!(made.len(), 4);
        assert!(m.ellipse_axes(&e).unwrap_err().contains("already"));
        // stretch it: everything tied to it follows; the turn is the one freedom the shape leaves
        let k = m.cons.iter().position(|c| c.1["type"] == "distance").unwrap();
        m.cons[k].1["value"] = json!(13);
        let r = solve(&m.ents, &m.cons, &sc, &|_| Err("".into()), None);
        assert!(r.solved && r.dof == 1, "dof {} {:?}", r.dof, r.errors);
        assert!(r.cons.iter().all(|c| c.problem.is_none()), "{:?}", r.cons);
        let Curve::Ellipse { c, rx, ry, rot } = r.ent(&e).unwrap().curves[0] else { panic!() };
        assert!((rx - 13.).abs() < 1e-6 && (ry - 6.).abs() < 1e-6);
        let (u, w) = ([rot.cos(), rot.sin()], [-rot.sin(), rot.cos()]);
        let near = |p: [f64; 2], q: [f64; 2]| (p[0] - q[0]).hypot(p[1] - q[1]) < 1e-6;
        let at = |d: [f64; 2], k: f64| [c[0] + d[0] * k, c[1] + d[1] * k];
        let ends = |id: &str| [r.point(&format!("{id}.a")).unwrap(), r.point(&format!("{id}.b")).unwrap()];
        let (maj, min) = (ends(&made[0]), ends(&made[1]));
        assert!(near(maj[1], at(u, 13.)) && near(maj[0], at(u, -13.)), "{maj:?}");
        assert!((near(min[1], at(w, 6.)) && near(min[0], at(w, -6.))) || (near(min[0], at(w, 6.)) && near(min[1], at(w, -6.))), "{min:?}");
        let f = (13f64 * 13. - 36.).sqrt();
        assert!(near(r.point(&made[2]).unwrap(), at(u, f)) && near(r.point(&made[3]).unwrap(), at(u, -f)));
    }
}

#[cfg(test)]
mod splines {
    use super::*;

    fn items(v: Value) -> Items {
        v.as_object().unwrap().iter().map(|(k, v)| (k.clone(), v.clone())).collect()
    }
    fn run(ents: &Items, cons: &Items, pull: Option<(&str, [f64; 2])>) -> Solved {
        solve(ents, cons, &Scope::default(), &|_| Err("".into()), pull)
    }
    fn cubic() -> Value {
        json!({"type": "bspline", "degree": 3, "poles": [[0, 0], [3, 4], [7, 5], [10, 1], [14, 2]], "knots": [0, 0, 0, 0, 0.5, 1, 1, 1, 1], "free_poles": true})
    }

    #[test]
    fn a_spline_end_turns_tangent_to_an_arc() {
        let ents = items(json!({"e1": {"type": "arc", "c": [-5, 0], "a": [-5, -5], "b": [0, 0.3]}, "e2": cubic()}));
        let cons = items(json!({
            "c1": {"type": "fix", "of": ["e1.c", "e1.a", "e2.p4"]},
            "c2": {"type": "coincident", "of": ["e1.b", "e2.a"]},
            "c3": {"type": "tangent", "of": ["e1", "e2"]},
        }));
        let r = run(&ents, &cons, None);
        assert!(r.solved, "{:?}", r.errors);
        let Curve::Arc { c, a1, .. } = r.ent("e1").unwrap().curves[0] else { panic!() };
        let Curve::Bspline { poles, .. } = &r.ent("e2").unwrap().curves[0] else { panic!() };
        // the arc's tangent at its end runs along the first leg of the poles
        let t = [-a1.sin(), a1.cos()];
        let l = [poles[1][0] - poles[0][0], poles[1][1] - poles[0][1]];
        assert!((t[0] * l[1] - t[1] * l[0]).abs() / l[0].hypot(l[1]) < 1e-6, "{t:?} {l:?}");
        assert!(((poles[0][0] - c[0]).hypot(poles[0][1] - c[1]) - 5.).abs() < 1e-9);
        // solved poles are stored back
        let st = &r.store.iter().find(|x| x.0 == "e2").unwrap().1;
        assert!((st["poles"][0][0].as_f64().unwrap() - poles[0][0]).abs() < 1e-6);
    }

    #[test]
    fn a_spline_touches_a_line_and_a_point_slides_along_it() {
        let ents = items(json!({"e1": {"type": "line", "a": [0, 6], "b": [14, 6]}, "e2": cubic(), "e3": {"type": "point", "p": [6, 3]}}));
        let mut cons = items(json!({
            "c1": {"type": "fix", "of": ["e1", "e2.p0", "e2.p4"]},
            "c2": {"type": "tangent", "of": ["e1", "e2"]},
            "c3": {"type": "coincident", "of": ["e3", "e2"]},
        }));
        let r = run(&ents, &cons, None);
        assert!(r.solved, "{:?}", r.errors);
        // the highest point of the curve is on the line
        let top = r.ent("e2").unwrap().curves[0].sample().iter().map(|p| p[1]).fold(f64::MIN, f64::max);
        assert!(top <= 6. + 1e-9 && top > 5.99, "{top}");
        // a point on it follows the pointer along the curve; free poles bend the curve to it, held ones do not
        let bent = run(&r.store, &cons, Some(("e3", [12., 0.])));
        assert!(bent.solved && bent.point("e3").unwrap()[1] < 0.5, "{:?} {:?}", bent.errors, bent.point("e3"));
        cons.push(("c5".into(), json!({"type": "fix", "of": ["e2"]})));
        let r = run(&r.store, &cons, Some(("e3", [12., 0.])));
        assert!(r.solved, "{:?}", r.errors);
        let p = r.point("e3").unwrap();
        let seg = |a: [f64; 2], b: [f64; 2]| {
            let (d, q) = ([b[0] - a[0], b[1] - a[1]], [p[0] - a[0], p[1] - a[1]]);
            let t = ((d[0] * q[0] + d[1] * q[1]) / (d[0] * d[0] + d[1] * d[1])).clamp(0., 1.);
            (q[0] - t * d[0]).hypot(q[1] - t * d[1])
        };
        let off = r.ent("e2").unwrap().curves[0].sample().windows(2).map(|w| seg(w[0], w[1])).fold(f64::MAX, f64::min);
        assert!(p[0] > 9. && p[1] > 0.5 && off < 0.01, "{p:?} {off}");
        cons.pop();
        // two splines meet only at an end
        cons.push(("c4".into(), json!({"type": "tangent", "of": ["e2", "e4"]})));
        let mut ents = r.store.clone();
        ents.push(("e4".into(), json!({"type": "bspline", "degree": 2, "poles": [[0, 10], [5, 12], [9, 10]], "knots": [0, 0, 0, 1, 1, 1]})));
        let r = run(&ents, &cons, None);
        assert!(r.errors.iter().any(|e| e.contains("shared end")), "{:?}", r.errors);
    }

    #[test]
    fn an_old_spline_keeps_its_place() {
        let mut st = crate::doc::Store::new("t", "me");
        let mut old = cubic();
        old.as_object_mut().unwrap().remove("free_poles");
        st.commit("t", "me", vec![("f1".into(), "kind".into(), json!("feature")), ("f1".into(), "e.e5".into(), old), ("f1".into(), "e.e6".into(), cubic())]).unwrap();
        hold_old_spline_poles(&mut st);
        let part = |p: &str| -> Items { st.objs["f1"].iter().filter_map(|(k, v)| k.strip_prefix(p).map(|k| (k.to_string(), v.0.clone()))).collect() };
        let (ents, cons) = (part("e."), part("c."));
        // five poles of the old one are held, the new one is left alone
        let held: Vec<&String> = cons.iter().filter(|c| c.1["type"] == "fix").map(|c| &c.0).collect();
        assert_eq!(held.len(), 5, "{held:?}");
        assert!(ents.iter().all(|e| e.1["free_poles"] == true));
        let r = run(&ents, &cons, None);
        assert!(r.solved && r.ent("e5").unwrap().fixed && !r.ent("e6").unwrap().fixed, "{:?}", r.errors);
        // dragging moves only the free one; the same file read again comes out the same
        let r = run(&ents, &cons, Some(("e5.p2", [7., 9.])));
        assert!((r.point("e5.p2").unwrap()[1] - 5.).abs() < 1e-9);
        let r = run(&ents, &cons, Some(("e6.p2", [7., 9.])));
        assert!(r.point("e6.p2").unwrap()[1] > 6.);
        let mut again = st.clone();
        hold_old_spline_poles(&mut again);
        assert_eq!(again.to_json(), st.to_json());
    }

    #[test]
    fn a_high_degree_is_refused_with_a_reason() {
        let ents = items(json!({"e1": {"type": "bspline", "degree": 7, "poles": [[0, 0], [1, 2], [2, 3], [3, 3], [4, 2], [5, 0], [6, 1], [7, 2]], "knots": [0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 1, 1, 1, 1]}, "e2": {"type": "point", "p": [3, 2]}}));
        let cons = items(json!({"c1": {"type": "coincident", "of": ["e2", "e1"]}}));
        let r = run(&ents, &cons, None);
        assert!(r.errors.iter().any(|e| e.contains("degree 7") && e.contains("at most")), "{:?}", r.errors);
    }
}
