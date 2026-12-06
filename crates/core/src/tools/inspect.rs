//! Looking at models: queries, measurements, checks, pictures.
use super::*;
use crate::export::{section_cut, visible, Vis};
use crate::geo::{kind_of, State};
use crate::render::{self, Labels};
use glam::DVec3;
use tenon_kernel::{BoolOp, Kind, Shape, Xf};

/// State of the component an argument set talks about, with the transform of its instance.
fn target(snap: &Snap, a: &Value) -> R<(String, Xf)> {
    match a["instance"].as_str() {
        None => Ok((comp_id(&snap.view, a)?, Xf::IDENTITY)),
        Some(p) => {
            let mut cur = ROOT.to_string();
            let mut xf = Xf::IDENTITY;
            let first = snap.view.instance(p.split('/').next().unwrap_or(""))?;
            cur = if snap.view.comps[&cur]
                .instances
                .iter()
                .any(|i| i.id == first.id)
            {
                cur
            } else {
                first.parent.clone()
            };
            for s in p.split('/') {
                let i = snap.view.comps[&cur]
                    .instances
                    .iter()
                    .find(|i| i.id == s || i.name.eq_ignore_ascii_case(s))
                    .ok_or_else(|| {
                        format!("no instance '{s}' in '{}'", snap.view.comps[&cur].name)
                    })?;
                xf = xf.mul(
                    &snap
                        .placed
                        .get(&cur)
                        .and_then(|p| p.xf.get(&i.id).copied())
                        .unwrap_or_else(|| crate::asm::instance_xf(i)),
                );
                cur = i.comp.clone();
            }
            Ok((cur, xf))
        }
    }
}

fn find_geometry(c: &Cx, a: &Value) -> R<Reply> {
    let d = c.doc(a)?;
    let s = d.snap();
    let (comp, xf) = target(&s, a)?;
    let st = &s.result(&comp)?.state;
    let q = if a["query"].is_null() {
        json!({"faces": {}})
    } else {
        crate::feature::resolve(&s.scope, &a["query"])
    };
    let r = crate::plugin::find(st, &q)?;
    let mut l = r.as_array().cloned().unwrap_or_default();
    if !xf.is_identity() {
        for x in l.iter_mut() {
            for (k, dir) in [
                ("center", false),
                ("mid", false),
                ("start", false),
                ("end", false),
                ("origin", false),
                ("at", false),
                ("normal", true),
                ("axis", true),
                ("dir", true),
            ] {
                if let Some(p) = crate::geo::vec3(&x[k]) {
                    x[k] = v3(if dir { xf.dir(p) } else { xf.pt(p) });
                }
            }
        }
    }
    let total = l.len();
    let lim = a["limit"].as_u64().unwrap_or(40) as usize;
    l.truncate(lim);
    let mut o = json!({"count": total, "found": l});
    if total > lim {
        o["hint"] = json!("more matched than shown: narrow the query or raise the limit");
    }
    Ok(o.into())
}

/// An element to measure: a body, face, edge, vertex or point.
fn element(st: &State, v: &Value) -> R<(Option<(usize, Kind, usize)>, DVec3, Value)> {
    if let Some(p) = crate::geo::vec3(v) {
        return Ok((None, p, json!({"point": v3(p)})));
    }
    let s = v.as_str().or(v["ref"].as_str()).unwrap_or("");
    if let Ok(b) = st.body(s) {
        let p = st.bodies[b].shape.props();
        return Ok((
            Some((b, Kind::Body, 0)),
            p.com,
            json!({"body": st.bodies[b].id, "volume": r4(p.volume), "area": r4(p.area), "center_of_mass": v3(p.com), "size": v3(p.max - p.min)}),
        ));
    }
    let q = if v["edges"].is_object() || kind_of(s) == "edge" {
        "edge"
    } else if kind_of(s) == "vertex" && !s.is_empty() {
        "vertex"
    } else {
        "face"
    };
    match q {
        "edge" => {
            let a = st.edges(v)?[0];
            let t = st.topo(a.body);
            let e = &t.edges[a.idx];
            let mut o = json!({"edge": e.name, "type": e.kind, "length": r4(e.length)});
            if let Some(r) = e.radius {
                o["radius"] = json!(r4(r));
                o["diameter"] = json!(r4(2.0 * r));
                o["center"] = v3(e.origin.unwrap_or_default());
            }
            Ok((
                Some((a.body, Kind::Edge, a.idx)),
                e.origin.unwrap_or(e.mid),
                o,
            ))
        }
        "vertex" => {
            let p = st.point(v)?;
            Ok((None, p, json!({"vertex": s, "at": v3(p)})))
        }
        _ => match st.faces(v) {
            Ok(l) => {
                let a = l[0];
                let t = st.topo(a.body);
                let f = &t.faces[a.idx];
                let mut o = json!({"face": f.name, "type": f.kind, "area": r4(f.area), "center": v3(f.center)});
                if let Some(r) = f.radius {
                    o["radius"] = json!(r4(r));
                    o["diameter"] = json!(r4(2.0 * r));
                }
                if f.kind == "plane" {
                    o["normal"] = v3(f.normal);
                }
                Ok((Some((a.body, Kind::Face, a.idx)), f.center, o))
            }
            Err(e) => st
                .point(v)
                .map(|p| (None, p, json!({"at": v3(p)})))
                .map_err(|_| e),
        },
    }
}

