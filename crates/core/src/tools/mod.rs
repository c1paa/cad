//! Tools: the one interface through which agents, the window, the command line and scripts work with documents.
mod assembly;
pub mod branch;
pub mod cam;
mod link;
pub mod catalog;
pub(crate) mod docs;
mod extend;
mod inspect;
mod measures;
mod model;
pub mod query;
mod scene;
mod split;

use crate::doc::{Component, View, ROOT};
use crate::engine::{Doc, Engine, Snap};
use crate::geo::Body;
use parking_lot::Mutex;
use serde_json::{json, Map, Value};
use std::sync::Arc;

pub use model::{feature_input, guard_extrude_intersection, sketch_info, solve_for};

pub type R<T> = Result<T, String>;

/// Who is calling, and which document they work on.
pub struct Session {
    pub agent: String,
    pub doc: Mutex<Option<String>>,
}
impl Session {
    pub fn new(agent: &str) -> Arc<Session> {
        Arc::new(Session { agent: agent.into(), doc: Mutex::new(None) })
    }
}

#[derive(Default)]
pub struct Reply {
    pub value: Value,
    /// PNG pictures
    pub images: Vec<Vec<u8>>,
}
impl From<Value> for Reply {
    fn from(value: Value) -> Reply {
        Reply { value, images: vec![] }
    }
}

pub struct Cx<'a> {
    pub e: &'a Arc<Engine>,
    pub s: &'a Arc<Session>,
}

pub struct Tool {
    pub name: &'static str,
    pub group: &'static str,
    pub doc: &'static str,
    /// JSON text: properties of the arguments
    pub props: &'static str,
    pub required: &'static [&'static str],
    /// does not change anything
    pub read: bool,
    pub run: fn(&Cx, &Value) -> R<Reply>,
}

pub fn all() -> Vec<&'static Tool> {
    [docs::TOOLS, branch::TOOLS, model::TOOLS, assembly::TOOLS, link::TOOLS, inspect::TOOLS, extend::TOOLS, catalog::TOOLS, query::TOOLS, cam::TOOLS, scene::TOOLS, split::TOOLS].into_iter().flatten().collect()
}

const DOC_PROP: &str = "document; default current";
const COMPONENT_PROP: &str = "component; default root";

/// Schemas as short as they can be: whatever a client assumes anyway is left out.
fn slim(v: &mut Value) {
    match v {
        Value::Object(o) => {
            if o.get("additionalProperties").is_some_and(|x| x == &Value::Bool(true) || x == &Value::Bool(false)) {
                o.shift_remove("additionalProperties");
            }
            o.values_mut().for_each(slim);
        }
        Value::Array(a) => a.iter_mut().for_each(slim),
        _ => {}
    }
}

pub fn schema(t: &Tool) -> Value {
    let mut p: Map<String, Value> = serde_json::from_str(t.props).unwrap_or_else(|e| panic!("schema of {}: {e}", t.name));
    for (k, v) in p.iter_mut() {
        if k == "doc" && v.is_null() {
            *v = json!({"type": "string", "description": DOC_PROP});
        }
        if k == "component" && v.is_null() {
            *v = json!({"type": "string", "description": COMPONENT_PROP});
        }
    }
    let mut sc = json!({"type": "object", "properties": p});
    if !t.required.is_empty() {
        sc["required"] = json!(t.required);
    }
    slim(&mut sc);
    sc
}

/// Runs a tool by name.
pub fn call(e: &Arc<Engine>, s: &Arc<Session>, name: &str, args: &Value) -> R<Reply> {
    let t0 = std::time::Instant::now();
    let r = checked(e, s, name, args);
    let who = if s.agent.is_empty() { "you" } else { s.agent.as_str() };
    let ms = t0.elapsed().as_millis();
    match &r {
        Err(x) if x.starts_with("internal error") => crate::log::error(&format!("tool {name} by {who}, {ms} ms: {x}\n  arguments: {}", cut(&args.to_string(), 2000))),
        Err(x) => crate::log::info(&format!("tool {name} by {who}, {ms} ms, refused: {}", cut(x, 300))),
        Ok(_) => crate::log::info(&format!("tool {name} by {who}, {ms} ms")),
    }
    r
}

