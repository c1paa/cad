//! Sketches and features.
use super::*;
use crate::doc::{between, Feature, Tx};
use crate::engine::Sets;
use crate::feature::{sketch_ext, sketch_frame};
use crate::geo::State;
use crate::sketch::{drop_flips, solve, turn_negative, Items, Maker, Solved};
use crate::sketch_check::{analyse, default_tol, fixes, no_region_message};
use crate::spec;
use tenon_kernel::Shape;

/// Solves entities and constraints as the sketch would see them in a given model state.
pub fn solve_for(st: &State, p: &Map<String, Value>, scope: &crate::expr::Scope, ents: &Items, cons: &Items, pull: Option<(&str, [f64; 2])>) -> R<Solved> {
    let fr = sketch_frame(st, p, scope)?;
    Ok(solve(ents, cons, scope, &|v| sketch_ext(st, &fr, v), pull))
}

/// Constraints and dimensions that fix what is still free in a sketch, chosen so that nothing moves:
/// first relations that already hold (coincident ends, horizontal and vertical lines), then sizes, then
/// positions from the origin. Each one is kept only when it takes freedom away and the sketch still solves.
pub fn define(st: &State, p: &Map<String, Value>, sc: &crate::expr::Scope, ents: &Items, cons: &Items, next: &mut dyn FnMut() -> String) -> R<(Items, usize)> {
    let mut cur = solve_for(st, p, sc, ents, cons, None)?;
    if !cur.solved {
        return Err(format!("the sketch does not solve now: {}", cur.errors.join("; ")));
    }
    let mut cons = cons.clone();
    let mut added: Items = vec![];
    let r3 = |x: f64| (x * 1000.0).round() / 1000.0;
    let has = |cons: &Items, ty: &str, of: &[&str]| cons.iter().any(|(_, c)| c["type"] == ty && c["of"].as_array().is_some_and(|o| o.len() == of.len() && of.iter().all(|r| o.iter().any(|x| x == r))));
    let mut round = 0;
    while cur.dof > 0 && round < 2 {
        round += 1;
        let free: Vec<&crate::sketch::SolvedEnt> = cur.ents.iter().filter(|e| !e.fixed && !e.external).collect();
        let pts = |e: &crate::sketch::SolvedEnt| -> Vec<(String, [f64; 2])> { e.points.iter().filter(|(k, _)| k.as_str() != "at").map(|(k, v)| (if e.ty == "point" { e.id.clone() } else { format!("{}.{k}", e.id) }, *v)).collect() };
        let all_pts: Vec<(String, [f64; 2])> = cur.ents.iter().flat_map(pts).collect();
        let mut cand: Vec<Value> = vec![];
        for e in &free {
            for (r, q) in pts(e) {
                for (r2, q2) in &all_pts {
                    if r2.split('.').next() != r.split('.').next() && (q[0] - q2[0]).hypot(q[1] - q2[1]) < 1e-6 {
                        cand.push(json!({"type": "coincident", "of": [r, r2]}));
                    }
                }
                if q[0].hypot(q[1]) < 1e-6 {
                    cand.push(json!({"type": "coincident", "of": [r, "o"]}));
                }
            }
            if e.ty == "line" {
                let (a, b) = (e.points.get("a").copied().unwrap_or_default(), e.points.get("b").copied().unwrap_or_default());
                let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
                if dy.abs() < 1e-6 {
                    cand.push(json!({"type": "horizontal", "of": [e.id]}));
                } else if dx.abs() < 1e-6 {
                    cand.push(json!({"type": "vertical", "of": [e.id]}));
                }
            }
        }
        for e in &free {
            match e.ty.as_str() {
                "line" => {
                    let (a, b) = (e.points.get("a").copied().unwrap_or_default(), e.points.get("b").copied().unwrap_or_default());
                    cand.push(json!({"type": "distance", "of": [e.id], "value": r3((b[0] - a[0]).hypot(b[1] - a[1]))}));
                }
                "circle" | "arc" => {
                    let (c, a) = (e.points.get("c").copied().unwrap_or_default(), e.points.get("a").copied());
                    let raw = |id: &str| ents.iter().find(|x| x.0 == id).and_then(|x| sc.num(&x.1["r"]).ok());
                    let r = match a { Some(a) => (a[0] - c[0]).hypot(a[1] - c[1]), None => raw(&e.id).unwrap_or(0.0) };
                    if r > 0.0 {
                        cand.push(if e.ty == "circle" { json!({"type": "diameter", "of": [e.id], "value": r3(2.0 * r)}) } else { json!({"type": "radius", "of": [e.id], "value": r3(r)}) });
                    }
                }
                _ => {}
            }
        }
        for e in &free {
            for (r, q) in pts(e) {
                for (k, ty) in [(0, "distance_x"), (1, "distance_y")] {
                    cand.push(if q[k].abs() < 1e-6 { json!({"type": if k == 0 { "vertical" } else { "horizontal" }, "of": ["o", r]}) } else { json!({"type": ty, "of": ["o", r], "value": r3(q[k].abs())}) });
                }
            }
        }
        for c in cand {
            if cur.dof == 0 {
                break;
            }
            let of: Vec<&str> = c["of"].as_array().unwrap().iter().filter_map(|x| x.as_str()).collect();
            if has(&cons, c["type"].as_str().unwrap_or(""), &of) {
                continue;
            }
            let id = next();
            cons.push((id.clone(), c.clone()));
            match solve_for(st, p, sc, ents, &cons, None) {
                Ok(r) if r.solved && r.dof < cur.dof && r.cons.iter().all(|x| x.problem.is_none()) => {
                    cur = r;
                    added.push((id, c));
                }
                _ => {
                    cons.pop();
                }
            }
        }
    }
    Ok((added, cur.dof))
}

/// State of a sketch for agents: freedom, problems, regions.
pub fn sketch_info(st: &State, id: &str) -> Value {
    let Ok(k) = st.sketch(id) else { return Value::Null };
    let name = st.names.get(st.fid(id)).map_or(id, |n| n.as_str());
    let s = &k.solved;
    let a = analyse(s, default_tol(s));
    let mut o = json!({"fully_defined": s.dof == 0 && s.solved, "dof": s.dof});
    if !s.errors.is_empty() {
        o["errors"] = json!(s.errors);
    }
    let odd: Vec<Value> = s.cons.iter().filter_map(|c| c.problem.as_ref().map(|p| json!({"id": c.id, "type": c.ty, "of": c.of, "problem": p}))).collect();
    if !odd.is_empty() {
        o["constraint_problems"] = json!(odd);
    }
    if !s.groups.is_empty() {
        o["groups"] = json!(s.groups);
    }
    if !s.suggest.is_empty() {
        o["suggest"] = json!(s.suggest);
        o["suggest_hint"] = json!("'groups' are constraints that depend on each other; remove the ids in 'suggest': sketch_edit {remove_redundant: true} removes the redundant ones, a conflicting one needs 'remove' or a changed value");
    }
    if s.dof > 0 {
        o["free_entities"] = json!(s.ents.iter().filter(|e| !e.fixed).map(|e| e.id.clone()).take(30).collect::<Vec<_>>());
    }
    match k.regions() {
        Ok((_, r)) => {
            o["regions"] = Value::Array(r.iter().take(24).enumerate().map(|(i, r)| json!({"index": i, "area": r4(r.area), "inside_point": [r4(r.point[0]), r4(r.point[1])], "bounded_by": r.loops.first(), "holes": r.loops.len().saturating_sub(1), "nested": r.depth})).collect());
            if r.is_empty() && !s.curves().is_empty() {
                o["hint"] = json!(format!("fine for a sweep path, but extrude needs a closed outline: {}", no_region_message(name, &a)));
            }
        }
        Err(e) => o["region_error"] = json!(e),
    }
    if !a.is_empty() {
        if !a.near.is_empty() || !a.almost_hv.is_empty() {
            o["analysis_hint"] = json!(format!("sketch_edit {{sketch:\"{name}\", fix:true}} adds a coincident for each pair in 'near' and horizontal or vertical for each line in 'almost_hv'; fix:[\"near\"] only joins ends"));
        }
        o["analysis"] = json!(a);
    }
    o
}