fn direction(st: &State, e: &Option<(usize, Kind, usize)>) -> Option<(DVec3, bool)> {
    let (b, k, i) = (*e)?;
    let t = st.topo(b);
    match k {
        Kind::Face => {
            let f = &t.faces[i];
            f.axis
                .map(|a| (a, false))
                .or((f.kind == "plane").then_some((f.normal, true)))
        }
        Kind::Edge => t.edges[i].dir.map(|d| (d, false)),
        _ => None,
    }
}

fn analyze(c: &Cx, a: &Value) -> R<Reply> {
    let d = c.doc(a)?;
    let mut a = a.clone();
    // a study kept in the document, or keep this one
    if let Some(n) = a["study"].as_str().filter(|_| a["supports"].is_null()) {
        let st = d
            .snap()
            .view
            .studies
            .iter()
            .find(|s| s["name"] == n)
            .cloned()
            .ok_or_else(|| {
                format!(
                    "no study '{n}'. Studies: {}",
                    d.snap()
                        .view
                        .studies
                        .iter()
                        .filter_map(|s| s["name"].as_str())
                        .collect::<Vec<_>>()
                        .join(", ")
                )
            })?;
        for (k, v) in st["p"].as_object().into_iter().flatten() {
            if a[k].is_null() {
                a[k] = v.clone();
            }
        }
    }
    let s = d.snap();
    let top = comp_id(&s.view, &a)?;
    let (mut o, shown) = crate::strength::run(&s, &d.id, &top, &a)?;
    if let Some(n) = a["save"].as_str() {
        let keep: serde_json::Map<String, Value> = [
            "component",
            "supports",
            "loads",
            "gravity",
            "quality",
            "materials",
        ]
        .iter()
        .filter(|k| !a[**k].is_null())
        .map(|k| (k.to_string(), a[*k].clone()))
        .collect();
        c.e.edit(&d, &format!("study {n}"), c.by(), |st, v| {
            let id = v
                .studies
                .iter()
                .find(|x| x["name"] == n)
                .and_then(|x| x["id"].as_str().map(String::from))
                .unwrap_or_else(|| st.new_id("st", &[]));
            Ok((
                vec![
                    set(&id, "kind", json!("study")),
                    set(&id, "name", json!(n)),
                    set(&id, "p", Value::Object(keep)),
                ],
                (),
            ))
        })?;
        o["saved"] = json!(n);
    }
    let mut images = vec![];
    if a["picture"] != false {
        let l: Vec<Vis> = visible(&s, &top)
            .into_iter()
            .filter(|v| !v.hidden && !v.body.mesh)
            .collect();
        let f = &shown.field;
        let k = a["scale"].as_f64().unwrap_or(0.0) as f32;
        let paint = std::sync::Arc::new(render::Paint {
            pos: f
                .pos
                .iter()
                .zip(&f.u)
                .map(|(p, u)| [p[0] + u[0] * k, p[1] + u[1] * k, p[2] + u[2] * k])
                .collect(),
            nrm: f.nrm.clone(),
            idx: f.idx.clone(),
            col: f
                .s
                .iter()
                .map(|x| crate::strength::ramp(*x as f64 / shown.max_s))
                .collect(),
        });
        let items: Vec<render::Item> = l
            .iter()
            .enumerate()
            .map(|(i, v)| render::Item {
                shape: v.body.shape.clone(),
                xf: v.xf,
                color: v.color,
                name: v.name.clone(),
                hot_faces: vec![],
                hot_edges: vec![],
                ghost: false,
                paint: Some(if i == 0 {
                    paint.clone()
                } else {
                    std::sync::Arc::new(render::Paint {
                        pos: vec![],
                        nrm: vec![],
                        idx: vec![],
                        col: vec![],
                    })
                }),
            })
            .collect();
        let views: Vec<Value> = match &a["views"] {
            Value::Array(v) => v.iter().take(4).cloned().collect(),
            Value::Null => vec![json!("iso")],
            v => vec![v.clone()],
        };
        let (w, h) = if views.len() == 1 {
            (640, 480)
        } else {
            (420, 320)
        };
        let mut imgs = vec![];
        for v in &views {
            imgs.push(
                render::view(
                    &items,
                    v,
                    &render::Opts {
                        w,
                        h,
                        labels: Labels::None,
                        focus: None,
                        zoom: 1.0,
                        title: true,
                    },
                )?
                .0,
            );
        }
        images.push(render::Image::grid(imgs).png());
        o["colors"] = json!(format!(
            "blue 0 to red {} MPa",
            crate::describe::n(shown.max_s)
        ));
    }
    Ok(Reply { value: o, images })
}

fn describe(c: &Cx, a: &Value) -> R<Reply> {
    let d = c.doc(a)?;
    let s = d.snap();
    let id = comp_id(&s.view, a)?;
    let t = if a["section"].is_null() {
        crate::describe::component(&s, &id, a["full"] == true)?
    } else {
        let q = &a["section"];
        let p = if q["plane"].is_null() { q } else { &q["plane"] };
        crate::describe::section(
            &s,
            &id,
            &crate::feature::resolve(&s.scope, p),
            s.scope.num(&q["offset"]).unwrap_or(0.0),
        )?
    };
    Ok(json!({ "text": t }).into())
}

