//! Onshape part studios: the feature list that the REST API returns, with variables, sketches and features.
//!
//! The JSON is either the plain answer of `/partstudios/.../features` or the bundle that `tenon onshape URL`
//! saves. The bundle adds the geometry that the list only refers to by id: sketch planes and picked edges.
use crate::doc::ROOT;
use crate::engine::{Doc, Engine};
use crate::import::Build;
use crate::replay::{near, round, scope_with, Replay};
use crate::sketch::Items;
use crate::tools::r4;
use glam::DVec3;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::Arc;
use tenon_kernel::{Frame, Xf};

type R<T> = Result<T, String>;

/// Older API versions wrap every object into {typeName, message}.
fn unwrap(v: &Value) -> Value {
    match v {
        Value::Object(o) if o.contains_key("message") && o.contains_key("typeName") => {
            let mut m = unwrap(&o["message"]);
            if m["btType"].is_null() {
                m["btType"] = o["typeName"].clone();
            }
            m
        }
        Value::Object(o) => Value::Object(o.iter().map(|(k, x)| (k.clone(), unwrap(x))).collect()),
        Value::Array(a) => Value::Array(a.iter().map(unwrap).collect()),
        v => v.clone(),
    }
}

fn bt(v: &Value, t: &str) -> bool {
    v["btType"]
        .as_str()
        .is_some_and(|b| b.split('-').next() == Some(t))
}

struct F<'a> {
    v: &'a Value,
}
impl F<'_> {
    fn p(&self, id: &str) -> &Value {
        static NULL: Value = Value::Null;
        self.v["parameters"]
            .as_array()
            .and_then(|l| l.iter().find(|p| p["parameterId"] == id))
            .unwrap_or(&NULL)
    }
    fn en(&self, id: &str) -> &str {
        self.p(id)["value"].as_str().unwrap_or("")
    }
    fn flag(&self, id: &str) -> bool {
        self.p(id)["value"].as_bool().unwrap_or(false)
    }
    /// A quantity as an expression.
    fn q(&self, id: &str, sc: &crate::expr::Scope) -> R<Value> {
        let p = self.p(id);
        quantity(p, sc).ok_or_else(|| {
            format!(
                "'{id}' is missing or cannot be understood: {}",
                p["expression"]
            )
        })
    }
    /// Ids that a query list picks.
    fn ids(&self, id: &str) -> Vec<String> {
        self.p(id)["queries"]
            .as_array()
            .into_iter()
            .flatten()
            .flat_map(|q| {
                q["deterministicIds"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|x| x.as_str().map(String::from))
                    .collect::<Vec<_>>()
            })
            .collect()
    }
    fn text(&self, id: &str) -> String {
        self.p(id)["queries"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|q| {
                format!(
                    "{} {}",
                    q["queryString"].as_str().unwrap_or(""),
                    q["queryStatement"]
                )
            })
            .collect::<Vec<_>>()
            .join(" ")
    }
    /// Features that a query list names.
    fn feats(&self, id: &str) -> Vec<String> {
        let p = self.p(id);
        let mut r: Vec<String> = p["queries"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|q| q["featureId"].as_str().map(String::from))
            .collect();
        r.extend(
            p["featureIds"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|x| x.as_str().map(String::from)),
        );
        // qSketchRegion(id + "F...", true), makeId("F...")
        for part in self.text(id).split('"').skip(1).step_by(2) {
            let s = part.trim_end_matches('\\');
            if s.starts_with('F') && s.len() > 8 {
                r.push(s.into());
            }
        }
        r.dedup();
        r
    }
}

fn quantity(p: &Value, sc: &crate::expr::Scope) -> Option<Value> {
    if let Some(e) = p["expression"].as_str().filter(|e| !e.trim().is_empty()) {
        let e = e.replace("meter", "m").replace('#', "");
        if sc.eval(&e).is_ok() {
            // plain numbers with a unit read better as they are
            return Some(json!(e.trim()));
        }
    }
    let v = p["value"].as_f64()?;
    let k = match p["units"].as_str().unwrap_or("") {
        "meter" | "m" => 1000.0,
        "millimeter" | "mm" | "" => 1.0,
        "inch" | "in" => 25.4,
        "radian" => 180.0 / std::f64::consts::PI,
        _ => 1.0,
    };
    Some(json!(round(v * k)))
}

