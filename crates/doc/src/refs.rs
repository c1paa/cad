//! Names that expressions refer to, and what happens to the expressions when such a name changes or goes away
//! (decisions/0024).
//!
//! An expression refers to a parameter by its name (`w/2`) and to a named dimension of a sketch by the sketch and the
//! dimension (`s1.width`, or `f3kk.width` with the sketch id). Renaming a parameter, a sketch, any other feature or a
//! dimension rewrites every expression of the document in the same change, so one undo takes it all back.
//! The idea is that of FreeCAD's `PropertyExpressionEngine::onRelabeledDocument`; the code is our own.
use crate::doc::{Store, View};
use crate::expr::{idents, is_expr, is_name, map_refs};
use serde_json::{json, Map, Value};

pub type Sets = Vec<(String, String, Value)>;

/// One rename found in an edit.
#[derive(Clone, Debug, PartialEq)]
pub enum Rename {
    /// a parameter or a sketch dimension: the whole name, `w` or `s1.width`
    Name { old: String, new: String },
    /// a feature: the first part of dotted names (`s1.width`, `s1.e3`) and references that are just the name
    Head { old: String, new: String },
}

/// The names under which a sketch's dimensions are known in expressions: its name when that can be written in an
/// expression, and always its id.
pub fn dim_heads(name: &str, id: &str) -> Vec<String> {
    let mut v = vec![];
    if is_name(name) && name != id {
        v.push(name.to_string());
    }
    v.push(id.to_string());
    v
}

/// Named driving dimensions of a sketch as (name, expression).
pub fn named_dims(cons: &[(String, Value)]) -> Vec<(String, String)> {
    cons.iter()
        .filter(|(_, c)| c["driven"] != true)
        .filter_map(|(_, c)| {
            let n = c["name"].as_str().filter(|n| !n.is_empty())?;
            let e = match c.get("value")? {
                Value::String(s) => s.clone(),
                Value::Number(x) => x.to_string(),
                _ => return None,
            };
            Some((n.to_string(), e))
        })
        .collect()
}

/// Definitions of the dimensions of every sketch: `s1.width` -> its expression. `over` replaces the constraints of
/// one sketch, for an edit that is being checked before it is made.
pub fn dim_defs(v: &View, over: Option<(&str, &[(String, Value)])>) -> Vec<(String, String)> {
    let mut out = vec![];
    for f in v.comps.values().flat_map(|c| &c.features).filter(|f| f.ty == "sketch") {
        let cons = match over {
            Some((id, c)) if id == f.id => c,
            _ => &f.cons[..],
        };
        for (n, e) in named_dims(cons) {
            for h in dim_heads(&f.name, &f.id) {
                out.push((format!("{h}.{n}"), e.clone()));
            }
        }
    }
    out
}

fn sets_value<'a>(sets: &'a Sets, o: &str, k: &str) -> Option<&'a Value> {
    sets.iter().rev().find(|x| x.0 == o && x.1 == k).map(|x| &x.2)
}

/// The value a field will have after the edit.
fn after<'a>(s: &'a Store, sets: &'a Sets, o: &str, k: &str) -> Option<&'a Value> {
    match sets_value(sets, o, k) {
        Some(v) => Some(v).filter(|v| !v.is_null()),
        None => s.get(o, k),
    }
}

fn deleted(s: &Store, sets: &Sets, o: &str) -> bool {
    after(s, sets, o, "_del") == Some(&Value::Bool(true))
}

