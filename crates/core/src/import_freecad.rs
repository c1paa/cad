//! FreeCAD documents (.FCStd): sketches with constraints, Part Design and Part features.
//!
//! The file also holds the resulting shape of every feature. Each translated step is compared with it, and a
//! step that cannot be reproduced is replaced by that shape, so the outcome is always the original geometry.
use crate::doc::ROOT;
use crate::engine::{Doc, Engine};
use crate::import::Build;
use crate::replay::{near, round, scope_with, Replay};
use crate::sketch::Items;
use glam::{DQuat, DVec3};
use roxmltree::Node;
use serde_json::{json, Value};
use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap};
use std::io::Read;
use std::path::Path;
use std::sync::Arc;
use tenon_kernel::{Frame, Shape, Xf};

type R<T> = Result<T, String>;

struct Obj<'a> {
    name: String,
    ty: String,
    props: HashMap<String, Node<'a, 'a>>,
}

struct Fc<'a> {
    objs: Vec<Obj<'a>>,
    by: HashMap<String, usize>,
    files: HashMap<String, Vec<u8>>,
    /// spreadsheet aliases and their expressions
    params: Vec<(String, String)>,
    sheets: Vec<String>,
    /// per sketch label: constraint kinds that were not carried over, and how many
    lost: RefCell<BTreeMap<String, BTreeMap<String, usize>>>,
    /// per sketch label: how many `Weight` constraints became the fixed weights of B-splines (decisions/0048)
    weights: RefCell<BTreeMap<String, usize>>,
}

impl<'a> Obj<'a> {
    fn val(&self, p: &str) -> Option<&str> {
        self.props.get(p)?.children().find(|c| c.is_element())?.attribute("value")
    }
    fn num(&self, p: &str) -> Option<f64> {
        self.val(p)?.parse().ok()
    }
    fn flag(&self, p: &str) -> bool {
        self.val(p) == Some("true")
    }
    fn int(&self, p: &str) -> i64 {
        self.num(p).unwrap_or(0.0) as i64
    }
    /// Name of the current entry of an enumeration, when the file lists them.
    fn label(&self) -> &str {
        self.val("Label").filter(|s| !s.is_empty()).unwrap_or(&self.name)
    }
    fn links(&self, p: &str) -> Vec<(String, String)> {
        let Some(n) = self.props.get(p).and_then(|n| n.children().find(|c| c.is_element())) else { return vec![] };
        match n.tag_name().name() {
            "Link" => n.attribute("value").filter(|v| !v.is_empty()).map(|v| vec![(v.into(), String::new())]).unwrap_or_default(),
            "LinkSub" => {
                let o = n.attribute("value").unwrap_or("").to_string();
                let l: Vec<_> = n.children().filter(|c| c.has_tag_name("Sub")).map(|c| (o.clone(), c.attribute("value").unwrap_or("").to_string())).collect();
                if o.is_empty() { vec![] } else if l.is_empty() { vec![(o, String::new())] } else { l }
            }
            "LinkList" => n.children().filter(|c| c.has_tag_name("Link")).filter_map(|c| c.attribute("value")).map(|v| (v.into(), String::new())).collect(),
            "LinkSubList" => n.children().filter(|c| c.has_tag_name("Link")).map(|c| (c.attribute("obj").unwrap_or("").into(), c.attribute("sub").unwrap_or("").into())).collect(),
            _ => vec![],
        }
    }
    fn link(&self, p: &str) -> Option<String> {
        self.links(p).into_iter().next().map(|x| x.0)
    }
    fn placement(&self, p: &str) -> Xf {
        let Some(n) = self.props.get(p).and_then(|n| n.children().find(|c| c.is_element())) else { return Xf::IDENTITY };
        let g = |k: &str| n.attribute(k).and_then(|v| v.parse::<f64>().ok()).unwrap_or(0.0);
        let q = DQuat::from_xyzw(g("Q0"), g("Q1"), g("Q2"), if n.has_attribute("Q3") { g("Q3") } else { 1.0 }).normalize();
        Xf::from_cols(q * DVec3::X, q * DVec3::Y, q * DVec3::Z, DVec3::new(g("Px"), g("Py"), g("Pz")))
    }
    fn vector(&self, p: &str) -> Option<DVec3> {
        let n = self.props.get(p)?.children().find(|c| c.is_element())?;
        let g = |k: &str| n.attribute(k)?.parse::<f64>().ok();
        Some(DVec3::new(g("valueX")?, g("valueY")?, g("valueZ")?))
    }
    fn expr(&self, path: &[&str]) -> Option<String> {
        let n = self.props.get("ExpressionEngine")?;
        n.descendants().filter(|c| c.has_tag_name("Expression")).find(|c| c.attribute("path").is_some_and(|p| path.contains(&p.trim_start_matches('.')))).and_then(|c| c.attribute("expression")).map(String::from)
    }
}

impl Fc<'_> {
    /// Constraint kinds that did not come over, summed over the sketches; each sketch also gets a note.
    fn lost_report(&self, notes: &mut Vec<String>) -> BTreeMap<String, usize> {
        let mut all = BTreeMap::new();
        for (k, m) in self.lost.borrow().iter().filter(|x| !x.1.is_empty()) {
            let l: Vec<String> = m.iter().map(|(t, n)| format!("{t} x{n}")).collect();
            notes.push(format!("{k}: constraints that were not carried over: {}; the sketch keeps the drawn shape, add them again if it must stay fixed", l.join(", ")));
            for (t, n) in m {
                *all.entry(t.clone()).or_insert(0) += n;
            }
        }
        for (k, n) in self.weights.borrow().iter() {
            notes.push(format!("{k}: {n} weight constraints are kept as fixed weights of the B-splines"));
        }
        all
    }
    fn get(&self, n: &str) -> Option<&Obj<'_>> {
        self.by.get(n).map(|i| &self.objs[*i])
    }
    fn shape(&self, o: &Obj) -> Option<Shape> {
        let f = o.props.get("Shape")?.children().find(|c| c.has_tag_name("Part"))?.attribute("file")?;
        Shape::from_brep(self.files.get(f)?).ok()
    }
    /// A dimension: the expression when it can be understood, else the number.
    fn dim(&self, o: &Obj, p: &str, scope: &crate::expr::Scope) -> Value {
        let v = o.num(p).unwrap_or(0.0);
        self.expr(o, &[p], v, scope)
    }
    fn expr(&self, o: &Obj, path: &[&str], v: f64, scope: &crate::expr::Scope) -> Value {
        if let Some(e) = o.expr(path) {
            let e = self.clean(&e);
            if scope.eval(&e).is_ok_and(|x| near(x.abs(), v.abs())) {
                return json!(e);
            }
        }
        json!(round(v))
    }
    fn clean(&self, e: &str) -> String {
        let mut s = e.trim().trim_start_matches('=').to_string();
        for n in &self.sheets {
            s = s.replace(&format!("<<{n}>>."), "").replace(&format!("{n}."), "");
        }
        s
    }
}