struct Geo {
    /// answers of the bodydetails endpoint before a feature, by feature id
    details: Value,
    /// plane of every sketch, by feature id
    planes: Value,
}

fn p3(v: &Value) -> DVec3 {
    match v {
        Value::Array(a) => DVec3::new(
            a[0].as_f64().unwrap_or(0.0),
            a[1].as_f64().unwrap_or(0.0),
            a[2].as_f64().unwrap_or(0.0),
        ),
        o => DVec3::new(
            o["x"].as_f64().unwrap_or(0.0),
            o["y"].as_f64().unwrap_or(0.0),
            o["z"].as_f64().unwrap_or(0.0),
        ),
    }
}

impl Geo {
    /// The edge or face with a deterministic id: position, size, and whether it is a face.
    fn find(&self, fid: &str, id: &str) -> Option<(DVec3, f64, bool, Value)> {
        for b in self.details[fid]["bodies"].as_array()? {
            for e in b["edges"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|e| e["id"] == id)
            {
                let g = &e["geometry"];
                return Some((
                    p3(&g["midPoint"]) * 1000.0,
                    g["length"].as_f64().unwrap_or(0.0) * 1000.0,
                    false,
                    e["curve"].clone(),
                ));
            }
            for f in b["faces"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|f| f["id"] == id)
            {
                return Some((
                    p3(&f["surface"]["origin"]) * 1000.0,
                    f["area"].as_f64().unwrap_or(0.0) * 1e6,
                    true,
                    f["surface"].clone(),
                ));
            }
        }
        None
    }
}

pub fn import(
    e: &Arc<Engine>,
    d: &Arc<Doc>,
    v: &Value,
    by: &str,
    into: Option<String>,
    stem: &str,
) -> R<Value> {
    let v = unwrap(v);
    let feats = v["features"]
        .as_array()
        .cloned()
        .ok_or("the file has no feature list")?;
    let name = v["name"]
        .as_str()
        .or(v["onshape"]["name"].as_str())
        .unwrap_or(stem)
        .to_string();
    let geo = Geo {
        details: v["details"].clone(),
        planes: v["planes"].clone(),
    };
    let (out, ..) = e.edit(d, &format!("import {name}"), by, |s, view| {
        let root_empty = view.comps[ROOT].features.is_empty() && view.comps[ROOT].instances.is_empty();
        let mut vars: Vec<(String, String)> = vec![];
        for f in feats.iter().filter(|f| f["featureType"] == "assignVariable") {
            let x = F { v: f };
            let n = x.p("name")["value"].as_str().unwrap_or("").to_string();
            let e = ["value", "lengthValue", "angleValue", "numberValue", "anyValue"].iter().filter_map(|k| x.p(k)["expression"].as_str()).find(|e| !e.is_empty());
            if let (false, Some(e)) = (n.is_empty(), e) {
                vars.push((n, e.replace("meter", "m").replace('#', "")));
            }
        }
        let sc = scope_with(view, &vars);
        let good: Vec<(String, String)> = vars.into_iter().filter(|(n, _)| sc.vals.get(n).is_some_and(|x| x.is_ok())).collect();
        let sc = scope_with(view, &good);
        let mut b = Build::new(s);
        good.iter().for_each(|(n, x)| b.param(n, x, ""));
        let c = match &into {
            Some(i) => i.clone(),
            None if root_empty => ROOT.into(),
            None => { let c = b.component(&name, None); b.instance(ROOT, &c, &name, &Xf::IDENTITY); c }
        };
        let mut r = Replay::new(&c, &sc);
        let mut made: HashMap<String, String> = HashMap::new();
        let mut ents: HashMap<String, HashMap<String, String>> = HashMap::new();
        for f in &feats {
            let (ty, fid) = (f["featureType"].as_str().unwrap_or(""), f["featureId"].as_str().unwrap_or(""));
            let nm = f["name"].as_str().unwrap_or(ty);
            if ty == "assignVariable" || ty.is_empty() {
                continue;
            }
            if f["suppressed"] == true {
                r.notes.push(format!("{nm}: suppressed in Onshape, left out"));
                continue;
            }
            let res = if ty == "newSketch" || bt(f, "BTMSketch") {
                sketch(f, fid, nm, &mut r, &mut b, &geo, &mut ents)
            } else {
                feature(f, fid, ty, &r, &geo, &made, &ents).and_then(|(t, p)| r.add(&mut b, &t, nm, p, vec![], vec![]))
            };
            match res {
                Ok(id) => drop(made.insert(fid.into(), id)),
                Err(m) => r.notes.push(format!("{nm} ({ty}): {m}; the step was left out")),
            }
        }
        let want = v["volume"].as_f64().map(|v| v * 1e9);
        let have = r.volume();
        let ok = want.map(|w| near(w, have));
        if ok == Some(false) {
            r.notes.push(format!("the volume is {} mm3, in Onshape it was {}: something above was not carried over", r4(have), r4(want.unwrap())));
        }
        let (n, _, notes) = r.store(&mut b);
        Ok((b.sets, json!({"features": n, "of": feats.len(), "parameters": good.len(), "components": [{"id": c, "name": name, "volume": r4(have), "matches_original": ok}], "notes": notes})))
    })?;
    Ok(out)
}

