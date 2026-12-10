//! Incremental evaluation of one component.
//!
//! Every feature has a key made of its own definition, the parameter values it uses, the sketches and
//! datums it mentions and, when it needs them, the bodies before it. Equal key, equal result: editing a
//! feature recomputes it and what comes after it, editing an unused sketch recomputes nothing else.
use crate::doc::{fnv, Component, Feature};
use crate::expr::{idents, Scope};
use crate::feature::{self, Ctx};
use crate::geo::*;
use serde::Serialize;
use serde_json::Value;
use std::collections::{BTreeMap, HashMap};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

#[derive(Clone, Debug, Serialize)]
pub struct FeatStatus {
    pub id: String,
    /// ok, warning, error, suppressed
    pub state: &'static str,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub messages: Vec<String>,
    pub ms: f64,
    #[serde(skip)]
    pub cached: bool,
    /// bodies this feature changed, made or removed, by id; absent when it touched none
    #[serde(skip_serializing_if = "Option::is_none")]
    pub affected: Option<Affected>,
    /// what its named references found, for the document to keep (decisions/0019)
    #[serde(skip)]
    pub pins: Vec<Pin>,
}

/// What a feature did to the bodies before it.
#[derive(Clone, Debug, Default, Serialize)]
pub struct Affected {
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub changed: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub added: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub removed: Vec<String>,
}

impl Affected {
    pub fn between(before: &[Body], after: &[Body]) -> Option<Affected> {
        let mut a = Affected::default();
        for b in after {
            match before.iter().find(|x| x.id == b.id) {
                Some(x) if x.shape.uid() != b.shape.uid() => a.changed.push(b.id.clone()),
                Some(_) => {}
                None => a.added.push(b.id.clone()),
            }
        }
        a.removed = before.iter().filter(|x| !after.iter().any(|b| b.id == x.id)).map(|x| x.id.clone()).collect();
        (!(a.changed.is_empty() && a.added.is_empty() && a.removed.is_empty())).then_some(a)
    }
}

#[derive(Clone)]
pub struct CompResult {
    pub state: Arc<State>,
    pub status: Vec<FeatStatus>,
    /// changes whenever the geometry may have changed
    pub key: u64,
}

impl CompResult {
    /// A component that cannot be computed, with the reason.
    pub fn failed(why: &str) -> CompResult {
        CompResult { state: Default::default(), status: vec![FeatStatus { id: "link".into(), state: "error", messages: vec![why.to_string()], ms: 0.0, cached: false, affected: None, pins: vec![] }], key: crate::doc::fnv(why.as_bytes(), 9) }
    }
}

enum Delta {
    Sketch(Arc<SketchOut>),
    Datum(Datum),
    Bodies { bodies: Vec<Body>, tool: Option<Tool>, made: usize },
}
struct Entry {
    out: Result<Delta, String>,
    warn: Vec<String>,
    pins: Vec<Pin>,
    ms: f64,
}

#[derive(Default)]
pub struct Cache {
    /// a few last results per feature, so that undo and preview are instant
    map: HashMap<String, Vec<(u64, Arc<Entry>)>>,
}

const KEEP: usize = 4;

fn strings<'a>(v: &'a Value, out: &mut Vec<&'a str>) {
    match v {
        Value::String(s) => out.push(s),
        Value::Array(a) => a.iter().for_each(|x| strings(x, out)),
        Value::Object(o) => o.values().for_each(|x| strings(x, out)),
        _ => {}
    }
}

fn without_pins(v: &Value) -> Value {
    match v {
        Value::Array(a) => Value::Array(a.iter().map(without_pins).collect()),
        Value::Object(o) if o.contains_key("ref") => Value::Object(o.iter().filter(|(k, _)| *k != "hist" && *k != "sig").map(|(k, x)| (k.clone(), x.clone())).collect()),
        v => v.clone(),
    }
}

