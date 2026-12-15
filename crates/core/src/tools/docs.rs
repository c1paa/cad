//! Documents, files, history, parameters.
use super::*;
use crate::doc::{now_ms, pack, unpack, META};
use std::path::{Path, PathBuf};

pub fn expand(p: &str) -> PathBuf {
    if let Some(r) = p.strip_prefix("~/") {
        if let Ok(h) = std::env::var("HOME") {
            return Path::new(&h).join(r);
        }
    }
    PathBuf::from(p)
}

pub fn overview(snap: &Snap, d: &Doc, full: bool, only: Option<&str>) -> Value {
    let v = &snap.view;
    let comps: Vec<Value> = v
        .comps
        .values()
        .filter(|c| only.is_none_or(|o| o == c.id))
        .map(|c| {
            let mut o = json!({"id": c.id, "name": c.name});
            if !c.material.is_empty() {
                o["material"] = json!(c.material);
            }
            if !c.note.is_empty() {
                o["note"] = json!(c.note);
            }
            if let Some((who, note)) = d.claims.lock().get(&c.id) {
                o["claimed_by"] = json!(who);
                if !note.is_empty() {
                    o["claim_note"] = json!(note);
                }
            }
            let r = snap.results.get(&c.id);
            let st = |id: &str| r.and_then(|r| r.status.iter().find(|s| s.id == id));
            if full {
                o["features"] = Value::Array(
                    c.features
                        .iter()
                        .map(|f| {
                            let s = st(&f.id);
                            let mut x = json!({"id": f.id, "type": f.ty, "name": f.name, "params": f.p});
                            if let Some(s) = s.filter(|s| s.state != "ok") {
                                x["state"] = json!(s.state);
                                if !s.messages.is_empty() {
                                    x["messages"] = json!(s.messages);
                                }
                            }
                            if f.ty == "sketch" {
                                x["entities"] = json!(f.ents.len());
                                if let Some(k) = r.and_then(|r| r.state.sketches.get(&f.id)) {
                                    x["dof"] = json!(k.solved.dof);
                                }
                            }
                            x
                        })
                        .collect(),
                );
            } else {
                o["features"] = json!(c.features.len());
                let bad: Vec<&str> = r.map_or(vec![], |r| r.status.iter().filter(|s| s.state == "error").map(|s| s.id.as_str()).collect());
                if !bad.is_empty() {
                    o["errors_in"] = json!(bad);
                }
            }
            if let Some(r) = r {
                o["bodies"] = Value::Array(r.state.bodies.iter().take(50).map(|b| body_info(c, b)).collect());
            }
            if !c.instances.is_empty() {
                let pl = snap.placed.get(&c.id);
                o["instances"] = Value::Array(
                    c.instances
                        .iter()
                        .map(|i| {
                            let (at, rot) = pl.and_then(|p| p.xf.get(&i.id)).map_or((i.at, i.rot), crate::asm::xf_euler);
                            let mut x = json!({"id": i.id, "name": i.name, "component": i.comp, "at": at.map(r4), "rot": rot.map(r4)});
                            if i.fixed {
                                x["fixed"] = json!(true);
                            }
                            if i.hidden {
                                x["hidden"] = json!(true);
                            }
                            x
                        })
                        .collect(),
                );
            }
            if !c.joints.is_empty() {
                let pr = snap.placed.get(&c.id).map(|p| p.problems.clone()).unwrap_or_default();
                o["joints"] = Value::Array(
                    c.joints
                        .iter()
                        .map(|j| {
                            let mut x = json!({"id": j.id, "name": j.name, "type": j.ty, "params": j.p});
                            if let Some(p) = pr.get(&j.id) {
                                x["problem"] = json!(p);
                            }
                            x
                        })
                        .collect(),
                );
            }
            o
        })
        .collect();
    let params: Vec<Value> = v
        .params
        .iter()
        .map(|p| {
            let mut o = json!({"name": p.name, "expr": p.expr});
            match snap.scope.vals.get(&p.name) {
                Some(Ok(x)) => o["value"] = json!(r4(*x)),
                Some(Err(e)) => o["error"] = json!(e),
                None => {}
            }
            if !p.note.is_empty() {
                o["note"] = json!(p.note);
            }
            o
        })
        .collect();
    let mut o = json!({"doc": d.id, "name": v.name, "file": *d.path.lock(), "units": {"length": v.units, "angle": v.angle_units, "decimals": v.decimals}, "params": params, "components": comps});
    let open: Vec<&Value> = v.comments.iter().filter(|c| c["resolved"] != true).collect();
    if !open.is_empty() {
        o["open_comments"] = json!(open);
    }
    o
}

