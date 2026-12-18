//! Components, instances, joints, parts lists and claims.
use super::*;
use crate::asm;
use crate::doc::between;
use crate::engine::Sets;
use crate::feature::nums3;
use glam::{DMat3, DVec3};
use std::collections::BTreeMap;
use tenon_kernel::Xf;

fn vec_arg(snap: &Snap, v: &Value, what: &str) -> R<Option<[f64; 3]>> {
    if v.is_null() {
        return Ok(None);
    }
    nums3(&snap.scope, v).map(|p| Some(p.to_array())).map_err(|e| format!("{what}: {e}"))
}

pub fn new_instance(s: &crate::doc::Store, v: &View, parent: &str, comp: &str, name: &str, at: [f64; 3], rot: [f64; 3], taken: &mut Vec<String>) -> Sets {
    let id = s.new_id("i", taken);
    taken.push(id.clone());
    let cp = &v.comps[parent];
    let names: Vec<&str> = cp.instances.iter().map(|i| i.name.as_str()).chain(taken.iter().map(|t| t.as_str())).collect();
    let name = free_name(name, &names);
    taken.push(name.clone());
    let pos = between(cp.instances.last().map_or("", |i| &i.pos), None);
    vec![
        set(&id, "kind", json!("instance")),
        set(&id, "parent", json!(parent)),
        set(&id, "component", json!(comp)),
        set(&id, "name", json!(name)),
        set(&id, "at", json!(at)),
        set(&id, "rot", json!(rot)),
        set(&id, "pos", json!(pos)),
    ]
}

fn component_add(c: &Cx, a: &Value) -> R<Reply> {
    let d = c.doc(a)?;
    let s0 = d.snap();
    let (at, rot) = (vec_arg(&s0, &a["at"], "at")?.unwrap_or_default(), vec_arg(&s0, &a["rot"], "rot")?.unwrap_or_default());
    let plugin = a["plugin"].as_str();
    let args = if a["args"].is_null() { json!({}) } else { a["args"].clone() };
    let ((cid, iid, fid), snap, tx) = c.e.edit(&d, &format!("component {}", a["name"].as_str().or(plugin).unwrap_or("")), c.by(), |s, v| {
        let parent = root_or(v, a["parent"].as_str().unwrap_or(""))?;
        let mut sets = vec![];
        let mut taken = vec![];
        let mut fid = None;
        // the same standard part is stored once
        let same = plugin.and_then(|p| v.comps.values().find(|x| x.features.len() == 1 && x.instances.is_empty() && x.features[0].ty == "custom" && x.features[0].p.get("plugin") == Some(&json!(p)) && x.features[0].p.get("args") == Some(&args)));
        let (cid, cname) = match same {
            Some(x) => (x.id.clone(), x.name.clone()),
            None => {
                let mut name = a["name"].as_str().unwrap_or("").to_string();
                if name.is_empty() {
                    name = match plugin {
                        Some(p) => {
                            let i = c.e.plugin(p, v).ok_or_else(|| format!("no plugin feature '{p}'. Use plugin_list to see what is installed"))?;
                            let short: Vec<String> = args.as_object().map_or(vec![], |m| m.values().take(3).map(|x| x.as_str().map_or(x.to_string(), String::from)).filter(|s| s.len() < 12).collect());
                            format!("{} {}", i.meta["label"].as_str().unwrap_or(p), short.join(" ")).trim().to_string()
                        }
                        None => "Component".into(),
                    };
                }
                let names: Vec<&str> = v.comps.values().map(|c| c.name.as_str()).collect();
                let name = free_name(&name, &names);
                let id = s.new_id("c", &[]);
                sets.extend([set(&id, "kind", json!("component")), set(&id, "name", json!(name)), set(&id, "pos", json!(between(v.comps.values().map(|c| c.pos.as_str()).max().unwrap_or(""), None)))]);
                for k in ["color", "material", "note"] {
                    if let Some(x) = a[k].as_str() {
                        sets.push(set(&id, k, json!(x)));
                    }
                }
                if a["link"].is_object() {
                    sets.push(set(&id, "link", a["link"].clone()));
                }
                if let Some(p) = plugin {
                    let f = s.new_id("f", &[]);
                    let i = c.e.plugin(p, v).ok_or_else(|| format!("no plugin feature '{p}'. Use plugin_list to see what is installed"))?;
                    crate::plugin::args(&i.meta, &args, &v.scope())?;
                    sets.extend([
                        set(&f, "kind", json!("feature")),
                        set(&f, "component", json!(id)),
                        set(&f, "type", json!("custom")),
                        set(&f, "name", i.meta["label"].clone()),
                        set(&f, "pos", json!("1")),
                        set(&f, "p.plugin", json!(p)),
                        set(&f, "p.args", args.clone()),
                        set(&f, "by", json!(c.by())),
                    ]);
                    if !v.plugins.contains_key(p) {
                        let g = s.new_id("plug", &[]);
                        sets.extend([set(&g, "kind", json!("plugin")), set(&g, "name", json!(p)), set(&g, "source", json!(*i.source))]);
                    }
                    fid = Some(f);
                }
                (id, name)
            }
        };
        let mut iid = None;
        if a["place"].as_bool() != Some(false) {
            if v.would_cycle(&parent, &cid) {
                return Err("a component cannot contain itself".into());
            }
            let i = new_instance(s, v, &parent, &cid, a["name"].as_str().unwrap_or(&cname), at, rot, &mut taken);
            iid = Some(i[0].0.clone());
            sets.extend(i);
        }
        Ok((sets, (cid, iid, fid)))
    })?;
    if let (Some(f), Some(t)) = (&fid, tx) {
        if let Some(s) = snap.result(&cid)?.status.iter().find(|s| s.id == *f && s.state == "error") {
            let m = s.messages.join("; ");
            c.e.rollback(&d, c.by(), &t);
            return Err(m);
        }
    }
    let cm = &snap.view.comps[&cid];
    let mut o = json!({"component": cid, "name": cm.name});
    if let Some(i) = iid {
        o["instance"] = json!(i);
    }
    let bodies = &snap.result(&cid)?.state.bodies;
    if !bodies.is_empty() {
        o["bodies"] = Value::Array(bodies.iter().map(|b| body_info(cm, b)).collect());
    }
    Ok(o.into())
}

fn component_edit(c: &Cx, a: &Value) -> R<Reply> {
    let d = c.doc(a)?;
    let id = comp_id(&d.snap().view, a)?;
    c.may_edit(&d, &id)?;
    c.e.edit(&d, "edit component", c.by(), |_, v| {
        let mut sets = vec![];
        if a["delete"].as_bool() == Some(true) {
            if id == ROOT {
                return Err("the root component cannot be deleted".into());
            }
            sets.push(set(&id, "_del", json!(true)));
            for cm in v.comps.values() {
                let gone: Vec<&str> = cm.instances.iter().filter(|i| i.comp == id || cm.id == id).map(|i| i.id.as_str()).collect();
                gone.iter().for_each(|i| sets.push(set(i, "_del", json!(true))));
                for j in &cm.joints {
                    let on = |k: &str| j.p.get(k).and_then(|s| s["on"].as_str()).map(|s| s.split('/').next().unwrap_or("").to_string()).unwrap_or_default();
                    if cm.id == id || gone.contains(&on("a").as_str()) || gone.contains(&on("b").as_str()) {
                        sets.push(set(&j.id, "_del", json!(true)));
                    }
                }
            }
            v.comps[&id].features.iter().for_each(|f| sets.push(set(&f.id, "_del", json!(true))));
            return Ok((sets, ()));
        }
        for k in ["name", "color", "material", "note"] {
            if let Some(x) = a[k].as_str() {
                if k == "color" && !x.is_empty() && crate::render::parse_color(x).is_none() {
                    return Err("a colour looks like #4a90d9".into());
                }
                sets.push(set(&id, k, json!(x)));
            }
        }
        // the colour of the part shows on all its bodies: colours given to single bodies earlier give way (decisions/0066)
        if a["color"].is_string() {
            for (b, m) in &v.comps[&id].bodies {
                let given = a["bodies"].get(b).is_some_and(|x| x.get("color").is_some());
                if !given && m.get("color").is_some_and(|c| !c.is_null()) {
                    let mut m = m.clone();
                    if let Some(o) = m.as_object_mut() {
                        o.remove("color");
                    }
                    sets.push(set(&id, &format!("b.{b}"), m));
                }
            }
        }
        if let Some(m) = a["bodies"].as_object() {
            for (b, ch) in m {
                let mut cur = v.comps[&id].bodies.get(b).cloned().unwrap_or_else(|| json!({}));
                for (k, x) in ch.as_object().ok_or("'bodies' maps body ids to {name, color, hidden}")? {
                    if !["name", "color", "hidden"].contains(&k.as_str()) {
                        return Err(format!("a body has no '{k}' (name, color, hidden)"));
                    }
                    cur[k] = x.clone();
                }
                sets.push(set(&id, &format!("b.{b}"), cur));
            }
        }
        Ok((sets, ()))
    })?;
    let s = d.snap();
    if !s.view.comps.contains_key(&id) {
        return Ok(json!({"deleted": id}).into());
    }
    Ok(docs::overview(&s, &d, false, Some(&id))["components"][0].clone().into())
}

