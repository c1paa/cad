//! The document: a flat set of objects whose fields are last-writer-wins registers.
//!
//! Any two replicas that have seen the same operations are equal, whatever the order of arrival. The same
//! property lets two diverged copies of a file be merged, and lets a relay server stay dumb.
//!
//! Object kinds: doc, param, component, feature, instance, joint, comment, plugin, version.
//! Fields of a feature: `p.<name>` parameters, `e.<id>` sketch entities, `c.<id>` sketch constraints.
use base64::Engine as _;
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

pub const ROOT: &str = "root";
pub const META: &str = "doc";

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Stamp(pub u64, pub String);

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Op {
    pub o: String,
    pub k: String,
    pub v: Value,
    pub t: Stamp,
}

type Fields = BTreeMap<String, (Value, Stamp)>;

#[derive(Clone, Debug, Default)]
pub struct Store {
    pub id: String,
    pub objs: BTreeMap<String, Fields>,
    pub blobs: BTreeMap<String, Arc<Vec<u8>>>,
    clock: u64,
    pub actor: String,
    /// short suffix of ids created here
    pub tag: String,
}

/// A change together with what it replaced, for undo.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Tx {
    pub label: String,
    pub by: String,
    pub time: u64,
    pub ops: Vec<Op>,
    #[serde(skip)]
    pub prev: Vec<Value>,
}

/// Fields that hold the hash of binary data.
pub fn is_blob_key(k: &str) -> bool {
    k == "p.blob" || k == "blob"
}

pub fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