/// The renames an edit makes, in the order they are to be applied: dimensions first, then features, so that a sketch
/// and its dimension renamed together still meet.
pub fn renames(s: &Store, sets: &Sets) -> Vec<Rename> {
    let (mut dims, mut rest) = (vec![], vec![]);
    for (o, k, v) in sets {
        if !s.alive(o) {
            continue;
        }
        match (s.kind(o), k.as_str()) {
            ("param", "name") => {
                let (old, new) = (s.str(o, "name"), v.as_str().unwrap_or(""));
                if !old.is_empty() && !new.is_empty() && old != new {
                    rest.push(Rename::Name { old, new: new.into() });
                }
            }
            ("feature", "name") => {
                let (old, new) = (s.str(o, "name"), v.as_str().unwrap_or(""));
                if !old.is_empty() && !new.is_empty() && old != new {
                    rest.push(Rename::Head { old, new: new.into() });
                }
            }
            ("feature", k) if k.starts_with("c.") && s.str(o, "type") == "sketch" => {
                let old = s.get(o, k).and_then(|c| c["name"].as_str()).unwrap_or("");
                let new = v["name"].as_str().unwrap_or("");
                if !old.is_empty() && !new.is_empty() && old != new {
                    for h in dim_heads(&s.str(o, "name"), o) {
                        dims.push(Rename::Name { old: format!("{h}.{old}"), new: format!("{h}.{new}") });
                    }
                }
            }
            _ => {}
        }
    }
    dims.extend(rest);
    dims
}

/// Names that an edit takes away while expressions may still use them: deleted parameters, deleted or unnamed
/// dimensions, and the dimensions of deleted sketches.
pub fn removed(s: &Store, sets: &Sets) -> Vec<String> {
    let mut out = vec![];
    let dims = |o: &str, c: &Value| -> Vec<String> {
        let Some(n) = c["name"].as_str().filter(|n| !n.is_empty()) else { return vec![] };
        dim_heads(&s.str(o, "name"), o).into_iter().map(|h| format!("{h}.{n}")).collect()
    };
    for (o, k, v) in sets {
        if !s.alive(o) {
            continue;
        }
        match (s.kind(o), k.as_str()) {
            ("param", "_del") if v == true => out.push(s.str(o, "name")),
            ("feature", "_del") if v == true && s.str(o, "type") == "sketch" => {
                for (_, c) in s.objs.get(o).into_iter().flatten().filter(|(k, _)| k.starts_with("c.")) {
                    out.extend(dims(o, &c.0));
                }
            }
            ("feature", k) if k.starts_with("c.") && s.str(o, "type") == "sketch" => {
                let old = s.get(o, k).cloned().unwrap_or(Value::Null);
                if old["name"].is_string() && (v.is_null() || v["name"] != old["name"] || v["driven"] == true) {
                    out.extend(dims(o, &old));
                }
            }
            _ => {}
        }
    }
    out.sort();
    out.dedup();
    out
}

/// Where expressions live: (object, field, words for an agent). `refs` tells that the field also holds references
/// to features by name (`"profile": "Sketch 1"`).
struct Site {
    o: String,
    k: String,
    what: String,
    refs: bool,
}

/// Fields inside sketch entities, constraints and references that are never expressions.
const NOT_EXPR: &[&str] = &["type", "of", "name", "sense", "group", "hist", "sig", "text", "font", "note", "label", "construction"];

