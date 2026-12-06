//! Parts in documents of their own: taken out of an assembly and linked back, brought back in, inserted from elsewhere.
//! Configurations: named sets of parameter values and switched off features, chosen per document or per linked part.
use super::*;
use crate::doc::{between, Store, META};
use std::path::{Path, PathBuf};

fn rel(base: Option<&Path>, p: &Path) -> String {
    let b = base.and_then(|b| std::fs::canonicalize(b).ok());
    let p = std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
    match b.as_deref().and_then(|b| p.strip_prefix(b).ok()) {
        Some(r) => r.to_string_lossy().into_owned(),
        None => p.to_string_lossy().into_owned(),
    }
}

/// Every field of an object, for copying it.
fn fields(s: &Store, o: &str) -> Vec<(String, Value)> {
    s.objs
        .get(o)
        .map(|f| {
            f.iter()
                .filter(|(_, v)| !v.0.is_null())
                .map(|(k, v)| (k.clone(), v.0.clone()))
                .collect()
        })
        .unwrap_or_default()
}

/// Objects a component needs besides its features: parameters, plugins, the data of imports.
fn needs(s: &Store, feats: &[String]) -> (Vec<String>, Vec<String>, Vec<String>) {
    let text: String = feats
        .iter()
        .map(|f| serde_json::to_string(&fields(s, f)).unwrap_or_default())
        .collect();
    let words: std::collections::HashSet<&str> = text
        .split(|c: char| !c.is_alphanumeric() && c != '_')
        .collect();
    let v = s.view();
    // parameters, and those they use in turn
    let mut ps: Vec<String> = vec![];
    let mut todo: Vec<String> = v
        .params
        .iter()
        .filter(|p| words.contains(p.name.as_str()))
        .map(|p| p.name.clone())
        .collect();
    while let Some(n) = todo.pop() {
        if ps.contains(&n) {
            continue;
        }
        if let Some(p) = v.params.iter().find(|p| p.name == n) {
            todo.extend(
                crate::expr::idents(&p.expr)
                    .into_iter()
                    .filter(|i| v.params.iter().any(|q| q.name == *i)),
            );
            ps.push(n);
        }
    }
    let params = v
        .params
        .iter()
        .filter(|p| ps.contains(&p.name))
        .map(|p| p.id.clone())
        .collect();
    let plugins = v
        .plugins
        .iter()
        .filter(|(n, _)| words.contains(n.as_str()))
        .map(|(_, x)| x.0.clone())
        .collect();
    let blobs = feats
        .iter()
        .filter_map(|f| {
            s.get(f, "p.blob")
                .and_then(|b| b.as_str())
                .map(String::from)
        })
        .collect();
    (params, plugins, blobs)
}