pub fn rand_id(n: usize) -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    static SEED: AtomicU64 = AtomicU64::new(0);
    let mut s = SEED.fetch_add(0x9e3779b97f4a7c15, Ordering::Relaxed)
        ^ std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(1, |d| d.as_nanos() as u64)
        ^ ((std::process::id() as u64) << 32);
    (0..n)
        .map(|_| {
            s = s.wrapping_add(0x9e3779b97f4a7c15);
            let mut z = s;
            z = (z ^ (z >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
            z = (z ^ (z >> 27)).wrapping_mul(0x94d049bb133111eb);
            b"abcdefghijkmnpqrstuvwxyz"[((z ^ (z >> 31)) % 24) as usize] as char
        })
        .collect()
}

/// An unguessable word for keys and tokens.
pub fn secret(n: usize) -> String {
    let mut b = vec![0u8; n];
    getrandom::fill(&mut b).expect("the system gives no random numbers");
    b.into_iter()
        .map(|x| b"abcdefghijkmnpqrstuvwxyz23456789"[(x % 32) as usize] as char)
        .collect()
}

impl Store {
    pub fn new(name: &str, actor: &str) -> Store {
        let mut s = Store {
            id: rand_id(12),
            ..Default::default()
        };
        s.set_actor(actor);
        // the initial objects carry the lowest stamp, so that every replica starts alike
        let t = Stamp(0, String::new());
        for (o, k, v) in [
            (META, "kind", json!("doc")),
            (META, "name", json!(name)),
            (META, "units", json!("mm")),
            (ROOT, "kind", json!("component")),
            (ROOT, "name", json!(name)),
        ] {
            s.objs
                .entry(o.into())
                .or_default()
                .insert(k.into(), (v, t.clone()));
        }
        s
    }
    /// A replica that knows nothing yet.
    pub fn empty(id: &str, actor: &str) -> Store {
        let mut s = Store {
            id: id.into(),
            ..Default::default()
        };
        s.set_actor(actor);
        s
    }
    pub fn set_actor(&mut self, actor: &str) {
        self.actor = actor.to_string();
        self.tag = actor.chars().take(2).collect();
    }
    pub fn tick(&mut self) -> Stamp {
        self.clock = (self.clock + 1).max(now_ms() * 1000);
        Stamp(self.clock, self.actor.clone())
    }
    pub fn get(&self, o: &str, k: &str) -> Option<&Value> {
        self.objs
            .get(o)?
            .get(k)
            .map(|x| &x.0)
            .filter(|v| !v.is_null())
    }
    pub fn str(&self, o: &str, k: &str) -> String {
        self.get(o, k)
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string()
    }
    pub fn alive(&self, o: &str) -> bool {
        self.objs.contains_key(o) && self.get(o, "_del") != Some(&Value::Bool(true))
    }
    pub fn kind(&self, o: &str) -> &str {
        self.get(o, "kind").and_then(|v| v.as_str()).unwrap_or("")
    }

    /// Applies a remote or local operation. Returns the replaced value when it took effect.
    pub fn apply(&mut self, op: &Op) -> Option<Value> {
        self.clock = self.clock.max(op.t.0);
        let f = self.objs.entry(op.o.clone()).or_default();
        match f.get(&op.k) {
            Some((_, t)) if *t >= op.t => None,
            old => {
                let prev = old.map_or(Value::Null, |x| x.0.clone());
                f.insert(op.k.clone(), (op.v.clone(), op.t.clone()));
                Some(prev)
            }
        }
    }

    /// Local transaction. Values equal to the current ones are skipped.
    pub fn commit(
        &mut self,
        label: &str,
        by: &str,
        sets: Vec<(String, String, Value)>,
    ) -> Option<Tx> {
        let mut tx = Tx {
            label: label.into(),
            by: by.into(),
            time: now_ms(),
            ops: vec![],
            prev: vec![],
        };
        for (o, k, v) in sets {
            let cur = self.objs.get(&o).and_then(|f| f.get(&k)).map(|x| &x.0);
            if cur == Some(&v) || (cur.is_none() && v.is_null()) {
                continue;
            }
            let op = Op {
                o,
                k,
                v,
                t: self.tick(),
            };
            if let Some(p) = self.apply(&op) {
                tx.prev.push(p);
                tx.ops.push(op);
            }
        }
        (!tx.ops.is_empty()).then_some(tx)
    }

    /// Reverts a transaction where its values still stand. Returns the new transaction.
    pub fn revert(&mut self, tx: &Tx, label: &str, by: &str) -> Option<Tx> {
        let mut sets = vec![];
        for (op, p) in tx.ops.iter().zip(&tx.prev).rev() {
            let cur = self.objs.get(&op.o).and_then(|f| f.get(&op.k));
            if cur.is_some_and(|c| c.1 == op.t) {
                // an object that did not exist before is deleted rather than emptied
                if op.k == "kind" && p.is_null() {
                    sets.push((op.o.clone(), "_del".into(), json!(true)));
                } else if op.k == "_del" && p.is_null() {
                    sets.push((op.o.clone(), "_del".into(), json!(false)));
                } else if tx
                    .ops
                    .iter()
                    .zip(&tx.prev)
                    .any(|(q, p)| q.o == op.o && q.k == "kind" && p.is_null())
                {
                    // fields of an object created by this transaction stay, so that redo can bring it back
                } else {
                    sets.push((op.o.clone(), op.k.clone(), p.clone()));
                }
            }
        }
        self.commit(label, by, sets)
    }

    /// All operations needed to rebuild the state.
    pub fn all_ops(&self) -> Vec<Op> {
        self.objs
            .iter()
            .flat_map(|(o, f)| {
                f.iter().map(move |(k, (v, t))| Op {
                    o: o.clone(),
                    k: k.clone(),
                    v: v.clone(),
                    t: t.clone(),
                })
            })
            .collect()
    }
    /// Merges another replica or a diverged copy into this one.
    pub fn merge(&mut self, other: &Store) -> Vec<Op> {
        let mut done = vec![];
        for op in other.all_ops() {
            if self.apply(&op).is_some() {
                done.push(op);
            }
        }
        for (h, b) in &other.blobs {
            self.blobs.entry(h.clone()).or_insert_with(|| b.clone());
        }
        done
    }

    pub fn new_id(&self, prefix: &str, taken: &[String]) -> String {
        let num = |s: &str| {
            s.strip_prefix(prefix).and_then(|r| {
                r.chars()
                    .take_while(|c| c.is_ascii_digit())
                    .collect::<String>()
                    .parse::<u32>()
                    .ok()
            })
        };
        let n = self
            .objs
            .keys()
            .chain(taken)
            .filter_map(|k| num(k))
            .max()
            .unwrap_or(0)
            + 1;
        format!("{prefix}{n}{}", self.tag)
    }

    pub fn add_blob(&mut self, data: Vec<u8>) -> String {
        let h = hash_bytes(&data);
        self.blobs
            .entry(h.clone())
            .or_insert_with(|| Arc::new(data));
        h
    }

    // --- file -------------------------------------------------------------------------------
    /// Readable JSON: the objects come first, merge clocks and binary blobs last.
    pub fn to_json(&self) -> Value {
        let (mut objects, mut clock) = (Map::new(), Map::new());
        let st = |t: &Stamp| {
            if t.0 == 0 {
                String::new()
            } else {
                format!("{}@{}", b36(t.0), t.1)
            }
        };
        let mut used = std::collections::HashSet::new();
        for (o, f) in &self.objs {
            let dead = !self.alive(o);
            let mut m = Map::new();
            let mut count: HashMap<String, usize> = HashMap::new();
            let keep: Vec<_> = f
                .iter()
                .filter(|(k, _)| !dead || *k == "_del" || *k == "kind")
                .collect();
            for (_, (_, t)) in &keep {
                *count.entry(st(t)).or_default() += 1;
            }
            let common = count
                .iter()
                .max_by(|a, b| a.1.cmp(b.1).then(a.0.cmp(b.0)))
                .map(|x| x.0.clone())
                .unwrap_or_default();
            let mut over = Map::new();
            for (k, (v, t)) in keep {
                if is_blob_key(k) {
                    if let Some(h) = v.as_str() {
                        used.insert(h.to_string());
                    }
                }
                m.insert(k.clone(), v.clone());
                if st(t) != common {
                    over.insert(k.clone(), json!(st(t)));
                }
            }
            objects.insert(o.clone(), Value::Object(m));
            if !over.is_empty() || !common.is_empty() {
                clock.insert(
                    o.clone(),
                    if over.is_empty() {
                        json!(common)
                    } else {
                        json!([common, over])
                    },
                );
            }
        }
        let blobs: Map<String, Value> = self
            .blobs
            .iter()
            .filter(|(h, _)| used.contains(*h))
            .map(|(h, b)| (h.clone(), json!(pack(b))))
            .collect();
        json!({ "tenon": 1, "id": self.id, "objects": objects, "clock": clock, "blobs": blobs })
    }

    pub fn from_json(v: &Value, actor: &str) -> Result<Store, String> {
        if v["tenon"].as_u64() != Some(1) {
            return Err("this is not a Tenon document, or it was made by a newer version".into());
        }
        let mut s = Store {
            id: v["id"].as_str().unwrap_or("").to_string(),
            ..Default::default()
        };
        if s.id.is_empty() {
            s.id = rand_id(12);
        }
        s.set_actor(actor);
        let parse = |x: &str| -> Stamp {
            match x.split_once('@') {
                Some((t, a)) => Stamp(u64::from_str_radix(t, 36).unwrap_or(0), a.to_string()),
                None => Stamp(0, String::new()),
            }
        };
        for (o, f) in v["objects"]
            .as_object()
            .ok_or("the document has no objects")?
        {
            let c = &v["clock"][o];
            let (common, over) = match c {
                Value::Array(a) => (a.first().and_then(|x| x.as_str()).unwrap_or(""), a.get(1)),
                _ => (c.as_str().unwrap_or(""), None),
            };
            let mut m = Fields::new();
            for (k, val) in f.as_object().ok_or("bad object")? {
                let t = parse(
                    over.and_then(|m| m.get(k))
                        .and_then(|x| x.as_str())
                        .unwrap_or(common),
                );
                s.clock = s.clock.max(t.0);
                m.insert(k.clone(), (val.clone(), t));
            }
            s.objs.insert(o.clone(), m);
        }
        if let Some(b) = v["blobs"].as_object() {
            for (h, d) in b {
                s.blobs
                    .insert(h.clone(), Arc::new(unpack(d.as_str().unwrap_or(""))?));
            }
        }
        if !s.objs.contains_key(ROOT) {
            return Err("the document has no root component".into());
        }
        Ok(s)
    }
}

pub fn pack(b: &[u8]) -> String {
    use std::io::Write;
    let mut e = flate2::write::ZlibEncoder::new(vec![], flate2::Compression::default());
    e.write_all(b).unwrap();
    base64::engine::general_purpose::STANDARD.encode(e.finish().unwrap())
}
pub fn unpack(s: &str) -> Result<Vec<u8>, String> {
    use std::io::Read;
    let z = base64::engine::general_purpose::STANDARD
        .decode(s)
        .map_err(|e| e.to_string())?;
    let mut v = vec![];
    flate2::read::ZlibDecoder::new(&z[..])
        .read_to_end(&mut v)
        .map_err(|e| e.to_string())?;
    Ok(v)
}

fn b36(mut n: u64) -> String {
    let mut s = vec![];
    loop {
        s.push(b"0123456789abcdefghijklmnopqrstuvwxyz"[(n % 36) as usize]);
        n /= 36;
        if n == 0 {
            break;
        }
    }
    s.reverse();
    String::from_utf8(s).unwrap()
}

pub fn hash_bytes(b: &[u8]) -> String {
    format!(
        "{:016x}{:016x}",
        fnv(b, 0xcbf29ce484222325),
        fnv(b, 0x9ae16a3b2f90404f)
    )
}
pub fn fnv(b: &[u8], seed: u64) -> u64 {
    let mut h = seed;
    for c in b.chunks(8) {
        let mut w = [0u8; 8];
        w[..c.len()].copy_from_slice(c);
        h ^= u64::from_le_bytes(w) ^ ((c.len() as u64) << 56);
        h = h.wrapping_mul(0x9fb21c651e98df25);
        h ^= h >> 29;
    }
    h
}

/// A key that sorts between two others (fractional indexing over a-z0-9).
pub fn between(a: &str, b: Option<&str>) -> String {
    const D: &[u8] = b"0123456789abcdefghijklmnopqrstuvwxyz";
    let at = |s: &str, i: usize| {
        s.as_bytes()
            .get(i)
            .and_then(|c| D.iter().position(|d| d == c))
    };
    let mut out = String::new();
    let mut i = 0;
    let mut b = b;
    loop {
        let lo = at(a, i).unwrap_or(0);
        let hi = match b {
            Some(s) => at(s, i).unwrap_or(0),
            None => 36,
        };
        if b.is_none() {
            // appending steps by one, so keys stay short: 35 of them per character
            if lo + 1 < 36 {
                out.push(D[lo + 1] as char);
                return out;
            }
            out.push('z');
            i += 1;
            continue;
        }
        if hi > lo + 1 {
            out.push(D[(lo + hi) / 2] as char);
            return out;
        }
        out.push(D[lo] as char);
        if hi > lo {
            b = None;
        }
        i += 1;
    }
}

// --- typed view -----------------------------------------------------------------------------

#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct Feature {
    pub id: String,
    #[serde(rename = "component")]
    pub comp: String,
    #[serde(rename = "type")]
    pub ty: String,
    pub name: String,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub suppressed: bool,
    #[serde(skip)]
    pub pos: String,
    #[serde(rename = "params")]
    pub p: Map<String, Value>,
    #[serde(rename = "entities", skip_serializing_if = "Vec::is_empty")]
    pub ents: Vec<(String, Value)>,
    #[serde(rename = "constraints", skip_serializing_if = "Vec::is_empty")]
    pub cons: Vec<(String, Value)>,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub by: String,
}

