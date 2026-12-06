//! Reading other formats. Geometry goes in as it is; programs with an open history keep their features.
use crate::doc::{between, Store, META, ROOT};
use crate::engine::{Doc, Engine, Sets};
use crate::tools::{free_name, r4, set};
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, HashMap};
use std::path::Path;
use std::sync::Arc;
use tenon_kernel::{CadNode, Shape, Xf};

type R<T> = Result<T, String>;

/// Collects new objects before they are committed as one change.
pub struct Build<'a> {
    pub s: &'a mut Store,
    pub sets: Sets,
    pub taken: Vec<String>,
    last: HashMap<String, String>,
    names: HashMap<String, Vec<String>>,
}

impl<'a> Build<'a> {
    pub fn new(s: &'a mut Store) -> Build<'a> {
        Build {
            s,
            sets: vec![],
            taken: vec![],
            last: HashMap::new(),
            names: HashMap::new(),
        }
    }
    pub fn id(&mut self, prefix: &str) -> String {
        let i = self.s.new_id(prefix, &self.taken);
        self.taken.push(i.clone());
        i
    }
    pub fn set(&mut self, o: &str, k: &str, v: Value) {
        self.sets.push(set(o, k, v));
    }
    fn pos(&mut self, group: &str, start: &str) -> String {
        let l = self
            .last
            .entry(group.into())
            .or_insert_with(|| start.into());
        *l = between(l, None);
        l.clone()
    }
    pub fn component(&mut self, name: &str, color: Option<&str>) -> String {
        let all: Vec<String> = {
            let v = self.s.view();
            v.comps
                .values()
                .map(|c| c.name.clone())
                .chain(self.names.get("").cloned().unwrap_or_default())
                .collect()
        };
        let n = free_name(
            if name.is_empty() { "Part" } else { name },
            &all.iter().map(|s| s.as_str()).collect::<Vec<_>>(),
        );
        self.names.entry(String::new()).or_default().push(n.clone());
        let id = self.id("c");
        self.set(&id, "kind", json!("component"));
        self.set(&id, "name", json!(n));
        if let Some(c) = color {
            self.set(&id, "color", json!(c));
        }
        id
    }
    pub fn instance(&mut self, parent: &str, comp: &str, name: &str, x: &Xf) -> String {
        let id = self.id("i");
        let (at, rot) = crate::asm::xf_euler(x);
        let start = self
            .s
            .view()
            .comps
            .get(parent)
            .and_then(|c| c.instances.last().map(|i| i.pos.clone()))
            .unwrap_or_default();
        let pos = self.pos(&format!("i{parent}"), &start);
        for (k, v) in [
            ("kind", json!("instance")),
            ("parent", json!(parent)),
            ("component", json!(comp)),
            ("name", json!(name)),
            ("at", json!(at)),
            ("rot", json!(rot)),
            ("pos", json!(pos)),
        ] {
            self.set(&id, k, v);
        }
        id
    }
    /// Adds a feature at the end of a component.
    pub fn feature(&mut self, comp: &str, ty: &str, name: &str, p: Map<String, Value>) -> String {
        let id = self.id("f");
        let view = self.s.view();
        let c = view.comps.get(comp);
        let start = c
            .and_then(|c| c.features.last().map(|f| f.pos.clone()))
            .unwrap_or_default();
        let pos = self.pos(&format!("f{comp}"), &start);
        let clean: String = name
            .chars()
            .map(|c| if ".|&()#/".contains(c) { '_' } else { c })
            .collect();
        let l = self.names.entry(comp.into()).or_default();
        let mut taken: Vec<String> = l.clone();
        taken.extend(
            c.iter()
                .flat_map(|c| c.features.iter().map(|f| f.name.clone())),
        );
        let n = free_name(
            if clean.is_empty() { ty } else { &clean },
            &taken.iter().map(|s| s.as_str()).collect::<Vec<_>>(),
        );
        l.push(n.clone());
        for (k, v) in [
            ("kind", json!("feature")),
            ("component", json!(comp)),
            ("type", json!(ty)),
            ("name", json!(n)),
            ("pos", json!(pos)),
        ] {
            self.set(&id, k, v);
        }
        for (k, v) in p {
            self.set(&id, &format!("p.{k}"), v);
        }
        id
    }
    /// Appends a feature that was already evaluated under its id.
    pub fn put_feature(&mut self, f: crate::doc::Feature) {
        let start = self
            .s
            .view()
            .comps
            .get(&f.comp)
            .and_then(|c| c.features.last().map(|f| f.pos.clone()))
            .unwrap_or_default();
        let pos = self.pos(&format!("f{}", f.comp), &start);
        for (k, v) in [
            ("kind", json!("feature")),
            ("component", json!(f.comp)),
            ("type", json!(f.ty)),
            ("name", json!(f.name)),
            ("pos", json!(pos)),
        ] {
            self.set(&f.id, k, v);
        }
        for (pre, l) in [("e", f.ents), ("c", f.cons)] {
            for (k, v) in l {
                self.set(&f.id, &format!("{pre}.{k}"), v);
            }
        }
        for (k, v) in f.p {
            self.set(&f.id, &format!("p.{k}"), v);
        }
    }
    pub fn param(&mut self, name: &str, expr: &str, note: &str) {
        let view = self.s.view();
        if view.params.iter().any(|p| p.name == name) {
            return;
        }
        let start = view.params.last().map_or(String::new(), |p| p.pos.clone());
        let pos = self.pos("v", &start);
        let id = self.id("v");
        for (k, v) in [
            ("kind", json!("param")),
            ("name", json!(name)),
            ("expr", json!(expr)),
            ("pos", json!(pos)),
        ] {
            self.set(&id, k, v);
        }
        if !note.is_empty() {
            self.set(&id, "note", json!(note));
        }
    }
    pub fn solid(&mut self, comp: &str, name: &str, shape: &Shape, source: &str) -> R<String> {
        let h = self.s.add_blob(shape.to_brep()?);
        let mut p = Map::new();
        p.insert("blob".into(), json!(h));
        p.insert("source".into(), json!(source));
        p.insert("op".into(), json!("new"));
        Ok(self.feature(comp, "import", name, p))
    }
}

pub fn import(e: &Arc<Engine>, d: &Arc<Doc>, path: &Path, a: &Value, by: &str) -> R<Value> {
    let ext = path
        .extension()
        .map(|e| e.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    let file = path
        .file_name()
        .map(|f| f.to_string_lossy().into_owned())
        .unwrap_or_default();
    let stem = path
        .file_stem()
        .map(|f| f.to_string_lossy().into_owned())
        .unwrap_or_default();
    if !path.exists() {
        return Err(format!("{} does not exist", path.display()));
    }
    let into = match a["into"].as_str() {
        Some(r) => Some(d.snap().view.comp(r)?.id.clone()),
        None => None,
    };
    let label = format!("import {file}");
    let mut res = match ext.as_str() {
        "step" | "stp" | "iges" | "igs" => {
            let (nodes, shapes) = Shape::read_cad(&path.to_string_lossy(), ext.starts_with("ig"))?;
            cad(e, d, &label, by, into, &nodes, &shapes, &file, &stem)?
        }
        "brep" | "brp" => {
            let s = Shape::from_brep(&std::fs::read(path).map_err(|e| e.to_string())?)?;
            let n = [CadNode { name: stem.clone(), part: stem.clone(), key: "0".into(), xf: Xf::IDENTITY.0.to_vec(), shape: Some(0), color: None, children: vec![] }];
            cad(e, d, &label, by, into, &n, &[s], &file, &stem)?
        }
        "stl" | "obj" | "3mf" => {
            let parts = match ext.as_str() {
                "stl" => vec![(stem.clone(), read_stl(&std::fs::read(path).map_err(|e| e.to_string())?)?)],
                "obj" => read_obj(&std::fs::read_to_string(path).map_err(|e| e.to_string())?, &stem)?,
                _ => read_3mf(path)?,
            };
            let mut shapes = vec![];
            let mut nodes = vec![];
            let mut notes = vec![];
            for (i, (n, (pos, idx))) in parts.into_iter().enumerate() {
                let (s, solid) = Shape::from_mesh(&pos, &idx)?;
                if !solid {
                    notes.push(format!("'{n}' is not a closed surface or has too many triangles ({}): it stays a mesh that cannot be modelled", idx.len() / 3));
                }
                shapes.push(s);
                nodes.push(CadNode { name: n.clone(), part: n, key: i.to_string(), xf: Xf::IDENTITY.0.to_vec(), shape: Some(i), color: None, children: vec![] });
            }
            let mut r = cad(e, d, &label, by, into, &nodes, &shapes, &file, &stem)?;
            if !notes.is_empty() {
                r["notes"] = json!(notes);
            }
            r
        }
        "tenon" => other_doc(e, d, path, by, into)?,
        "dxf" => {
            // a 2D drawing becomes a sketch, its geometry fixed where it was drawn
            let t = String::from_utf8_lossy(&std::fs::read(path).map_err(|e| e.to_string())?).into_owned();
            let (shapes, notes) = crate::dxf::read(&t)?;
            let s = crate::tools::Session::new(by);
            *s.doc.lock() = Some(d.id.clone());
            let mut q = json!({"doc": d.id, "name": stem, "plane": a["plane"].as_str().unwrap_or("XY"), "shapes": shapes});
            if let Some(c) = &into {
                q["component"] = json!(c);
            }
            let mut r = crate::tools::call(e, &s, "sketch", &q)?.value;
            r.as_object_mut().map(|m| m.shift_remove("entities"));
            if !notes.is_empty() {
                r["notes"] = json!(notes);
            }
            r
        }
        "fcstd" => crate::import_freecad::import(e, d, path, by, into, &stem)?,
        "json" => {
            let t = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
            let v: Value = serde_json::from_str(&t).map_err(|e| format!("{file} is not valid JSON: {e}"))?;
            json_model(e, d, &v, by, into, &stem, path.parent())?
        }
        "f3d" | "f3z" => return Err("Fusion .f3d files have no public format, and only Fusion itself can read their history. Install the Tenon add-in for Fusion (addons/fusion), press 'Export to Tenon', and import the .json it writes: sketches, parameters and features stay editable. Or export STEP from Fusion and use recognize_features".into()),
        "sldprt" | "sldasm" | "ipt" | "iam" | "prt" | "x_t" | "x_b" | "sat" | "catpart" => return Err(format!(".{ext} is a closed format. Export STEP from that program; recognize_features can then rebuild holes, fillets and the base shape as editable features")),
        _ => return Err(format!("cannot import '.{ext}'. Formats: tenon, fcstd, json (Fusion, Onshape), step, iges, brep, stl, obj, 3mf, dxf")),
    };
    if a["recognize"].as_bool() == Some(true)
        && matches!(
            ext.as_str(),
            "step" | "stp" | "iges" | "igs" | "brep" | "brp"
        )
    {
        let mut l = vec![];
        for c in res["components"].as_array().cloned().unwrap_or_default() {
            let id = c["id"].as_str().unwrap_or("");
            l.push(json!({"component": id, "result": crate::recognize::run(e, d, id, &json!({}), by).unwrap_or_else(|e| json!({"error": e}))}));
        }
        res["recognition"] = json!(l);
    }
    Ok(res)
}

pub fn json_model(
    e: &Arc<Engine>,
    d: &Arc<Doc>,
    v: &Value,
    by: &str,
    into: Option<String>,
    stem: &str,
    dir: Option<&Path>,
) -> R<Value> {
    if v["timeline"].is_array() && v["entities"].is_object() || v["tenon_fusion"].is_number() {
        return crate::import_fusion::import(e, d, v, by, into, stem, dir);
    }
    if v["features"].is_array() || v["onshape"].is_object() {
        return crate::import_onshape::import(e, d, v, by, into, stem);
    }
    Err("this JSON is neither a Fusion timeline nor an Onshape feature list".into())
}

#[allow(clippy::too_many_arguments)]
fn cad(
    e: &Arc<Engine>,
    d: &Arc<Doc>,
    label: &str,
    by: &str,
    into: Option<String>,
    nodes: &[CadNode],
    shapes: &[Shape],
    file: &str,
    stem: &str,
) -> R<Value> {
    let leaf = |n: &CadNode| n.children.is_empty();
    let single = nodes.len() == 1 && leaf(&nodes[0]);
    let (made, ..) = e.edit(d, label, by, |s, v| {
        let root_empty = v.comps[ROOT].features.is_empty() && v.comps[ROOT].instances.is_empty();
        let mut b = Build::new(s);
        let mut made: Vec<(String, String)> = vec![];
        let mut seen: BTreeMap<String, String> = BTreeMap::new();
        if single && (into.is_some() || root_empty) {
            let c = into.clone().unwrap_or_else(|| ROOT.into());
            let n = &nodes[0];
            let sh = n
                .shape
                .map(|i| &shapes[i])
                .ok_or("the file has no geometry")?;
            let mut x = Xf::IDENTITY;
            x.0.copy_from_slice(&n.xf);
            let name = if n.name.is_empty() { stem } else { &n.name };
            b.solid(&c, name, &sh.transform(&x)?, file)?;
            if let (Some(col), true) = (&n.color, root_empty) {
                b.set(&c, "color", json!(col));
            }
            made.push((c, name.to_string()));
            return Ok((b.sets, made));
        }
        let parent = into.clone().unwrap_or_else(|| ROOT.into());
        fn go(
            b: &mut Build,
            n: &CadNode,
            parent: &str,
            shapes: &[Shape],
            seen: &mut BTreeMap<String, String>,
            made: &mut Vec<(String, String)>,
            file: &str,
            stem: &str,
        ) -> R<()> {
            let name = [&n.name, &n.part, &stem.to_string()]
                .into_iter()
                .find(|s| !s.is_empty())
                .unwrap()
                .clone();
            let comp = match seen.get(&n.key) {
                Some(c) => c.clone(),
                None => {
                    let pn = if n.part.is_empty() { &name } else { &n.part };
                    let c = b.component(pn, n.color.as_deref());
                    seen.insert(n.key.clone(), c.clone());
                    if let Some(i) = n.shape {
                        b.solid(&c, pn, &shapes[i], file)?;
                        made.push((c.clone(), pn.clone()));
                    }
                    for ch in &n.children {
                        go(b, ch, &c, shapes, seen, made, file, stem)?;
                    }
                    c
                }
            };
            let mut x = Xf::IDENTITY;
            x.0.copy_from_slice(&n.xf);
            b.instance(parent, &comp, &name, &x);
            Ok(())
        }
        for n in nodes {
            go(&mut b, n, &parent, shapes, &mut seen, &mut made, file, stem)?;
        }
        Ok((b.sets, made))
    })?;
    let s = d.snap();
    let list: Vec<Value> = made
        .iter()
        .take(200)
        .map(|(c, n)| {
            let r = s.results.get(c);
            json!({"id": c, "name": n, "bodies": r.map_or(0, |r| r.state.bodies.len()), "volume": r4(r.map_or(0.0, |r| r.state.bodies.iter().map(|b| b.shape.props().volume).sum()))})
        })
        .collect();
    let mut o = json!({"imported": made.len(), "components": list});
    let bad: Vec<&String> = made
        .iter()
        .filter_map(|(c, _)| s.results.get(c))
        .flat_map(|r| {
            r.status
                .iter()
                .filter(|s| s.state == "error")
                .flat_map(|s| &s.messages)
        })
        .collect();
    if !bad.is_empty() {
        o["problems"] = json!(bad);
    }
    Ok(o)
}

// --- triangles --------------------------------------------------------------------------------
type Mesh = (Vec<[f32; 3]>, Vec<u32>);

fn read_stl(b: &[u8]) -> R<Mesh> {
    let mut map = HashMap::new();
    let (mut pos, mut idx) = (vec![], vec![]);
    let mut add = |p: [f32; 3]| {
        let i = *map.entry(p.map(|v| v.to_bits())).or_insert_with(|| {
            pos.push(p);
            pos.len() as u32 - 1
        });
        idx.push(i);
    };
    let n = if b.len() >= 84 {
        u32::from_le_bytes([b[80], b[81], b[82], b[83]]) as usize
    } else {
        0
    };
    if b.len() >= 84 && b.len() >= 84 + n * 50 && n > 0 {
        for t in b[84..84 + n * 50].chunks(50) {
            for k in 1..4 {
                add([0, 1, 2].map(|c| {
                    let o = k * 12 + c * 4;
                    f32::from_le_bytes([t[o], t[o + 1], t[o + 2], t[o + 3]])
                }));
            }
        }
    } else {
        for l in String::from_utf8_lossy(b).lines() {
            let mut w = l.split_whitespace();
            if w.next() == Some("vertex") {
                let v: Vec<f32> = w.filter_map(|x| x.parse().ok()).collect();
                if v.len() == 3 {
                    add([v[0], v[1], v[2]]);
                }
            }
        }
    }
    if idx.is_empty() || idx.len() % 3 != 0 {
        return Err("the STL file has no triangles".into());
    }
    Ok((pos, idx))
}

fn read_obj(t: &str, stem: &str) -> R<Vec<(String, Mesh)>> {
    let mut all: Vec<[f32; 3]> = vec![];
    let mut parts: Vec<(String, Vec<[u32; 3]>)> = vec![(stem.into(), vec![])];
    for l in t.lines() {
        let mut w = l.split_whitespace();
        match w.next() {
            Some("v") => {
                let v: Vec<f32> = w.filter_map(|x| x.parse().ok()).collect();
                if v.len() >= 3 {
                    all.push([v[0], v[1], v[2]]);
                }
            }
            Some("o") => {
                let n = w.collect::<Vec<_>>().join(" ");
                if parts.last().unwrap().1.is_empty() {
                    parts.last_mut().unwrap().0 = n
                } else {
                    parts.push((n, vec![]))
                }
            }
            Some("f") => {
                let i: Vec<u32> = w
                    .filter_map(|x| x.split('/').next()?.parse::<i64>().ok())
                    .map(|i| if i < 0 { all.len() as i64 + i } else { i - 1 } as u32)
                    .collect();
                if i.iter().any(|i| *i as usize >= all.len()) {
                    return Err("the OBJ file refers to missing vertices".into());
                }
                for k in 1..i.len().saturating_sub(1) {
                    parts.last_mut().unwrap().1.push([i[0], i[k], i[k + 1]]);
                }
            }
            _ => {}
        }
    }
    parts.retain(|p| !p.1.is_empty());
    if parts.is_empty() {
        return Err("the OBJ file has no faces".into());
    }
    Ok(parts
        .into_iter()
        .map(|(n, f)| {
            let idx: Vec<u32> = f.into_iter().flatten().collect();
            (n, compact(&all, &idx))
        })
        .collect())
}

fn compact(all: &[[f32; 3]], idx: &[u32]) -> Mesh {
    let mut map = HashMap::new();
    let mut pos = vec![];
    let idx = idx
        .iter()
        .map(|i| {
            *map.entry(*i).or_insert_with(|| {
                pos.push(all[*i as usize]);
                pos.len() as u32 - 1
            })
        })
        .collect();
    (pos, idx)
}

fn read_3mf(p: &Path) -> R<Vec<(String, Mesh)>> {
    use std::io::Read;
    let mut z = zip::ZipArchive::new(std::fs::File::open(p).map_err(|e| e.to_string())?)
        .map_err(|e| e.to_string())?;
    let name = z
        .file_names()
        .find(|n| n.to_lowercase().ends_with(".model"))
        .map(String::from)
        .ok_or("the 3MF file has no model")?;
    let mut t = String::new();
    z.by_name(&name)
        .map_err(|e| e.to_string())?
        .read_to_string(&mut t)
        .map_err(|e| e.to_string())?;
    let x = roxmltree::Document::parse(&t).map_err(|e| e.to_string())?;
    let k = match x.root_element().attribute("unit").unwrap_or("millimeter") {
        "inch" => 25.4,
        "centimeter" => 10.0,
        "meter" => 1000.0,
        "micron" => 0.001,
        "foot" => 304.8,
        _ => 1.0f32,
    };
    let mut out = vec![];
    for o in x.descendants().filter(|n| n.tag_name().name() == "object") {
        let f = |n: &roxmltree::Node, a: &str| {
            n.attribute(a)
                .and_then(|v| v.parse::<f32>().ok())
                .unwrap_or(0.0)
                * k
        };
        let pos: Vec<[f32; 3]> = o
            .descendants()
            .filter(|n| n.tag_name().name() == "vertex")
            .map(|n| [f(&n, "x"), f(&n, "y"), f(&n, "z")])
            .collect();
        let idx: Vec<u32> = o
            .descendants()
            .filter(|n| n.tag_name().name() == "triangle")
            .flat_map(|n| {
                ["v1", "v2", "v3"].map(|a| n.attribute(a).and_then(|v| v.parse().ok()).unwrap_or(0))
            })
            .collect();
        if idx.iter().any(|i| *i as usize >= pos.len()) {
            return Err("the 3MF file refers to missing vertices".into());
        }
        if !idx.is_empty() {
            out.push((
                o.attribute("name")
                    .map_or_else(|| format!("Object {}", out.len() + 1), String::from),
                (pos, idx),
            ));
        }
    }
    if out.is_empty() {
        return Err("the 3MF file has no mesh".into());
    }
    Ok(out)
}

// --- other Tenon documents -----------------------------------------------------------------------

/// Replaces whole identifiers inside every string of a value.
pub fn remap(v: &Value, m: &HashMap<String, String>) -> Value {
    match v {
        Value::String(s) => {
            let mut o = String::with_capacity(s.len());
            let mut w = String::new();
            let flush = |w: &mut String, o: &mut String| {
                o.push_str(m.get(w.as_str()).map_or(w.as_str(), |x| x.as_str()));
                w.clear();
            };
            for c in s.chars() {
                if c.is_alphanumeric() || c == '_' {
                    w.push(c);
                } else {
                    flush(&mut w, &mut o);
                    o.push(c);
                }
            }
            flush(&mut w, &mut o);
            Value::String(o)
        }
        Value::Array(a) => Value::Array(a.iter().map(|x| remap(x, m)).collect()),
        Value::Object(o) => {
            Value::Object(o.iter().map(|(k, x)| (k.clone(), remap(x, m))).collect())
        }
        v => v.clone(),
    }
}

fn other_doc(
    e: &Arc<Engine>,
    d: &Arc<Doc>,
    path: &Path,
    by: &str,
    into: Option<String>,
) -> R<Value> {
    let o = crate::engine::read_store(path, &e.actor)?;
    if o.id == d.id {
        return Err("this is a copy of the same document: use doc_merge".into());
    }
    let ov = o.view();
    let (made, ..) = e.edit(d, &format!("insert {}", ov.name), by, |s, v| {
        let mut b = Build::new(s);
        let mut m: HashMap<String, String> = HashMap::new();
        let mut made = vec![];
        let top = b.component(&ov.name, None);
        m.insert(ROOT.into(), top.clone());
        for (id, f) in o
            .objs
            .iter()
            .filter(|(i, _)| o.alive(i) && *i != ROOT && *i != META)
        {
            let k = o.kind(id);
            if matches!(k, "version" | "comment") {
                continue;
            }
            if k == "param"
                && v.params
                    .iter()
                    .any(|p| Some(p.name.as_str()) == f.get("name").and_then(|x| x.0.as_str()))
            {
                continue;
            }
            if k == "plugin"
                && v.plugins
                    .contains_key(f.get("name").and_then(|x| x.0.as_str()).unwrap_or(""))
            {
                continue;
            }
            let prefix: String = id.chars().take_while(|c| c.is_alphabetic()).collect();
            let n = b.id(&prefix);
            m.insert(id.clone(), n);
        }
        let mut clash = vec![];
        for p in &ov.params {
            if let Some(q) = v
                .params
                .iter()
                .find(|q| q.name == p.name && q.expr != p.expr)
            {
                clash.push(format!(
                    "{} stays {} (was {} there)",
                    p.name, q.expr, p.expr
                ));
            }
        }
        for (id, f) in o.objs.iter().filter(|(i, _)| m.contains_key(*i)) {
            let n = m[id].clone();
            for (k, (val, _)) in f {
                if (id == ROOT && matches!(k.as_str(), "kind" | "name")) || k == "_del" {
                    continue;
                }
                let val = if k == "source" || k == "name" || k == "p.blob" {
                    val.clone()
                } else {
                    remap(val, &m)
                };
                b.set(
                    &n,
                    &if let Some(body) = k.strip_prefix("b.") {
                        format!("b.{}", remap(&json!(body), &m).as_str().unwrap_or(body))
                    } else {
                        k.clone()
                    },
                    val,
                );
            }
            if o.kind(id) == "component" {
                made.push(json!({"id": n, "name": o.str(id, "name")}));
            }
        }
        for (h, x) in &o.blobs {
            b.s.blobs.entry(h.clone()).or_insert_with(|| x.clone());
        }
        let parent = into.clone().unwrap_or_else(|| ROOT.into());
        let i = b.instance(&parent, &top, &ov.name, &Xf::IDENTITY);
        Ok((b.sets, (made, i, clash)))
    })?;
    let mut r = json!({"imported": made.0.len(), "components": made.0, "instance": made.1});
    if !made.2.is_empty() {
        r["parameters_kept"] = json!(made.2);
    }
    Ok(r)
}
