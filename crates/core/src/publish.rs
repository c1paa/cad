//! The model as a browser shows it: a tree of parts and triangle meshes named after their contents. No history, no
//! sizes: whoever may only look gets nothing else.
use crate::asm;
use crate::engine::{mesh_tol, Snap};
use crate::export::{body_color, material_density};
use parking_lot::Mutex;
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;
use tenon_kernel::Shape;

/// counts: vertices, indices, faces, edge points, edges; then positions, normals, indices, face offsets, edge points, edge offsets.
pub fn mesh(s: &Shape) -> Result<Vec<u8>, String> {
    let (l, a) = mesh_tol(s);
    let m = s.mesh(l, a)?;
    let mut o: Vec<u8> =
        Vec::with_capacity(m.pos.len() * 24 + m.idx.len() * 4 + m.epos.len() * 12 + 64);
    for n in [
        m.pos.len(),
        m.idx.len(),
        m.face_start.len() - 1,
        m.epos.len(),
        m.edge_start.len() - 1,
    ] {
        o.extend((n as u32).to_le_bytes());
    }
    let f = |v: &[[f32; 3]], o: &mut Vec<u8>| {
        v.iter().flatten().for_each(|x| o.extend(x.to_le_bytes()))
    };
    let u = |v: &[u32], o: &mut Vec<u8>| v.iter().for_each(|x| o.extend(x.to_le_bytes()));
    f(&m.pos, &mut o);
    f(&m.nrm, &mut o);
    u(&m.idx, &mut o);
    u(&m.face_start, &mut o);
    f(&m.epos, &mut o);
    u(&m.edge_start, &mut o);
    Ok(o)
}

type Packed = (String, Arc<Vec<u8>>);
static CACHE: Mutex<Option<HashMap<u64, Packed>>> = Mutex::new(None);

/// A mesh with facts about faces and edges for measuring, compressed, and its name.
fn pack(s: &Shape) -> Result<Packed, String> {
    if let Some(x) = CACHE.lock().get_or_insert_default().get(&s.uid()) {
        return Ok(x.clone());
    }
    let mut b = mesh(s)?;
    let r = |x: f64| (x * 1e4).round() / 1e4;
    let t = s.topo();
    let faces: Vec<Value> = t
        .faces
        .iter()
        .map(|f| {
            json!([
                f.kind,
                r(f.area),
                f.radius.map(r),
                [r(f.normal.x), r(f.normal.y), r(f.normal.z)]
            ])
        })
        .collect();
    let edges: Vec<Value> = t
        .edges
        .iter()
        .map(|e| json!([e.kind, r(e.length), e.radius.map(r)]))
        .collect();
    b.extend(
        json!({"faces": faces, "edges": edges})
            .to_string()
            .as_bytes(),
    );
    use std::io::Write;
    let mut z = flate2::write::ZlibEncoder::new(vec![], flate2::Compression::default());
    z.write_all(&b).map_err(|e| e.to_string())?;
    let x = (
        crate::doc::hash_bytes(&b),
        Arc::new(z.finish().map_err(|e| e.to_string())?),
    );
    let mut c = CACHE.lock();
    let c = c.get_or_insert_default();
    if c.len() > 2000 {
        c.clear();
    }
    c.insert(s.uid(), x.clone());
    Ok(x)
}

pub struct Scene {
    pub value: Value,
    pub meshes: BTreeMap<String, Arc<Vec<u8>>>,
}

