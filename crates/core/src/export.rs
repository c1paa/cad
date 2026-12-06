//! Writing models: STEP, IGES, BREP, STL, 3MF, OBJ, GLB, and 2D outlines as DXF or SVG.
use crate::asm;
use crate::engine::{mesh_tol, Snap};
use crate::geo::Body;
use crate::render::{auto_color, parse_color};
use glam::DVec3;
use serde_json::{json, Value};
use std::io::Write;
use std::path::Path;
use tenon_kernel::{Curve, Draw2, Frame, OutNode, Shape, Xf};

type R<T> = Result<T, String>;

/// One body where it appears in the product.
#[derive(Clone)]
pub struct Vis {
    pub body: Body,
    pub comp: String,
    /// instance path, empty for the top component
    pub path: String,
    pub xf: Xf,
    pub color: [u8; 3],
    /// readable name: instance and body
    pub name: String,
    pub hidden: bool,
}

pub fn body_color(snap: &Snap, comp: &str, body: &str) -> [u8; 3] {
    let Some(c) = snap.view.comps.get(comp) else {
        return auto_color(0);
    };
    let own = c
        .bodies
        .get(body)
        .and_then(|b| b["color"].as_str())
        .and_then(parse_color);
    own.or_else(|| parse_color(&c.color)).unwrap_or_else(|| {
        // stable per component
        let i = snap.view.comps.keys().position(|k| k == comp).unwrap_or(0);
        auto_color(i)
    })
}

/// All bodies below a component, placed in its coordinates.
pub fn visible(snap: &Snap, top: &str) -> Vec<Vis> {
    let mut out = vec![];
    for o in asm::occurrences(&snap.view, &snap.results, top, &snap.placed) {
        let (Some(r), Some(c)) = (snap.results.get(&o.comp), snap.view.comps.get(&o.comp)) else {
            continue;
        };
        let iname = o
            .path
            .split('/')
            .map(|i| {
                snap.view
                    .instance(i)
                    .map(|x| x.name.clone())
                    .unwrap_or_default()
            })
            .collect::<Vec<_>>()
            .join("/");
        for b in r.state.bodies.iter().filter(|b| !b.reference) {
            let meta = c.bodies.get(&b.id);
            let mut body = b.clone();
            if let Some(n) = meta.and_then(|m| m["name"].as_str()) {
                body.name = n.into();
            }
            let single = r.state.bodies.iter().filter(|b| !b.reference).count() == 1;
            let name = if o.path.is_empty() {
                body.name.clone()
            } else if single {
                iname.clone()
            } else {
                format!("{iname}/{}", body.name)
            };
            out.push(Vis {
                comp: o.comp.clone(),
                path: o.path.clone(),
                xf: o.xf,
                color: body_color(snap, &o.comp, &b.id),
                hidden: meta.is_some_and(|m| m["hidden"].as_bool() == Some(true)),
                name,
                body,
            });
        }
    }
    out
}

pub fn material_density(m: &str) -> Option<f64> {
    // grams per cubic centimetre
    let t = [
        ("steel", 7.85),
        ("stainless", 8.0),
        ("aluminium", 2.7),
        ("aluminum", 2.7),
        ("brass", 8.5),
        ("copper", 8.96),
        ("titanium", 4.43),
        ("cast iron", 7.2),
        ("magnesium", 1.8),
        ("pla", 1.24),
        ("petg", 1.27),
        ("abs", 1.04),
        ("asa", 1.07),
        ("nylon", 1.14),
        ("pa12", 1.01),
        ("pc", 1.2),
        ("pom", 1.41),
        ("delrin", 1.41),
        ("tpu", 1.21),
        ("acrylic", 1.18),
        ("pmma", 1.18),
        ("ptfe", 2.2),
        ("peek", 1.3),
        ("resin", 1.15),
        ("plywood", 0.65),
        ("oak", 0.75),
        ("pine", 0.5),
        ("mdf", 0.75),
        ("glass", 2.5),
        ("rubber", 1.2),
        ("carbon", 1.55),
        ("fr4", 1.85),
        ("concrete", 2.4),
        ("gold", 19.3),
        ("silver", 10.5),
        ("lead", 11.34),
        ("zinc", 7.1),
        ("ceramic", 3.9),
    ];
    let m = m.to_lowercase();
    if let Ok(v) = m.parse::<f64>() {
        return Some(v);
    }
    t.iter().find(|x| m.contains(x.0)).map(|x| x.1)
}

