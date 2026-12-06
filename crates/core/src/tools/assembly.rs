//! Components, instances, joints, parts lists and claims.
use super::*;
use crate::asm;
use crate::doc::between;
use crate::engine::Sets;
use crate::feature::nums3;

fn vec_arg(snap: &Snap, v: &Value, what: &str) -> R<Option<[f64; 3]>> {
    if v.is_null() {
        return Ok(None);
    }
    nums3(&snap.scope, v)
        .map(|p| Some(p.to_array()))
        .map_err(|e| format!("{what}: {e}"))
}

pub fn new_instance(
    s: &crate::doc::Store,
    v: &View,
    parent: &str,
    comp: &str,
    name: &str,
    at: [f64; 3],
    rot: [f64; 3],
    taken: &mut Vec<String>,
) -> Sets {
    let id = s.new_id("i", taken);
    taken.push(id.clone());
    let cp = &v.comps[parent];
    let names: Vec<&str> = cp
        .instances
        .iter()
        .map(|i| i.name.as_str())
        .chain(taken.iter().map(|t| t.as_str()))
        .collect();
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
    let (at, rot) = (
        vec_arg(&s0, &a["at"], "at")?.unwrap_or_default(),
        vec_arg(&s0, &a["rot"], "rot")?.unwrap_or_default(),
    );
    let plugin = a["plugin"].as_str();
    let args = if a["args"].is_null() {
        json!({})
    } else {
        a["args"].clone()
    };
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
        if let Some(s) = snap
            .result(&cid)?
            .status
            .iter()
            .find(|s| s.id == *f && s.state == "error")
        {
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
                let gone: Vec<&str> = cm
                    .instances
                    .iter()
                    .filter(|i| i.comp == id || cm.id == id)
                    .map(|i| i.id.as_str())
                    .collect();
                gone.iter()
                    .for_each(|i| sets.push(set(i, "_del", json!(true))));
                for j in &cm.joints {
                    let on = |k: &str| {
                        j.p.get(k)
                            .and_then(|s| s["on"].as_str())
                            .map(|s| s.split('/').next().unwrap_or("").to_string())
                            .unwrap_or_default()
                    };
                    if cm.id == id
                        || gone.contains(&on("a").as_str())
                        || gone.contains(&on("b").as_str())
                    {
                        sets.push(set(&j.id, "_del", json!(true)));
                    }
                }
            }
            v.comps[&id]
                .features
                .iter()
                .for_each(|f| sets.push(set(&f.id, "_del", json!(true))));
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
        if let Some(m) = a["bodies"].as_object() {
            for (b, ch) in m {
                let mut cur = v.comps[&id]
                    .bodies
                    .get(b)
                    .cloned()
                    .unwrap_or_else(|| json!({}));
                for (k, x) in ch
                    .as_object()
                    .ok_or("'bodies' maps body ids to {name, color, hidden}")?
                {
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
    Ok(docs::overview(&s, &d, false, Some(&id))["components"][0]
        .clone()
        .into())
}

fn component_claim(c: &Cx, a: &Value) -> R<Reply> {
    let d = c.doc(a)?;
    let s = d.snap();
    let id = comp_id(&s.view, a)?;
    let mut m = d.claims.lock();
    if a["release"].as_bool() == Some(true) {
        if m.get(&id)
            .is_some_and(|x| x.0 != c.by() && c.e.agents.lock().contains_key(&x.0))
            && a["force"].as_bool() != Some(true)
        {
            return Err(format!("it belongs to '{}'", m[&id].0));
        }
        m.remove(&id);
    } else {
        if let Some((w, n)) = m.get(&id) {
            if w != c.by() && c.e.agents.lock().contains_key(w) {
                return Err(format!(
                    "already claimed by '{w}'{}",
                    if n.is_empty() {
                        String::new()
                    } else {
                        format!(": {n}")
                    }
                ));
            }
        }
        m.insert(
            id.clone(),
            (
                c.by().to_string(),
                a["note"].as_str().unwrap_or("").to_string(),
            ),
        );
    }
    let l: Value = m.iter().map(|(k, (w, n))| json!({"component": k, "name": s.view.comps.get(k).map(|c| &c.name), "by": w, "note": n})).collect();
    drop(m);
    c.e.emit(crate::engine::Event::Doc(d.id.clone()));
    Ok(json!({"claims": l}).into())
}

fn instance_add(c: &Cx, a: &Value) -> R<Reply> {
    let d = c.doc(a)?;
    let s0 = d.snap();
    let (at, rot) = (
        vec_arg(&s0, &a["at"], "at")?.unwrap_or_default(),
        vec_arg(&s0, &a["rot"], "rot")?.unwrap_or_default(),
    );
    let ids =
        c.e.edit(&d, "add instance", c.by(), |s, v| {
            let parent = root_or(v, a["parent"].as_str().unwrap_or(""))?;
            let comp = v.comp(a["component"].as_str().unwrap_or(""))?;
            if v.would_cycle(&parent, &comp.id) {
                return Err(format!("'{}' cannot be placed inside itself", comp.name));
            }
            let (mut sets, mut ids, mut taken) = (vec![], vec![], vec![]);
            let places: Vec<([f64; 3], [f64; 3])> = match a["places"].as_array() {
                Some(l) => l
                    .iter()
                    .map(|p| {
                        Ok((
                            vec_arg(&s0, &p["at"], "at")?.unwrap_or_default(),
                            vec_arg(&s0, &p["rot"], "rot")?.unwrap_or_default(),
                        ))
                    })
                    .collect::<R<_>>()?,
                None => vec![(at, rot)],
            };
            let mut pos = v.comps[&parent]
                .instances
                .last()
                .map_or(String::new(), |i| i.pos.clone());
            for (at, rot) in places {
                let mut i = new_instance(
                    s,
                    v,
                    &parent,
                    &comp.id,
                    a["name"].as_str().unwrap_or(&comp.name),
                    at,
                    rot,
                    &mut taken,
                );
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

fn instance_edit(c: &Cx, a: &Value) -> R<Reply> {
    let d = c.doc(a)?;
    let s0 = d.snap();
    let i = s0
        .view
        .instance(a["instance"].as_str().unwrap_or(""))?
        .clone();
    let (at, rot, by) = (
        vec_arg(&s0, &a["at"], "at")?,
        vec_arg(&s0, &a["rot"], "rot")?,
        vec_arg(&s0, &a["move"], "move")?,
    );
    let pl = s0
        .placed
        .get(&i.parent)
        .and_then(|p| p.xf.get(&i.id))
        .map_or((i.at, i.rot), asm::xf_euler);
    let (_, snap, _) = c.e.edit(
        &d,
        a["label"].as_str().unwrap_or(&format!("edit {}", i.name)),
        c.by(),
        |_, v| {
            let mut sets = vec![];
            if a["delete"].as_bool() == Some(true) {
                sets.push(set(&i.id, "_del", json!(true)));
                for j in &v.comps[&i.parent].joints {
                    if ["a", "b"].iter().any(|k| {
                        j.p.get(*k)
                            .and_then(|s| s["on"].as_str())
                            .is_some_and(|s| s.split('/').next() == Some(i.id.as_str()))
                    }) {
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
        },
    )?;
    let mut o = docs::overview(&snap, &d, false, Some(&i.parent))["components"][0].clone();
    let mine = o["instances"]
        .as_array()
        .and_then(|l| l.iter().find(|x| x["id"] == i.id.as_str()))
        .cloned()
        .unwrap_or(json!({"deleted": i.name}));
    let tied = (at.is_some() || rot.is_some() || by.is_some())
        && snap.view.comps[&i.parent].joints.iter().any(|j| {
            ["a", "b"]
                .iter()
                .any(|k| j.p.get(*k).and_then(|s| s["on"].as_str()) == Some(i.id.as_str()))
        });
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
        let i = v.comps[&cur]
            .instances
            .iter()
            .find(|i| i.id == p || i.name.eq_ignore_ascii_case(p))
            .ok_or_else(|| {
                format!(
                    "no instance '{p}' in '{}'. Instances: {}",
                    v.comps[&cur].name,
                    v.comps[&cur]
                        .instances
                        .iter()
                        .map(|i| format!("{} ({})", i.name, i.id))
                        .collect::<Vec<_>>()
                        .join(", ")
                )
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

const JOINT_KEYS: [&str; 11] = [
    "offset", "angle", "flip", "rot", "x", "y", "z", "rx", "ry", "limits", "locked",
];

fn joint_result(snap: &Snap, asm_id: &str, id: &str) -> Value {
    let cm = &snap.view.comps[asm_id];
    let pl = &snap.placed[asm_id];
    let j = cm.joints.iter().find(|j| j.id == id);
    let mut o = json!({"id": id, "name": j.map(|j| &j.name), "type": j.map(|j| &j.ty), "free": j.map(|j| asm::freedoms(&j.ty))});
    if let Some(p) = pl.problems.get(id) {
        o["problem"] = json!(p);
    }
    o["instances"] = cm
        .instances
        .iter()
        .filter_map(|i| {
            pl.xf.get(&i.id).map(|x| {
                let (a, r) = asm::xf_euler(x);
                json!({"id": i.id, "name": i.name, "at": a.map(r4), "rot": r.map(r4)})
            })
        })
        .collect();
    if !pl.loose.is_empty() {
        o["not_tied_to_anything_fixed"] = json!(pl.loose);
    }
    o
}

/// Values that a closed loop of joints forced are written back, so that everybody sees them.
fn settle(c: &Cx, d: &std::sync::Arc<Doc>, asm_id: &str) -> std::sync::Arc<Snap> {
    let s = d.snap();
    let Some(p) = s
        .placed
        .get(asm_id)
        .filter(|p| !p.values.is_empty() && p.problems.is_empty())
    else {
        return s;
    };
    let sets: Sets = p
        .values
        .iter()
        .flat_map(|(j, m)| {
            m.iter()
                .map(move |(k, v)| set(j, &format!("p.{k}"), json!(v)))
        })
        .collect();
    c.e.edit(d, "joints follow", c.by(), |_, _| Ok((sets, ())))
        .map_or(s, |r| r.1)
}

/// A coupling makes one joint follow another: gears, belts, racks and screws.
fn coupling_add(c: &Cx, a: &Value, ty: &str) -> R<Reply> {
    let d = c.doc(a)?;
    let ((id, asm_id), snap, tx) = c.e.edit(&d, &format!("{ty} coupling"), c.by(), |s, v| {
        let asm_id = root_or(v, a["assembly"].as_str().unwrap_or(""))?;
        let cm = &v.comps[&asm_id];
        let find = |k: &str| -> R<&crate::doc::Joint> {
            let r = a[k].as_str().ok_or_else(|| {
                format!(
                    "a coupling needs '{k}': the {} joint",
                    if k == "a" { "driving" } else { "driven" }
                )
            })?;
            cm.joints
                .iter()
                .filter(|j| !asm::COUPLINGS.contains(&j.ty.as_str()))
                .find(|j| j.id == r || j.name.eq_ignore_ascii_case(r))
                .ok_or_else(|| {
                    format!(
                        "no joint '{r}' in '{}'. Joints: {}",
                        cm.name,
                        cm.joints
                            .iter()
                            .filter(|j| !asm::COUPLINGS.contains(&j.ty.as_str()))
                            .map(|j| format!("{} ({}, {})", j.name, j.id, j.ty))
                            .collect::<Vec<_>>()
                            .join(", ")
                    )
                })
        };
        let (ja, jb) = (find("a")?, find("b")?);
        let id = s.new_id("j", &[]);
        let names: Vec<&str> = cm.joints.iter().map(|j| j.name.as_str()).collect();
        let name = free_name(
            a["name"].as_str().unwrap_or(&format!(
                "{}{} coupling",
                ty[..1].to_uppercase(),
                &ty[1..]
            )),
            &names,
        );
        let mut sets = vec![
            set(&id, "kind", json!("joint")),
            set(&id, "parent", json!(asm_id)),
            set(&id, "type", json!(ty)),
            set(&id, "name", json!(name)),
            set(
                &id,
                "pos",
                json!(between(cm.joints.last().map_or("", |j| &j.pos), None)),
            ),
            set(&id, "p.a", json!(ja.id)),
            set(&id, "p.b", json!(jb.id)),
        ];
        for k in [
            "ratio", "teeth", "d", "lead", "reverse", "fa", "fb", "offset",
        ] {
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
            let val = |j: &crate::doc::Joint, f: &str| {
                j.p.get(f)
                    .filter(|x| !x.is_null())
                    .map_or(Ok(0.0), |x| sc.num(x))
            };
            let fa = a["fa"].as_str().unwrap_or("rot");
            let fb = a["fb"]
                .as_str()
                .unwrap_or(if matches!(ty, "gear" | "belt") {
                    "rot"
                } else {
                    asm::freedoms(&jb.ty)
                        .iter()
                        .copied()
                        .find(|f| matches!(*f, "z" | "x" | "y"))
                        .unwrap_or("z")
                });
            let off = val(jb, fb)? - k * val(ja, fa)?;
            if off.abs() > 1e-9 {
                sets.push(set(&id, "p.offset", json!((off * 1e6).round() / 1e6)));
            }
        }
        Ok((sets, (id, asm_id)))
    })?;
    if let Some(p) = snap
        .placed
        .get(&asm_id)
        .and_then(|p| p.problems.get(&id))
        .cloned()
    {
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
    v.comps.get(&j.parent)?.joints.iter().find(|c| {
        asm::COUPLINGS.contains(&c.ty.as_str())
            && c.p.get("b").and_then(|x| x.as_str()) == Some(j.id.as_str())
    })
}

fn joint_add(c: &Cx, a: &Value) -> R<Reply> {
    let d = c.doc(a)?;
    let ty = a["type"].as_str().unwrap_or("rigid");
    if asm::COUPLINGS.contains(&ty) {
        return coupling_add(c, a, ty);
    }
    if !asm::JOINT_TYPES.contains(&ty) {
        return Err(format!(
            "unknown joint type '{ty}' ({}; couplings between two joints: {})",
            asm::JOINT_TYPES.join(", "),
            asm::COUPLINGS.join(", ")
        ));
    }
    let ((id, asm_id), snap, tx) = c.e.edit(&d, &format!("{ty} joint"), c.by(), |s, v| {
        let asm_id = root_or(v, a["assembly"].as_str().unwrap_or(""))?;
        let (x, y) = (
            joint_side(v, &asm_id, &a["a"])?,
            joint_side(v, &asm_id, &a["b"])?,
        );
        let id = s.new_id("j", &[]);
        let cm = &v.comps[&asm_id];
        let names: Vec<&str> = cm.joints.iter().map(|j| j.name.as_str()).collect();
        let name = free_name(
            a["name"]
                .as_str()
                .unwrap_or(&format!("{}{} joint", ty[..1].to_uppercase(), &ty[1..])),
            &names,
        );
        let mut sets = vec![
            set(&id, "kind", json!("joint")),
            set(&id, "parent", json!(asm_id)),
            set(&id, "type", json!(ty)),
            set(&id, "name", json!(name)),
            set(
                &id,
                "pos",
                json!(between(cm.joints.last().map_or("", |j| &j.pos), None)),
            ),
            set(&id, "p.a", x),
            set(&id, "p.b", y),
        ];
        for k in JOINT_KEYS {
            if !a[k].is_null() {
                sets.push(set(&id, &format!("p.{k}"), a[k].clone()));
            }
        }
        Ok((sets, (id, asm_id)))
    })?;
    if let Some(p) = snap
        .placed
        .get(&asm_id)
        .and_then(|p| p.problems.get(&id))
        .cloned()
    {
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

fn joint_edit(c: &Cx, a: &Value) -> R<Reply> {
    let d = c.doc(a)?;
    let s = d.snap();
    let r = a["joint"].as_str().unwrap_or("");
    let j = s
        .view
        .comps
        .values()
        .flat_map(|c| &c.joints)
        .find(|j| j.id == r || j.name.eq_ignore_ascii_case(r))
        .ok_or_else(|| format!("no joint '{r}'"))?
        .clone();
    if a["delete"].as_bool() == Some(true) {
        c.e.edit(&d, &format!("delete {}", j.name), c.by(), |_, _| {
            Ok((vec![set(&j.id, "_del", json!(true))], ()))
        })?;
        return Ok(json!({"deleted": j.name}).into());
    }
    if asm::COUPLINGS.contains(&j.ty.as_str()) {
        let mut sets = vec![];
        for k in [
            "ratio", "teeth", "d", "lead", "reverse", "fa", "fb", "offset",
        ] {
            if a.get(k).is_some() {
                sets.push(set(&j.id, &format!("p.{k}"), a[k].clone()));
            }
        }
        if let Some(x) = a["name"].as_str() {
            sets.push(set(&j.id, "name", json!(x)));
        }
        let (_, snap, tx) = c.e.edit(
            &d,
            a["label"].as_str().unwrap_or(&format!("edit {}", j.name)),
            c.by(),
            |_, _| Ok((sets, ())),
        )?;
        if let Some(p) = snap
            .placed
            .get(&j.parent)
            .and_then(|p| p.problems.get(&j.id))
            .cloned()
        {
            if let Some(t) = tx {
                c.e.rollback(&d, c.by(), &t);
            }
            return Err(p);
        }
        let snap = settle(c, &d, &j.parent);
        return Ok(joint_result(&snap, &j.parent, &j.id).into());
    }
    if let Some(cp) = follows(&s.view, &j) {
        let driver = s.view.comps[&j.parent]
            .joints
            .iter()
            .find(|x| Some(x.id.as_str()) == cp.p.get("a").and_then(|v| v.as_str()))
            .map_or("its driver".to_string(), |x| format!("'{}'", x.name));
        if ["rot", "x", "y", "z"].iter().any(|k| !a[*k].is_null()) {
            return Err(format!(
                "'{}' follows {driver} through '{}'; move {driver} instead, or delete the coupling",
                j.name, cp.name
            ));
        }
    }
    let free = asm::freedoms(a["type"].as_str().unwrap_or(&j.ty));
    for k in ["rot", "x", "y", "z", "rx", "ry"] {
        if !a[k].is_null() && !free.contains(&k) {
            return Err(format!(
                "a {} joint has no '{k}'{}",
                j.ty,
                if free.is_empty() {
                    ": it is rigid".into()
                } else {
                    format!("; it has {}", free.join(", "))
                }
            ));
        }
    }
    let drive = ["rot", "x", "y", "z", "rx", "ry"]
        .iter()
        .any(|k| !a[*k].is_null());
    let edit = |lock: bool| {
        c.e.edit(
            &d,
            a["label"].as_str().unwrap_or(&format!("edit {}", j.name)),
            c.by(),
            |_, v| {
                let mut sets = vec![];
                for k in JOINT_KEYS {
                    if a.get(k).is_some() && !(k == "locked" && lock) {
                        sets.push(set(&j.id, &format!("p.{k}"), a[k].clone()));
                    }
                }
                for k in ["a", "b"] {
                    if !a[k].is_null() {
                        sets.push(set(
                            &j.id,
                            &format!("p.{k}"),
                            joint_side(v, &j.parent, &a[k])?,
                        ));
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
            },
        )
    };
    // while a joint is driven it must not be changed by the loop solver
    let loops = s.view.comps[&j.parent].joints.len() >= s.view.comps[&j.parent].instances.len();
    let was = j.p.get("locked").cloned().unwrap_or(Value::Null);
    edit(drive && loops)?;
    let mut snap = settle(c, &d, &j.parent);
    if drive && loops && was != json!(true) {
        snap =
            c.e.edit(&d, "joint released", c.by(), |_, _| {
                Ok((
                    vec![set(
                        &j.id,
                        "p.locked",
                        a.get("locked").cloned().unwrap_or(was.clone()),
                    )],
                    (),
                ))
            })?
            .1;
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
            let id = s
                .view
                .motions
                .iter()
                .find(|m| m["name"] == n)
                .and_then(|m| m["id"].as_str().map(String::from))
                .ok_or_else(|| format!("no motion '{n}'"))?;
            c.e.edit(&d, &format!("delete motion {n}"), c.by(), |_, _| {
                Ok((vec![set(&id, "_del", json!(true))], ()))
            })?;
            return Ok(list(&d.snap().view).into());
        }
        "run" | "save" => {}
        x => return Err(format!("unknown action '{x}' (run, save, list, delete)")),
    }
    // a kept motion runs again by name
    if let Some(n) = a["name"]
        .as_str()
        .filter(|_| a["joint"].is_null() && a["param"].is_null())
    {
        let m = s
            .view
            .motions
            .iter()
            .find(|m| m["name"] == n)
            .cloned()
            .ok_or_else(|| {
                format!(
                    "no motion '{n}'. Motions: {}",
                    s.view
                        .motions
                        .iter()
                        .filter_map(|m| m["name"].as_str())
                        .collect::<Vec<_>>()
                        .join(", ")
                )
            })?;
        for (k, v) in m["p"].as_object().into_iter().flatten() {
            if a[k].is_null() {
                a[k] = v.clone();
            }
        }
    }
    let top = comp_id(&s.view, &a)?;
    let p = crate::motion::plan(&s.view, &a)?;
    let check = a["check"].as_bool().unwrap_or(act == "run");
    let r = crate::motion::run(
        &s,
        &top,
        &p,
        check,
        a["min_volume"].as_f64().unwrap_or(0.01),
    )?;
    let mut o = json!({"text": crate::motion::words(&r)});
    if act == "save" {
        let n = a["name"]
            .as_str()
            .ok_or("a kept motion needs a 'name'")?
            .to_string();
        let keep: serde_json::Map<String, Value> = [
            "component",
            "joint",
            "freedom",
            "param",
            "from",
            "to",
            "steps",
            "seconds",
        ]
        .iter()
        .filter(|k| !a[**k].is_null())
        .map(|k| (k.to_string(), a[*k].clone()))
        .collect();
        c.e.edit(&d, &format!("motion {n}"), c.by(), |st, v| {
            let id = v
                .motions
                .iter()
                .find(|x| x["name"] == n.as_str())
                .and_then(|x| x["id"].as_str().map(String::from))
                .unwrap_or_else(|| st.new_id("mo", &[]));
            Ok((
                vec![
                    set(&id, "kind", json!("motion")),
                    set(&id, "name", json!(n)),
                    set(&id, "p", Value::Object(keep)),
                ],
                (),
            ))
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
    let act = a["action"]
        .as_str()
        .unwrap_or(if a["steps"].is_null() && a["auto"].is_null() {
            "show"
        } else {
            "save"
        })
        .to_string();
    let list = |v: &View| json!({"explodes": v.explodes.iter().map(|e| json!({"name": e["name"], "steps": e["steps"].as_array().map_or(0, |l| l.len())})).collect::<Vec<_>>()});
    let name = a["name"].as_str();
    match act.as_str() {
        "list" => Ok(list(&s.view).into()),
        "delete" => {
            let n = name.ok_or("say which view in 'name'")?;
            let id = crate::explode::find(&s, n)?["id"]
                .as_str()
                .unwrap_or("")
                .to_string();
            c.e.edit(&d, &format!("delete exploded view {n}"), c.by(), |_, _| {
                Ok((vec![set(&id, "_del", json!(true))], ()))
            })?;
            Ok(list(&d.snap().view).into())
        }
        "show" => {
            let n = name.ok_or("say which view in 'name'")?;
            let e = crate::explode::find(&s, n)?;
            let off = crate::explode::offsets(&crate::explode::steps(e), a["step"].as_f64());
            let names = |id: &str| {
                s.view
                    .instance(id)
                    .map(|i| i.name.clone())
                    .unwrap_or_else(|_| id.to_string())
            };
            let steps: Vec<Value> = crate::explode::steps(e).iter().map(|st| json!({"parts": st.parts.iter().map(|p| names(p)).collect::<Vec<_>>(), "move": [st.mv.x, st.mv.y, st.mv.z], "note": st.note})).collect();
            let moved: serde_json::Map<String, Value> = off
                .iter()
                .map(|(k, v)| (names(k), json!([r4(v.x), r4(v.y), r4(v.z)])))
                .collect();
            Ok(
                json!({"name": n, "component": e["component"], "steps": steps, "moved": moved})
                    .into(),
            )
        }
        "save" => {
            let n = name.ok_or("an exploded view needs a 'name'")?.to_string();
            let top = comp_id(&s.view, a)?;
            let kids: Vec<_> = s.view.comps[&top].instances.clone();
            if kids.is_empty() {
                return Err(format!(
                    "'{}' has no parts to take apart",
                    s.view.comps[&top].name
                ));
            }
            let raw: Vec<Value> = if let Some(k) = a["auto"].as_f64() {
                let l: Vec<_> = crate::export::visible(&s, &top)
                    .into_iter()
                    .filter(|v| !v.hidden)
                    .collect();
                crate::explode::auto(&l, k)
            } else {
                a["steps"]
                    .as_array()
                    .cloned()
                    .ok_or("give 'steps' [{parts, move}] or 'auto' with how far, e.g. 1")?
            };
            let mut steps = vec![];
            for (i, st) in raw.iter().enumerate() {
                let parts = st["parts"]
                    .as_array()
                    .ok_or_else(|| format!("step {}: 'parts' is a list of instances", i + 1))?;
                let mut ids = vec![];
                for p in parts {
                    let q = p.as_str().ok_or_else(|| {
                        format!("step {}: a part is named by its instance", i + 1)
                    })?;
                    let inst = kids
                        .iter()
                        .find(|x| x.id == q)
                        .or_else(|| kids.iter().find(|x| x.name.eq_ignore_ascii_case(q)))
                        .ok_or_else(|| {
                            format!(
                                "step {}: '{q}' is not a part directly in '{}'. Parts: {}",
                                i + 1,
                                s.view.comps[&top].name,
                                kids.iter()
                                    .map(|x| x.name.as_str())
                                    .collect::<Vec<_>>()
                                    .join(", ")
                            )
                        })?;
                    ids.push(json!(inst.id));
                }
                let mv = st["move"]
                    .as_array()
                    .filter(|m| m.len() == 3)
                    .ok_or_else(|| format!("step {}: 'move' is [x, y, z]", i + 1))?;
                let mv: Vec<f64> = mv.iter().map(|x| s.scope.num(x)).collect::<R<Vec<_>>>()?;
                steps.push(
                    json!({"parts": ids, "move": mv, "note": st["note"].as_str().unwrap_or("")}),
                );
            }
            if steps.is_empty() {
                return Err("no step moves anything: the parts all sit in the middle".into());
            }
            let n2 = n.clone();
            c.e.edit(&d, &format!("exploded view {n}"), c.by(), move |st, v| {
                let id = v
                    .explodes
                    .iter()
                    .find(|x| x["name"] == n2.as_str())
                    .and_then(|x| x["id"].as_str().map(String::from))
                    .unwrap_or_else(|| st.new_id("ex", &[]));
                Ok((
                    vec![
                        set(&id, "kind", json!("explode")),
                        set(&id, "name", json!(n2)),
                        set(&id, "component", json!(top)),
                        set(&id, "steps", json!(steps)),
                    ],
                    (),
                ))
            })?;
            let mut o = list(&d.snap().view);
            o["saved"] = json!(n);
            Ok(o.into())
        }
        x => Err(format!("unknown action '{x}' (save, show, list, delete)")),
    }
}

pub fn mass_of(snap: &Snap, comp: &str) -> (f64, Option<f64>) {
    let vol: f64 = snap.results.get(comp).map_or(0.0, |r| {
        r.state.bodies.iter().map(|b| b.shape.props().volume).sum()
    });
    let m = &snap.view.comps[comp].material;
    (
        vol,
        crate::export::material_density(m)
            .filter(|_| !m.is_empty())
            .map(|d| vol / 1000.0 * d),
    )
}

fn bom(c: &Cx, a: &Value) -> R<Reply> {
    let d = c.doc(a)?;
    let s = d.snap();
    let top = comp_id(&s.view, a)?;
    let mut n: std::collections::BTreeMap<String, usize> = Default::default();
    for o in asm::occurrences(&s.view, &s.results, &top, &s.placed) {
        *n.entry(o.comp).or_default() += 1;
    }
    let mut rows = vec![];
    let (mut total, mut unknown) = (0.0, 0);
    for (k, q) in n {
        let cm = &s.view.comps[&k];
        let bodies = s.results.get(&k).map_or(0, |r| r.state.bodies.len());
        if bodies == 0 {
            continue;
        }
        let (vol, m) = mass_of(&s, &k);
        let mut r = json!({"component": k, "name": cm.name, "quantity": q, "material": cm.material, "volume_cm3": r4(vol / 1000.0)});
        match m {
            Some(m) => {
                r["mass_g"] = json!(r4(m));
                total += m * q as f64;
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
        props: r##"{"doc":null,"component":null,"name":{"type":"string","description":"new name"},"color":{"type":"string","description":"#rrggbb, empty for automatic"},"material":{"type":"string","description":"material or density"},"note":{"type":"string","description":"purpose or requirements"},"bodies":{"type":"object","description":"{body id: {name, color, hidden}}","additionalProperties":true},"delete":{"type":"boolean","description":"delete the component"}}"##,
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
        name: "joint_add", group: "assembly",
        doc: "Joins two instances: side b moves so that its point and axis meet those of side a. A side is {\"on\": instance, \"ref\": reference}. A flat face gives its middle and outward normal, a hole or round edge its centre and axis. By default the two axes point against each other, as when faces touch; flip: true makes them point the same way. Leave 'on' out to join to the assembly itself. Types: rigid, revolute (rot), slider (z), cylindrical (rot, z), pin_slot (rot, x), planar (rot, x, y), ball (rx, ry, rot). Ground at least one instance with fixed. Couplings tie two joints so that b follows a: gear (teeth: [za, zb] or ratio; turns the other way unless reverse), belt (d: [da, db] or ratio), rack (d: pinion pitch diameter; a turns, b slides), screw (lead per turn); give 'a' and 'b' as joint names.",
        props: r#"{"doc":null,"assembly":{"type":"string","description":"component that holds the instances; default: the root"},"type":{"type":"string","enum":["rigid","revolute","slider","cylindrical","pin_slot","planar","ball","gear","belt","rack","screw"],"description":"default rigid"},"a":{"description":"{on, ref}: the side that stays; for a coupling the driving joint"},"b":{"description":"{on, ref}: the side that moves; for a coupling the driven joint"},"ratio":{"description":"coupling: how far b moves per unit of a"},"teeth":{"type":"array","description":"gear: [teeth of a, teeth of b]"},"d":{"description":"belt: [diameter a, diameter b]; rack: pinion pitch diameter"},"lead":{"description":"screw: mm per turn"},"reverse":{"type":"boolean","description":"coupling: the other direction"},"offset":{"description":"gap along the axis, or [x,y,z]"},"angle":{"description":"fixed turn about the axis in degrees"},"flip":{"type":"boolean","description":"axes point the same way"},"rot":{"description":"current rotation"},"x":{"description":"current shift"},"y":{"description":"current shift"},"z":{"description":"current slide"},"rx":{"description":"ball tilt"},"ry":{"description":"ball tilt"},"limits":{"type":"object","description":"{rot:[0,90], z:[0,null]}","additionalProperties":true},"locked":{"type":"boolean","description":"hold the current values"},"name":{"type":"string","description":"joint name"}}"#,
        required: &["a", "b"], read: false, run: joint_add,
    },
    Tool {
        name: "joint_edit", group: "assembly", doc: "Moves a joint (rot, x, y, z), changes its settings, or deletes it. In a closed chain of joints the others follow.",
        props: r#"{"doc":null,"joint":{"type":"string","description":"joint id or name"},"type":{"type":"string","description":"new type"},"a":{"type":"object","description":"new first side"},"b":{"type":"object","description":"new second side"},"offset":{"description":"gap or [x,y,z]"},"angle":{"description":"fixed turn"},"flip":{"type":"boolean","description":"axes point the same way"},"rot":{"description":"rotation in degrees"},"x":{"description":"shift"},"y":{"description":"shift"},"z":{"description":"slide"},"rx":{"description":"tilt"},"ry":{"description":"tilt"},"limits":{"type":"object","description":"limits","additionalProperties":true},"locked":{"type":"boolean","description":"hold it"},"name":{"type":"string","description":"new name"},"delete":{"type":"boolean","description":"delete it"},"label":{"type":"string","description":"name of this change in the history"}}"#,
        required: &["joint"], read: false, run: joint_edit,
    },
    Tool {
        name: "motion", group: "assembly",
        doc: "Motion study: drives a joint (or a parameter) through a range in steps, with couplings and closed loops following, and tells how far each part travels and which parts run into each other, at which values. Nothing in the model changes. 'save' keeps it in the document: the app and the web view can then play it. Run a kept one by 'name'.",
        props: r#"{"doc":null,"component":null,"action":{"type":"string","enum":["run","save","list","delete"],"description":"default run"},"joint":{"type":"string","description":"joint to drive"},"freedom":{"type":"string","description":"rot, x, y or z; default the joint's first"},"param":{"type":"string","description":"drive a parameter instead (joints follow, shapes are not rebuilt)"},"from":{"description":"start value; default the lower limit, or 0 for turns"},"to":{"description":"end value; default the upper limit, or a full turn"},"steps":{"type":"integer","description":"default 24"},"check":{"type":"boolean","description":"look for collisions; default true for run"},"min_volume":{"type":"number","description":"smallest overlap that counts, mm3, default 0.01"},"name":{"type":"string","description":"name to keep it under, or of a kept motion"},"seconds":{"type":"number","description":"playing time, default 4"},"frames":{"type":"boolean","description":"also return the placements per step"}}"#,
        required: &[], read: false, run: motion,
    },
    Tool {
        name: "explode", group: "assembly",
        doc: "Exploded views kept in the document: steps that each move some parts of an assembly by [x,y,z], one after another, for assembly instructions. 'auto' makes one step per part, pulled away from the middle by that many times its distance. The window plays a kept view step by step; drawing with 'explode' draws the parts where it leaves them. Without steps it shows a kept view: what moves where after 'step' steps.",
        props: r#"{"doc":null,"component":null,"action":{"type":"string","enum":["save","show","list","delete"],"description":"default save with steps or auto, else show"},"name":{"type":"string","description":"name of the view"},"steps":{"type":"array","items":{"type":"object"},"description":"[{parts: [instance names], move: [x,y,z], note}]"},"auto":{"type":"number","description":"make the steps: how far apart, as times the distance from the middle"},"step":{"type":"number","description":"show: after how many steps; default all"}}"#,
        required: &[], read: false, run: explode,
    },
    Tool { name: "bom", group: "assembly", doc: "Parts list: quantities, materials, volumes, masses.", props: r#"{"doc":null,"component":null}"#, required: &[], read: true, run: bom },
];