pub fn scene(snap: &Snap, top: &str, by: &str) -> Result<Scene, String> {
    use rayon::prelude::*;
    let occ = asm::occurrences(&snap.view, &snap.results, top, &snap.placed);
    let shapes: Vec<Shape> = {
        let mut seen = std::collections::HashSet::new();
        occ.iter()
            .filter(|o| seen.insert(o.comp.clone()))
            .filter_map(|o| snap.results.get(&o.comp))
            .flat_map(|r| r.state.bodies.iter().map(|b| b.shape.clone()))
            .collect()
    };
    let packed: HashMap<u64, Packed> = shapes
        .par_iter()
        .map(|s| Ok((s.uid(), pack(s)?)))
        .collect::<Result<_, String>>()?;
    let mut meshes = BTreeMap::new();
    let mut nodes: BTreeMap<String, Value> = BTreeMap::new();
    let r = |x: f64| (x * 1e6).round() / 1e6;
    for o in &occ {
        let Some(c) = snap.view.comps.get(&o.comp) else {
            continue;
        };
        let inst = o.path.rsplit('/').next().filter(|p| !p.is_empty());
        let name = inst
            .and_then(|i| snap.view.instance(i).ok())
            .map_or_else(|| c.name.clone(), |i| i.name.clone());
        let mut bodies = vec![];
        let mut mass = 0.0;
        for b in snap
            .results
            .get(&o.comp)
            .into_iter()
            .flat_map(|r| &r.state.bodies)
        {
            let m = c.bodies.get(&b.id);
            if m.is_some_and(|m| m["hidden"] == true) {
                continue;
            }
            let (h, d) = &packed[&b.shape.uid()];
            meshes.insert(h.clone(), d.clone());
            let p = b.shape.props();
            let col = body_color(snap, &o.comp, &b.id);
            mass += p.volume * material_density(&c.material).unwrap_or(0.0) / 1000.0;
            let s = p.max - p.min;
            bodies.push(json!({"name": m.and_then(|m| m["name"].as_str()).unwrap_or(&b.name), "mesh": h, "color": format!("#{:02x}{:02x}{:02x}", col[0], col[1], col[2]), "size": [r(s.x), r(s.y), r(s.z)], "volume": r(p.volume)}));
        }
        let mut n = json!({"path": o.path, "name": name, "xf": o.xf.0.map(r), "bodies": bodies});
        if !c.material.is_empty() {
            n["material"] = json!(c.material);
            n["mass_g"] = json!(r(mass));
        }
        nodes.insert(o.path.clone(), n);
    }
    // children go into their parents, deepest first
    let mut paths: Vec<String> = occ
        .iter()
        .map(|o| o.path.clone())
        .filter(|p| !p.is_empty())
        .collect();
    paths.sort_by_key(|p| std::cmp::Reverse(p.matches('/').count()));
    let order: HashMap<&str, usize> = occ
        .iter()
        .enumerate()
        .map(|(i, o)| (o.path.as_str(), i))
        .collect();
    for p in paths {
        let Some(n) = nodes.remove(&p) else { continue };
        let up = p.rsplit_once('/').map_or("", |x| x.0);
        if let Some(q) = nodes.get_mut(up) {
            if q["children"].is_null() {
                q["children"] = json!([]);
            }
            q["children"].as_array_mut().unwrap().push(n);
        }
    }
    let mut tree = nodes.remove("").unwrap_or_default();
    fn sort(n: &mut Value, order: &HashMap<&str, usize>) {
        if let Some(l) = n["children"].as_array_mut() {
            l.sort_by_key(|c| order.get(c["path"].as_str().unwrap_or("")).copied());
            l.iter_mut().for_each(|c| sort(c, order));
        }
    }
    sort(&mut tree, &order);
    let name = if top == crate::doc::ROOT {
        snap.view.name.clone()
    } else {
        snap.view.comps[top].name.clone()
    };
    let mut value = json!({"tenon_scene": 1, "name": name, "units": "mm", "time": crate::doc::now_ms(), "by": by, "tree": tree, "meshes": meshes.keys().collect::<Vec<_>>()});
    let motions = crate::motion::kept(snap, top);
    if !motions.is_empty() {
        value["motions"] = json!(motions);
    }
    Ok(Scene { value, meshes })
}

/// The page into which a model is put; the application sets it.
pub static PAGE: std::sync::OnceLock<String> = std::sync::OnceLock::new();

/// One HTML file that shows the model in any browser, without a server.
pub fn html(snap: &Snap, top: &str) -> Result<String, String> {
    use base64::Engine as _;
    let page = PAGE
        .get()
        .filter(|p| p.contains("<!--MODEL-->"))
        .ok_or("this build has no web page for models")?;
    let s = scene(snap, top, "")?;
    if s.meshes.is_empty() {
        return Err("there is nothing to show: no visible bodies".into());
    }
    let m: serde_json::Map<String, Value> = s
        .meshes
        .iter()
        .map(|(h, b)| {
            (
                h.clone(),
                json!(base64::engine::general_purpose::STANDARD.encode(&**b)),
            )
        })
        .collect();
    // '<' must not end the script element early
    let data = json!({"scene": s.value, "meshes": m})
        .to_string()
        .replace('<', "\\u003c");
    let title = s.value["name"]
        .as_str()
        .unwrap_or("Tenon")
        .replace('&', "&amp;")
        .replace('<', "&lt;");
    Ok(page.replacen("<!--TITLE-->", &title, 1).replacen(
        "<!--MODEL-->",
        &format!("<script type=\"application/json\" id=\"model\">{data}</script>"),
        1,
    ))
}
