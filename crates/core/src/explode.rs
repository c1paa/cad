//! Exploded views kept in the document: steps that each move some parts of an assembly by a vector, one after
//! another. The window plays them, drawings show the parts where the last step leaves them.
use crate::engine::Snap;
use crate::export::Vis;
use glam::DVec3;
use serde_json::{json, Value};
use std::collections::HashMap;
use tenon_kernel::Xf;

type R<T> = Result<T, String>;

pub struct Step {
    /// instance ids directly under the assembly
    pub parts: Vec<String>,
    pub mv: DVec3,
    pub note: String,
}

fn v3(v: &Value) -> Option<DVec3> {
    let a = v.as_array()?;
    (a.len() == 3).then(|| {
        DVec3::new(
            a[0].as_f64().unwrap_or(0.0),
            a[1].as_f64().unwrap_or(0.0),
            a[2].as_f64().unwrap_or(0.0),
        )
    })
}

/// The steps of a kept view as stored.
pub fn steps(e: &Value) -> Vec<Step> {
    e["steps"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|s| Step {
            parts: s["parts"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|p| p.as_str().map(String::from))
                .collect(),
            mv: v3(&s["move"]).unwrap_or(DVec3::ZERO),
            note: s["note"].as_str().unwrap_or("").into(),
        })
        .collect()
}

/// How far each instance has moved after 'upto' steps (all when None); a fraction plays a step part way.
pub fn offsets(l: &[Step], upto: Option<f64>) -> HashMap<String, DVec3> {
    let upto = upto.unwrap_or(l.len() as f64);
    let mut o: HashMap<String, DVec3> = HashMap::new();
    for (i, s) in l.iter().enumerate() {
        let k = (upto - i as f64).clamp(0.0, 1.0);
        if k <= 0.0 {
            break;
        }
        for p in &s.parts {
            *o.entry(p.clone()).or_default() += s.mv * k;
        }
    }
    o
}

/// A kept view by name.
pub fn find<'a>(snap: &'a Snap, name: &str) -> R<&'a Value> {
    snap.view
        .explodes
        .iter()
        .find(|e| e["name"] == name)
        .ok_or_else(|| {
            let l: Vec<&str> = snap
                .view
                .explodes
                .iter()
                .filter_map(|e| e["name"].as_str())
                .collect();
            if l.is_empty() {
                format!(
                    "no exploded view '{name}': there are none yet, make one with the tool explode"
                )
            } else {
                format!("no exploded view '{name}'. Kept: {}", l.join(", "))
            }
        })
}

/// Moves the bodies of the parts as the view leaves them.
pub fn apply(l: &mut [Vis], off: &HashMap<String, DVec3>) {
    for v in l.iter_mut() {
        if let Some(d) = v.path.split('/').next().and_then(|t| off.get(t)) {
            v.xf = Xf::translate(*d).mul(&v.xf);
        }
    }
}

/// Steps that pull every part under the top straight away from the middle of the assembly, k times its distance,
/// the parts farthest out first.
pub fn auto(l: &[Vis], k: f64) -> Vec<Value> {
    let mut boxes: Vec<(String, DVec3, DVec3)> = vec![];
    for v in l.iter().filter(|v| !v.path.is_empty()) {
        let top = v.path.split('/').next().unwrap().to_string();
        let p = v.body.shape.transform(&v.xf).map(|s| s.props()).ok();
        let Some(p) = p else { continue };
        match boxes.iter_mut().find(|b| b.0 == top) {
            Some(b) => {
                b.1 = b.1.min(p.min);
                b.2 = b.2.max(p.max);
            }
            None => boxes.push((top, p.min, p.max)),
        }
    }
    let (lo, hi) = boxes.iter().fold(
        (DVec3::splat(f64::INFINITY), DVec3::splat(f64::NEG_INFINITY)),
        |a, b| (a.0.min(b.1), a.1.max(b.2)),
    );
    let c = (lo + hi) / 2.0;
    let mut out: Vec<(f64, Value)> = boxes
        .iter()
        .filter_map(|(id, a, b)| {
            let d = ((*a + *b) / 2.0 - c) * k;
            (d.length() > 1e-6).then(|| {
                (
                    d.length(),
                    json!({"parts": [id], "move": [r3(d.x), r3(d.y), r3(d.z)]}),
                )
            })
        })
        .collect();
    out.sort_by(|a, b| b.0.total_cmp(&a.0));
    out.into_iter().map(|x| x.1).collect()
}

fn r3(x: f64) -> f64 {
    (x * 1000.0).round() / 1000.0
}