pub fn import(e: &Arc<Engine>, d: &Arc<Doc>, path: &Path, by: &str, into: Option<String>, stem: &str) -> R<Value> {
    let mut z = zip::ZipArchive::new(std::fs::File::open(path).map_err(|e| e.to_string())?).map_err(|_| "this is not a FreeCAD document")?;
    let mut files = HashMap::new();
    for i in 0..z.len() {
        let mut f = z.by_index(i).map_err(|e| e.to_string())?;
        let n = f.name().to_string();
        if n == "Document.xml" || n.ends_with(".brp") {
            if f.size() > 400 << 20 {
                return Err("the document is too large".into());
            }
            let mut b = vec![];
            f.read_to_end(&mut b).map_err(|e| e.to_string())?;
            files.insert(n, b);
        }
    }
    let xml = String::from_utf8_lossy(files.get("Document.xml").ok_or("this is not a FreeCAD document")?).into_owned();
    let x = roxmltree::Document::parse(&xml).map_err(|e| format!("Document.xml: {e}"))?;
    let sec = |n: &str| x.root_element().children().find(|c| c.has_tag_name(n)).map(|s| s.children().filter(|c| c.has_tag_name("Object")).collect::<Vec<_>>()).unwrap_or_default();
    let data: HashMap<&str, Node> = sec("ObjectData").into_iter().filter_map(|o| o.attribute("name").map(|n| (n, o))).collect();
    let objs: Vec<Obj> = sec("Objects")
        .into_iter()
        .filter_map(|o| {
            let n = o.attribute("name")?;
            let p = data.get(n).map(|d| d.descendants().filter(|c| c.has_tag_name("Property")).filter_map(|c| Some((c.attribute("name")?.to_string(), c))).collect()).unwrap_or_default();
            Some(Obj { name: n.into(), ty: o.attribute("type").unwrap_or("").into(), props: p })
        })
        .collect();
    let mut fc = Fc { by: objs.iter().enumerate().map(|(i, o)| (o.name.clone(), i)).collect(), objs, files, params: vec![], sheets: vec![], lost: RefCell::default(), weights: RefCell::default() };
    for o in fc.objs.iter().filter(|o| o.ty == "Spreadsheet::Sheet") {
        fc.sheets.push(o.name.clone());
        fc.sheets.push(o.label().to_string());
    }
    let mut pr = vec![];
    for o in fc.objs.iter().filter(|o| o.ty == "Spreadsheet::Sheet") {
        for c in o.props.values().flat_map(|p| p.descendants()).filter(|c| c.has_tag_name("Cell")) {
            if let (Some(a), Some(t)) = (c.attribute("alias"), c.attribute("content")) {
                pr.push((a.to_string(), fc.clean(t)));
            }
        }
    }
    fc.params = pr;

    let (out, ..) = e.edit(d, &format!("import {stem}"), by, |s, v| {
        let root_empty = v.comps[ROOT].features.is_empty() && v.comps[ROOT].instances.is_empty();
        let scope = scope_with(v, &fc.params);
        let good: Vec<(String, String)> = fc.params.iter().filter(|(n, _)| scope.vals.get(n).is_some_and(|x| x.is_ok())).cloned().collect();
        let scope = scope_with(v, &good);
        let mut b = Build::new(s);
        for (n, x) in &good {
            b.param(n, x, "");
        }
        // what becomes a part
        let body_of: HashMap<String, String> = fc.objs.iter().filter(|o| o.ty == "PartDesign::Body").flat_map(|o| o.links("Group").into_iter().map(move |(g, _)| (g, o.name.clone()))).collect();
        let solid = |o: &Obj| o.ty.starts_with("PartDesign::") && !matches!(o.ty.as_str(), "PartDesign::Body" | "PartDesign::Plane" | "PartDesign::Line" | "PartDesign::Point" | "PartDesign::CoordinateSystem" | "PartDesign::ShapeBinder" | "PartDesign::SubShapeBinder");
        let mut used: Vec<String> = vec![];
        for o in &fc.objs {
            if o.ty.starts_with("App::") || o.ty == "PartDesign::Body" {
                continue;
            }
            for p in ["Base", "Tool", "Shapes", "Source", "Sources", "BaseFeature", "Support", "AttachmentSupport", "Profile", "Sketch", "Links", "Originals", "Sections", "Spine", "Objects", "Object", "Group"] {
                used.extend(o.links(p).into_iter().map(|x| x.0));
            }
            for p in ["Profile", "Sketch"] {
                // old Part Design: the base of a pad is what its sketch lies on
                if let Some(k) = o.link(p).and_then(|k| fc.get(&k)) {
                    used.extend(k.links("Support").into_iter().map(|x| x.0));
                }
            }
        }
        let tops: Vec<&Obj> = fc
            .objs
            .iter()
            .filter(|o| match o.ty.as_str() {
                "PartDesign::Body" => !o.links("Group").is_empty() || o.props.contains_key("BaseFeature"),
                t => (solid(o) || t.starts_with("Part::")) && !t.contains("2DObject") && !body_of.contains_key(&o.name) && !used.contains(&o.name) && t != "Part::Part2DObject" && t != "Part::Offset2D",
            })
            // a flat "solid" of no volume (old Draft files have them) is no part
            .filter(|o| o.ty == "PartDesign::Body" || fc.shape(o).is_some_and(|s| s.solid_count() > 0 && s.props().volume.abs() > 1e-9))
            .collect();
        if tops.is_empty() && fc.objs.iter().any(|o| o.ty == "Sketcher::SketchObject") {
            // a file of sketches only
            let c = into.clone().unwrap_or_else(|| if root_empty { ROOT.into() } else { String::new() });
            let c = if c.is_empty() { let c = b.component(stem, None); b.instance(ROOT, &c, stem, &Xf::IDENTITY); c } else { c };
            let mut r = Replay::new(&c, &scope);
            for o in fc.objs.iter().filter(|o| o.ty == "Sketcher::SketchObject") {
                if let Err(m) = sketch(&fc, o, &mut r, &mut b) {
                    r.notes.push(format!("{}: {m}", o.label()));
                }
            }
            let (n, _, mut notes) = r.store(&mut b);
            let lost = fc.lost_report(&mut notes);
            return Ok((b.sets, json!({"features": n, "components": [{"id": c, "name": stem}], "notes": notes, "lost_constraints": lost})));
        }
        if tops.is_empty() {
            return Err("the FreeCAD document has no solid parts".into());
        }
        let single = tops.len() == 1 && (into.is_some() || root_empty);
        let (mut comps, mut notes, mut total, mut repl) = (vec![], vec![], 0, 0);
        for o in &tops {
            let c = if single { into.clone().unwrap_or_else(|| ROOT.into()) } else { b.component(o.label(), None) };
            let mut r = Replay::new(&c, &scope);
            let want = fc.shape(o);
            let place = if o.ty == "PartDesign::Body" { o.placement("Placement") } else { Xf::IDENTITY };
            let res = if o.ty == "PartDesign::Body" {
                let tip = o.link("Tip");
                let mut l = vec![];
                for (n, _) in o.links("Group") {
                    if let Some(f) = fc.get(&n) {
                        l.push(f);
                    }
                    if Some(&n) == tip.as_ref() {
                        break;
                    }
                }
                chain(&fc, &l, &mut r, &mut b)
            } else if solid(o) {
                let mut l = vec![*o];
                while let Some(p) = base_of(&fc, l[0]) {
                    if l.iter().any(|x| x.name == p.name) {
                        break;
                    }
                    l.insert(0, p);
                }
                chain(&fc, &l, &mut r, &mut b)
            } else {
                part(&fc, o, &mut r, &mut b).map(|_| ())
            };
            // whatever happened, the result has to be the original geometry
            let local = want.as_ref().and_then(|w| if place.is_identity() { Some(w.clone()) } else { w.transform(&place.inv()).ok() });
            let mut verified = false;
            if let Some(w) = &local {
                verified = res.is_ok() && r.matches(w);
                if !verified {
                    let why = res.err().unwrap_or_else(|| "the rebuilt solid differs from the original".into());
                    r.replace_all(&mut b, o.label(), w, &why)?;
                    verified = r.matches(w);
                }
            } else if let Err(m) = res {
                r.notes.push(m);
            }
            let (n, k, nt) = r.store(&mut b);
            total += n;
            repl += k;
            notes.extend(nt);
            let mut cj = json!({"id": c, "name": o.label(), "features": n, "replaced_by_geometry": k, "matches_original": verified});
            if let Some(w) = &want {
                cj["original_volume_mm3"] = json!(round(w.props().volume));
            }
            comps.push(cj);
            if !single {
                let parent = into.clone().unwrap_or_else(|| ROOT.into());
                b.instance(&parent, &c, o.label(), &place);
            }
        }
        let lost = fc.lost_report(&mut notes);
        Ok((b.sets, json!({"features": total, "replaced_by_geometry": repl, "parameters": good.len(), "components": comps, "notes": notes, "lost_constraints": lost})))
    })?;
    Ok(out)
}

