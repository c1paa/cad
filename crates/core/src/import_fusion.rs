//! Fusion timelines as JSON: the files written by the Tenon add-in for Fusion (addons/fusion) and the
//! "reconstruction" format of the Fusion 360 Gallery dataset. Lengths are centimetres, angles radians.
//!
//! Every step carries proof of what it should have produced (volume, points on faces); steps that cannot be
//! rebuilt fall back to the STEP file that the add-in saved for them.
use crate::doc::ROOT;
use crate::engine::{Doc, Engine};
use crate::import::Build;
use crate::replay::{near, round, scope_with, Replay};
use crate::sketch::Items;
use crate::tools::{r4, v3};
use glam::DVec3;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;
use tenon_kernel::{Frame, Kind, Shape, Xf};

type R<T> = Result<T, String>;

fn vec(v: &Value) -> DVec3 {
    let g = |k: &str| v[k].as_f64().unwrap_or(0.0);
    DVec3::new(g("x"), g("y"), g("z"))
}
fn pos(v: &Value) -> DVec3 {
    vec(v) * 10.0
}
fn frame(t: &Value) -> Frame {
    Frame {
        o: pos(&t["origin"]),
        x: vec(&t["x_axis"]).normalize(),
        y: vec(&t["y_axis"]).normalize(),
        z: vec(&t["z_axis"]).normalize(),
    }
}

struct Names {
    /// names that became parameters
    known: Vec<String>,
}

/// A model parameter as an expression when it can be understood, else as a number in mm or degrees.
fn par(p: &Value, scale: f64, sc: &crate::expr::Scope, n: &Names) -> Value {
    let v = if p.is_number() {
        p.as_f64().unwrap_or(0.0)
    } else {
        p["value"].as_f64().unwrap_or(0.0)
    } * scale;
    if let Some(e) = p["expression"].as_str() {
        let uses = n.known.iter().any(|k| {
            e.split(|c: char| !c.is_alphanumeric() && c != '_')
                .any(|w| w == k)
        });
        if uses && sc.eval(e).is_ok_and(|x| near(x, v)) {
            return json!(e);
        }
    }
    json!(round(v))
}

pub fn import(
    e: &Arc<Engine>,
    d: &Arc<Doc>,
    v: &Value,
    by: &str,
    into: Option<String>,
    stem: &str,
    dir: Option<&Path>,
) -> R<Value> {
    // the dataset format holds one component; the add-in wraps several
    let comps: Vec<Value> = match v["components"].as_array() {
        Some(l) => l.clone(),
        None => vec![
            json!({"id": "c", "name": v["metadata"]["component_name"].as_str().filter(|s| *s != "Untitled").unwrap_or(stem), "timeline": v["timeline"], "entities": v["entities"], "properties": v["properties"]}),
        ],
    };
    let (out, ..) = e.edit(d, &format!("import {stem}"), by, |s, view| {
        let root_empty = view.comps[ROOT].features.is_empty() && view.comps[ROOT].instances.is_empty();
        let params: Vec<(String, String)> = v["parameters"].as_array().into_iter().flatten().filter(|p| p["user"].as_bool() != Some(false)).filter_map(|p| Some((p["name"].as_str()?.to_string(), p["expression"].as_str()?.to_string()))).collect();
        let sc = scope_with(view, &params);
        let good: Vec<(String, String)> = params.into_iter().filter(|(n, _)| sc.vals.get(n).is_some_and(|x| x.is_ok())).collect();
        let sc = scope_with(view, &good);
        let names = Names { known: good.iter().map(|g| g.0.clone()).collect() };
        let mut b = Build::new(s);
        for (n, x) in &good {
            let note = v["parameters"].as_array().and_then(|l| l.iter().find(|p| p["name"] == n.as_str())).and_then(|p| p["comment"].as_str()).unwrap_or("").to_string();
            b.param(n, x, &note);
        }
        let occ = v["occurrences"].as_array().cloned().unwrap_or_default();
        let single = comps.len() == 1 && occ.is_empty() && (into.is_some() || root_empty);
        let (mut list, mut notes, mut total, mut repl) = (vec![], vec![], 0, 0);
        let mut made: HashMap<String, String> = HashMap::new();
        for c in &comps {
            let name = c["name"].as_str().unwrap_or(stem);
            // the top component of a multi-part design becomes the assembly itself
            let top = c["root"].as_bool() == Some(true) && root_empty && into.is_none();
            let id = if single || top { into.clone().unwrap_or_else(|| ROOT.into()) } else { b.component(name, None) };
            made.insert(c["id"].as_str().unwrap_or("c").into(), id.clone());
            let mut r = Replay::new(&id, &sc);
            let err = timeline(c, &mut r, &mut b, &names, dir);
            if let Err(m) = err {
                r.notes.push(m);
            }
            let want = c["properties"]["volume"].as_f64().map(|v| v * 1000.0);
            let have = r.volume();
            let ok = want.map(|w| near(w, have));
            if ok == Some(false) {
                r.notes.push(format!("{name}: the volume is {} mm3, in Fusion it was {}", r4(have), r4(want.unwrap())));
            }
            let (n, k, nt) = r.store(&mut b);
            total += n;
            repl += k;
            notes.extend(nt);
            if n > 0 || !top {
                list.push(json!({"id": id, "name": name, "features": n, "replaced_by_geometry": k, "volume": r4(have), "matches_original": ok}));
            }
            if !single && !top && occ.is_empty() {
                b.instance(ROOT, &id, name, &Xf::IDENTITY);
            }
        }
        for o in &occ {
            let (Some(c), p) = (made.get(o["component"].as_str().unwrap_or("")), o["parent"].as_str().and_then(|p| made.get(p)).cloned().unwrap_or_else(|| into.clone().unwrap_or_else(|| ROOT.into()))) else { continue };
            let f = frame(&o["transform"]);
            let i = b.instance(&p, c, o["name"].as_str().unwrap_or("Part"), &Xf::from_frame(&f));
            if o["grounded"].as_bool() == Some(true) {
                b.set(&i, "fixed", json!(true));
            }
        }
        Ok((b.sets, json!({"features": total, "replaced_by_geometry": repl, "parameters": good.len(), "components": list, "notes": notes})))
    })?;
    Ok(out)
}