fn own_key(f: &Feature, scope: &Scope, plugins: &BTreeMap<String, (String, String)>) -> u64 {
    let mut h = fnv(f.ty.as_bytes(), 1);
    if f.ty == "import" {
        h = fnv(f.name.as_bytes(), h);
    }
    // the history key and signature of a reference are kept up to date by the engine and decide nothing while the
    // name still finds the element, so writing them must not recompute the feature
    h = fnv(&serde_json::to_vec(&f.p.iter().map(|(k, v)| (k, without_pins(v))).collect::<BTreeMap<_, _>>()).unwrap_or_default(), h);
    h = fnv(&serde_json::to_vec(&f.ents).unwrap_or_default(), h);
    // label positions do not change the geometry
    for (k, c) in &f.cons {
        h = fnv(k.as_bytes(), h);
        if let Some(o) = c.as_object() {
            for (k, v) in o.iter().filter(|(k, _)| *k != "at") {
                h = fnv(k.as_bytes(), h);
                h = fnv(v.to_string().as_bytes(), h);
            }
        }
    }
    let mut s = vec![];
    f.p.values().for_each(|v| strings(v, &mut s));
    f.ents.iter().for_each(|v| strings(&v.1, &mut s));
    f.cons.iter().for_each(|v| strings(&v.1, &mut s));
    for x in s {
        for i in idents(x) {
            if let Some(v) = scope.vals.get(&i) {
                h = fnv(format!("{i}={v:?}").as_bytes(), h);
            }
        }
    }
    if f.ty == "custom" {
        if let Some(p) = f.p.get("plugin").and_then(|v| v.as_str()).and_then(|n| plugins.get(n)) {
            h = fnv(p.1.as_bytes(), h);
        }
    }
    h
}

fn is_base(s: &str) -> bool {
    matches!(s.to_ascii_uppercase().as_str(), "XY" | "XZ" | "YZ" | "X" | "Y" | "Z" | "-X" | "-Y" | "-Z" | "TOP" | "FRONT" | "RIGHT" | "LEFT" | "BACK" | "BOTTOM" | "ORIGIN" | "O")
}