fn next_pos(c: &Component, after: Option<&str>) -> R<String> {
    match after {
        None => Ok(between(c.features.last().map_or("", |f| &f.pos), None)),
        Some("start") => Ok(between("", c.features.first().map(|f| f.pos.as_str()))),
        Some(a) => {
            let i = c.features.iter().position(|f| f.id == a || f.name.eq_ignore_ascii_case(a)).ok_or_else(|| format!("no feature '{a}' in this component"))?;
            Ok(between(&c.features[i].pos, c.features.get(i + 1).map(|f| f.pos.as_str())))
        }
    }
}

fn new_feature(s: &crate::doc::Store, c: &Component, ty: &str, a: &Value, by: &str) -> R<(String, Sets)> {
    if c.link.is_object() {
        // its features come from the other document: one added here would never show
        return Err(format!("'{}' lives in its own document ({}): add the feature there with doc '{}', or bring the part back with component_link {{action: embed}}", c.name, c.link["file"].as_str().unwrap_or(""), c.link["doc"].as_str().unwrap_or("")));
    }
    let id = s.new_id("f", &[]);
    let taken: Vec<&str> = c.features.iter().map(|f| f.name.as_str()).collect();
    let name = match a["name"].as_str().filter(|n| !n.is_empty()) {
        Some(n) => {
            if n.contains(['.', '|', '&', '(', ')', '#', '/']) {
                return Err("a feature name must not contain . | & ( ) # /".into());
            }
            free_name(n, &taken)
        }
        None => {
            let l = spec::spec(ty).map_or(ty, |s| s.label);
            let n = (1..).map(|i| format!("{l} {i}")).find(|n| !taken.contains(&n.as_str())).unwrap();
            n
        }
    };
    let pos = next_pos(c, a["after"].as_str())?;
    Ok((id.clone(), vec![set(&id, "kind", json!("feature")), set(&id, "component", json!(c.id)), set(&id, "type", json!(ty)), set(&id, "name", json!(name)), set(&id, "pos", json!(pos)), set(&id, "by", json!(by))]))
}

fn shapes_of(v: &Value) -> Vec<Value> {
    match v {
        Value::Array(a) => a.clone(),
        Value::Null => vec![],
        v => vec![v.clone()],
    }
}

/// "$2" is the first entity made by the 2nd added shape of this call, "$2.3" its third, and "$2.a" or "$2.3.b"
/// a point of it; anything else is passed on as it is
fn placeholder(made: &[Vec<String>], r: &str) -> R<String> {
    let Some(x) = r.strip_prefix('$') else { return Ok(r.to_string()) };
    let mut it = x.split('.');
    let bad = || format!("'{r}': a placeholder is $shape, $shape.entity or $shape.entity.point, counting from 1 over the shapes added in this call ({} here)", made.len());
    let s: usize = it.next().and_then(|n| n.parse().ok()).filter(|n| *n >= 1).ok_or_else(bad)?;
    let ids = made.get(s - 1).ok_or_else(bad)?;
    let mut rest: Vec<&str> = it.collect();
    let k = match rest.first().and_then(|n| n.parse::<usize>().ok()) {
        Some(k) => {
            rest.remove(0);
            k
        }
        None => 1,
    };
    let id = ids.get(k.wrapping_sub(1)).ok_or_else(|| format!("'{r}': shape {s} made {} entities ({})", ids.len(), ids.join(", ")))?;
    match rest.as_slice() {
        [] => Ok(id.clone()),
        [p] if !p.is_empty() => Ok(format!("{id}.{p}")),
        _ => Err(bad()),
    }
}

fn add_constraints(m: &mut Maker, list: &Value) -> R<Vec<String>> {
    let mut ids = vec![];
    for c in shapes_of(list) {
        let ty = c["type"].as_str().ok_or("a constraint needs a 'type'")?;
        let of: Vec<String> = match &c["of"] {
            Value::Array(a) => a.iter().filter_map(|x| x.as_str().map(String::from)).collect(),
            Value::String(s) => vec![s.clone()],
            _ => return Err(format!("constraint '{ty}' needs 'of': a list such as [\"e1\", \"e2.a\"]")),
        };
        let of = of.iter().map(|r| placeholder(&m.made, r)).collect::<R<Vec<_>>>()?;
        let id = m.con(ty, &of.iter().map(|s| s.as_str()).collect::<Vec<_>>(), c.get("value").filter(|v| !v.is_null()));
        if let Some(x) = m.cons.last_mut() {
            for k in ["driven", "at", "sense", "name"] {
                if !c[k].is_null() {
                    x.1[k] = c[k].clone();
                }
            }
            // on is the default and is not stored
            if c["active"] == false {
                x.1["active"] = json!(false);
            }
        }
        ids.push(id);
    }
    Ok(ids)
}

/// Names of dimensions: words that expressions can use as `sketch.name`, one per dimension, unique in the sketch.
fn check_dim_names(cons: &crate::sketch::Items) -> R<()> {
    let mut seen: Vec<&str> = vec![];
    for (id, c) in cons {
        let Some(n) = c.get("name").filter(|n| !n.is_null()) else { continue };
        let n = n.as_str().ok_or_else(|| format!("constraint {id}: 'name' must be a string such as \"width\""))?;
        let ty = c["type"].as_str().unwrap_or("");
        if !crate::sketch::DIMS.contains(&ty) {
            return Err(format!("constraint {id} ({ty}) cannot have a name: only dimensions ({}) can be used in expressions", crate::sketch::DIMS.join(", ")));
        }
        if !crate::expr::is_name(n) {
            return Err(format!("constraint {id}: '{n}' cannot be a dimension name: use letters, digits and _, start with a letter, and avoid unit names, e.g. \"width\""));
        }
        if seen.contains(&n) {
            return Err(format!("two dimensions of this sketch are called '{n}': give {id} another name"));
        }
        seen.push(n);
    }
    Ok(())
}