struct Sk {
    id: String,
    /// Fusion curve id to ours
    curves: HashMap<String, String>,
    profiles: Value,
}

fn timeline(c: &Value, r: &mut Replay, b: &mut Build, names: &Names, dir: Option<&Path>) -> R<()> {
    let ents = &c["entities"];
    let mut sks: HashMap<String, Sk> = HashMap::new();
    let mut made: HashMap<String, String> = HashMap::new();
    for t in c["timeline"].as_array().ok_or("the timeline is missing")? {
        let key = t["entity"].as_str().unwrap_or("");
        let x = &ents[key];
        let ty = x["type"].as_str().unwrap_or("");
        let name = x["name"].as_str().unwrap_or(ty);
        if t["suppressed"].as_bool() == Some(true) || x["suppressed"].as_bool() == Some(true) {
            r.notes
                .push(format!("{name}: suppressed in Fusion, left out"));
            continue;
        }
        if ty == "Sketch" {
            match sketch(x, name, r, b, names) {
                Ok(s) => drop(sks.insert(key.into(), s)),
                Err(m) => r.notes.push(format!("{name}: {m}")),
            }
            continue;
        }
        let (st, n, nn) = (r.st.clone(), r.feats.len(), r.notes.len());
        let mut why = String::new();
        let mut done = false;
        for p in variants(x, ty, r, &sks, &made, names).unwrap_or_else(|m| {
            why = m;
            vec![]
        }) {
            let (fty, p) = p;
            let res = r.add(b, &fty, name, p, vec![], vec![]);
            match res {
                Ok(id) if check(r, x) => {
                    made.insert(key.into(), id.clone());
                    made.insert(name.into(), id);
                    done = true;
                }
                Ok(_) => why = "the result differs from the one in Fusion".into(),
                Err(m) => why = m,
            }
            if done {
                break;
            }
            r.st = st.clone();
            r.feats.truncate(n);
            r.notes.truncate(nn);
        }
        if done {
            continue;
        }
        if matches!(
            ty,
            "ConstructionPlane"
                | "ConstructionAxis"
                | "ConstructionPoint"
                | "Occurrence"
                | "JointOrigin"
                | "Joint"
                | "Snapshot"
                | "Canvas"
                | ""
        ) {
            continue;
        }
        // the add-in saved what the component looked like after this step
        let f = x["step"]
            .as_str()
            .and_then(|s| dir.map(|d| d.join(s)))
            .filter(|p| p.exists());
        match f.map(|p| Shape::read_cad(&p.to_string_lossy(), false)) {
            Some(Ok((nodes, shapes))) => {
                let mut l = vec![];
                fn go(n: &tenon_kernel::CadNode, x: Xf, s: &[Shape], o: &mut Vec<Shape>) {
                    let mut m = Xf::IDENTITY;
                    m.0.copy_from_slice(&n.xf);
                    let x = x.mul(&m);
                    if let Some(i) = n.shape {
                        o.extend(s[i].transform(&x));
                    }
                    n.children.iter().for_each(|c| go(c, x, s, o));
                }
                nodes
                    .iter()
                    .for_each(|n| go(n, Xf::IDENTITY, &shapes, &mut l));
                r.replace_all(b, name, &Shape::compound(&l)?, &why)?;
            }
            _ => r
                .notes
                .push(format!("{name} ({ty}): {why}; the step was left out")),
        }
    }
    Ok(())
}

