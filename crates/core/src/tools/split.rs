//! Bodies built in a component, usually right in the document, taken out into a part of their own together with the
//! history that makes them (decisions/0064). The part is placed where the bodies were, and one undo brings it all back.
use super::*;
use crate::doc::{between, Feature, Store};
use crate::engine::Sets;
use crate::geo::Body;
use std::collections::{BTreeMap, BTreeSet, HashMap};

/// Does the text name this id as a whole word: `f3`, `f3.end`, `f3/1`, `f3.e1|f4.end`, but not `f31`.
fn word(t: &str, id: &str) -> bool {
    !id.is_empty()
        && t.match_indices(id).any(|(i, _)| {
            let b = t.as_bytes();
            let ok = |c: Option<&u8>| c.is_none_or(|c| !c.is_ascii_alphanumeric() && *c != b'_');
            ok(if i == 0 { None } else { b.get(i - 1) }) && ok(b.get(i + id.len()))
        })
}

fn strings<'a>(v: &'a Value, out: &mut Vec<&'a str>) {
    match v {
        Value::String(s) => out.push(s),
        Value::Array(a) => a.iter().for_each(|x| strings(x, out)),
        Value::Object(o) => o.values().for_each(|x| strings(x, out)),
        _ => {}
    }
}

/// Does feature `f` use feature `g`, by id or by name? With `no_plane`, the plane a sketch lies on does not count.
fn mentions(f: &Feature, g: &Feature, no_plane: bool) -> bool {
    if f.id == g.id {
        return false;
    }
    let p: Map<String, Value> = f.p.iter().filter(|(k, _)| !(no_plane && *k == "plane")).map(|(k, v)| (k.clone(), v.clone())).collect();
    let all = json!([p, f.ents, f.cons]);
    if word(&all.to_string(), &g.id) {
        return true;
    }
    if g.name.trim().is_empty() {
        return false;
    }
    let mut s = vec![];
    strings(&all, &mut s);
    s.iter().any(|x| x.split(['.', '|', '&', '(', '/']).next().unwrap_or("").trim().eq_ignore_ascii_case(g.name.trim()))
}

/// Ids replaced by others wherever they stand as whole words.
fn rename_text(t: &str, ren: &[(String, String)]) -> String {
    let mut out = String::with_capacity(t.len());
    let mut w = String::new();
    for ch in t.chars().chain(std::iter::once('\u{0}')) {
        if ch.is_ascii_alphanumeric() || ch == '_' {
            w.push(ch);
            continue;
        }
        out += ren.iter().find(|r| r.0 == w).map_or(w.as_str(), |r| r.1.as_str());
        w.clear();
        if ch != '\u{0}' {
            out.push(ch);
        }
    }
    out
}

fn rename_value(v: &Value, ren: &[(String, String)]) -> Value {
    if ren.is_empty() {
        return v.clone();
    }
    match v {
        Value::String(s) => Value::String(rename_text(s, ren)),
        Value::Array(a) => Value::Array(a.iter().map(|x| rename_value(x, ren)).collect()),
        Value::Object(o) => Value::Object(o.iter().map(|(k, x)| (k.clone(), rename_value(x, ren))).collect()),
        x => x.clone(),
    }
}

fn fields(s: &Store, o: &str) -> Vec<(String, Value)> {
    s.objs.get(o).map(|f| f.iter().filter(|(_, v)| !v.0.is_null()).map(|(k, v)| (k.clone(), v.0.clone())).collect()).unwrap_or_default()
}

fn r6(x: f64) -> f64 {
    let r = (x * 1e6).round() / 1e6;
    if r == 0.0 { 0.0 } else { r }
}

/// The component an instance path such as `i1/i4` ends in, starting from assembly `from`; empty means `from` itself.
fn path_end<'a>(v: &'a View, from: &'a str, on: &str) -> Option<&'a str> {
    let mut c = v.comps.get(from)?;
    for s in on.split('/').filter(|s| !s.is_empty()) {
        let i = c.instances.iter().find(|i| i.id == s || i.name.eq_ignore_ascii_case(s))?;
        c = v.comps.get(&i.comp)?;
    }
    Some(c.id.as_str())
}