fn base_plane(ids: &[String], text: &str) -> Option<&'static str> {
    let has = |id: &str, n: &str| {
        ids.iter().any(|i| i == id)
            || text.contains(&format!("\"{n}\""))
            || text.contains(&format!("{n}plane"))
            || text.contains(&format!("{n} plane"))
    };
    if has("JDC", "Top") {
        Some("XY")
    } else if has("JCC", "Front") {
        Some("XZ")
    } else if has("JEC", "Right") {
        Some("YZ")
    } else {
        None
    }
}

fn sketch(
    f: &Value,
    fid: &str,
    name: &str,
    r: &mut Replay,
    b: &mut Build,
    geo: &Geo,
    all: &mut HashMap<String, HashMap<String, String>>,
) -> R<String> {
    let x = F { v: f };
    let pl = &geo.planes[fid];
    let plane = if pl["origin"].is_object() || pl["origin"].is_array() {
        let fr = Frame::from_zx(p3(&pl["origin"]) * 1000.0, p3(&pl["normal"]), p3(&pl["x"]));
        r.plane_for(&fr, true)
    } else if let Some(p) = base_plane(&x.ids("sketchPlane"), &x.text("sketchPlane")) {
        json!({ "plane": p })
    } else {
        return Err("its plane is a face that the file does not describe: use 'tenon onshape URL', which also fetches planes".into());
    };
    let m = |v: &Value| v.as_f64().unwrap_or(0.0) * 1000.0;
    let pt = |x: f64, y: f64| json!([round(x), round(y)]);
    let mut ids: HashMap<String, String> = HashMap::new(); // Onshape ids of entities and of their points
    let mut ents: Items = vec![];
    for (i, e) in x.v["entities"].as_array().into_iter().flatten().enumerate() {
        let id = format!("e{}", i + 1);
        let g = &e["geometry"];
        let eid = e["entityId"].as_str().unwrap_or("").to_string();
        let mut v = if bt(g, "BTCurveGeometryLine") {
            let (px, py, dx, dy) = (
                m(&g["pntX"]),
                m(&g["pntY"]),
                g["dirX"].as_f64().unwrap_or(1.0),
                g["dirY"].as_f64().unwrap_or(0.0),
            );
            let (s, t) = (m(&e["startParam"]), m(&e["endParam"]));
            for (k, s) in [("startPointId", "a"), ("endPointId", "b")] {
                if let Some(p) = e[k].as_str() {
                    ids.insert(p.into(), format!("{id}.{s}"));
                }
            }
            ids.insert(format!("{eid}.start"), format!("{id}.a"));
            ids.insert(format!("{eid}.end"), format!("{id}.b"));
            json!({"type": "line", "a": pt(px + dx * s, py + dy * s), "b": pt(px + dx * t, py + dy * t)})
        } else if bt(g, "BTCurveGeometryCircle") {
            let (cx, cy, rad) = (m(&g["xCenter"]), m(&g["yCenter"]), m(&g["radius"]));
            for k in [
                e["centerId"].as_str().unwrap_or("").to_string(),
                format!("{eid}.center"),
            ] {
                ids.insert(k, format!("{id}.c"));
            }
            if bt(e, "BTMSketchCurveSegment") {
                let a0 = g["yDir"]
                    .as_f64()
                    .unwrap_or(0.0)
                    .atan2(g["xDir"].as_f64().unwrap_or(1.0));
                let cw = g["clockwise"] == true;
                let at = |t: f64| {
                    let t = a0 + if cw { -t } else { t };
                    pt(cx + rad * t.cos(), cy + rad * t.sin())
                };
                let (s, t) = (
                    e["startParam"].as_f64().unwrap_or(0.0),
                    e["endParam"].as_f64().unwrap_or(0.0),
                );
                // our arcs always run counter-clockwise
                let (pa, pb, ka, kb) = if cw {
                    (at(t), at(s), "b", "a")
                } else {
                    (at(s), at(t), "a", "b")
                };
                for (k, alt, s) in [("startPointId", "start", ka), ("endPointId", "end", kb)] {
                    if let Some(p) = e[k].as_str() {
                        ids.insert(p.into(), format!("{id}.{s}"));
                    }
                    ids.insert(format!("{eid}.{alt}"), format!("{id}.{s}"));
                }
                json!({"type": "arc", "c": pt(cx, cy), "a": pa, "b": pb})
            } else {
                json!({"type": "circle", "c": pt(cx, cy), "r": round(rad)})
            }
        } else if bt(e, "BTMSketchPoint") {
            json!({"type": "point", "p": pt(m(&e["x"]), m(&e["y"]))})
        } else if bt(g, "BTCurveGeometryInterpolatedSpline") {
            let p: Vec<f64> = g["interpolationPoints"]
                .as_array()
                .into_iter()
                .flatten()
                .map(m)
                .collect();
            json!({"type": "spline", "pts": p.chunks(2).filter(|c| c.len() == 2).map(|c| pt(c[0], c[1])).collect::<Vec<_>>(), "closed": g["isPeriodic"] == true})
        } else if bt(g, "BTCurveGeometrySpline") {
            let p: Vec<f64> = g["controlPoints"]
                .as_array()
                .into_iter()
                .flatten()
                .map(m)
                .collect();
            json!({"type": "bspline", "degree": g["degree"], "poles": p.chunks(2).filter(|c| c.len() == 2).map(|c| pt(c[0], c[1])).collect::<Vec<_>>(), "knots": g["knots"]})
        } else {
            r.notes.push(format!(
                "{name}: a {} was left out",
                g["btType"].as_str().unwrap_or("curve")
            ));
            continue;
        };
        if e["isConstruction"] == true {
            v["construction"] = json!(true);
        }
        ids.insert(eid, id.clone());
        ents.push((id, v));
    }
    let mut cons: Items = vec![];
    let sc = r.scope.clone();
    for c in x.v["constraints"].as_array().into_iter().flatten() {
        let q = F { v: c };
        let loc = |k: &str| q.p(k)["value"].as_str().and_then(|s| ids.get(s).cloned());
        let ext = |k: &str| -> Option<String> {
            let t = q.text(k);
            let l = q.ids(k);
            if l.iter().any(|i| i == "IB") || t.contains("Origin") {
                return Some("o".into());
            }
            // default planes cut the sketch plane along its axes
            let here = plane["plane"].as_str()?;
            match (here, base_plane(&l, &t)?) {
                ("XY", "YZ") | ("XZ", "YZ") | ("YZ", "XZ") => Some("y".into()),
                ("XY", "XZ") | ("XZ", "XY") | ("YZ", "XY") => Some("x".into()),
                _ => None,
            }
        };
        let (a, z) = (
            loc("localFirst").or_else(|| ext("externalFirst")),
            loc("localSecond").or_else(|| ext("externalSecond")),
        );
        let len = || quantity(q.p("length"), &sc);
        let (ty, of, val) = match c["constraintType"].as_str().unwrap_or("") {
            "COINCIDENT" => ("coincident", vec![a, z], None),
            "HORIZONTAL" if z.is_some() => ("horizontal", vec![a, z], None),
            "VERTICAL" if z.is_some() => ("vertical", vec![a, z], None),
            "HORIZONTAL" => ("horizontal", vec![a], None),
            "VERTICAL" => ("vertical", vec![a], None),
            "PARALLEL" => ("parallel", vec![a, z], None),
            "PERPENDICULAR" => ("perpendicular", vec![a, z], None),
            "TANGENT" => ("tangent", vec![a, z], None),
            "EQUAL" => ("equal", vec![a, z], None),
            "CONCENTRIC" => (
                "concentric",
                vec![
                    a.map(|s| if s.contains('.') { s } else { s + ".c" }),
                    z.map(|s| {
                        if s.contains('.') || s == "o" {
                            s
                        } else {
                            s + ".c"
                        }
                    }),
                ],
                None,
            ),
            "MIDPOINT" => ("midpoint", vec![loc("localMidpoint"), a, z], None),
            "MIRROR" | "SYMMETRIC" => (
                "symmetric",
                vec![a, z, loc("localMirror").or_else(|| ext("externalMirror"))],
                None,
            ),
            "FIX" => ("fix", vec![a], None),
            "LENGTH" => ("distance", vec![a], len()),
            "DISTANCE" => (
                match q.en("direction") {
                    "HORIZONTAL" => "distance_x",
                    "VERTICAL" => "distance_y",
                    _ => "distance",
                },
                vec![a, z],
                len(),
            ),
            "RADIUS" => ("radius", vec![a], len()),
            "DIAMETER" => ("diameter", vec![a], len()),
            "ANGLE" => ("angle", vec![a, z], quantity(q.p("angle"), &sc)),
            _ => continue,
        };
        if let Some(of) = of.into_iter().collect::<Option<Vec<_>>>() {
            // axes are no points: "horizontal distance to a plane" is a distance to a line
            let ty = if of.iter().any(|o| o == "x" || o == "y") && ty.starts_with("distance") {
                "distance"
            } else {
                ty
            };
            let mut k = json!({"type": ty, "of": of});
            if matches!(
                ty,
                "distance" | "distance_x" | "distance_y" | "radius" | "diameter" | "angle"
            ) {
                let Some(v) = val else { continue };
                k["value"] = v;
            }
            cons.push((format!("c{}", cons.len() + 1), k));
        }
    }
    let id = r.sketch(b, name, plane, ents, cons)?;
    all.insert(fid.into(), ids);
    Ok(id)
}