fn sketch(c: &Cx, a: &Value) -> R<Reply> {
    let d = c.doc(a)?;
    let s0 = d.snap();
    let comp = comp_id(&s0.view, a)?;
    c.may_edit(&d, &comp)?;
    let st = match a["after"].as_str() {
        Some(x) => {
            let f = s0.view.feature(x, Some(&comp))?.id.clone();
            c.e.state_at(&d, &comp, &f, false)?.state
        }
        None => c.e.recompute(&d, Some(&comp)).result(&comp)?.state.clone(),
    };
    let mut p = Map::new();
    p.insert("plane".into(), if a["plane"].is_null() { json!("XY") } else { a["plane"].clone() });
    if !a["offset"].is_null() {
        p.insert("offset".into(), a["offset"].clone());
    }
    spec::validate("sketch", &p, false)?;
    let ((id, made, cids), snap, tx) = c.e.edit(&d, "sketch", c.by(), |s, v| {
        let cm = &v.comps[&comp];
        let sc = v.scope();
        let mut m = Maker::new(vec![], vec![], &sc, "");
        for (i, x) in shapes_of(&a["shapes"]).iter().enumerate() {
            m.add(x).map_err(|e| format!("shape {} ({}): {e}", i + 1, x["type"].as_str().unwrap_or("?")))?;
        }
        let cids = add_constraints(&mut m, &a["constraints"])?;
        check_dim_names(&m.cons)?;
        let made = m.made.clone();
        let r = solve_for(&st, &p, &sc, &m.ents, &m.cons, None)?;
        if !r.solved && a["force"].as_bool() != Some(true) {
            return Err(format!("the sketch cannot be solved, nothing was added: {}", r.errors.join("; ")));
        }
        let (id, mut sets) = new_feature(s, cm, "sketch", a, c.by())?;
        p.iter().for_each(|(k, v)| sets.push(set(&id, &format!("p.{k}"), v.clone())));
        store_sketch(&mut sets, &id, &m.ents, &m.cons, &r);
        Ok((sets, (id, made, cids)))
    })?;
    let r = snap.result(&comp)?;
    if let Some(x) = r.status.iter().find(|x| x.id == id).filter(|x| x.state == "error" && a["force"].as_bool() != Some(true)) {
        let m = x.messages.join("; ");
        if let Some(t) = tx {
            c.e.rollback(&d, c.by(), &t);
        }
        return Err(format!("the sketch was not added: {m}"));
    }
    let mut o = json!({"id": id, "name": snap.view.feature(&id, None)?.name});
    if !made.is_empty() {
        o["entities"] = Value::Array(made.iter().zip(shapes_of(&a["shapes"])).map(|(e, s)| json!({"shape": s["type"], "ids": e})).collect());
    }
    if !cids.is_empty() {
        o["constraints"] = json!(cids);
    }
    if let Value::Object(m) = sketch_info(&r.state, &id) {
        m.into_iter().for_each(|(k, v)| o[k] = v);
    }
    Ok(o.into())
}

fn store_sketch(sets: &mut Sets, id: &str, ents: &Items, cons: &Items, r: &Solved) {
    for (k, v) in ents {
        let v = if r.solved { r.store.iter().find(|x| x.0 == *k).map_or(v, |x| &x.1) } else { v };
        sets.push(set(id, &format!("e.{k}"), v.clone()));
    }
    for (k, v) in cons {
        let v = r.store_cons.iter().find(|x| x.0 == *k).map_or(v, |x| &x.1);
        sets.push(set(id, &format!("c.{k}"), v.clone()));
    }
}