fn measure(c: &Cx, a: &Value) -> R<Reply> {
    let d = c.doc(a)?;
    let s = d.snap();
    let (comp, xf) = target(&s, a)?;
    let st = s.result(&comp)?.state.clone();
    if a["a"].is_null() {
        let l: Vec<Vis> = visible(&s, &comp)
            .into_iter()
            .filter(|v| !v.hidden)
            .collect();
        if l.is_empty() {
            return Err("the component has no visible bodies".into());
        }
        let (mut vol, mut area, mut com, mut mass, mut known) = (0.0, 0.0, DVec3::ZERO, 0.0, true);
        let (mut lo, mut hi) = (DVec3::splat(f64::INFINITY), DVec3::splat(f64::NEG_INFINITY));
        let mut wsum = 0.0;
        for v in &l {
            let mut p = crate::export::placed_props(v)?;
            if !v.body.solid() {
                // a sheet holds no material
                p.volume = 0.0;
            }
            let dn = crate::export::material_density(&s.view.comps[&v.comp].material)
                .filter(|_| !s.view.comps[&v.comp].material.is_empty());
            known &= dn.is_some();
            let w = p.volume * dn.unwrap_or(1.0);
            vol += p.volume;
            area += p.area;
            com += p.com * w;
            wsum += w;
            mass += p.volume / 1000.0 * dn.unwrap_or(0.0);
            lo = lo.min(p.min);
            hi = hi.max(p.max);
        }
        let mut o = json!({"bodies": l.len(), "size": v3(hi - lo), "min": v3(lo), "max": v3(hi), "volume_mm3": r4(vol), "area_mm2": r4(area), "center_of_mass": v3(com / wsum.max(1e-12))});
        if known {
            o["mass_g"] = json!(r4(mass));
        } else {
            o["mass_hint"] = json!("set a material on every component to get the mass");
        }
        return Ok(o.into());
    }
    let x = element(&st, &a["a"])?;
    if a["b"].is_null() {
        return Ok(x.2.into());
    }
    // the second element may live in another instance
    let (st2, rel) = match a["b_instance"].as_str() {
        Some(i) => {
            let (c2, x2) = target(&s, &json!({"instance": i}))?;
            (s.result(&c2)?.state.clone(), xf.inv().mul(&x2))
        }
        None => (st.clone(), Xf::IDENTITY),
    };
    let y = element(&st2, &a["b"])?;
    let yc = rel.pt(y.1);
    let point = |p: DVec3| {
        Shape::sphere(
            &tenon_kernel::Frame {
                o: p,
                ..tenon_kernel::Frame::XY
            },
            1e-6,
            "p",
        )
    };
    let sh = |st: &State,
              e: &Option<(usize, Kind, usize)>,
              p: DVec3,
              m: &Xf|
     -> R<(Shape, Kind, usize)> {
        match e {
            Some((b, k, i)) => Ok((st.bodies[*b].shape.transform(m)?, *k, *i)),
            None => Ok((point(m.pt(p))?, Kind::Body, 0)),
        }
    };
    let (p, q) = (
        sh(&st, &x.0, x.1, &Xf::IDENTITY)?,
        sh(&st2, &y.0, y.1, &rel)?,
    );
    let (dist, p1, p2) = Shape::distance(&p.0, p.1, p.2, &q.0, q.1, q.2)?;
    let dist = if x.0.is_none() || y.0.is_none() {
        dist + if x.0.is_none() && y.0.is_none() {
            2e-6
        } else {
            1e-6
        }
    } else {
        dist
    };
    let mut o = json!({"a": x.2, "b": y.2, "distance": r4(dist), "closest_points": [v3(p1), v3(p2)], "between_centers": {"distance": r4(x.1.distance(yc)), "delta": v3(yc - x.1)}});
    if let (Some((u, fu)), Some((w, fw))) = (direction(&st, &x.0), direction(&st2, &y.0)) {
        let w = rel.dir(w);
        let mut ang = u.dot(w).clamp(-1.0, 1.0).acos().to_degrees();
        if ang > 90.0 {
            ang = 180.0 - ang;
        }
        if fu != fw {
            ang = 90.0 - ang;
        }
        o["angle"] = json!(r4(ang));
        if ang < 1e-3 || (fu != fw && ang < 1e-3) {
            let dv = yc - x.1;
            let along = if fu {
                dv.dot(u).abs()
            } else {
                (dv - u * dv.dot(u)).length()
            };
            o["parallel_distance"] = json!(r4(along));
        }
    }
    Ok(o.into())
}

/// A screw drawn at its nominal diameter in a hole drilled for tapping overlaps in a thin sleeve. That is how it should be.
fn thread(x: &Shape) -> Option<&'static str> {
    let t = x.topo();
    let cyl: Vec<_> = t
        .faces
        .iter()
        .filter(|f| f.kind == "cylinder")
        .filter_map(|f| Some((f.axis?, f.origin?, f.radius?)))
        .collect();
    let (a, o, _) = *cyl.first()?;
    if cyl
        .iter()
        .any(|c| c.0.cross(a).length() > 1e-4 || (c.1 - o).cross(a).length() > 1e-3)
    {
        return None;
    }
    let r = cyl.iter().map(|c| c.2);
    crate::feature::thread_between(
        2.0 * r.clone().fold(f64::MAX, f64::min),
        2.0 * r.fold(0.0, f64::max),
    )
}