fn op(x: &F, r: &Replay) -> &'static str {
    match x.en("operationType") {
        "REMOVE" => "cut",
        "INTERSECT" => "intersect",
        "ADD" if !r.st.bodies.is_empty() => "join",
        _ => "new",
    }
}

fn picked(x: &F, fid: &str, k: &str, r: &Replay, geo: &Geo) -> R<Vec<Value>> {
    let ids = x.ids(k);
    if ids.is_empty() {
        return Err("it picks geometry by a query that cannot be translated".into());
    }
    if geo.details[fid].is_null() {
        return Err("the file does not say which edges it picks: use 'tenon onshape URL', which also fetches them".into());
    }
    ids.iter()
        .map(|i| {
            let (p, size, face, s) = geo
                .find(fid, i)
                .ok_or_else(|| format!("element {i} is not described"))?;
            if face {
                let n = p3(&s["normal"]);
                return r
                    .st
                    .bodies
                    .iter()
                    .flat_map(|b| b.shape.topo().faces.clone())
                    .filter(|f| {
                        f.kind == "plane"
                            && f.normal.dot(n) > 0.999
                            && (f.center - p).dot(n).abs() < 0.01
                    })
                    .min_by(|a, b| (a.area - size).abs().total_cmp(&(b.area - size).abs()))
                    .map(|f| json!({"ref": f.name, "at": crate::tools::v3(f.center)}))
                    .ok_or_else(|| "a face was not found in the rebuilt model".to_string());
            }
            r.edge_like(p, size)
                .ok_or_else(|| "an edge was not found in the rebuilt model".to_string())
        })
        .collect()
}

