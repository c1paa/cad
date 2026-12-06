//! Rebuilding foreign histories: features are evaluated while they are translated, compared with reference
//! geometry where the source has it, and replaced by that geometry when they do not match.
use crate::doc::{Feature, View};
use crate::expr::Scope;
use crate::feature::{self, Ctx};
use crate::geo::State;
use crate::import::Build;
use crate::sketch::{solve, Items};
use glam::DVec3;
use serde_json::{json, Map, Value};
use std::collections::BTreeMap;
use std::sync::Arc;
use tenon_kernel::{Frame, Shape};

type R<T> = Result<T, String>;

pub struct Replay {
    pub comp: String,
    pub st: State,
    pub feats: Vec<Feature>,
    pub scope: Scope,
    blobs: BTreeMap<String, Arc<Vec<u8>>>,
    plugins: BTreeMap<String, (String, String)>,
    pub notes: Vec<String>,
    /// features that had to be replaced by plain geometry
    pub replaced: usize,
}

pub fn near(a: f64, b: f64) -> bool {
    (a - b).abs() < 2e-4 * a.abs().max(b.abs()) + 1e-6
}

impl Replay {
    pub fn new(comp: &str, scope: &Scope) -> Replay {
        Replay {
            comp: comp.into(),
            st: State::default(),
            feats: vec![],
            scope: scope.clone(),
            blobs: BTreeMap::new(),
            plugins: BTreeMap::new(),
            notes: vec![],
            replaced: 0,
        }
    }
    pub fn volume(&self) -> f64 {
        self.st.bodies.iter().map(|b| b.shape.props().volume).sum()
    }

    /// Evaluates a feature and keeps it when it works.
    pub fn add(
        &mut self,
        b: &mut Build,
        ty: &str,
        name: &str,
        p: Value,
        ents: Items,
        cons: Items,
    ) -> R<String> {
        let p: Map<String, Value> = p
            .as_object()
            .cloned()
            .unwrap_or_default()
            .into_iter()
            .filter(|(_, v)| !v.is_null())
            .collect();
        crate::spec::validate(ty, &p, false)?;
        let id = b.id("f");
        let clean: String = name
            .chars()
            .map(|c| if ".|&()#/".contains(c) { '_' } else { c })
            .collect();
        let taken: Vec<&str> = self.feats.iter().map(|f| f.name.as_str()).collect();
        let f = Feature {
            id: id.clone(),
            comp: self.comp.clone(),
            ty: ty.into(),
            name: crate::tools::free_name(if clean.is_empty() { ty } else { &clean }, &taken),
            suppressed: false,
            pos: String::new(),
            p,
            ents,
            cons,
            by: String::new(),
        };
        let mut st = self.st.clone();
        st.names.insert(id.clone(), f.name.clone());
        let w = feature::run(
            &mut st,
            &f,
            &Ctx {
                scope: &self.scope,
                blobs: &self.blobs,
                plugins: &self.plugins,
                depth: 0,
            },
        )?;
        if ty == "sketch"
            && st
                .sketches
                .get(&id)
                .is_some_and(|k| !k.solved.errors.is_empty())
        {
            return Err(w.join("; "));
        }
        self.st = st;
        self.feats.push(f);
        Ok(id)
    }