/// Overlaps, and pairs that are screwed together.
fn interferences(l: &[Vis], min: f64) -> R<(Vec<Value>, Vec<Value>)> {
    use rayon::prelude::*;
    let sh = crate::export::placed_shapes(l)?;
    let bb: Vec<_> = sh.iter().map(|s| s.props()).collect();
    let mut pairs = vec![];
    for i in 0..l.len() {
        for j in i + 1..l.len() {
            if (l[i].path != l[j].path || l[i].comp != l[j].comp)
                && !l[i].body.mesh
                && !l[j].body.mesh
                && bb[i].min.cmplt(bb[j].max - 1e-4).all()
                && bb[j].min.cmplt(bb[i].max - 1e-4).all()
            {
                pairs.push((i, j));
            }
        }
    }
    let mut r: Vec<(f64, Option<&str>, Value)> = pairs
        .par_iter()
        .filter_map(|(i, j)| {
            let x = Shape::boolean(BoolOp::Intersect, &[sh[*i].clone()], &[sh[*j].clone()], false).ok()?;
            if x.solid_count() == 0 {
                return None;
            }
            let p = x.props();
            (p.volume > min).then(|| {
                let size = v3(p.max - p.min);
                match thread(&x) {
                    Some(t) => (0.0, Some(t), json!({"a": l[*i].name, "b": l[*j].name, "thread": t, "size": size})),
                    None => (p.volume, None, json!({"a": l[*i].name, "b": l[*j].name, "volume": r4(p.volume), "center": v3(p.com), "size": size})),
                }
            })
        })
        .collect();
    r.sort_by(|a, b| b.0.total_cmp(&a.0));
    let (t, r): (Vec<_>, Vec<_>) = r.into_iter().partition(|x| x.1.is_some());
    Ok((
        r.into_iter().map(|x| x.2).collect(),
        t.into_iter().map(|x| x.2).collect(),
    ))
}

fn require(c: &Cx, a: &Value) -> R<Reply> {
    let d = c.doc(a)?;
    if let Some(id) = a["remove"].as_str() {
        c.e.edit(&d, "remove requirement", c.by(), |_, v| {
            let r = v
                .reqs
                .iter()
                .find(|x| x["id"] == id || x["text"] == id || x["expr"] == id)
                .ok_or_else(|| {
                    format!(
                        "no requirement '{id}'. Requirements: {}",
                        v.reqs
                            .iter()
                            .map(|x| format!(
                                "{} ({})",
                                x["expr"].as_str().unwrap_or(""),
                                x["id"].as_str().unwrap_or("")
                            ))
                            .collect::<Vec<_>>()
                            .join(", ")
                    )
                })?;
            Ok((
                vec![set(r["id"].as_str().unwrap_or(""), "_del", json!(true))],
                (),
            ))
        })?;
    }
    if let Some(e) = a["expr"].as_str() {
        let s = d.snap();
        let comp = match a["component"].as_str().filter(|x| !x.is_empty()) {
            Some(x) => s.view.comp(x)?.id.clone(),
            None => String::new(),
        };
        // catch typing errors now, not on every change
        let o = crate::req::evaluate(
            &s,
            if comp.is_empty() { ROOT } else { &comp },
            e,
            a["study"].as_str(),
            true,
        );
        if let Some(err) = o.error.as_ref().filter(|x| {
            x.contains("unknown parameter")
                || x.contains("unexpected")
                || x.contains("unknown function")
                || x.contains("unknown unit")
        }) {
            return Err(format!(
                "{err}. A condition uses the document's parameters and {}",
                crate::req::MEASURES
                    .iter()
                    .map(|m| m.0)
                    .collect::<Vec<_>>()
                    .join(", ")
            ));
        }
        let edit = a["id"].as_str().map(String::from);
        c.e.edit(&d, "requirement", c.by(), |st, v| {
            let id = match &edit {
                Some(i) => v
                    .reqs
                    .iter()
                    .find(|x| x["id"] == i.as_str())
                    .ok_or_else(|| format!("no requirement '{i}'"))?["id"]
                    .as_str()
                    .unwrap_or("")
                    .to_string(),
                None => st.new_id("req", &[]),
            };
            let mut sets = vec![
                set(&id, "kind", json!("req")),
                set(&id, "expr", json!(e)),
                set(&id, "component", json!(comp)),
                set(&id, "by", json!(c.by())),
            ];
            if edit.is_none() {
                sets.push(set(
                    &id,
                    "pos",
                    json!(crate::doc::between(
                        v.reqs
                            .iter()
                            .filter_map(|x| x["pos"].as_str())
                            .max()
                            .unwrap_or(""),
                        None
                    )),
                ));
            }
            for k in ["text", "study"] {
                if let Some(x) = a[k].as_str() {
                    sets.push(set(&id, k, json!(x)));
                }
            }
            Ok((sets, ()))
        })?;
    }
    let s = d.snap();
    let l = crate::req::all(&s, a["quick"] == true);
    let fail = l.iter().filter(|r| r["state"] == "fail").count();
    let unknown = l.iter().filter(|r| r["state"] == "unknown").count();
    let mut o = json!({"requirements": l, "summary": format!("{} pass, {fail} fail, {unknown} unknown", l.len() - fail - unknown)});
    // a parameter called like a measure hides the measure: say so, it is easy to miss
    let hidden: std::collections::BTreeSet<String> = s
        .view
        .reqs
        .iter()
        .flat_map(|r| crate::expr::idents(r["expr"].as_str().unwrap_or("")))
        .filter(|n| crate::req::MEASURES.iter().any(|m| m.0 == n) && s.scope.vals.contains_key(n))
        .collect();
    if !hidden.is_empty() {
        o["note"] = json!(format!("{} {} a parameter of this document, so requirements use the parameter, not the measure of that name. Rename the parameter to check the model itself", hidden.into_iter().collect::<Vec<_>>().join(", "), "is"));
    }
    Ok(o.into())
}

