//! Requirements: checkable conditions kept in the document, such as "size_x <= 80" or "mass < 120".
//! They are evaluated after every change, shown in the window and reported by `check`, like tests in code.
use crate::engine::Snap;
use crate::export::{visible, Vis};
use crate::tools::r4;
use crate::V3;
use serde_json::{json, Value};
use std::cell::RefCell;
use std::collections::BTreeMap;

/// Names an expression may use besides the parameters of the document.
pub const MEASURES: &[(&str, &str)] = &[
    ("size_x", "overall size along x, mm"),
    ("size_y", "overall size along y, mm"),
    ("size_z", "overall size along z, mm"),
    ("size_max", "largest of the three sizes, mm"),
    ("size_mid", "middle one of the three sizes, mm"),
    ("size_min", "smallest of the three sizes, mm"),
    ("volume", "volume of the visible solids, mm3"),
    ("area", "surface area, mm2"),
    ("mass", "mass in grams; every part needs a material"),
    ("bodies", "number of visible bodies"),
    ("holes", "number of round holes; holes(d) counts those of diameter d"),
    ("errors", "number of features with errors"),
    ("dof", "degrees of freedom left in all sketches"),
    ("wall", "thinnest wall of the visible solids, mm"),
    ("gap", "smallest gap between parts that do not touch, mm (up to 50)"),
    ("overhang", "area that needs support in 3D printing, mm2 (faces more than 45 degrees from vertical, Z up)"),
    ("safety", "safety factor of the strength study; needs a saved study"),
];

/// What a requirement says about the model now.
pub struct Outcome {
    /// None when it could not be evaluated
    pub ok: Option<bool>,
    pub values: BTreeMap<String, f64>,
    pub error: Option<String>,
}

struct Measured<'a> {
    snap: &'a Snap,
    comp: String,
    /// expensive work such as a strength study is skipped
    cheap: bool,
    study: Option<String>,
    vis: RefCell<Option<Vec<Vis>>>,
    props: RefCell<Option<Result<BTreeMap<&'static str, f64>, String>>>,
    holes: RefCell<Option<Vec<f64>>>,
    safety: RefCell<Option<Result<f64, String>>>,
}