fn axis(
    x: &F,
    fid: &str,
    k: &str,
    geo: &Geo,
    made: &HashMap<String, String>,
    ents: &HashMap<String, HashMap<String, String>>,
) -> R<Value> {
    // a line of a sketch: the query names the sketch and the entity
    let t = x.text(k);
    for (sk, m) in ents {
        if t.contains(sk.as_str()) {
            if let Some((_, e)) = m
                .iter()
                .filter(|(_, e)| !e.contains('.'))
                .find(|(n, _)| n.len() > 4 && t.contains(n.as_str()))
            {
                return Ok(json!(format!("{}.{e}", made[sk])));
            }
        }
    }
    for i in x.ids(k) {
        if let Some((p, _, _, s)) = geo.find(fid, &i) {
            let d = ["direction", "axis", "normal"]
                .iter()
                .map(|n| p3(&s[*n]))
                .find(|d| d.length() > 1e-9);
            if let Some(d) = d {
                let o = if s["origin"].is_null() {
                    p
                } else {
                    p3(&s["origin"]) * 1000.0
                };
                let d = d.normalize();
                return Ok([("X", DVec3::X), ("Y", DVec3::Y), ("Z", DVec3::Z)]
                    .iter()
                    .find(|a| d.cross(a.1).length() < 1e-9 && o.cross(a.1).length() < 1e-6)
                    .map(|a| json!(a.0))
                    .unwrap_or_else(
                        || json!({"origin": o.to_array().map(round), "dir": d.to_array()}),
                    ));
            }
        }
    }
    match base_plane(&x.ids(k), &t) {
        Some("XY") => Ok(json!("Z")),
        Some("XZ") => Ok(json!("Y")),
        Some("YZ") => Ok(json!("X")),
        _ => Err("its axis is not described".into()),
    }
}