#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct Param {
    pub id: String,
    pub name: String,
    pub expr: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub note: String,
    #[serde(skip)]
    pub pos: String,
}

#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct Instance {
    pub id: String,
    /// assembly that contains the instance
    pub parent: String,
    /// component that is shown
    #[serde(rename = "component")]
    pub comp: String,
    pub name: String,
    pub at: [f64; 3],
    /// rotation as Euler angles in degrees, applied x, then y, then z
    pub rot: [f64; 3],
    pub fixed: bool,
    pub hidden: bool,
    #[serde(skip)]
    pub pos: String,
}

#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct Joint {
    pub id: String,
    pub parent: String,
    pub name: String,
    #[serde(rename = "type")]
    pub ty: String,
    pub p: Map<String, Value>,
    #[serde(skip)]
    pub pos: String,
}

#[derive(Clone, Debug, Serialize, PartialEq, Default)]
pub struct Component {
    pub id: String,
    pub name: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub color: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub material: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub note: String,
    /// names, colours and visibility that people gave to bodies
    pub bodies: BTreeMap<String, Value>,
    /// {file, doc, comp, config}: the geometry comes from another document
    #[serde(skip_serializing_if = "Value::is_null")]
    pub link: Value,
    pub features: Vec<Arc<Feature>>,
    pub instances: Vec<Instance>,
    pub joints: Vec<Joint>,
    #[serde(skip)]
    pub pos: String,
}