fn doc_new(c: &Cx, a: &Value) -> R<Reply> {
    let name = a["name"].as_str().unwrap_or("Untitled");
    let path = a["path"].as_str().map(|p| {
        let p = expand(p);
        if p.is_dir() { p.join(format!("{name}.tenon")) } else if p.extension().is_none() { p.with_extension("tenon") } else { p }
    });
    if let Some(p) = path.as_ref().and_then(|p| p.parent()).filter(|p| !p.as_os_str().is_empty()) {
        std::fs::create_dir_all(p).map_err(|e| format!("{}: {e}", p.display()))?;
    }
    let d = c.e.new_doc(name, path)?;
    *c.s.doc.lock() = Some(d.id.clone());
    Ok(json!({"doc": d.id, "name": name, "file": *d.path.lock(), "root_component": ROOT}).into())
}

fn doc_open(c: &Cx, a: &Value) -> R<Reply> {
    let p = expand(a["path"].as_str().unwrap_or(""));
    if p.extension().is_some_and(|e| !e.eq_ignore_ascii_case("tenon")) {
        return Err("doc_open reads .tenon files; use import_file for other formats".into());
    }
    let d = c.e.open(&p)?;
    *c.s.doc.lock() = Some(d.id.clone());
    Ok(overview(&d.snap(), &d, false, None).into())
}

fn doc_list(c: &Cx, _: &Value) -> R<Reply> {
    let docs = c.e.docs.read();
    let l: Vec<Value> = docs
        .values()
        .map(|d| {
            let s = d.snap();
            json!({"doc": d.id, "name": s.view.name, "file": *d.path.lock(), "components": s.view.comps.len(), "claims": *d.claims.lock()})
        })
        .collect();
    let agents: Vec<Value> = c.e.agents.lock().iter().map(|(n, t)| json!({"name": n, "idle_s": t.elapsed().as_secs()})).collect();
    let mut drafts = vec![];
    if let Ok(r) = std::fs::read_dir(c.e.dir.join("drafts")) {
        for f in r.flatten().filter(|f| f.path().extension().is_some_and(|e| e == "tenon")) {
            let id = f.path().file_stem().unwrap_or_default().to_string_lossy().into_owned();
            if !docs.contains_key(&id) {
                drafts.push(json!(f.path()));
            }
        }
    }
    Ok(json!({"open": l, "agents": agents, "unsaved_drafts": drafts, "you": c.s.agent}).into())
}

fn doc_overview(c: &Cx, a: &Value) -> R<Reply> {
    let d = c.doc(a)?;
    let s = d.snap();
    let only = if a["component"].is_null() { None } else { Some(comp_id(&s.view, a)?) };
    Ok(overview(&s, &d, a["full"].as_bool().unwrap_or(only.is_some()), only.as_deref()).into())
}

fn doc_save(c: &Cx, a: &Value) -> R<Reply> {
    let d = c.doc(a)?;
    match a["path"].as_str() {
        Some(p) => {
            let mut p = expand(p);
            if p.is_dir() {
                p = p.join(format!("{}.tenon", d.snap().view.name));
            } else if p.extension().is_none() {
                p = p.with_extension("tenon");
            }
            if p.exists() && *d.path.lock() != std::fs::canonicalize(&p).ok() && a["overwrite"].as_bool() != Some(true) {
                return Err(format!("{} already exists; pass overwrite: true to replace it", p.display()));
            }
            c.e.save_as(&d, &p)?;
        }
        None => c.e.save(&d)?,
    }
    if let Some(n) = a["name"].as_str() {
        c.e.edit(&d, "rename document", c.by(), |_, _| Ok((vec![set(META, "name", json!(n))], ())))?;
    }
    Ok(json!({"file": d.path.lock().clone().unwrap_or_else(|| c.e.draft_path(&d)), "draft": d.path.lock().is_none()}).into())
}

