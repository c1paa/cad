//! Data for the window: the whole document as one JSON value, meshes as compact binary.
use serde_json::{json, Map, Value};
use std::sync::Arc;
use tenon_core::engine::{Doc, Engine, Snap};
use tenon_core::eval::CompResult;
use tenon_core::geo::{Datum, SketchOut};
use tenon_core::{asm, export};
use tenon_kernel::Frame;

fn hex(c: [u8; 3]) -> String {
    format!("#{:02x}{:02x}{:02x}", c[0], c[1], c[2])
}
pub fn frame(f: &Frame) -> Value {
    json!({"o": f.o, "x": f.x, "y": f.y, "z": f.z})
}

pub fn solved(k: &tenon_core::sketch::Solved) -> Value {
    let ents: Vec<Value> = k
        .ents
        .iter()
        .map(|e| {
            let mut v = json!({"id": e.id, "type": e.ty, "construction": e.construction, "external": e.external, "fixed": e.fixed, "points": e.points, "lines": e.curves.iter().map(|c| c.sample()).collect::<Vec<_>>()});
            // the slot, polygon or rectangle it is part of
            if let Some(g) = &e.group {
                v["group"] = g.clone();
            }
            v
        })
        .collect();
    json!({"entities": ents, "constraints": k.cons, "dof": k.dof, "solved": k.solved, "errors": k.errors, "groups": k.groups, "suggest": k.suggest, "held": k.held})
}

pub fn sketch(k: &SketchOut) -> Value {
    let mut v = solved(&k.solved);
    v["frame"] = frame(&k.frame);
    // open ends and ends that almost meet, drawn and offered to close in the window
    let a = tenon_core::sketch_check::analyse(&k.solved, tenon_core::sketch_check::default_tol(&k.solved));
    if !a.is_empty() {
        v["analysis"] = json!(a);
    }
    if let Ok((s, r)) = k.regions() {
        v["regions"] = json!(r);
        // filled areas to click on
        v["region_mesh"] = Value::Array(
            (0..r.len())
                .map(|i| {
                    s.face(i).and_then(|f| f.mesh(0.2, 0.3)).map_or(Value::Null, |m| {
                        let p: Vec<f64> = m.pos.iter().flat_map(|p| { let (x, y) = k.frame.to2d(glam(p)); [x, y] }).collect();
                        json!({"p": p, "i": m.idx})
                    })
                })
                .collect(),
        );
    }
    v
}
fn glam(p: &[f32; 3]) -> tenon_core::V3 {
    tenon_core::V3::new(p[0] as f64, p[1] as f64, p[2] as f64)
}

/// Bodies, sketches, datums and messages of one computed component.
pub fn result(snap: &Snap, comp: &str, r: &CompResult, finished: bool) -> Value {
    let c = snap.view.comps.get(comp);
    let bodies: Vec<Value> = r
        .state
        .bodies
        .iter()
        .map(|b| {
            let p = if finished { b.shape.mass_props() } else { b.shape.props() };
            let m = c.and_then(|c| c.bodies.get(&b.id));
            json!({"id": b.id, "name": m.and_then(|m| m["name"].as_str()).unwrap_or(&b.name), "mesh": b.shape.uid(), "color": hex(export::body_color(snap, comp, &b.id)), "hidden": m.is_some_and(|m| m["hidden"] == true), "min": p.min, "max": p.max, "volume": p.volume, "by": b.by, "is_mesh": b.mesh, "reference": b.reference, "surface": b.surface})
        })
        .collect();
    let sk: Map<String, Value> = r.state.sketches.iter().map(|(k, s)| (k.clone(), sketch(s))).collect();
    let dt: Map<String, Value> = r
        .state
        .datums
        .iter()
        .map(|(k, d)| {
            (k.clone(), match d {
                Datum::Plane(f) => json!({"plane": frame(f)}),
                Datum::Axis(o, d) => json!({"axis": {"o": o, "d": d}}),
                Datum::Point(p) => json!({"point": p}),
            })
        })
        .collect();
    json!({"bodies": bodies, "sketches": sk, "datums": dt, "status": r.status})
}

pub fn doc(e: &Engine, d: &Arc<Doc>, me: &str) -> Value {
    let s = d.snap();
    let v = &s.view;
    let comps: Map<String, Value> = v
        .comps
        .values()
        .map(|c| {
            let mut o = json!({"id": c.id, "name": c.name, "color": c.color, "material": c.material, "note": c.note, "features": c.features});
            if c.link.is_object() {
                o["link"] = c.link.clone();
            }
            if let Some(r) = s.results.get(&c.id) {
                if let Value::Object(m) = result(&s, &c.id, r, true) {
                    m.into_iter().for_each(|(k, x)| o[k] = x);
                }
            } else {
                for k in ["bodies", "status"] {
                    o[k] = json!([]);
                }
                for k in ["sketches", "datums"] {
                    o[k] = json!({});
                }
            }
            let pl = s.placed.get(&c.id);
            o["instances"] = c
                .instances
                .iter()
                .map(|i| {
                    let x = pl.and_then(|p| p.xf.get(&i.id).copied()).unwrap_or_else(|| asm::instance_xf(i));
                    let (at, rot) = asm::xf_euler(&x);
                    json!({"id": i.id, "name": i.name, "component": i.comp, "xf": x.0, "at": at, "rot": rot, "fixed": i.fixed, "hidden": i.hidden})
                })
                .collect();
            o["joints"] = c.joints.iter().map(|j| json!({"id": j.id, "name": j.name, "type": j.ty, "params": j.p, "free": asm::freedoms(&j.ty), "problem": pl.and_then(|p| p.problems.get(&j.id))})).collect();
            if let Some((w, n)) = d.claims.lock().get(&c.id) {
                o["claim"] = json!({"by": w, "note": n});
            }
            (c.id.clone(), o)
        })
        .collect();
    let params: Vec<Value> = v
        .params
        .iter()
        .map(|p| {
            let (val, err) = match s.scope.vals.get(&p.name) {
                Some(Ok(x)) => (json!(x), Value::Null),
                Some(Err(e)) => (Value::Null, json!(e)),
                None => (Value::Null, Value::Null),
            };
            json!({"id": p.id, "name": p.name, "expr": p.expr, "note": p.note, "value": val, "error": err})
        })
        .collect();
    let log: Vec<Value> = d.log.lock().iter().rev().take(40).map(|l| json!({"time": l.time, "by": l.by, "label": l.label})).collect();
    let (u, r) = d.can_undo(me);
    json!({
        "id": d.id, "name": v.name, "units": v.units, "angle_units": v.angle_units, "decimals": v.decimals, "branch": d.store.lock().get(tenon_core::doc::META, "branch"), "file": *d.path.lock(), "rev": s.rev, "busy": s.busy, "params": params, "components": comps,
        "comments": v.comments, "versions": v.versions, "studies": v.studies, "motions": v.motions, "explodes": v.explodes, "animations": v.anims, "cams": v.cams, "configs": v.configs, "config": v.config, "param_links": v.param_links, "requirements": tenon_core::req::all(&s, true), "measurements": tenon_core::measure::list(&s, None), "log": log, "can_undo": u, "can_redo": r, "saved": d.is_saved(),
        "may": match d.may.load(std::sync::atomic::Ordering::Relaxed) { 0 => "view", 1 => "comment", _ => "edit" },
        "plugins": e.plugins(Some(v)).into_iter().map(|(k, p)| (k, p.meta)).collect::<Map<_, _>>(),
    })
}