#[derive(Clone, Debug, Default)]
pub struct View {
    pub id: String,
    pub name: String,
    pub units: String,
    pub params: Vec<Param>,
    pub comps: BTreeMap<String, Component>,
    pub plugins: BTreeMap<String, (String, String)>, // name -> (object id, source)
    pub comments: Vec<Value>,
    pub versions: Vec<Value>,
    pub studies: Vec<Value>,
    /// motion studies: {id, name, p}
    pub motions: Vec<Value>,
    /// exploded views: {id, name, component, steps: [{parts: [instance ids], move: [x,y,z], note}]}
    pub explodes: Vec<Value>,
    /// milling programs: {id, name, component, setup, ops}
    pub cams: Vec<Value>,
    pub branches: Vec<Value>,
    /// named sets of parameter values and switched off features
    pub configs: Vec<Value>,
    /// the active one
    pub config: String,
    /// documents whose parameters this one uses
    pub param_links: Vec<Value>,
    /// requirements: {id, text, expr, component, study, by}, checked after every change
    pub reqs: Vec<Value>,
}

fn natural(a: &str, b: &str) -> std::cmp::Ordering {
    let split = |s: &str| {
        let p: String = s.chars().take_while(|c| !c.is_ascii_digit()).collect();
        let d: String = s[p.len()..]
            .chars()
            .take_while(|c| c.is_ascii_digit())
            .collect();
        (
            p.clone(),
            d.parse::<u64>().unwrap_or(0),
            s[p.len() + d.len()..].to_string(),
        )
    };
    split(a).cmp(&split(b))
}