/// An own copy of a document, for instance of one that may only be looked at.
fn doc_copy(c: &Cx, a: &Value) -> R<Reply> {
    let d = c.doc(a)?;
    let mut s = d.store.lock().clone();
    s.id = crate::doc::rand_id(12);
    let name = a["name"].as_str().map_or_else(|| format!("{} copy", d.snap().view.name), String::from);
    s.commit("name", c.by(), vec![set(META, "name", json!(name))]);
    let n = c.e.insert_doc(s, None);
    n.touch();
    if let Some(p) = a["path"].as_str() {
        let mut p = expand(p);
        if p.is_dir() {
            p = p.join(format!("{name}.tenon"));
        }
        if p.exists() {
            return Err(format!("{} already exists", p.display()));
        }
        c.e.save_as(&n, &p)?;
    }
    *c.s.doc.lock() = Some(n.id.clone());
    Ok(json!({"doc": n.id, "name": name, "file": *n.path.lock()}).into())
}

fn doc_close(c: &Cx, a: &Value) -> R<Reply> {
    let d = c.doc(a)?;
    c.e.close(&d)?;
    Ok(json!({"closed": d.snap().view.name}).into())
}

fn doc_merge(c: &Cx, a: &Value) -> R<Reply> {
    let d = c.doc(a)?;
    let o = crate::engine::read_store(&expand(a["path"].as_str().unwrap_or("")), &c.e.actor)?;
    if o.id != d.id {
        return Err("this file is a different document, not a copy of this one. Use import_file to bring its components in".into());
    }
    let n = c.e.merge(&d, &o, "merge another copy");
    let s = d.snap();
    let bad: Vec<Value> = s.results.iter().flat_map(|(c, r)| r.status.iter().filter(|s| s.state == "error").map(move |s| json!({"component": c, "feature": s.id, "message": s.messages.first()}))).collect();
    Ok(json!({"changes_taken": n, "features_with_errors": bad}).into())
}

fn undo(c: &Cx, a: &Value) -> R<Reply> {
    let d = c.doc(a)?;
    let redo = a["redo"].as_bool().unwrap_or(false);
    let n = a["steps"].as_u64().unwrap_or(1).clamp(1, 100);
    let mut done = vec![];
    for _ in 0..n {
        match c.e.undo(&d, c.by(), redo) {
            Ok(l) => done.push(l),
            Err(e) if done.is_empty() => return Err(e),
            Err(_) => break,
        }
    }
    Ok(json!({(if redo { "redone" } else { "undone" }): done}).into())
}

fn history(c: &Cx, a: &Value) -> R<Reply> {
    let d = c.doc(a)?;
    let n = a["limit"].as_u64().unwrap_or(30) as usize;
    let now = now_ms();
    let l: Vec<Value> = d.log.lock().iter().rev().take(n).map(|l| json!({"ago_s": now.saturating_sub(l.time) / 1000, "by": l.by, "what": l.label, "objects": l.objects.iter().take(8).collect::<Vec<_>>()})).collect();
    Ok(json!({"history": l}).into())
}

fn version(c: &Cx, a: &Value) -> R<Reply> {
    let d = c.doc(a)?;
    let name = a["name"].as_str().unwrap_or("");
    match a["action"].as_str().unwrap_or("list") {
        "save" => {
            if name.is_empty() {
                return Err("a version needs a 'name'".into());
            }
            let id = super::branch::save_version(c, &d, name, None)?;
            Ok(json!({"version": id, "name": name}).into())
        }
        "restore" => {
            let s = d.snap();
            let v = s.view.versions.iter().find(|v| v["id"] == name || v["name"] == name).ok_or_else(|| format!("no version '{name}'"))?.clone();
            let n = super::branch::restore(c, &d, &v)?;
            Ok(json!({"restored": v["name"], "changes": n}).into())
        }
        "list" => Ok(json!({"versions": d.snap().view.versions}).into()),
        "compare" => {
            if name.is_empty() {
                return Err("compare needs 'name': the version to compare with; 'with' is the other side, default the document now".into());
            }
            Ok(super::branch::compare_versions(c, &d, name, a["with"].as_str().unwrap_or("")).map(Reply::from)?)
        }
        x => Err(format!("unknown action '{x}' (save, restore, list, compare)")),
    }
}

/// Length units a document may show, with millimetres in one.
pub const LENGTH_UNITS: &[(&str, f64)] = &[("mm", 1.0), ("cm", 10.0), ("m", 1000.0), ("in", 25.4), ("ft", 304.8)];