struct Soup {
    pos: Vec<[f32; 3]>,
    nrm: Vec<[f32; 3]>,
    idx: Vec<u32>,
    name: String,
    color: [u8; 3],
}

fn soups(l: &[Vis], quality: f64) -> R<Vec<Soup>> {
    l.iter()
        .map(|v| {
            let (a, b) = mesh_tol(&v.body.shape);
            let m = v.body.shape.mesh(
                (a / quality).max(0.0005),
                (b / quality.sqrt()).clamp(0.02, 0.6),
            )?;
            let t = |p: &[f32; 3], dir: bool| {
                let q = DVec3::new(p[0] as f64, p[1] as f64, p[2] as f64);
                let q = if dir { v.xf.dir(q) } else { v.xf.pt(q) };
                [q.x as f32, q.y as f32, q.z as f32]
            };
            Ok(Soup {
                pos: m.pos.iter().map(|p| t(p, false)).collect(),
                nrm: m.nrm.iter().map(|p| t(p, true)).collect(),
                idx: m.idx.clone(),
                name: v.name.clone(),
                color: v.color,
            })
        })
        .collect()
}

/// Merges equal positions, so that slicers see closed surfaces.
fn weld(s: &Soup) -> (Vec<[f32; 3]>, Vec<[u32; 3]>) {
    let mut map = std::collections::HashMap::new();
    let mut pos = vec![];
    let rem: Vec<u32> = s
        .pos
        .iter()
        .map(|p| {
            let k = p.map(|v| (v as f64 * 1e5).round() as i64);
            *map.entry(k).or_insert_with(|| {
                pos.push(*p);
                pos.len() as u32 - 1
            })
        })
        .collect();
    let tris = s
        .idx
        .chunks(3)
        .map(|t| [rem[t[0] as usize], rem[t[1] as usize], rem[t[2] as usize]])
        .filter(|t| t[0] != t[1] && t[1] != t[2] && t[0] != t[2])
        .collect();
    (pos, tris)
}