impl Store {
    pub fn view(&self) -> View {
        let mut v = View {
            id: self.id.clone(),
            name: self.str(META, "name"),
            units: self.str(META, "units"),
            ..Default::default()
        };
        let sub = |f: &Fields, pre: &str| -> Vec<(String, Value)> {
            f.range(pre.to_string()..)
                .take_while(|(k, _)| k.starts_with(pre))
                .filter(|(_, (v, _))| !v.is_null())
                .map(|(k, (v, _))| (k[pre.len()..].to_string(), v.clone()))
                .collect()
        };
        let arr = |o: &str, k: &str| -> [f64; 3] {
            let a = self
                .get(o, k)
                .and_then(|v| v.as_array())
                .cloned()
                .unwrap_or_default();
            [0, 1, 2].map(|i| a.get(i).and_then(|x| x.as_f64()).unwrap_or(0.0))
        };
        let (mut feats, mut insts, mut joints): (Vec<Feature>, Vec<Instance>, Vec<Joint>) =
            Default::default();
        for (o, f) in &self.objs {
            if !self.alive(o) {
                continue;
            }
            let s = |k: &str| self.str(o, k);
            let b = |k: &str| self.get(o, k).and_then(|v| v.as_bool()).unwrap_or(false);
            match self.kind(o) {
                "param" => v.params.push(Param { id: o.clone(), name: s("name"), expr: s("expr"), note: s("note"), pos: s("pos") }),
                "component" => {
                    let bodies = sub(f, "b.").into_iter().collect();
                    v.comps.insert(o.clone(), Component { id: o.clone(), name: s("name"), color: s("color"), material: s("material"), note: s("note"), pos: s("pos"), bodies, link: self.get(o, "link").cloned().unwrap_or(Value::Null), ..Default::default() });
                }
                "feature" => {
                    let (mut ents, mut cons) = (sub(f, "e."), sub(f, "c."));
                    ents.sort_by(|a, b| natural(&a.0, &b.0));
                    cons.sort_by(|a, b| natural(&a.0, &b.0));
                    feats.push(Feature {
                        id: o.clone(),
                        comp: s("component"),
                        ty: s("type"),
                        name: s("name"),
                        suppressed: b("suppressed"),
                        pos: s("pos"),
                        p: sub(f, "p.").into_iter().collect(),
                        ents,
                        cons,
                        by: s("by"),
                    });
                }
                "instance" => insts.push(Instance {
                    id: o.clone(),
                    parent: s("parent"),
                    comp: s("component"),
                    name: s("name"),
                    at: arr(o, "at"),
                    rot: arr(o, "rot"),
                    fixed: b("fixed"),
                    hidden: b("hidden"),
                    pos: s("pos"),
                }),
                "joint" => joints.push(Joint { id: o.clone(), parent: s("parent"), name: s("name"), ty: s("type"), p: sub(f, "p.").into_iter().collect(), pos: s("pos") }),
                "plugin" => {
                    v.plugins.insert(s("name"), (o.clone(), s("source")));
                }
                "comment" => v.comments.push(json!({"id": o, "text": s("text"), "by": s("by"), "time": self.get(o, "time"), "on": self.get(o, "on"), "resolved": b("resolved")})),
                "config" => v.configs.push(json!({"id": o, "name": s("name"), "params": self.get(o, "params").cloned().unwrap_or(json!({})), "suppress": self.get(o, "suppress").cloned().unwrap_or(json!([])), "pos": s("pos")})),
                "req" => v.reqs.push(json!({"id": o, "text": s("text"), "expr": s("expr"), "component": s("component"), "study": s("study"), "by": s("by"), "pos": s("pos")})),
                "paramlink" => v.param_links.push(json!({"id": o, "file": s("file"), "doc": s("doc")})),
                "study" => v.studies.push(json!({"id": o, "name": s("name"), "p": self.get(o, "p")})),
                "motion" => v.motions.push(json!({"id": o, "name": s("name"), "p": self.get(o, "p")})),
                "cam" => v.cams.push(json!({"id": o, "name": s("name"), "component": s("component"), "setup": self.get(o, "setup").cloned().unwrap_or(json!({})), "ops": self.get(o, "ops").cloned().unwrap_or(json!([]))})),
                "explode" => v.explodes.push(json!({"id": o, "name": s("name"), "component": s("component"), "steps": self.get(o, "steps").cloned().unwrap_or(json!([]))})),
                "version" => v.versions.push(json!({"id": o, "name": s("name"), "by": s("by"), "time": self.get(o, "time"), "parents": self.get(o, "parents"), "branch": self.get(o, "branch")})),
                "branch" => v.branches.push(json!({"id": o, "name": s("name"), "doc": s("doc"), "file": self.get(o, "file"), "from": s("from"), "merged_at": self.get(o, "merged_at"), "by": s("by"), "time": self.get(o, "time")})),
                _ => {}
            }
        }
        feats.sort_by(|a, b| a.pos.cmp(&b.pos).then_with(|| natural(&a.id, &b.id)));
        insts.sort_by(|a, b| a.pos.cmp(&b.pos).then_with(|| natural(&a.id, &b.id)));
        joints.sort_by(|a, b| a.pos.cmp(&b.pos).then_with(|| natural(&a.id, &b.id)));
        v.params
            .sort_by(|a, b| a.pos.cmp(&b.pos).then_with(|| a.id.cmp(&b.id)));
        v.comments.sort_by_key(|c| c["time"].as_u64());
        v.versions.sort_by_key(|c| c["time"].as_u64());
        for f in feats {
            if let Some(c) = v.comps.get_mut(&f.comp) {
                c.features.push(Arc::new(f));
            }
        }
        for i in insts {
            if v.comps.contains_key(&i.comp) {
                if let Some(c) = v.comps.get_mut(&i.parent) {
                    c.instances.push(i);
                }
            }
        }
        for j in joints {
            if let Some(c) = v.comps.get_mut(&j.parent) {
                c.joints.push(j);
            }
        }
        v.configs
            .sort_by(|a, b| a["pos"].as_str().cmp(&b["pos"].as_str()));
        v.reqs.sort_by(|a, b| {
            a["pos"].as_str().cmp(&b["pos"].as_str()).then_with(|| {
                natural(
                    a["id"].as_str().unwrap_or(""),
                    b["id"].as_str().unwrap_or(""),
                )
            })
        });
        let cfg = self.str(META, "config");
        v.use_config(&cfg);
        v
    }
}

