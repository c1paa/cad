//! Branches and versions, as in Onshape: a branch is a document of its own that knows where it came from; versions are
//! fixed states with their parents, so that the history forms a graph; merging compares both sides with the version
//! the branch started from and takes over what changed in the branch.
use super::*;
use crate::doc::{now_ms, Store, META};
use crate::engine::Sets;
use std::collections::{BTreeMap, BTreeSet};

/// Fields of the document object that belong to this copy, not to the model.
const OWN: &[&str] = &["head", "branch", "family", "parent", "parent_file", "base"];
/// Kinds of objects that belong to the history, not to the model.
const HISTORY: &[&str] = &["version", "branch"];

fn is_model(s: &Store, o: &str) -> bool {
    !HISTORY.contains(&s.kind(o))
}

/// The model of a version.
pub fn version_store(s: &Store, v: &str) -> R<Store> {
    let h = s.str(v, "p.blob");
    let b = s
        .blobs
        .get(&h)
        .ok_or("the data of this version is missing")?;
    let mut x = Store::from_json(
        &serde_json::from_slice(b).map_err(|e| e.to_string())?,
        &s.actor,
    )?;
    // the snapshot holds no binary data: the document has it
    for (h, b) in &s.blobs {
        x.blobs.entry(h.clone()).or_insert_with(|| b.clone());
    }
    Ok(x)
}

/// Saves a version. Its parent is the version this state descends from.
pub fn save_version(c: &Cx, d: &Arc<Doc>, name: &str, extra_parent: Option<&str>) -> R<String> {
    let (id, ..) = c.e.edit(d, &format!("version {name}"), c.by(), |s, _| {
        // a snapshot without older snapshots, so that versions do not nest
        let mut flat = s.clone();
        flat.objs.retain(|o, _| is_model(s, o));
        let mut j = flat.to_json();
        j.as_object_mut().unwrap().remove("blobs");
        let h = s.add_blob(serde_json::to_vec(&j).map_err(|e| e.to_string())?);
        let id = s.new_id("ver", &[]);
        let mut parents: Vec<Value> = s.get(META, "head").cloned().into_iter().collect();
        parents.extend(extra_parent.map(|p| json!(p)));
        Ok((
            vec![
                set(&id, "kind", json!("version")),
                set(&id, "name", json!(name)),
                set(&id, "by", json!(c.by())),
                set(&id, "time", json!(now_ms())),
                set(&id, "p.blob", json!(h)),
                set(&id, "parents", json!(parents)),
                set(&id, "branch", json!(branch_name(s))),
                set(META, "head", json!(id)),
            ],
            id,
        ))
    })?;
    Ok(id)
}

fn branch_name(s: &Store) -> String {
    s.get(META, "branch")
        .and_then(|v| v.as_str())
        .unwrap_or("main")
        .to_string()
}

/// Sets the model of `to` in `s`, keeping history and the fields of this copy.
fn become_sets(s: &Store, to: &Store) -> Sets {
    let mut sets = vec![];
    for (o, f) in &s.objs {
        if !is_model(s, o) {
            continue;
        }
        match to.objs.get(o).filter(|_| to.alive(o)) {
            None => {
                if s.alive(o) && o != META {
                    sets.push(set(o, "_del", json!(true)));
                }
            }
            Some(g) => {
                for k in f
                    .keys()
                    .filter(|k| !g.contains_key(*k) && !(o == META && OWN.contains(&k.as_str())))
                {
                    sets.push(set(o, k, Value::Null));
                }
            }
        }
    }
    for (o, f) in to
        .objs
        .iter()
        .filter(|(o, _)| to.alive(o) && is_model(to, o))
    {
        for (k, (val, _)) in f {
            if o == META && OWN.contains(&k.as_str()) {
                continue;
            }
            if s.objs.get(o).and_then(|x| x.get(k)).map(|x| &x.0) != Some(val) {
                sets.push(set(o, k, val.clone()));
            }
        }
        if !s.alive(o) && s.objs.contains_key(o) {
            sets.push(set(o, "_del", json!(false)));
        }
    }
    sets
}