fn feature(
    f: &Value,
    fid: &str,
    ty: &str,
    r: &Replay,
    geo: &Geo,
    made: &HashMap<String, String>,
    ents: &HashMap<String, HashMap<String, String>>,
) -> R<(String, Value)> {
    let x = F { v: f };
    let sc = &r.scope;
    let profile = |k: &str| -> R<Value> {
        let s: Vec<&String> = x
            .feats(k)
            .iter()
            .filter_map(|s| made.get(s))
            .collect::<Vec<_>>();
        match s.first() {
            Some(s) => Ok(json!(s)),
            // regions picked one by one carry no feature id; with a single sketch before it there is no doubt
            None => r
                .feats
                .iter()
                .rev()
                .find(|f| f.ty == "sketch")
                .map(|f| json!(f.id))
                .ok_or_else(|| "its sketch was not rebuilt".into()),
        }
    };
    let feats = |k: &str| -> R<Vec<String>> {
        let l = x.feats(k);
        let m: Vec<String> = l.iter().filter_map(|f| made.get(f).cloned()).collect();
        if m.is_empty() || m.len() != l.len() {
            Err("the features it repeats were not rebuilt".into())
        } else {
            Ok(m)
        }
    };
    Ok(match ty {
        "extrude" | "thicken" => {
            let mut p = json!({"profile": profile("entities")?, "op": op(&x, r)});
            if x.en("bodyType") == "SURFACE" {
                return Err("surfaces are not supported".into());
            }
            if ty == "thicken" {
                p["extent"] = json!("two_sides");
                p["distance"] = x.q("thickness1", sc)?;
                p["distance2"] = x.q("thickness2", sc).unwrap_or(json!(0));
                return Ok(("extrude".into(), p));
            }
            let rev = x.flag("oppositeDirection");
            match x.en("endBound") {
                "" | "BLIND"
                    if x.flag("hasSecondDirection")
                        && x.en("secondDirectionBound").replace("BLIND", "").is_empty() =>
                {
                    p["extent"] = json!("two_sides");
                    p["distance"] = x.q("depth", sc)?;
                    p["distance2"] = x.q("secondDirectionDepth", sc)?;
                }
                "" | "BLIND" => p["distance"] = x.q("depth", sc)?,
                "SYMMETRIC" => {
                    p["extent"] = json!("symmetric");
                    p["distance"] = x.q("depth", sc)?;
                }
                "THROUGH_ALL" => p["extent"] = json!("through"),
                "UP_TO_SURFACE" | "UP_TO_FACE" => {
                    p["extent"] = json!("to");
                    p["to"] = json!(picked(&x, fid, "endBoundEntityFace", r, geo)?);
                }
                o => return Err(format!("end type {o} is not supported")),
            }
            // Onshape goes along the sketch normal (removing: against it) unless told otherwise; cuts here find the
            // material by themselves, so only a real difference is written down
            if p["op"] == "cut" {
                let s = r.st.sketch(p["profile"].as_str().unwrap_or(""))?;
                let want = if rev { s.frame.z } else { -s.frame.z };
                let q = s
                    .regions()?
                    .1
                    .first()
                    .map(|g| s.frame.at(g.point[0], g.point[1]))
                    .unwrap_or(s.frame.o);
                let inside = |d: DVec3| r.st.bodies.iter().any(|b| b.shape.contains(q + d * 1e-3));
                let auto = if inside(-s.frame.z) && !inside(s.frame.z) {
                    -s.frame.z
                } else {
                    s.frame.z
                };
                if auto.dot(want) < 0.0 && inside(want) {
                    p["reverse"] = json!(true);
                }
            } else if rev {
                p["reverse"] = json!(true);
            }
            if x.flag("hasDraft") {
                let a = x.q("draftAngle", sc)?;
                p["taper"] = if x.flag("draftPullDirection") {
                    a
                } else {
                    json!(format!(
                        "-({})",
                        a.as_str().map_or(a.to_string(), String::from)
                    ))
                };
            }
            ("extrude".into(), p)
        }
        "revolve" => {
            let full = matches!(x.en("revolveType"), "" | "FULL");
            let mut p = json!({"profile": profile("entities")?, "op": op(&x, r), "axis": axis(&x, fid, "axis", geo, made, ents)?, "reverse": x.flag("oppositeDirection")});
            if !full {
                p["angle"] = x.q("angle", sc)?;
                p["symmetric"] = json!(x.en("revolveType") == "SYMMETRIC");
            }
            ("revolve".into(), p)
        }
        "sweep" => {
            let path = x
                .feats("path")
                .iter()
                .filter_map(|s| made.get(s))
                .next()
                .cloned()
                .ok_or("its path is not a sketch")?;
            (
                "sweep".into(),
                json!({"profile": profile("profiles")?, "path": path, "op": op(&x, r)}),
            )
        }
        "fillet" => (
            "fillet".into(),
            json!({"edges": picked(&x, fid, "entities", r, geo)?, "r": x.q("radius", sc)?}),
        ),
        "chamfer" => {
            let mut p = json!({"edges": picked(&x, fid, "entities", r, geo)?, "d": x.q("width", sc).or_else(|_| x.q("width1", sc))?});
            if x.en("chamferType") == "TWO_OFFSETS" {
                p["d2"] = x.q("width2", sc)?;
            } else if x.en("chamferType") == "OFFSET_ANGLE" {
                p["angle"] = x.q("angle", sc)?;
            }
            ("chamfer".into(), p)
        }
        "shell" => (
            "shell".into(),
            json!({"open": picked(&x, fid, "entities", r, geo)?, "t": x.q("thickness", sc)?, "outside": x.flag("oppositeDirection")}),
        ),
        "hole" => {
            let s = x
                .feats("locations")
                .iter()
                .filter_map(|s| made.get(s))
                .next()
                .cloned()
                .ok_or("its positions are not sketch points")?;
            let mut p = json!({"on": s, "at": s, "d": x.q("holeDiameter", sc).or_else(|_| x.q("tapDrillDiameter", sc))?});
            if !matches!(x.en("endStyle"), "THROUGH" | "") {
                p["depth"] = x.q("holeDepth", sc)?;
            }
            match x.en("style") {
                "C_BORE" => {
                    p["kind"] = json!("counterbore");
                    p["head_d"] = x.q("cBoreDiameter", sc)?;
                    p["head_depth"] = x.q("cBoreDepth", sc)?;
                }
                "C_SINK" => {
                    p["kind"] = json!("countersink");
                    p["head_d"] = x.q("cSinkDiameter", sc)?;
                    p["head_angle"] = x.q("cSinkAngle", sc)?;
                }
                _ => {}
            }
            ("hole".into(), p)
        }
        "mirror" => {
            let pl = base_plane(&x.ids("mirrorPlane"), &x.text("mirrorPlane"))
                .map(|p| json!(p))
                .map_or_else(
                    || picked(&x, fid, "mirrorPlane", r, geo).map(|l| l[0].clone()),
                    Ok,
                )?;
            match feats("instanceFunction") {
                Ok(l) => ("mirror".into(), json!({"features": l, "plane": pl})),
                Err(e) if x.en("patternType") == "FEATURE" => return Err(e),
                _ => (
                    "mirror".into(),
                    json!({"bodies": r.st.bodies.iter().map(|b| &b.id).collect::<Vec<_>>(), "plane": pl, "op": if op(&x, r) == "join" { "join" } else { "new" }}),
                ),
            }
        }
        "linearPattern" => {
            let mut p = json!({"dir": axis(&x, fid, "directionOne", geo, made, ents)?, "count": x.q("instanceCount", sc)?, "spacing": x.q("distance", sc)?, "centered": x.flag("isCentered")});
            if x.flag("oppositeDirection") {
                p["spacing"] = json!(format!(
                    "-({})",
                    p["spacing"]
                        .as_str()
                        .map_or(p["spacing"].to_string(), String::from)
                ));
            }
            match feats("instanceFunction") {
                Ok(l) => p["features"] = json!(l),
                Err(_) => {
                    p["bodies"] = json!(r.st.bodies.iter().map(|b| &b.id).collect::<Vec<_>>());
                    p["op"] = json!(if op(&x, r) == "join" { "join" } else { "new" });
                }
            }
            ("pattern_linear".into(), p)
        }
        "circularPattern" => {
            let mut p = json!({"axis": axis(&x, fid, "axis", geo, made, ents)?, "count": x.q("instanceCount", sc)?, "angle": x.q("angle", sc).unwrap_or(json!(360))});
            match feats("instanceFunction") {
                Ok(l) => p["features"] = json!(l),
                Err(_) => {
                    p["bodies"] = json!(r.st.bodies.iter().map(|b| &b.id).collect::<Vec<_>>());
                    p["op"] = json!(if op(&x, r) == "join" { "join" } else { "new" });
                }
            }
            ("pattern_circular".into(), p)
        }
        "cPlane" => {
            let b = base_plane(&x.ids("entities"), &x.text("entities"))
                .ok_or("only planes parallel to the default ones are supported")?;
            let d = x.q("offset", sc)?;
            (
                "plane".into(),
                json!({"base": b, "offset": if x.flag("oppositeDirection") { json!(format!("-({})", d.as_str().map_or(d.to_string(), String::from))) } else { d }}),
            )
        }
        "booleanBodies" => {
            let all: Vec<&String> = r.st.bodies.iter().map(|b| &b.id).collect();
            if x.en("operationType") != "UNION" || all.len() < 2 {
                return Err("only the union of all bodies is supported".into());
            }
            (
                "combine".into(),
                json!({"target": all[0], "tools": all[1..], "op": "join"}),
            )
        }
        _ => return Err("this kind of feature is not supported yet".into()),
    })
}