fn component_claim(c: &Cx, a: &Value) -> R<Reply> {
    let d = c.doc(a)?;
    let s = d.snap();
    let id = comp_id(&s.view, a)?;
    let mut m = d.claims.lock();
    if a["release"].as_bool() == Some(true) {
        if m.get(&id).is_some_and(|x| x.0 != c.by() && c.e.agents.lock().contains_key(&x.0)) && a["force"].as_bool() != Some(true) {
            return Err(format!("it belongs to '{}'", m[&id].0));
        }
        m.remove(&id);
    } else {
        if let Some((w, n)) = m.get(&id) {
            if w != c.by() && c.e.agents.lock().contains_key(w) {
                return Err(format!("already claimed by '{w}'{}", if n.is_empty() { String::new() } else { format!(": {n}") }));
            }
        }
        m.insert(id.clone(), (c.by().to_string(), a["note"].as_str().unwrap_or("").to_string()));
    }
    let l: Value = m.iter().map(|(k, (w, n))| json!({"component": k, "name": s.view.comps.get(k).map(|c| &c.name), "by": w, "note": n})).collect();
    drop(m);
    c.e.emit(crate::engine::Event::Doc(d.id.clone()));
    Ok(json!({"claims": l}).into())
}

fn instance_add(c: &Cx, a: &Value) -> R<Reply> {
    let d = c.doc(a)?;
    let s0 = d.snap();
    let (at, rot) = (vec_arg(&s0, &a["at"], "at")?.unwrap_or_default(), vec_arg(&s0, &a["rot"], "rot")?.unwrap_or_default());
    let ids = c
        .e
        .edit(&d, "add instance", c.by(), |s, v| {
            let parent = root_or(v, a["parent"].as_str().unwrap_or(""))?;
            let comp = v.comp(a["component"].as_str().unwrap_or(""))?;
            if v.would_cycle(&parent, &comp.id) {
                return Err(format!("'{}' cannot be placed inside itself", comp.name));
            }
            let (mut sets, mut ids, mut taken) = (vec![], vec![], vec![]);
            let places: Vec<([f64; 3], [f64; 3])> = match a["places"].as_array() {
                Some(l) => l.iter().map(|p| Ok((vec_arg(&s0, &p["at"], "at")?.unwrap_or_default(), vec_arg(&s0, &p["rot"], "rot")?.unwrap_or_default()))).collect::<R<_>>()?,
                None => vec![(at, rot)],
            };
            let mut pos = v.comps[&parent].instances.last().map_or(String::new(), |i| i.pos.clone());
            for (at, rot) in places {
                let mut i = new_instance(s, v, &parent, &comp.id, a["name"].as_str().unwrap_or(&comp.name), at, rot, &mut taken);
                pos = between(&pos, None);
                i.last_mut().unwrap().2 = json!(pos);
                if a["fixed"].as_bool() == Some(true) {
                    i.push(set(&i[0].0.clone(), "fixed", json!(true)));
                }
                ids.push(i[0].0.clone());
                sets.extend(i);
            }
            Ok((sets, ids))
        })?
        .0;
    Ok(json!({"instances": ids}).into())
}

/// Where the ray comes closest to the plane through `p` with normal `n`; None when it runs along the plane.
fn ray_plane(o: DVec3, d: DVec3, p: DVec3, n: DVec3) -> Option<DVec3> {
    let k = d.dot(n);
    (k.abs() > 1e-6).then(|| o + d * ((p - o).dot(n) / k))
}
/// Position along the line p + t u that comes closest to the ray.
fn ray_line(o: DVec3, d: DVec3, p: DVec3, u: DVec3) -> f64 {
    let (w, b) = (p - o, u.dot(d));
    let den = 1.0 - b * b;
    if den < 0.005 { 0.0 } else { (b * w.dot(d) - w.dot(u)) / den }
}

/// A short open chain can use as many independent screen directions as the
/// pointer can specify. Do not divide a pull between redundant axes or move
/// a degree of freedom which the camera can't see.
fn drag_open_chain(
    s: &Snap, pl: &asm::Placed, asm_id: &str, instance: &str, local: DVec3,
    path: &[(usize, f64)], axes: &[(&crate::doc::Joint, asm::Axis)],
    target: Option<DVec3>, ray: Option<(DVec3, DVec3)>,
) -> Option<(asm::Placed, BTreeMap<String, Map<String, Value>>)> {
    let ids: Vec<_> = path.iter().filter_map(|(k, sign)| {
        let (j, x) = &axes[*k];
        (!j.p.get("locked").is_some_and(|v| v == &json!(true))
            && !x.free.is_empty() && follows(&s.view, j).is_none()).then_some((j.id.as_str(), *sign))
    }).collect();
    if ids.is_empty() { return None; }
    if ids.len() == 1 {
        let (j, x) = axes.iter().find(|(j, _)| j.id == ids[0].0)?;
        // A cylindrical pair has its own global geometric inverse: axial
        // travel and rotation are inferred separately, even at their stops.
        // Never replace that solution with a smaller mixed cursor residual.
        if x.free.len() < 2 || j.ty == "cylindrical" { return None; }
    }
    let project = |v: DVec3| ray.map_or(v, |(_, n)| v - n * n.dot(v));
    let aim = target.or_else(|| ray.map(|(o, _)| o))?;
    let loc = |p: &asm::Placed| p.xf.get(instance).map(|xf| xf.pt(local));
    let pull = project(aim - loc(pl)?).try_normalize();
    // In a larger chain, a pull that lines up with a visible cylindrical
    // slide can use other collinear travel, but not an unrelated axis or
    // rotation to reduce the remaining error after hitting a stop.
    let cylinder_axis = pull.and_then(|pull| axes.iter().find_map(|(j, x)| {
        if j.ty != "cylindrical" || !ids.iter().any(|(id, _)| *id == j.id) { return None; }
        let p = project(x.frame.z);
        (p.length() >= 0.07 && p.normalize().cross(pull).length() < 0.003).then_some(x.frame.z)
    }));
    let mut placed = pl.clone();
    let mut view = s.view.clone();
    let mut updates: BTreeMap<String, Map<String, Value>> = BTreeMap::new();
    for _ in 0..10 {
        let p = loc(&placed)?;
        let error = project(aim - p);
        if error.length_squared() < 1e-12 { break; }
        let mut basis: Vec<DVec3> = vec![];
        let mut columns = vec![];
        for (jid, sign) in &ids {
            let j = view.comps[asm_id].joints.iter().find(|j| &j.id == jid)?;
            let Ok(x) = asm::joint_axis(&view, &s.results, &placed, asm_id, j) else { continue };
            for &key in x.free {
                let f = x.frame;
                let axis = match key {
                    "x" => f.x, "y" => f.y, "z" => f.z,
                    "rot" => f.z.cross(p - x.motion_origin) * (std::f64::consts::PI / 180.0),
                    _ => continue,
                } * *sign;
                if cylinder_axis.is_some_and(|z| key == "rot" || axis.cross(z).length() > 0.003) { continue; }
                let col = project(axis);
                let size = col.length();
                // Edge-on / end-on ambiguity: no inferable depth from x/y pixels.
                if size < 1e-8 || size < 0.07 * axis.length() { continue; }
                let unit = col / size;
                let mut u = unit;
                for b in &basis { u -= *b * u.dot(*b); }
                if u.length() < 0.08 { continue; }
                let at = x.values.get(key).copied().unwrap_or(0.0);
                let (lo, hi) = j.p.get("limits").and_then(|v| v.get(key)).and_then(Value::as_array).filter(|l| l.len() == 2).map_or(
                    (f64::NEG_INFINITY, f64::INFINITY), |v| {
                        let a = s.scope.num(&v[0]).ok().unwrap_or(f64::NEG_INFINITY);
                        let b = s.scope.num(&v[1]).ok().unwrap_or(f64::INFINITY);
                        (a.min(b), a.max(b))
                    }
                );
                let ask = error.dot(u);
                // A saturated near joint gives way to another independent
                // joint or to a farther collinear joint that still has travel.
                if lo == hi || (at <= lo + 1e-7 && ask < 0.0) || (at >= hi - 1e-7 && ask > 0.0) { continue; }
                basis.push(u.normalize());
                columns.push((jid, key, at, lo, hi, unit, size));
            }
        }
        if columns.is_empty() { break; }
        let dot = columns.iter().fold(DMat3::IDENTITY * 1e-9, |a, c| {
            let u = c.5;
            a + DMat3::from_cols(u * u.x, u * u.y, u * u.z)
        }).inverse() * error;
        let mut accepted = None;
        for scale in [1.0, 0.5, 0.25, 0.125] {
            let muts: Vec<_> = columns.iter().filter_map(|&(id, key, at, lo, hi, u, size)| {
                let t = (dot.dot(u) / size).clamp(if key == "rot" { -45.0 } else { -1e5 }, if key == "rot" { 45.0 } else { 1e5 });
                let next = (at + t * scale).clamp(lo, hi);
                ((next - at).abs() > 1e-7).then_some((id, key, next))
            }).collect();
            if muts.is_empty() { break; }
            let mut next = view.clone();
            for (id, key, value) in &muts {
                next.comps.get_mut(asm_id)?.joints.iter_mut().find(|j| &j.id == *id)?.p.insert(key.to_string(), json!(value));
            }
            let p = asm::place(&next, &s.results, asm_id);
            if p.problems != pl.problems || project(aim - loc(&p)?).length_squared() >= error.length_squared() - 1e-10 { continue; }
            accepted = Some((next, p, muts));
            break;
        }
        let Some((next, p, muts)) = accepted else { break };
        view = next;
        placed = p;
        for (id, k, v) in muts { updates.entry(id.to_string()).or_default().insert(k.to_string(), json!(v)); }
    }
    (!updates.is_empty()).then_some((placed, updates))
}