    /// Adds a sketch. Constraints that do not hold are left out; when nothing helps the geometry is kept as drawn.
    pub fn sketch(
        &mut self,
        b: &mut Build,
        name: &str,
        p: Value,
        ents: Items,
        mut cons: Items,
    ) -> R<String> {
        let fr = feature::sketch_frame(&self.st, p.as_object().unwrap(), &self.scope)?;
        let st = self.st.clone();
        let ext = |v: &Value| feature::external(&st, &fr, v);
        let drawn = solve(&ents, &vec![], &self.scope, &ext, None);
        let total = cons.len();
        let moved = |r: &crate::sketch::Solved| {
            r.ents
                .iter()
                .zip(&drawn.ents)
                .flat_map(|(a, b)| {
                    a.points.iter().filter_map(|(k, p)| {
                        b.points.get(k).map(|q| (p[0] - q[0]).hypot(p[1] - q[1]))
                    })
                })
                .fold(0.0, f64::max)
        };
        for _ in 0..40 {
            let r = solve(&ents, &cons, &self.scope, &ext, None);
            if r.solved && moved(&r) < 0.05 {
                // redundant ones only make noise
                let red: Vec<String> = r
                    .cons
                    .iter()
                    .filter(|c| c.problem.is_some())
                    .map(|c| c.id.clone())
                    .collect();
                cons.retain(|c| !red.contains(&c.0));
                let r = solve(&ents, &cons, &self.scope, &ext, None);
                let e2 = r.store.iter().cloned().collect::<BTreeMap<_, _>>();
                let ents = ents
                    .iter()
                    .map(|(k, v)| (k.clone(), e2.get(k).cloned().unwrap_or_else(|| v.clone())))
                    .collect();
                for (k, v) in &r.store_cons {
                    if let Some(c) = cons.iter_mut().find(|c| c.0 == *k) {
                        c.1 = v.clone();
                    }
                }
                let lost = total - cons.len() - red.len().min(total - cons.len());
                if lost > 0 {
                    self.notes.push(format!(
                        "{name}: {lost} of {total} constraints could not be carried over"
                    ));
                }
                return self.add(b, "sketch", name, p, ents, cons);
            }
            // take out what conflicts; without a culprit drop the last one
            let bad: Vec<String> = r
                .cons
                .iter()
                .filter(|c| {
                    c.problem
                        .as_ref()
                        .is_some_and(|p| !p.starts_with("redundant"))
                })
                .map(|c| c.id.clone())
                .collect();
            if cons.is_empty() {
                break;
            }
            match bad.last() {
                Some(x) => cons.retain(|c| c.0 != *x),
                None => drop(cons.pop()),
            }
        }
        self.notes.push(format!(
            "{name}: the constraints could not be carried over, the geometry is fixed as drawn"
        ));
        let ents = ents
            .into_iter()
            .map(|(k, mut v)| {
                if v["type"] != "ref" {
                    v["fixed"] = json!(true);
                }
                (k, v)
            })
            .collect();
        self.add(b, "sketch", name, p, ents, vec![])
    }

    /// Puts reference geometry in place of everything there is so far.
    pub fn replace_all(&mut self, b: &mut Build, name: &str, shape: &Shape, why: &str) -> R<()> {
        let ids: Vec<String> = self.st.bodies.iter().map(|b| b.id.clone()).collect();
        if !ids.is_empty() {
            self.add(
                b,
                "delete_body",
                &format!("Before {name}"),
                json!({"bodies": ids}),
                vec![],
                vec![],
            )?;
        }
        let h = b.s.add_blob(shape.to_brep()?);
        self.blob(&h, b);
        self.add(
            b,
            "import",
            name,
            json!({"blob": h, "source": why, "op": "new"}),
            vec![],
            vec![],
        )?;
        self.replaced += 1;
        self.notes.push(format!(
            "{name}: {why}; its exact geometry was taken instead"
        ));
        Ok(())
    }

    /// Makes a blob of the document known to the evaluation.
    pub fn blob(&mut self, h: &str, b: &Build) {
        self.blobs.insert(h.into(), b.s.blobs[h].clone());
    }

    /// Does the model match a reference shape?
    pub fn matches(&self, reference: &Shape) -> bool {
        let (a, r) = (self.volume(), reference.props());
        if !near(a, r.volume) {
            return false;
        }
        let (lo, hi) = self.st.bounds();
        let tol = (r.max - r.min).length() * 1e-3 + 1e-4;
        lo.distance(r.min) < tol && hi.distance(r.max) < tol
    }