/// Compares the state with what the file says about it.
fn check(r: &Replay, x: &Value) -> bool {
    if let Some(v) = x["volume_after"].as_f64() {
        return near(r.volume(), v * 1000.0);
    }
    let Some(f) = x["faces"].as_object().filter(|f| !f.is_empty()) else {
        return true;
    };
    let have: usize = r.st.bodies.iter().map(|b| b.shape.face_count()).sum();
    if have != f.len() {
        // closed faces may be split differently; anything else has to agree
        let round =
            r.st.bodies
                .iter()
                .any(|b| b.shape.topo().faces.iter().any(|f| f.kind != "plane"));
        if !round {
            return false;
        }
    }
    f.values().all(|q| {
        let p = pos(&q["point_on_face"]);
        let Ok(probe) = Shape::sphere(&Frame { o: p, ..Frame::XY }, 1e-5, "p") else {
            return false;
        };
        r.st.bodies.iter().any(|b| {
            Shape::distance(&b.shape, Kind::Body, 0, &probe, Kind::Body, 0)
                .is_ok_and(|d| d.0 < 2e-3)
                && !b.shape.contains(p)
        }) || r.st.bodies.iter().any(|b| {
            (0..b.shape.topo().faces.len()).any(|i| {
                Shape::distance(&b.shape, Kind::Face, i, &probe, Kind::Body, 0)
                    .is_ok_and(|d| d.0 < 2e-3)
            })
        })
    })
}