pub fn restore(c: &Cx, d: &Arc<Doc>, v: &Value) -> R<usize> {
    let id = v["id"].as_str().unwrap_or("").to_string();
    let (n, ..) = c.e.edit(
        d,
        &format!("restore version {}", v["name"].as_str().unwrap_or("")),
        c.by(),
        |s, _| {
            let old = version_store(s, &id)?;
            let mut sets = become_sets(s, &old);
            for (h, b) in &old.blobs {
                if !s.blobs.contains_key(h) {
                    s.blobs.insert(h.clone(), b.clone());
                }
            }
            sets.push(set(META, "head", json!(id)));
            let n = sets.len();
            Ok((sets, n))
        },
    )?;
    Ok(n)
}

fn find_version(s: &Store, r: &str) -> R<String> {
    let v = s.view();
    v.versions
        .iter()
        .find(|x| x["id"] == r || x["name"] == r)
        .and_then(|x| x["id"].as_str().map(String::from))
        .ok_or_else(|| {
            format!(
                "no version '{r}'. Versions: {}",
                v.versions
                    .iter()
                    .filter_map(|x| x["name"].as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            )
        })
}

/// A branch, an open document or a file.
fn branch_doc(c: &Cx, d: &Arc<Doc>, r: &str) -> R<Arc<Doc>> {
    if let Ok(x) = c.e.doc(r) {
        return Ok(x);
    }
    let s = d.store.lock().clone();
    let b = s
        .view()
        .branches
        .into_iter()
        .find(|b| b["name"] == r || b["doc"] == r)
        .ok_or_else(|| format!("no branch '{r}'"))?;
    if let Some(x) = b["doc"]
        .as_str()
        .and_then(|i| c.e.docs.read().get(i).cloned())
    {
        return Ok(x);
    }
    let f = b["file"]
        .as_str()
        .filter(|f| !f.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            c.e.dir
                .join("drafts")
                .join(format!("{}.tenon", b["doc"].as_str().unwrap_or("")))
        });
    if c.e
        .docs
        .read()
        .values()
        .any(|x| x.id == b["doc"].as_str().unwrap_or(""))
    {
        return c.e.doc(b["doc"].as_str().unwrap_or(""));
    }
    let st = crate::engine::read_store(&f, &c.e.actor)
        .map_err(|e| format!("the branch '{r}' is not where it was: {e}"))?;
    Ok(c.e.insert_doc(
        st,
        Some(f).filter(|f| !f.starts_with(c.e.dir.join("drafts"))),
    ))
}
use std::path::PathBuf;

fn create(c: &Cx, d: &Arc<Doc>, a: &Value) -> R<Value> {
    let name = a["name"]
        .as_str()
        .filter(|n| !n.trim().is_empty())
        .ok_or("a branch needs a 'name'")?
        .trim()
        .to_string();
    let s0 = d.store.lock().clone();
    if s0
        .view()
        .branches
        .iter()
        .any(|b| b["name"] == name.as_str())
        || branch_name(&s0) == name
    {
        return Err(format!("there is already a branch '{name}'"));
    }
    // a branch starts at a version: the given one, or one saved now
    let from = match a["from"].as_str() {
        Some(v) => find_version(&s0, v)?,
        None => save_version(c, d, &format!("start of {name}"), None)?,
    };
    let s = d.store.lock().clone();
    let mut b = if a["from"].is_null() {
        s.clone()
    } else {
        let mut m = version_store(&s, &from)?;
        // history comes along
        for (o, f) in s.objs.iter().filter(|(o, _)| !is_model(&s, o)) {
            m.objs.insert(o.clone(), f.clone());
        }
        m
    };
    b.id = crate::doc::rand_id(12);
    b.set_actor(&c.e.actor);
    let family = s
        .get(META, "family")
        .and_then(|v| v.as_str())
        .unwrap_or(&s.id)
        .to_string();
    let file = d.path.lock().clone().map(|p| {
        p.with_file_name(format!(
            "{} - {}.tenon",
            p.file_stem().unwrap_or_default().to_string_lossy(),
            name.replace(['/', '\\', ':'], "-")
        ))
    });
    b.commit(
        "start branch",
        c.by(),
        vec![
            set(META, "branch", json!(name)),
            set(META, "family", json!(family)),
            set(META, "parent", json!(s.id)),
            set(META, "base", json!(from)),
            set(META, "head", json!(from)),
            set(META, "parent_file", json!(d.path.lock().clone())),
        ],
    );
    let gone: Vec<String> = b
        .objs
        .keys()
        .filter(|o| b.kind(o) == "branch")
        .cloned()
        .collect();
    gone.iter().for_each(|o| drop(b.objs.remove(o)));
    let nb = c.e.insert_doc(b, None);
    nb.touch();
    if let Some(f) = &file {
        if f.exists() {
            return Err(format!("{} already exists", f.display()));
        }
        c.e.save_as(&nb, f)?;
    }
    c.e.edit(d, &format!("branch {name}"), c.by(), |st, _| {
        let id = st.new_id("br", &[]);
        Ok((
            vec![
                set(&id, "kind", json!("branch")),
                set(&id, "name", json!(name)),
                set(&id, "doc", json!(nb.id)),
                set(&id, "file", json!(file)),
                set(&id, "from", json!(from)),
                set(&id, "by", json!(c.by())),
                set(&id, "time", json!(now_ms())),
            ],
            (),
        ))
    })?;
    *c.s.doc.lock() = Some(nb.id.clone());
    Ok(
        json!({"branch": name, "doc": nb.id, "file": file, "from": from, "note": "the new branch is now the current document; merge it back with branch {action: merge, from: name} in the original"}),
    )
}