fn checked(e: &Arc<Engine>, s: &Arc<Session>, name: &str, args: &Value) -> R<Reply> {
    let t = all().into_iter().find(|t| t.name == name).ok_or_else(|| {
        let near: Vec<&str> = all().iter().map(|t| t.name).filter(|n| n.contains(name) || name.split('_').any(|w| w.len() > 3 && n.contains(w))).collect();
        format!("unknown tool '{name}'{}", if near.is_empty() { String::new() } else { format!(". Did you mean {}?", near.join(", ")) })
    })?;
    let empty = json!({});
    let args = if args.is_null() { &empty } else { args };
    let o = args.as_object().ok_or("the arguments must be an object")?;
    let sc = schema(t);
    for k in o.keys() {
        if sc["properties"].get(k).is_none() {
            return Err(format!("'{name}' has no argument '{k}'. Arguments: {}", sc["properties"].as_object().map_or(String::new(), |m| m.keys().cloned().collect::<Vec<_>>().join(", "))));
        }
    }
    for k in t.required {
        if args[*k].is_null() {
            return Err(format!("'{name}' needs '{k}': {}", sc["properties"][*k]["description"].as_str().unwrap_or("")));
        }
    }
    if !s.agent.is_empty() {
        e.agents.lock().insert(s.agent.clone(), std::time::Instant::now());
    }
    crate::engine::take_notes();
    // a bug in one tool must not take the application down
    let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| (t.run)(&Cx { e, s }, args))).unwrap_or_else(|p| {
        let m = p.downcast_ref::<String>().cloned().or_else(|| p.downcast_ref::<&str>().map(|s| s.to_string())).unwrap_or_default();
        Err(format!("internal error in '{name}': {m}"))
    });
    // expressions that a rename rewrote, or that a deletion left without their name (decisions/0024)
    let notes = crate::engine::take_notes();
    r.map(|mut r| {
        if let Value::Object(o) = &mut r.value {
            for (k, v) in notes {
                o.entry(k).or_insert(v);
            }
        }
        r
    })
}

fn cut(s: &str, n: usize) -> String {
    match s.char_indices().nth(n) {
        Some((i, _)) => format!("{}…", &s[..i]),
        None => s.to_string(),
    }
}

impl Cx<'_> {
    pub fn doc(&self, a: &Value) -> R<Arc<Doc>> {
        if let Some(r) = a["doc"].as_str().filter(|s| !s.is_empty()) {
            let d = self.e.doc(r)?;
            *self.s.doc.lock() = Some(d.id.clone());
            return Ok(d);
        }
        if let Some(d) = self.s.doc.lock().as_ref().and_then(|id| self.e.docs.read().get(id).cloned()) {
            return Ok(d);
        }
        let docs = self.e.docs.read();
        match docs.len() {
            1 => Ok(docs.values().next().unwrap().clone()),
            0 => Err("no document is open: use doc_new or doc_open".into()),
            _ => Err(format!("several documents are open, say which one in 'doc': {}", docs.values().map(|d| format!("{} ({})", d.snap().view.name, d.id)).collect::<Vec<_>>().join(", "))),
        }
    }
    pub fn by(&self) -> &str {
        &self.s.agent
    }
    /// Refuses to work on a component that another agent has claimed.
    pub fn may_edit(&self, d: &Doc, comp: &str) -> R<()> {
        if let Some((who, note)) = d.claims.lock().get(comp) {
            if who != self.by() && self.e.agents.lock().contains_key(who) {
                return Err(format!("component is claimed by '{who}'{}. Work on another one, or ask for a release with component_claim", if note.is_empty() { String::new() } else { format!(" ({note})") }));
            }
        }
        Ok(())
    }
}

pub fn comp_id(v: &View, a: &Value) -> R<String> {
    Ok(v.comp(a["component"].as_str().unwrap_or(""))?.id.clone())
}

pub fn set(o: &str, k: &str, v: Value) -> (String, String, Value) {
    (o.into(), k.into(), v)
}