    /// Names a plane the way a person would: base plane, offset plane, or a face that carries the same frame.
    pub fn plane_for(&self, f: &Frame, prefer_face: bool) -> Value {
        let same = |g: &Frame| {
            g.o.distance(f.o) < 1e-5 && g.x.distance(f.x) < 1e-6 && g.z.distance(f.z) < 1e-6
        };
        if prefer_face {
            for (bi, b) in self.st.bodies.iter().enumerate() {
                for fc in &b.shape.topo().faces {
                    if fc.kind == "plane"
                        && fc.normal.dot(f.z) > 0.999999
                        && (fc.center - f.o).dot(f.z).abs() < 1e-5
                    {
                        let v = json!({"ref": fc.name, "at": crate::tools::v3(fc.center)});
                        if self.st.plane(&v).is_ok_and(|g| same(&g)) {
                            return json!({ "plane": v });
                        }
                    }
                }
                let _ = bi;
            }
        }
        for (n, g) in [("XY", Frame::XY), ("XZ", Frame::XZ), ("YZ", Frame::YZ)] {
            let d = f.o.dot(g.z);
            if same(&g.offset(d)) {
                return if d.abs() < 1e-9 {
                    json!({ "plane": n })
                } else {
                    json!({"plane": n, "offset": round(d)})
                };
            }
        }
        json!({"plane": {"origin": f.o.to_array().map(round), "normal": f.z.to_array(), "x": f.x.to_array()}})
    }

    /// The edge or face of the model closest to one of a reference shape.
    pub fn edge_like(&self, mid: DVec3, len: f64) -> Option<Value> {
        let mut best: Option<(f64, Value)> = None;
        for b in &self.st.bodies {
            for e in &b.shape.topo().edges {
                if matches!(e.kind.as_str(), "seam" | "degenerate") {
                    continue;
                }
                let d = e.mid.distance(mid) + (e.length - len).abs();
                if best.as_ref().is_none_or(|b| d < b.0) {
                    best = Some((d, json!({"ref": e.name, "at": crate::tools::v3(e.mid)})));
                }
            }
        }
        best.filter(|b| b.0 < 0.05 + len * 0.01).map(|b| b.1)
    }
    pub fn face_like(&self, center: DVec3, area: f64) -> Option<Value> {
        let mut best: Option<(f64, Value)> = None;
        for b in &self.st.bodies {
            for f in &b.shape.topo().faces {
                let d = f.center.distance(center) + (f.area - area).abs() / area.sqrt().max(1e-6);
                if best.as_ref().is_none_or(|b| d < b.0) {
                    best = Some((d, json!({"ref": f.name, "at": crate::tools::v3(f.center)})));
                }
            }
        }
        best.filter(|b| b.0 < 0.05 + area.sqrt() * 0.02)
            .map(|b| b.1)
    }
    /// Face that contains a point.
    pub fn face_at(&self, p: DVec3) -> Option<Value> {
        let probe = Shape::sphere(&Frame { o: p, ..Frame::XY }, 1e-5, "p").ok()?;
        let mut best: Option<(f64, Value)> = None;
        for b in &self.st.bodies {
            for (i, f) in b.shape.topo().faces.iter().enumerate() {
                if let Ok((d, ..)) = Shape::distance(
                    &b.shape,
                    tenon_kernel::Kind::Face,
                    i,
                    &probe,
                    tenon_kernel::Kind::Body,
                    0,
                ) {
                    if best.as_ref().is_none_or(|b| d < b.0) {
                        best = Some((d, json!({"ref": f.name, "at": crate::tools::v3(f.center)})));
                    }
                }
            }
        }
        best.filter(|b| b.0 < 0.02).map(|b| b.1)
    }

    /// Writes the features into the document change.
    pub fn store(self, b: &mut Build) -> (usize, usize, Vec<String>) {
        let n = self.feats.len();
        for mut f in self.feats {
            f.p.remove("_src"); // a note of the importer
            b.put_feature(f);
        }
        (n, self.replaced, self.notes)
    }
}

pub fn round(v: f64) -> f64 {
    let r = (v * 1e7).round() / 1e7;
    if r == 0.0 {
        0.0
    } else {
        r
    }
}

/// Parameters that an import brings along, as a scope for evaluation.
pub fn scope_with(v: &View, extra: &[(String, String)]) -> Scope {
    let mut d: Vec<(String, String)> = v
        .params
        .iter()
        .map(|p| (p.name.clone(), p.expr.clone()))
        .collect();
    for (n, e) in extra {
        if !d.iter().any(|x| x.0 == *n) {
            d.push((n.clone(), e.clone()));
        }
    }
    Scope::new(&d)
}