fn instance_drag(c: &Cx, a: &Value) -> R<Reply> {
    let d = c.doc(a)?;
    let s = d.snap();
    if a["revision"].as_u64().is_some_and(|r| r != s.rev) {
        return Err("the assembly changed during the drag; grab the part again".into());
    }
    let i = s.view.instance(a["instance"].as_str().unwrap_or(""))?;
    if i.fixed { return Err(format!("'{}' is fixed", i.name)); }
    let from = DVec3::from(vec_arg(&s, &a["from"], "from")?.ok_or("'from': the grabbed point [x,y,z]")?);
    let target = vec_arg(&s, &a["to"], "to")?.map(DVec3::from);
    let ray = if target.is_none() {
        let o = vec_arg(&s, &a["ray"]["o"], "ray.o")?.map(DVec3::from).ok_or("say where to pull: 'to' [x,y,z] or the pointer 'ray' {o, d}")?;
        let n = vec_arg(&s, &a["ray"]["d"], "ray.d")?.map(DVec3::from).and_then(|u| u.try_normalize()).ok_or("ray.d must be a non-zero direction")?;
        Some((o, n))
    } else { None };
    let label = a["label"].as_str().map(String::from).unwrap_or_else(|| format!("drag {}", i.name));
    let pl = s.placed.get(&i.parent).ok_or("the assembly is not computed yet")?;
    let comp = &s.view.comps[&i.parent];
    let axes: Vec<_> = comp.joints.iter().filter(|j| !asm::COUPLINGS.contains(&j.ty.as_str()))
        .filter_map(|j| asm::joint_axis(&s.view, &s.results, pl, &i.parent, j).ok().map(|x| (j, x))).collect();
    // Walk the same grounded spanning tree as the assembly solver. A grab on
    // a rigidly attached tip should find the hinge or slide further upstream.
    let mut parent = std::collections::BTreeMap::new();
    let mut seen: std::collections::HashSet<Option<&str>> = std::iter::once(None)
        .chain(comp.instances.iter().filter(|j| j.fixed).map(|j| Some(j.id.as_str()))).collect();
    let mut queue: std::collections::VecDeque<_> = std::iter::once(None)
        .chain(comp.instances.iter().filter(|j| j.fixed).map(|j| Some(j.id.as_str()))).collect();
    loop {
        while let Some(prev) = queue.pop_front() {
            for (k, (_, x)) in axes.iter().enumerate() {
                let (next, sign) = if x.a.as_deref() == prev { (x.b.as_deref(), 1.) } else if x.b.as_deref() == prev { (x.a.as_deref(), -1.) } else { continue };
                if seen.insert(next) {
                    parent.insert(next, (prev, k, sign));
                    queue.push_back(next);
                }
            }
        }
        let Some(root) = comp.instances.iter().map(|j| Some(j.id.as_str())).find(|j| !seen.contains(j)) else { break };
        seen.insert(root);
        queue.push_back(root);
    }

    let mut node = Some(i.id.as_str());
    let mut path = vec![];
    while let Some((prev, k, sign)) = parent.get(&node) {
        path.push((*k, *sign));
        node = *prev;
    }
    let before = pl.xf.get(&i.id).copied().unwrap_or_else(|| asm::instance_xf(i));
    let local = before.inv().pt(from);
    let score = |p: DVec3| target.map_or_else(|| {
        let (o, n) = ray.unwrap();
        (p - o).cross(n).length_squared()
    }, |t| (p - t).length_squared());
    let base_score = score(from);
    let mut trial = s.view.clone();
    let mut chosen = None;
    let mut driven = None;
    let mut values = Map::new();
    let mut sets = vec![];

    for &(k, sign) in &path {
        let (j, x) = &axes[k];
        if j.p.get("locked").and_then(Value::as_bool) == Some(true) || follows(&s.view, j).is_some() { continue; }
        let f = x.frame;
        let has = |k: &str| x.free.contains(&k);
        let across = target.or_else(|| ray.filter(|(_, n)| n.dot(f.z).abs() >= 0.15).and_then(|(o, n)| ray_plane(o, n, from, f.z)));
        let mut next = Map::new();
        let change = |m: &mut Map<String, Value>, k: &str, delta: f64| {
            let from = x.values.get(k).copied().unwrap_or(0.0);
            let mut to = from + sign * delta;
            if let Some(l) = j.p.get("limits").and_then(|l| l.get(k)).and_then(Value::as_array).filter(|l| l.len() == 2) {
                let scope = s.view.scope();
                let lo = scope.num(&l[0]).ok().unwrap_or(f64::NEG_INFINITY);
                let hi = scope.num(&l[1]).ok().unwrap_or(f64::INFINITY);
                to = to.clamp(lo.min(hi), hi.max(lo));
            }
            if (to - from).abs() > 1e-7 { m.insert(k.into(), json!(to)); }
        };
        let mut around = from;
        if has("rot") {
            let flat = |p: DVec3| { let u = p - x.motion_origin; u - f.z * u.dot(f.z) };
            let u = flat(from);
            let cylinder = ray.filter(|_| has("z")).and_then(|(o, n)| {
                let w = n.cross(f.z).try_normalize()?;
                if u.length_squared() < 1e-12 { return None; }
                // Compare perpendicular to both the sight ray and the slide
                // axis: a slide cannot change this screen coordinate. Choose
                // the nearer of the two rotations tracing the cylinder.
                let a = w.dot(u);
                let b = w.dot(f.z.cross(u));
                let c = w.dot(o - x.motion_origin);
                let radius = a.hypot(b);
                if radius < 1e-6 { return None; }
                let phase = b.atan2(a);
                let g = (c / radius).clamp(-1., 1.).acos();
                let wrap = |q: f64| (q + std::f64::consts::PI).rem_euclid(std::f64::consts::TAU) - std::f64::consts::PI;
                let (p, q) = (wrap(phase + g), wrap(phase - g));
                Some(if p.abs() < q.abs() { p.to_degrees() } else { q.to_degrees() })
            });
            let delta = cylinder.or_else(|| if let Some(p) = across {
                let w = flat(p);
                (u.length() > 1e-6 && w.length() > 1e-6).then(|| f.z.dot(u.cross(w)).atan2(u.dot(w)).to_degrees())
            } else {
                // In an edge-on view use the projected tangent, not an
                // unstable intersection with the nearly parallel plane.
                let (o, n) = ray.unwrap();
                let radius = u.length();
                (radius > 1e-6).then(|| (ray_line(o, n, from, f.z.cross(u) / radius) / radius).clamp(-1., 1.).asin().to_degrees())
            });
            if let Some(g) = delta {
                change(&mut next, "rot", g);
                // Compute axial intent against the requested rotation, not
                // the one clipped at its limit. Otherwise a blocked angular
                // move incorrectly translates the part to chase the cursor.
                around = Xf::rotate(x.motion_origin, f.z, g).pt(from);
            }
        }
        if has("z") {
            let t = target.map_or_else(|| { let (o, n) = ray.unwrap(); ray_line(o, n, around, f.z) }, |p| (p - from).dot(f.z));
            change(&mut next, "z", t);
        }
        if let Some(p) = across {
            for (k, u) in [("x", f.x), ("y", f.y)] {
                if has(k) { change(&mut next, k, (p - from).dot(u)); }
            }
        }
        if next.is_empty() { continue; }
        let cm = trial.comps.get_mut(&i.parent).unwrap();
        let j2 = cm.joints.iter_mut().find(|q| q.id == j.id).unwrap();
        let original = j2.p.clone();
        j2.p.extend(next.clone());
        // Hold the driven coordinate while solving a loop, as joint_edit
        // does. The lock is only in the working copy, not a document edit.
        j2.p.insert("locked".into(), json!(true));
        let p = asm::place(&trial, &s.results, &i.parent);
        trial.comps.get_mut(&i.parent).unwrap().joints.iter_mut().find(|q| q.id == j.id).unwrap().p = original;
        let solved = p.xf.get(&i.id).map(|t| t.pt(local)).unwrap_or(from);
        if p.problems.iter().any(|(id, msg)| pl.problems.get(id) != Some(msg)) || score(solved) >= base_score - 1e-9 { continue; }
        driven = Some(j.name.as_str());
        values = next;
        sets = values.iter().map(|(k, v)| set(&j.id, &format!("p.{k}"), v.clone())).collect();
        // Keep dependent values in the same history entry. Commit never
        // records any temporary lock or calls joint_edit a second time.
        for (jid, vars) in &p.values {
            if jid != &j.id {
                sets.extend(vars.iter().map(|(k, v)| set(jid, &format!("p.{k}"), json!(v))));
            }
        }
        chosen = Some(p);
        break;
    }
    let mut all_values = None;
    // Keep the validated single-drive solver for closed loops and couplings.
    // The open-chain solve cannot add constraints or move another branch.
    if parent.len() == axes.len() && axes.len() == comp.joints.len() {
        if let Some((p, changes)) = drag_open_chain(&s, pl, &i.parent, &i.id, local, &path, &axes, target, ray) {
            let moved_score = |p: &asm::Placed| p.xf.get(&i.id).map_or(base_score, |t| score(t.pt(local)));
            if moved_score(&p) < chosen.as_ref().map_or(base_score, moved_score) - 1e-9 {
                sets = changes.iter().flat_map(|(id, vals)| vals.iter().map(move |(k, v)| set(id, &format!("p.{k}"), v.clone()))).collect();
                all_values = Some(changes);
                chosen = Some(p);
                driven = None;
            }
        }
    }
    let mut free = false;
    if chosen.is_none() && node.is_some_and(|id| pl.loose.iter().any(|r| r == id)) && driven.is_none() && (axes.is_empty() || parent.get(&Some(i.id.as_str())).is_none()) {
        // A loose root can still be placed in the view plane. Its attached
        // instances follow it through the ordinary assembly solver.
        let root = node.unwrap();
        let t = target.unwrap_or_else(|| { let (o, n) = ray.unwrap(); ray_plane(o, n, from, n).unwrap_or(from) });
        let shift = t - from;
        if shift.length_squared() > 1e-12 {
            let r = trial.comps.get_mut(&i.parent).unwrap().instances.iter_mut().find(|j| j.id == root).unwrap();
            (r.at, r.rot) = asm::xf_euler(&Xf::translate(shift).mul(pl.xf.get(root).unwrap_or(&asm::instance_xf(r))));
            sets = vec![set(root, "at", json!(r.at)), set(root, "rot", json!(r.rot))];
            chosen = Some(asm::place(&trial, &s.results, &i.parent));
            free = true;
        }
    }

    let preview = a["preview"] == true;
    let mut committed_revision = s.rev;
    let placed = if let Some(p) = chosen {
        if preview {
            // Use the ordinary unlocked solve of exactly the fields to be
            // persisted, not the temporary locked pose used to plan a loop.
            let mut final_view = s.view.clone();
            let cm = final_view.comps.get_mut(&i.parent).ok_or("no such assembly")?;
            for (id, k, v) in &sets {
                if let Some(key) = k.strip_prefix("p.") {
                    if let Some(j) = cm.joints.iter_mut().find(|j| &j.id == id) { j.p.insert(key.to_string(), v.clone()); }
                } else if let Some(x) = cm.instances.iter_mut().find(|x| &x.id == id) {
                    if let Ok(q) = serde_json::from_value(v.clone()) {
                        match k.as_str() { "at" => x.at = q, "rot" => x.rot = q, _ => {} }
                    }
                }
            }
            asm::place(&final_view, &s.results, &i.parent)
        } else {
            let (_, snap, _) = c.e.edit_separate(&d, &label, c.by(), |_, v| {
                let current = v.comps.get(&i.parent).ok_or("the assembly changed during the drag; grab the part again")?;
                if current.joints != comp.joints || current.instances != comp.instances || d.snap().rev != s.rev {
                    return Err("the assembly changed during the drag; grab the part again".into());
                }
                Ok((sets, ()))
            })?;
            committed_revision = snap.rev;
            snap.placed.get(&i.parent).map(|p| p.as_ref().clone()).unwrap_or(p)
        }
    } else { pl.as_ref().clone() };
    let at = placed.xf.get(&i.id).map(|x| x.pt(local)).unwrap_or(from);
    let mut out = json!({"at": at.to_array(), "revision": s.rev, "committed_revision": committed_revision});
    if let Some(joints) = all_values { out["joints"] = json!(joints); }
    if let Some(name) = driven { out["joint"] = json!(name); out["values"] = json!(values); }
    if free { out["moved"] = json!("free"); }
    if preview { out["poses"] = json!(placed.xf); }
    Ok(out.into())
}