fn sketch_edit(c: &Cx, a: &Value) -> R<Reply> {
    let d = c.doc(a)?;
    let s0 = d.snap();
    let f0 = s0.view.feature(a["sketch"].as_str().unwrap_or(""), None)?.clone();
    if f0.ty != "sketch" {
        return Err(format!("'{}' is a {}, not a sketch", f0.name, f0.ty));
    }
    c.may_edit(&d, &f0.comp)?;
    let st = c.e.state_at(&d, &f0.comp, &f0.id, true)?.state;
    let fix_what = fix_kinds(&a["fix"])?;
    let what = if a["remove_redundant"] == true {
        "remove redundant constraints in"
    } else if fix_what.is_some() {
        "close gaps in"
    } else {
        "edit"
    };
    let ((made, cids, dropped, (fixed, unfixed), held), snap, tx) = c.e.edit(&d, a["label"].as_str().unwrap_or(&format!("{what} {}", f0.name)), c.by(), |_, v| {
        let f = v.feature(&f0.id, None)?;
        let sc = v.scope();
        let (mut ents, mut cons) = (f.ents.clone(), f.cons.clone());
        let mut p = f.p.clone();
        let mut sets: Sets = vec![];
        for k in ["plane", "offset"] {
            if !a[k].is_null() {
                p.insert(k.into(), a[k].clone());
                sets.push(set(&f.id, &format!("p.{k}"), a[k].clone()));
            }
        }
        for id in shapes_of(&a["remove"]) {
            let id = id.as_str().ok_or("'remove' is a list of ids")?;
            // a curve of a section (`e5.3`) goes with the whole section `e5` (decisions/0050)
            let id = match id.split_once('.') {
                Some((h, _)) if ents.iter().any(|e| e.0 == h && e.1["mode"] == "intersection") => h,
                _ => id,
            };
            let n = ents.len() + cons.len();
            ents.retain(|e| e.0 != id);
            cons.retain(|e| e.0 != id);
            if ents.len() + cons.len() == n {
                return Err(format!("no entity or constraint '{id}' in {}", f.name));
            }
        }
        // constraints on removed entities go with them
        let live = |r: &str| matches!(r, "o" | "origin" | "x" | "y" | "X" | "Y") || ents.iter().any(|e| e.0 == r.split('.').next().unwrap_or(""));
        cons.retain(|c| c.1["of"].as_array().is_none_or(|o| o.iter().all(|r| r.as_str().is_some_and(live))));
        if let Some(m) = a["set"].as_object() {
            for (id, ch) in m {
                let it = ents.iter_mut().chain(cons.iter_mut()).find(|e| e.0 == *id).ok_or_else(|| format!("no entity or constraint '{id}' in {}", f.name))?;
                for (k, x) in ch.as_object().ok_or("'set' maps ids to objects of changed fields")? {
                    if k == "active" && !x.is_null() && !x.is_boolean() {
                        return Err(format!("'active' of {id} is true or false, got {x}"));
                    }
                    // a constraint is on unless it says otherwise: on is not stored
                    if x.is_null() || (k == "active" && *x == true) {
                        it.1.as_object_mut().unwrap().shift_remove(k);
                    } else {
                        it.1[k] = x.clone();
                    }
                }
            }
        }
        // the constraints the solver suggests removing, when they only repeat others
        let mut dropped: Vec<String> = vec![];
        if a["remove_redundant"] == true {
            let r0 = solve_for(&st, &p, &sc, &ents, &cons, None)?;
            let mut clash = vec![];
            for id in &r0.suggest {
                match r0.cons.iter().find(|c| c.id == *id).and_then(|c| c.problem.as_deref()) {
                    Some(x) if x.starts_with("redundant") => dropped.push(id.clone()),
                    Some(x) => clash.push(format!("{id}: {x}")),
                    None => {}
                }
            }
            if !clash.is_empty() {
                return Err(format!(
                    "remove_redundant removes only redundant constraints, nothing was changed; these conflict and need your choice: {}. Remove one with sketch_edit {{remove: [id]}} or change a value with 'set'",
                    clash.join("; ")
                ));
            }
            cons.retain(|c| !dropped.contains(&c.0));
        }
        let mut m = Maker::new(ents, cons, &sc, "");
        if let Some(x) = a["sides"].as_object() {
            let g = x.get("shape").and_then(|v| v.as_str()).ok_or("'sides' needs 'shape': the id of a polygon (its entities' group)")?;
            let n = x.get("n").and_then(|v| v.as_u64()).ok_or("'sides' needs 'n'")? as usize;
            let made = m.polygon_sides(g, n)?;
            m.made.push(made);
        }
        for (i, x) in shapes_of(&a["add"]).iter().enumerate() {
            m.add(x).map_err(|e| format!("shape {} ({}): {e}", i + 1, x["type"].as_str().unwrap_or("?")))?;
        }
        for x in shapes_of(&a["fillet"]) {
            let l = x["lines"].as_array().filter(|l| l.len() == 2).ok_or("a sketch fillet needs 'lines': [e1, e2] and 'r'")?;
            let id = m.fillet_at(l[0].as_str().unwrap_or(""), l[1].as_str().unwrap_or(""), &x["r"], true, x["keep_corner"] == true)?;
            m.made.push(vec![id]);
        }
        for x in shapes_of(&a["chamfer"]) {
            let l = x["lines"].as_array().filter(|l| l.len() == 2).ok_or("a sketch chamfer needs 'lines': [e1, e2] and 'd'")?;
            let id = m.chamfer(l[0].as_str().unwrap_or(""), l[1].as_str().unwrap_or(""), &x["d"], x.get("d2").filter(|v| !v.is_null()))?;
            m.made.push(vec![id]);
        }
        for x in shapes_of(&a["extend"]) {
            let p = x["at"].as_array().filter(|p| p.len() == 2).ok_or("'extend' needs 'entity' and 'at': a point near the end to lengthen")?;
            m.extend(x["entity"].as_str().unwrap_or(""), [p[0].as_f64().unwrap_or(0.0), p[1].as_f64().unwrap_or(0.0)])?;
        }
        if let Some(x) = a["mirror"].as_object() {
            let ids: Vec<String> = shapes_of(x.get("entities").unwrap_or(&Value::Null)).iter().filter_map(|v| v.as_str().map(String::from)).collect();
            let made = m.mirror(&ids, x.get("about").and_then(|v| v.as_str()).ok_or("'mirror' needs 'about': a line id, x or y")?)?;
            m.made.push(made);
        }
        if let Some(x) = a["ellipse_axes"].as_str() {
            let made = m.ellipse_axes(x)?;
            m.made.push(made);
        }
        if let Some(x) = a["pattern"].as_object() {
            let ids: Vec<String> = shapes_of(x.get("entities").unwrap_or(&Value::Null)).iter().filter_map(|v| v.as_str().map(String::from)).collect();
            let count = x.get("count").and_then(|v| v.as_u64()).ok_or("'pattern' needs 'count'")? as usize;
            let n = |k: &str, d: f64| x.get(k).and_then(|v| v.as_f64()).unwrap_or(d);
            let made = match x.get("kind").and_then(|v| v.as_str()).unwrap_or("linear") {
                "circular" => m.pattern_circular(&ids, count, n("angle", 360.0), x.get("center").and_then(|v| v.as_str()).unwrap_or("o"))?,
                _ => m.pattern_linear(&ids, count, [n("dx", 0.0), n("dy", 0.0)])?,
            };
            m.made.push(made);
        }
        if let Some(x) = a["offset_curves"].as_object() {
            let ids: Vec<String> = shapes_of(x.get("entities").unwrap_or(&Value::Null)).iter().filter_map(|v| v.as_str().map(String::from)).collect();
            let made = m.offset(&ids, x.get("distance").ok_or("'offset_curves' needs 'distance'")?)?;
            m.made.push(made);
        }
        for x in shapes_of(&a["split"]) {
            let p = x["at"].as_array().filter(|p| p.len() == 2).ok_or("'split' needs 'entity' and 'at': [x, y], a point on the curve where it is cut")?;
            let made = m.split(x["entity"].as_str().unwrap_or(""), [p[0].as_f64().unwrap_or(0.0), p[1].as_f64().unwrap_or(0.0)])?;
            m.made.push(made);
        }
        for (k, x) in [("rotate", &a["rotate"]), ("scale", &a["scale"])] {
            let Some(x) = x.as_object() else { continue };
            let ids: Vec<String> = shapes_of(x.get("entities").unwrap_or(&Value::Null)).iter().filter_map(|v| v.as_str().map(String::from)).collect();
            let center = x.get("center").cloned().unwrap_or(json!("o"));
            let copy = x.get("copy") == Some(&json!(true));
            let n = |f: &str| x.get(f).ok_or(format!("'{k}' needs '{f}'")).and_then(|v| sc.num(v).map_err(|e| format!("'{k}.{f}': {e}")));
            let made = if k == "rotate" { m.rotate(&ids, &center, n("angle")?, copy)? } else { m.scale(&ids, &center, n("factor")?, copy)? };
            m.made.push(made);
        }
        for x in shapes_of(&a["trim"]) {
            let p = x["at"].as_array().filter(|p| p.len() == 2).ok_or("'trim' needs 'entity' and 'at': a point on the piece to remove")?;
            m.trim(x["entity"].as_str().unwrap_or(""), [p[0].as_f64().unwrap_or(0.0), p[1].as_f64().unwrap_or(0.0)])?;
        }
        let mut cids = add_constraints(&mut m, &a["constrain"])?;
        let mut typed = cids.clone();
        typed.extend(a["set"].as_object().into_iter().flatten().filter(|(_, ch)| !ch["value"].is_null()).map(|(id, _)| id.clone()));
        turn_negative(&mut m.cons, &typed, &sc);
        // coincident for ends that almost meet, horizontal or vertical for lines almost along an axis;
        // each is kept only when the sketch still solves without new problems
        let (mut fixed, mut unfixed): (Vec<Value>, Vec<Value>) = (vec![], vec![]);
        if let Some(kinds) = &fix_what {
            let r0 = solve_for(&st, &p, &sc, &m.ents, &m.cons, None)?;
            let bad = |r: &Solved| r.cons.iter().filter(|c| c.problem.is_some()).count();
            let (mut n_bad, ok0) = (bad(&r0), r0.solved);
            for x in fixes(&analyse(&r0, default_tol(&r0)), kinds) {
                let ty = x["type"].as_str().unwrap_or("").to_string();
                let of: Vec<String> = x["of"].as_array().map_or(vec![], |l| l.iter().filter_map(|v| v.as_str().map(String::from)).collect());
                let refs: Vec<&str> = of.iter().map(|s| s.as_str()).collect();
                let id = m.con(&ty, &refs, None);
                match solve_for(&st, &p, &sc, &m.ents, &m.cons, None) {
                    Ok(r) if (r.solved || !ok0) && bad(&r) <= n_bad => {
                        n_bad = bad(&r);
                        cids.push(id.clone());
                        fixed.push(json!({"id": id, "type": ty, "of": of}));
                    }
                    _ => {
                        m.cons.pop();
                        unfixed.push(json!({"type": ty, "of": of, "why": "it would contradict or repeat other constraints; move the ends with 'drag' or change the dimensions that hold them apart"}));
                    }
                }
            }
        }
        if a["define"] == true {
            let (ents, cons) = (m.ents.clone(), m.cons.clone());
            let (added, _) = define(&st, &p, &sc, &ents, &cons, &mut || m.con("_", &[], None))?;
            m.cons.retain(|c| c.1["type"] != "_");
            cids.extend(added.iter().map(|x| x.0.clone()));
            m.cons.extend(added);
        }
        let pull = match a["drag"].as_object() {
            Some(q) => Some((q.get("point").and_then(|x| x.as_str()).ok_or("'drag' needs 'point'")?.to_string(), {
                let t = q.get("to").and_then(|x| x.as_array()).filter(|t| t.len() == 2).ok_or("'drag' needs 'to': [x, y]")?;
                [t[0].as_f64().unwrap_or(0.0), t[1].as_f64().unwrap_or(0.0)]
            })),
            None => None,
        };
        check_dim_names(&m.cons)?;
        // a renamed dimension: this sketch's own expressions follow before it is solved, the rest of the document in
        // Engine::edit (decisions/0024)
        let rules = crate::refs::dim_renames(&f.name, &f.id, &f.cons, &m.cons);
        let what = format!("{} ({})", f.name, f.id);
        let mut rw = crate::refs::follow_items(&what, &mut m.cons, &rules);
        rw.extend(crate::refs::follow_items(&what, &mut m.ents, &rules));
        crate::engine::note("rewritten_expressions", rw);
        // named dimensions of this sketch are read with their new values (s1.height = s1.width*2)
        let sc = v.scope_with(Some((&f.id, &m.cons)));
        let r = solve_for(&st, &p, &sc, &m.ents, &m.cons, pull.as_ref().map(|x| (x.0.as_str(), x.1)))?;
        if let Some(e) = m.pulled_back(&r).filter(|_| a["force"].as_bool() != Some(true)) {
            return Err(e);
        }
        if !r.solved && a["force"].as_bool() != Some(true) {
            return Err(format!("the change was not made, the sketch could not be solved: {}", r.errors.join("; ")));
        }
        drop_flips(&mut m.cons);
        for (k, _) in f.ents.iter().filter(|x| !m.ents.iter().any(|y| y.0 == x.0)) {
            sets.push(set(&f.id, &format!("e.{k}"), Value::Null));
        }
        for (k, _) in f.cons.iter().filter(|x| !m.cons.iter().any(|y| y.0 == x.0)) {
            sets.push(set(&f.id, &format!("c.{k}"), Value::Null));
        }
        store_sketch(&mut sets, &f.id, &m.ents, &m.cons, &r);
        Ok((sets, (m.made.clone(), cids, dropped, (fixed, unfixed), (r.held.clone(), m.notes.clone()))))
    })?;
    let _: Option<Tx> = tx;
    let r = snap.result(&f0.comp)?;
    let mut o = json!({"id": f0.id, "name": snap.view.feature(&f0.id, None)?.name});
    if !made.is_empty() {
        o["added"] = json!(made);
    }
    if !cids.is_empty() {
        o["constraints"] = json!(cids);
    }
    if a["remove_redundant"] == true {
        o["removed"] = json!(dropped);
    }
    let (held, notes) = held;
    if let Some(h) = held {
        o["held"] = json!(h);
    }
    if !notes.is_empty() {
        o["notes"] = json!(notes);
    }
    if fix_what.is_some() {
        o["fixed"] = json!(fixed);
        if !unfixed.is_empty() {
            o["not_fixed"] = json!(unfixed);
        }
    }
    if let Value::Object(m) = sketch_info(&r.state, &f0.id) {
        m.into_iter().for_each(|(k, v)| o[k] = v);
    }
    let broken: Vec<Value> = r.status.iter().filter(|s| s.state == "error" && s.id != f0.id).map(|s| json!({"id": s.id, "message": s.messages.first()})).collect();
    if !broken.is_empty() {
        o["other_features_with_errors"] = json!(broken);
    }
    Ok(o.into())
}