fn base_of<'a, 'b>(fc: &'b Fc<'a>, o: &Obj) -> Option<&'b Obj<'a>> {
    let pick = |n: Option<String>| n.and_then(|n| fc.by.get(&n)).map(|i| &fc.objs[*i]).filter(|x| x.ty.starts_with("PartDesign::") && x.ty != "PartDesign::Body");
    pick(o.link("BaseFeature")).or_else(|| pick(o.link("Base"))).or_else(|| pick(o.link("Originals").and_then(|_| last_before(fc, o)))).or_else(|| {
        let k = fc.get(&o.link("Profile").or_else(|| o.link("Sketch"))?)?;
        pick(k.link("Support").or_else(|| k.link("AttachmentSupport")))
    })
}
fn last_before(fc: &Fc, o: &Obj) -> Option<String> {
    let i = fc.by[&o.name];
    fc.objs[..i].iter().rev().find(|x| x.ty.starts_with("PartDesign::") && x.ty != "PartDesign::Body").map(|x| x.name.clone())
}

// --- sketches ---------------------------------------------------------------------------------

fn frame(x: &Xf) -> Frame {
    x.frame()
}

fn sketch(fc: &Fc, o: &Obj, r: &mut Replay, b: &mut Build) -> R<String> {
    if let Some(f) = r.feats.iter().find(|f| f.ty == "sketch" && f.p.get("_src") == Some(&json!(o.name))) {
        return Ok(f.id.clone());
    }
    let mut ents: Items = vec![];
    let mut ids: Vec<(String, String)> = vec![]; // id and type per geometry index
    let geo = o.props.get("Geometry").ok_or("the sketch has no geometry")?;
    for (i, g) in geo.descendants().filter(|c| c.has_tag_name("Geometry")).enumerate() {
        let id = format!("e{}", i + 1);
        let n = |t: &str| g.children().find(|c| c.has_tag_name(t));
        let cst = n("Construction").is_some_and(|c| c.attribute("value") == Some("1"))
            || g.descendants().any(|c| c.has_tag_name("GeoExtension") && c.attribute("geometryModeFlags").is_some_and(|f| f.len() > 1 && f.as_bytes()[f.len() - 2] == b'1'));
        let f = |n: &Node, k: &str| n.attribute(k).and_then(|v| v.parse::<f64>().ok()).unwrap_or(0.0);
        let p = |x: f64, y: f64| json!([round(x), round(y)]);
        let mut kind = None;
        let v = if let Some(l) = n("LineSegment") {
            let (a, e) = ((f(&l, "StartX"), f(&l, "StartY")), (f(&l, "EndX"), f(&l, "EndY")));
            if (a.0 - e.0).hypot(a.1 - e.1) < 1e-9 {
                // a line of no length (FreeCAD keeps them): its ends are one point
                kind = Some("collapsed");
                json!({"type": "point", "p": p(a.0, a.1), "construction": true})
            } else {
                json!({"type": "line", "a": p(a.0, a.1), "b": p(e.0, e.1)})
            }
        } else if let Some(c) = n("Circle") {
            json!({"type": "circle", "c": p(f(&c, "CenterX"), f(&c, "CenterY")), "r": round(f(&c, "Radius"))})
        } else if let Some(c) = n("ArcOfCircle") {
            let (cx, cy, rad, a0) = (f(&c, "CenterX"), f(&c, "CenterY"), f(&c, "Radius"), f(&c, "AngleXU"));
            let at = |t: f64| p(cx + rad * (a0 + t).cos(), cy + rad * (a0 + t).sin());
            // seen from below the arc would run the other way
            let (s, e) = if f(&c, "NormalZ") < 0.0 { (-f(&c, "EndAngle"), -f(&c, "StartAngle")) } else { (f(&c, "StartAngle"), f(&c, "EndAngle")) };
            json!({"type": "arc", "c": p(cx, cy), "a": at(s), "b": at(e)})
        } else if let Some(c) = n("GeomPoint") {
            json!({"type": "point", "p": p(f(&c, "X"), f(&c, "Y"))})
        } else if let Some(c) = n("Ellipse").or_else(|| n("ArcOfEllipse")) {
            let (cx, cy, a) = (f(&c, "CenterX"), f(&c, "CenterY"), f(&c, "AngleXU"));
            let (rx, ry) = (f(&c, "MajorRadius"), f(&c, "MinorRadius"));
            let mut v = json!({"type": "ellipse", "c": p(cx, cy), "m": p(cx + rx * a.cos(), cy + rx * a.sin()), "rb": round(ry)});
            if c.has_tag_name("ArcOfEllipse") {
                // eccentric angles from the major axis; seen from below the arc runs the other way, as for ArcOfCircle
                let (s, e) = if f(&c, "NormalZ") < 0.0 { (-f(&c, "EndAngle"), -f(&c, "StartAngle")) } else { (f(&c, "StartAngle"), f(&c, "EndAngle")) };
                let at = |t: f64| p(cx + rx * t.cos() * a.cos() - ry * t.sin() * a.sin(), cy + rx * t.cos() * a.sin() + ry * t.sin() * a.cos());
                v["a"] = at(s);
                v["b"] = at(e);
            }
            v
        } else if let Some(c) = n("BSplineCurve") {
            let poles: Vec<Value> = c.children().filter(|x| x.has_tag_name("Pole")).map(|x| p(f(&x, "X"), f(&x, "Y"))).collect();
            let w: Vec<f64> = c.children().filter(|x| x.has_tag_name("Pole")).map(|x| f(&x, "Weight")).collect();
            let k: Vec<f64> = c.children().filter(|x| x.has_tag_name("Knot")).flat_map(|x| std::iter::repeat_n(f(&x, "Value"), f(&x, "Mult") as usize)).collect();
            let mut v = json!({"type": "bspline", "degree": f(&c, "Degree") as usize, "poles": poles, "knots": k});
            if w.iter().any(|x| (x - 1.0).abs() > 1e-9) {
                v["weights"] = json!(w);
            }
            v
        } else {
            return Err(format!("curve type {} is not supported", g.attribute("type").unwrap_or("?")));
        };
        let mut v = v;
        if cst {
            v["construction"] = json!(true);
        }
        ids.push((id.clone(), kind.unwrap_or(v["type"].as_str().unwrap_or("")).into()));
        ents.push((id, v));
    }
    let fr = frame(&o.placement("Placement"));
    // external geometry: GeoId -3, -4, ... in the order of the links
    let mut ext: Vec<Option<(String, String)>> = vec![];
    for (obj, sub) in o.links("ExternalGeometry") {
        ext.push(external(fc, &obj, &sub, r, &fr).map(|(v, t)| {
            let id = format!("e{}", ents.len() + 1);
            ents.push((id.clone(), v));
            (id, t.to_string())
        }));
    }
    let cons = o.props.get("Constraints").map(|c| constraints(fc, o, *c, &ids, &ext, &r.scope)).unwrap_or_default();
    let on_face = o.links("AttachmentSupport").iter().chain(&o.links("Support")).any(|s| s.1.starts_with("Face"));
    let mut p = r.plane_for(&fr, on_face);
    let name = o.label().to_string();
    let id = r.sketch(b, &name, p.take(), ents, cons)?;
    r.feats.last_mut().unwrap().p.insert("_src".into(), json!(o.name));
    Ok(id)
}