pub fn r4(v: f64) -> f64 {
    let r = (v * 1e4).round() / 1e4;
    if r == 0.0 {
        0.0
    } else {
        r
    }
}
pub fn v3(v: glam::DVec3) -> Value {
    json!([r4(v.x), r4(v.y), r4(v.z)])
}

pub fn body_info(c: &Component, b: &Body) -> Value {
    let p = b.shape.mass_props();
    let m = c.bodies.get(&b.id);
    let mut v = json!({
        "id": b.id,
        "name": m.and_then(|m| m["name"].as_str()).unwrap_or(&b.name),
        "size": v3(p.max - p.min),
        "min": v3(p.min),
        "volume": r4(p.volume),
    });
    if b.mesh {
        v["mesh"] = json!(true);
    }
    if b.surface {
        v["surface"] = json!(true);
    }
    if m.is_some_and(|m| m["hidden"].as_bool() == Some(true)) {
        v["hidden"] = json!(true);
    }
    v
}

/// What a feature did, for the one who asked for it.
pub fn report(snap: &Snap, comp: &str, id: &str) -> Value {
    let c = &snap.view.comps[comp];
    let f = c.features.iter().find(|f| f.id == id);
    let mut o = json!({"id": id, "name": f.map_or("", |f| &f.name)});
    let Some(r) = snap.results.get(comp) else { return o };
    if let Some(s) = r.status.iter().find(|s| s.id == id) {
        o["state"] = json!(s.state);
        if !s.messages.is_empty() {
            o["messages"] = json!(s.messages);
        }
        // which bodies it actually cut, joined, made or removed: a cut with default targets reaches every body it touches
        if let Some(x) = &s.affected {
            o["affected"] = json!(x);
        }
    }
    // other features whose references moved to another element or are lost after this change (decisions/0019)
    let notes: Vec<String> = r
        .status
        .iter()
        .filter(|s| s.id != id)
        .flat_map(|s| {
            let name = c.features.iter().find(|f| f.id == s.id).map_or("", |f| f.ty.as_str());
            s.messages.iter().filter(|m| crate::describe::is_ref_note(m)).map(move |m| if m.contains(&format!(" {}: ", s.id)) { m.clone() } else { format!("{name} {}: {m}", s.id) })
        })
        .collect();
    if !notes.is_empty() {
        o["references"] = json!(notes);
    }
    o["bodies"] = Value::Array(r.state.bodies.iter().take(30).map(|b| body_info(c, b)).collect());
    let (a, b) = (format!("{id}."), format!("{id}("));
    let mut faces = vec![];
    let mut more = 0;
    for bd in &r.state.bodies {
        for f in &bd.shape.topo().faces {
            if f.name.starts_with(&a) || f.name.starts_with(&b) {
                if faces.len() < 16 {
                    let mut v = json!({"ref": f.name, "type": f.kind, "center": v3(f.center)});
                    if f.kind == "plane" {
                        v["normal"] = v3(f.normal);
                    } else if let Some(x) = f.radius {
                        v["radius"] = json!(r4(x));
                    }
                    faces.push(v);
                } else {
                    more += 1;
                }
            }
        }
    }
    if !faces.is_empty() {
        o["new_faces"] = json!(faces);
    }
    if more > 0 {
        o["more_faces"] = json!(more);
    }
    let broken: Vec<Value> = r.status.iter().filter(|s| s.state == "error" && s.id != id).map(|s| json!({"id": s.id, "message": s.messages.first()})).collect();
    if !broken.is_empty() {
        o["other_features_with_errors"] = json!(broken);
    }
    o
}

pub fn root_or(v: &View, r: &str) -> R<String> {
    if r.is_empty() {
        Ok(ROOT.into())
    } else {
        Ok(v.comp(r)?.id.clone())
    }
}

/// A name that is not taken yet.
pub fn free_name(want: &str, taken: &[&str]) -> String {
    if !taken.iter().any(|t| t.eq_ignore_ascii_case(want)) {
        return want.into();
    }
    (2..).map(|i| format!("{want} {i}")).find(|n| !taken.iter().any(|t| t.eq_ignore_ascii_case(n))).unwrap()
}