/// The units the window shows and reads bare numbers in. Geometry and tool arguments stay in millimetres and degrees.
fn doc_units(c: &Cx, a: &Value) -> R<Reply> {
    let d = c.doc(a)?;
    let mut sets = vec![];
    if let Some(l) = a["length"].as_str() {
        if !LENGTH_UNITS.iter().any(|u| u.0 == l) {
            return Err(format!("unknown length unit '{l}': use one of mm, cm, m, in, ft"));
        }
        sets.push(set(META, "units", json!(l)));
    }
    if let Some(g) = a["angle"].as_str() {
        if g != "deg" && g != "rad" {
            return Err(format!("unknown angle unit '{g}': use deg or rad"));
        }
        sets.push(set(META, "angle_units", json!(g)));
    }
    if !a["decimals"].is_null() {
        let n = a["decimals"].as_u64().filter(|n| *n <= 6).ok_or("decimals is a whole number from 0 to 6")?;
        sets.push(set(META, "decimals", json!(n)));
    }
    if !sets.is_empty() {
        let label = format!("units {}", [a["length"].as_str(), a["angle"].as_str()].into_iter().flatten().collect::<Vec<_>>().join(", ")).trim().to_string();
        c.e.edit(&d, &label, c.by(), |_, _| Ok((sets, ())))?;
    }
    let v = d.snap().view.clone();
    Ok(json!({"length": v.units, "angle": v.angle_units, "decimals": v.decimals, "note": "tools still read bare numbers as mm and degrees; write \"2 in\" for other units"}).into())
}