/// What `sketch_edit {fix}` repairs: true is both kinds, or a list of "near" (join ends) and "hv" (horizontal or vertical lines).
fn fix_kinds(v: &Value) -> R<Option<Vec<&'static str>>> {
    let one = |x: &Value| match x.as_str() {
        Some("near") => Ok("near"),
        Some("hv") => Ok("hv"),
        _ => Err(format!("'fix' is true or a list of \"near\" (join ends that almost meet) and \"hv\" (make lines that are almost horizontal or vertical exactly so), got {x}")),
    };
    Ok(match v {
        Value::Null | Value::Bool(false) => None,
        Value::Bool(true) => Some(vec!["near", "hv"]),
        Value::String(_) => Some(vec![one(v)?]),
        Value::Array(l) => Some(l.iter().map(one).collect::<R<Vec<_>>>()?),
        x => return Err(one(x).unwrap_err()),
    })
}

fn sketch_get(c: &Cx, a: &Value) -> R<Reply> {
    let d = c.doc(a)?;
    let s = d.snap();
    let f = s.view.feature(a["sketch"].as_str().unwrap_or(""), None)?;
    let st = &s.result(&f.comp)?.state;
    let mut o = json!({"id": f.id, "name": f.name, "params": f.p});
    if let Ok(k) = st.sketch(&f.id) {
        o["frame"] = json!({"origin": v3(k.frame.o), "x": v3(k.frame.x), "y": v3(k.frame.y), "normal": v3(k.frame.z)});
    }
    o["entities"] = json!(f.ents.iter().cloned().collect::<Map<_, _>>());
    o["constraints"] = json!(f.cons.iter().cloned().collect::<Map<_, _>>());
    if let Value::Object(m) = sketch_info(st, &f.id) {
        m.into_iter().for_each(|(k, v)| o[k] = v);
    }
    if o["analysis"].is_null() {
        if let Ok(k) = st.sketch(&f.id) {
            o["analysis"] = json!(analyse(&k.solved, default_tol(&k.solved)));
        }
    }
    Ok(o.into())
}

/// Turns names of sketches and features in parameters into ids, so that renaming does not break references.
fn stabilize(v: &View, comp: &str, ty: &str, p: &mut Map<String, Value>) {
    let find = |s: &str| v.comps.get(comp).and_then(|c| { let mut i = c.features.iter().filter(|f| f.name.eq_ignore_ascii_case(s)); i.next().filter(|_| i.next().is_none()) }).map(|f| f.id.clone());
    let keys: Vec<&str> = spec::spec(ty).map_or(vec![], |s| s.params.iter().filter(|q| !matches!(q.ty, spec::Ty::Text | spec::Ty::Enum | spec::Ty::Length | spec::Ty::Angle | spec::Ty::Number | spec::Ty::Int)).map(|q| q.name).collect());
    fn go(v: &mut Value, find: &dyn Fn(&str) -> Option<String>) {
        match v {
            Value::String(s) => {
                if let Some(id) = find(s) {
                    *s = id;
                } else if let Some((h, t)) = s.clone().split_once('.') {
                    if let Some(id) = find(h) {
                        *s = format!("{id}.{t}");
                    }
                }
            }
            Value::Array(a) => a.iter_mut().for_each(|x| go(x, find)),
            Value::Object(o) => o.values_mut().for_each(|x| go(x, find)),
            _ => {}
        }
    }
    for k in keys {
        if let Some(x) = p.get_mut(k) {
            go(x, &find);
        }
    }
}

/// Validated parameters of a feature from a call.
pub fn feature_input(v: &View, comp: &str, ty: &str, p: &Value, partial: bool) -> R<Map<String, Value>> {
    let mut p = p.as_object().cloned().unwrap_or_default();
    spec::validate(ty, &p, partial)?;
    stabilize(v, comp, ty, &mut p);
    Ok(p)
}

fn embed_plugin(c: &Cx, s: &crate::doc::Store, v: &View, p: &Map<String, Value>, sets: &mut Sets) -> R<()> {
    let n = p.get("plugin").and_then(|x| x.as_str()).unwrap_or("");
    if v.plugins.contains_key(n) {
        return Ok(());
    }
    let i = c.e.plugin(n, v).ok_or_else(|| format!("no plugin feature '{n}'. Use plugin_list to see what is installed"))?;
    // the document carries the source, so it opens the same everywhere
    let id = s.new_id("plug", &[]);
    sets.extend([set(&id, "kind", json!("plugin")), set(&id, "name", json!(n)), set(&id, "source", json!(*i.source))]);
    Ok(())
}

/// Editing or creating an Extrude Intersect opts it into safe recomputation.
pub fn guard_extrude_intersection(ty: &str, p: &mut Map<String, Value>) {
    if ty == "extrude" && p.get("op").and_then(Value::as_str) == Some("intersect") {
        p.insert("require_overlap".into(), json!(true));
    }
}

fn feature_add(c: &Cx, a: &Value) -> R<Reply> {
    let ty = a["type"].as_str().unwrap_or("");
    if ty == "sketch" {
        let mut b = a["params"].clone();
        for k in ["doc", "component", "name", "after"] {
            if !a[k].is_null() {
                b[k] = a[k].clone();
            }
        }
        return sketch(c, &b);
    }
    let d = c.doc(a)?;
    let comp = comp_id(&d.snap().view, a)?;
    c.may_edit(&d, &comp)?;
    let label = format!("add {ty}");
    let intersection = ty == "extrude" && a["params"]["op"] == "intersect";
    let prepare = |s: &mut crate::doc::Store, v: &View| {
        let mut p = feature_input(v, &comp, ty, &a["params"], false)?;
        guard_extrude_intersection(ty, &mut p);
        let (id, mut sets) = new_feature(s, v.comp(&comp)?, ty, a, c.by())?;
        if ty == "custom" {
            embed_plugin(c, s, v, &p, &mut sets)?;
        }
        p.into_iter().for_each(|(k, v)| sets.push(set(&id, &format!("p.{k}"), v)));
        Ok((sets, id))
    };
    let (id, snap, tx) = if intersection {
        c.e.edit_intersection(&d, &label, c.by(), &comp, a["force"] == true, |s, v| {
            let (sets, id) = prepare(s, v)?;
            Ok((sets, id.clone(), id))
        })
    } else {
        c.e.edit(&d, &label, c.by(), prepare)
    }?;
    let bad = snap.result(&comp)?.status.iter().find(|s| s.id == id && s.state == "error").map(|s| s.messages.join("; "));
    if let (Some(m), true, Some(t)) = (bad, a["force"].as_bool() != Some(true), tx) {
        c.e.rollback(&d, c.by(), &t);
        return Err(format!("{ty} was not added: {m}"));
    }
    Ok(report(&snap, &comp, &id).into())
}