/// Exports by file extension. Returns what was written.
pub fn export(snap: &Snap, top: &str, path: &Path, opts: &Value) -> R<Value> {
    let ext = path
        .extension()
        .map(|e| e.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    if let Some(p) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        std::fs::create_dir_all(p).map_err(|e| format!("{}: {e}", p.display()))?;
    }
    if matches!(ext.as_str(), "dxf" | "svg" | "pdf") {
        return flat(snap, top, path, &ext, opts);
    }
    if matches!(ext.as_str(), "html" | "htm") {
        let t = crate::publish::html(snap, top)?;
        std::fs::write(path, &t).map_err(|e| format!("{}: {e}", path.display()))?;
        return Ok(
            json!({"path": path, "bytes": t.len(), "note": "opens in any web browser, also without a connection"}),
        );
    }
    let mut l: Vec<Vis> = visible(snap, top)
        .into_iter()
        .filter(|v| !v.hidden || opts["hidden"].as_bool() == Some(true))
        .collect();
    if let Some(b) = opts["bodies"].as_array() {
        l.retain(|v| {
            b.iter().any(|x| {
                x.as_str() == Some(&v.body.id)
                    || x.as_str()
                        .is_some_and(|s| s.eq_ignore_ascii_case(&v.body.name))
            })
        });
    }
    if l.is_empty() {
        return Err("there is nothing to export: the component has no visible bodies".into());
    }
    let q = opts["quality"].as_f64().unwrap_or(2.0).clamp(0.1, 50.0);
    let data: Vec<u8> = match ext.as_str() {
        "step" | "stp" | "iges" | "igs" => {
            let iges = ext.starts_with("ig");
            let mut nodes: Vec<OutNode> = vec![];
            let mut at: std::collections::HashMap<String, usize> = Default::default();
            for o in asm::occurrences(&snap.view, &snap.results, top, &snap.placed) {
                let mine: Vec<&Vis> = l
                    .iter()
                    .filter(|v| v.path == o.path && v.comp == o.comp)
                    .collect();
                let c = &snap.view.comps[&o.comp];
                let parent = if o.path.is_empty() {
                    None
                } else {
                    Some(at[o.path.rsplit_once('/').map_or("", |x| x.0)])
                };
                let local = if o.path.is_empty() {
                    Xf::IDENTITY
                } else {
                    let iid = o.path.rsplit('/').next().unwrap();
                    let i = snap.view.instance(iid)?;
                    snap.placed
                        .get(&i.parent)
                        .and_then(|p| p.xf.get(iid).copied())
                        .unwrap_or_else(|| asm::instance_xf(i))
                };
                let name = if o.path.is_empty() {
                    c.name.clone()
                } else {
                    snap.view
                        .instance(o.path.rsplit('/').next().unwrap())?
                        .name
                        .clone()
                };
                let col = |v: &Vis| Some(v.color.map(|c| c as f64 / 255.0));
                let k = nodes.len();
                at.insert(o.path.clone(), k);
                if mine.len() == 1 && c.instances.is_empty() {
                    nodes.push(OutNode {
                        shape: Some(mine[0].body.shape.clone()),
                        name,
                        color: col(mine[0]),
                        xf: local,
                        parent,
                    });
                } else {
                    nodes.push(OutNode {
                        shape: None,
                        name,
                        color: None,
                        xf: local,
                        parent,
                    });
                    for v in mine {
                        nodes.push(OutNode {
                            shape: Some(v.body.shape.clone()),
                            name: v.body.name.clone(),
                            color: col(v),
                            xf: Xf::IDENTITY,
                            parent: Some(k),
                        });
                    }
                }
            }
            // a single part does not need an assembly around it
            if l.len() == 1 && l[0].xf.is_identity() {
                nodes = vec![OutNode {
                    shape: Some(l[0].body.shape.clone()),
                    name: snap.view.comps[&l[0].comp].name.clone(),
                    color: Some(l[0].color.map(|c| c as f64 / 255.0)),
                    xf: Xf::IDENTITY,
                    parent: None,
                }];
            }
            Shape::write_cad(&path.to_string_lossy(), iges, &nodes)?;
            let size = std::fs::metadata(path).map_or(0, |m| m.len());
            return Ok(json!({"path": path, "bytes": size, "bodies": l.len()}));
        }
        "brep" => {
            let s = l
                .iter()
                .map(|v| v.body.shape.transform(&v.xf))
                .collect::<R<Vec<_>>>()?;
            (if s.len() == 1 {
                s[0].clone()
            } else {
                Shape::compound(&s)?
            })
            .to_brep()?
        }
        "stl" => {
            let s = soups(&l, q)?;
            let n: usize = s.iter().map(|s| s.idx.len() / 3).sum();
            let mut b = vec![0u8; 80];
            b[..14].copy_from_slice(b"Tenon CAD  mm ");
            b.extend((n as u32).to_le_bytes());
            for s in &s {
                for t in s.idx.chunks(3) {
                    let p = [0, 1, 2].map(|k| glam::Vec3::from_array(s.pos[t[k] as usize]));
                    let n = (p[1] - p[0]).cross(p[2] - p[0]).normalize_or_zero();
                    for v in [n, p[0], p[1], p[2]] {
                        v.to_array().iter().for_each(|f| b.extend(f.to_le_bytes()));
                    }
                    b.extend([0, 0]);
                }
            }
            b
        }
        "obj" => {
            let mut o = String::from("# Tenon CAD, millimetres\n");
            let mut base = 1;
            for s in soups(&l, q)? {
                let (p, t) = weld(&s);
                o += &format!("o {}\n", s.name.replace(' ', "_"));
                p.iter()
                    .for_each(|v| o += &format!("v {} {} {}\n", v[0], v[1], v[2]));
                t.iter().for_each(|f| {
                    o += &format!("f {} {} {}\n", f[0] + base, f[1] + base, f[2] + base)
                });
                base += p.len() as u32;
            }
            o.into_bytes()
        }
        "3mf" => threemf(&soups(&l, q)?)?,
        "glb" => glb(&soups(&l, q)?),
        "tenon" => return Err("use doc_save to write a Tenon document".into()),
        _ => return Err(format!(
            "cannot export '.{ext}'. Formats: step, iges, brep, stl, 3mf, obj, glb, dxf, svg, pdf"
        )),
    };
    std::fs::write(path, &data).map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(json!({"path": path, "bytes": data.len(), "bodies": l.len()}))
}