fn sketch(x: &Value, name: &str, r: &mut Replay, b: &mut Build, names: &Names) -> R<Sk> {
    let f = frame(&x["transform"]);
    let pts = &x["points"];
    let p2 = |id: &Value| -> [f64; 2] {
        let p = &pts[id.as_str().unwrap_or("")];
        [
            round(p["x"].as_f64().unwrap_or(0.0) * 10.0),
            round(p["y"].as_f64().unwrap_or(0.0) * 10.0),
        ]
    };
    let xy = |p: &Value| -> [f64; 2] {
        [
            round(p["x"].as_f64().unwrap_or(0.0) * 10.0),
            round(p["y"].as_f64().unwrap_or(0.0) * 10.0),
        ]
    };
    let mut ents: Items = vec![];
    let mut cons: Items = vec![];
    let mut curves: HashMap<String, String> = HashMap::new();
    let mut at: HashMap<String, Vec<String>> = HashMap::new(); // point id to our references
    let mut k = 0;
    for (id, c) in x["curves"].as_object().into_iter().flatten() {
        let ty = c["type"].as_str().unwrap_or("");
        k += 1;
        let e = format!("e{k}");
        let mut tie = |p: &Value, s: &str| {
            if let Some(p) = p.as_str() {
                at.entry(p.into()).or_default().push(format!("{e}.{s}"));
            }
        };
        let mut v = match ty {
            "SketchLine" => {
                tie(&c["start_point"], "a");
                tie(&c["end_point"], "b");
                json!({"type": "line", "a": p2(&c["start_point"]), "b": p2(&c["end_point"])})
            }
            "SketchCircle" => {
                tie(&c["center_point"], "c");
                json!({"type": "circle", "c": p2(&c["center_point"]), "r": round(c["radius"].as_f64().unwrap_or(0.0) * 10.0)})
            }
            "SketchArc" => {
                tie(&c["center_point"], "c");
                tie(&c["start_point"], "a");
                tie(&c["end_point"], "b");
                json!({"type": "arc", "c": p2(&c["center_point"]), "a": p2(&c["start_point"]), "b": p2(&c["end_point"])})
            }
            "SketchEllipse" => {
                tie(&c["center_point"], "c");
                let (o, m) = (
                    p2(&c["center_point"]),
                    vec(&c["major_axis"]).normalize_or(DVec3::X),
                );
                let rx = c["major_axis_radius"].as_f64().unwrap_or(0.0) * 10.0;
                json!({"type": "ellipse", "c": o, "m": [round(o[0] + m.x * rx), round(o[1] + m.y * rx)], "rb": round(c["minor_axis_radius"].as_f64().unwrap_or(0.0) * 10.0)})
            }
            "SketchFittedSpline" | "SketchFixedSpline" | "SketchControlPointSpline" => {
                let poles: Vec<[f64; 2]> = c["control_points"]
                    .as_array()
                    .ok_or("a spline has no control points")?
                    .iter()
                    .map(|p| if p.is_string() { p2(p) } else { xy(p) })
                    .collect();
                let deg = c["degree"].as_u64().unwrap_or(3) as usize;
                let mut kn: Vec<f64> = c["knots"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|x| x.as_f64())
                    .collect();
                // some writers leave out the outermost knots
                if kn.len() + 2 == poles.len() + deg + 1 {
                    kn.insert(0, kn[0]);
                    kn.push(*kn.last().unwrap());
                }
                tie(&c["start_point"], "a");
                tie(&c["end_point"], "b");
                let mut v = json!({"type": "bspline", "degree": deg, "poles": poles, "knots": kn});
                if let Some(w) = c["weights"].as_array().filter(|w| w.len() == poles.len()) {
                    v["weights"] = json!(w);
                }
                v
            }
            _ => {
                r.notes.push(format!("{name}: a {ty} was left out"));
                continue;
            }
        };
        if c["construction_geom"].as_bool() == Some(true) {
            v["construction"] = json!(true);
        }
        if c["reference"].as_bool() == Some(true) || c["fixed"].as_bool() == Some(true) {
            v["fixed"] = json!(true);
        }
        curves.insert(id.clone(), e.clone());
        ents.push((e, v));
    }
    let mut con = |ty: &str, of: Vec<String>, v: Option<Value>, driven: bool| {
        let mut c = json!({"type": ty, "of": of});
        if let Some(v) = v {
            c["value"] = v;
            if driven {
                c["driven"] = json!(true);
            }
        }
        cons.push((format!("c{}", cons.len() + 1), c));
    };
    for (id, p) in pts.as_object().into_iter().flatten() {
        let zero = p["x"].as_f64().unwrap_or(1.0).abs() < 1e-12
            && p["y"].as_f64().unwrap_or(1.0).abs() < 1e-12;
        let refs = at.entry(id.clone()).or_default();
        // curves that share a point in Fusion are joined there
        for w in refs.windows(2) {
            con("coincident", vec![w[0].clone(), w[1].clone()], None, false);
        }
        if refs.is_empty() {
            if zero {
                refs.push("o".into());
            } else {
                k += 1;
                ents.push((format!("e{k}"), json!({"type": "point", "p": xy(p)})));
                refs.push(format!("e{k}"));
            }
        }
    }
    let any = |v: &Value| -> Option<String> {
        let s = v.as_str()?;
        curves
            .get(s)
            .cloned()
            .or_else(|| at.get(s).and_then(|l| l.first().cloned()))
    };
    for (_, c) in x["constraints"].as_object().into_iter().flatten() {
        let g = |k: &str| any(&c[k]);
        let (ty, of) = match c["type"].as_str().unwrap_or("") {
            "HorizontalConstraint" => ("horizontal", vec![g("line")]),
            "VerticalConstraint" => ("vertical", vec![g("line")]),
            "HorizontalPointsConstraint" => ("horizontal", vec![g("point_one"), g("point_two")]),
            "VerticalPointsConstraint" => ("vertical", vec![g("point_one"), g("point_two")]),
            "ParallelConstraint" => ("parallel", vec![g("line_one"), g("line_two")]),
            "PerpendicularConstraint" => ("perpendicular", vec![g("line_one"), g("line_two")]),
            "CollinearConstraint" => ("collinear", vec![g("line_one"), g("line_two")]),
            "CoincidentConstraint" => ("coincident", vec![g("point"), g("entity")]),
            "ConcentricConstraint" => (
                "concentric",
                vec![
                    g("entity_one").map(|e| e + ".c"),
                    g("entity_two").map(|e| e + ".c"),
                ],
            ),
            "EqualConstraint" => ("equal", vec![g("curve_one"), g("curve_two")]),
            "TangentConstraint" => ("tangent", vec![g("curve_one"), g("curve_two")]),
            "MidPointConstraint" => ("midpoint", vec![g("point"), g("mid_point_curve")]),
            "SymmetryConstraint" => (
                "symmetric",
                vec![g("entity_one"), g("entity_two"), g("symmetry_line")],
            ),
            _ => continue,
        };
        if let Some(of) = of.into_iter().collect::<Option<Vec<_>>>() {
            con(ty, of, None, false);
        }
    }
    let sc = r.scope.clone();
    for (_, c) in x["dimensions"].as_object().into_iter().flatten() {
        let g = |k: &str| any(&c[k]);
        let drv = c["is_driving"].as_bool() == Some(false);
        let len = || par(&c["parameter"], 10.0, &sc, names);
        let (ty, of, v) = match c["type"].as_str().unwrap_or("") {
            "SketchLinearDimension" => (
                match c["orientation"].as_str().unwrap_or("") {
                    "HorizontalDimensionOrientation" => "distance_x",
                    "VerticalDimensionOrientation" => "distance_y",
                    _ => "distance",
                },
                vec![g("entity_one"), g("entity_two")],
                len(),
            ),
            "SketchOffsetDimension" => ("distance", vec![g("line"), g("entity_two")], len()),
            "SketchDiameterDimension" => ("diameter", vec![g("entity")], len()),
            "SketchRadialDimension" => ("radius", vec![g("entity")], len()),
            "SketchAngularDimension" => (
                "angle",
                vec![g("line_one"), g("line_two")],
                par(&c["parameter"], 180.0 / std::f64::consts::PI, &sc, names),
            ),
            _ => continue,
        };
        if let Some(of) = of.into_iter().collect::<Option<Vec<_>>>() {
            con(ty, of, Some(v), drv);
        }
    }
    let on_face = x["reference_plane"]["type"] == "BRepFace";
    let p = r.plane_for(&f, on_face);
    let id = r.sketch(b, name, p, ents, cons)?;
    Ok(Sk {
        id,
        curves,
        profiles: x["profiles"].clone(),
    })
}