fn editing_intersection(f: &Feature, p: &Value) -> bool {
    f.ty == "extrude" && p.as_object().is_some_and(|p| p.get("op").or_else(|| f.p.get("op")).and_then(Value::as_str) == Some("intersect"))
}

fn feature_edit(c: &Cx, a: &Value) -> R<Reply> {
    let d = c.doc(a)?;
    let s0 = d.snap();
    let of = if a["component"].is_null() { None } else { Some(comp_id(&s0.view, a)?) };
    let f0 = s0.view.feature(a["feature"].as_str().unwrap_or(""), of.as_deref())?.clone();
    c.may_edit(&d, &f0.comp)?;
    let was_bad = s0.result(&f0.comp)?.status.iter().any(|s| s.id == f0.id && s.state == "error");
    let label = format!("edit {}", f0.name);
    let intersection = editing_intersection(&f0, &a["params"]);
    let prepare = |s: &mut crate::doc::Store, v: &View| {
        let f = v.feature(&f0.id, None)?;
        if editing_intersection(f, &a["params"]) != intersection {
            return Err("the operation changed while editing. Open the command again".into());
        }
        let cm = &v.comps[&f.comp];
        let mut sets = vec![];
        if !a["params"].is_null() {
            let mut p = feature_input(v, &f.comp, &f.ty, &a["params"], true)?;
            if intersection {
                p.insert("require_overlap".into(), json!(true));
            }
            let mut whole = f.p.clone();
            whole.extend(p.clone());
            spec::validate(&f.ty, &whole, false)?;
            if f.ty == "custom" {
                embed_plugin(c, s, v, &whole, &mut sets)?;
            }
            p.into_iter().for_each(|(k, v)| sets.push(set(&f.id, &format!("p.{k}"), v)));
        }
        if let Some(n) = a["name"].as_str() {
            if n.is_empty() || n.contains(['.', '|', '&', '(', ')', '#', '/']) {
                return Err("a feature name must not be empty or contain . | & ( ) # /".into());
            }
            sets.push(set(&f.id, "name", json!(n)));
        }
        if let Some(x) = a["suppressed"].as_bool() {
            sets.push(set(&f.id, "suppressed", json!(x)));
        }
        if let Some(m) = a["move_after"].as_str() {
            let mut rest = cm.clone();
            rest.features.retain(|x| x.id != f.id);
            sets.push(set(&f.id, "pos", json!(next_pos(&rest, Some(m))?)));
        }
        Ok((sets, ()))
    };
    let (_, snap, tx) = if intersection {
        c.e.edit_intersection(&d, &label, c.by(), &f0.comp, a["force"] == true || was_bad, |s, v| {
            let (sets, ()) = prepare(s, v)?;
            Ok((sets, (), f0.id.clone()))
        })
    } else {
        c.e.edit(&d, &label, c.by(), prepare)
    }?;
    let bad = snap.result(&f0.comp)?.status.iter().find(|s| s.id == f0.id && s.state == "error").map(|s| s.messages.join("; "));
    if let (Some(m), false, true, Some(t)) = (bad, was_bad, a["force"].as_bool() != Some(true), tx) {
        c.e.rollback(&d, c.by(), &t);
        return Err(format!("the change was not made: {m}"));
    }
    Ok(report(&snap, &f0.comp, &f0.id).into())
}

fn uses(f: &Feature, id: &str) -> bool {
    let t = serde_json::to_string(&json!([f.p, f.ents])).unwrap_or_default();
    t.match_indices(id).any(|(i, _)| {
        let b = t.as_bytes();
        let ok = |c: Option<&u8>| c.is_none_or(|c| !c.is_ascii_alphanumeric() && *c != b'_');
        ok(if i == 0 { None } else { b.get(i - 1) }) && ok(b.get(i + id.len()))
    })
}

fn feature_delete(c: &Cx, a: &Value) -> R<Reply> {
    let d = c.doc(a)?;
    let s0 = d.snap();
    let of = if a["component"].is_null() { None } else { Some(comp_id(&s0.view, a)?) };
    let list: Vec<std::sync::Arc<Feature>> = shapes_of(&a["features"]).iter().map(|x| s0.view.feature(x.as_str().unwrap_or(""), of.as_deref()).cloned()).collect::<R<_>>()?;
    if list.is_empty() {
        return Err("give the 'features' to delete".into());
    }
    for f in &list {
        c.may_edit(&d, &f.comp)?;
    }
    let mut del: Vec<std::sync::Arc<Feature>> = list;
    let mut i = 0;
    let mut deps = vec![];
    while i < del.len() {
        let f = del[i].clone();
        for x in &s0.view.comps[&f.comp].features {
            if !del.iter().any(|y| y.id == x.id) && uses(x, &f.id) {
                if a["with_dependents"].as_bool() == Some(true) {
                    del.push(x.clone());
                } else {
                    deps.push(format!("{} ({})", x.name, x.id));
                }
            }
        }
        i += 1;
    }
    deps.dedup();
    let (_, snap, _) = c.e.edit(&d, &format!("delete {}", del.iter().map(|f| f.name.clone()).take(3).collect::<Vec<_>>().join(", ")), c.by(), |_, _| Ok((del.iter().map(|f| set(&f.id, "_del", json!(true))).collect(), ())))?;
    let comp = &del[0].comp;
    let r = snap.result(comp)?;
    let broken: Vec<Value> = r.status.iter().filter(|s| s.state == "error").map(|s| json!({"id": s.id, "message": s.messages.first()})).collect();
    let mut o = json!({"deleted": del.iter().map(|f| f.name.clone()).collect::<Vec<_>>(), "bodies": r.state.bodies.iter().take(30).map(|b| body_info(&snap.view.comps[comp], b)).collect::<Vec<_>>()});
    if !deps.is_empty() {
        o["still_referred_to_by"] = json!(deps);
    }
    if !broken.is_empty() {
        o["features_with_errors"] = json!(broken);
    }
    Ok(o.into())
}

fn feature_types(_: &Cx, a: &Value) -> R<Reply> {
    let want: Vec<String> = shapes_of(&a["types"]).iter().filter_map(|x| x.as_str().map(String::from)).collect();
    if want.is_empty() {
        let l: Vec<Value> = spec::SPECS.iter().filter(|s| s.ty != "import").map(|s| json!({"type": s.ty, "group": s.group, "doc": s.doc, "params": s.params.iter().map(|p| if p.required { format!("{}*", p.name) } else { p.name.to_string() }).collect::<Vec<_>>().join(" ")})).collect();
        return Ok(json!({"types": l, "hint": "params with * are required; pass types: [...] for full descriptions and examples"}).into());
    }
    let l = want.iter().map(|t| spec::spec(t).map(spec::describe).ok_or_else(|| if ["text", "rect", "circle", "line", "arc", "polygon", "slot", "spline"].contains(&t.as_str()) { format!("'{t}' is a shape of the tool 'sketch', not a feature. See guide 'sketches'") } else { spec::validate(t, &Default::default(), true).err().unwrap_or_default() })).collect::<R<Vec<_>>>()?;
    Ok(json!({"types": l}).into())
}