fn instance_edit(c: &Cx, a: &Value) -> R<Reply> {
    let d = c.doc(a)?;
    let s0 = d.snap();
    let i = s0.view.instance(a["instance"].as_str().unwrap_or(""))?.clone();
    let (at, rot, by) = (vec_arg(&s0, &a["at"], "at")?, vec_arg(&s0, &a["rot"], "rot")?, vec_arg(&s0, &a["move"], "move")?);
    let pl = s0.placed.get(&i.parent).and_then(|p| p.xf.get(&i.id)).map_or((i.at, i.rot), asm::xf_euler);
    let (_, snap, _) = c.e.edit(&d, a["label"].as_str().unwrap_or(&format!("edit {}", i.name)), c.by(), |_, v| {
        let mut sets = vec![];
        if a["delete"].as_bool() == Some(true) {
            sets.push(set(&i.id, "_del", json!(true)));
            for j in &v.comps[&i.parent].joints {
                if ["a", "b"].iter().any(|k| j.p.get(*k).and_then(|s| s["on"].as_str()).is_some_and(|s| s.split('/').next() == Some(i.id.as_str()))) {
                    sets.push(set(&j.id, "_del", json!(true)));
                }
            }
            return Ok((sets, ()));
        }
        if at.is_some() || by.is_some() {
            let mut p = at.unwrap_or(pl.0);
            if let Some(b) = by {
                (0..3).for_each(|k| p[k] += b[k]);
            }
            sets.push(set(&i.id, "at", json!(p)));
            if rot.is_none() {
                sets.push(set(&i.id, "rot", json!(pl.1)));
            }
        }
        if let Some(r) = rot {
            sets.push(set(&i.id, "rot", json!(r)));
            if at.is_none() && by.is_none() {
                sets.push(set(&i.id, "at", json!(pl.0)));
            }
        }
        for k in ["fixed", "hidden"] {
            if let Some(x) = a[k].as_bool() {
                sets.push(set(&i.id, k, json!(x)));
            }
        }
        if let Some(n) = a["name"].as_str() {
            sets.push(set(&i.id, "name", json!(n)));
        }
        if let Some(n) = a["component"].as_str() {
            let cid = v.comp(n)?.id.clone();
            if v.would_cycle(&i.parent, &cid) {
                return Err("a component cannot contain itself".into());
            }
            sets.push(set(&i.id, "component", json!(cid)));
        }
        Ok((sets, ()))
    })?;
    let mut o = docs::overview(&snap, &d, false, Some(&i.parent))["components"][0].clone();
    let mine = o["instances"].as_array().and_then(|l| l.iter().find(|x| x["id"] == i.id.as_str())).cloned().unwrap_or(json!({"deleted": i.name}));
    let tied = (at.is_some() || rot.is_some() || by.is_some()) && snap.view.comps[&i.parent].joints.iter().any(|j| ["a", "b"].iter().any(|k| j.p.get(*k).and_then(|s| s["on"].as_str()) == Some(i.id.as_str())));
    o = json!({"instance": mine});
    if tied {
        o["note"] = json!("this instance is held by a joint, which decides its final position");
    }
    Ok(o.into())
}

fn joint_side(v: &View, asm: &str, s: &Value) -> R<Value> {
    if s.is_null() {
        return Err("a joint needs both sides 'a' and 'b': {\"on\": instance, \"ref\": face, edge, point or plane}".into());
    }
    let on = s["on"].as_str().unwrap_or("");
    let mut ids = vec![];
    let mut cur = asm.to_string();
    for p in on.split('/').filter(|p| !p.is_empty()) {
        let i = v.comps[&cur].instances.iter().find(|i| i.id == p || i.name.eq_ignore_ascii_case(p)).ok_or_else(|| {
            format!("no instance '{p}' in '{}'. Instances: {}", v.comps[&cur].name, v.comps[&cur].instances.iter().map(|i| format!("{} ({})", i.name, i.id)).collect::<Vec<_>>().join(", "))
        })?;
        ids.push(i.id.clone());
        cur = i.comp.clone();
    }
    let mut o = json!({"ref": if s["ref"].is_null() { json!("origin") } else { s["ref"].clone() }});
    if !ids.is_empty() {
        o["on"] = json!(ids.join("/"));
    }
    Ok(o)
}

const JOINT_KEYS: [&str; 11] = ["offset", "angle", "flip", "rot", "x", "y", "z", "rx", "ry", "limits", "locked"];

fn joint_result(snap: &Snap, asm_id: &str, id: &str) -> Value {
    let cm = &snap.view.comps[asm_id];
    let pl = &snap.placed[asm_id];
    let j = cm.joints.iter().find(|j| j.id == id);
    let mut o = json!({"id": id, "name": j.map(|j| &j.name), "type": j.map(|j| &j.ty), "free": j.map(|j| asm::freedoms(&j.ty))});
    if let Some(p) = pl.problems.get(id) {
        o["problem"] = json!(p);
    }
    o["instances"] = cm.instances.iter().filter_map(|i| pl.xf.get(&i.id).map(|x| { let (a, r) = asm::xf_euler(x); json!({"id": i.id, "name": i.name, "at": a.map(r4), "rot": r.map(r4)}) })).collect();
    if !pl.loose.is_empty() {
        o["not_tied_to_anything_fixed"] = json!(pl.loose);
    }
    o
}