fn check(c: &Cx, a: &Value) -> R<Reply> {
    let d = c.doc(a)?;
    let s = d.snap();
    let top = comp_id(&s.view, a)?;
    let mut problems = vec![];
    let mut notes = vec![];
    let used: std::collections::BTreeSet<String> =
        crate::asm::occurrences(&s.view, &s.results, &top, &s.placed)
            .into_iter()
            .map(|o| o.comp)
            .collect();
    for k in &used {
        let (cm, r) = (&s.view.comps[k], s.result(k)?);
        for st in &r.status {
            if st.state == "error" || st.state == "warning" {
                let f = cm.features.iter().find(|f| f.id == st.id);
                let v = json!({"component": cm.name, "feature": st.id, "name": f.map(|f| &f.name), "messages": st.messages});
                if st.state == "error" {
                    problems.push(v)
                } else {
                    notes.push(v)
                }
            }
        }
        for b in &r.state.bodies {
            if let Some(e) = b.shape.check().filter(|_| b.solid()) {
                problems.push(json!({"component": cm.name, "body": b.id, "messages": [e]}));
            }
        }
        for (id, k) in &r.state.sketches {
            if k.solved.dof > 0 {
                notes.push(json!({"component": cm.name, "feature": id, "name": cm.features.iter().find(|f| f.id == *id).map(|f| &f.name), "messages": [format!("the sketch has {} degree(s) of freedom left", k.solved.dof)]}));
            }
        }
        // library parts such as a bearing may have loose pieces
        if r.state.bodies.len() > 1
            && cm.instances.is_empty()
            && !(cm.features.len() == 1 && cm.features[0].ty == "custom")
        {
            notes.push(json!({"component": cm.name, "messages": [format!("it consists of {} separate bodies", r.state.bodies.len())]}));
        }
        if let Some(p) = s.placed.get(k) {
            for (j, m) in &p.problems {
                problems.push(json!({"component": cm.name, "joint": j, "messages": [m]}));
            }
            if !p.loose.is_empty() && !cm.joints.is_empty() {
                notes.push(json!({"component": cm.name, "messages": [format!("not tied to anything fixed: {}", p.loose.iter().map(|i| cm.instances.iter().find(|x| x.id == *i).map_or(i.clone(), |x| x.name.clone())).collect::<Vec<_>>().join(", "))]}));
            }
        }
    }
    for (n, v) in &s.scope.vals {
        if let Err(e) = v {
            problems.push(json!({"parameter": n, "messages": [e]}));
        }
    }
    let l: Vec<Vis> = visible(&s, &top)
        .into_iter()
        .filter(|v| !v.hidden)
        .collect();
    let mut o = json!({"ok": problems.is_empty(), "problems": problems, "notes": notes});
    let reqs = crate::req::all(&s, false);
    if !reqs.is_empty() {
        if reqs.iter().any(|r| r["state"] != "pass") {
            o["ok"] = json!(false);
        }
        o["requirements"] = json!(reqs);
    }
    if l.len() > 1 && a["interference"].as_bool() != Some(false) {
        let (i, t) = interferences(&l, a["min_volume"].as_f64().unwrap_or(0.01))?;
        o["interferences"] = json!(i);
        if !t.is_empty() {
            o["threads"] = json!(t);
        }
        if !i.is_empty() {
            o["ok"] = json!(false);
        }
    }
    Ok(o.into())
}