/// An edge of the model projected into the sketch, as FreeCAD's external geometry. Lines and circles in the sketch
/// plane come over; their entity type tells the constraints how to name the ends.
fn external(fc: &Fc, obj: &str, sub: &str, r: &Replay, fr: &Frame) -> Option<(Value, &'static str)> {
    let i = sub.rsplit('.').next()?.strip_prefix("Edge")?.parse::<usize>().ok()?.checked_sub(1)?;
    let e = fc.shape(fc.get(obj)?)?.topo().edges.get(i)?.clone();
    let v = r.edge_like(e.mid, e.length)?;
    let name = v["ref"].as_str()?;
    let got = r.st.bodies.iter().flat_map(|b| b.shape.topo().edges.clone()).find(|x| x.name == name)?;
    let flat = |d: Option<DVec3>| d.is_some_and(|d| d.cross(fr.z).length() < 1e-9);
    let t = match e.kind.as_str() {
        // the projection keeps the direction of the rebuilt edge, FreeCAD that of its own
        "line" if got.start.distance(e.start) <= got.start.distance(e.end) => "ref-line",
        "line" => "ref-line-reversed",
        "circle" if flat(e.dir) => "ref-circle",
        // which end FreeCAD calls the start depends on how it turned the arc: only the centre is safe
        "arc" if flat(e.dir) => "ref-arc",
        _ => return None,
    };
    Some((json!({"type": "ref", "ref": v}), t))
}

fn constraints(fc: &Fc, o: &Obj, list: Node, ids: &[(String, String)], ext: &[Option<(String, String)>], scope: &crate::expr::Scope) -> Items {
    let mut out: Items = vec![];
    let mut lost: BTreeMap<String, usize> = BTreeMap::new();
    let mut weights = 0;
    let geo = |g: i64| -> Option<&(String, String)> {
        if g <= -3 {
            ext.get(usize::try_from(-g - 3).ok()?)?.as_ref()
        } else {
            ids.get(usize::try_from(g).ok()?)
        }
    };
    let pt = |g: i64, p: i64| -> Option<String> {
        if g == -1 || g == -2 {
            return (p == 1 || p == 3).then(|| "o".to_string());
        }
        let (id, t) = geo(g)?;
        Some(match (t.as_str(), p) {
            ("point", _) | ("collapsed", 1 | 2) => id.clone(),
            ("ref-line-reversed", 1) => format!("{id}.b"),
            ("ref-line-reversed", 2) => format!("{id}.a"),
            ("ref-circle" | "ref-arc", 1 | 2) => return None,
            (_, 1) => format!("{id}.a"),
            (_, 2) => format!("{id}.b"),
            (_, 3) => format!("{id}.c"),
            _ => return None,
        })
    };
    let cv = |g: i64| -> Option<String> {
        match g {
            -1 => Some("x".into()),
            -2 => Some("y".into()),
            g => geo(g).filter(|x| x.1 != "collapsed").map(|x| x.0.clone()),
        }
    };
    for (i, c) in list.descendants().filter(|c| c.has_tag_name("Constrain")).enumerate() {
        let g = |k: &str| c.attribute(k).and_then(|v| v.parse::<f64>().ok()).unwrap_or(0.0);
        let (f, fp, s, sp, t, tp) = (g("First") as i64, g("FirstPos") as i64, g("Second") as i64, g("SecondPos") as i64, g("Third") as i64, g("ThirdPos") as i64);
        // switched off in FreeCAD: kept, but left out of the solve (decisions/0034)
        let off = c.attribute("IsActive") == Some("0");
        let nm = c.attribute("Name").unwrap_or("");
        let val = |v: f64| -> Value {
            let idx = format!("Constraints[{i}]");
            let named = format!("Constraints.{nm}");
            fc.expr(o, &[&idx, &named], v, scope)
        };
        let some = s > -2000;
        let kind = g("Type") as i64;
        let mut push = |ty: &str, of: Vec<Option<String>>, v: Option<Value>| {
            let Some(of) = of.into_iter().collect::<Option<Vec<_>>>() else {
                // a point or curve this importer does not know, such as an ellipse focus or an edge it could not project
                let on_ext = [f, s, t].iter().any(|g| (-1999..=-3).contains(g));
                *lost.entry(format!("{}{}", kind_name(kind), if on_ext { " on external geometry" } else { "" })).or_insert(0) += 1;
                return;
            };
            let mut x = json!({"type": ty, "of": of});
            if off {
                x["active"] = json!(false);
            }
            if let Some(v) = v {
                x["value"] = v;
                if c.attribute("IsDriving") == Some("0") {
                    x["driven"] = json!(true);
                }
            }
            out.push((format!("c{}", out.len() + 1), x));
        };
        let v = g("Value");
        match g("Type") as i64 {
            1 => push("coincident", vec![pt(f, fp), pt(s, sp)], None),
            2 | 3 => {
                let ty = if g("Type") as i64 == 2 { "horizontal" } else { "vertical" };
                if fp == 0 { push(ty, vec![cv(f)], None) } else { push(ty, vec![pt(f, fp), pt(s, sp)], None) }
            }
            4 => push("parallel", vec![cv(f), cv(s)], None),
            5 | 10 => {
                if fp != 0 && sp != 0 {
                    push("coincident", vec![pt(f, fp), pt(s, sp)], None);
                }
                let round = |g: i64| geo(g).is_some_and(|x| matches!(x.1.as_str(), "arc" | "circle" | "ref-arc" | "ref-circle"));
                let straight = |g: i64| g == -1 || g == -2 || geo(g).is_some_and(|x| x.1 == "line" || x.1.starts_with("ref-line"));
                if kind == 10 && (round(f) && straight(s) || straight(f) && round(s)) {
                    // a line square to a circle runs through its centre
                    let (c, l) = if round(f) { (f, s) } else { (s, f) };
                    push("coincident", vec![pt(c, 3), cv(l)], None);
                } else {
                    push(if kind == 5 { "tangent" } else { "perpendicular" }, vec![cv(f), cv(s)], None);
                }
            }
            6 => {
                if !some { push("distance", vec![cv(f)], Some(val(v))) } else { push("distance", vec![if fp == 0 { cv(f) } else { pt(f, fp) }, if sp == 0 { cv(s) } else { pt(s, sp) }], Some(val(v))) }
            }
            7 | 8 => {
                let ty = if g("Type") as i64 == 7 { "distance_x" } else { "distance_y" };
                if v.abs() < 1e-9 {
                    push(if ty == "distance_x" { "vertical" } else { "horizontal" }, vec![pt(f, fp), if some { pt(s, sp) } else { Some("o".into()) }], None);
                } else if fp == 0 { push(ty, vec![cv(f)], Some(val(v.abs()))) } else if !some { push(ty, vec![Some("o".into()), pt(f, fp)], Some(val(v.abs()))) } else { push(ty, vec![pt(f, fp), pt(s, sp)], Some(val(v.abs()))) }
            }
            9 => {
                let a = val(v.to_degrees());
                let a = if a.is_number() { json!(round(a.as_f64().unwrap().abs())) } else { a };
                push("angle", if some { vec![cv(f), cv(s)] } else { vec![cv(f)] }, Some(a))
            }
            11 => push("radius", vec![cv(f)], Some(val(v))),
            12 => push("equal", vec![cv(f), cv(s)], None),
            13 => push("coincident", vec![pt(f, fp), cv(s)], None),
            14 => {
                if tp == 0 { push("symmetric", vec![pt(f, fp), pt(s, sp), cv(t)], None) } else { push("midpoint", vec![pt(t, tp), pt(f, fp), pt(s, sp)], None) }
            }
            // Block: the whole entity stays where it is (Constraint.h, ConstraintType::Block = 17)
            17 => push("block", vec![cv(f)], None),
            // the inner ties of an ellipse or an arc of one: its axes and foci (Constraint.h, InternalAlignmentType;
            // decisions/0047); a pole of a B-spline is the centre of a construction circle (BSplineControlPoint,
            // decisions/0048); those of hyperbolas, parabolas and the knots of B-splines are not carried over
            15 => match c.attribute("InternalAlignmentType").and_then(|t| t.parse::<i64>().ok()).unwrap_or(0) {
                1 => push("major_axis", vec![cv(f), cv(s)], None),
                2 => push("minor_axis", vec![cv(f), cv(s)], None),
                3 | 4 => push("focus", vec![pt(f, fp), cv(s)], None),
                9 => {
                    let k = c.attribute("InternalAlignmentIndex").and_then(|t| t.parse::<usize>().ok());
                    let pole = cv(s).filter(|_| geo(s).is_some_and(|x| x.1 == "bspline")).zip(k).map(|(e, k)| format!("{e}.p{k}"));
                    push("coincident", vec![pt(f, 3), pole], None)
                }
                _ => *lost.entry(kind_name(kind).to_string()).or_insert(0) += 1,
            },
            // the weight of a pole is the radius of its circle in FreeCAD; here weights are numbers of the spline
            19 => weights += 1,
            18 => push("diameter", vec![cv(f)], Some(val(v))),
            0 => {}
            k => *lost.entry(kind_name(k).to_string()).or_insert(0) += 1,
        }
    }
    fc.lost.borrow_mut().insert(o.label().to_string(), lost);
    if weights > 0 {
        fc.weights.borrow_mut().insert(o.label().to_string(), weights);
    }
    out
}