fn sites(s: &Store, sets: &Sets, skip: &dyn Fn(&str, &str) -> bool) -> Vec<Site> {
    let mut out = vec![];
    let mut objs: Vec<&String> = s.objs.keys().collect();
    // objects made by this very edit hold expressions too
    let new: Vec<&String> = sets.iter().filter(|x| x.1 == "kind" && !s.objs.contains_key(&x.0)).map(|x| &x.0).collect();
    objs.extend(new);
    objs.dedup();
    for o in objs {
        if deleted(s, sets, o) {
            continue;
        }
        let kind = after(s, sets, o, "kind").and_then(|v| v.as_str()).unwrap_or("").to_string();
        let name = after(s, sets, o, "name").and_then(|v| v.as_str()).unwrap_or("").to_string();
        let mut keys: Vec<String> = s.objs.get(o).map(|f| f.keys().cloned().collect()).unwrap_or_default();
        keys.extend(sets.iter().filter(|x| x.0 == *o).map(|x| x.1.clone()));
        keys.sort();
        keys.dedup();
        let mut add = |k: &str, what: String, refs: bool| out.push(Site { o: o.clone(), k: k.into(), what, refs });
        match kind.as_str() {
            "param" => add("expr", format!("parameter {name}"), false),
            "req" => add("expr", format!("requirement {o}"), false),
            "config" => add("params", format!("configuration {name}"), false),
            "study" | "motion" => add("p", format!("{kind} {name}"), false),
            "joint" => {
                for k in keys.iter().filter(|k| k.starts_with("p.")) {
                    add(k, format!("joint {name} {}", &k[2..]), true);
                }
            }
            "feature" => {
                let ty = after(s, sets, o, "type").and_then(|v| v.as_str()).unwrap_or("").to_string();
                for k in &keys {
                    if let Some(p) = k.strip_prefix("p.") {
                        if !skip(&ty, p) {
                            add(k, format!("{name} ({o}) {p}"), true);
                        }
                    } else if let Some(e) = k.strip_prefix("e.").or_else(|| k.strip_prefix("c.")) {
                        add(k, format!("{name} ({o}) {e}"), true);
                    }
                }
            }
            _ => {}
        }
    }
    out
}

/// Applies `f` to every expression inside a value. Returns the new value when something changed, with the
/// (before, after) pairs.
fn map_value(v: &Value, key: &str, refs: bool, f: &dyn Fn(&str, bool) -> Option<String>, log: &mut Vec<(String, String)>) -> Option<Value> {
    match v {
        Value::String(x) => {
            if NOT_EXPR.contains(&key) {
                return None;
            }
            let y = f(x, refs)?;
            (y != *x).then(|| {
                log.push((x.clone(), y.clone()));
                Value::String(y)
            })
        }
        Value::Array(a) => {
            let mut changed = false;
            let n: Vec<Value> = a.iter().map(|x| map_value(x, key, refs, f, log).inspect(|_| changed = true).unwrap_or_else(|| x.clone())).collect();
            changed.then_some(Value::Array(n))
        }
        Value::Object(m) => {
            let mut changed = false;
            let n: Map<String, Value> = m.iter().map(|(k, x)| (k.clone(), map_value(x, k, refs, f, log).inspect(|_| changed = true).unwrap_or_else(|| x.clone()))).collect();
            changed.then_some(Value::Object(n))
        }
        _ => None,
    }
}

/// The new text of one string under the renames, or None when nothing applies.
fn apply(x: &str, refs: bool, rules: &[Rename]) -> Option<String> {
    let mut cur = x.to_string();
    for r in rules {
        cur = match r {
            Rename::Name { old, new } => {
                if !is_expr(&cur) {
                    continue;
                }
                map_refs(&cur, &|n| (n == old).then(|| new.clone()))
            }
            Rename::Head { old, new } => {
                // a reference by name: "Sketch 1", "Sketch 1.e3"; names with spaces are not expressions
                if refs && (cur == *old || cur.strip_prefix(old.as_str()).is_some_and(|r| r.starts_with('.') && !r.contains(' '))) {
                    format!("{new}{}", &cur[old.len()..])
                } else if is_expr(&cur) {
                    map_refs(&cur, &|n| n.strip_prefix(old.as_str()).filter(|r| r.starts_with('.')).map(|r| format!("{new}{r}")))
                } else {
                    continue;
                }
            }
        };
    }
    (cur != x).then_some(cur)
}