/// Three-way merge of a branch into this document.
fn merge(c: &Cx, d: &Arc<Doc>, a: &Value) -> R<Value> {
    let r = a["from"]
        .as_str()
        .ok_or("'merge' needs the branch in 'from'")?;
    let b = branch_doc(c, d, r)?;
    if b.id == d.id {
        return Err("a document cannot be merged into itself".into());
    }
    let prefer_mine = a["prefer"].as_str() == Some("mine");
    // the state of the branch is kept as a version there, so that the graph shows what was merged
    let bname = branch_name(&b.store.lock());
    let theirs_v = save_version(
        c,
        &b,
        &format!("merged into {}", branch_name(&d.store.lock())),
        None,
    )?;
    let theirs = b.store.lock().clone();
    let ours = d.store.lock().clone();
    // the common ancestor: where the branch started, or where it was merged last
    let base_id = ours
        .view()
        .branches
        .iter()
        .find(|x| x["doc"] == b.id.as_str())
        .and_then(|x| {
            x["merged_at"]
                .as_str()
                .or(x["from"].as_str())
                .map(String::from)
        })
        .or_else(|| {
            theirs
                .get(META, "base")
                .and_then(|v| v.as_str())
                .map(String::from)
        })
        .ok_or("this document does not know where the branch started")?;
    let base = version_store(&ours, &base_id).or_else(|_| version_store(&theirs, &base_id))?;
    let stamp = |s: &Store, o: &str, k: &str| {
        s.objs
            .get(o)
            .and_then(|f| f.get(k))
            .map(|x| (x.0.clone(), x.1.clone()))
    };
    let (mut sets, mut conflicts, mut taken) = (vec![], vec![], 0usize);
    let mut objs: BTreeSet<&String> = theirs.objs.keys().collect();
    objs.retain(|o| is_model(&theirs, o));
    for o in objs {
        for k in theirs.objs[o].keys() {
            if o == META && OWN.contains(&k.as_str()) {
                continue;
            }
            let (t, b0, m) = (stamp(&theirs, o, k), stamp(&base, o, k), stamp(&ours, o, k));
            let changed = |x: &Option<(Value, crate::doc::Stamp)>| {
                x.as_ref().map(|x| &x.0) != b0.as_ref().map(|x| &x.0)
            };
            if !changed(&t) {
                continue;
            }
            let tv = t.map(|x| x.0).unwrap_or(Value::Null);
            if changed(&m) && m.as_ref().map(|x| &x.0) != Some(&tv) {
                let name = ours
                    .view()
                    .feature(o, None)
                    .map(|f| f.name.clone())
                    .ok()
                    .or_else(|| {
                        ours.get(o, "name")
                            .and_then(|v| v.as_str())
                            .map(String::from)
                    })
                    .unwrap_or_else(|| o.clone());
                conflicts.push(json!({"object": o, "name": name, "field": k, "mine": m.map(|x| x.0), "theirs": tv, "kept": if prefer_mine { "mine" } else { "theirs" }}));
                if prefer_mine {
                    continue;
                }
            }
            sets.push(set(o, k, tv));
            taken += 1;
        }
    }
    // versions of the branch become part of the graph here
    for (o, f) in theirs
        .objs
        .iter()
        .filter(|(o, _)| theirs.kind(o) == "version" && !ours.objs.contains_key(*o))
    {
        for (k, (v, _)) in f {
            sets.push(set(o, k, v.clone()));
        }
    }
    let blobs: Vec<(String, Arc<Vec<u8>>)> = theirs
        .blobs
        .iter()
        .map(|(h, b)| (h.clone(), b.clone()))
        .collect();
    c.e.edit(d, &format!("merge {bname}"), c.by(), |s, v| {
        for (h, b) in &blobs {
            s.blobs.entry(h.clone()).or_insert_with(|| b.clone());
        }
        let mut sets = sets.clone();
        if let Some(x) = v
            .branches
            .iter()
            .find(|x| x["doc"] == b.id.as_str())
            .and_then(|x| x["id"].as_str())
        {
            sets.push(set(x, "merged_at", json!(theirs_v)));
        }
        Ok((sets, ()))
    })?;
    let mine_v = save_version(c, d, &format!("merge {bname}"), Some(&theirs_v))?;
    let s = d.snap();
    let bad: Vec<Value> = s
        .results
        .iter()
        .flat_map(|(c, r)| {
            r.status.iter().filter(|s| s.state == "error").map(
                move |s| json!({"component": c, "feature": s.id, "message": s.messages.first()}),
            )
        })
        .collect();
    let mut o = json!({"merged": bname, "changes_taken": taken, "version": mine_v});
    if !conflicts.is_empty() {
        o["conflicts"] = json!(conflicts);
        o["hint"] = json!("both sides changed these; run again with prefer: mine to keep yours, or edit afterwards");
    }
    if !bad.is_empty() {
        o["features_with_errors"] = json!(bad);
    }
    Ok(o)
}