/// FreeCAD's names for its constraint kinds (Sketcher/App/Constraint.h, enum ConstraintType).
fn kind_name(k: i64) -> &'static str {
    const N: [&str; 20] = ["None", "Coincident", "Horizontal", "Vertical", "Parallel", "Tangent", "Distance", "DistanceX", "DistanceY", "Angle", "Perpendicular", "Radius", "Equal", "PointOnObject", "Symmetric", "InternalAlignment", "SnellsLaw", "Block", "Diameter", "Weight"];
    usize::try_from(k).ok().and_then(|k| N.get(k)).copied().unwrap_or("Unknown")
}

// --- Part Design --------------------------------------------------------------------------------

fn chain(fc: &Fc, l: &[&Obj], r: &mut Replay, b: &mut Build) -> R<()> {
    let mut made: HashMap<String, String> = HashMap::new();
    for o in l {
        if o.ty == "Sketcher::SketchObject" {
            // drawn when a feature needs it; free sketches come at the end
            continue;
        }
        if !o.ty.starts_with("PartDesign::") && o.ty != "Part::Feature" {
            continue;
        }
        if matches!(o.ty.as_str(), "PartDesign::Plane" | "PartDesign::Line" | "PartDesign::Point" | "PartDesign::CoordinateSystem" | "PartDesign::ShapeBinder" | "PartDesign::SubShapeBinder") {
            continue;
        }
        let want = fc.shape(o);
        let (before, nf, nn) = (r.st.clone(), r.feats.len(), r.notes.len());
        let res = design(fc, o, r, b, &made);
        let ok = match (&res, &want) {
            (Ok(_), Some(w)) => r.matches(w),
            (Ok(_), None) => true,
            _ => false,
        };
        if ok {
            if let Ok(id) = res {
                made.insert(o.name.clone(), id);
            }
            continue;
        }
        let why = res.err().unwrap_or_else(|| {
            let v = want.as_ref().map(|w| w.props().volume).unwrap_or(0.0);
            format!("{} did not come out like the original (volume {:.3} mm3, FreeCAD has {v:.3} mm3)", o.ty.trim_start_matches("PartDesign::"), r.volume())
        });
        let w = want.ok_or_else(|| format!("{}: {why}", o.label()))?;
        // back to the state before, keeping sketches that were drawn
        let drawn: Vec<_> = r.feats.drain(nf..).filter(|f| f.ty == "sketch").collect();
        r.st = before;
        r.notes.truncate(nn);
        for f in drawn {
            let mut p = f.p.clone();
            let src = p.remove("_src");
            if r.add(b, "sketch", &f.name, Value::Object(p), f.ents, f.cons).is_ok() {
                if let Some(s) = src {
                    r.feats.last_mut().unwrap().p.insert("_src".into(), s);
                }
            }
        }
        r.replace_all(b, o.label(), &w, &why)?;
    }
    for o in l.iter().filter(|o| o.ty == "Sketcher::SketchObject") {
        let _ = sketch(fc, o, r, b);
    }
    Ok(())
}

fn subs(fc: &Fc, o: &Obj, p: &str, r: &Replay) -> R<Vec<Value>> {
    let l = o.links(p);
    let base = fc.get(&l.first().ok_or("no edges are given")?.0).ok_or("the base feature is missing")?;
    let sh = fc.shape(base).ok_or("the base shape is missing")?;
    let t = sh.topo();
    let mut out = vec![];
    for (_, s) in l {
        let s = s.rsplit('.').next().unwrap_or("").to_string();
        let n = |k: &str| s.strip_prefix(k).and_then(|x| x.parse::<usize>().ok()).map(|x| x - 1);
        if let Some(e) = n("Edge").and_then(|i| t.edges.get(i)) {
            out.push(r.edge_like(e.mid, e.length).ok_or_else(|| format!("{s} was not found in the rebuilt model"))?);
        } else if let Some(f) = n("Face").and_then(|i| t.faces.get(i)) {
            out.push(r.face_like(f.center, f.area).ok_or_else(|| format!("{s} was not found in the rebuilt model"))?);
        }
    }
    if out.is_empty() {
        return Err("no edges or faces are given".into());
    }
    Ok(out)
}

/// FreeCAD's `Offset` of an extrusion up to a face stops short of it when positive; Tenon's `offset` goes past it.
fn up_to_offset(o: &Obj, p: &mut Value) {
    if let Some(x) = o.num("Offset").filter(|x| x.abs() > 1e-12) {
        p["offset"] = json!(round(-x));
    }
}