/// The geometry of a neighbour as this part sees it: the neighbour's solids moved into this part's coordinates.
fn reference_shape(s: &Snap, asm_id: &str, at: &str, from: &str) -> R<(Shape, String)> {
    let occ = crate::asm::occurrences(&s.view, &s.results, asm_id, &s.placed);
    let me = occ.iter().find(|o| o.path == at).ok_or("this part is no longer in the assembly where the reference was made")?;
    let src = occ.iter().find(|o| o.path == from).ok_or("the part the reference comes from is no longer in the assembly")?;
    let r = s.result(&src.comp)?;
    let rel = me.xf.inv().mul(&src.xf);
    let l: Vec<Shape> = r.state.bodies.iter().filter(|b| !b.mesh && !b.reference).map(|b| b.shape.transform(&rel)).collect::<Result<_, _>>()?;
    if l.is_empty() {
        return Err(format!("'{}' has no solid to refer to", s.view.comps[&src.comp].name));
    }
    let name = from.split('/').map(|i| s.view.instance(i).map(|x| x.name.clone()).unwrap_or_default()).collect::<Vec<_>>().join(" ");
    Ok((Shape::compound(&l)?, name))
}

/// Finds an occurrence below an assembly by instance id, name, or a path of names joined with '/'.
fn occurrence_path(s: &Snap, asm_id: &str, q: &str) -> R<String> {
    let occ = crate::asm::occurrences(&s.view, &s.results, asm_id, &s.placed);
    let names = |p: &str| p.split('/').map(|i| s.view.instance(i).map(|x| x.name.clone()).unwrap_or_default()).collect::<Vec<_>>().join("/");
    let hit: Vec<&crate::asm::Occ> = occ.iter().filter(|o| !o.path.is_empty() && (o.path == q || names(&o.path).eq_ignore_ascii_case(q) || o.path.rsplit('/').next().and_then(|i| s.view.instance(i).ok()).is_some_and(|i| i.name.eq_ignore_ascii_case(q)))).collect();
    match hit.len() {
        1 => Ok(hit[0].path.clone()),
        0 => Err(format!("no part '{q}' in the assembly. Parts: {}", occ.iter().filter(|o| !o.path.is_empty()).map(|o| names(&o.path)).collect::<Vec<_>>().join(", "))),
        _ => Err(format!("'{q}' is there more than once, give the path: {}", hit.iter().map(|o| names(&o.path)).collect::<Vec<_>>().join(", "))),
    }
}

fn reference(c: &Cx, a: &Value) -> R<Reply> {
    let d = c.doc(a)?;
    let s = d.snap();
    let act = a["action"].as_str().unwrap_or("add");
    match act {
        "add" => {
            let comp = comp_id(&s.view, a)?;
            if comp == crate::doc::ROOT {
                return Err("say in 'component' which part you are working on; the reference is copied into it".into());
            }
            c.may_edit(&d, &comp)?;
            let asm_id = match a["assembly"].as_str() {
                Some(x) => s.view.comp(x)?.id.clone(),
                None => crate::doc::ROOT.to_string(),
            };
            let at = match a["at"].as_str() {
                Some(q) => occurrence_path(&s, &asm_id, q)?,
                None => {
                    let l: Vec<String> = crate::asm::occurrences(&s.view, &s.results, &asm_id, &s.placed).into_iter().filter(|o| o.comp == comp).map(|o| o.path).collect();
                    match l.len() {
                        1 => l[0].clone(),
                        0 => return Err(format!("'{}' is not placed in that assembly", s.view.comps[&comp].name)),
                        _ => return Err("this part is placed more than once: say in 'at' which instance you are working in".into()),
                    }
                }
            };
            let from = occurrence_path(&s, &asm_id, a["from"].as_str().ok_or("say in 'from' which neighbour to refer to")?)?;
            if from == at || at.starts_with(&format!("{from}/")) || from.starts_with(&format!("{at}/")) {
                return Err("a part cannot refer to itself or to an assembly it is in".into());
            }
            let (shape, name) = reference_shape(&s, &asm_id, &at, &from)?;
            let bytes = shape.to_brep()?;
            let mut a2 = a.clone();
            if a2["name"].is_null() {
                a2["name"] = json!(format!("Ref {name}").replace(['.', '|', '&', '(', ')', '#', '/'], " "));
            }
            let (id, snap, _) = c.e.edit(&d, &format!("reference to {name}"), c.by(), |st, v| {
                let h = st.add_blob(bytes.clone());
                let (id, mut sets) = new_feature(st, &v.comps[&comp], "reference", &a2, c.by())?;
                for (k, x) in [("blob", json!(h)), ("from", json!(from)), ("assembly", json!(asm_id)), ("at", json!(at))] {
                    sets.push(set(&id, &format!("p.{k}"), x));
                }
                Ok((sets, id))
            })?;
            Ok(report(&snap, &comp, &id).into())
        }
        "update" | "list" => {
            let of = if a["component"].is_null() { None } else { Some(comp_id(&s.view, a)?) };
            let refs: Vec<Feature> = s.view.comps.values().filter(|cm| of.as_ref().is_none_or(|o| *o == cm.id)).flat_map(|cm| cm.features.iter().filter(|f| f.ty == "reference").map(|f| (**f).clone())).filter(|f| a["feature"].as_str().is_none_or(|n| n == f.name || n == f.id)).collect();
            let mut out = vec![];
            let mut sets_all: Vec<(String, Vec<u8>)> = vec![];
            for f in &refs {
                let g = |k: &str| f.p.get(k).and_then(|v| v.as_str()).unwrap_or("").to_string();
                let now: R<Vec<u8>> = reference_shape(&s, &g("assembly"), &g("at"), &g("from")).and_then(|(x, _)| x.to_brep().map_err(|e| e.to_string()));
                let row = match now {
                    Ok(b) => {
                        let same = crate::doc::hash_bytes(&b) == g("blob");
                        if !same && act == "update" {
                            sets_all.push((f.id.clone(), b));
                        }
                        json!({"feature": f.name, "component": s.view.comps[&f.comp].name, "up_to_date": same})
                    }
                    Err(e) => json!({"feature": f.name, "component": s.view.comps[&f.comp].name, "error": e}),
                };
                out.push(row);
            }
            if !sets_all.is_empty() {
                c.e.edit(&d, "update references", c.by(), |st, _| {
                    let mut sets = vec![];
                    for (id, b) in &sets_all {
                        let h = st.add_blob(b.clone());
                        sets.push(set(id, "p.blob", json!(h)));
                    }
                    Ok((sets, ()))
                })?;
            }
            Ok(json!({"references": out, "updated": sets_all.len()}).into())
        }
        x => Err(format!("unknown action '{x}' (add, update, list)")),
    }
}