/// Adds to `sets` the rewrites of every expression that uses a renamed name, and returns what was rewritten:
/// `[{in, from, to}]`. `skip(feature type, parameter)` tells parameters that hold plain text, such as the text of a
/// text feature, so that they are never touched.
pub fn follow(s: &Store, sets: &mut Sets, rules: &[Rename], skip: &dyn Fn(&str, &str) -> bool) -> Vec<Value> {
    if rules.is_empty() {
        return vec![];
    }
    let mut report = vec![];
    let mut add: Sets = vec![];
    for site in sites(s, sets, skip) {
        let Some(v) = after(s, sets, &site.o, &site.k).cloned() else { continue };
        let mut log = vec![];
        let mut new = map_value(&v, "", site.refs, &|x, refs| apply(x, refs, rules), &mut log);
        // configurations keep values by parameter name
        if site.k == "params" {
            if let Some(m) = new.as_ref().unwrap_or(&v).as_object() {
                let mut m2 = Map::new();
                let mut moved = false;
                for (k, x) in m {
                    let n = rules.iter().fold(k.clone(), |k, r| match r {
                        Rename::Name { old, new } if *old == k => new.clone(),
                        _ => k,
                    });
                    if n != *k {
                        moved = true;
                        log.push((k.clone(), n.clone()));
                    }
                    m2.insert(n, x.clone());
                }
                if moved {
                    new = Some(Value::Object(m2));
                }
            }
        }
        let Some(new) = new else { continue };
        for (a, b) in log {
            report.push(json!({"in": site.what, "from": a, "to": b}));
        }
        match sets.iter_mut().rev().find(|x| x.0 == site.o && x.1 == site.k) {
            Some(x) => x.2 = new,
            None => add.push((site.o.clone(), site.k.clone(), new)),
        }
    }
    sets.extend(add);
    report
}

/// Renames of dimensions between two versions of the constraints of one sketch.
pub fn dim_renames(name: &str, id: &str, old: &[(String, Value)], new: &[(String, Value)]) -> Vec<Rename> {
    let mut out = vec![];
    for (k, c) in new {
        let Some(o) = old.iter().find(|x| x.0 == *k) else { continue };
        if let (Some(a), Some(b)) = (o.1["name"].as_str().filter(|n| !n.is_empty()), c["name"].as_str().filter(|n| !n.is_empty())) {
            if a != b {
                for h in dim_heads(name, id) {
                    out.push(Rename::Name { old: format!("{h}.{a}"), new: format!("{h}.{b}") });
                }
            }
        }
    }
    out
}

/// Rewrites entities or constraints of a sketch being edited, before they are solved. Returns `[{in, from, to}]`.
pub fn follow_items(what: &str, items: &mut [(String, Value)], rules: &[Rename]) -> Vec<Value> {
    let mut report = vec![];
    if rules.is_empty() {
        return report;
    }
    for (k, v) in items.iter_mut() {
        let mut log = vec![];
        if let Some(n) = map_value(v, "", true, &|x, refs| apply(x, refs, rules), &mut log) {
            *v = n;
            report.extend(log.into_iter().map(|(a, b)| json!({"in": format!("{what} {k}"), "from": a, "to": b})));
        }
    }
    report
}