fn params_set(c: &Cx, a: &Value) -> R<Reply> {
    let d = c.doc(a)?;
    let empty = Map::new();
    let mut m = a["set"].as_object().unwrap_or(&empty).clone();
    // m.<name>: null deletes a kept measurement (decisions/0026); they cannot be set like parameters
    for k in m.keys().filter(|k| k.starts_with(crate::measure::PREFIX)).cloned().collect::<Vec<_>>() {
        let n = &k[crate::measure::PREFIX.len()..];
        if !m[&k].is_null() {
            return Err(format!("{k} is a kept measurement, not a parameter: measure it again with measure {{a, b, keep: \"{n}\"}}, or delete it with \"{k}\": null"));
        }
        super::measures::remove(c, &d, n)?;
        m.remove(&k);
    }
    let m = &m;
    let notes = a["notes"].as_object().unwrap_or(&empty);
    let ren = a["rename"].as_object().unwrap_or(&empty);
    if !m.is_empty() || !notes.is_empty() || !ren.is_empty() {
        let mvals: Vec<(String, String)> = d.snap().scope.vals.iter().filter(|(k, _)| k.starts_with(crate::measure::PREFIX)).map(|(k, v)| (k.clone(), v.as_ref().map_or("0".to_string(), |x| format!("{x}")))).collect();
        let label = if ren.is_empty() { format!("set {}", m.keys().chain(notes.keys()).take(4).cloned().collect::<Vec<_>>().join(", ")) } else { format!("rename {}", ren.iter().take(4).map(|(a, b)| format!("{a} to {}", b.as_str().unwrap_or(""))).collect::<Vec<_>>().join(", ")) };
        c.e.edit(&d, &label, c.by(), |s, v| {
            let mut sets = vec![];
            // renames come first: 'set' and 'notes' of the same call already use the new names
            let mut params = v.params.clone();
            for (old, new) in ren {
                let new = new.as_str().ok_or_else(|| format!("rename: the new name of '{old}' must be a string"))?;
                let p = params.iter().find(|p| p.name == *old).ok_or_else(|| format!("rename: no parameter '{old}'. Parameters: {}", params.iter().map(|p| p.name.as_str()).collect::<Vec<_>>().join(", ")))?;
                if !crate::expr::is_name(new) {
                    return Err(format!("rename: '{new}' cannot be a parameter name: use letters, digits and _, start with a letter, and avoid unit names"));
                }
                if params.iter().any(|q| q.name == new) {
                    return Err(format!("rename: there already is a parameter '{new}': delete it or choose another name"));
                }
                sets.push(set(&p.id, "name", json!(new)));
                let id = p.id.clone();
                params.iter_mut().filter(|p| p.id == id).for_each(|p| p.name = new.to_string());
            }
            let v = &crate::doc::View { params, ..v.clone() };
            let mut defs: Vec<(String, String)> = v.params.iter().map(|p| (p.name.clone(), p.expr.clone())).collect();
            // named sketch dimensions (s1.width) can be used too
            defs.extend(crate::refs::dim_defs(v, None).into_iter().filter(|d| !v.params.iter().any(|p| p.name == d.0)));
            let mut taken = vec![];
            let mut pos = v.params.last().map_or(String::new(), |p| p.pos.clone());
            for (n, x) in m {
                let cur = v.params.iter().find(|p| p.name == *n);
                if x.is_null() {
                    let p = cur.ok_or_else(|| format!("no parameter '{n}'"))?;
                    let used = v.comps.values().flat_map(|c| &c.features).find(|f| serde_json::to_string(&**f).unwrap_or_default().split(|c: char| !c.is_alphanumeric() && c != '_').any(|w| w == n));
                    if let Some(f) = used {
                        return Err(format!("parameter '{n}' is used by {} ({})", f.name, f.id));
                    }
                    sets.push(set(&p.id, "_del", json!(true)));
                    defs.retain(|d| d.0 != *n);
                    continue;
                }
                let ok = n.chars().next().is_some_and(|c| c.is_alphabetic() || c == '_') && n.chars().all(|c| c.is_alphanumeric() || c == '_');
                if !ok || crate::expr::idents(&format!("1 {n}")).is_empty() || n == "pi" {
                    return Err(format!("'{n}' cannot be a parameter name: use letters, digits and _, and avoid unit names"));
                }
                let e = x.as_str().map_or_else(|| x.to_string(), String::from);
                defs.retain(|d| d.0 != *n);
                defs.push((n.clone(), e.clone()));
                match cur {
                    Some(p) => sets.push(set(&p.id, "expr", json!(e))),
                    None => {
                        let id = s.new_id("v", &taken);
                        taken.push(id.clone());
                        pos = crate::doc::between(&pos, None);
                        sets.extend([set(&id, "kind", json!("param")), set(&id, "name", json!(n)), set(&id, "expr", json!(e)), set(&id, "pos", json!(pos))]);
                    }
                }
            }
            for (n, t) in notes {
                if let Some(p) = v.params.iter().find(|p| p.name == *n) {
                    sets.push(set(&p.id, "note", t.clone()));
                } else if let Some(i) = sets.iter().position(|x| x.1 == "name" && x.2 == json!(n)) {
                    let id = sets[i].0.clone();
                    sets.push(set(&id, "note", t.clone()));
                }
            }
            // kept measurements as they are now (decisions/0026); a lost one does not stop a parameter from using it
            let mut defs = defs.clone();
            defs.extend(mvals.iter().cloned());
            let sc = crate::expr::Scope::new(&defs);
            for n in m.keys() {
                if let Some(Err(e)) = sc.vals.get(n) {
                    return Err(format!("{n}: {e}"));
                }
            }
            Ok((sets, ()))
        })?;
    }
    let s = d.snap();
    let o = overview(&s, &d, false, Some("-"));
    let bad: Vec<Value> = s.results.iter().flat_map(|(c, r)| r.status.iter().filter(|s| s.state == "error").map(move |s| json!({"component": c, "feature": s.id, "message": s.messages.first()}))).collect();
    let mut r = json!({"params": o["params"]});
    let ms = crate::measure::list(&s, None);
    if ms.iter().any(|m| m["state"] != "ok") {
        r["hint"] = json!("a lost measurement names a face or edge that no longer exists: keep it again with the same name and new references, or delete it with m.<name>: null");
    }
    if !ms.is_empty() {
        r["measurements"] = json!(ms);
    }
    if !bad.is_empty() {
        r["features_with_errors"] = json!(bad);
    }
    Ok(r.into())
}

fn import_file(c: &Cx, a: &Value) -> R<Reply> {
    let p = expand(a["path"].as_str().unwrap_or(""));
    let d = match c.doc(a) {
        Ok(d) if a["new_doc"].as_bool() != Some(true) => d,
        Err(e) if !a["doc"].is_null() => return Err(e),
        _ => {
            let d = c.e.new_doc(&p.file_stem().map_or("Imported".into(), |s| s.to_string_lossy().into_owned()), None)?;
            *c.s.doc.lock() = Some(d.id.clone());
            d
        }
    };
    crate::import::import(c.e, &d, &p, a, c.by()).map(Into::into)
}