impl View {
    pub fn scope(&self) -> crate::expr::Scope {
        let over = self
            .configs
            .iter()
            .find(|c| c["name"] == self.config.as_str())
            .map(|c| c["params"].clone())
            .unwrap_or(Value::Null);
        crate::expr::Scope::new(
            &self
                .params
                .iter()
                .map(|p| {
                    (
                        p.name.clone(),
                        over[&p.name]
                            .as_str()
                            .map(String::from)
                            .or_else(|| over[&p.name].as_f64().map(|x| x.to_string()))
                            .unwrap_or_else(|| p.expr.clone()),
                    )
                })
                .collect::<Vec<_>>(),
        )
    }
    /// Makes a configuration active: its values and the features it switches off. An unknown name means none.
    pub fn use_config(&mut self, name: &str) {
        let Some(c) = self.configs.iter().find(|c| c["name"] == name).cloned() else {
            self.config = String::new();
            return;
        };
        self.config = name.to_string();
        let off: Vec<&str> = c["suppress"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|x| x.as_str())
            .collect();
        for cm in self.comps.values_mut() {
            for f in cm
                .features
                .iter_mut()
                .filter(|f| off.contains(&f.id.as_str()))
            {
                Arc::make_mut(f).suppressed = true;
            }
        }
    }
    /// Finds a component by id or unique name.
    pub fn comp(&self, r: &str) -> Result<&Component, String> {
        if r.is_empty() {
            return Ok(&self.comps[ROOT]);
        }
        if let Some(c) = self.comps.get(r) {
            return Ok(c);
        }
        one(
            self.comps
                .values()
                .filter(|c| c.name.eq_ignore_ascii_case(r)),
            r,
            "component",
            || {
                self.comps
                    .values()
                    .map(|c| format!("{} ({})", c.name, c.id))
                    .collect()
            },
        )
    }
    /// Finds a feature by id or unique name, preferring the given component.
    pub fn feature(&self, r: &str, comp: Option<&str>) -> Result<&Arc<Feature>, String> {
        let all = || {
            self.comps
                .values()
                .filter(|c| comp.is_none_or(|x| c.id == x))
                .flat_map(|c| c.features.iter())
        };
        if let Some(f) = self
            .comps
            .values()
            .flat_map(|c| c.features.iter())
            .find(|f| f.id == r)
        {
            return Ok(f);
        }
        one(
            all().filter(|f| f.name.eq_ignore_ascii_case(r)),
            r,
            "feature",
            || all().map(|f| format!("{} ({})", f.name, f.id)).collect(),
        )
    }
    pub fn instance(&self, r: &str) -> Result<&Instance, String> {
        let all = || self.comps.values().flat_map(|c| c.instances.iter());
        if let Some(i) = all().find(|i| i.id == r) {
            return Ok(i);
        }
        one(
            all().filter(|i| i.name.eq_ignore_ascii_case(r)),
            r,
            "instance",
            || all().map(|i| format!("{} ({})", i.name, i.id)).collect(),
        )
    }
    /// Would placing `child` inside `parent` make an assembly contain itself?
    pub fn would_cycle(&self, parent: &str, child: &str) -> bool {
        if parent == child {
            return true;
        }
        self.comps.get(child).is_some_and(|c| {
            c.instances
                .iter()
                .any(|i| self.would_cycle(parent, &i.comp))
        })
    }
}