/// Evaluates features up to and including `upto` (all when None).
pub fn evaluate(comp: &Component, scope: &Scope, blobs: &BTreeMap<String, Arc<Vec<u8>>>, plugins: &BTreeMap<String, (String, String)>, cache: &mut Cache, upto: Option<&str>, stop: &AtomicBool) -> CompResult {
    let cx = Ctx { scope, blobs, plugins, depth: 0 };
    let mut st = State::default();
    let mut status = vec![];
    let mut bodies_key = 7u64;
    let mut ref_keys: Vec<(String, String, u64)> = vec![]; // id, name, key of sketches and datums
    for (at, f) in comp.features.iter().enumerate() {
        st.names.insert(f.id.clone(), f.name.clone());
        if f.suppressed {
            status.push(FeatStatus { id: f.id.clone(), state: "suppressed", messages: vec![], ms: 0.0, cached: true, affected: None, pins: vec![] });
            if upto == Some(f.id.as_str()) {
                break;
            }
            continue;
        }
        if stop.load(Ordering::Relaxed) {
            break;
        }
        // measurements in its expressions, measured on the state just before it (decisions/0026)
        let local = {
            let mut s = vec![];
            f.p.values().for_each(|v| strings(v, &mut s));
            f.ents.iter().for_each(|v| strings(&v.1, &mut s));
            f.cons.iter().for_each(|v| strings(&v.1, &mut s));
            crate::measure::scope_for(comp, at, &s, &st, scope)
        };
        let local = match local {
            None => None,
            Some(Ok(s)) => Some(s),
            Some(Err(e)) => {
                status.push(FeatStatus { id: f.id.clone(), state: "error", messages: vec![e], ms: 0.0, cached: false, affected: None, pins: vec![] });
                if upto == Some(f.id.as_str()) {
                    break;
                }
                continue;
            }
        };
        let scope = local.as_ref().unwrap_or(scope);
        let lcx;
        let cx = match &local {
            Some(s) => {
                lcx = Ctx { scope: s, blobs, plugins, depth: 0 };
                &lcx
            }
            None => &cx,
        };
        let mut key = own_key(f, scope, plugins);
        let text = {
            let mut s = vec![];
            f.p.values().for_each(|v| strings(v, &mut s));
            f.ents.iter().filter(|e| e.1["type"] == "ref").for_each(|e| strings(&e.1, &mut s));
            s
        };
        for (id, name, k) in &ref_keys {
            if text.iter().any(|t| t.contains(id.as_str()) || (!name.is_empty() && t.to_lowercase().contains(&name.to_lowercase()))) {
                key = fnv(&k.to_le_bytes(), key);
            }
        }
        let light = matches!(f.ty.as_str(), "sketch" | "plane" | "axis" | "point");
        let needs_bodies = !light || {
            let refs: Vec<&str> = if f.ty == "sketch" {
                let mut s = vec![];
                f.p.get("plane").into_iter().for_each(|v| strings(v, &mut s));
                f.ents.iter().filter(|e| e.1["type"] == "ref").for_each(|e| strings(&e.1["ref"], &mut s));
                s
            } else {
                text.clone()
            };
            refs.iter().any(|s| {
                let head = s.split(['.', '|', '&', '(']).next().unwrap_or("");
                !is_base(s) && s.parse::<f64>().is_err() && !ref_keys.iter().any(|(i, n, _)| i == head || n.eq_ignore_ascii_case(s) || n.eq_ignore_ascii_case(head))
            }) || f.p.values().chain(f.ents.iter().map(|e| &e.1)).any(|v| v.get("faces").is_some() || v.get("edges").is_some() || v["ref"].is_object())
        };
        if needs_bodies {
            key = fnv(&bodies_key.to_le_bytes(), key);
        }
        let slot = cache.map.entry(f.id.clone()).or_default();
        let hit = slot.iter().position(|e| e.0 == key);
        let (e, cached) = match hit {
            Some(i) => {
                let x = slot.remove(i);
                let e = x.1.clone();
                slot.push(x);
                (e, true)
            }
            None => {
                let t = std::time::Instant::now();
                let mut work = st.clone();
                let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| feature::run(&mut work, f, cx))).unwrap_or_else(|_| Err("internal error while computing this feature".into()));
                let pins = work.refs.take_pins();
                let (out, warn) = match r {
                    Ok(w) => {
                        let d = if let Some(s) = work.sketches.get(&f.id) {
                            Delta::Sketch(s.clone())
                        } else if let Some(d) = work.datums.get(&f.id) {
                            Delta::Datum(*d)
                        } else {
                            Delta::Bodies { tool: work.tools.remove(&f.id), bodies: work.bodies, made: work.made }
                        };
                        (Ok(d), w)
                    }
                    Err(e) => (Err(e), vec![]),
                };
                let e = Arc::new(Entry { out, warn, pins, ms: t.elapsed().as_secs_f64() * 1000.0 });
                slot.push((key, e.clone()));
                if slot.len() > KEEP {
                    slot.remove(0);
                }
                (e, false)
            }
        };
        let mut s = FeatStatus { id: f.id.clone(), state: "ok", messages: e.warn.clone(), ms: e.ms, cached, affected: None, pins: if e.out.is_ok() { e.pins.clone() } else { vec![] } };
        match &e.out {
            Ok(Delta::Sketch(k)) => {
                st.sketches.insert(f.id.clone(), k.clone());
                ref_keys.push((f.id.clone(), f.name.clone(), key));
                if !k.solved.errors.is_empty() {
                    s.state = "error";
                }
            }
            Ok(Delta::Datum(d)) => {
                st.datums.insert(f.id.clone(), *d);
                ref_keys.push((f.id.clone(), f.name.clone(), key));
            }
            Ok(Delta::Bodies { bodies, tool, made }) => {
                s.affected = Affected::between(&st.bodies, bodies);
                st.bodies = bodies.clone();
                st.made = *made;
                if let Some(t) = tool {
                    st.tools.insert(f.id.clone(), t.clone());
                }
                bodies_key = key;
            }
            Err(m) => {
                st.failed.insert(f.id.clone(), m.clone());
                s.state = "error";
                s.messages = vec![m.clone()];
            }
        }
        if s.state == "ok" && !s.messages.is_empty() {
            s.state = "warning";
        }
        status.push(s);
        if upto == Some(f.id.as_str()) {
            break;
        }
    }
    let live: std::collections::HashSet<&str> = comp.features.iter().map(|f| f.id.as_str()).collect();
    if cache.map.len() > live.len() + 64 {
        cache.map.retain(|k, _| live.contains(k.as_str()));
    }
    let key = ref_keys.iter().fold(bodies_key, |h, k| fnv(&k.2.to_le_bytes(), h));
    CompResult { state: Arc::new(st), status, key }
}