pub static TOOLS: &[Tool] = &[
    Tool {
        name: "reference", group: "model",
        doc: "Builds a part in the context of its assembly: copies a neighbouring part, placed where it sits relative to this part, into this part as a see-through reference. Sketch on its faces, project its edges, extrude up to it; it is left out of mass, drawings and exports. When the neighbour changes, 'update' copies it again ('list' tells which are out of date).",
        props: r#"{"doc":null,"component":{"type":"string","description":"the part you work on"},"from":{"type":"string","description":"the neighbour: instance name or path of names"},"assembly":{"type":"string","description":"assembly both are in; default the root"},"at":{"type":"string","description":"which instance of your part, when it is placed more than once"},"name":{"type":"string","description":"feature name"},"action":{"type":"string","enum":["add","update","list"],"description":"default add"},"feature":{"type":"string","description":"update or list only this reference"}}"#,
        required: &[], read: false, run: reference,
    },
    Tool {
        name: "feature_types", group: "modelling",
        doc: "Catalogue of feature types (extrude, revolve, hole, fillet, shell, patterns, datums, direct edits...) with parameters and examples.",
        props: r#"{"types":{"type":"array","items":{"type":"string"},"description":"types to describe in full; empty lists all"}}"#, required: &[], read: true, run: feature_types,
    },
    Tool {
        name: "sketch", group: "modelling",
        doc: "2D sketch on a plane or flat face. Shapes come fully constrained. Coordinates may be expressions; \"construction\":true: helper geometry. Shapes: rect {center,w,h,r}, circle {center,d}, polygon {center,n,af}, slot {a,b,w}, polyline {pts,closed}, line {a,b}, arc {a,mid,b}, spline {pts,closed}, bspline {poles,knots,degree}, ellipse {center,rx,ry}, text {text,at,size}, point {p}, ref {ref:\"f2.e1\"} (projects edges; mode:\"intersection\": section of a body, e5.0..). E.g. {\"type\":\"circle\",\"center\":[10,0],\"d\":6}. Returns ids, dof, regions.",
        props: r#"{"doc":null,"component":null,"plane":{"description":"XY, XZ, YZ, datum or flat face (f2.end)"},"offset":{"description":"shift along the normal"},"shapes":{"type":"array","items":{"type":"object"},"description":"shapes, see above"},"constraints":{"type":"array","items":{"type":"object"},"description":"extra {type, of, value, name}: a named dimension (letters, digits, _) works in expressions as s1.width; coincident horizontal vertical parallel perpendicular collinear tangent equal concentric midpoint symmetric fix block (stays put, moves with its g: shape) distance(_x,_y) angle radius diameter; active:false turns one off. Points e1.a e1.b e1.c, poles e1.p0; o origin"},"name":{"type":"string","description":"sketch name"},"after":{"type":"string","description":"insert after this feature"},"force":{"type":"boolean","description":"keep even if unsolved"}}"#,
        required: &["shapes"], read: false, run: sketch,
    },
    Tool {
        name: "sketch_edit", group: "modelling",
        doc: "Changes a sketch by ids: add shapes or constraints, set fields ({\"c5\":{\"value\":30}}), remove, fillet, chamfer, trim, extend, split, mirror, offset, pattern, rotate, scale, drag. Solved together; failure changes nothing.",
        props: r#"{"doc":null,"sketch":{"type":"string","description":"id or name"},"add":{"type":"array","items":{"type":"object"},"description":"shapes as in 'sketch'"},"constrain":{"type":"array","items":{"type":"object"},"description":"as in 'sketch'; in 'of' $1 is the first entity of the first shape added in this call, $1.2 its second, $1.a or $1.2.b a point"},"set":{"type":"object","description":"{id: {field: value}}, null removes; {\"c3\": {\"name\": \"width\"}} names a dimension (s1.width in expressions; renaming rewrites them)","additionalProperties":true},"remove":{"type":"array","items":{"type":"string"},"description":"ids"},"fillet":{"type":"array","items":{"type":"object"},"description":"[{lines:[e1,e2], r, keep_corner:true leaves the corner as a point}]"},"chamfer":{"type":"array","items":{"type":"object"},"description":"[{lines:[e1,e2], d, d2}]"},"extend":{"description":"{entity, at:[x,y]}: the end near 'at' to the next curve"},"trim":{"description":"{entity, at}: removes the piece between crossings there"},"split":{"description":"{entity, at}: cuts a line, arc or circle (2 arcs) there; constraints follow ('notes')"},"rotate":{"type":"object","description":"{entities:[ids|g3], center:o|point|[x,y], angle:deg ccw, copy}; in place, ties to the rest must hold"},"scale":{"type":"object","description":"as rotate with factor; numeric sizes scale"},"drag":{"type":"object","description":"{point:\"e1.b\", to:[x,y]}; \"g:<shape>\" moves a whole shape by to:[dx,dy]; 'held' explains a blocked one"},"sides":{"type":"object","description":"{shape:\"g3\", n:8}: polygon side count, keeping centre, size, first side"},"define":{"type":"boolean","description":"constrain what is free without moving it: ends, h/v, sizes, positions"},"mirror":{"type":"object","description":"{entities, about: line id, x or y}: copies tied by symmetry"},"pattern":{"type":"object","description":"{kind:linear|circular, entities, count, dx, dy | angle (360 spreads round), center (point or o)}: linked copies"},"ellipse_axes":{"type":"string","description":"ellipse id: construction axes and foci tied to it"},"offset_curves":{"type":"object","description":"{entities, distance}: positive grows a closed outline"},"plane":{"description":"move to another plane"},"offset":{"description":"shift along the normal"},"label":{"type":"string","description":"name in the history"},"force":{"type":"boolean","description":"keep even if unsolved"},"fix":{"description":"true or [\"near\",\"hv\"]: coincident for 'analysis.near' pairs, h/v for 'analysis.almost_hv' lines; reply 'fixed', 'not_fixed'"},"remove_redundant":{"type":"boolean","description":"removes redundant 'suggest' ids; refused if one conflicts"}}"#,
        required: &["sketch"], read: false, run: sketch_edit,
    },
    Tool { name: "sketch_get", group: "modelling", doc: "Everything in a sketch: entities, constraints, coordinate frame, regions, freedom, and 'analysis': open ends (with the nearest other end), ends that almost meet ('near'), lines almost horizontal or vertical, curves with no size.", props: r#"{"doc":null,"sketch":{"type":"string","description":"sketch id or name"}}"#, required: &["sketch"], read: true, run: sketch_get },
    Tool {
        name: "feature_add", group: "modelling",
        doc: "Adds a feature; returns the bodies and references of new faces. On failure nothing is added and the error says why. Parameters: feature_types. Example: {\"type\":\"extrude\",\"params\":{\"profile\":\"f1\",\"distance\":\"height\"}}",
        props: r#"{"doc":null,"component":null,"type":{"type":"string","description":"feature type"},"params":{"type":"object","description":"parameters of the type; lengths may be expressions","additionalProperties":true},"name":{"type":"string","description":"feature name"},"after":{"type":"string","description":"insert after this feature or \"start\"; default end"},"force":{"type":"boolean","description":"keep even if it fails"}}"#,
        required: &["type", "params"], read: false, run: feature_add,
    },
    Tool {
        name: "feature_edit", group: "modelling",
        doc: "Changes parameters of a feature (only those given; null resets), renames, suppresses or moves it. A change that breaks the feature is taken back.",
        props: r#"{"doc":null,"component":{"type":"string","description":"only if the name is ambiguous"},"feature":{"type":"string","description":"feature id or name"},"params":{"type":"object","description":"parameters to change","additionalProperties":true},"name":{"type":"string","description":"new name; expressions that use the old one (s1.width) are rewritten in the same undo step"},"suppressed":{"type":"boolean","description":"switch off or on"},"move_after":{"type":"string","description":"feature or \"start\""},"force":{"type":"boolean","description":"keep even if it fails"}}"#,
        required: &["feature"], read: false, run: feature_edit,
    },
    Tool {
        name: "feature_delete", group: "modelling", doc: "Deletes features. Tells which remaining ones refer to them.",
        props: r#"{"doc":null,"component":{"type":"string","description":"only if names are ambiguous"},"features":{"type":"array","items":{"type":"string"},"description":"ids or names"},"with_dependents":{"type":"boolean","description":"also delete what refers to them"}}"#, required: &["features"], read: false, run: feature_delete,
    },
];