pub fn render_call(snap: &Snap, a: &Value) -> R<Reply> {
    let top = comp_id(&snap.view, a)?;
    let mut l: Vec<Vis> = visible(snap, &top)
        .into_iter()
        .filter(|v| !v.hidden)
        .collect();
    if let Some(b) = a["only"].as_array() {
        l.retain(|v| {
            b.iter().filter_map(|x| x.as_str()).any(|x| {
                x == v.body.id
                    || x.eq_ignore_ascii_case(&v.body.name)
                    || x == v.path
                    || x.eq_ignore_ascii_case(&v.name)
                    || snap.view.comps[&v.comp].name.eq_ignore_ascii_case(x)
            })
        });
    }
    if l.is_empty() {
        return Err("there is nothing to show: no visible bodies".into());
    }
    let hot = |v: &Vis| -> (Vec<usize>, Vec<usize>) {
        let Some(r) = snap.results.get(&v.comp) else {
            return Default::default();
        };
        let (mut f, mut e) = (vec![], vec![]);
        for h in a["highlight"]
            .as_array()
            .into_iter()
            .flatten()
            .chain(a["highlight"].is_string().then_some(&a["highlight"]))
        {
            let is_edge = h["edges"].is_object()
                || h.as_str()
                    .or(h["ref"].as_str())
                    .is_some_and(|s| kind_of(s) == "edge");
            let l = if is_edge {
                r.state.edges(h)
            } else {
                r.state.faces(h)
            };
            for x in l.unwrap_or_default() {
                if r.state.bodies[x.body].id == v.body.id {
                    if is_edge {
                        e.push(x.idx)
                    } else {
                        f.push(x.idx)
                    }
                }
            }
        }
        (f, e)
    };
    let hots: Vec<_> = l.iter().map(hot).collect();
    if !a["highlight"].is_null() && hots.iter().all(|h| h.0.is_empty() && h.1.is_empty()) {
        return Err("nothing matches 'highlight'".into());
    }
    let mut cut = false;
    if !a["section"].is_null() {
        let st = &snap.result(&top)?.state;
        let mut f = st.plane(if a["section"]["plane"].is_null() {
            &a["section"]
        } else {
            &a["section"]["plane"]
        })?;
        f = f.offset(a["section"]["offset"].as_f64().unwrap_or(0.0));
        if a["section"]["flip"].as_bool() == Some(true) {
            f = f.flipped();
        }
        section_cut(&mut l, &f)?;
        cut = true;
        if l.is_empty() {
            return Err("the section removes everything: move the plane or flip it".into());
        }
    }
    if let Some(k) = a["explode"].as_f64() {
        let c: DVec3 = l
            .iter()
            .map(|v| v.xf.pt(v.body.shape.props().com))
            .sum::<DVec3>()
            / l.len() as f64;
        for v in l.iter_mut() {
            let m = v.xf.pt(v.body.shape.props().com);
            v.xf = Xf::translate((m - c) * k).mul(&v.xf);
        }
    }
    let items: Vec<render::Item> = l
        .iter()
        .enumerate()
        .map(|(i, v)| {
            let h = if cut {
                Default::default()
            } else {
                hots[i].clone()
            };
            render::Item {
                shape: v.body.shape.clone(),
                xf: v.xf,
                color: v.color,
                name: v.name.clone(),
                hot_faces: h.0,
                hot_edges: h.1,
                ghost: false,
                paint: None,
            }
        })
        .collect();
    let views: Vec<Value> = match &a["views"] {
        Value::Null => vec![json!("iso")],
        Value::Array(v) if v.len() == 3 && v.iter().all(|x| x.is_number()) => {
            vec![a["views"].clone()]
        }
        Value::Array(v) => v.iter().take(6).cloned().collect(),
        v => vec![v.clone()],
    };
    let labels = match a["labels"].as_str().unwrap_or("none") {
        "faces" => Labels::Faces,
        "edges" => Labels::Edges,
        "bodies" | "parts" => Labels::Bodies,
        "none" => Labels::None,
        x => return Err(format!("unknown labels '{x}' (faces, edges, bodies)")),
    };
    let n = views.len();
    let (dw, dh) = if n == 1 { (640, 480) } else { (420, 320) };
    let w = a["width"].as_u64().unwrap_or(dw).clamp(160, 2000) as usize;
    let h = a["height"]
        .as_u64()
        .unwrap_or(w as u64 * dh / dw)
        .clamp(120, 2000) as usize;
    let mut focus = None;
    if !a["focus"].is_null() {
        let st = &snap.result(&top)?.state;
        let (e, p, _) = element(st, &a["focus"])?;
        let r = match e {
            Some((b, Kind::Body, _)) => {
                let q = st.bodies[b].shape.props();
                (q.max - q.min).length() / 2.0
            }
            Some((b, Kind::Face, i)) => st.topo(b).faces[i].area.sqrt(),
            Some((b, Kind::Edge, i)) => st.topo(b).edges[i].length / 2.0,
            _ => {
                let (lo, hi) = st.bounds();
                (hi - lo).length() / 8.0
            }
        };
        focus = Some((p - r, p + r));
    }
    let mut imgs = vec![];
    let mut legend = vec![];
    for v in &views {
        let (i, g) = render::view(
            &items,
            v,
            &render::Opts {
                w,
                h,
                labels,
                focus,
                zoom: a["zoom"].as_f64().unwrap_or(1.0),
                title: true,
            },
        )?;
        imgs.push(i);
        if !g.is_empty() {
            legend.push(json!({"view": v, "labels": g}));
        }
    }
    let png = render::Image::grid(imgs).png();
    let mut o = json!({"views": views, "shown": items.len()});
    if !legend.is_empty() {
        o["legend"] = json!(legend);
    }
    if let Some(p) = a["path"].as_str() {
        let p = docs::expand(p);
        std::fs::write(&p, &png).map_err(|e| format!("{}: {e}", p.display()))?;
        o["path"] = json!(p);
    }
    Ok(Reply {
        value: o,
        images: vec![png],
    })
}

fn render_tool(c: &Cx, a: &Value) -> R<Reply> {
    let d = c.doc(a)?;
    render_call(&d.snap(), a)
}

fn drawing(c: &Cx, a: &Value) -> R<Reply> {
    let d = c.doc(a)?;
    let s = d.snap();
    let top = comp_id(&s.view, a)?;
    let sh = crate::draw::sheet(&s, &top, a)?;
    let mut o = json!({"sheet": sh.size_name, "scale": sh.scale_text()});
    if let Some(p) = a["path"].as_str() {
        o = crate::export::export(&s, &top, &docs::expand(p), a)?;
    } else {
        o["svg"] = json!(sh.svg());
    }
    Ok(o.into())
}