fn extract(c: &Cx, a: &Value) -> R<Reply> {
    let d = c.doc(a)?;
    let v = d.snap().view.clone();
    let id = comp_id(&v, a)?;
    c.may_edit(&d, &id)?;
    let cm = v.comps.get(&id).ok_or("no such component")?;
    if id == ROOT {
        return Err("the root is the whole document: save a copy instead".into());
    }
    if cm.link.is_object() {
        return Err("this component already lives in another document".into());
    }
    if !cm.instances.is_empty() {
        return Err(
            "this is a subassembly: take out its parts one by one, or save a copy of the document"
                .into(),
        );
    }
    let s = d.store.lock().clone();
    let feats: Vec<String> = cm.features.iter().map(|f| f.id.clone()).collect();
    let (params, plugins, blobs) = needs(&s, &feats);
    let mut n = Store::new(&cm.name, &c.e.actor);
    let mut sets = vec![];
    for f in &feats {
        for (k, x) in fields(&s, f) {
            sets.push((
                f.clone(),
                k.clone(),
                if k == "component" { json!(ROOT) } else { x },
            ));
        }
    }
    for o in params.iter().chain(&plugins) {
        fields(&s, o)
            .into_iter()
            .for_each(|(k, x)| sets.push((o.clone(), k, x)));
    }
    for k in ["color", "material", "note"] {
        if let Some(x) = s.get(&id, k) {
            sets.push((ROOT.into(), k.into(), x.clone()));
        }
    }
    fields(&s, &id)
        .into_iter()
        .filter(|(k, _)| k.starts_with("b."))
        .for_each(|(k, x)| sets.push((ROOT.into(), k, x)));
    for h in &blobs {
        if let Some(b) = s.blobs.get(h) {
            n.blobs.insert(h.clone(), b.clone());
        }
    }
    n.commit("take out of an assembly", c.by(), sets);
    let base = d
        .path
        .lock()
        .as_ref()
        .and_then(|p| p.parent().map(Path::to_path_buf));
    let path = match a["path"].as_str() {
        Some(p) => {
            let p = docs::expand(p);
            if p.is_dir() {
                p.join(format!("{}.tenon", cm.name))
            } else if p.extension().is_none() {
                p.with_extension("tenon")
            } else {
                p
            }
        }
        None => base
            .clone()
            .ok_or("save the assembly first, or give a 'path' for the part")?
            .join(format!("{}.tenon", cm.name.replace(['/', '\\', ':'], "-"))),
    };
    if path.exists() {
        return Err(format!("{} already exists", path.display()));
    }
    let nd = c.e.insert_doc(n, None);
    nd.touch();
    c.e.save_as(&nd, &path)?;
    let link = json!({"file": rel(base.as_deref(), &std::fs::canonicalize(&path).unwrap_or(path.clone())), "doc": nd.id, "comp": ROOT});
    c.e.edit(&d, &format!("take out {}", cm.name), c.by(), |_, _| {
        let mut sets: Vec<_> = feats.iter().map(|f| set(f, "_del", json!(true))).collect();
        sets.push(set(&id, "link", link.clone()));
        Ok((sets, ()))
    })?;
    Ok(json!({"component": id, "document": nd.id, "file": path, "link": link, "note": "the part is now a document of its own and open; changes there appear in the assembly. Bring it back with component_link {action: embed}"}).into())
}

fn embed(c: &Cx, a: &Value) -> R<Reply> {
    let d = c.doc(a)?;
    let v = d.snap().view.clone();
    let id = comp_id(&v, a)?;
    let cm = v.comps.get(&id).ok_or("no such component")?;
    if !cm.link.is_object() {
        return Err("this component is not linked".into());
    }
    let src = c.e.linked_store(&d, &cm.link)?;
    let sv = {
        let mut x = src.view();
        if let Some(cfg) = cm.link["config"].as_str() {
            x.use_config(cfg);
        }
        x
    };
    let from = sv.comp(cm.link["comp"].as_str().unwrap_or(ROOT))?;
    let feats: Vec<String> = from.features.iter().map(|f| f.id.clone()).collect();
    let (params, plugins, blobs) = needs(&src, &feats);
    let scope = sv.scope();
    let mut note = vec![];
    c.e.edit(&d, &format!("bring {} back", cm.name), c.by(), |s, here| {
        let mut sets = vec![];
        // ids taken by something alive here get new ones; references follow
        let mut rename: Vec<(String, String)> = vec![];
        let mut taken = vec![];
        for f in &from.features {
            if s.alive(&f.id) {
                let n = s.new_id("f", &taken);
                taken.push(n.clone());
                rename.push((f.id.clone(), n));
            }
        }
        // parameters: a name that means something else here gets a name of its own
        let mut pren: Vec<(String, String)> = vec![];
        let mut pos = here.params.last().map_or(String::new(), |p| p.pos.clone());
        for p in &params {
            let n = src.str(p, "name");
            let expr = if sv.config.is_empty() {
                src.str(p, "expr")
            } else {
                scope
                    .vals
                    .get(&n)
                    .and_then(|x| x.as_ref().ok())
                    .map_or(src.str(p, "expr"), |x| x.to_string())
            };
            let here_val = here.params.iter().find(|q| q.name == n);
            if here_val.is_some_and(|q| q.expr == expr) {
                continue;
            }
            let name = if here_val.is_some() {
                let base = format!(
                    "{n}_{}",
                    cm.name
                        .chars()
                        .filter(|c| c.is_alphanumeric())
                        .collect::<String>()
                );
                let nn = (1..)
                    .map(|i| {
                        if i == 1 {
                            base.clone()
                        } else {
                            format!("{base}{i}")
                        }
                    })
                    .find(|x| !here.params.iter().any(|q| q.name == *x))
                    .unwrap();
                note.push(format!(
                    "parameter {n} means something else here: the part uses {nn}"
                ));
                pren.push((n.clone(), nn.clone()));
                nn
            } else {
                n.clone()
            };
            pos = between(&pos, None);
            let pid = s.new_id("v", &[]);
            sets.extend([
                set(&pid, "kind", json!("param")),
                set(&pid, "name", json!(name)),
                set(&pid, "expr", json!(expr)),
                set(&pid, "pos", json!(pos)),
            ]);
        }
        // expressions of renamed parameters inside them
        let words = |t: &str| -> String {
            let mut out = String::new();
            let mut w = String::new();
            for ch in t.chars().chain(std::iter::once(' ')) {
                if ch.is_alphanumeric() || ch == '_' {
                    w.push(ch);
                } else {
                    out += pren
                        .iter()
                        .find(|r| r.0 == w)
                        .map_or(w.as_str(), |r| r.1.as_str());
                    w.clear();
                    out.push(ch);
                }
            }
            out.pop();
            out
        };
        for x in sets.iter_mut().filter(|x| x.1 == "expr") {
            if let Some(t) = x.2.as_str() {
                x.2 = json!(words(t));
            }
        }
        let fix = |v: Value| -> Value {
            let v = if pren.is_empty() {
                v
            } else {
                serde_json::from_str(&words(&v.to_string())).unwrap_or(v)
            };
            if rename.is_empty() {
                return v;
            }
            let mut t = v.to_string();
            for (a, b) in &rename {
                t = t.split(a.as_str()).collect::<Vec<_>>().join(b);
            }
            serde_json::from_str(&t).unwrap_or(v)
        };
        for f in &from.features {
            let fid = rename
                .iter()
                .find(|r| r.0 == f.id)
                .map_or(f.id.clone(), |r| r.1.clone());
            for (k, x) in fields(&src, &f.id) {
                sets.push(set(
                    &fid,
                    &k,
                    if k == "component" { json!(id) } else { fix(x) },
                ));
            }
            // an object that was deleted here earlier comes back
            sets.push(set(&fid, "_del", json!(false)));
            // what the configuration switched off stays off
            if f.suppressed {
                sets.push(set(&fid, "suppressed", json!(true)));
            }
        }
        for p in &plugins {
            if !here.plugins.contains_key(&src.str(p, "name")) {
                fields(&src, p)
                    .into_iter()
                    .for_each(|(k, x)| sets.push(set(p, &k, x)));
                sets.push(set(p, "_del", json!(false)));
            }
        }
        for h in &blobs {
            if let Some(b) = src.blobs.get(h) {
                s.blobs.entry(h.clone()).or_insert_with(|| b.clone());
            }
        }
        sets.push(set(&id, "link", Value::Null));
        Ok((sets, ()))
    })?;
    Ok(json!({"component": id, "features": feats.len(), "notes": note}).into())
}