/// Values that a closed loop of joints forced are written back, so that everybody sees them.
fn settle(c: &Cx, d: &std::sync::Arc<Doc>, asm_id: &str) -> std::sync::Arc<Snap> {
    let s = d.snap();
    let Some(p) = s.placed.get(asm_id).filter(|p| !p.values.is_empty() && p.problems.is_empty()) else { return s };
    let sets: Sets = p.values.iter().flat_map(|(j, m)| m.iter().map(move |(k, v)| set(j, &format!("p.{k}"), json!(v)))).collect();
    c.e.edit(d, "joints follow", c.by(), |_, _| Ok((sets, ()))).map_or(s, |r| r.1)
}

/// A coupling makes one joint follow another: gears, belts, racks and screws.
fn coupling_add(c: &Cx, a: &Value, ty: &str) -> R<Reply> {
    let d = c.doc(a)?;
    let ((id, asm_id), snap, tx) = c.e.edit(&d, &format!("{ty} coupling"), c.by(), |s, v| {
        let asm_id = root_or(v, a["assembly"].as_str().unwrap_or(""))?;
        let cm = &v.comps[&asm_id];
        let find = |k: &str| -> R<&crate::doc::Joint> {
            let r = a[k].as_str().ok_or_else(|| format!("a coupling needs '{k}': the {} joint", if k == "a" { "driving" } else { "driven" }))?;
            cm.joints.iter().filter(|j| !asm::COUPLINGS.contains(&j.ty.as_str())).find(|j| j.id == r || j.name.eq_ignore_ascii_case(r)).ok_or_else(|| {
                format!("no joint '{r}' in '{}'. Joints: {}", cm.name, cm.joints.iter().filter(|j| !asm::COUPLINGS.contains(&j.ty.as_str())).map(|j| format!("{} ({}, {})", j.name, j.id, j.ty)).collect::<Vec<_>>().join(", "))
            })
        };
        let (ja, jb) = (find("a")?, find("b")?);
        let id = s.new_id("j", &[]);
        let names: Vec<&str> = cm.joints.iter().map(|j| j.name.as_str()).collect();
        let name = free_name(a["name"].as_str().unwrap_or(&format!("{}{} coupling", ty[..1].to_uppercase(), &ty[1..])), &names);
        let mut sets = vec![set(&id, "kind", json!("joint")), set(&id, "parent", json!(asm_id)), set(&id, "type", json!(ty)), set(&id, "name", json!(name)), set(&id, "pos", json!(between(cm.joints.last().map_or("", |j| &j.pos), None))), set(&id, "p.a", json!(ja.id)), set(&id, "p.b", json!(jb.id))];
        for k in ["ratio", "teeth", "d", "lead", "reverse", "fa", "fb", "offset"] {
            if !a[k].is_null() {
                sets.push(set(&id, &format!("p.{k}"), a[k].clone()));
            }
        }
        // nothing jumps: the driven joint keeps where it is now
        if a["offset"].is_null() {
            let sc = v.scope();
            let mut p = serde_json::Map::new();
            for k in ["ratio", "teeth", "d", "lead", "reverse"] {
                if !a[k].is_null() {
                    p.insert(k.into(), a[k].clone());
                }
            }
            let k = asm::coupling_factor(ty, &p, &sc)?;
            let val = |j: &crate::doc::Joint, f: &str| j.p.get(f).filter(|x| !x.is_null()).map_or(Ok(0.0), |x| sc.num(x));
            let fa = a["fa"].as_str().unwrap_or("rot");
            let fb = a["fb"].as_str().unwrap_or(if matches!(ty, "gear" | "belt") { "rot" } else { asm::freedoms(&jb.ty).iter().copied().find(|f| matches!(*f, "z" | "x" | "y")).unwrap_or("z") });
            let off = val(jb, fb)? - k * val(ja, fa)?;
            if off.abs() > 1e-9 {
                sets.push(set(&id, "p.offset", json!((off * 1e6).round() / 1e6)));
            }
        }
        Ok((sets, (id, asm_id)))
    })?;
    if let Some(p) = snap.placed.get(&asm_id).and_then(|p| p.problems.get(&id)).cloned() {
        if let Some(t) = tx {
            c.e.rollback(&d, c.by(), &t);
        }
        return Err(format!("the coupling was not added: {p}"));
    }
    let snap = settle(c, &d, &asm_id);
    Ok(joint_result(&snap, &asm_id, &id).into())
}

/// The coupling that moves this joint, if any.
fn follows<'a>(v: &'a View, j: &crate::doc::Joint) -> Option<&'a crate::doc::Joint> {
    v.comps.get(&j.parent)?.joints.iter().find(|c| asm::COUPLINGS.contains(&c.ty.as_str()) && c.p.get("b").and_then(|x| x.as_str()) == Some(j.id.as_str()))
}

fn validate_joint_limits(limits: &Value, ty: &str, scope: &crate::expr::Scope) -> R<()> {
    if limits.is_null() { return Ok(()); }
    let keys = limits.as_object().ok_or("motion limits must be an object with [minimum, maximum] pairs")?;
    for (k, pair) in keys {
        if !asm::freedoms(ty).contains(&k.as_str()) { return Err(format!("a {ty} joint has no '{k}' motion to limit")); }
        let p = pair.as_array().filter(|l| l.len() == 2).ok_or_else(|| format!("{k}: a motion limit is [minimum, maximum]; use null for no limit"))?;
        let read = |q: &Value| if q.is_null() { Ok(None) } else { scope.num(q).and_then(|v| if v.is_finite() { Ok(Some(v)) } else { Err("the limit must be finite".into()) }) };
        if let (Some(lo), Some(hi)) = (read(&p[0])?, read(&p[1])?) {
            if lo > hi { return Err("The minimum motion limit must not exceed the maximum.".into()); }
        }
    }
    Ok(())
}

fn joint_add(c: &Cx, a: &Value) -> R<Reply> {
    let d = c.doc(a)?;
    let ty = a["type"].as_str().unwrap_or("rigid");
    if asm::COUPLINGS.contains(&ty) {
        return coupling_add(c, a, ty);
    }
    if !asm::JOINT_TYPES.contains(&ty) {
        return Err(format!("unknown joint type '{ty}' ({}; couplings between two joints: {})", asm::JOINT_TYPES.join(", "), asm::COUPLINGS.join(", ")));
    }
    let ((id, asm_id), snap, tx) = c.e.edit(&d, &format!("{ty} joint"), c.by(), |s, v| {
        validate_joint_limits(&a["limits"], ty, &v.scope())?;
        let asm_id = root_or(v, a["assembly"].as_str().unwrap_or(""))?;
        let (x, y) = (joint_side(v, &asm_id, &a["a"])?, joint_side(v, &asm_id, &a["b"])?);
        let id = s.new_id("j", &[]);
        let cm = &v.comps[&asm_id];
        let names: Vec<&str> = cm.joints.iter().map(|j| j.name.as_str()).collect();
        let name = free_name(a["name"].as_str().unwrap_or(&format!("{}{} joint", ty[..1].to_uppercase(), &ty[1..])), &names);
        let mut sets = vec![set(&id, "kind", json!("joint")), set(&id, "parent", json!(asm_id)), set(&id, "type", json!(ty)), set(&id, "name", json!(name)), set(&id, "pos", json!(between(cm.joints.last().map_or("", |j| &j.pos), None))), set(&id, "p.a", x), set(&id, "p.b", y)];
        for k in JOINT_KEYS {
            if !a[k].is_null() {
                sets.push(set(&id, &format!("p.{k}"), a[k].clone()));
            }
        }
        Ok((sets, (id, asm_id)))
    })?;
    if let Some(p) = snap.placed.get(&asm_id).and_then(|p| p.problems.get(&id)).cloned() {
        if !p.starts_with("the loop") {
            if let Some(t) = tx {
                c.e.rollback(&d, c.by(), &t);
            }
            return Err(format!("the joint was not added: {p}"));
        }
    }
    let snap = settle(c, &d, &asm_id);
    Ok(joint_result(&snap, &asm_id, &id).into())
}

/// What a coupling of each type is sized by; ratio, reverse, fa, fb and offset belong to all of them.
fn coupling_sizes(ty: &str) -> &'static [&'static str] {
    match ty {
        "gear" => &["teeth"],
        "belt" | "rack" => &["d"],
        "screw" => &["lead"],
        _ => &[],
    }
}