fn compare(c: &Cx, a: &Value) -> R<Reply> {
    let load = |v: &Value| -> R<(String, Vec<Shape>)> {
        if let Some(p) = v["file"].as_str() {
            let p = docs::expand(p);
            let e = p
                .extension()
                .map(|e| e.to_string_lossy().to_lowercase())
                .unwrap_or_default();
            let sh = match e.as_str() {
                "step" | "stp" | "igs" | "iges" => {
                    let (nodes, shapes) =
                        Shape::read_cad(&p.to_string_lossy(), e.starts_with('i'))?;
                    let mut out = vec![];
                    fn go(
                        n: &tenon_kernel::CadNode,
                        x: Xf,
                        shapes: &[Shape],
                        out: &mut Vec<Shape>,
                    ) -> R<()> {
                        let mut m = Xf::IDENTITY;
                        m.0.copy_from_slice(&n.xf);
                        let x = x.mul(&m);
                        if let Some(i) = n.shape {
                            out.extend(shapes[i].transform(&x)?.solids()?);
                        }
                        n.children.iter().try_for_each(|c| go(c, x, shapes, out))
                    }
                    nodes
                        .iter()
                        .try_for_each(|n| go(n, Xf::IDENTITY, &shapes, &mut out))?;
                    out
                }
                "brep" | "brp" => {
                    Shape::from_brep(&std::fs::read(&p).map_err(|e| e.to_string())?)?.solids()?
                }
                _ => return Err("compare reads step, iges and brep files".into()),
            };
            return Ok((p.to_string_lossy().into_owned(), sh));
        }
        let d = c.doc(v)?;
        let s = d.snap();
        let k = comp_id(&s.view, v)?;
        let mut l = visible(&s, &k);
        if let Some(b) = v["body"].as_str() {
            l.retain(|x| x.body.id == b || x.body.name.eq_ignore_ascii_case(b));
        }
        Ok((
            s.view.comps[&k].name.clone(),
            crate::export::placed_shapes(&l)?,
        ))
    };
    let ((na, sa), (nb, sb)) = (load(&a["a"])?, load(&a["b"])?);
    if sa.is_empty() || sb.is_empty() {
        return Err("one side has no solid bodies".into());
    }
    let one = |l: &[Shape]| -> R<Shape> {
        if l.len() == 1 {
            Ok(l[0].clone())
        } else {
            Shape::boolean(BoolOp::Join, &l[..1], &l[1..], false)
        }
    };
    let (x, y) = (one(&sa)?, one(&sb)?);
    let (p, q) = (x.props(), y.props());
    let common = Shape::boolean(BoolOp::Intersect, &[x], &[y], false)
        .map(|s| s.props().volume)
        .unwrap_or(0.0);
    let diff = (p.volume - common) + (q.volume - common);
    Ok(json!({
        "a": {"name": na, "volume": r4(p.volume), "area": r4(p.area), "size": v3(p.max - p.min), "min": v3(p.min)},
        "b": {"name": nb, "volume": r4(q.volume), "area": r4(q.area), "size": v3(q.max - q.min), "min": v3(q.min)},
        "only_in_a": r4((p.volume - common).max(0.0)), "only_in_b": r4((q.volume - common).max(0.0)),
        "overlap_ratio": r4(common / (p.volume + q.volume - common).max(1e-12)),
        "same": diff.abs() < 1e-4 * p.volume.max(q.volume),
    })
    .into())
}