fn export_file(c: &Cx, a: &Value) -> R<Reply> {
    let d = c.doc(a)?;
    let s = d.snap();
    let comp = comp_id(&s.view, a)?;
    crate::export::export(&s, &comp, &expand(a["path"].as_str().unwrap_or("")), a).map(Into::into)
}

fn comment(c: &Cx, a: &Value) -> R<Reply> {
    let d = c.doc(a)?;
    if let Some(id) = a["resolve"].as_str() {
        c.e.edit(&d, "resolve comment", c.by(), |_, v| {
            if !v.comments.iter().any(|x| x["id"] == id) {
                return Err(format!("no comment '{id}'"));
            }
            Ok((vec![set(id, "resolved", json!(true))], ()))
        })?;
    }
    if let Some(t) = a["text"].as_str() {
        c.e.edit(&d, "comment", c.by(), |s, _| {
            let id = s.new_id("note", &[]);
            Ok((vec![set(&id, "kind", json!("comment")), set(&id, "text", json!(t)), set(&id, "by", json!(c.by())), set(&id, "time", json!(now_ms())), set(&id, "on", a["on"].clone())], ()))
        })?;
    }
    Ok(json!({"comments": d.snap().view.comments}).into())
}

// kept here so that the format of packed data stays in one module
#[allow(dead_code)]
pub fn repack(b: &str) -> R<String> {
    unpack(b).map(|v| pack(&v))
}