fn split(c: &Cx, a: &Value) -> R<Reply> {
    let d = c.doc(a)?;
    let s0 = d.snap();
    let v = &s0.view;
    let src = comp_id(v, a)?;
    c.may_edit(&d, &src)?;
    let cm = v.comps.get(&src).ok_or("no such component")?;
    let label = if src == ROOT { "the document".to_string() } else { format!("'{}'", cm.name) };
    if cm.link.is_object() {
        return Err(format!("{label} lives in another document: open that document (component_link) and take the bodies out there"));
    }
    let res = s0.result(&src)?.clone();
    let fname = |id: &str| cm.features.iter().find(|f| f.id == id).map_or(id.to_string(), |f| format!("{} ({id})", f.name));
    let bad: Vec<String> = res.status.iter().filter(|s| s.state == "error").map(|s| fname(&s.id)).collect();
    if !bad.is_empty() {
        return Err(format!("fix or delete the failed features first: {}. Which features make a body is only known when the whole history rebuilds", bad.join(", ")));
    }
    let shown = |b: &Body| cm.bodies.get(&b.id).and_then(|m| m["name"].as_str()).unwrap_or(&b.name).to_string();
    let own: Vec<&Body> = res.state.bodies.iter().filter(|b| !b.reference).collect();
    if own.is_empty() {
        return Err(format!("{label} has no bodies to take out"));
    }
    let list = || own.iter().map(|b| format!("{} ({})", shown(b), b.id)).collect::<Vec<_>>().join(", ");
    let mut want: Vec<String> = vec![];
    match &a["bodies"] {
        Value::Null => want = own.iter().map(|b| b.id.clone()).collect(),
        Value::Array(l) => {
            for x in l {
                let r = x.as_str().ok_or("'bodies' is a list of body ids or names")?;
                let hits: Vec<&&Body> = own.iter().filter(|b| b.id == r || shown(b).eq_ignore_ascii_case(r)).collect();
                match hits.len() {
                    0 => return Err(format!("no body '{r}' in {label}. Bodies: {}", list())),
                    1 => want.push(hits[0].id.clone()),
                    _ => return Err(format!("several bodies are called '{r}': use the id ({})", hits.iter().map(|b| b.id.as_str()).collect::<Vec<_>>().join(", "))),
                }
            }
        }
        _ => return Err("'bodies' is a list of body ids or names".into()),
    }
    want.sort();
    want.dedup();
    if want.is_empty() {
        return Err(format!("name the bodies to take out, or leave 'bodies' out for all. Bodies: {}", list()));
    }
    let whole = own.iter().all(|b| want.contains(&b.id));
    let feats = &cm.features;
    let by_id: HashMap<&str, &Feature> = feats.iter().map(|f| (f.id.as_str(), f.as_ref())).collect();
    let order: HashMap<&str, usize> = feats.iter().enumerate().map(|(i, f)| (f.id.as_str(), i)).collect();
    // what each feature did to the bodies: made, changed or removed them
    let mut touched: HashMap<&str, BTreeSet<String>> = HashMap::new();
    let mut gone: HashMap<&str, Vec<String>> = HashMap::new();
    for s in &res.status {
        if let Some(x) = &s.affected {
            touched.insert(s.id.as_str(), x.changed.iter().chain(&x.added).chain(&x.removed).cloned().collect());
            gone.insert(s.id.as_str(), x.removed.clone());
        }
    }
    // the bodies that go: those chosen, and those that were joined into them on the way
    let mut bset: BTreeSet<String> = want.iter().cloned().collect();
    loop {
        let mut grew = false;
        for f in feats {
            if touched.get(f.id.as_str()).is_some_and(|t| t.iter().any(|b| bset.contains(b))) {
                for r in gone.get(f.id.as_str()).into_iter().flatten() {
                    grew |= bset.insert(r.clone());
                }
            }
        }
        if !grew {
            break;
        }
    }
    let is_body = |id: &str| touched.contains_key(id);
    let mut moved: BTreeSet<String>;
    let mut copied: BTreeSet<String> = BTreeSet::new();
    // sketches whose plane is a face of a body on the other side: they keep their place on a fixed plane
    let mut freeze_new: BTreeSet<String> = BTreeSet::new();
    let mut freeze_src: BTreeSet<String> = BTreeSet::new();
    let mut extra_bodies: Vec<String> = vec![];
    if whole {
        moved = feats.iter().map(|f| f.id.clone()).collect();
    } else {
        let mut need: BTreeSet<String> = BTreeSet::new();
        for f in feats {
            if let Some(t) = touched.get(f.id.as_str()) {
                if t.iter().any(|b| bset.contains(b)) {
                    need.insert(f.id.clone());
                    // it also made or changed bodies that stay: it is done on both sides
                    if t.iter().any(|b| !bset.contains(b)) {
                        copied.insert(f.id.clone());
                    }
                }
            }
        }
        // what those features use: sketches, planes, axes, points
        let mut stack: Vec<String> = need.iter().cloned().collect();
        while let Some(fid) = stack.pop() {
            let f = by_id[fid.as_str()];
            for g in feats.iter().take(order[fid.as_str()]) {
                if need.contains(&g.id) || !mentions(f, g, false) {
                    continue;
                }
                if is_body(&g.id) {
                    if f.ty == "sketch" && !mentions(f, g, true) {
                        freeze_new.insert(fid.clone());
                        continue;
                    }
                    let stays: Vec<String> = touched[g.id.as_str()].iter().filter(|b| !bset.contains(*b)).filter_map(|b| own.iter().find(|x| x.id == *b).map(|x| format!("'{}'", shown(x)))).collect();
                    return Err(format!(
                        "'{}' uses '{}', which builds {} that stays in {label}: take {} out as well (add to 'bodies'), or change '{}' so that it does not use it",
                        f.name, g.name, if stays.is_empty() { "a body".to_string() } else { stays.join(", ") }, if stays.is_empty() { "that body".to_string() } else { stays.join(", ") }, f.name
                    ));
                }
                need.insert(g.id.clone());
                stack.push(g.id.clone());
            }
        }
        moved = need.difference(&copied).cloned().collect();
        loop {
            let mut changed = false;
            let rest: Vec<&Feature> = feats.iter().filter(|f| !moved.contains(&f.id)).map(|f| f.as_ref()).collect();
            // a sketch or plane that what stays still uses is kept there and copied into the part
            for g in moved.clone() {
                if is_body(&g) {
                    continue;
                }
                if rest.iter().any(|r| mentions(r, by_id[g.as_str()], false)) {
                    moved.remove(&g);
                    copied.insert(g);
                    changed = true;
                }
            }
            if changed {
                continue;
            }
            // what uses only what goes, and nothing that stays uses, goes along: an unused sketch on a moved face,
            // a switched off fillet of a moved edge
            for r in &rest {
                if copied.contains(&r.id) || is_body(&r.id) {
                    continue;
                }
                let uses: Vec<&Feature> = feats.iter().filter(|g| mentions(r, g, false)).map(|g| g.as_ref()).collect();
                let used = rest.iter().any(|x| mentions(x, r, false));
                if !uses.is_empty() && !used && uses.iter().all(|g| moved.contains(&g.id)) {
                    moved.insert(r.id.clone());
                    changed = true;
                }
            }
            if !changed {
                break;
            }
        }
        // what stays must not need what goes
        for g in moved.iter().filter(|g| is_body(g)) {
            for r in feats.iter().filter(|r| !moved.contains(&r.id)) {
                if !mentions(r, by_id[g.as_str()], false) {
                    continue;
                }
                if r.ty == "sketch" && !mentions(r, by_id[g.as_str()], true) {
                    freeze_src.insert(r.id.clone());
                    continue;
                }
                return Err(format!(
                    "'{}' stays in {label} but uses '{}' of a body that goes into the part: take the bodies of '{}' out as well, or change it so that it does not use '{}'",
                    r.name, by_id[g.as_str()].name, r.name, by_id[g.as_str()].name
                ));
            }
        }
        // bodies that a copied feature makes besides the chosen ones appear in the part too, hidden there
        for f in &copied {
            if let Some(x) = res.status.iter().find(|s| s.id == *f).and_then(|s| s.affected.as_ref()) {
                extra_bodies.extend(x.added.iter().filter(|b| !bset.contains(*b)).cloned());
            }
        }
    }
    // a sketch on a face that stays on the other side: the same place, held by a fixed plane
    let frozen = |sid: &str| -> R<Value> {
        let k = res.state.sketches.get(sid).ok_or_else(|| format!("sketch {sid} is not computed"))?;
        let off = by_id[sid].p.get("offset").filter(|x| !x.is_null()).map_or(Ok(0.0), |x| s0.scope.num(x)).unwrap_or(0.0);
        let f = k.frame.offset(-off);
        let r = |p: crate::V3| json!([r6(p.x), r6(p.y), r6(p.z)]);
        Ok(json!({"origin": r(f.o), "normal": r(f.z), "x": r(f.x)}))
    };
    let frozen_new: Vec<(String, Value)> = freeze_new.iter().map(|s| frozen(s).map(|x| (s.clone(), x))).collect::<R<_>>()?;
    let frozen_src: Vec<(String, Value)> = freeze_src.iter().map(|s| frozen(s).map(|x| (s.clone(), x))).collect::<R<_>>()?;
    let before: BTreeMap<String, f64> = own.iter().map(|b| (b.id.clone(), b.shape.props().volume)).collect();
    let shown_names: BTreeMap<String, String> = own.iter().map(|b| (b.id.clone(), shown(b))).collect();
    let first = want.first().and_then(|w| shown_names.get(w)).cloned().unwrap_or_default();
    let default_name = if want.len() == 1 && !first.is_empty() { first } else if src == ROOT { if v.name.is_empty() { "Part".to_string() } else { v.name.clone() } } else { format!("{} part", cm.name) };
    let new_name = a["name"].as_str().filter(|s| !s.trim().is_empty()).map(|s| s.trim().to_string()).unwrap_or(default_name);
    let moved_ids: Vec<String> = moved.iter().cloned().collect();
    let copied_ids: Vec<String> = copied.iter().cloned().collect();
    let what = if want.len() == 1 { shown_names.get(&want[0]).cloned().unwrap_or_default() } else { format!("{} bodies", want.len()) };
    let ((cid, iid, ren, notes), snap, tx) = c.e.edit(&d, &format!("take {what} into a part"), c.by(), |s, v| {
        let cm = v.comps.get(&src).ok_or("the component is gone")?;
        let mut sets: Sets = vec![];
        let mut notes: Vec<String> = vec![];
        let names: Vec<&str> = v.comps.values().map(|c| c.name.as_str()).collect();
        let name = free_name(&new_name, &names);
        let cid = s.new_id("c", &[]);
        sets.extend([set(&cid, "kind", json!("component")), set(&cid, "name", json!(name)), set(&cid, "pos", json!(between(v.comps.values().map(|c| c.pos.as_str()).max().unwrap_or(""), None)))]);
        for k in ["color", "material"] {
            if let Some(x) = s.get(&src, k).filter(|x| x.as_str().is_some_and(|t| !t.is_empty())) {
                sets.push(set(&cid, k, x.clone()));
            }
        }
        // copies get ids of their own; inside the part every reference follows them
        let mut taken: Vec<String> = vec![cid.clone()];
        let mut ren: Vec<(String, String)> = vec![];
        for f in &copied_ids {
            let n = s.new_id("f", &taken);
            taken.push(n.clone());
            ren.push((f.clone(), n));
        }
        for f in &moved_ids {
            sets.push(set(f, "component", json!(cid)));
            for (k, x) in fields(s, f) {
                let y = rename_value(&x, &ren);
                if y != x && k != "component" {
                    sets.push(set(f, &k, y));
                }
            }
        }
        for (old, new) in &ren {
            for (k, x) in fields(s, old) {
                sets.push(set(new, &k, if k == "component" { json!(cid) } else { rename_value(&x, &ren) }));
            }
        }
        let now = |id: &str| ren.iter().find(|r| r.0 == id).map_or(id.to_string(), |r| r.1.clone());
        for (sid, p) in &frozen_new {
            sets.push(set(&now(sid), "p.plane", p.clone()));
        }
        for (sid, p) in &frozen_src {
            sets.push(set(sid, "p.plane", p.clone()));
        }
        // names, colours and visibility of the bodies go with them; the bodies that stay keep their names
        let body_now = |b: &str| match b.split_once('/') {
            Some((f, k)) => format!("{}/{k}", now(f)),
            None => b.to_string(),
        };
        for (b, nm) in &shown_names {
            let mut m = cm.bodies.get(b).cloned().filter(|m| m.is_object()).unwrap_or_else(|| json!({}));
            if m["name"].as_str().is_none_or(|x| x.is_empty()) {
                m["name"] = json!(nm);
            }
            if bset.contains(b) {
                sets.push(set(&cid, &format!("b.{}", body_now(b)), m));
                if cm.bodies.contains_key(b) {
                    sets.push(set(&src, &format!("b.{b}"), Value::Null));
                }
            } else if cm.bodies.get(b).is_none_or(|x| x["name"].as_str().is_none_or(|x| x.is_empty())) {
                sets.push(set(&src, &format!("b.{b}"), m));
            }
        }
        for b in &extra_bodies {
            sets.push(set(&cid, &format!("b.{}", body_now(b)), json!({"hidden": true})));
            notes.push(format!("'{}' also makes body {b}, which stays in {label}; its copy in the part is hidden", by_id.get(b.split('/').next().unwrap_or("")).map_or("a feature", |f| f.name.as_str())));
        }
        // switched off in a configuration: the copy too
        for x in &v.configs {
            let mut sup: Vec<Value> = x["suppress"].as_array().cloned().unwrap_or_default();
            let n0 = sup.len();
            for (old, new) in &ren {
                if sup.iter().any(|y| y == old) {
                    sup.push(json!(new));
                }
            }
            if sup.len() != n0 {
                sets.push(set(x["id"].as_str().unwrap_or(""), "suppress", json!(sup)));
            }
        }
        // the part stands where the bodies were, held in place as they were
        let ins = super::assembly::new_instance(s, v, &src, &cid, &name, [0.0; 3], [0.0; 3], &mut taken);
        let iid = ins[0].0.clone();
        sets.extend(ins);
        sets.push(set(&iid, "fixed", json!(true)));
        let goes = |t: &str| moved_ids.iter().any(|f| word(t, f));
        let stays = |t: &str| cm.features.iter().filter(|f| !moved_ids.contains(&f.id)).any(|f| word(t, &f.id));
        // measurements of what goes go with it
        for m in &cm.measures {
            let t = m["of"].to_string();
            let id = m["id"].as_str().unwrap_or("");
            let mname = m["name"].as_str().unwrap_or(id);
            if whole || (goes(&t) && !stays(&t)) {
                sets.push(set(id, "component", json!(cid)));
                if !ren.is_empty() {
                    sets.push(set(id, "of", rename_value(&m["of"], &ren)));
                }
            } else if goes(&t) {
                notes.push(format!("measurement '{mname}' uses bodies on both sides: it stays in {label} and shows lost"));
            }
        }
        // joints that hold faces or edges of what goes now hold them in the part
        for p in v.comps.values() {
            for j in &p.joints {
                for side in ["a", "b"] {
                    let Some(sd) = j.p.get(side).filter(|x| x.is_object()) else { continue };
                    let on = sd["on"].as_str().unwrap_or("");
                    if path_end(v, &p.id, on) != Some(src.as_str()) {
                        continue;
                    }
                    let t = sd["ref"].to_string();
                    if goes(&t) && (whole || !stays(&t)) {
                        let mut n = sd.clone();
                        n["on"] = json!(if on.is_empty() { iid.clone() } else { format!("{on}/{iid}") });
                        if !ren.is_empty() {
                            n["ref"] = rename_value(&sd["ref"], &ren);
                        }
                        sets.push(set(&j.id, &format!("p.{side}"), n));
                    }
                }
            }
        }
        // what can only be checked by a person
        for (kind, list) in [("study", &v.studies), ("milling program", &v.cams)] {
            for x in list.iter() {
                let comp = x["component"].as_str().or(x["p"]["component"].as_str()).unwrap_or(ROOT);
                if (comp == src || (comp.is_empty() && src == ROOT)) && goes(&x.to_string()) {
                    notes.push(format!("{kind} '{}' refers to faces that are now in part '{name}': check it", x["name"].as_str().unwrap_or("")));
                }
            }
        }
        Ok((sets, (cid, iid, ren, notes)))
    })?;
    let undo = |m: String| -> R<Reply> {
        if let Some(t) = &tx {
            c.e.rollback(&d, c.by(), t);
        }
        Err(format!("nothing was changed: {m}"))
    };
    let (Ok(rn), Ok(rs)) = (snap.result(&cid), snap.result(&src)) else { return undo("the part did not compute".into()) };
    let mut errs: Vec<String> = vec![];
    for (place, r) in [("the part".to_string(), rn), (label.clone(), rs)] {
        errs.extend(r.status.iter().filter(|s| s.state == "error").map(|s| format!("{} in {place}: {}", s.id, s.messages.first().cloned().unwrap_or_default())));
    }
    if !errs.is_empty() {
        return undo(format!("the history would break ({}). Report this with the document, or take out all bodies at once", errs.join("; ")));
    }
    let now_b = |b: &str| match b.split_once('/') {
        Some((f, k)) => format!("{}/{k}", ren.iter().find(|r| r.0 == f).map_or(f, |r| r.1.as_str())),
        None => b.to_string(),
    };
    let close = |a: f64, b: f64| (a - b).abs() <= 1e-6 * a.abs().max(b.abs()).max(1.0);
    for (b, vol) in &before {
        let (list, id) = if bset.contains(b) { (&rn.state.bodies, now_b(b)) } else { (&rs.state.bodies, b.clone()) };
        match list.iter().find(|x| x.id == id) {
            Some(x) if close(x.shape.props().volume, *vol) => {}
            Some(_) => return undo(format!("body '{}' would change its shape", shown_names[b])),
            None => return undo(format!("body '{}' would be lost", shown_names[b])),
        }
    }
    if rs.state.bodies.iter().any(|x| !x.reference && bset.contains(&x.id)) {
        return undo("a body would stay in both places".into());
    }
    let pm = &snap.view.comps[&cid];
    let mut o = json!({
        "component": cid, "name": pm.name, "instance": iid,
        "bodies": rn.state.bodies.iter().filter(|b| !pm.bodies.get(&b.id).is_some_and(|m| m["hidden"] == true)).map(|b| body_info(pm, b)).collect::<Vec<_>>(),
        "moved": moved_ids.iter().map(|f| fname(f)).collect::<Vec<_>>(),
        "note": format!("the part is placed and grounded where the bodies were; edit it with component '{}'. One undo brings everything back", pm.name),
    });
    if !copied_ids.is_empty() {
        o["copied"] = json!(copied_ids.iter().map(|f| fname(f)).collect::<Vec<_>>());
    }
    if !freeze_new.is_empty() || !freeze_src.is_empty() {
        o["fixed_planes"] = json!(freeze_new.iter().chain(&freeze_src).map(|f| format!("{} now lies on a fixed plane where the face was", fname(f))).collect::<Vec<_>>());
    }
    if !notes.is_empty() {
        o["notes"] = json!(notes);
    }
    Ok(o.into())
}

pub static TOOLS: &[Tool] = &[Tool {
    name: "component_split", group: "assembly",
    doc: "Takes bodies built in a component (default: right in the document) into a new part, with the sketches and features that make them, so that the part has its own editable history. The part is placed and grounded where the bodies were; joints and measurements that used them follow. A sketch or plane that what stays still needs is copied; a sketch on a face of a body on the other side keeps its place on a fixed plane. Without 'bodies', everything built there goes. One undo reverts it.",
    props: r#"{"doc":null,"component":{"type":"string","description":"where the bodies are now; default root"},"bodies":{"type":"array","items":{"type":"string"},"description":"body ids or names to take out; default all"},"name":{"type":"string","description":"name of the new part; default the body's name"}}"#,
    required: &[], read: false, run: split,
}];