pub static TOOLS: &[Tool] = &[
    Tool {
        name: "analyze", group: "inspect",
        doc: "Strength analysis: where a part or assembly bends and how close it comes to breaking. Materials come from the components. Faces are references or selectors, as in features; in an assembly add 'on': instance. Parts that touch are bonded. Answers in words with the safety factor, and a picture in stress colours. 'save' keeps the study in the document, 'study' runs a kept one again after changes.",
        props: r#"{"doc":null,"component":null,"supports":{"type":"array","items":{"type":"object"},"description":"[{faces, on, kind: fixed | slide}]"},"loads":{"type":"array","items":{"type":"object"},"description":"[{faces, on, force: N as [x,y,z] or a number that pushes into the face | pressure: MPa | moment: {axis, value N mm}}]"},"gravity":{"description":"true, or [x,y,z] in m/s2"},"quality":{"type":"string","enum":["draft","normal","fine"],"description":"default normal"},"materials":{"type":"object","description":"{component: material} for this run only"},"save":{"type":"string","description":"keep as a study with this name"},"study":{"type":"string","description":"run a kept study"},"picture":{"type":"boolean","description":"default true"},"views":{"description":"as in render"},"scale":{"type":"number","description":"exaggerate the displacement in the picture, e.g. 100"}}"#,
        required: &[], read: false, run: analyze,
    },
    Tool {
        name: "describe", group: "inspect",
        doc: "The model in words, for a fraction of what a picture costs: size, history, flat faces, holes, rounds, symmetry and thinnest wall of a part with references to use in features; parts, positions and joints of an assembly. With 'section', the outlines in a plane. Prefer this to render, and render when you need to judge looks.",
        props: r#"{"doc":null,"component":null,"full":{"type":"boolean","description":"also small faces"},"section":{"description":"plane, or {plane, offset}: coordinates of the outlines in this plane"}}"#,
        required: &[], read: true, run: describe,
    },
    Tool {
        name: "find_geometry", group: "inspect",
        doc: "Finds faces, edges or vertices and returns their references with positions. Queries: {\"faces\":{...}}, {\"edges\":{...}}, {\"vertices\":{}}.\nFace filters: type (plane, cylinder...), normal (\"Z\", \"-X\"), parallel, radius, area, hole, feature, max/min (\"Z\" picks the topmost), nearest [x,y,z] with count, inside [[min],[max]], body, not.\nEdge filters: type (line, circle, arc), parallel, perpendicular, convex, concave, length, radius, of (face), between [face, face], plus the common ones.\nThe same objects can be given directly to features instead of references, then they are evaluated again on each rebuild: {\"edges\":{\"parallel\":\"Z\",\"convex\":true}}.",
        props: r#"{"doc":null,"component":null,"instance":{"type":"string","description":"instance id or path: coordinates come out in the assembly"},"query":{"type":"object","description":"see above; default: all faces","additionalProperties":true},"limit":{"type":"integer","description":"default 40"}}"#, required: &[], read: true, run: find_geometry,
    },
    Tool {
        name: "measure", group: "inspect",
        doc: "Without a and b: size, volume, area, centre of mass and mass of a component with everything in it. With a: data of one body, face, edge or point. With a and b: distance, closest points, angle.",
        props: r#"{"doc":null,"component":null,"instance":{"type":"string","description":"instance that 'a' belongs to"},"a":{"description":"reference, body id or [x,y,z]"},"b":{"description":"reference, body id or [x,y,z]"},"b_instance":{"type":"string","description":"instance that 'b' belongs to, when it is another one"}}"#, required: &[], read: true, run: measure,
    },
    Tool {
        name: "require", group: "inspect",
        doc: "Keeps checkable requirements in the document, like tests in code: 'size_max <= 80', 'mass < 120', 'holes(6.6) >= 4', 'wall >= 1.5', 'safety >= 2', 'width >= 8 * thick'. They are re-evaluated after every change, shown in the window, and check fails while one fails. Without arguments lists them with pass or fail and the measured values.",
        props: r#"{"doc":null,"expr":{"type":"string","description":"condition using parameters and size_x, size_y, size_z, size_max, size_mid, size_min (mm), volume (mm3), area (mm2), mass (g), wall (thinnest, mm), gap (smallest between parts, mm), overhang (mm2 to support when printed), bodies, holes or holes(d) or holes(dmin, dmax), errors, dof, safety; join parts with && or and"},"text":{"type":"string","description":"what it means in words, for people"},"component":{"type":"string","description":"component it applies to; default: the whole document"},"study":{"type":"string","description":"strength study that 'safety' uses"},"id":{"type":"string","description":"requirement to change instead of adding one"},"remove":{"type":"string","description":"id, text or condition of a requirement to remove"},"quick":{"type":"boolean","description":"skip slow measures such as safety"}}"#,
        required: &[], read: false, run: require,
    },
    Tool { name: "check", group: "inspect", doc: "Looks for trouble: features and parameters with errors, invalid bodies, under-defined sketches, joints that do not hold, parts that overlap, and requirements that fail. Screws in holes drilled for their thread are listed separately. Run it before you call the work done.", props: r#"{"doc":null,"component":null,"interference":{"type":"boolean","description":"false skips the overlap test"},"min_volume":{"type":"number","description":"smallest overlap to report in mm3, default 0.01"}}"#, required: &[], read: true, run: check },
    Tool {
        name: "render", group: "inspect",
        doc: "Draws pictures of a component, so that you see what you built. Up to six views in one image. Labels put numbers on faces, edges or bodies and return their references: the easiest way to find out what to fillet. Section cuts the model open.",
        props: r#"{"doc":null,"component":null,"views":{"description":"list of iso, iso2, iso3, iso4, below, front, back, left, right, top, bottom, or [x,y,z] towards the viewer; default iso"},"labels":{"type":"string","enum":["none","faces","edges","bodies"],"description":"numbers with a legend"},"highlight":{"description":"references or selectors to paint orange"},"section":{"description":"plane, or {plane, offset, flip}: removes what lies in front of it"},"focus":{"description":"reference or [x,y,z] to zoom in on"},"zoom":{"type":"number","description":"default 1"},"explode":{"type":"number","description":"0.5 to 2 pulls the parts of an assembly apart"},"only":{"type":"array","items":{"type":"string"},"description":"show only these bodies or parts"},"width":{"type":"integer","description":"pixels per view, default 640, with several views 420; a picture costs about width x height / 750 tokens"},"height":{"type":"integer","description":"pixels per view"},"path":{"type":"string","description":"also save the PNG here"}}"#,
        required: &[], read: true, run: render_tool,
    },
    Tool { name: "drawing", group: "inspect", doc: "Makes a drawing sheet with three views, an isometric view or a hatched section, overall dimensions, hole notes and a title block with material, mass, scale, date and general tolerances; returns SVG text or writes svg, pdf or dxf.", props: r#"{"doc":null,"component":null,"path":{"type":"string","description":"output file .svg, .pdf or .dxf"},"size":{"type":"string","description":"A4..A1, default automatic"},"projection":{"type":"string","enum":["first","third"],"description":"default first"},"note":{"type":"string","description":"text on the sheet"},"section":{"description":"section A-A in place of the isometric view: XZ, YZ or XY through the middle, or {plane, offset}"},"author":{"type":"string","description":"name in the title block"},"tolerance":{"type":"string","description":"general tolerances in the title block, default ISO 2768-m"},"explode":{"type":"string","description":"draw the parts where this kept exploded view leaves them"},"step":{"type":"number","description":"with explode: after how many steps"}}"#, required: &[], read: true, run: drawing },
    Tool { name: "compare", group: "inspect", doc: "Compares two solids by volume and overlap, for example a rebuilt part with the original STEP file. A side is {component, body, doc} or {file}.", props: r#"{"a":{"type":"object","description":"first side","additionalProperties":true},"b":{"type":"object","description":"second side","additionalProperties":true}}"#, required: &["a", "b"], read: true, run: compare },
];