fn link(c: &Cx, a: &Value) -> R<Reply> {
    match a["action"].as_str().unwrap_or("insert") {
        "extract" => extract(c, a),
        "embed" => embed(c, a),
        "insert" => {
            let d = c.doc(a)?;
            let f = a["file"]
                .as_str()
                .ok_or("'insert' needs the 'file' of the other document")?;
            let p = std::fs::canonicalize(docs::expand(f)).map_err(|e| format!("{f}: {e}"))?;
            let st = crate::engine::read_store(&p, "x")?;
            let base = d
                .path
                .lock()
                .as_ref()
                .and_then(|p| p.parent().map(Path::to_path_buf));
            let sv = st.view();
            let comp = sv.comp(a["component"].as_str().unwrap_or(""))?.id.clone();
            if let Some(cfg) = a["config"].as_str() {
                if !sv.configs.iter().any(|x| x["name"] == cfg) {
                    return Err(format!(
                        "'{f}' has no configuration '{cfg}'. It has: {}",
                        sv.configs
                            .iter()
                            .filter_map(|x| x["name"].as_str())
                            .collect::<Vec<_>>()
                            .join(", ")
                    ));
                }
            }
            let name = a["name"].as_str().map(String::from).unwrap_or_else(|| {
                format!(
                    "{}{}",
                    sv.comps[&comp].name,
                    a["config"]
                        .as_str()
                        .map_or(String::new(), |c| format!(" {c}"))
                )
            });
            let mut args = json!({"doc": d.id, "name": name, "parent": a["parent"], "at": a["at"], "rot": a["rot"], "link": {"file": rel(base.as_deref(), &p), "doc": st.id, "comp": comp, "config": a["config"]}});
            if let Some(m) = sv.comps[&comp].material.as_str().into() {
                if !m.is_empty() {
                    args["material"] = json!(m);
                }
            }
            super::call(c.e, c.s, "component_add", &args).map(|r| r)
        }
        "config" => {
            let d = c.doc(a)?;
            let v = d.snap().view.clone();
            let id = comp_id(&v, a)?;
            let mut l = v.comps[&id].link.clone();
            if !l.is_object() {
                return Err("this component is not linked".into());
            }
            l["config"] = a["config"].clone();
            let (_, snap, tx) = c.e.edit(&d, "choose configuration", c.by(), |_, _| {
                Ok((vec![set(&id, "link", l.clone())], ()))
            })?;
            if let Some(e) = snap
                .result(&id)?
                .status
                .iter()
                .find(|s| s.state == "error")
                .and_then(|s| s.messages.first())
                .cloned()
            {
                if let Some(t) = tx {
                    c.e.rollback(&d, c.by(), &t);
                }
                return Err(e);
            }
            Ok(json!({"component": id, "config": a["config"]}).into())
        }
        x => Err(format!(
            "unknown action '{x}' (insert, extract, embed, config)"
        )),
    }
}