fn esc(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

fn threemf(s: &[Soup]) -> R<Vec<u8>> {
    let mut m = String::from("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<model unit=\"millimeter\" xml:lang=\"en-US\" xmlns=\"http://schemas.microsoft.com/3dmanufacturing/core/2015/02\">\n<metadata name=\"Application\">Tenon</metadata>\n<resources>\n<basematerials id=\"1\">\n");
    for x in s {
        m += &format!(
            "<base name=\"{}\" displaycolor=\"#{:02X}{:02X}{:02X}\"/>\n",
            esc(&x.name),
            x.color[0],
            x.color[1],
            x.color[2]
        );
    }
    m += "</basematerials>\n";
    for (i, x) in s.iter().enumerate() {
        let (p, t) = weld(x);
        m += &format!("<object id=\"{}\" name=\"{}\" type=\"model\" pid=\"1\" pindex=\"{i}\"><mesh><vertices>\n", i + 2, esc(&x.name));
        p.iter()
            .for_each(|v| m += &format!("<vertex x=\"{}\" y=\"{}\" z=\"{}\"/>", v[0], v[1], v[2]));
        m += "\n</vertices><triangles>\n";
        t.iter().for_each(|f| {
            m += &format!(
                "<triangle v1=\"{}\" v2=\"{}\" v3=\"{}\"/>",
                f[0], f[1], f[2]
            )
        });
        m += "\n</triangles></mesh></object>\n";
    }
    m += "</resources>\n<build>\n";
    (0..s.len()).for_each(|i| m += &format!("<item objectid=\"{}\"/>\n", i + 2));
    m += "</build>\n</model>\n";
    let mut z = zip::ZipWriter::new(std::io::Cursor::new(vec![]));
    let o = zip::write::SimpleFileOptions::default();
    let e = |e: zip::result::ZipError| e.to_string();
    for (n, d) in [
        ("[Content_Types].xml", "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\"><Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/><Default Extension=\"model\" ContentType=\"application/vnd.ms-package.3dmanufacturing-3dmodel+xml\"/></Types>"),
        ("_rels/.rels", "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\"><Relationship Target=\"/3D/3dmodel.model\" Id=\"rel0\" Type=\"http://schemas.microsoft.com/3dmanufacturing/2013/01/3dmodel\"/></Relationships>"),
        ("3D/3dmodel.model", m.as_str()),
    ] {
        z.start_file(n, o).map_err(e)?;
        z.write_all(d.as_bytes()).map_err(|e| e.to_string())?;
    }
    Ok(z.finish().map_err(e)?.into_inner())
}

fn glb(s: &[Soup]) -> Vec<u8> {
    let mut bin: Vec<u8> = vec![];
    let (mut views, mut acc, mut meshes, mut mats, mut nodes) =
        (vec![], vec![], vec![], vec![], vec![]);
    for (i, x) in s.iter().enumerate() {
        // glTF is y-up and measured in metres
        let cv = |p: &[f32; 3], k: f32| [p[0] * k, p[2] * k, -p[1] * k];
        let mut put = |data: Vec<u8>, target: u32| {
            views.push(json!({"buffer": 0, "byteOffset": bin.len(), "byteLength": data.len(), "target": target}));
            bin.extend(data);
            while bin.len() % 4 != 0 {
                bin.push(0);
            }
            views.len() - 1
        };
        let pos: Vec<[f32; 3]> = x.pos.iter().map(|p| cv(p, 0.001)).collect();
        let (mut lo, mut hi) = ([f32::MAX; 3], [f32::MIN; 3]);
        pos.iter().for_each(|p| {
            (0..3).for_each(|k| {
                lo[k] = lo[k].min(p[k]);
                hi[k] = hi[k].max(p[k]);
            })
        });
        let v0 = put(
            pos.iter().flatten().flat_map(|f| f.to_le_bytes()).collect(),
            34962,
        );
        let v1 = put(
            x.nrm
                .iter()
                .map(|p| cv(p, 1.0))
                .flat_map(|p| {
                    p.into_iter()
                        .flat_map(|f| f.to_le_bytes())
                        .collect::<Vec<_>>()
                })
                .collect(),
            34962,
        );
        let v2 = put(x.idx.iter().flat_map(|f| f.to_le_bytes()).collect(), 34963);
        let a = acc.len();
        acc.push(json!({"bufferView": v0, "componentType": 5126, "count": pos.len(), "type": "VEC3", "min": lo, "max": hi}));
        acc.push(
            json!({"bufferView": v1, "componentType": 5126, "count": pos.len(), "type": "VEC3"}),
        );
        acc.push(json!({"bufferView": v2, "componentType": 5125, "count": x.idx.len(), "type": "SCALAR"}));
        let lin = x
            .color
            .map(|c| ((c as f64 / 255.0).powf(2.2) * 1e4).round() / 1e4);
        mats.push(json!({"name": x.name, "pbrMetallicRoughness": {"baseColorFactor": [lin[0], lin[1], lin[2], 1], "metallicFactor": 0.1, "roughnessFactor": 0.55}}));
        meshes.push(json!({"name": x.name, "primitives": [{"attributes": {"POSITION": a, "NORMAL": a + 1}, "indices": a + 2, "material": i}]}));
        nodes.push(json!({"name": x.name, "mesh": i}));
    }
    let mut j = serde_json::to_vec(&json!({"asset": {"version": "2.0", "generator": "Tenon"}, "scene": 0, "scenes": [{"nodes": (0..nodes.len()).collect::<Vec<_>>()}], "nodes": nodes, "meshes": meshes, "materials": mats, "accessors": acc, "bufferViews": views, "buffers": [{"byteLength": bin.len()}]})).unwrap();
    while j.len() % 4 != 0 {
        j.push(b' ');
    }
    let mut o = vec![];
    o.extend(b"glTF");
    o.extend(2u32.to_le_bytes());
    o.extend((28 + j.len() as u32 + bin.len() as u32).to_le_bytes());
    o.extend((j.len() as u32).to_le_bytes());
    o.extend(b"JSON");
    o.extend(j);
    o.extend((bin.len() as u32).to_le_bytes());
    o.extend(b"BIN\0");
    o.extend(bin);
    o
}

// --- 2D -------------------------------------------------------------------------------------

/// DXF, SVG or PDF of a sketch, a flat face (for laser cutting), or a drawing sheet of the component.
fn flat(snap: &Snap, top: &str, path: &Path, ext: &str, opts: &Value) -> R<Value> {
    let st = &snap.result(top)?.state;
    let mut prims: Vec<Draw2> = vec![];
    if let Some(s) = opts["sketch"].as_str() {
        let k = st.sketch(s)?;
        for (_, c) in k.solved.curves() {
            prims.push(curve2(&c));
        }
    } else if !opts["face"].is_null() {
        let a = st.faces(&opts["face"])?[0];
        let f = st.plane(&opts["face"])?;
        let t = st.topo(a.body);
        for e in &t.faces[a.idx].edges {
            if matches!(t.edges[*e].kind.as_str(), "seam" | "degenerate") {
                continue;
            }
            prims.push(curve2(&st.bodies[a.body].shape.project_edge(*e, &f)?));
        }
    } else {
        let sheet = crate::draw::sheet(snap, top, opts)?;
        let data = match ext {
            "svg" => sheet.svg().into_bytes(),
            "pdf" => sheet.pdf(),
            _ => sheet.dxf().into_bytes(),
        };
        std::fs::write(path, &data).map_err(|e| format!("{}: {e}", path.display()))?;
        return Ok(
            json!({"path": path, "bytes": data.len(), "sheet": sheet.size_name, "scale": sheet.scale_text()}),
        );
    }
    if prims.is_empty() {
        return Err("there are no curves to export".into());
    }
    let data = match ext {
        "dxf" => crate::draw::dxf(&prims).into_bytes(),
        "svg" => crate::draw::plain_svg(&prims).into_bytes(),
        _ => return Err("a sketch or a face can be exported as dxf or svg".into()),
    };
    std::fs::write(path, &data).map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(json!({"path": path, "bytes": data.len(), "curves": prims.len()}))
}

pub fn curve2(c: &Curve) -> Draw2 {
    let d = |t: &str, p: Vec<f64>| Draw2 {
        k: "visible".into(),
        t: t.into(),
        p,
    };
    match c {
        Curve::Line { a, b } => d("line", vec![a[0], a[1], b[0], b[1]]),
        Curve::Circle { c, r } => d("circle", vec![c[0], c[1], *r]),
        Curve::Arc { c, r, a0, a1 } => d("arc", vec![c[0], c[1], *r, *a0, *a1]),
        c => d("poly", c.sample().into_iter().flatten().collect()),
    }
}

/// Bodies placed in assembly coordinates as kernel shapes.
/// Mass properties of a placed body. A body that is only moved (no turn) keeps its own, shifted: no copy of the
/// shape is made, which is what makes measuring an assembly of hundreds of parts quick. The inertia is not moved.
pub fn placed_props(v: &Vis) -> R<tenon_kernel::Props> {
    let m = &v.xf.0;
    let turned = [
        (0, 1.0),
        (1, 0.0),
        (2, 0.0),
        (4, 0.0),
        (5, 1.0),
        (6, 0.0),
        (8, 0.0),
        (9, 0.0),
        (10, 1.0),
    ]
    .iter()
    .any(|(i, x)| (m[*i] - x).abs() > 1e-12);
    if turned {
        return Ok(v.body.shape.transform(&v.xf)?.props());
    }
    let t = DVec3::new(m[3], m[7], m[11]);
    let mut p = v.body.shape.props();
    p.com += t;
    p.min += t;
    p.max += t;
    Ok(p)
}

pub fn placed_shapes(l: &[Vis]) -> R<Vec<Shape>> {
    l.iter().map(|v| v.body.shape.transform(&v.xf)).collect()
}

pub fn section_cut(l: &mut Vec<Vis>, plane: &Frame) -> R<()> {
    // removes everything in front of the plane
    let mut out = vec![];
    for v in l.drain(..) {
        let s = v.body.shape.transform(&v.xf)?;
        let p = s.props();
        let size = (p.max - p.min).length() + 1.0;
        let c = (p.max + p.min) / 2.0;
        let d = (c - plane.o).dot(plane.z);
        if d > size {
            continue;
        }
        if d < -size {
            out.push(v);
            continue;
        }
        let (u, w) = ((c - plane.o).dot(plane.x), (c - plane.o).dot(plane.y));
        let f = Frame {
            o: plane.o + plane.x * (u - size) + plane.y * (w - size),
            ..*plane
        };
        let tool = Shape::cuboid(
            &f,
            DVec3::new(2.0 * size, 2.0 * size, 2.0 * size + d.abs()),
            "section",
        )?;
        let r = Shape::boolean(tenon_kernel::BoolOp::Cut, &[s], &[tool], false)?;
        if r.solid_count() > 0 {
            let mut v = v;
            v.body.shape = r;
            v.xf = Xf::IDENTITY;
            out.push(v);
        }
    }
    *l = out;
    Ok(())
}