fn one<'a, T>(
    mut it: impl Iterator<Item = &'a T>,
    r: &str,
    what: &str,
    list: impl Fn() -> Vec<String>,
) -> Result<&'a T, String> {
    match (it.next(), it.next()) {
        (Some(x), None) => Ok(x),
        (None, _) => {
            let mut l = list();
            let more = l.len().saturating_sub(30);
            l.truncate(30);
            Err(format!(
                "no {what} '{r}'. Available: {}{}",
                if l.is_empty() {
                    "none".into()
                } else {
                    l.join(", ")
                },
                if more > 0 {
                    format!(" and {more} more")
                } else {
                    String::new()
                }
            ))
        }
        _ => Err(format!("several {what}s are called '{r}': use the id")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fractional_index_orders() {
        let mut v = vec![between("", None)];
        for _ in 0..300 {
            let n = between(v.last().unwrap(), None);
            assert!(n > *v.last().unwrap(), "{n} after {:?}", v.last());
            v.push(n);
        }
        assert!(v.last().unwrap().len() < 12, "{:?}", v.last());
        let (mut a, b) = (v[3].clone(), v[4].clone());
        for _ in 0..200 {
            let m = between(&a, Some(&b));
            assert!(a < m && m < b, "{a} {m} {b}");
            a = m;
        }
        let mut b = v[0].clone();
        for _ in 0..50 {
            let m = between("", Some(&b));
            assert!(m < b && !m.is_empty(), "{m} {b}");
            b = m;
        }
    }

    #[test]
    fn replicas_converge_in_any_order() {
        let base = Store::new("x", "aaaa");
        let (mut a, mut b, mut c) = (base.clone(), base.clone(), base.clone());
        b.set_actor("bbbb");
        c.set_actor("cccc");
        let mut ops: Vec<Op> = vec![];
        for i in 0..60 {
            let s = match i % 3 {
                0 => &mut a,
                1 => &mut b,
                _ => &mut c,
            };
            let t = s
                .commit(
                    "t",
                    "me",
                    vec![
                        ("f1".into(), format!("p.{}", i % 7), json!(i)),
                        ("f1".into(), "kind".into(), json!("feature")),
                    ],
                )
                .unwrap();
            ops.extend(t.ops);
        }
        let mut seed = 7u64;
        for s in [&mut a, &mut b, &mut c] {
            let mut o = ops.clone();
            for i in (1..o.len()).rev() {
                seed = seed
                    .wrapping_mul(6364136223846793005)
                    .wrapping_add(1442695040888963407);
                o.swap(i, (seed >> 33) as usize % (i + 1));
            }
            // duplicates do no harm
            o.extend(ops.iter().take(10).cloned());
            for op in &o {
                s.apply(op);
            }
        }
        assert_eq!(a.objs, b.objs);
        assert_eq!(b.objs, c.objs);
    }

    #[test]
    fn file_round_trip_and_undo() {
        let mut a = Store::new("part", "kkkk");
        let h = a.add_blob(vec![1, 2, 3, 4]);
        let t = a
            .commit(
                "add",
                "me",
                vec![
                    ("f1kk".into(), "kind".into(), json!("feature")),
                    ("f1kk".into(), "component".into(), json!("root")),
                    ("f1kk".into(), "p.blob".into(), json!(h)),
                ],
            )
            .unwrap();
        let t2 = a
            .commit(
                "edit",
                "me",
                vec![("f1kk".into(), "p.d".into(), json!("5 mm"))],
            )
            .unwrap();
        let j = a.to_json();
        let b = Store::from_json(
            &serde_json::from_str(&serde_json::to_string_pretty(&j).unwrap()).unwrap(),
            "zzzz",
        )
        .unwrap();
        assert_eq!(a.objs, b.objs);
        assert_eq!(a.blobs, b.blobs);
        a.revert(&t2, "undo", "me").unwrap();
        assert!(a.view().comps["root"].features[0].p.get("d").is_none());
        let u = a.revert(&t, "undo", "me").unwrap();
        assert!(a.view().comps["root"].features.is_empty());
        a.revert(&u, "redo", "me").unwrap();
        assert_eq!(a.view().comps["root"].features.len(), 1);
        assert_eq!(a.new_id("f", &[]), "f2kk");
    }
}