impl Measured<'_> {
    fn vis(&self) -> std::cell::Ref<'_, Vec<Vis>> {
        if self.vis.borrow().is_none() {
            let l: Vec<Vis> = visible(self.snap, &self.comp)
                .into_iter()
                .filter(|v| !v.hidden)
                .collect();
            *self.vis.borrow_mut() = Some(l);
        }
        std::cell::Ref::map(self.vis.borrow(), |v| v.as_ref().unwrap())
    }
    fn props(&self) -> Result<BTreeMap<&'static str, f64>, String> {
        if let Some(p) = self.props.borrow().as_ref() {
            return p.clone();
        }
        let r = (|| {
            let l = self.vis();
            let (mut vol, mut area, mut mass, mut known) = (0.0, 0.0, 0.0, true);
            let (mut lo, mut hi) = (V3::splat(f64::INFINITY), V3::splat(f64::NEG_INFINITY));
            for v in l.iter() {
                let p = crate::export::placed_props(v)?;
                let c = &self.snap.view.comps[&v.comp];
                let dn =
                    crate::export::material_density(&c.material).filter(|_| !c.material.is_empty());
                known &= dn.is_some();
                vol += p.volume;
                area += p.area;
                mass += p.volume / 1000.0 * dn.unwrap_or(0.0);
                lo = lo.min(p.min);
                hi = hi.max(p.max);
            }
            let size = if l.is_empty() { V3::ZERO } else { hi - lo };
            let mut s = [size.x, size.y, size.z];
            s.sort_by(f64::total_cmp);
            let mut m = BTreeMap::from([
                ("size_x", size.x),
                ("size_y", size.y),
                ("size_z", size.z),
                ("size_min", s[0]),
                ("size_mid", s[1]),
                ("size_max", s[2]),
                ("volume", vol),
                ("area", area),
                ("bodies", l.len() as f64),
            ]);
            if known && !l.is_empty() {
                m.insert("mass", mass);
            }
            Ok(m)
        })();
        *self.props.borrow_mut() = Some(r.clone());
        r
    }
    /// Diameters of round holes, one per hole even when its wall is split into several faces.
    fn holes(&self) -> Vec<f64> {
        if let Some(h) = self.holes.borrow().as_ref() {
            return h.clone();
        }
        let mut found: Vec<(V3, V3, f64)> = vec![];
        for v in self.vis().iter() {
            for f in &v.body.shape.topo().faces {
                let (Some(ax), Some(o), Some(r)) = (f.axis, f.origin, f.radius) else {
                    continue;
                };
                if f.kind != "cylinder" {
                    continue;
                }
                // the wall of a hole faces its axis
                if !f.inner {
                    continue;
                }
                let (ax, o) = (v.xf.dir(ax).normalize(), v.xf.pt(o));
                if found.iter().any(|(a, p, q)| {
                    (q - r).abs() < 1e-6
                        && a.cross(ax).length() < 1e-6
                        && (o - p).cross(*a).length() < 1e-4
                }) {
                    continue;
                }
                found.push((ax, o, r));
            }
        }
        let d: Vec<f64> = found.iter().map(|x| 2.0 * x.2).collect();
        *self.holes.borrow_mut() = Some(d.clone());
        d
    }
    fn safety(&self) -> Result<f64, String> {
        if let Some(s) = self.safety.borrow().as_ref() {
            return s.clone();
        }
        let r = (|| {
            if self.cheap {
                return Err(
                    "the safety factor is computed by check, not after every change".to_string(),
                );
            }
            let studies = &self.snap.view.studies;
            let st = match &self.study {
                Some(n) => studies
                    .iter()
                    .find(|s| s["name"] == n.as_str())
                    .ok_or_else(|| format!("no study '{n}'"))?,
                None if studies.len() == 1 => &studies[0],
                None if studies.is_empty() => {
                    return Err(
                        "'safety' needs a strength study: save one with analyze and 'save'".into(),
                    )
                }
                None => return Err("several studies: say which one in 'study'".into()),
            };
            let mut a = st["p"].clone();
            a["picture"] = json!(false);
            let top = a["component"]
                .as_str()
                .and_then(|c| self.snap.view.comp(c).ok())
                .map_or(self.comp.clone(), |c| c.id.clone());
            let (o, _) = crate::strength::run(self.snap, &self.snap.view.id, &top, &a)?;
            o["safety_factor"]
                .as_f64()
                .ok_or_else(|| "the study gave no safety factor".to_string())
        })();
        *self.safety.borrow_mut() = Some(r.clone());
        r
    }
    fn errors(&self) -> f64 {
        crate::asm::occurrences(
            &self.snap.view,
            &self.snap.results,
            &self.comp,
            &self.snap.placed,
        )
        .into_iter()
        .map(|o| o.comp)
        .collect::<std::collections::BTreeSet<_>>()
        .iter()
        .filter_map(|c| self.snap.results.get(c))
        .map(|r| r.status.iter().filter(|s| s.state == "error").count())
        .sum::<usize>() as f64
    }
    fn dof(&self) -> f64 {
        self.snap.results.get(&self.comp).map_or(0, |r| {
            r.state
                .sketches
                .values()
                .map(|k| k.solved.dof)
                .sum::<usize>()
        }) as f64
    }
    fn var(&self, n: &str) -> Result<f64, String> {
        // a parameter of the document wins over a measure of the same name
        if self.snap.scope.vals.contains_key(n) {
            return self.snap.scope.get(n);
        }
        match n {
            "holes" => Ok(self.holes().len() as f64),
            "errors" => Ok(self.errors()),
            "dof" => Ok(self.dof()),
            "safety" => self.safety(),
            "gap" => {
                let l: Vec<Vis> = self
                    .vis()
                    .iter()
                    .filter(|v| v.body.solid())
                    .cloned()
                    .collect();
                crate::tools::query::min_gap(&l, 50.0)?.ok_or_else(|| {
                    "no two parts are within 50 mm of each other without touching".into()
                })
            }
            "overhang" => {
                let l: Vec<Vis> = self
                    .vis()
                    .iter()
                    .filter(|v| v.body.solid())
                    .cloned()
                    .collect();
                crate::tools::query::overhang_area(&l, V3::Z, 45.0)
            }
            "wall" => {
                // fewer probes after every change, more when asked
                let n = if self.cheap { 400 } else { 1500 };
                let l: Vec<Vis> = self
                    .vis()
                    .iter()
                    .filter(|v| v.body.solid())
                    .cloned()
                    .collect();
                crate::tools::query::min_wall(&l, n)?
                    .ok_or_else(|| "no wall could be measured".into())
            }
            "mass" => self.props()?.get("mass").copied().ok_or_else(|| {
                "'mass' needs a material on every part: set one with component_edit".into()
            }),
            _ if MEASURES.iter().any(|m| m.0 == n) => self
                .props()?
                .get(n)
                .copied()
                .ok_or_else(|| format!("'{n}' is not known")),
            _ => self.snap.scope.get(n),
        }
    }
}