fn configure(c: &Cx, a: &Value) -> R<Reply> {
    let d = c.doc(a)?;
    let v = d.snap().view.clone();
    let name = a["name"].as_str().unwrap_or("");
    let list = |v: &crate::doc::View| json!({"active": v.config, "configurations": v.configs.iter().map(|x| json!({"name": x["name"], "params": x["params"], "suppress": x["suppress"]})).collect::<Vec<_>>(), "params": v.params.iter().map(|p| json!({"name": p.name, "expr": p.expr})).collect::<Vec<_>>()});
    match a["action"].as_str().unwrap_or("list") {
        "list" => Ok(list(&v).into()),
        "save" => {
            if name.is_empty() {
                return Err("a configuration needs a 'name'".into());
            }
            let params = a["params"].as_object().cloned().unwrap_or_default();
            for k in params.keys() {
                if !v.params.iter().any(|p| p.name == *k) {
                    return Err(format!(
                        "there is no parameter '{k}': create it with params_set first"
                    ));
                }
            }
            let mut sup = vec![];
            for f in a["suppress"].as_array().into_iter().flatten() {
                sup.push(json!(v.feature(f.as_str().unwrap_or(""), None)?.id));
            }
            let old = v.configs.iter().find(|x| x["name"] == name).cloned();
            c.e.edit(&d, &format!("configuration {name}"), c.by(), |s, _| {
                let id = old
                    .as_ref()
                    .and_then(|x| x["id"].as_str().map(String::from))
                    .unwrap_or_else(|| s.new_id("cfg", &[]));
                let pos = between(
                    v.configs
                        .iter()
                        .filter_map(|x| x["pos"].as_str())
                        .max()
                        .unwrap_or(""),
                    None,
                );
                let mut sets = vec![
                    set(&id, "kind", json!("config")),
                    set(&id, "name", json!(name)),
                    set(&id, "params", Value::Object(params.clone())),
                    set(&id, "suppress", json!(sup)),
                ];
                if old.is_none() {
                    sets.push(set(&id, "pos", json!(pos)));
                }
                Ok((sets, ()))
            })?;
            Ok(list(&d.snap().view).into())
        }
        "use" => {
            if !name.is_empty() && !v.configs.iter().any(|x| x["name"] == name) {
                return Err(format!("no configuration '{name}'"));
            }
            c.e.edit(&d, &format!("use configuration {name}"), c.by(), |_, _| {
                Ok((vec![set(META, "config", json!(name))], ()))
            })?;
            let s = d.snap();
            let bad: Vec<Value> = s.results.iter().flat_map(|(c, r)| r.status.iter().filter(|s| s.state == "error").map(move |s| json!({"component": c, "feature": s.id, "message": s.messages.first()}))).collect();
            let mut o = list(&s.view);
            if !bad.is_empty() {
                o["features_with_errors"] = json!(bad);
            }
            Ok(o.into())
        }
        "delete" => {
            let x = v
                .configs
                .iter()
                .find(|x| x["name"] == name)
                .ok_or_else(|| format!("no configuration '{name}'"))?;
            let id = x["id"].as_str().unwrap_or("").to_string();
            c.e.edit(
                &d,
                &format!("delete configuration {name}"),
                c.by(),
                |_, v| {
                    let mut s = vec![set(&id, "_del", json!(true))];
                    if v.config == name {
                        s.push(set(META, "config", json!("")));
                    }
                    Ok((s, ()))
                },
            )?;
            Ok(list(&d.snap().view).into())
        }
        x => Err(format!("unknown action '{x}' (list, save, use, delete)")),
    }
}