/// Regions of our sketch that correspond to the profiles of a feature.
fn profiles(x: &Value, r: &Replay, sks: &HashMap<String, Sk>) -> R<(String, Value)> {
    let l = x["profiles"]
        .as_array()
        .filter(|l| !l.is_empty())
        .ok_or("it has no sketch profile")?;
    let mut sk: Option<&Sk> = None;
    let mut out = vec![];
    for p in l {
        let s = sks
            .get(p["sketch"].as_str().unwrap_or(""))
            .ok_or("its sketch could not be rebuilt")?;
        if sk.is_some_and(|q| q.id != s.id) {
            return Err("it uses profiles of several sketches".into());
        }
        sk = Some(s);
        let q = &s.profiles[p["profile"].as_str().unwrap_or("")];
        let k = r.st.sketch(&s.id)?;
        let (_, regs) = k.regions()?;
        let area = q["properties"]["area"].as_f64().map(|a| a * 100.0);
        let cen = &q["properties"]["centroid"];
        // the centroid comes in model space from some writers and in sketch space from others
        let c3 = pos(cen);
        let (u, v) = k.frame.to2d(c3);
        let cand = [[c3.x, c3.y], [u, v]];
        let mut names: Vec<&String> = q["loops"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|l| l["is_outer"].as_bool() != Some(false))
            .flat_map(|l| l["profile_curves"].as_array().into_iter().flatten())
            .filter_map(|c| s.curves.get(c["curve"].as_str()?))
            .collect();
        names.sort();
        names.dedup();
        let best = regs
            .iter()
            .enumerate()
            .map(|(i, g)| {
                let da = area.map_or(0.0, |a| (a - g.area).abs() / a.max(1e-9));
                let dc = if cen.is_null() {
                    0.0
                } else {
                    cand.iter()
                        .map(|c| (c[0] - g.centroid[0]).hypot(c[1] - g.centroid[1]))
                        .fold(f64::INFINITY, f64::min)
                        / g.area.sqrt()
                };
                let dn = if names.is_empty()
                    || g.loops
                        .first()
                        .is_some_and(|l| l.iter().eq(names.iter().copied()))
                {
                    0.0
                } else {
                    0.02
                };
                (i, da + dc + dn)
            })
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .filter(|b| b.1 < 0.1)
            .ok_or("its profile was not found in the rebuilt sketch")?;
        let g = &regs[best.0];
        out.push(
            json!({"bounded_by": g.loops.first(), "at": g.point.map(|v| (v * 1e4).round() / 1e4)}),
        );
    }
    let s = sk.unwrap();
    // all outlines is what people mean by "the sketch"
    let k = r.st.sketch(&s.id)?;
    let outer = k.regions()?.1.iter().filter(|g| g.depth % 2 == 0).count();
    let all_outer = out.len() == outer
        && out.iter().all(|o| {
            k.regions().is_ok_and(|r| {
                r.1.iter().any(|g| {
                    g.depth % 2 == 0 && json!(g.point.map(|v| (v * 1e4).round() / 1e4)) == o["at"]
                })
            })
        });
    Ok((
        s.id.clone(),
        if all_outer { Value::Null } else { json!(out) },
    ))
}