/// Axis or plane reference of a pattern.
fn direction(fc: &Fc, o: &Obj, p: &str) -> R<(DVec3, DVec3)> {
    let (n, s) = o.links(p).into_iter().next().ok_or_else(|| format!("'{p}' is missing"))?;
    let k = fc.get(&n);
    let full = format!("{n} {s}");
    let x = k.map(|k| k.placement("Placement")).unwrap_or(Xf::IDENTITY);
    let f = x.frame();
    if k.is_some_and(|k| k.ty == "Sketcher::SketchObject") {
        return Ok(match s.as_str() {
            "H_Axis" => (f.o, f.x),
            "V_Axis" => (f.o, f.y),
            "N_Axis" | "" => (f.o, f.z),
            s if s.starts_with("Axis") => return Err("patterns along sketch lines are not supported".into()),
            s => return Err(format!("unknown axis {s}")),
        });
    }
    for (t, d) in [("X_Axis", DVec3::X), ("Y_Axis", DVec3::Y), ("Z_Axis", DVec3::Z), ("XY_Plane", DVec3::Z), ("XZ_Plane", DVec3::Y), ("YZ_Plane", DVec3::X)] {
        if full.contains(t) {
            return Ok((DVec3::ZERO, d));
        }
    }
    let sh = k.and_then(|k| fc.shape(k));
    if let Some(sh) = sh {
        let t = sh.topo();
        if let Some(e) = s.strip_prefix("Edge").and_then(|i| i.parse::<usize>().ok()).and_then(|i| t.edges.get(i - 1).cloned()) {
            return Ok((e.origin.unwrap_or(e.start), e.dir.ok_or("the edge has no direction")?));
        }
        if let Some(f) = s.strip_prefix("Face").and_then(|i| i.parse::<usize>().ok()).and_then(|i| t.faces.get(i - 1).cloned()) {
            return Ok((f.origin.unwrap_or(f.center), f.axis.unwrap_or(f.normal)));
        }
    }
    if k.is_some_and(|k| k.ty == "PartDesign::Plane" || k.ty == "PartDesign::Line") {
        return Ok((f.o, f.z));
    }
    Err(format!("reference {n}.{s} is not supported"))
}

