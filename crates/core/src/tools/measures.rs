//! Measurements kept in the document (decisions/0026): `measure {keep}`, `measure {remove}` and `measure_list`.
use super::*;
use crate::measure::{self, KINDS, PREFIX};

/// Whether a `measure` call is about live measurements rather than a one-off answer.
pub fn wants(a: &Value) -> bool {
    ["keep", "kind", "of", "remove"].iter().any(|k| !a[*k].is_null())
}

/// `measure` with keep, kind, of or remove.
pub fn measure(c: &Cx, a: &Value) -> R<Reply> {
    let d = c.doc(a)?;
    if let Some(n) = a["remove"].as_str() {
        let s = d.snap();
        let (cid, id) = s
            .view
            .comps
            .values()
            .flat_map(|c| c.measures.iter().map(move |m| (c.id.clone(), m)))
            .find(|(_, m)| m["name"] == n || m["id"] == n)
            .map(|(c, m)| (c, m["id"].as_str().unwrap_or("").to_string()))
            .ok_or_else(|| format!("no measurement '{n}'. Measurements: {}", names(&s.view)))?;
        c.may_edit(&d, &cid)?;
        c.e.edit(&d, &format!("remove measurement {n}"), c.by(), |_, _| Ok((vec![set(&id, "_del", json!(true))], ())))?;
        return Ok(json!({"removed": n, "measurements": measure::list(&d.snap(), None)}).into());
    }
    let keep = a["keep"].as_str();
    if keep.is_some() && (!a["instance"].is_null() || !a["b_instance"].is_null()) {
        return Err("a kept measurement measures one component's own bodies: call measure with component (the part) instead of instance".into());
    }
    let kind = a["kind"].as_str().unwrap_or("auto");
    if !KINDS.contains(&kind) {
        return Err(format!("no kind '{kind}'. Kinds: {}", KINDS.join(", ")));
    }
    let of: Vec<Value> = match &a["of"] {
        Value::Array(l) => l.clone(),
        Value::Null => ["a", "b"].iter().map(|k| a[*k].clone()).filter(|v| !v.is_null()).collect(),
        v => vec![v.clone()],
    };
    let s = d.snap();
    let comp = comp_id(&s.view, a)?;
    let st = s.result(&comp)?.state.clone();
    let r = measure::compute(&st.as_ref().clone(), kind, &of).map_err(|e| format!("{}{}", e.msg, if e.lost { ". Use find_geometry or render with labels to find the references" } else { "" }))?;
    let mut o = r.json();
    let Some(name) = keep else { return Ok(o.into()) };
    if !measure::valid_name(name) {
        return Err(format!("'{name}' cannot be a measurement name: use letters, digits and _, starting with a letter (it is used as {PREFIX}name in expressions), e.g. 'gap' or 'wall_left'"));
    }
    if let Some(other) = s.view.comps.values().find(|x| x.id != comp && measure::find(x, name).is_some()) {
        return Err(format!("a measurement '{name}' already exists in component {}: names are shared by the whole document. Pick another name, or remove that one with measure {{remove: \"{name}\"}}", other.name));
    }
    c.may_edit(&d, &comp)?;
    c.e.edit(&d, &format!("measurement {name}"), c.by(), |st, v| {
        let cm = &v.comps[&comp];
        let old = measure::find(cm, name).and_then(|m| m["id"].as_str()).map(String::from);
        let id = old.clone().unwrap_or_else(|| st.new_id("ms", &[]));
        let mut sets = vec![set(&id, "kind", json!("measure")), set(&id, "name", json!(name)), set(&id, "component", json!(comp)), set(&id, "type", json!(kind)), set(&id, "of", json!(of)), set(&id, "by", json!(c.by()))];
        if old.is_none() {
            let last = v.comps.values().flat_map(|c| c.measures.iter()).filter_map(|m| m["pos"].as_str()).max().unwrap_or("").to_string();
            sets.push(set(&id, "pos", json!(crate::doc::between(&last, None))));
        }
        Ok((sets, ()))
    })?;
    o["kept"] = json!(name);
    o["use"] = json!(if r.vec.is_some() { format!("{PREFIX}{name}.x, {PREFIX}{name}.y, {PREFIX}{name}.z") } else { format!("{PREFIX}{name}") });
    Ok(o.into())
}

fn names(v: &View) -> String {
    let l: Vec<String> = v.comps.values().flat_map(|c| c.measures.iter()).filter_map(|m| m["name"].as_str().map(String::from)).collect();
    if l.is_empty() { "none".into() } else { l.join(", ") }
}

fn measure_list(c: &Cx, a: &Value) -> R<Reply> {
    let d = c.doc(a)?;
    let s = d.snap();
    let comp = match a["component"].as_str().filter(|x| !x.is_empty()) {
        Some(x) => Some(s.view.comp(x)?.id.clone()),
        None => None,
    };
    let l = measure::list(&s, comp.as_deref());
    let mut o = json!({"measurements": l});
    if l.is_empty() {
        o["hint"] = json!("none kept yet: measure {a, b, keep: \"name\"} keeps one");
    } else if l.iter().any(|m| m["state"] != "ok") {
        o["hint"] = json!("a lost measurement names a face or edge that no longer exists: keep it again with the same name and new references, or remove it");
    }
    Ok(o.into())
}

pub const TOOLS: &[Tool] = &[Tool {
    name: "measure_list",
    group: "inspect",
    doc: "Measurements kept with measure {a, b, kind, keep: name} (or of: [refs] instead of a, b): value now and state (ok; lost when a reference is gone; error when the kind does not fit). They follow every change and are used in parameters, features and requirements as m.<name> (m.<name>.x/.y/.z for position and com). kind auto: two references give distance (angle when they meet), an edge length or radius, a face area or radius, a point position, none volume. A feature gets the value measured just before it, so it may only use measurements of what is built before it. measure {remove: name} deletes one.",
    props: r#"{"doc":null,"component":{"type":"string","description":"only this component"}}"#,
    required: &[],
    read: true,
    run: measure_list,
}];