/// Versions of this document and of its branches that can be reached, as a graph.
fn graph(c: &Cx, d: &Arc<Doc>) -> Value {
    let s = d.store.lock().clone();
    let v = s.view();
    let mut nodes: Vec<Value> = v.versions.clone();
    let mut heads = vec![
        json!({"branch": branch_name(&s), "doc": d.id, "head": s.get(META, "head"), "current": true}),
    ];
    let mut seen: BTreeSet<String> = nodes
        .iter()
        .filter_map(|n| n["id"].as_str().map(String::from))
        .collect();
    let mut add = |st: &Store, doc: &str, file: Option<&Value>, state: &str| {
        for n in st.view().versions {
            if seen.insert(n["id"].as_str().unwrap_or("").to_string()) {
                nodes.push(n);
            }
        }
        heads.push(json!({"branch": branch_name(st), "doc": doc, "head": st.get(META, "head"), "file": file, "state": state}));
    };
    let mut missing = vec![];
    for b in &v.branches {
        let id = b["doc"].as_str().unwrap_or("");
        let st = c
            .e
            .docs
            .read()
            .get(id)
            .map(|x| x.store.lock().clone())
            .or_else(|| {
                b["file"]
                    .as_str()
                    .and_then(|f| crate::engine::read_store(std::path::Path::new(f), "x").ok())
            })
            .or_else(|| {
                crate::engine::read_store(&c.e.dir.join("drafts").join(format!("{id}.tenon")), "x")
                    .ok()
            });
        match st {
            Some(st) => add(
                &st,
                id,
                Some(&b["file"]),
                if b["merged_at"].is_string() {
                    "merged"
                } else {
                    "open"
                },
            ),
            None => missing.push(json!({"branch": b["name"], "doc": id, "state": "missing"})),
        }
    }
    if let Some(p) = s.get(META, "parent").and_then(|v| v.as_str()) {
        let st =
            c.e.docs
                .read()
                .get(p)
                .map(|x| x.store.lock().clone())
                .or_else(|| {
                    s.get(META, "parent_file")
                        .and_then(|f| f.as_str())
                        .and_then(|f| crate::engine::read_store(std::path::Path::new(f), "x").ok())
                });
        if let Some(st) = st {
            add(&st, p, s.get(META, "parent_file"), "parent");
        }
    }
    drop(add);
    heads.extend(missing);
    nodes.sort_by_key(|n| n["time"].as_u64());
    let nodes: Vec<Value> = nodes
        .into_iter()
        .map(|mut n| {
            n.as_object_mut().map(|o| o.shift_remove("p"));
            n
        })
        .collect();
    json!({"branch": branch_name(&s), "versions": nodes, "branches": heads})
}