fn design(fc: &Fc, o: &Obj, r: &mut Replay, b: &mut Build, made: &HashMap<String, String>) -> R<String> {
    let ty = o.ty.trim_start_matches("PartDesign::");
    let name = o.label().to_string();
    let sc = r.scope.clone();
    let dim = |p: &str| fc.dim(o, p, &sc);
    let has = !r.st.bodies.is_empty();
    let profile = |r: &mut Replay, b: &mut Build| -> R<(String, Frame)> {
        let n = o.link("Profile").or_else(|| o.link("Sketch")).ok_or("the profile is missing")?;
        let k = fc.get(&n).ok_or("the profile is missing")?;
        if k.ty != "Sketcher::SketchObject" {
            return Err("only sketches are supported as profiles".into());
        }
        Ok((sketch(fc, k, r, b)?, k.placement("Placement").frame()))
    };
    match ty {
        "Pad" | "Pocket" => {
            let (k, fr) = profile(r, b)?;
            let pad = ty == "Pad";
            let two_new = o.props.contains_key("SideType");
            let (side, t) = (o.int("SideType"), o.int("Type"));
            let mid = o.flag("Midplane") || (two_new && side == 2);
            let two = (!two_new && t == 4) || (two_new && side == 1);
            let mut p = json!({"profile": k, "op": if pad { if has { "join" } else { "new" } } else { "cut" }});
            let tp = dim("TaperAngle");
            if tp.as_f64() != Some(0.0) && !tp.is_null() {
                p["taper"] = tp;
            }
            // the pocket goes against the normal, and cuts here find the material themselves: say it explicitly
            let rev = o.flag("Reversed");
            let up = pad != rev;
            // up to a plane, or up to the last face of the solid: a blind extrusion of the length the file implies
            let mut lengths: Vec<f64> = vec![];
            let plane = o.link("UpToFace").and_then(|n| fc.get(&n)).filter(|k| matches!(k.ty.as_str(), "PartDesign::Plane" | "App::Plane"));
            if let (3, Some(k)) = (t, plane) {
                let pl = k.placement("Placement").frame();
                if pl.z.cross(fr.z).length() > 1e-9 {
                    return Err("up to a plane that is not parallel to the sketch is not supported".into());
                }
                lengths.push(((pl.o - fr.o).dot(fr.z) - o.num("Offset").unwrap_or(0.0)).abs());
            } else if t == 1 && pad && !mid && !two {
                let base = base_of(fc, o).and_then(|x| fc.shape(x)).ok_or("the solid to pad up to is missing")?;
                let h: Vec<f64> = base.topo().edges.iter().flat_map(|e| [e.start, e.end]).map(|q| (q - fr.o).dot(fr.z)).collect();
                lengths.push(h.iter().copied().fold(0.0, f64::max));
                lengths.push(-h.iter().copied().fold(0.0, f64::min));
            }
            lengths.retain(|l| *l > 1e-9);
            match (t, mid, two) {
                _ if !lengths.is_empty() => {
                    p["extent"] = json!("blind");
                    p["distance"] = json!(round(lengths[0]));
                }
                (0, false, false) | (4, false, false) => {
                    p["extent"] = json!("blind");
                    p["distance"] = dim("Length");
                }
                (0, true, _) => {
                    p["extent"] = json!("symmetric");
                    p["distance"] = dim("Length");
                }
                (_, _, true) => {
                    p["extent"] = json!("two_sides");
                    p["distance"] = dim("Length");
                    p["distance2"] = dim("Length2");
                }
                (1, ..) if !pad => p["extent"] = json!("through"),
                (3, ..) => {
                    p["extent"] = json!("to");
                    p["to"] = json!(subs(fc, o, "UpToFace", r)?);
                    up_to_offset(o, &mut p);
                }
                // UpToFirst: the same number in Pad and Pocket (decisions/0030)
                (2, false, false) => {
                    p["extent"] = json!("next");
                    // a cut finds the material by itself; a pad going against the normal says so
                    if rev && pad {
                        p["reverse"] = json!(true);
                    }
                    up_to_offset(o, &mut p);
                }
                _ => return Err(format!("{ty} type {t} is not supported")),
            }
            let ext = p["extent"].as_str().unwrap_or("").to_string();
            if matches!(ext.as_str(), "blind" | "two_sides" | "through") {
                // try the direction that matches, both are cheap to test
                let want = fc.shape(o);
                let mut last = String::new();
                let tries: Vec<(bool, Option<f64>)> = if lengths.is_empty() { vec![(false, None), (true, None)] } else { lengths.iter().flat_map(|l| [(false, Some(*l)), (true, Some(*l))]).collect() };
                for (rv, len) in tries {
                    let mut q = p.clone();
                    if rv {
                        q["reverse"] = json!(true);
                    }
                    if let Some(l) = len {
                        q["distance"] = json!(round(l));
                    }
                    let (st, n) = (r.st.clone(), r.feats.len());
                    match r.add(b, "extrude", &name, q, vec![], vec![]) {
                        Ok(id) => {
                            if want.as_ref().is_none_or(|w| r.matches(w)) {
                                return Ok(id);
                            }
                            last = "the direction or extent differs".into();
                        }
                        Err(e) => last = e,
                    }
                    r.st = st;
                    r.feats.truncate(n);
                }
                let _ = (up, fr);
                return Err(last);
            }
            r.add(b, "extrude", &name, p, vec![], vec![])
        }
        "Revolution" | "Groove" => {
            let (k, _) = profile(r, b)?;
            let (c, d) = direction(fc, o, "ReferenceAxis").or_else(|e| Ok::<_, String>((o.vector("Base").ok_or(e.clone())?, o.vector("Axis").ok_or(e)?)))?;
            let ax = [("X", DVec3::X), ("Y", DVec3::Y), ("Z", DVec3::Z)].iter().find(|a| d.distance(a.1) < 1e-9 && c.cross(a.1).length() < 1e-9).map(|a| json!(a.0)).unwrap_or_else(|| json!({"origin": c.to_array().map(round), "dir": d.to_array()}));
            let ang = if o.props.contains_key("Angle") { dim("Angle") } else { json!(360) };
            r.add(b, "revolve", &name, json!({"profile": k, "axis": ax, "angle": ang, "symmetric": o.flag("Midplane"), "reverse": o.flag("Reversed"), "op": if ty == "Groove" { "cut" } else if has { "join" } else { "new" }}), vec![], vec![])
        }
        "Fillet" => {
            let e = if o.flag("UseAllEdges") { json!({"smooth": false}) } else { json!(subs(fc, o, "Base", r)?) };
            r.add(b, "fillet", &name, json!({"edges": e, "r": dim("Radius")}), vec![], vec![])
        }
        "Chamfer" => {
            let e = json!(subs(fc, o, "Base", r)?);
            let mut p = json!({"edges": e, "d": dim("Size")});
            if o.int("ChamferType") == 1 {
                p["d2"] = dim("Size2");
            }
            r.add(b, "chamfer", &name, p, vec![], vec![])
        }
        "Thickness" => {
            let f = subs(fc, o, "Base", r)?;
            r.add(b, "shell", &name, json!({"open": f, "t": dim("Value"), "outside": !o.flag("Reversed")}), vec![], vec![])
        }
        "Mirrored" | "LinearPattern" | "PolarPattern" => {
            let l: Vec<String> = o.links("Originals").iter().filter_map(|x| made.get(&x.0).cloned()).collect();
            if l.is_empty() || l.len() != o.links("Originals").len() {
                return Err("the features to repeat were replaced by geometry".into());
            }
            match ty {
                "Mirrored" => {
                    let (n, s) = o.links("MirrorPlane").into_iter().next().ok_or("the mirror plane is missing")?;
                    let k = fc.get(&n);
                    let f = k.map(|k| k.placement("Placement").frame()).unwrap_or(Frame::XY);
                    // a sketch axis means the plane that contains it and the sketch normal
                    let (c, d) = match s.as_str() {
                        "V_Axis" => (f.o, f.x),
                        "H_Axis" => (f.o, f.y),
                        _ => direction(fc, o, "MirrorPlane")?,
                    };
                    let pl = [("YZ", DVec3::X), ("XZ", DVec3::Y), ("XY", DVec3::Z)].iter().find(|a| d.cross(a.1).length() < 1e-9 && c.dot(a.1).abs() < 1e-9).map(|a| json!(a.0)).unwrap_or_else(|| json!({"origin": c.to_array().map(round), "normal": d.to_array()}));
                    r.add(b, "mirror", &name, json!({"features": l, "plane": pl}), vec![], vec![])
                }
                "LinearPattern" => {
                    let (_, d) = direction(fc, o, "Direction")?;
                    let d = if o.flag("Reversed") { -d } else { d };
                    let n = o.num("Occurrences").unwrap_or(1.0);
                    let sp = if o.int("Mode") == 1 { dim("Offset") } else { json!(round(o.num("Length").unwrap_or(0.0) / (n - 1.0).max(1.0))) };
                    let dir = [("X", DVec3::X), ("Y", DVec3::Y), ("Z", DVec3::Z)].iter().find(|a| d.distance(a.1) < 1e-9).map(|a| json!(a.0)).unwrap_or_else(|| json!(d.to_array()));
                    r.add(b, "pattern_linear", &name, json!({"features": l, "dir": dir, "count": dim("Occurrences"), "spacing": sp}), vec![], vec![])
                }
                _ => {
                    let (c, d) = direction(fc, o, "Axis")?;
                    let d = if o.flag("Reversed") { -d } else { d };
                    let ax = if c.cross(d).length() < 1e-9 && d.distance(DVec3::Z) < 1e-9 { json!("Z") } else { json!({"origin": c.to_array().map(round), "dir": d.to_array()}) };
                    r.add(b, "pattern_circular", &name, json!({"features": l, "axis": ax, "count": dim("Occurrences"), "angle": dim("Angle")}), vec![], vec![])
                }
            }
        }
        "Hole" => {
            let (k, fr) = profile(r, b)?;
            let on = json!({"origin": fr.o.to_array().map(round), "normal": fr.z.to_array(), "x": fr.x.to_array()});
            let mut p = json!({"on": on, "at": k, "d": dim("Diameter")});
            if o.int("DepthType") == 0 {
                p["depth"] = dim("Depth");
                p["tip"] = if o.int("DrillPoint") == 1 { dim("DrillPointAngle") } else { json!(180) };
            }
            match o.int("HoleCutType") {
                0 => {}
                1 => {
                    p["kind"] = json!("counterbore");
                    p["head_d"] = dim("HoleCutDiameter");
                    p["head_depth"] = dim("HoleCutDepth");
                }
                2 => {
                    p["kind"] = json!("countersink");
                    p["head_d"] = dim("HoleCutDiameter");
                    p["head_angle"] = dim("HoleCutCountersinkAngle");
                }
                _ => return Err("this head type is not supported".into()),
            }
            r.add(b, "hole", &name, p, vec![], vec![])
        }
        "AdditiveLoft" | "SubtractiveLoft" => {
            let (k, _) = profile(r, b)?;
            let mut s = vec![k];
            for (n, _) in o.links("Sections") {
                s.push(sketch(fc, fc.get(&n).ok_or("a section is missing")?, r, b)?);
            }
            r.add(b, "loft", &name, json!({"sections": s, "ruled": o.flag("Ruled"), "closed": o.flag("Closed"), "op": if ty.starts_with("Sub") { "cut" } else if has { "join" } else { "new" }}), vec![], vec![])
        }
        "AdditivePipe" | "SubtractivePipe" => {
            let (k, _) = profile(r, b)?;
            let n = o.link("Spine").ok_or("the path is missing")?;
            let s = sketch(fc, fc.get(&n).ok_or("the path is missing")?, r, b)?;
            r.add(b, "sweep", &name, json!({"profile": k, "path": s, "op": if ty.starts_with("Sub") { "cut" } else if has { "join" } else { "new" }}), vec![], vec![])
        }
        t if t.starts_with("Additive") || t.starts_with("Subtractive") => primitive(fc, o, r, b, if t.starts_with("Sub") { "cut" } else if has { "join" } else { "new" }),
        _ => Err(format!("{ty} is not supported yet")),
    }
}