/// Checks a change of a coupling as a whole before anything is written: the fields that this type has, their kinds,
/// and that the new settings give a finite, non-zero motion. Returns the fields to set (null clears one).
fn coupling_change(v: &View, j: &crate::doc::Joint, a: &Value) -> R<Vec<(String, Value)>> {
    let ty = j.ty.as_str();
    let sizes = coupling_sizes(ty);
    let what = format!("a {ty} coupling");
    // settings of plain joints mean nothing here: saying so beats ignoring them
    for k in ["type", "a", "b", "angle", "flip", "rot", "x", "y", "z", "rx", "ry", "limits", "locked"] {
        if !a[k].is_null() {
            let hint = if ["rot", "x", "y", "z", "rx", "ry"].contains(&k) { "; move its driving joint instead" } else { "" };
            return Err(format!("{what} has no '{k}'{hint}. It has ratio, {}, reverse, offset", sizes.join(", ")));
        }
    }
    for k in ["teeth", "d", "lead"] {
        if !a[k].is_null() && !sizes.contains(&k) {
            return Err(format!("{what} is sized by {}, not '{k}' (or give a 'ratio')", sizes.join(", ")));
        }
    }
    let sc = v.scope();
    let num = |k: &str, x: &Value| -> R<f64> {
        let n = sc.num(x).map_err(|e| format!("{k}: {e}"))?;
        if !n.is_finite() {
            return Err(format!("{k}: {x} is not a finite number"));
        }
        Ok(n)
    };
    let mut out = vec![];
    for k in ["ratio", "teeth", "d", "lead", "reverse", "fa", "fb", "offset"] {
        let Some(x) = a.get(k) else { continue };
        if x.is_null() {
            // clearing a field of another type is harmless and keeps old clients working
            if !matches!(k, "teeth" | "d" | "lead") || sizes.contains(&k) {
                out.push((k.to_string(), Value::Null));
            }
            continue;
        }
        match k {
            "ratio" => {
                if num(k, x)? == 0.0 {
                    return Err(format!("ratio: {x} would not move the driven joint; give a non-zero value (reverse turns the direction)"));
                }
            }
            "teeth" | "d" if ty == "gear" || ty == "belt" => {
                let l = x.as_array().filter(|l| l.len() == 2).ok_or_else(|| format!("{k}: give two values [{}], got {x}", if k == "teeth" { "teeth of a, teeth of b" } else { "diameter a, diameter b" }))?;
                for y in l {
                    if num(k, y)? <= 0.0 {
                        return Err(format!("{k}: {x} must both be greater than 0"));
                    }
                }
            }
            "d" | "lead" => {
                if x.is_array() || num(k, x)? == 0.0 || (k == "d" && num(k, x)? < 0.0) {
                    return Err(format!("{k}: give one {} value, got {x}", if k == "d" { "positive pitch diameter" } else { "non-zero lead in mm per turn" }));
                }
            }
            "reverse" => {
                if !x.is_boolean() {
                    return Err(format!("reverse: true or false, got {x}"));
                }
            }
            "fa" | "fb" => {
                let f = x.as_str().ok_or_else(|| format!("{k}: a freedom such as rot or z, got {x}"))?;
                let side = j.p.get(if k == "fa" { "a" } else { "b" }).and_then(|x| x.as_str()).unwrap_or("");
                if let Some(o) = v.comps.get(&j.parent).and_then(|c| c.joints.iter().find(|x| x.id == side)) {
                    if !asm::freedoms(&o.ty).contains(&f) {
                        return Err(format!("{k}: '{}' has no '{f}'; it has {}", o.name, asm::freedoms(&o.ty).join(", ")));
                    }
                }
            }
            _ => {}
        }
        out.push((k.to_string(), x.clone()));
    }
    // the settings as they will be, all together, must still make a motion
    let mut p = j.p.clone();
    for (k, x) in &out {
        p.insert(k.clone(), x.clone());
    }
    let f = asm::coupling_factor(ty, &p, &sc)?;
    if !f.is_finite() || f == 0.0 {
        return Err(format!("{what} with these settings does not move its driven joint"));
    }
    Ok(out)
}

fn joint_edit(c: &Cx, a: &Value) -> R<Reply> {
    let d = c.doc(a)?;
    let s = d.snap();
    let r = a["joint"].as_str().unwrap_or("");
    let j = s.view.comps.values().flat_map(|c| &c.joints).find(|j| j.id == r || j.name.eq_ignore_ascii_case(r)).ok_or_else(|| format!("no joint '{r}'"))?.clone();
    if a["delete"].as_bool() == Some(true) {
        c.e.edit(&d, &format!("delete {}", j.name), c.by(), |_, _| Ok((vec![set(&j.id, "_del", json!(true))], ())))?;
        return Ok(json!({"deleted": j.name}).into());
    }
    if asm::COUPLINGS.contains(&j.ty.as_str()) {
        let p = coupling_change(&s.view, &j, a)?;
        let mut sets = vec![];
        for (k, v) in p {
            sets.push(set(&j.id, &format!("p.{k}"), v));
        }
        if let Some(x) = a["name"].as_str() {
            sets.push(set(&j.id, "name", json!(x)));
        }
        let (_, snap, tx) = c.e.edit(&d, a["label"].as_str().unwrap_or(&format!("edit {}", j.name)), c.by(), |_, _| Ok((sets, ())))?;
        if let Some(p) = snap.placed.get(&j.parent).and_then(|p| p.problems.get(&j.id)).cloned() {
            if let Some(t) = tx {
                c.e.rollback(&d, c.by(), &t);
            }
            return Err(p);
        }
        let snap = settle(c, &d, &j.parent);
        return Ok(joint_result(&snap, &j.parent, &j.id).into());
    }
    if let Some(cp) = follows(&s.view, &j) {
        let driver = s.view.comps[&j.parent].joints.iter().find(|x| Some(x.id.as_str()) == cp.p.get("a").and_then(|v| v.as_str())).map_or("its driver".to_string(), |x| format!("'{}'", x.name));
        if ["rot", "x", "y", "z"].iter().any(|k| !a[*k].is_null()) {
            return Err(format!("'{}' follows {driver} through '{}'; move {driver} instead, or delete the coupling", j.name, cp.name));
        }
    }
    let ty = a["type"].as_str().unwrap_or(&j.ty);
    if !asm::JOINT_TYPES.contains(&ty) { return Err(format!("unknown joint type '{ty}'")); }
    if a.get("limits").is_some() { validate_joint_limits(&a["limits"], ty, &s.view.scope())?; }
    let free = asm::freedoms(ty);
    for k in ["rot", "x", "y", "z", "rx", "ry"] {
        if !a[k].is_null() && !free.contains(&k) {
            return Err(format!("a {} joint has no '{k}'{}", j.ty, if free.is_empty() { ": it is rigid".into() } else { format!("; it has {}", free.join(", ")) }));
        }
    }
    let drive = ["rot", "x", "y", "z", "rx", "ry"].iter().any(|k| !a[*k].is_null());
    let edit = |lock: bool| {
        c.e.edit(&d, a["label"].as_str().unwrap_or(&format!("edit {}", j.name)), c.by(), |_, v| {
            let mut sets = vec![];
            for k in JOINT_KEYS {
                if a.get(k).is_some() && !(k == "locked" && lock) {
                    sets.push(set(&j.id, &format!("p.{k}"), a[k].clone()));
                }
            }
            for k in ["a", "b"] {
                if !a[k].is_null() {
                    sets.push(set(&j.id, &format!("p.{k}"), joint_side(v, &j.parent, &a[k])?));
                }
            }
            for k in ["type", "name"] {
                if let Some(x) = a[k].as_str() {
                    sets.push(set(&j.id, k, json!(x)));
                }
            }
            if lock {
                sets.push(set(&j.id, "p.locked", json!(true)));
            }
            Ok((sets, ()))
        })
    };
    // while a joint is driven it must not be changed by the loop solver
    let loops = s.view.comps[&j.parent].joints.len() >= s.view.comps[&j.parent].instances.len();
    let was = j.p.get("locked").cloned().unwrap_or(Value::Null);
    edit(drive && loops)?;
    let mut snap = settle(c, &d, &j.parent);
    if drive && loops && was != json!(true) {
        snap = c.e.edit(&d, "joint released", c.by(), |_, _| Ok((vec![set(&j.id, "p.locked", a.get("locked").cloned().unwrap_or(was.clone()))], ())))?.1;
    }
    Ok(joint_result(&snap, &j.parent, &j.id).into())
}

/// Motion study: drive a joint or a parameter through a range and watch for collisions.
fn motion(c: &Cx, a: &Value) -> R<Reply> {
    let d = c.doc(a)?;
    let mut a = a.clone();
    let s = d.snap();
    let act = a["action"].as_str().unwrap_or("run").to_string();
    let list = |v: &View| json!({"motions": v.motions.iter().map(|m| json!({"name": m["name"], "p": m["p"]})).collect::<Vec<_>>()});
    match act.as_str() {
        "list" => return Ok(list(&s.view).into()),
        "delete" => {
            let n = a["name"].as_str().unwrap_or("");
            let id = s.view.motions.iter().find(|m| m["name"] == n).and_then(|m| m["id"].as_str().map(String::from)).ok_or_else(|| format!("no motion '{n}'"))?;
            c.e.edit(&d, &format!("delete motion {n}"), c.by(), |_, _| Ok((vec![set(&id, "_del", json!(true))], ())))?;
            return Ok(list(&d.snap().view).into());
        }
        "run" | "save" => {}
        x => return Err(format!("unknown action '{x}' (run, save, list, delete)")),
    }
    // a kept motion runs again by name
    if let Some(n) = a["name"].as_str().filter(|_| a["joint"].is_null() && a["param"].is_null()) {
        let m = s.view.motions.iter().find(|m| m["name"] == n).cloned().ok_or_else(|| format!("no motion '{n}'. Motions: {}", s.view.motions.iter().filter_map(|m| m["name"].as_str()).collect::<Vec<_>>().join(", ")))?;
        for (k, v) in m["p"].as_object().into_iter().flatten() {
            if a[k].is_null() {
                a[k] = v.clone();
            }
        }
    }
    let top = comp_id(&s.view, &a)?;
    let p = crate::motion::plan(&s.view, &a)?;
    let check = a["check"].as_bool().unwrap_or(act == "run");
    let r = crate::motion::run(&s, &top, &p, check, a["min_volume"].as_f64().unwrap_or(0.01))?;
    let mut o = json!({"text": crate::motion::words(&r), "checked": crate::motion::checked(&r, check)});
    if act == "save" {
        let n = a["name"].as_str().ok_or("a kept motion needs a 'name'")?.to_string();
        let keep: serde_json::Map<String, Value> = ["component", "joint", "freedom", "param", "from", "to", "steps", "seconds"].iter().filter(|k| !a[**k].is_null()).map(|k| (k.to_string(), a[*k].clone())).collect();
        c.e.edit(&d, &format!("motion {n}"), c.by(), |st, v| {
            let id = v.motions.iter().find(|x| x["name"] == n.as_str()).and_then(|x| x["id"].as_str().map(String::from)).unwrap_or_else(|| st.new_id("mo", &[]));
            Ok((vec![set(&id, "kind", json!("motion")), set(&id, "name", json!(n)), set(&id, "p", Value::Object(keep))], ()))
        })?;
        o["saved"] = json!(n);
    }
    if a["frames"] == true {
        o["values"] = json!(r.values);
        o["frames"] = crate::motion::frames_json(&r);
        o["collisions"] = json!(r.hits.iter().map(|h| json!({"a": h.a, "b": h.b, "steps": h.steps, "volume": h.volume, "at": [h.at.x, h.at.y, h.at.z]})).collect::<Vec<_>>());
    }
    Ok(o.into())
}