fn op(x: &Value, r: &Replay) -> &'static str {
    match x["operation"].as_str().unwrap_or("") {
        "CutFeatureOperation" => "cut",
        "IntersectFeatureOperation" => "intersect",
        "JoinFeatureOperation" if !r.st.bodies.is_empty() => "join",
        _ => "new",
    }
}

fn edges(l: &Value, r: &Replay) -> R<Vec<Value>> {
    l.as_array()
        .into_iter()
        .flatten()
        .map(|e| {
            r.edge_like(pos(&e["point"]), e["length"].as_f64().unwrap_or(0.0) * 10.0)
                .ok_or_else(|| "an edge was not found in the rebuilt model".to_string())
        })
        .collect()
}

fn axis(a: &Value) -> Value {
    let (o, d) = (
        pos(&a["origin"]),
        vec(&a["direction"]).normalize_or(DVec3::Z),
    );
    for (n, k) in [("X", DVec3::X), ("Y", DVec3::Y), ("Z", DVec3::Z)] {
        if d.distance(k) < 1e-9 && o.cross(k).length() < 1e-7 {
            return json!(n);
        }
    }
    json!({"origin": o.to_array().map(round), "dir": d.to_array()})
}

/// Parameter sets to try for a feature, best guess first.
fn variants(
    x: &Value,
    ty: &str,
    r: &Replay,
    sks: &HashMap<String, Sk>,
    made: &HashMap<String, String>,
    n: &Names,
) -> R<Vec<(String, Value)>> {
    let sc = &r.scope;
    let len = |v: &Value| par(v, 10.0, sc, n);
    let ang = |v: &Value| par(v, 180.0 / std::f64::consts::PI, sc, n);
    let one = |t: &str, p: Value| Ok(vec![(t.to_string(), p)]);
    let feats = |x: &Value| -> R<Vec<String>> {
        let l: Vec<String> = x["features"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|f| made.get(f.as_str()?).cloned())
            .collect();
        if l.is_empty() || l.len() != x["features"].as_array().map_or(0, |a| a.len()) {
            Err("the features it repeats were not rebuilt".into())
        } else {
            Ok(l)
        }
    };
    match ty {
        "ExtrudeFeature" => {
            let (s, reg) = profiles(x, r, sks)?;
            let mut p = json!({"profile": s, "op": op(x, r), "regions": reg});
            let e1 = &x["extent_one"];
            let val = |e: &Value| e["distance"]["value"].as_f64().unwrap_or(0.0);
            // a negative number turns the direction; expressions stay positive when they can
            let dist = |e: &Value| -> (Value, bool) {
                let v = len(&e["distance"]);
                match v.as_f64() {
                    Some(f) if f < 0.0 => (json!(-f), true),
                    _ => (v, val(e) < 0.0),
                }
            };
            let mut rev = false;
            match x["extent_type"].as_str().unwrap_or("") {
                "TwoSidesFeatureExtentType" => {
                    p["extent"] = json!("two_sides");
                    p["distance"] = dist(e1).0;
                    p["distance2"] = dist(&x["extent_two"]).0;
                }
                "SymmetricFeatureExtentType" => {
                    p["extent"] = json!("symmetric");
                    // Fusion gives half of the length unless told otherwise
                    let half = e1["is_full_length"].as_bool() != Some(true);
                    let d = dist(e1).0;
                    p["distance"] = if half {
                        d.as_f64().map_or_else(
                            || json!(format!("2*({})", d.as_str().unwrap_or("0"))),
                            |f| json!(round(2.0 * f)),
                        )
                    } else {
                        d
                    };
                }
                _ if e1["type"] == "ThroughAllExtentDefinition" => p["extent"] = json!("through"),
                _ if e1["type"] == "ToEntityExtentDefinition" => {
                    p["extent"] = json!("to");
                    p["to"] = r
                        .face_at(pos(&e1["point_on_entity"]))
                        .ok_or("the face it ends at was not found")?;
                }
                _ => {
                    let (d, neg) = dist(e1);
                    p["distance"] = d;
                    rev = neg;
                }
            }
            let t = ang(&e1["taper_angle"]);
            if t.as_f64().is_none_or(|t| t.abs() > 1e-9) {
                p["taper"] = t;
            }
            if x["start_extent"]["type"] == "OffsetStartDefinition" {
                p["start"] = len(&x["start_extent"]["offset"]);
            }
            let mut out = vec![];
            for flip in [rev, !rev] {
                let mut q = p.clone();
                if flip {
                    q["reverse"] = json!(true);
                }
                out.push(("extrude".to_string(), q.clone()));
                // the symmetric length is stated in both ways
                if q["extent"] == "symmetric" {
                    q["distance"] = dist(e1).0;
                    out.push(("extrude".to_string(), q));
                }
            }
            Ok(out)
        }
        "RevolveFeature" => {
            let (s, reg) = profiles(x, r, sks)?;
            let p = json!({"profile": s, "regions": reg, "op": op(x, r), "axis": axis(&x["axis"]), "angle": if x["angle"].is_null() { json!(360) } else { ang(&x["angle"]) }, "symmetric": x["symmetric"].as_bool().unwrap_or(false)});
            let mut q = p.clone();
            q["reverse"] = json!(true);
            Ok(vec![("revolve".into(), p), ("revolve".into(), q)])
        }
        "FilletFeature" => {
            let l = x["edge_sets"]
                .as_array()
                .filter(|l| l.len() == 1)
                .ok_or("several radii in one fillet")?;
            one(
                "fillet",
                json!({"edges": edges(&l[0]["edges"], r)?, "r": len(&l[0]["radius"])}),
            )
        }
        "ChamferFeature" => {
            let l = x["edge_sets"]
                .as_array()
                .filter(|l| l.len() == 1)
                .ok_or("several sizes in one chamfer")?;
            let mut p = json!({"edges": edges(&l[0]["edges"], r)?, "d": len(&l[0]["distance"])});
            if !l[0]["distance_two"].is_null() {
                p["d2"] = len(&l[0]["distance_two"]);
            }
            if !l[0]["angle"].is_null() {
                p["angle"] = ang(&l[0]["angle"]);
            }
            one("chamfer", p)
        }
        "ShellFeature" => {
            let f: Vec<Value> = x["faces_removed"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|f| r.face_at(pos(&f["point"])).ok_or("a face was not found"))
                .collect::<Result<_, _>>()?;
            let out = x["thickness_outside"]["value"].as_f64().unwrap_or(0.0) > 0.0;
            one(
                "shell",
                json!({"open": f, "t": len(&x[if out { "thickness_outside" } else { "thickness_inside" }]), "outside": out}),
            )
        }
        "HoleFeature" => {
            let d = vec(&x["direction"]).normalize_or(-DVec3::Z);
            let pts: Vec<DVec3> = x["positions"]
                .as_array()
                .into_iter()
                .flatten()
                .map(pos)
                .collect();
            let first = *pts.first().ok_or("it has no position")?;
            let on = r
                .face_at(first)
                .filter(|f| r.st.plane(f).is_ok_and(|p| p.z.dot(d) < -0.999))
                .unwrap_or_else(|| json!({"origin": v3(first), "normal": (-d).to_array()}));
            let f = r.st.plane(&on)?;
            let at: Vec<[f64; 2]> = pts
                .iter()
                .map(|p| {
                    let q = f.to2d(*p);
                    [round(q.0), round(q.1)]
                })
                .collect();
            let mut p = json!({"on": on, "at": at, "d": len(&x["diameter"])});
            if !x["depth"].is_null() {
                p["depth"] = len(&x["depth"]);
                p["tip"] = if x["tip_angle"].is_null() {
                    json!(118)
                } else {
                    ang(&x["tip_angle"])
                };
            }
            match x["hole_type"].as_str().unwrap_or("") {
                "counterbore" => {
                    p["kind"] = json!("counterbore");
                    p["head_d"] = len(&x["counterbore_diameter"]);
                    p["head_depth"] = len(&x["counterbore_depth"]);
                }
                "countersink" => {
                    p["kind"] = json!("countersink");
                    p["head_d"] = len(&x["countersink_diameter"]);
                    p["head_angle"] = ang(&x["countersink_angle"]);
                }
                _ => {}
            }
            one("hole", p)
        }
        "MirrorFeature" => {
            let (o, d) = (
                pos(&x["plane"]["origin"]),
                vec(&x["plane"]["normal"]).normalize_or(DVec3::X),
            );
            let pl = [("YZ", DVec3::X), ("XZ", DVec3::Y), ("XY", DVec3::Z)]
                .iter()
                .find(|a| d.cross(a.1).length() < 1e-9 && o.dot(a.1).abs() < 1e-7)
                .map(|a| json!(a.0))
                .unwrap_or_else(
                    || json!({"origin": o.to_array().map(round), "normal": d.to_array()}),
                );
            if let Ok(f) = feats(x) {
                return one("mirror", json!({"features": f, "plane": pl}));
            }
            let all: Vec<&String> = r.st.bodies.iter().map(|b| &b.id).collect();
            Ok(vec![
                (
                    "mirror".into(),
                    json!({"bodies": all, "plane": pl, "op": "join"}),
                ),
                (
                    "mirror".into(),
                    json!({"bodies": all, "plane": pl, "op": "new"}),
                ),
            ])
        }
        "RectangularPatternFeature" => {
            let q = |k: &str| x[k]["value"].as_f64().unwrap_or(1.0);
            let dir = |k: &str| {
                let d = vec(&x[k]).normalize_or(DVec3::X);
                [("X", DVec3::X), ("Y", DVec3::Y), ("Z", DVec3::Z)]
                    .iter()
                    .find(|a| d.distance(a.1) < 1e-9)
                    .map(|a| json!(a.0))
                    .unwrap_or_else(|| json!(d.to_array()))
            };
            let sp = |k: &str, n: f64| {
                if x["distance_type"] == "extent" {
                    json!(round(
                        x[k]["value"].as_f64().unwrap_or(0.0) * 10.0 / (n - 1.0).max(1.0)
                    ))
                } else {
                    len(&x[k])
                }
            };
            let mut p = json!({"features": feats(x)?, "dir": dir("direction_one"), "count": par(&x["quantity_one"], 1.0, sc, n), "spacing": sp("distance_one", q("quantity_one")), "centered": x["symmetric_one"].as_bool().unwrap_or(false)});
            if q("quantity_two") > 1.0 {
                p["dir2"] = dir("direction_two");
                p["count2"] = par(&x["quantity_two"], 1.0, sc, n);
                p["spacing2"] = sp("distance_two", q("quantity_two"));
            }
            one("pattern_linear", p)
        }
        "CircularPatternFeature" => one(
            "pattern_circular",
            json!({"features": feats(x)?, "axis": axis(&x["axis"]), "count": par(&x["quantity"], 1.0, sc, n), "angle": ang(&x["total_angle"])}),
        ),
        "CombineFeature" => {
            let find = |p: &Value| {
                r.st.bodies
                    .iter()
                    .filter(|b| (b.shape.props().com - pos(&p["center_of_mass"])).length() < 0.05)
                    .min_by(|a, b| {
                        (a.shape.props().volume - p["volume"].as_f64().unwrap_or(0.0) * 1000.0)
                            .abs()
                            .total_cmp(
                                &(b.shape.props().volume
                                    - p["volume"].as_f64().unwrap_or(0.0) * 1000.0)
                                    .abs(),
                            )
                    })
                    .map(|b| b.id.clone())
                    .ok_or("a body was not found")
            };
            let tools = x["tools"]
                .as_array()
                .into_iter()
                .flatten()
                .map(find)
                .collect::<Result<Vec<_>, _>>()?;
            let o = match op(x, r) {
                "new" => "join",
                o => o,
            };
            one(
                "combine",
                json!({"target": find(&x["target"])?, "tools": tools, "op": o, "keep": x["keep_tools"].as_bool().unwrap_or(false)}),
            )
        }
        "ConstructionPlane" => {
            let g = &x["plane"];
            let f = Frame::from_zx(pos(&g["origin"]), vec(&g["normal"]), vec(&g["u_direction"]));
            let b = r.plane_for(&f, false);
            let mut p = json!({"base": b["plane"]});
            if !b["offset"].is_null() {
                p["offset"] = b["offset"].clone();
            }
            one("plane", p)
        }
        _ => Err("this kind of feature is not supported yet".into()),
    }
}