/// Expressions that will use names the edit takes away: `[{in, expr, uses}]`.
pub fn dangling(s: &Store, sets: &Sets, gone: &[String], skip: &dyn Fn(&str, &str) -> bool) -> Vec<Value> {
    if gone.is_empty() {
        return vec![];
    }
    let mut out = vec![];
    for site in sites(s, sets, skip) {
        let Some(v) = after(s, sets, &site.o, &site.k) else { continue };
        let mut found = vec![];
        let f = |x: &str, _: bool| -> Option<String> {
            if is_expr(x) && idents(x).iter().any(|n| gone.contains(n)) {
                Some(format!("\u{0}{x}"))
            } else {
                None
            }
        };
        map_value(v, "", site.refs, &f, &mut found);
        for (x, _) in found {
            let uses: Vec<String> = idents(&x).into_iter().filter(|n| gone.contains(n)).collect();
            out.push(json!({"in": site.what, "expr": x, "uses": uses}));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn set(o: &str, k: &str, v: Value) -> (String, String, Value) {
        (o.to_string(), k.to_string(), v)
    }
    fn doc() -> Store {
        let mut s = Store::new("t", "kkkk");
        s.commit(
            "make",
            "me",
            vec![
                set("v1", "kind", json!("param")),
                set("v1", "name", json!("w")),
                set("v1", "expr", json!("20")),
                set("v2", "kind", json!("param")),
                set("v2", "name", json!("h")),
                set("v2", "expr", json!("if(w>10, w/2, s1.width) + w2")),
                set("f1", "kind", json!("feature")),
                set("f1", "component", json!("root")),
                set("f1", "type", json!("sketch")),
                set("f1", "name", json!("s1")),
                set("f1", "e.e1", json!({"type": "text", "text": "w", "size": "w/4"})),
                set("f1", "c.c1", json!({"type": "distance", "of": ["e1"], "value": "w*2", "name": "width"})),
                set("f1", "c.c2", json!({"type": "distance", "of": ["e2"], "value": "s1.width + 1", "name": "height"})),
                set("f2", "kind", json!("feature")),
                set("f2", "component", json!("root")),
                set("f2", "type", json!("extrude")),
                set("f2", "name", json!("Plate")),
                set("f2", "p.profile", json!("s1")),
                set("f2", "p.distance", json!("f1.height/2")),
                set("f2", "p.op", json!("w")),
            ],
        );
        s
    }
    fn skip(_: &str, p: &str) -> bool {
        p == "op"
    }
    fn get(sets: &Sets, o: &str, k: &str) -> Option<Value> {
        sets.iter().rev().find(|x| x.0 == o && x.1 == k).map(|x| x.2.clone())
    }

    #[test]
    fn a_parameter_rename_reaches_every_expression_and_nothing_else() {
        let s = doc();
        let mut sets: Sets = vec![set("v1", "name", json!("width"))];
        let rules = renames(&s, &sets);
        assert_eq!(rules, vec![Rename::Name { old: "w".into(), new: "width".into() }]);
        let rep = follow(&s, &mut sets, &rules, &skip);
        assert_eq!(get(&sets, "v2", "expr"), Some(json!("if(width>10, width/2, s1.width) + w2")));
        assert_eq!(get(&sets, "f1", "e.e1"), Some(json!({"type": "text", "text": "w", "size": "width/4"})));
        assert_eq!(get(&sets, "f1", "c.c1").unwrap()["value"], "width*2");
        assert_eq!(get(&sets, "f2", "p.op"), None);
        assert_eq!(rep.len(), 3, "{rep:?}");
    }

    #[test]
    fn dimension_and_sketch_renames() {
        let s = doc();
        let mut c1 = s.get("f1", "c.c1").unwrap().clone();
        c1["name"] = json!("w1");
        let mut sets: Sets = vec![set("f1", "c.c1", c1), set("f1", "name", json!("base"))];
        let rules = renames(&s, &sets);
        follow(&s, &mut sets, &rules, &skip);
        assert_eq!(get(&sets, "v2", "expr"), Some(json!("if(w>10, w/2, base.w1) + w2")));
        assert_eq!(get(&sets, "f1", "c.c2").unwrap()["value"], "base.w1 + 1");
        // the id form is a name of its own and stays; a reference by the old name follows
        assert_eq!(get(&sets, "f2", "p.distance"), None);
        assert_eq!(get(&sets, "f2", "p.profile"), Some(json!("base")));
    }

    #[test]
    fn removed_names_are_reported() {
        let s = doc();
        let sets: Sets = vec![set("f1", "c.c1", Value::Null)];
        let gone = removed(&s, &sets);
        assert_eq!(gone, vec!["f1.width".to_string(), "s1.width".to_string()]);
        let d = dangling(&s, &sets, &gone, &skip);
        assert_eq!(d.len(), 2, "{d:?}");
        assert!(d.iter().any(|x| x["in"] == "parameter h" && x["uses"] == json!(["s1.width"])));
        let gone = removed(&s, &vec![set("f1", "_del", json!(true))]);
        assert_eq!(gone.len(), 4);
    }
}