fn branch(c: &Cx, a: &Value) -> R<Reply> {
    let d = c.doc(a)?;
    Ok(match a["action"].as_str().unwrap_or("list") {
        "list" => graph(c, &d),
        "create" => create(c, &d, a)?,
        "merge" => merge(c, &d, a)?,
        "open" => {
            let b = branch_doc(c, &d, a["name"].as_str().ok_or("which branch? 'name'")?)?;
            *c.s.doc.lock() = Some(b.id.clone());
            json!({"doc": b.id, "branch": branch_name(&b.store.lock())})
        }
        x => return Err(format!("unknown action '{x}' (list, create, merge, open)")),
    }
    .into())
}

pub static TOOLS: &[Tool] = &[Tool {
    name: "branch", group: "documents",
    doc: "Branches as in Onshape: 'create' starts a branch (a document of its own) from now or from a version, 'merge' brings the changes of a branch into this document and reports conflicts, 'list' shows the versions of all branches as a graph, 'open' opens a branch. Use version to save fixed states.",
    props: r#"{"doc":null,"action":{"type":"string","enum":["list","create","merge","open"],"description":"default list"},"name":{"type":"string","description":"create, open: branch name"},"from":{"type":"string","description":"create: version to start from; merge: the branch"},"prefer":{"type":"string","enum":["theirs","mine"],"description":"merge: which side wins where both changed the same thing; default theirs"}}"#,
    required: &[], read: false, run: branch,
}];