/// Splits "a && b", "a and b" into parts that are checked one by one.
fn parts(e: &str) -> Vec<String> {
    let mut out = vec![];
    for p in e.split("&&") {
        let mut rest = p.to_string();
        while let Some(i) = rest.to_ascii_lowercase().find(" and ") {
            out.push(rest[..i].trim().to_string());
            rest = rest[i + 5..].to_string();
        }
        out.push(rest.trim().to_string());
    }
    out.retain(|x| !x.is_empty());
    out
}

/// Evaluates one condition against a component.
pub fn evaluate(snap: &Snap, comp: &str, expr: &str, study: Option<&str>, cheap: bool) -> Outcome {
    let m = Measured {
        snap,
        comp: comp.into(),
        cheap,
        study: study.map(String::from),
        vis: RefCell::new(None),
        props: RefCell::new(None),
        holes: RefCell::new(None),
        safety: RefCell::new(None),
    };
    let used = RefCell::new(BTreeMap::new());
    let vars = |n: &str| {
        let v = m.var(n)?;
        used.borrow_mut().insert(n.to_string(), r4(v));
        Ok(v)
    };
    let funcs = |n: &str, a: &[f64]| -> Option<Result<f64, String>> {
        (n == "holes").then(|| {
            let d = m.holes();
            let k = match a {
                [] => d.len(),
                [x] => d.iter().filter(|h| (*h - x).abs() < 0.011).count(),
                [lo, hi] => d
                    .iter()
                    .filter(|h| **h >= lo - 1e-6 && **h <= hi + 1e-6)
                    .count(),
                _ => {
                    return Err(
                        "holes() takes a diameter, or the smallest and largest diameter".into(),
                    )
                }
            };
            used.borrow_mut().insert(
                if a.is_empty() {
                    "holes".into()
                } else {
                    format!(
                        "holes({})",
                        a.iter()
                            .map(|x| r4(*x).to_string())
                            .collect::<Vec<_>>()
                            .join(", ")
                    )
                },
                k as f64,
            );
            Ok(k as f64)
        })
    };
    let mut ok = Some(true);
    let mut error = None;
    for p in parts(expr) {
        match crate::expr::eval_with(&p, &vars, Some(&funcs)) {
            Ok(v) => {
                if v == 0.0 {
                    ok = ok.map(|_| false);
                }
            }
            Err(e) => {
                ok = None;
                error = Some(e);
                break;
            }
        }
    }
    if parts(expr).is_empty() {
        ok = None;
        error = Some("empty condition".into());
    }
    Outcome {
        ok,
        values: used.into_inner(),
        error,
    }
}

/// All requirements of a document, each with its state: "pass", "fail" or "unknown".
pub fn all(snap: &Snap, cheap: bool) -> Vec<Value> {
    snap.view
        .reqs
        .iter()
        .map(|r| {
            let comp = r["component"].as_str().filter(|c| !c.is_empty()).and_then(|c| snap.view.comp(c).ok()).map_or(crate::doc::ROOT.to_string(), |c| c.id.clone());
            let e = r["expr"].as_str().unwrap_or("");
            let o = evaluate(snap, &comp, e, r["study"].as_str(), cheap);
            let mut v = json!({"id": r["id"], "expr": e, "state": match o.ok { Some(true) => "pass", Some(false) => "fail", None => "unknown" }, "values": o.values});
            for k in ["text", "component", "study", "by"] {
                if r[k].as_str().is_some_and(|s| !s.is_empty()) {
                    v[k] = r[k].clone();
                }
            }
            if let Some(e) = o.error {
                v["error"] = json!(e);
            }
            v
        })
        .collect()
}