/// Exploded views kept in the document.
fn explode(c: &Cx, a: &Value) -> R<Reply> {
    let d = c.doc(a)?;
    let s = d.snap();
    let act = a["action"].as_str().unwrap_or(if a["steps"].is_null() && a["auto"].is_null() { "show" } else { "save" }).to_string();
    let list = |v: &View| json!({"explodes": v.explodes.iter().map(|e| json!({"name": e["name"], "steps": e["steps"].as_array().map_or(0, |l| l.len())})).collect::<Vec<_>>()});
    let name = a["name"].as_str();
    match act.as_str() {
        "list" => Ok(list(&s.view).into()),
        "delete" => {
            let n = name.ok_or("say which view in 'name'")?;
            let id = crate::explode::find(&s, n)?["id"].as_str().unwrap_or("").to_string();
            c.e.edit(&d, &format!("delete exploded view {n}"), c.by(), |_, _| Ok((vec![set(&id, "_del", json!(true))], ())))?;
            Ok(list(&d.snap().view).into())
        }
        "show" => {
            let n = name.ok_or("say which view in 'name'")?;
            let e = crate::explode::find(&s, n)?;
            let off = crate::explode::offsets(&crate::explode::steps(e), a["step"].as_f64());
            let names = |id: &str| s.view.instance(id).map(|i| i.name.clone()).unwrap_or_else(|_| id.to_string());
            let steps: Vec<Value> = crate::explode::steps(e).iter().map(|st| json!({"parts": st.parts.iter().map(|p| names(p)).collect::<Vec<_>>(), "move": [st.mv.x, st.mv.y, st.mv.z], "note": st.note})).collect();
            let moved: serde_json::Map<String, Value> = off.iter().map(|(k, v)| (names(k), json!([r4(v.x), r4(v.y), r4(v.z)]))).collect();
            Ok(json!({"name": n, "component": e["component"], "steps": steps, "moved": moved}).into())
        }
        "save" => {
            let n = name.ok_or("an exploded view needs a 'name'")?.to_string();
            let top = comp_id(&s.view, a)?;
            let kids: Vec<_> = s.view.comps[&top].instances.clone();
            if kids.is_empty() {
                return Err(format!("'{}' has no parts to take apart", s.view.comps[&top].name));
            }
            let raw: Vec<Value> = if let Some(k) = a["auto"].as_f64() {
                let l: Vec<_> = crate::export::visible(&s, &top).into_iter().filter(|v| !v.hidden).collect();
                crate::explode::auto(&l, k)
            } else {
                a["steps"].as_array().cloned().ok_or("give 'steps' [{parts, move}] or 'auto' with how far, e.g. 1")?
            };
            let mut steps = vec![];
            for (i, st) in raw.iter().enumerate() {
                let parts = st["parts"].as_array().ok_or_else(|| format!("step {}: 'parts' is a list of instances", i + 1))?;
                let mut ids = vec![];
                for p in parts {
                    let q = p.as_str().ok_or_else(|| format!("step {}: a part is named by its instance", i + 1))?;
                    let inst = kids.iter().find(|x| x.id == q).or_else(|| kids.iter().find(|x| x.name.eq_ignore_ascii_case(q))).ok_or_else(|| format!("step {}: '{q}' is not a part directly in '{}'. Parts: {}", i + 1, s.view.comps[&top].name, kids.iter().map(|x| x.name.as_str()).collect::<Vec<_>>().join(", ")))?;
                    ids.push(json!(inst.id));
                }
                let mv = st["move"].as_array().filter(|m| m.len() == 3).ok_or_else(|| format!("step {}: 'move' is [x, y, z]", i + 1))?;
                let mv: Vec<f64> = mv.iter().map(|x| s.scope.num(x)).collect::<R<Vec<_>>>()?;
                steps.push(json!({"parts": ids, "move": mv, "note": st["note"].as_str().unwrap_or("")}));
            }
            if steps.is_empty() {
                return Err("no step moves anything: the parts all sit in the middle".into());
            }
            let n2 = n.clone();
            c.e.edit(&d, &format!("exploded view {n}"), c.by(), move |st, v| {
                let id = v.explodes.iter().find(|x| x["name"] == n2.as_str()).and_then(|x| x["id"].as_str().map(String::from)).unwrap_or_else(|| st.new_id("ex", &[]));
                Ok((vec![set(&id, "kind", json!("explode")), set(&id, "name", json!(n2)), set(&id, "component", json!(top)), set(&id, "steps", json!(steps))], ()))
            })?;
            let mut o = list(&d.snap().view);
            o["saved"] = json!(n);
            Ok(o.into())
        }
        x => Err(format!("unknown action '{x}' (save, show, list, delete)")),
    }
}

fn bom(c: &Cx, a: &Value) -> R<Reply> {
    let d = c.doc(a)?;
    let s = d.snap();
    let top = comp_id(&s.view, a)?;
    let mut rows = vec![];
    let (mut total, mut unknown) = (0.0, 0);
    for b in crate::export::bom_rows(&s, &top) {
        let cm = &s.view.comps[&b.comp];
        let mut r = json!({"item": b.item, "component": b.comp, "name": cm.name, "quantity": b.quantity, "material": cm.material, "volume_cm3": r4(b.volume / 1000.0)});
        match b.mass {
            Some(m) => {
                r["mass_g"] = json!(r4(m));
                total += m * b.quantity as f64;
            }
            None => unknown += 1,
        }
        if let Some(f) = cm.features.first().filter(|f| f.ty == "custom") {
            r["standard_part"] = json!({"plugin": f.p.get("plugin"), "args": f.p.get("args")});
        }
        rows.push(r);
    }
    let mut o = json!({"parts": rows, "total_mass_g": r4(total)});
    if unknown > 0 {
        o["without_material"] = json!(unknown);
    }
    Ok(o.into())
}