fn variables(c: &Cx, a: &Value) -> R<Reply> {
    let d = c.doc(a)?;
    let f = a["file"]
        .as_str()
        .ok_or("give the 'file' of the document whose parameters to use")?;
    let p = std::fs::canonicalize(docs::expand(f)).map_err(|e| format!("{f}: {e}"))?;
    let st = crate::engine::read_store(&p, "x")?;
    let base: Option<PathBuf> = d
        .path
        .lock()
        .as_ref()
        .and_then(|p| p.parent().map(Path::to_path_buf));
    let file = rel(base.as_deref(), &p);
    let remove = a["remove"] == true;
    c.e.edit(
        &d,
        if remove {
            "stop using variables"
        } else {
            "use variables"
        },
        c.by(),
        |s, v| {
            let cur = v
                .param_links
                .iter()
                .find(|l| l["doc"] == st.id.as_str())
                .and_then(|l| l["id"].as_str().map(String::from));
            Ok((
                match (remove, cur) {
                    (true, Some(id)) => vec![set(&id, "_del", json!(true))],
                    (true, None) => return Err("this document does not use those variables".into()),
                    (false, Some(id)) => vec![set(&id, "file", json!(file))],
                    (false, None) => {
                        let id = s.new_id("vl", &[]);
                        vec![
                            set(&id, "kind", json!("paramlink")),
                            set(&id, "file", json!(file)),
                            set(&id, "doc", json!(st.id)),
                        ]
                    }
                },
                (),
            ))
        },
    )?;
    let s = d.snap();
    Ok(json!({"params": s.view.params.iter().map(|p| json!({"name": p.name, "expr": p.expr, "from": if p.id.starts_with("link:") { json!(p.note) } else { Value::Null }})).collect::<Vec<_>>()}).into())
}

pub static TOOLS: &[Tool] = &[
    Tool {
        name: "component_link", group: "assembly",
        doc: "Parts in documents of their own, linked into assemblies. 'extract' moves a component into its own document and links it back: edit it there, alone, with its own versions and branches, and the assembly follows. 'embed' brings the features back into the assembly. 'insert' places a component of another document as a link, optionally in one of its configurations. 'config' chooses the configuration of a linked component.",
        props: r#"{"doc":null,"component":null,"action":{"type":"string","enum":["insert","extract","embed","config"],"description":"default insert"},"file":{"type":"string","description":"insert: the other document"},"path":{"type":"string","description":"extract: where to save the part; default next to the assembly"},"config":{"type":"string","description":"insert, config: configuration of the linked part"},"name":{"type":"string","description":"insert: name of the new component"},"parent":{"type":"string","description":"insert: assembly that receives it"},"at":{"type":"array","description":"insert: [x,y,z] position"},"rot":{"type":"array","description":"insert: [x,y,z] rotation in degrees"}}"#,
        required: &[], read: false, run: link,
    },
    Tool {
        name: "configure", group: "documents",
        doc: "Configurations as in Onshape: named sets of parameter values and switched off features, so that one document describes a family of parts. 'save' makes or changes one, 'use' makes it active (empty name: the plain parameters), 'list', 'delete'. Linked parts choose theirs with component_link {action: config}.",
        props: r#"{"doc":null,"action":{"type":"string","enum":["list","save","use","delete"],"description":"default list"},"name":{"type":"string","description":"configuration name"},"params":{"type":"object","description":"save: {parameter: value}","additionalProperties":true},"suppress":{"type":"array","items":{"type":"string"},"description":"save: features to switch off"}}"#,
        required: &[], read: false, run: configure,
    },
    Tool {
        name: "variables", group: "documents",
        doc: "Uses the parameters of another document here, like a variable studio in Onshape: change them there and every document that uses them follows. Own parameters of the same name win. 'remove' stops it.",
        props: r#"{"doc":null,"file":{"type":"string","description":"the document with the parameters"},"remove":{"type":"boolean","description":"stop using them"}}"#,
        required: &["file"], read: false, run: variables,
    },
];