fn primitive(fc: &Fc, o: &Obj, r: &mut Replay, b: &mut Build, op: &str) -> R<String> {
    let x = o.placement("Placement").mul(&o.placement("AttachmentOffset"));
    let f = if o.ty.starts_with("Part::") { o.placement("Placement").frame() } else { x.frame() };
    let sc = r.scope.clone();
    let d = |p: &str| fc.dim(o, p, &sc);
    let dbl = |p: &str| match d(p) {
        Value::Number(n) => json!(round(n.as_f64().unwrap_or(0.0) * 2.0)),
        v => json!(format!("2*({})", v.as_str().unwrap_or("0"))),
    };
    let flat = f.x.distance(DVec3::X) < 1e-9 && f.z.distance(DVec3::Z) < 1e-9;
    let place = |p: &mut Value| {
        if flat {
            p["at"] = json!(f.o.to_array().map(round));
        } else {
            p["plane"] = json!({"origin": f.o.to_array().map(round), "normal": f.z.to_array(), "x": f.x.to_array()});
        }
    };
    let name = o.label().to_string();
    let t = o.ty.rsplit("::").next().unwrap_or("").trim_start_matches("Additive").trim_start_matches("Subtractive").to_string();
    if o.num("Angle").is_some_and(|a| (a - 360.0).abs() > 1e-9) || o.num("Angle3").is_some_and(|a| (a - 360.0).abs() > 1e-9) {
        return Err("partial primitives are not supported".into());
    }
    let (ty, mut p) = match t.as_str() {
        "Box" => ("box", json!({"size": [d("Length"), d("Width"), d("Height")], "centered": false})),
        "Cylinder" => ("cylinder", json!({"d": dbl("Radius"), "h": d("Height")})),
        "Cone" => ("cylinder", json!({"d": dbl("Radius1"), "d2": dbl("Radius2"), "h": d("Height")})),
        "Sphere" => ("sphere", json!({"d": dbl("Radius")})),
        "Torus" => ("torus", json!({"d": dbl("Radius1"), "d2": dbl("Radius2")})),
        _ => return Err(format!("{} is not supported yet", o.ty)),
    };
    if ty == "sphere" {
        p["at"] = json!(f.o.to_array().map(round));
    } else {
        place(&mut p);
    }
    p["op"] = json!(op);
    r.add(b, ty, &name, p, vec![], vec![])
}

// --- Part workbench: a tree of boolean operations ------------------------------------------------

fn part_raw(fc: &Fc, o: &Obj, r: &mut Replay, b: &mut Build) -> R<String> {
    let ids = |r: &Replay| -> Vec<String> { r.st.bodies.iter().map(|b| b.id.clone()).collect() };
    let before = ids(r);
    let fresh = |r: &Replay| r.st.bodies.iter().find(|x| !before.contains(&x.id)).map(|x| x.id.clone()).ok_or_else(|| "no body was made".to_string());
    {
        match o.ty.as_str() {
            "Part::Box" | "Part::Cylinder" | "Part::Sphere" | "Part::Cone" | "Part::Torus" => {
                primitive(fc, o, r, b, "new")?;
                fresh(r)
            }
            "Part::Cut" | "Part::Fuse" | "Part::Common" | "Part::MultiFuse" | "Part::MultiCommon" => {
                let l: Vec<String> = if o.ty.contains("Multi") { o.links("Shapes").into_iter().map(|x| x.0).collect() } else { vec![o.link("Base").ok_or("the base is missing")?, o.link("Tool").ok_or("the tool is missing")?] };
                let mut bodies = vec![];
                for n in &l {
                    bodies.push(part(fc, fc.get(n).ok_or("an operand is missing")?, r, b)?);
                }
                if !o.placement("Placement").is_identity() {
                    return Err("moved boolean results are not supported".into());
                }
                let op = if o.ty.contains("Cut") { "cut" } else if o.ty.contains("Fuse") { "join" } else { "intersect" };
                r.add(b, "combine", o.label(), json!({"target": bodies[0], "tools": bodies[1..], "op": op}), vec![], vec![])?;
                Ok(bodies[0].clone())
            }
            "Part::Extrusion" => {
                let k = fc.get(&o.link("Base").ok_or("the base is missing")?).ok_or("the base is missing")?;
                if k.ty != "Sketcher::SketchObject" {
                    return Err("only sketches can be extruded".into());
                }
                let s = sketch(fc, k, r, b)?;
                let (f, rv) = (o.num("LengthFwd").unwrap_or(0.0), o.num("LengthRev").unwrap_or(0.0));
                let f = if f == 0.0 && rv == 0.0 { o.vector("Dir").map_or(0.0, |d| d.length()) } else { f };
                let n = k.placement("Placement").frame().z;
                let back = (o.int("DirMode") != 2 && o.vector("Dir").is_some_and(|d| d.dot(n) < 0.0)) != o.flag("Reversed");
                let mut p = json!({"profile": s, "op": "new", "distance": round(f)});
                if o.flag("Symmetric") {
                    p["extent"] = json!("symmetric");
                } else if rv != 0.0 {
                    p["extent"] = json!("two_sides");
                    p["distance2"] = json!(round(rv));
                }
                if back {
                    p["reverse"] = json!(true);
                }
                r.add(b, "extrude", o.label(), p, vec![], vec![])?;
                fresh(r)
            }
            "Part::Mirroring" => {
                let x = part(fc, fc.get(&o.link("Source").ok_or("the source is missing")?).ok_or("the source is missing")?, r, b)?;
                let (c, n) = (o.vector("Base").unwrap_or_default(), o.vector("Normal").unwrap_or(DVec3::Z));
                r.add(b, "mirror", o.label(), json!({"bodies": x, "plane": {"origin": c.to_array(), "normal": n.to_array()}, "op": "new"}), vec![], vec![])?;
                let y = r.st.bodies.last().unwrap().id.clone();
                r.add(b, "delete_body", &format!("{} original", o.label()), json!({"bodies": x}), vec![], vec![])?;
                Ok(y)
            }
            t if t.contains("FeaturePython") && o.link("Base").is_some() => {
                // "refine" and similar wrappers change nothing but the face layout
                let x = fc.get(&o.link("Base").unwrap()).ok_or("the base is missing")?;
                match (fc.shape(o), fc.shape(x)) {
                    (Some(a), Some(b2)) if near(a.props().volume, b2.props().volume) => part(fc, x, r, b),
                    _ => Err(format!("{} is not supported yet", o.label())),
                }
            }
            t if t.starts_with("PartDesign::") && t != "PartDesign::Body" && r.st.bodies.is_empty() => {
                let mut l = vec![o];
                while let Some(p) = base_of(fc, l[0]).filter(|p| !l.iter().any(|x| x.name == p.name)) {
                    l.insert(0, p);
                }
                chain(fc, &l, r, b)?;
                fresh(r)
            }
            "PartDesign::Body" => Err("a body inside of a boolean".into()),
            t => Err(format!("{} is not supported yet", t.trim_start_matches("Part::"))),
        }
    }
}

/// Builds an object and returns the body it became.
fn part(fc: &Fc, o: &Obj, r: &mut Replay, b: &mut Build) -> R<String> {
    let (st, n, nn, k) = (r.st.clone(), r.feats.len(), r.notes.len(), r.replaced);
    let res = part_raw(fc, o, r, b);
    let want = fc.shape(o);
    let good = res.as_ref().ok().is_some_and(|id| want.as_ref().is_none_or(|w| r.st.body(id).is_ok_and(|i| near(r.st.bodies[i].shape.props().volume, w.props().volume))));
    if good {
        return res;
    }
    // only this branch of the tree falls back to geometry
    let why = res.err().unwrap_or_else(|| "the rebuilt solid differs".into());
    let w = want.filter(|w| w.solid_count() > 0).ok_or(format!("{}: {why}", o.label()))?;
    r.st = st;
    r.feats.truncate(n);
    r.notes.truncate(nn);
    // steps of this branch that fell back themselves are gone with it
    r.replaced = k;
    let before: Vec<String> = r.st.bodies.iter().map(|x| x.id.clone()).collect();
    let h = b.s.add_blob(w.to_brep()?);
    r.blob(&h, b);
    r.add(b, "import", o.label(), json!({"blob": h, "source": why, "op": "new"}), vec![], vec![])?;
    r.replaced += 1;
    r.notes.push(format!("{}: {why}; its exact geometry was taken instead", o.label()));
    let made = r.st.bodies.iter().find(|x| !before.contains(&x.id)).map(|x| x.id.clone());
    made.ok_or_else(|| format!("{}: its stored shape did not become a body", o.label()))
}