/// What changed between two states of a document, in the model and in its geometry.
/// `a` and `b` are version names or ids; an empty one means the document as it is now.
pub fn compare_versions(c: &Cx, d: &Arc<Doc>, a: &str, b: &str) -> R<Value> {
    let now = d.snap();
    let side = |r: &str| -> R<(String, Arc<Snap>)> {
        if r.is_empty() || r == "now" || r == "current" {
            return Ok(("now".into(), now.clone()));
        }
        let v = now
            .view
            .versions
            .iter()
            .find(|v| v["id"] == r || v["name"] == r)
            .ok_or_else(|| {
                format!(
                    "no version '{r}'. Versions: {}",
                    now.view
                        .versions
                        .iter()
                        .filter_map(|v| v["name"].as_str())
                        .collect::<Vec<_>>()
                        .join(", ")
                )
            })?;
        let id = v["id"].as_str().unwrap_or("");
        let st = version_store(&d.store.lock(), id)?;
        Ok((
            v["name"].as_str().unwrap_or(id).to_string(),
            c.e.compute_aside(st),
        ))
    };
    let ((na, sa), (nb, sb)) = (side(a)?, side(b)?);
    let geo = |s: &Snap,
               comp: &str|
     -> Option<(tenon_kernel::Props, usize, usize, Vec<tenon_kernel::Shape>)> {
        let l: Vec<crate::export::Vis> = crate::export::visible(s, comp)
            .into_iter()
            .filter(|v| !v.hidden && !v.body.mesh)
            .collect();
        let sh = crate::export::placed_shapes(&l).ok()?;
        if sh.is_empty() {
            return None;
        }
        let faces = sh.iter().map(|x| x.topo().faces.len()).sum();
        let one = if sh.len() == 1 {
            sh[0].clone()
        } else {
            tenon_kernel::Shape::boolean(tenon_kernel::BoolOp::Join, &sh[..1], &sh[1..], false)
                .ok()?
        };
        Some((one.props(), faces, l.len(), vec![one]))
    };
    let summary = |p: &tenon_kernel::Props, faces: usize, bodies: usize| json!({"volume": r4(p.volume), "area": r4(p.area), "size": v3(p.max - p.min), "min": v3(p.min), "faces": faces, "bodies": bodies});
    let mut comps = vec![];
    let ids: BTreeSet<&String> = sa.view.comps.keys().chain(sb.view.comps.keys()).collect();
    for id in ids {
        let (x, y) = (sa.view.comps.get(id), sb.view.comps.get(id));
        let name = y.or(x).map_or("", |c| c.name.as_str());
        let mut o = json!({"component": name});
        match (x, y) {
            (None, Some(_)) => o["change"] = json!("added"),
            (Some(_), None) => o["change"] = json!("removed"),
            (Some(x), Some(y)) => {
                let fa: BTreeMap<&str, &crate::doc::Feature> =
                    x.features.iter().map(|f| (f.id.as_str(), &**f)).collect();
                let fb: BTreeMap<&str, &crate::doc::Feature> =
                    y.features.iter().map(|f| (f.id.as_str(), &**f)).collect();
                let added: Vec<&str> = fb
                    .iter()
                    .filter(|(k, _)| !fa.contains_key(*k))
                    .map(|(_, f)| f.name.as_str())
                    .collect();
                let removed: Vec<&str> = fa
                    .iter()
                    .filter(|(k, _)| !fb.contains_key(*k))
                    .map(|(_, f)| f.name.as_str())
                    .collect();
                let changed: Vec<Value> = fb
                    .iter()
                    .filter_map(|(k, f)| {
                        let g = fa.get(k)?;
                        let keys: BTreeSet<&String> = f.p.keys().chain(g.p.keys()).collect();
                        let p: Vec<Value> = keys
                            .into_iter()
                            .filter(|q| f.p.get(*q) != g.p.get(*q))
                            .map(|q| json!({"param": q, "was": g.p.get(q), "now": f.p.get(q)}))
                            .collect();
                        let other = f.ents != g.ents
                            || f.cons != g.cons
                            || f.suppressed != g.suppressed
                            || f.name != g.name;
                        (!p.is_empty() || other).then(|| {
                            let mut v = json!({"feature": f.name});
                            if !p.is_empty() {
                                v["params"] = json!(p);
                            }
                            if f.ents != g.ents || f.cons != g.cons {
                                v["sketch"] = json!("changed");
                            }
                            if f.suppressed != g.suppressed {
                                v["suppressed"] = json!(f.suppressed);
                            }
                            if f.name != g.name {
                                v["was_called"] = json!(g.name);
                            }
                            v
                        })
                    })
                    .collect();
                for (k, v) in [
                    ("features_added", json!(added)),
                    ("features_removed", json!(removed)),
                    ("features_changed", json!(changed)),
                ] {
                    if v.as_array().is_some_and(|l| !l.is_empty()) {
                        o[k] = v;
                    }
                }
                if x.material != y.material {
                    o["material"] = json!({"was": x.material, "now": y.material});
                }
            }
            _ => {}
        }
        // the geometry of the component itself, with what it contains
        let (ga, gb) = (x.and_then(|_| geo(&sa, id)), y.and_then(|_| geo(&sb, id)));
        if let Some((p, f, n, _)) = &ga {
            o["a"] = summary(p, *f, *n);
        }
        if let Some((p, f, n, _)) = &gb {
            o["b"] = summary(p, *f, *n);
        }
        if let (Some((p, _, _, s1)), Some((q, _, _, s2))) = (&ga, &gb) {
            let common =
                tenon_kernel::Shape::boolean(tenon_kernel::BoolOp::Intersect, s1, s2, false)
                    .map(|s| s.props().volume)
                    .unwrap_or(0.0);
            let (only_a, only_b) = ((p.volume - common).max(0.0), (q.volume - common).max(0.0));
            let same = only_a + only_b < 1e-4 * p.volume.max(q.volume).max(1e-9);
            o["geometry"] = if same {
                json!("same")
            } else {
                json!({"removed_volume": r4(only_a), "added_volume": r4(only_b), "volume_change": r4(q.volume - p.volume), "size_change": v3((q.max - q.min) - (p.max - p.min))})
            };
            if same && o.as_object().is_some_and(|m| m.len() <= 4) {
                continue;
            }
        }
        comps.push(o);
    }
    let pa: BTreeMap<&str, &str> = sa
        .view
        .params
        .iter()
        .map(|p| (p.name.as_str(), p.expr.as_str()))
        .collect();
    let pb: BTreeMap<&str, &str> = sb
        .view
        .params
        .iter()
        .map(|p| (p.name.as_str(), p.expr.as_str()))
        .collect();
    let params: Vec<Value> = pa
        .keys()
        .chain(pb.keys())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .filter(|k| pa.get(*k) != pb.get(*k))
        .map(|k| json!({"name": k, "was": pa.get(k), "now": pb.get(k)}))
        .collect();
    let mut o = json!({"a": na, "b": nb, "components": comps});
    if !params.is_empty() {
        o["parameters"] = json!(params);
    }
    if comps_empty(&o) && params.is_empty() {
        o["same"] = json!(true);
    }
    Ok(o)
}

fn comps_empty(o: &Value) -> bool {
    o["components"].as_array().is_none_or(|l| l.is_empty())
}