pub static TOOLS: &[Tool] = &[
    Tool {
        name: "component_add", group: "assembly",
        doc: "Creates a component (part or subassembly with its own feature history) and places an instance of it in an assembly. With 'plugin' it becomes a standard part from the library, e.g. plugin \"screw\", args {\"size\":\"M5\",\"length\":20}; equal parts share one component. Different agents can build different components at the same time.",
        props: r##"{"doc":null,"name":{"type":"string","description":"component name"},"parent":{"type":"string","description":"assembly that receives it; default: the root"},"at":{"type":"array","description":"[x,y,z] position of its origin"},"rot":{"type":"array","description":"[x,y,z] rotation in degrees"},"place":{"type":"boolean","description":"false creates it without an instance"},"plugin":{"type":"string","description":"library feature that makes the part"},"args":{"type":"object","description":"arguments of the plugin","additionalProperties":true},"color":{"type":"string","description":"#rrggbb"},"material":{"type":"string","description":"steel, aluminium, PLA, PETG, oak... or a density in g/cm3"},"note":{"type":"string","description":"purpose or requirements"},"link":{"type":"object","description":"use component_link to insert from another document"}}"##,
        required: &[], read: false, run: component_add,
    },
    Tool {
        name: "component_edit", group: "assembly", doc: "Renames a component, sets colour, material or note, names or hides its bodies, or deletes it with all its instances.",
        props: r##"{"doc":null,"component":null,"name":{"type":"string","description":"new name"},"color":{"type":"string","description":"#rrggbb, also over body colours; empty for automatic"},"material":{"type":"string","description":"material or density"},"note":{"type":"string","description":"purpose or requirements"},"bodies":{"type":"object","description":"{body id: {name, color, hidden}}","additionalProperties":true},"delete":{"type":"boolean","description":"delete the component"}}"##,
        required: &[], read: false, run: component_edit,
    },
    Tool {
        name: "component_claim", group: "assembly", doc: "Claims a component for yourself, so that other agents keep away from it while several of you work in one document. Claims end when you release them or go silent for ten minutes.",
        props: r#"{"doc":null,"component":null,"note":{"type":"string","description":"what you are doing"},"release":{"type":"boolean","description":"give it back"},"force":{"type":"boolean","description":"release somebody else's claim"}}"#, required: &["component"], read: false, run: component_claim,
    },
    Tool {
        name: "instance_add", group: "assembly", doc: "Places one or more further instances of an existing component.",
        props: r#"{"doc":null,"component":null,"parent":{"type":"string","description":"assembly; default: the root"},"at":{"type":"array","description":"[x,y,z]"},"rot":{"type":"array","description":"[x,y,z] degrees"},"places":{"type":"array","items":{"type":"object"},"description":"several at once: [{at, rot}, ...]"},"name":{"type":"string","description":"instance name"},"fixed":{"type":"boolean","description":"ground it"}}"#, required: &["component"], read: false, run: instance_add,
    },
    Tool {
        name: "instance_edit", group: "assembly", doc: "Moves, rotates, grounds, hides, renames, swaps or deletes an instance.",
        props: r#"{"doc":null,"instance":{"type":"string","description":"instance id or name"},"at":{"type":"array","description":"new position"},"rot":{"type":"array","description":"new rotation in degrees"},"move":{"type":"array","description":"shift by [x,y,z]"},"fixed":{"type":"boolean","description":"ground it"},"hidden":{"type":"boolean","description":"hide it"},"name":{"type":"string","description":"new name"},"component":{"type":"string","description":"show another component in its place"},"delete":{"type":"boolean","description":"remove the instance"},"label":{"type":"string","description":"name of this change in the history"}}"#, required: &["instance"], read: false, run: instance_edit,
    },
    Tool {
        name: "instance_drag", group: "assembly",
        doc: "Drags an instance as a hand would: grab the point 'from' on it and pull it toward 'to' (or along the pointer 'ray' {o, d}). It moves only the way its joints let it: a revolute turns about its axis, a slider slides, a planar joint shifts in its plane; an instance with no joints moves freely, a fixed or rigidly held one does not move. Points are in the coordinates of its assembly. Returns where the grabbed point went, to continue from.",
        props: r#"{"doc":null,"instance":{"type":"string","description":"instance id or name"},"from":{"type":"array","description":"[x,y,z] grabbed point on the instance"},"to":{"type":"array","description":"[x,y,z] where to pull it"},"ray":{"type":"object","description":"{o:[x,y,z], d:[x,y,z]}: pull toward the pointer instead of a point"},"label":{"type":"string","description":"name of this change in the history"},"preview":{"type":"boolean","description":"return transient solved poses without changing the document"},"revision":{"type":"integer","description":"revision from preview; a stale drag is rejected"}}"#,
        required: &["instance", "from"], read: false, run: instance_drag,
    },
    Tool {
        name: "joint_add", group: "assembly",
        doc: "Joins two instances: side b moves so that its point and axis meet those of side a. A side is {\"on\": instance, \"ref\": reference}. A flat face gives its middle and outward normal, a hole or round edge its centre and axis. By default the two axes point against each other, as when faces touch; flip: true makes them point the same way. Leave 'on' out to join to the assembly itself. Types: rigid, revolute (rot), slider (z), cylindrical (rot, z), pin_slot (rot, x), planar (rot, x, y), ball (rx, ry, rot). Ground at least one instance with fixed. Couplings tie two joints so that b follows a: gear (teeth: [za, zb] or ratio; turns the other way unless reverse), belt (d: [da, db] or ratio), rack (d: pinion pitch diameter; a turns, b slides), screw (lead per turn); give 'a' and 'b' as joint names.",
        props: r#"{"doc":null,"assembly":{"type":"string","description":"component that holds the instances; default: the root"},"type":{"type":"string","enum":["rigid","revolute","slider","cylindrical","pin_slot","planar","ball","gear","belt","rack","screw"],"description":"default rigid"},"a":{"description":"{on, ref}: the side that stays; for a coupling the driving joint"},"b":{"description":"{on, ref}: the side that moves; for a coupling the driven joint"},"ratio":{"description":"coupling: how far b moves per unit of a"},"teeth":{"type":"array","description":"gear: [teeth of a, teeth of b]"},"d":{"description":"belt: [diameter a, diameter b]; rack: pinion pitch diameter"},"lead":{"description":"screw: mm per turn"},"reverse":{"type":"boolean","description":"coupling: the other direction"},"offset":{"description":"gap along the axis, or [x,y,z]"},"angle":{"description":"fixed turn about the axis in degrees"},"flip":{"type":"boolean","description":"axes point the same way"},"rot":{"description":"current rotation"},"x":{"description":"current shift"},"y":{"description":"current shift"},"z":{"description":"current slide"},"rx":{"description":"ball tilt"},"ry":{"description":"ball tilt"},"limits":{"type":"object","description":"{rot:[0,90], z:[0,null]}","additionalProperties":true},"locked":{"type":"boolean","description":"hold the current values"},"name":{"type":"string","description":"joint name"}}"#,
        required: &["a", "b"], read: false, run: joint_add,
    },
    Tool {
        name: "joint_edit", group: "assembly", doc: "Moves a joint (rot, x, y, z), changes its settings, or deletes it. In a closed chain of joints the others follow. A coupling takes ratio, reverse, offset and the size of its type (gear teeth, belt d [da, db], rack d, screw lead); a change that does not fit its type or would not move the driven joint is refused and nothing changes.",
        props: r#"{"doc":null,"joint":{"type":"string","description":"joint id or name"},"type":{"type":"string","description":"new type"},"a":{"type":"object","description":"new first side"},"b":{"type":"object","description":"new second side"},"offset":{"description":"gap or [x,y,z]"},"angle":{"description":"fixed turn"},"flip":{"type":"boolean","description":"axes point the same way"},"rot":{"description":"rotation in degrees"},"x":{"description":"shift"},"y":{"description":"shift"},"z":{"description":"slide"},"rx":{"description":"tilt"},"ry":{"description":"tilt"},"limits":{"type":"object","description":"limits","additionalProperties":true},"locked":{"type":"boolean","description":"hold it"},"name":{"type":"string","description":"new name"},"ratio":{"description":"coupling: how far b moves per unit of a, non-zero; null clears it"},"teeth":{"type":"array","description":"gear coupling: [teeth of a, teeth of b], both above 0; null clears it"},"d":{"description":"belt coupling: [diameter a, diameter b]; rack coupling: pinion pitch diameter; null clears it"},"lead":{"description":"screw coupling: mm per turn, non-zero"},"reverse":{"type":"boolean","description":"coupling: the other direction"},"fa":{"type":"string","description":"coupling: freedom of the driving joint, default rot"},"fb":{"type":"string","description":"coupling: freedom of the driven joint"},"delete":{"type":"boolean","description":"delete it"},"label":{"type":"string","description":"name of this change in the history"}}"#,
        required: &["joint"], read: false, run: joint_edit,
    },
    Tool {
        name: "motion", group: "assembly",
        doc: "Motion study: drives a joint (or a parameter) through a range in steps, with couplings and closed loops following, and tells how far each part travels and which parts run into each other, at which values. 'checked' says exactly which positions were tested: collisions between them are not found. A joint that a coupling moves cannot be driven; the error names its driver. Nothing in the model changes. 'save' keeps it in the document: the app and the web view can then play it. Run a kept one by 'name'.",
        props: r#"{"doc":null,"component":null,"action":{"type":"string","enum":["run","save","list","delete"],"description":"default run"},"joint":{"type":"string","description":"joint to drive"},"freedom":{"type":"string","description":"rot, x, y or z; default the joint's first"},"param":{"type":"string","description":"drive a parameter instead (joints follow, shapes are not rebuilt)"},"from":{"description":"start value; default the lower limit, or 0 for turns"},"to":{"description":"end value; default the upper limit, or a full turn"},"steps":{"type":"integer","description":"equal intervals, a whole number 1 to 360, default 24; the parts are placed at steps + 1 positions and collisions are looked for there only"},"check":{"type":"boolean","description":"look for collisions; default true for run"},"min_volume":{"type":"number","description":"smallest overlap that counts, mm3, default 0.01"},"name":{"type":"string","description":"name to keep it under, or of a kept motion"},"seconds":{"type":"number","description":"playing time, default 4"},"frames":{"type":"boolean","description":"also return the placements per step"}}"#,
        required: &[], read: false, run: motion,
    },
    Tool {
        name: "explode", group: "assembly",
        doc: "Exploded views kept in the document: steps that each move some parts of an assembly by [x,y,z], one after another, for assembly instructions. 'auto' makes one step per part, pulled away from the middle by that many times its distance. The window plays a kept view step by step; drawing with 'explode' draws the parts where it leaves them. Without steps it shows a kept view: what moves where after 'step' steps.",
        props: r#"{"doc":null,"component":null,"action":{"type":"string","enum":["save","show","list","delete"],"description":"default save with steps or auto, else show"},"name":{"type":"string","description":"name of the view"},"steps":{"type":"array","items":{"type":"object"},"description":"[{parts: [instance names], move: [x,y,z], note}]"},"auto":{"type":"number","description":"make the steps: how far apart, as times the distance from the middle"},"step":{"type":"number","description":"show: after how many steps; default all"}}"#,
        required: &[], read: false, run: explode,
    },
    Tool { name: "bom", group: "assembly", doc: "Parts list: item numbers (the same as the balloons on a drawing), quantities, materials, volumes, masses. Items are numbered in the order the parts first appear in the assembly tree.", props: r#"{"doc":null,"component":null}"#, required: &[], read: true, run: bom },
];