pub static TOOLS: &[Tool] = &[
    Tool { name: "doc_list", group: "documents", doc: "Lists open documents, agents at work and unsaved drafts. A good first call.", props: "{}", required: &[], read: true, run: doc_list },
    Tool {
        name: "doc_new", group: "documents",
        doc: "Creates a document and makes it current. Every change is saved at once; without a path it stays a draft until doc_save.",
        props: r#"{"name":{"type":"string","description":"document name"},"path":{"type":"string","description":"file or folder to save to, ~ works"}}"#,
        required: &["name"], read: false, run: doc_new,
    },
    Tool { name: "doc_open", group: "documents", doc: "Opens a .tenon file and makes it current.", props: r#"{"path":{"type":"string","description":"file path"}}"#, required: &["path"], read: false, run: doc_open },
    Tool {
        name: "doc_overview", group: "documents",
        doc: "Structure of a document: parameters, components with features, bodies, instances and joints, errors and open comments. Pass a component for its full feature list.",
        props: r#"{"doc":null,"component":{"type":"string","description":"only this component, in full detail"},"full":{"type":"boolean","description":"all features with parameters"}}"#,
        required: &[], read: true, run: doc_overview,
    },
    Tool { name: "doc_save", group: "documents", doc: "Saves a draft to a file, saves a copy under a new path, or renames the document. Ordinary changes are saved automatically.", props: r#"{"doc":null,"path":{"type":"string","description":"file or folder"},"name":{"type":"string","description":"new document name"},"overwrite":{"type":"boolean","description":"replace an existing file"}}"#, required: &[], read: false, run: doc_save },
    Tool { name: "doc_copy", group: "documents", doc: "Makes an independent copy of a document and continues in it. Works for documents that may only be viewed.", props: r#"{"doc":null,"name":{"type":"string","description":"name of the copy"},"path":{"type":"string","description":"file or folder; without it a draft"}}"#, required: &[], read: false, run: doc_copy },
    Tool { name: "doc_close", group: "documents", doc: "Saves and closes a document.", props: r#"{"doc":null}"#, required: &[], read: false, run: doc_close },
    Tool {
        name: "doc_merge", group: "documents",
        doc: "Merges another copy of the same document (a branch edited elsewhere) into the open one. Changes to different things are all kept; for the same field the later one wins.",
        props: r#"{"doc":null,"path":{"type":"string","description":"the other copy"}}"#, required: &["path"], read: false, run: doc_merge,
    },
    Tool { name: "undo", group: "documents", doc: "Undoes your own last changes; work of others stays.", props: r#"{"doc":null,"steps":{"type":"integer","description":"how many, default 1"},"redo":{"type":"boolean","description":"redo instead"}}"#, required: &[], read: false, run: undo },
    Tool { name: "history", group: "documents", doc: "Recent changes: who did what.", props: r#"{"doc":null,"limit":{"type":"integer","description":"default 30"}}"#, required: &[], read: true, run: history },
    Tool { name: "version", group: "documents", doc: "Named versions of a document: save one before a risky change, list them, restore one, or compare one with another or with the document now: features and parameters that changed, and the geometry (volume added and removed, size, faces).", props: r#"{"doc":null,"action":{"type":"string","enum":["save","list","restore","compare"],"description":"default list"},"name":{"type":"string","description":"version name or id"},"with":{"type":"string","description":"compare: the other version; default the document now"}}"#, required: &[], read: false, run: version },
    Tool {
        name: "doc_units", group: "documents",
        doc: "Shows or sets the units and decimals the window shows and reads typed numbers in; tool arguments and geometry stay in mm and degrees.",
        props: r#"{"doc":null,"length":{"type":"string","enum":["mm","cm","m","in","ft"],"description":"window length unit"},"angle":{"type":"string","enum":["deg","rad"],"description":"window angle unit"},"decimals":{"type":"integer","description":"digits shown after the point, 0..6"}}"#,
        required: &[], read: false, run: doc_units,
    },
    Tool {
        name: "params_set", group: "documents",
        doc: "Creates, changes, renames or deletes (null) named parameters; returns all. Values are expressions with units: 40, \"2 in\", \"width/2 - wall\". Renaming rewrites every expression that uses the name, in the same undo step, and the reply lists them in 'rewritten_expressions'. Expressions may also use named sketch dimensions: s1.width.",
        props: r#"{"doc":null,"set":{"type":"object","description":"{name: expression or null}","additionalProperties":true},"rename":{"type":"object","description":"{old name: new name}; done before 'set' and 'notes'","additionalProperties":{"type":"string"}},"notes":{"type":"object","description":"{name: what it is for}","additionalProperties":{"type":"string"}}}"#,
        required: &[], read: false, run: params_set,
    },
    Tool {
        name: "import_file", group: "documents",
        doc: "Imports a model. With history: FreeCAD .FCStd, Fusion timeline .json (from the Tenon add-in for Fusion, or the Fusion 360 Gallery format), Onshape feature list .json. Geometry: STEP, IGES, BREP, STL, OBJ, 3MF; meshes are repaired (holes filled, triangles turned the right way) and closed ones become solids with flat areas as single faces. A 2D DXF drawing becomes a sketch ('plane' says where). Other .tenon documents bring their components. For STEP parts, recognize_features can rebuild editable features.",
        props: r#"{"doc":null,"path":{"type":"string","description":"file path"},"into":{"type":"string","description":"component that receives the import; default: the root"},"new_doc":{"type":"boolean","description":"always start a new document"},"recognize":{"type":"boolean","description":"run feature recognition on imported STEP solids"},"plane":{"type":"string","description":"DXF: plane of the sketch, default XY"},"repair":{"type":"boolean","description":"meshes: false keeps them exactly as they are"}}"#,
        required: &["path"], read: false, run: import_file,
    },
    Tool {
        name: "export_file", group: "documents",
        doc: "Exports by extension: step iges brep stl 3mf obj glb; html (one-page viewer); svg pdf dxf (drawing sheet; with 'sketch' or 'face' the bare outline at real size). 3D geometry export is refused if the requested model is still computing or has a failed feature. Use doc_save to keep editable work.",
        props: r#"{"doc":null,"component":null,"path":{"type":"string","description":"output file"},"bodies":{"type":"array","items":{"type":"string"},"description":"only these bodies"},"quality":{"type":"number","description":"mesh fineness, default 2"},"hidden":{"type":"boolean","description":"include hidden bodies"},"sketch":{"type":"string","description":"sketch to export as outline"},"face":{"description":"flat face to export as outline"},"size":{"type":"string","description":"sheet size A4..A1"},"projection":{"type":"string","enum":["first","third"],"description":"drawing projection"},"note":{"type":"string","description":"text on the drawing"}}"#,
        required: &["path"], read: true, run: export_file,
    },
    Tool { name: "comment", group: "documents", doc: "Leaves a note for people and other agents, optionally on a feature or component, resolves one, and lists all.", props: r#"{"doc":null,"text":{"type":"string","description":"new comment"},"on":{"type":"string","description":"id it belongs to"},"resolve":{"type":"string","description":"comment id to resolve"}}"#, required: &[], read: false, run: comment },
];
