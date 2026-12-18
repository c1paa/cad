//! Tools as an agent uses them.
use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::Arc;
use tenon_core::engine::Engine;
use tenon_core::tools::{all, call, schema, Session};

pub struct A {
    pub e: Arc<Engine>,
    pub s: Arc<Session>,
    pub dir: PathBuf,
}
impl A {
    pub fn new(name: &str) -> A {
        let dir = std::env::temp_dir().join(format!("tenon-test-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        A { e: Engine::new(dir.join("home")), s: Session::new("tester"), dir }
    }
    pub fn other(&self, n: &str) -> A {
        A { e: self.e.clone(), s: Session::new(n), dir: self.dir.clone() }
    }
    pub fn t(&self, n: &str, a: Value) -> Result<Value, String> {
        call(&self.e, &self.s, n, &a).map(|r| r.value)
    }
    pub fn ok(&self, n: &str, a: Value) -> Value {
        self.t(n, a.clone()).unwrap_or_else(|e| panic!("{n} {a}: {e}"))
    }
    pub fn err(&self, n: &str, a: Value) -> String {
        self.t(n, a).expect_err(n)
    }
}
fn near(a: &Value, b: f64) {
    let a = a.as_f64().unwrap_or_else(|| panic!("{a} is not a number"));
    assert!((a - b).abs() < 1e-3 * b.abs().max(1.0), "{a} is not {b}");
}

#[test]
fn schemas_are_valid() {
    let mut size = 0;
    for t in all() {
        let s = schema(t);
        size += s.to_string().len() + t.doc.len();
        for r in t.required {
            assert!(s["properties"][*r].is_object(), "{} {r}", t.name);
        }
        for (k, v) in s["properties"].as_object().unwrap() {
            assert!(v["description"].is_string(), "{}.{k} has no description", t.name);
        }
    }
    println!("{} tools, {size} characters", all().len());
}

#[test]
fn export_refuses_incomplete_solid_but_saves_editable_history() {
    let a = A::new("export-incomplete");
    let d = a.ok("doc_new", json!({"name": "Pocket test"}));
    let d = &d["doc"];
    a.ok("params_set", json!({"set": {"depth": 3}}));
    let base = a.ok("feature_add", json!({"type": "box", "params": {"size": [70, 40, 18]}}));
    let sketch = a.ok("sketch", json!({"name": "Pocket", "plane": format!("{}.top", base["id"].as_str().unwrap()), "shapes": [{"type": "circle", "center": [0, 0], "d": 20}]}));
    a.ok("feature_add", json!({"name": "Bore", "type": "extrude", "params": {"op": "cut", "profile": sketch["id"], "distance": "depth"}}));
    let step = a.dir.join("healthy.step");
    let r = a.ok("export_file", json!({"path": step}));
    assert_eq!(r["bodies"], 1, "{r}");
    let old = std::fs::read(&step).unwrap();
    let captured = a.e.doc(d.as_str().unwrap()).unwrap().snap();

    let r = a.ok("params_set", json!({"set": {"depth": 0}}));
    assert_eq!(r["features_with_errors"].as_array().unwrap().len(), 1, "{r}");
    let e = a.err("export_file", json!({"path": step}));
    assert!(e.contains("incomplete geometry") && e.contains("Bore") && e.contains("distance is zero"), "{e}");
    assert_eq!(std::fs::read(&step).unwrap(), old);
    // The guard follows the exact snapshot passed to the writer, never later live state.
    let captured_file = a.dir.join("captured.step");
    tenon_core::export::export(&captured, "root", &captured_file, &json!({})).unwrap();
    let r = a.ok("import_file", json!({"path": captured_file, "new_doc": true}));
    near(&r["components"][0]["volume"], 50_400.0 - 300.0 * std::f64::consts::PI);
    let absent = a.dir.join("not-created");
    for ext in ["step", "stl", "3mf"] {
        let path = absent.join(format!("pocket.{ext}"));
        let e = a.err("export_file", json!({"doc": d, "path": path}));
        assert!(e.contains("incomplete geometry"), "{e}");
        assert!(!path.exists());
    }
    assert!(!absent.exists());
    // An explicitly requested outline can be exported while its unrelated solid operation is broken.
    a.ok("export_file", json!({"doc": d, "path": a.dir.join("pocket-outline.dxf"), "sketch": sketch["id"]}));

    let native = a.dir.join("broken-pocket.tenon");
    a.ok("doc_save", json!({"doc": d, "path": native}));
    a.ok("doc_close", json!({"doc": d}));
    let reopened = a.ok("doc_open", json!({"path": native}));
    assert_eq!(&reopened["doc"], d);
    assert_eq!(reopened["components"][0]["errors_in"].as_array().unwrap().len(), 1, "{reopened}");
    near(&reopened["components"][0]["bodies"][0]["volume"], 50_400.0);
    a.ok("params_set", json!({"set": {"depth": 3}}));
    a.ok("export_file", json!({"path": step}));
    let r = a.ok("import_file", json!({"path": step, "new_doc": true}));
    near(&r["components"][0]["volume"], 50_400.0 - 300.0 * std::f64::consts::PI);
}

#[test]
fn export_checks_only_the_requested_visible_subassembly() {
    let a = A::new("export-scope");
    a.ok("doc_new", json!({"name": "Test assembly"}));
    a.ok("component_add", json!({"name": "Good"}));
    a.ok("feature_add", json!({"component": "Good", "type": "box", "params": {"size": [11, 12, 13]}}));
    // A warning-only feature is still exportable.
    let r = a.ok("feature_add", json!({"component": "Good", "type": "box", "params": {"at": [50, 0, 0], "size": [1, 2, 3], "op": "join"}}));
    assert_eq!(r["bodies"].as_array().unwrap().len(), 2);
    assert_eq!(r["state"], "warning", "{r}");
    let bad = a.ok("component_add", json!({"name": "Bad"}));
    // A visible failed child can have zero bodies, but must still block the whole assembly export.
    a.ok("feature_add", json!({"component": "Bad", "type": "box", "name": "Broken solid", "force": true, "params": {"size": [10, 10, "missing_height"]}}));
    let entire = a.dir.join("assembly.step");
    let e = a.err("export_file", json!({"path": entire}));
    assert!(e.contains("Bad") && e.contains("Broken solid"), "{e}");
    assert!(!entire.exists());
    let r = a.ok("export_file", json!({"component": "Good", "path": a.dir.join("good.step")}));
    assert_eq!(r["bodies"], 2, "{r}");
    a.ok("instance_edit", json!({"instance": bad["instance"], "hidden": true}));
    let r = a.ok("export_file", json!({"path": entire}));
    assert_eq!(r["bodies"], 2, "{r}");
}

fn intersect_stock(a: &A) -> (String, String) {
    let doc = a.ok("doc_new", json!({"name": "Stock"}))["doc"].as_str().unwrap().to_string();
    let f = a.ok("feature_add", json!({"type": "box", "params": {"size": [10, 10, 10]}}));
    (doc, format!("{}.top", f["id"].as_str().unwrap()))
}

#[test]
fn extrude_intersect_requires_real_common_volume() {
    let a = A::new("intersection-overlap");
    let (doc, face) = intersect_stock(&a);
    let events = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let seen = events.clone();
    a.e.listen(move |e| {
        if matches!(e, tenon_core::engine::Event::Ops(..)) {
            seen.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        }
    });
    let args = |start, distance| json!({"type": "extrude", "params": {"profile": face, "op": "intersect", "start": start, "distance": distance}});
    for start in [0, 3] {
        let e = a.err("feature_add", args(start, 5));
        assert!(e.contains("does not overlap a target solid"), "{e}");
        let v = a.ok("doc_overview", json!({}));
        assert_eq!(v["components"][0]["features"], 1, "{v}");
        near(&v["components"][0]["bodies"][0]["volume"], 1000.0);
    }
    assert_eq!(events.load(std::sync::atomic::Ordering::SeqCst), 0);
    assert_eq!(a.e.undo_depth(&a.e.doc(&doc).unwrap(), "tester"), 1);

    let e = a.ok("feature_add", args(0, -5));
    let f = &e["id"];
    near(&e["bodies"][0]["volume"], 500.0);
    let before = events.load(std::sync::atomic::Ordering::SeqCst);
    let e = a.err("feature_edit", json!({"feature": f, "params": {"distance": 8}}));
    assert!(e.contains("does not overlap a target solid"), "{e}");
    assert_eq!(events.load(std::sync::atomic::Ordering::SeqCst), before);
    let v = a.ok("doc_overview", json!({"full": true}));
    near(&v["components"][0]["bodies"][0]["volume"], 500.0);
    assert_eq!(v["components"][0]["features"][1]["params"]["distance"], -5, "{v}");
    a.ok("export_file", json!({"path": a.dir.join("intersection.step")}));
    let u = a.ok("undo", json!({}));
    assert_eq!(u["undone"], json!(["add extrude"]));
    let v = a.ok("doc_overview", json!({}));
    near(&v["components"][0]["bodies"][0]["volume"], 1000.0);

    let r = a.ok("feature_add", json!({"type": "extrude", "params": {"profile": face, "op": "cut", "distance": 3}}));
    near(&r["bodies"][0]["volume"], 700.0);
    a.ok("undo", json!({}));
    let r = a.ok("feature_add", json!({"type": "extrude", "params": {"profile": face, "op": "join", "distance": 3}}));
    near(&r["bodies"][0]["volume"], 1300.0);
}

#[test]
fn guarded_extrude_intersection_reports_upstream_loss_but_legacy_reopens() {
    let a = A::new("intersection-history");
    let (doc, face) = intersect_stock(&a);
    a.ok("params_set", json!({"set": {"lift": 0}}));
    let r = a.ok("feature_add", json!({"type": "extrude", "name": "Solid overlap", "params": {"profile": face, "op": "intersect", "distance": -5, "start": "lift"}}));
    let id = r["id"].as_str().unwrap();
    let change = a.ok("params_set", json!({"set": {"lift": 10}}));
    assert_eq!(change["features_with_errors"][0]["feature"], id, "{change}");
    let v = a.ok("doc_overview", json!({"full": true}));
    let c = &v["components"][0];
    assert_eq!(c["features"][1]["state"], "error", "{v}");
    assert_eq!(c["features"][1]["params"]["require_overlap"], true, "{v}");
    near(&c["bodies"][0]["volume"], 1000.0);
    let path = a.dir.join("no-stale-stock.step");
    let e = a.err("export_file", json!({"path": path}));
    assert!(e.contains("Solid overlap") && e.contains("incomplete geometry") && !path.exists(), "{e}");
    a.ok("params_set", json!({"set": {"lift": 0}}));
    let v = a.ok("doc_overview", json!({"full": true}));
    near(&v["components"][0]["bodies"][0]["volume"], 500.0);
    a.ok("export_file", json!({"path": path}));

    // Emulate a file written before the new guard, not a way to create an unsafe new intersection.
    let model = a.e.doc(&doc).unwrap();
    a.e.edit(&model, "stage old-format history", "fixture", |_, _| {
        Ok((vec![(id.into(), "p.require_overlap".into(), Value::Null)], ()))
    }).unwrap();
    a.ok("params_set", json!({"set": {"lift": 10}}));
    let legacy = a.dir.join("legacy.tenon");
    a.ok("doc_save", json!({"path": legacy}));
    a.ok("doc_close", json!({}));
    let opened = a.ok("doc_open", json!({"path": legacy}));
    let c = &opened["components"][0];
    assert!(c["errors_in"].is_null() && c["bodies"].as_array().unwrap().is_empty(), "{opened}");
    let ov = a.ok("doc_overview", json!({"full": true}));
    assert_eq!(ov["components"][0]["features"][1]["state"], "warning");
    assert!(ov["components"][0]["features"][1]["params"].get("require_overlap").is_none());
    // If the user now deliberately edits this old operation, the proposed result is checked.
    let e = a.err("feature_edit", json!({"feature": id, "params": {"distance": -4}}));
    assert!(e.contains("does not overlap"), "{e}");
    a.ok("feature_edit", json!({"feature": id, "params": {"start": 0}}));
    let v = a.ok("doc_overview", json!({"full": true}));
    assert_eq!(v["components"][0]["features"][1]["params"]["require_overlap"], true);
    near(&v["components"][0]["bodies"][0]["volume"], 500.0);
}

#[test]
fn bracket_from_start_to_files() {
    let a = A::new("bracket");
    a.ok("doc_new", json!({"name": "Bracket"}));
    a.ok("params_set", json!({"set": {"width": 60, "thick": "5 mm", "hole": "width/10"}}));
    let r = a.ok("sketch", json!({"plane": "XY", "name": "Base", "shapes": [{"type": "rect", "center": [0, 0], "w": "width", "h": 40, "r": 4}, {"type": "circle", "center": [0, 0], "d": "hole"}]}));
    assert_eq!(r["fully_defined"], true, "{r}");
    assert_eq!(r["regions"].as_array().unwrap().len(), 2);
    let r = a.ok("feature_add", json!({"type": "extrude", "params": {"profile": "Base", "distance": "thick"}, "name": "Plate"}));
    let plate = r["id"].as_str().unwrap().to_string();
    let v0 = r["bodies"][0]["volume"].as_f64().unwrap();
    assert!(r["new_faces"].as_array().unwrap().iter().any(|f| f["ref"] == format!("{plate}.end")));
    // a failing feature leaves no trace and says why
    let e = a.err("feature_add", json!({"type": "fillet", "params": {"edges": format!("{plate}.end"), "r": 50}}));
    assert!(e.contains("not added") && e.contains("radius"), "{e}");
    let o = a.ok("doc_overview", json!({}));
    assert_eq!(o["components"][0]["features"], 2);
    a.ok("feature_add", json!({"type": "fillet", "params": {"edges": {"of": format!("{plate}.end")}, "r": 1}}));
    // names become ids, so a rename does no harm
    a.ok("feature_edit", json!({"feature": "Base", "name": "Outline"}));
    a.ok("params_set", json!({"set": {"width": 90}}));
    let m = a.ok("measure", json!({}));
    near(&m["size"][0], 90.0);
    assert!(a.err("params_set", json!({"set": {"hole": null}})).contains("used by"));
    let e = a.err("feature_add", json!({"type": "extrude", "params": {"profile": "Outline", "depth": 3}}));
    assert!(e.contains("no parameter 'depth'") && e.contains("distance"), "{e}");
    a.ok("undo", json!({}));
    near(&a.ok("measure", json!({}))["size"][0], 60.0);
    assert!(v0 > 0.0);
    // find, look, export
    let f = a.ok("find_geometry", json!({"query": {"faces": {"type": "cylinder", "hole": true}}}));
    assert_eq!(f["count"], 1);
    near(&f["found"][0]["radius"], 3.0);
    let r = call(&a.e, &a.s, "render", &json!({"views": ["iso", "top"], "labels": "faces"})).unwrap();
    assert!(r.images[0].starts_with(b"\x89PNG") && r.value["legend"][0]["labels"].as_array().unwrap().len() > 3);
    for x in ["step", "stl", "3mf", "obj", "glb", "brep", "igs", "svg", "pdf", "dxf"] {
        let p = a.dir.join(format!("out.{x}"));
        let r = a.ok("export_file", json!({"path": p}));
        assert!(std::fs::metadata(&p).unwrap().len() > 400, "{x} {r}");
    }
    a.ok("export_file", json!({"path": a.dir.join("cut.dxf"), "face": format!("{plate}.end")}));
    // the STEP file holds the same solid
    let c = a.ok("compare", json!({"a": {}, "b": {"file": a.dir.join("out.step")}}));
    assert_eq!(c["same"], true, "{c}");
    // and comes back, as do meshes
    for x in ["step", "brep", "stl", "3mf", "obj"] {
        let r = a.ok("import_file", json!({"path": a.dir.join(format!("out.{x}")), "new_doc": true}));
        let v = r["components"][0]["volume"].as_f64().unwrap();
        let want = m["volume_mm3"].as_f64().unwrap();
        assert!(v > 0.0 && v < want, "{x}: {r}");
        a.ok("doc_close", json!({}));
    }
}

#[test]
fn document_units_change_only_the_window() {
    let a = A::new("units");
    a.ok("doc_new", json!({"name": "Units"}));
    let u = a.ok("doc_units", json!({}));
    assert_eq!((u["length"].as_str(), u["angle"].as_str(), u["decimals"].as_u64()), (Some("mm"), Some("deg"), Some(2)), "{u}");
    let u = a.ok("doc_units", json!({"length": "in", "angle": "rad", "decimals": 3}));
    assert_eq!((u["length"].as_str(), u["angle"].as_str(), u["decimals"].as_u64()), (Some("in"), Some("rad"), Some(3)), "{u}");
    assert_eq!(a.ok("doc_overview", json!({}))["units"]["length"], "in");
    assert!(a.err("doc_units", json!({"length": "yd"})).contains("use one of mm, cm, m, in, ft"));
    assert!(a.err("doc_units", json!({"decimals": 9})).contains("0 to 6"));
    // tools still read bare numbers as millimetres
    a.ok("feature_add", json!({"type": "box", "params": {"size": [10, 10, 10]}}));
    let m = a.ok("measure", json!({}));
    near(&m["size"][0], 10.0);
    a.ok("undo", json!({"steps": 2}));
    assert_eq!(a.ok("doc_units", json!({}))["length"], "mm");
}

#[test]
fn assembly_with_joints() {
    let a = A::new("asm");
    a.ok("doc_new", json!({"name": "Hinge"}));
    let b = a.ok("component_add", json!({"name": "Base", "material": "steel"}));
    a.ok("feature_add", json!({"component": "Base", "type": "box", "params": {"size": [60, 40, 10]}}));
    a.ok("feature_add", json!({"component": "Base", "type": "hole", "params": {"on": {"faces": {"normal": "Z"}}, "at": [[20, 0]], "screw": "M6"}}));
    a.ok("instance_edit", json!({"instance": b["instance"], "fixed": true}));
    a.ok("component_add", json!({"name": "Arm", "material": "PLA"}));
    a.ok("feature_add", json!({"component": "Arm", "type": "box", "params": {"size": [50, 12, 5], "at": [20, 0, 0]}}));
    a.ok("feature_add", json!({"component": "Arm", "type": "hole", "params": {"on": {"faces": {"normal": "Z"}}, "at": [[0, 0]], "screw": "M6"}}));
    let hole = |c: &str, side: &str| json!({"edges": {"type": "circle", (side): "Z"}, "_": c}).as_object().map(|m| json!({"edges": m["edges"]})).unwrap();
    // bottom edge of the arm hole on the top edge of the base hole
    let j = a.ok("joint_add", json!({"type": "revolute", "a": {"on": "Base", "ref": hole("Base", "max")}, "b": {"on": "Arm", "ref": hole("Arm", "min")}, "rot": 30, "limits": {"rot": [0, 90]}}));
    let arm = j["instances"].as_array().unwrap().iter().find(|i| i["name"] == "Arm").unwrap().clone();
    near(&arm["at"][0], 20.0);
    near(&arm["at"][2], 10.0);
    let r = a.ok("joint_edit", json!({"joint": j["id"], "rot": 200}));
    let arm2 = r["instances"].as_array().unwrap().iter().find(|i| i["name"] == "Arm").unwrap().clone();
    assert!(arm2["rot"] != arm["rot"], "limit 90: {arm2}");
    a.ok("joint_edit", json!({"joint": j["id"], "rot": 0}));
    // standard parts are shared
    let s1 = a.ok("component_add", json!({"plugin": "screw", "args": {"size": "M6", "length": 25}, "material": "steel"}));
    let s2 = a.ok("component_add", json!({"plugin": "screw", "args": {"size": "M6", "length": 25}}));
    assert_eq!(s1["component"], s2["component"]);
    a.ok("instance_edit", json!({"instance": s2["instance"], "delete": true}));
    a.ok("joint_add", json!({"a": {"on": "Arm", "ref": hole("Arm", "max")}, "b": {"on": s1["instance"], "ref": "origin"}, "flip": true}));
    let k = a.ok("check", json!({}));
    assert_eq!(k["ok"], true, "{k}");
    // push the arm into the base and see it reported
    a.ok("joint_edit", json!({"joint": j["id"], "offset": -2}));
    let k = a.ok("check", json!({}));
    assert!(k["interferences"].as_array().unwrap().iter().any(|i| i["a"] == "Base" && i["b"] == "Arm" || i["a"] == "Arm" && i["b"] == "Base"), "{k}");
    let b = a.ok("bom", json!({}));
    assert_eq!(b["parts"].as_array().unwrap().len(), 3);
    assert!(b["total_mass_g"].as_f64().unwrap() > 150.0);
    a.ok("export_file", json!({"path": a.dir.join("asm.step")}));
    let i = a.ok("import_file", json!({"path": a.dir.join("asm.step"), "new_doc": true}));
    assert_eq!(i["imported"], 3, "{i}");
}

#[test]
fn four_bar_linkage_closes() {
    let a = A::new("fourbar");
    a.ok("doc_new", json!({"name": "Linkage"}));
    let bar = |n: &str, l: f64| {
        a.ok("component_add", json!({"name": n}));
        a.ok("sketch", json!({"component": n, "shapes": [{"type": "slot", "a": [0, 0], "b": [l, 0], "w": 8}, {"type": "circle", "center": [0, 0], "d": 3}, {"type": "circle", "center": [l, 0], "d": 3}], "name": "s"}));
        a.ok("feature_add", json!({"component": n, "type": "extrude", "params": {"profile": "s", "distance": 2}}));
    };
    bar("ground", 100.0);
    bar("crank", 30.0);
    bar("rod", 90.0);
    bar("rocker", 60.0);
    a.ok("instance_edit", json!({"instance": "ground", "fixed": true}));
    let pin = |l: f64, top: bool| json!([l, 0, if top { 2 } else { 0 }]);
    let j = |x: &str, px: Value, y: &str, py: Value, rot: f64| a.ok("joint_add", json!({"type": "revolute", "a": {"on": x, "ref": px}, "b": {"on": y, "ref": py}, "flip": true, "rot": rot}));
    let j1 = j("ground", pin(0., true), "crank", pin(0., false), 60.0);
    j("crank", pin(30., true), "rod", pin(0., false), -50.0);
    j("ground", pin(100., true), "rocker", pin(0., false), 100.0);
    let last = a.ok("joint_add", json!({"type": "cylindrical", "a": {"on": "rod", "ref": pin(90., true)}, "b": {"on": "rocker", "ref": pin(60., false)}, "flip": true}));
    assert!(last["problem"].is_null(), "{last}");
    for rot in [90.0, 150.0, 220.0, 300.0] {
        let r = a.ok("joint_edit", json!({"joint": j1["id"], "rot": rot}));
        assert!(r["problem"].is_null(), "{rot}: {r}");
        let k = a.ok("check", json!({"interference": false}));
        assert_eq!(k["ok"], true, "{rot}: {k}");
        let g = |n: &str| r["instances"].as_array().unwrap().iter().find(|i| i["name"] == n).unwrap()["at"].clone();
        let c = g("rod");
        let (x, y) = (c[0].as_f64().unwrap(), c[1].as_f64().unwrap());
        assert!((x.hypot(y) - 30.0).abs() < 1e-2 && (y.atan2(x).to_degrees().rem_euclid(360.0) - rot).abs() < 0.1, "crank pin {c} at {rot}");
    }
}

#[test]
fn agents_in_parallel() {
    let a = A::new("parallel");
    a.ok("doc_new", json!({"name": "Team"}));
    a.ok("params_set", json!({"set": {"w": 30}}));
    let t = std::time::Instant::now();
    std::thread::scope(|s| {
        for k in 0..4 {
            let b = a.other(&format!("agent{k}"));
            s.spawn(move || {
                let n = format!("Part {k}");
                b.ok("component_add", json!({"name": n, "at": [k * 50, 0, 0]}));
                b.ok("component_claim", json!({"component": n, "note": "modelling"}));
                let r = b.ok("batch", json!({"steps": [
                    {"tool": "sketch", "as": "s", "args": {"component": n, "shapes": [{"type": "rect", "center": [0, 0], "w": "w", "h": 20 + k}]}},
                    {"tool": "feature_add", "as": "e", "args": {"component": n, "type": "extrude", "params": {"profile": "{s.id}", "distance": 10}}},
                    {"tool": "feature_add", "args": {"component": n, "type": "fillet", "params": {"edges": "{e.id}.end", "r": 2}}},
                    {"tool": "feature_add", "args": {"component": n, "type": "shell", "params": {"open": "{e.id}.start", "t": 1.5}}},
                ]}));
                assert_eq!(r["ok"], true, "{r}");
            });
        }
    });
    println!("four agents: {:?}", t.elapsed());
    let o = a.ok("doc_overview", json!({"full": true}));
    assert_eq!(o["components"].as_array().unwrap().len(), 5);
    assert_eq!(a.ok("check", json!({}))["problems"], json!([]));
    // claims hold
    assert!(a.err("feature_add", json!({"component": "Part 1", "type": "box", "params": {"size": [1, 1, 1]}})).contains("claimed by 'agent1'"));
    // undo is personal
    let b = a.other("agent2");
    b.ok("undo", json!({}));
    let o = a.ok("doc_overview", json!({}));
    let n = |p: &str| o["components"].as_array().unwrap().iter().find(|c| c["name"] == p).unwrap()["features"].clone();
    assert_eq!((n("Part 1"), n("Part 2"), n("Part 3")), (json!(4), json!(3), json!(4)));
}

#[test]
fn files_branches_versions() {
    let a = A::new("files");
    let p = a.dir.join("one.tenon");
    a.ok("doc_new", json!({"name": "One", "path": p}));
    a.ok("feature_add", json!({"type": "box", "params": {"size": [10, 10, 10]}, "name": "Cube"}));
    a.ok("version", json!({"action": "save", "name": "v1"}));
    a.ok("doc_save", json!({}));
    // somebody else edits a copy on another computer
    let q = a.dir.join("copy.tenon");
    std::fs::copy(&p, &q).unwrap();
    let b = A::new("files2");
    b.ok("doc_open", json!({"path": q}));
    b.ok("feature_add", json!({"type": "hole", "params": {"on": {"faces": {"normal": "Z"}}, "at": [[0, 0]], "d": 4}}));
    b.ok("doc_save", json!({}));
    a.ok("feature_edit", json!({"feature": "Cube", "params": {"size": [20, 10, 10]}}));
    let r = a.ok("doc_merge", json!({"path": q}));
    assert!(r["changes_taken"].as_u64().unwrap() > 5 && r["features_with_errors"] == json!([]), "{r}");
    near(&a.ok("measure", json!({}))["volume_mm3"], 2000.0 - std::f64::consts::PI * 40.0);
    a.ok("version", json!({"action": "restore", "name": "v1"}));
    near(&a.ok("measure", json!({}))["volume_mm3"], 1000.0);
    a.ok("undo", json!({}));
    near(&a.ok("measure", json!({}))["volume_mm3"], 2000.0 - std::f64::consts::PI * 40.0);
    // reopening gives the same model
    a.ok("doc_close", json!({}));
    a.ok("doc_open", json!({"path": p}));
    near(&a.ok("measure", json!({}))["volume_mm3"], 2000.0 - std::f64::consts::PI * 40.0);
    // and its parts can be used elsewhere
    a.ok("doc_new", json!({"name": "Two"}));
    let r = a.ok("import_file", json!({"path": p}));
    assert_eq!(r["imported"], 1, "the root becomes one component: {r}");
    near(&a.ok("measure", json!({}))["volume_mm3"], 2000.0 - std::f64::consts::PI * 40.0);
}

#[test]
fn dragging_is_one_undo_step() {
    let a = A::new("drag");
    a.ok("doc_new", json!({"name": "D"}));
    let i = a.ok("component_add", json!({"name": "P"}))["instance"].clone();
    for x in 1..20 {
        a.ok("instance_edit", json!({"instance": i, "label": "Move: P", "at": [x, 0, 0], "rot": [0, 0, 0]}));
    }
    let at = || a.ok("doc_overview", json!({}))["components"].as_array().unwrap().iter().find(|c| c["id"] == "root").unwrap()["instances"][0]["at"].clone();
    near(&at()[0], 19.0);
    a.ok("undo", json!({}));
    near(&at()[0], 0.0);
    a.ok("undo", json!({"redo": true}));
    near(&at()[0], 19.0);
}

#[test]
fn scripts_and_plugins() {
    let a = A::new("script");
    a.ok("doc_new", json!({"name": "S"}));
    let r = a.ok("script", json!({"code": "let v = 0; for (let i = 0; i < 3; i++) { const b = tenon.feature_add({type: 'box', params: {size: [10, 10, 5 + i], at: [i * 20, 0, 0], op: 'new'}}); v += b.bodies.length; } console.log('made', v); return tenon.measure({}).volume_mm3;"}));
    near(&r["result"], 1800.0);
    assert_eq!(r["log"][0], "made 6");
    let e = a.err("script", json!({"code": "tenon.feature_add({type: 'nope', params: {}})"}));
    assert!(e.contains("unknown feature type 'nope'"), "{e}");
    let src = "feature({ name: 'plate_with_holes', label: 'Plate', doc: 'test', params: { n: {type: 'int', default: 3, doc: 'holes'}, w: {type: 'length', default: 50, doc: 'width'} }, build(c, p) { const b = c.box({size: [p.w, 20, 4]}); for (let i = 0; i < p.n; i++) c.hole({on: b + '.top', at: [[(i + 0.5 - p.n / 2) * p.w / p.n, 0]], d: 5}); c.body('Plate'); } });";
    let r = a.ok("plugin_save", json!({"source": src}));
    assert_eq!(r["tested"][0]["bodies"][0]["valid"], true, "{r}");
    a.ok("doc_new", json!({"name": "T"}));
    a.ok("params_set", json!({"set": {"holes": 4}}));
    let r = a.ok("feature_add", json!({"type": "custom", "params": {"plugin": "plate_with_holes", "args": {"n": "holes", "w": "2 in"}}}));
    near(&r["bodies"][0]["volume"], 50.8 * 80.0 - 4.0 * std::f64::consts::PI * 25.0);
    assert!(a.err("plugin_save", json!({"source": "feature({name: 'bad', params: {}, build(c) { c.box({}) }})"})).contains("size"));
    assert!(a.err("feature_add", json!({"type": "custom", "params": {"plugin": "plate_with_holes", "args": {"holes": 2}}})).contains("no argument 'holes'"));
}

#[test]
fn sketch_editing() {
    let a = A::new("sketchedit");
    a.ok("doc_new", json!({"name": "S"}));
    let r = a.ok("sketch", json!({"name": "S", "shapes": [{"type": "polyline", "closed": true, "pts": [[0, 0], [40, 0], [40, 20], [0, 20]]}]}));
    assert_eq!(r["dof"], 4, "{r}");
    let e: Vec<String> = r["entities"][0]["ids"].as_array().unwrap().iter().map(|x| x.as_str().unwrap().into()).collect();
    let r = a.ok("sketch_edit", json!({"sketch": "S", "constrain": [{"type": "coincident", "of": [format!("{}.a", e[0]), "o"]}, {"type": "distance", "of": [e[0]], "value": 50}, {"type": "distance", "of": [e[1]], "value": 25}]}));
    assert_eq!(r["fully_defined"], true, "{r}");
    near(&r["regions"][0]["area"], 1250.0);
    let er = a.err("sketch_edit", json!({"sketch": "S", "constrain": [{"type": "distance", "of": [e[2]], "value": 60}]}));
    assert!(er.contains("conflict"), "{er}");
    let dim = r["constraints"][1].as_str().unwrap().to_string();
    let r = a.ok("sketch_edit", json!({"sketch": "S", "set": {(dim): {"value": 80}}, "fillet": [{"lines": [e[0], e[1]], "r": 5}]}));
    near(&r["regions"][0]["area"], 2000.0 - (25.0 - std::f64::consts::PI * 25.0 / 4.0));
    // projection of model edges into a sketch on a face
    a.ok("feature_add", json!({"type": "extrude", "name": "B", "params": {"profile": "S", "distance": 10}}));
    let top = a.ok("find_geometry", json!({"query": {"faces": {"normal": "Z"}}}))["found"][0]["ref"].clone();
    let ed = a.ok("find_geometry", json!({"query": {"edges": {"of": top, "type": "arc"}}}))["found"][0]["ref"].clone();
    let r = a.ok("sketch", json!({"plane": top, "name": "T", "shapes": [{"type": "ref", "ref": ed}, {"type": "circle", "center": [20, 10], "r": 2, "dims": false}]}));
    let (p, c) = (r["entities"][0]["ids"][0].clone(), r["entities"][1]["ids"][0].clone());
    let r = a.ok("sketch_edit", json!({"sketch": "T", "constrain": [{"type": "concentric", "of": [c, p]}]}));
    let x = r["regions"][0]["inside_point"][0].as_f64().unwrap();
    assert!((x - 75.0).abs() < 1.5, "{x}");
}

/// An overdefined sketch tells which constraints depend on each other and which one to remove; remove_redundant
/// removes it as one undo step.
#[test]
fn sketch_remove_redundant() {
    let a = A::new("redundant");
    a.ok("doc_new", json!({"name": "R"}));
    let r = a.ok("sketch", json!({"name": "S", "shapes": [{"type": "polyline", "closed": true, "pts": [[0, 0], [40, 0], [40, 20], [0, 20]]}]}));
    let e: Vec<String> = r["entities"][0]["ids"].as_array().unwrap().iter().map(|x| x.as_str().unwrap().into()).collect();
    a.ok("sketch_edit", json!({"sketch": "S", "constrain": [{"type": "coincident", "of": [format!("{}.a", e[0]), "o"]}, {"type": "distance", "of": [e[0]], "value": 50}, {"type": "distance", "of": [e[1]], "value": 25}]}));
    let r = a.ok("sketch_edit", json!({"sketch": "S", "constrain": [{"type": "parallel", "of": [e[0], e[2]]}]}));
    let par = r["constraints"][0].as_str().unwrap().to_string();
    assert_eq!(r["dof"], 0, "{r}");
    assert_eq!(r["suggest"], json!([par]), "{r}");
    let g = r["groups"].as_array().unwrap().iter().find(|g| g.as_array().unwrap().contains(&json!(par))).expect("a group with the parallel");
    assert!(g.as_array().unwrap().len() >= 3, "{r}");
    let p = r["constraint_problems"].as_array().unwrap().iter().find(|c| c["id"] == json!(par)).unwrap()["problem"].as_str().unwrap().to_string();
    assert!(p.starts_with(&format!("redundant: {par} repeats ")) && p.ends_with(&format!("; remove {par}")), "{p}");
    let r = a.ok("sketch_edit", json!({"sketch": "S", "remove_redundant": true}));
    assert_eq!(r["removed"], json!([par]), "{r}");
    assert_eq!(r["dof"], 0, "{r}");
    assert_eq!(r["fully_defined"], true, "{r}");
    assert!(r["suggest"].is_null() && r["constraint_problems"].is_null(), "{r}");
    let g = a.ok("sketch_get", json!({"sketch": "S"}));
    assert!(g["constraints"].get(&par).is_none(), "{g}");
    a.ok("undo", json!({}));
    let g = a.ok("sketch_get", json!({"sketch": "S"}));
    assert!(g["constraints"].get(&par).is_some(), "{g}");
    assert_eq!(g["suggest"], json!([par]), "{g}");
    // a conflicting size is not removed: the agent is told what to do
    let r = a.ok("sketch_edit", json!({"sketch": "S", "force": true, "constrain": [{"type": "distance", "of": [e[2]], "value": 60}]}));
    let big = r["constraints"][0].as_str().unwrap().to_string();
    assert!(r["suggest"].as_array().unwrap().contains(&json!(big)), "{r}");
    let er = a.err("sketch_edit", json!({"sketch": "S", "remove_redundant": true}));
    assert!(er.contains(&format!("{big}: conflict: {big} contradicts")) && er.contains("or change"), "{er}");
}

#[test]
fn sketch_gaps_named_and_fixed() {
    let a = A::new("gaps");
    a.ok("doc_new", json!({"name": "G"}));
    // a rectangle drawn as four lines whose last end misses the first by 0.01 mm
    let r = a.ok("sketch", json!({"name": "S", "plane": "XY", "shapes": [{"type": "polyline", "pts": [[0, 0], [20, 0], [20, 10], [0, 10], [0, 0.01]]}]}));
    let e: Vec<String> = r["entities"][0]["ids"].as_array().unwrap().iter().map(|x| x.as_str().unwrap().into()).collect();
    let g = a.ok("sketch_get", json!({"sketch": "S"}));
    let gaps: Vec<&Value> = g["analysis"]["near"].as_array().unwrap().iter().filter(|n| n["distance"].as_f64().unwrap() > 0.0).collect();
    assert_eq!(gaps.len(), 1, "{g}");
    near(&gaps[0]["distance"], 0.01);
    assert_eq!(g["analysis"]["open"].as_array().map(|o| o.len()), Some(2), "{g}");
    let er = a.err("feature_add", json!({"type": "extrude", "params": {"profile": "S", "distance": 5}}));
    let (first, last) = (format!("{}.a", e[0]), format!("{}.b", e[3]));
    assert!(er.contains(&format!("ends {first} and {last} are 0.01 mm apart")) || er.contains(&format!("ends {last} and {first} are 0.01 mm apart")), "{er}");
    assert!(er.contains("sketch_edit {sketch:\"S\", fix:true}"), "{er}");
    // one call joins the ends; the outline closes and extrudes
    let r = a.ok("sketch_edit", json!({"sketch": "S", "fix": ["near"]}));
    let fixed = r["fixed"].as_array().unwrap();
    assert!(fixed.iter().any(|f| f["type"] == "coincident" && f["of"].as_array().unwrap().contains(&json!(first))), "{r}");
    assert!(r["analysis"]["open"].is_null() && r["regions"].as_array().is_some_and(|l| l.len() == 1), "{r}");
    a.ok("feature_add", json!({"type": "extrude", "params": {"profile": "S", "distance": 5}}));
    let m = a.ok("measure", json!({}));
    near(&m["size"][0], 20.0);
    near(&m["size"][2], 5.0);
    // an end far from everything is named with its coordinates and the end to join it to
    a.ok("sketch", json!({"name": "T", "plane": "XY", "shapes": [{"type": "polyline", "pts": [[0, 0], [10, 0], [10, 10]]}]}));
    let er = a.err("feature_add", json!({"type": "extrude", "params": {"profile": "T", "distance": 5}}));
    assert!(er.contains("meets nothing") && er.contains("at [10, 10]") && er.contains("coincident"), "{er}");
    assert!(a.err("sketch_edit", json!({"sketch": "S", "fix": "all"})).contains("\"near\""));
}

/// A constraint switched off with `set` leaves the solve and comes back; a block holds an entity (decisions/0034).
#[test]
fn sketch_constraint_off_and_block() {
    let a = A::new("active");
    a.ok("doc_new", json!({"name": "Off"}));
    let r = a.ok("sketch", json!({"name": "S", "shapes": [{"type": "rect", "corner": [0, 0], "w": 40, "h": 20}]}));
    let e: Vec<String> = r["entities"][0]["ids"].as_array().unwrap().iter().map(|x| x.as_str().unwrap().into()).collect();
    let r = a.ok("sketch_edit", json!({"sketch": "S", "force": true, "constrain": [{"type": "distance", "of": [e[0]], "value": 30}]}));
    let c = r["constraints"][0].as_str().unwrap().to_string();
    assert!(r["suggest"].as_array().is_some_and(|s| !s.is_empty()), "{r}");
    let r = a.ok("sketch_edit", json!({"sketch": "S", "set": {&c: {"active": false}}}));
    assert!(r["constraint_problems"].is_null() && r["suggest"].is_null() && r["fully_defined"] == true, "{r}");
    let g = a.ok("sketch_get", json!({"sketch": "S"}));
    assert_eq!(g["constraints"][&c]["active"], false, "{g}");
    // on again: the field goes, the conflict comes back
    let er = a.err("sketch_edit", json!({"sketch": "S", "set": {&c: {"active": true}}}));
    assert!(er.contains("could not be solved"), "{er}");
    a.ok("sketch_edit", json!({"sketch": "S", "force": true, "set": {&c: {"active": true}}}));
    let g = a.ok("sketch_get", json!({"sketch": "S"}));
    assert!(g["constraints"][&c].get("active").is_none(), "{g}");
    assert!(a.err("sketch_edit", json!({"sketch": "S", "set": {&c: {"active": "no"}}})).contains("true or false"));
    // a block: the line does not move when dragged, and the reply says why
    a.ok("sketch", json!({"name": "B", "shapes": [{"type": "line", "a": [0, 0], "b": [10, 0]}]}));
    let r = a.ok("sketch_edit", json!({"sketch": "B", "constrain": [{"type": "block", "of": ["e1"]}]}));
    assert_eq!(r["dof"], 0, "{r}");
    let r = a.ok("sketch_edit", json!({"sketch": "B", "drag": {"point": "e1.b", "to": [20, 5]}}));
    assert!(r["held"].as_str().is_some_and(|h| h.contains("e1 is blocked")), "{r}");
    let g = a.ok("sketch_get", json!({"sketch": "B"}));
    assert_eq!(g["entities"]["e1"]["b"], json!([10.0, 0.0]), "{g}");
}

/// Split, rotate, scale and a fillet that keeps its corner (decisions/0046).
#[test]
fn sketch_split_rotate_scale() {
    let a = A::new("sketchops");
    a.ok("doc_new", json!({"name": "Ops"}));
    a.ok("sketch", json!({"name": "S", "shapes": [{"type": "line", "a": [0, 0], "b": [10, 0]}]}));
    a.ok("sketch_edit", json!({"sketch": "S", "constrain": [{"type": "horizontal", "of": ["e1"]}, {"type": "distance", "of": ["e1"], "value": 10}, {"type": "coincident", "of": ["e1.a", "o"]}]}));
    let r = a.ok("sketch_edit", json!({"sketch": "S", "split": {"entity": "e1", "at": [4, 0.5]}}));
    assert_eq!(r["added"][0], json!(["e1", "e2"]), "{r}");
    assert!(r["notes"][0].as_str().is_some_and(|n| n.contains("reference")), "{r}");
    let g = a.ok("sketch_get", json!({"sketch": "S"}));
    assert_eq!(g["entities"]["e2"]["b"], json!([10.0, 0.0]), "{g}");
    // a rectangle turned into a copy (below the original, not overlapping): two shapes, the copy free only to move
    a.ok("sketch", json!({"name": "R", "shapes": [{"type": "rect", "corner": [0, 0], "w": 40, "h": 20}]}));
    let r = a.ok("sketch_edit", json!({"sketch": "R", "rotate": {"entities": ["e1", "e2", "e3", "e4"], "center": [-1, -1], "angle": 200, "copy": true}}));
    assert_eq!(r["added"][0].as_array().unwrap().len(), 4, "{r}");
    assert_eq!(r["dof"], 2, "{r}");
    // in place about another point: the pin at the origin holds it, and the error says which constraint
    let er = a.err("sketch_edit", json!({"sketch": "R", "rotate": {"entities": ["e1", "e2", "e3", "e4"], "center": [20, 10], "angle": 30}}));
    assert!(er.contains("copy:true") && er.contains("coincident"), "{er}");
    let r = a.ok("sketch_edit", json!({"sketch": "R", "scale": {"entities": ["e1", "e2", "e3", "e4"], "center": "o", "factor": 2}}));
    assert_eq!(r["dof"], 2, "{r}");
    let areas: Vec<f64> = r["regions"].as_array().unwrap().iter().filter_map(|x| x["area"].as_f64()).collect();
    assert!(areas.iter().any(|x| (x - 3200.0).abs() < 1e-3) && areas.iter().any(|x| (x - 800.0).abs() < 1e-3), "{areas:?}");
    // the corner of a fillet stays a point that its dimension still measures to
    a.ok("sketch", json!({"name": "F", "shapes": [{"type": "rect", "corner": [0, 0], "w": 40, "h": 20}]}));
    let r = a.ok("sketch_edit", json!({"sketch": "F", "fillet": [{"lines": ["e1", "e2"], "r": 5, "keep_corner": true}]}));
    assert_eq!(r["fully_defined"], true, "{r}");
    let g = a.ok("sketch_get", json!({"sketch": "F"}));
    let pts: Vec<&Value> = g["entities"].as_object().unwrap().values().filter(|e| e["type"] == "point").collect();
    assert!(pts.iter().any(|p| p["p"] == json!([40.0, 0.0]) && p["construction"] == true), "{g}");
}

#[test]
fn sketch_ellipse_in_a_box_with_its_axes() {
    let a = A::new("ellipse");
    a.ok("doc_new", json!({"name": "Ell"}));
    a.ok("sketch", json!({"name": "S", "shapes": [{"type": "rect", "corner": [0, 0], "w": 30, "h": 16}, {"type": "ellipse", "center": [14, 7], "rx": 12, "ry": 6, "dims": false}]}));
    let tan: Vec<Value> = ["e1", "e2", "e3", "e4"].iter().map(|l| json!({"type": "tangent", "of": [l, "e5"]})).collect();
    let r = a.ok("sketch_edit", json!({"sketch": "S", "constrain": tan}));
    assert_eq!(r["dof"], 1, "{r}");
    let r = a.ok("sketch_edit", json!({"sketch": "S", "ellipse_axes": "e5", "constrain": [{"type": "horizontal", "of": ["e6"]}]}));
    assert_eq!(r["fully_defined"], true, "{r}");
    let g = a.ok("sketch_get", json!({"sketch": "S"}));
    assert_eq!(g["entities"]["e5"]["c"], json!([15.0, 8.0]), "{g}");
    let f = (15f64 * 15.0 - 64.0).sqrt();
    let foci: Vec<f64> = ["e8", "e9"].iter().map(|p| g["entities"][p]["p"][0].as_f64().unwrap()).collect();
    assert!((foci[0] - 15.0 - f).abs() < 1e-6 && (foci[1] - 15.0 + f).abs() < 1e-6, "{foci:?}");
    let er = a.err("sketch_edit", json!({"sketch": "S", "ellipse_axes": "e1"}));
    assert!(er.contains("takes an ellipse"), "{er}");
}

/// What tripped up agents that used the program for the first time.
#[test]
fn first_time_mistakes() {
    let a = A::new("mistakes");
    a.ok("doc_new", json!({"name": "One"}));
    a.ok("doc_new", json!({"name": "Box"}));
    a.ok("params_set", json!({"set": {"height": 28, "wall": 2.4}}));
    a.ok("component_add", json!({"name": "Bottom"}));
    // doc and component of a batch hold for its steps
    let r = a.ok("batch", json!({"doc": "Box", "component": "Bottom", "steps": [
        {"tool": "sketch", "as": "s", "args": {"shapes": [{"type": "rect", "center": [0, 0], "w": 90, "h": 60, "r": 5}]}},
        {"tool": "feature_add", "as": "b", "args": {"type": "extrude", "params": {"profile": "{s.id}", "distance": "height"}}},
        {"tool": "feature_add", "as": "c", "args": {"type": "shell", "params": {"open": "{b.id}.end", "t": "wall"}}},
        // expressions in the origin of a plane, a hole at a height
        {"tool": "feature_add", "args": {"type": "cylinder", "params": {"d": 7, "h": "height", "at": [38, 23, 0]}}},
        {"tool": "feature_add", "args": {"type": "hole", "params": {"on": {"origin": [0, 0, "height"], "normal": "Z"}, "at": [[38, 23]], "screw": "M3", "fit": "tap", "depth": 12}}},
        // the plane stands in the empty inside, the only wall within reach is in front of it
        {"tool": "sketch", "as": "u", "args": {"plane": {"origin": ["45 - wall - 1", 0, 0], "normal": [1, 0, 0]}, "shapes": [{"type": "rect", "center": [0, 10], "w": 12, "h": 6}]}},
        {"tool": "feature_add", "args": {"type": "extrude", "params": {"profile": "{u.id}", "distance": 5, "op": "cut"}}},
        {"tool": "feature_add", "args": {"type": "fillet", "params": {"edges": "nonsense", "r": 1}}},
        {"tool": "check", "args": {}}
    ]}));
    let st = r["steps"].as_array().unwrap();
    assert_eq!(st.iter().position(|s| !s["error"].is_null()), Some(7), "{r}");
    assert!(st[8]["note"].as_str().unwrap().contains("send only the rest"), "{r}");
    let id = st[1]["result"]["id"].as_str().unwrap();
    assert!(a.err("feature_add", json!({"component": "Bottom", "type": "fillet", "params": {"edges": "{b.id}.start", "r": 1}})).contains("only inside a batch"));
    assert!(a.err("feature_add", json!({"component": "Bottom", "type": "fillet", "params": {"edges": "b.start", "r": 1}})).contains("no feature 'b'"));
    assert!(a.err("feature_types", json!({"types": ["text"]})).contains("sketch"));
    a.ok("feature_edit", json!({"component": "Bottom", "feature": id, "name": "Body"}));
    a.ok("feature_add", json!({"component": "Bottom", "type": "box", "params": {"size": [1, 1, 1], "op": "new"}, "name": "Extra"}));
    a.ok("feature_delete", json!({"component": "Bottom", "features": ["Extra"]}));
    a.ok("params_set", json!({"set": {"height": 34}}));
    assert_eq!(a.ok("check", json!({"component": "Bottom"}))["ok"], true);
}

/// A bracket under a side load: the stress at the root of the wall is what a beam calculation gives.
#[test]
fn strength_of_a_bracket() {
    let a = A::new("strength");
    a.ok("doc_new", json!({"name": "Bracket"}));
    let r = a.ok("batch", json!({"steps": [
        {"tool": "sketch", "as": "s", "args": {"plane": "XZ", "shapes": [{"type": "polyline", "closed": true, "pts": [[0, 0], [60, 0], [60, 6], [6, 6], [6, 50], [0, 50]]}]}},
        {"tool": "feature_add", "as": "b", "args": {"type": "extrude", "params": {"profile": "{s.id}", "distance": 30, "extent": "symmetric"}}}]}));
    let b = r["steps"][1]["result"]["id"].as_str().unwrap().to_string();
    let run = |m: Value| a.t("analyze", json!({"supports": [{"faces": format!("{b}.e1")}], "loads": [{"faces": format!("{b}.e5"), "force": [100, 0, 0]}], "picture": false, "materials": m}));
    assert!(run(Value::Null).unwrap_err().contains("no material"));
    let r = run(json!({"Bracket": "steel"})).unwrap();
    // bending at the foot of the wall, 6 mm thick, 30 wide, lever 44 mm
    let beam = 100.0 * 44.0 / (30.0 * 36.0 / 6.0);
    let s = r["max_stress_mpa"].as_f64().unwrap();
    assert!(s > beam * 0.9 && s < beam * 1.6, "{r}");
    assert!((r["reactions_n"][0][0].as_f64().unwrap() + 100.0).abs() < 0.5, "{r}");
    assert!(r["summary"].as_str().unwrap().contains("safety factor"));
    let e = a.err("analyze", json!({"supports": [{"faces": format!("{b}.e1"), "kind": "slide"}], "loads": [{"faces": format!("{b}.e5"), "force": 10}], "materials": {"Bracket": "pla"}}));
    assert!(e.contains("can still"), "{e}");
}

/// A branch, changes on both sides, a merge that keeps both, a conflict, and the graph of versions.
#[test]
fn branches_merge_like_git() {
    let a = A::new("branches");
    let p = a.dir.join("part.tenon");
    a.ok("doc_new", json!({"name": "Part", "path": p}));
    a.ok("params_set", json!({"set": {"w": 40, "h": 10}}));
    let b = a.ok("feature_add", json!({"type": "box", "params": {"size": ["w", 20, "h"]}, "name": "Block"}));
    let main = a.ok("doc_list", json!({}))["open"][0]["doc"].as_str().unwrap().to_string();
    a.ok("version", json!({"action": "save", "name": "v1"}));
    let r = a.ok("branch", json!({"action": "create", "name": "taller"}));
    let br = r["doc"].as_str().unwrap().to_string();
    assert!(a.dir.join("part - taller.tenon").exists());
    // the branch changes the height and adds a hole; the main line changes the width
    a.ok("params_set", json!({"doc": br, "set": {"h": 30}}));
    a.ok("feature_add", json!({"doc": br, "type": "hole", "params": {"on": format!("{}.top", b["id"].as_str().unwrap()), "at": [[0, 0]], "d": 5}}));
    a.ok("params_set", json!({"doc": main, "set": {"w": 50}}));
    let m = a.ok("branch", json!({"doc": main, "action": "merge", "from": "taller"}));
    assert!(m["conflicts"].is_null(), "{m}");
    let v = a.ok("measure", json!({"doc": main}))["volume_mm3"].as_f64().unwrap();
    assert!((v - (50.0 * 20.0 * 30.0 - std::f64::consts::PI * 6.25 * 30.0)).abs() < 1.0, "{v}");
    // both change the same parameter: theirs wins unless asked otherwise
    a.ok("params_set", json!({"doc": br, "set": {"h": 12}}));
    a.ok("params_set", json!({"doc": main, "set": {"h": 15}}));
    let m = a.ok("branch", json!({"doc": main, "action": "merge", "from": "taller", "prefer": "mine"}));
    assert_eq!(m["conflicts"][0]["theirs"], json!("12"), "{m}");
    assert_eq!(a.ok("params_set", json!({"doc": main}))["params"][1]["value"], json!(15.0));
    let g = a.ok("branch", json!({"doc": main}));
    let names: Vec<&str> = g["versions"].as_array().unwrap().iter().filter_map(|v| v["name"].as_str()).collect();
    assert!(names.contains(&"v1") && names.contains(&"start of taller") && names.iter().filter(|n| n.starts_with("merge taller")).count() == 2, "{names:?}");
    let merge = g["versions"].as_array().unwrap().iter().find(|v| v["name"] == "merge taller").unwrap();
    assert_eq!(merge["parents"].as_array().unwrap().len(), 2, "{g}");
    // a version brings an old state back, history stays
    a.ok("version", json!({"doc": main, "action": "restore", "name": "v1"}));
    assert!((a.ok("measure", json!({"doc": main}))["volume_mm3"].as_f64().unwrap() - 8000.0).abs() < 1e-6);
    assert!(a.ok("branch", json!({"doc": main}))["versions"].as_array().unwrap().len() >= 5);
}

/// A part goes into its own document and is linked back, follows changes there, comes in configurations, comes back.
#[test]
fn linked_parts_and_configurations() {
    let a = A::new("links");
    let vol = |d: &str, c: &str| match a.t("measure", json!({"doc": d, "component": c})) { Ok(v) => v["volume_mm3"].as_f64().unwrap(), Err(e) => panic!("{e}: {}", a.ok("doc_overview", json!({"doc": d, "component": c, "full": true}))) };
    let wait = |w: &str, f: &dyn Fn() -> bool| { for _ in 0..100 { if f() { return; } std::thread::sleep(std::time::Duration::from_millis(30)); } panic!("did not follow: {w}"); };
    a.ok("doc_new", json!({"name": "Robot", "path": a.dir.join("robot.tenon")}));
    let asm = a.ok("doc_list", json!({}))["open"][0]["doc"].as_str().unwrap().to_string();
    a.ok("params_set", json!({"set": {"L": 60}}));
    a.ok("component_add", json!({"name": "Arm"}));
    a.ok("feature_add", json!({"component": "Arm", "type": "box", "params": {"size": ["L", 10, 10]}, "name": "Bar"}));
    assert_eq!(vol(&asm, "Arm"), 6000.0);
    let r = a.ok("component_link", json!({"action": "extract", "component": "Arm"}));
    let part = r["document"].as_str().unwrap().to_string();
    assert!(a.dir.join("Arm.tenon").exists() && r["link"]["file"] == "Arm.tenon", "{r}");
    assert_eq!(vol(&asm, "Arm"), 6000.0);
    assert_eq!(a.ok("params_set", json!({"doc": part}))["params"][0]["name"], "L");
    // the part is changed in its own document, the assembly follows
    a.ok("feature_edit", json!({"doc": part, "feature": "Bar", "params": {"size": ["L", 20, 10]}}));
    wait("part", &|| vol(&asm, "Arm") == 12000.0);
    // configurations of the part
    a.ok("configure", json!({"doc": part, "action": "save", "name": "long", "params": {"L": 100}}));
    a.ok("configure", json!({"doc": part, "action": "save", "name": "short", "params": {"L": 30}}));
    a.ok("doc_save", json!({"doc": part}));
    a.ok("component_link", json!({"doc": asm, "file": a.dir.join("Arm.tenon"), "config": "long", "name": "Long arm"}));
    assert_eq!(vol(&asm, "Long arm"), 20000.0);
    a.ok("component_link", json!({"doc": asm, "component": "Long arm", "action": "config", "config": "short"}));
    assert_eq!(vol(&asm, "Long arm"), 6000.0);
    assert!(a.err("component_link", json!({"doc": asm, "component": "Long arm", "action": "config", "config": "huge"})).contains("no configuration"));
    a.ok("configure", json!({"doc": part, "action": "use", "name": "long"}));
    assert_eq!(vol(&part, ""), 20000.0);
    a.ok("configure", json!({"doc": part, "action": "use", "name": ""}));
    // back into the assembly, with the values of its configuration
    a.ok("component_link", json!({"doc": asm, "component": "Long arm", "action": "embed"}));
    assert_eq!(vol(&asm, "Long arm"), 6000.0);
    assert!(a.ok("params_set", json!({"doc": asm}))["params"].as_array().unwrap().iter().any(|p| p["name"] == "L_Longarm" && p["value"] == 30.0));
    assert!(a.ok("describe", json!({"doc": asm, "component": "Long arm"}))["text"].as_str().unwrap().contains("history:"));
    // variables of another document
    a.ok("doc_new", json!({"name": "Sizes", "path": a.dir.join("sizes.tenon")}));
    a.ok("params_set", json!({"set": {"T": 5}}));
    let sizes = a.ok("doc_list", json!({}))["open"].as_array().unwrap().iter().find(|d| d["name"] == "Sizes").unwrap()["doc"].as_str().unwrap().to_string();
    a.ok("variables", json!({"doc": asm, "file": a.dir.join("sizes.tenon")}));
    a.ok("component_add", json!({"doc": asm, "name": "Plate"}));
    a.ok("feature_add", json!({"doc": asm, "component": "Plate", "type": "box", "params": {"size": [10, 10, "T"]}}));
    assert_eq!(vol(&asm, "Plate"), 500.0);
    a.ok("params_set", json!({"doc": sizes, "set": {"T": 8}}));
    wait("variables", &|| vol(&asm, "Plate") == 800.0);
}

#[test]
fn gears_racks_and_motion() {
    let a = A::new("motion");
    let id = a.ok("doc_new", json!({"name": "Drive"}))["doc"].as_str().unwrap().to_string();
    let part = |n: &str, feats: Vec<Value>| {
        a.ok("component_add", json!({"name": n}));
        for f in feats {
            a.ok("feature_add", json!({"component": n, "type": f["type"], "params": f["params"]}));
        }
    };
    // a big gear with an arm on top, a small gear, a rack and a post in the arm's way
    part("big", vec![json!({"type": "cylinder", "params": {"d": 40, "h": 5}}), json!({"type": "box", "params": {"at": [17.5, 0, 5], "size": [35, 4, 3]}})]);
    part("small", vec![json!({"type": "cylinder", "params": {"d": 20, "h": 5}})]);
    part("rack", vec![json!({"type": "box", "params": {"size": [4, 4, 60]}})]);
    part("post", vec![json!({"type": "box", "params": {"at": [0, 28, 0], "size": [6, 6, 10]}})]);
    a.ok("instance_edit", json!({"instance": "post", "fixed": true}));
    let hinge = |n: &str, at: Value| a.ok("joint_add", json!({"type": "revolute", "a": {"ref": at}, "b": {"on": n, "ref": "origin"}, "flip": true, "name": format!("{n} axle")}));
    hinge("big", json!([0, 0, 0]));
    hinge("small", json!([31, 0, 0]));
    a.ok("joint_add", json!({"type": "slider", "a": {"ref": [-60, 0, 0]}, "b": {"on": "rack", "ref": "origin"}, "flip": true, "name": "rack guide"}));
    let g = a.ok("joint_add", json!({"type": "gear", "a": "big axle", "b": "small axle", "teeth": [20, 10]}));
    assert!(g["problem"].is_null(), "{g}");
    a.ok("joint_add", json!({"type": "rack", "a": "big axle", "b": "rack guide", "d": 40}));
    let at = |r: &Value, n: &str| r["instances"].as_array().unwrap().iter().find(|i| i["name"] == n).unwrap().clone();
    let r = a.ok("joint_edit", json!({"joint": "big axle", "rot": 45}));
    near(&at(&r, "small")["rot"][2], -90.0);
    near(&at(&r, "rack")["at"][2], std::f64::consts::PI * 40.0 * 45.0 / 360.0);
    // the follower is not driven by hand
    let e = a.err("joint_edit", json!({"joint": "small axle", "rot": 10}));
    assert!(e.contains("follows 'big axle'"), "{e}");
    // a full turn: the arm hits the post near 90 degrees, nothing else collides
    a.ok("joint_edit", json!({"joint": "big axle", "rot": 0}));
    let m = a.ok("motion", json!({"joint": "big axle", "steps": 12}));
    let t = m["text"].as_str().unwrap();
    assert!(t.contains("big axle rot from 0° to 360° in 12 steps"), "{t}");
    assert!(t.contains("big and post at 90°"), "{t}");
    assert_eq!(t.matches(" and ").count(), 1, "{t}");
    assert!(t.contains("small: turns 720°"), "{t}");
    // kept motions play in viewers
    a.ok("motion", json!({"action": "save", "name": "turn", "joint": "big axle", "steps": 8}));
    let k = a.ok("motion", json!({"name": "turn", "frames": true}));
    assert_eq!(k["frames"].as_array().unwrap().len(), 9);
    let snap = a.e.doc(&id).unwrap().snap();
    let sc = tenon_core::publish::scene(&snap, "root", "t").unwrap();
    assert_eq!(sc.value["motions"][0]["frames"].as_array().unwrap().len(), 9);
}

#[test]
fn catalogue_in_a_folder() {
    let a = A::new("catalog");
    let src = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../catalog");
    let dir = a.dir.join("cat");
    std::fs::create_dir_all(&dir).unwrap();
    for f in ["index.json", "hex_standoff.js", "cable_clip.js"] {
        std::fs::copy(src.join(f), dir.join(f)).unwrap();
    }
    let at = dir.to_string_lossy().to_string();
    a.ok("catalog", json!({"action": "sources", "add": at}));
    a.ok("catalog", json!({"action": "sources", "remove": tenon_core::tools::catalog::DEFAULT}));
    let f = a.ok("catalog", json!({"query": "cable"}));
    assert_eq!(f["packages"].as_array().unwrap().len(), 1, "{f}");
    assert_eq!(f["packages"][0]["installed"], false);
    let i = a.ok("catalog", json!({"action": "install", "name": "cable_clip"}));
    assert_eq!(i["features"], json!(["cable_clip"]), "{i}");
    assert_eq!(a.ok("catalog", json!({"query": "cable"}))["packages"][0]["installed"], true);
    a.ok("doc_new", json!({"name": "Clip"}));
    let c = a.ok("component_add", json!({"plugin": "cable_clip", "args": {"d": 8}}));
    assert!(c.to_string().contains("cable_clip") || !c["component"].is_null(), "{c}");
    // a file that does not match its checksum is not installed
    std::fs::write(dir.join("hex_standoff.js"), std::fs::read_to_string(dir.join("hex_standoff.js")).unwrap().replace("Hexagonal", "Evil")).unwrap();
    let e = a.err("catalog", json!({"action": "install", "name": "hex_standoff"}));
    assert!(e.contains("does not match its checksum"), "{e}");
    assert!(!a.dir.join("home/plugins/hex_standoff.js").exists());
}

#[test]
fn requirements_follow_the_model() {
    let a = A::new("reqs");
    a.ok("doc_new", json!({"name": "Plate"}));
    a.ok("params_set", json!({"set": {"width": 80, "wall": 2}}));
    let holes: Vec<Value> = [[-30, -12], [30, -12], [-30, 12], [30, 12]].iter().map(|c| json!({"type": "circle", "center": c, "d": 6.6})).collect();
    let mut shapes = vec![json!({"type": "rect", "center": [0, 0], "w": "width", "h": 40})];
    shapes.extend(holes);
    a.ok("sketch", json!({"plane": "XY", "name": "Base", "shapes": shapes}));
    a.ok("feature_add", json!({"type": "extrude", "params": {"profile": "Base", "distance": 10}}));
    let r = a.ok("require", json!({"expr": "size_max <= 80 && size_z <= 20", "text": "fits in 80 x 40 x 20"}));
    assert_eq!(r["requirements"][0]["state"], "pass", "{r}");
    near(&r["requirements"][0]["values"]["size_max"], 80.0);
    let r = a.ok("require", json!({"expr": "holes(6.6) >= 4 and width >= 20 * wall"}));
    assert_eq!(r["requirements"][1]["state"], "pass", "{r}");
    assert_eq!(r["requirements"][1]["values"]["holes(6.6)"], 4.0, "{r}");
    // mass needs a material
    let r = a.ok("require", json!({"expr": "mass < 120"}));
    assert_eq!(r["requirements"][2]["state"], "unknown", "{r}");
    a.ok("component_edit", json!({"material": "aluminium"}));
    let r = a.ok("require", json!({}));
    assert_eq!(r["requirements"][2]["state"], "pass", "{r}");
    assert!(a.ok("check", json!({}))["ok"] == true);
    // a change that breaks one shows in check
    a.ok("params_set", json!({"set": {"width": 90}}));
    let c = a.ok("check", json!({}));
    assert_eq!(c["ok"], false, "{c}");
    assert_eq!(c["requirements"][0]["state"], "fail");
    // typing errors are refused at once
    let e = a.err("require", json!({"expr": "sise_x < 3"}));
    assert!(e.contains("unknown parameter 'sise_x'") && e.contains("size_x"), "{e}");
    let id = c["requirements"][0]["id"].as_str().unwrap().to_string();
    let r = a.ok("require", json!({"remove": id}));
    assert_eq!(r["requirements"].as_array().unwrap().len(), 2);
}

#[test]
fn failed_sizes_come_with_one_that_works() {
    let a = A::new("fixes");
    a.ok("doc_new", json!({"name": "Block"}));
    let r = a.ok("feature_add", json!({"type": "box", "params": {"size": [40, 30, 6]}}));
    let id = r["id"].as_str().unwrap().to_string();
    let e = a.err("feature_add", json!({"type": "fillet", "params": {"edges": {"of": format!("{id}.top")}, "r": 8}}));
    assert!(e.contains("try r = "), "{e}");
    let x: f64 = e.rsplit("try r = ").next().unwrap().trim().parse().unwrap();
    assert!(x > 1.0 && x < 6.0, "{e}");
    a.ok("feature_add", json!({"type": "fillet", "params": {"edges": {"of": format!("{id}.top")}, "r": x}}));
}

#[test]
fn walls_gaps_and_overhangs_in_numbers() {
    let a = A::new("query");
    a.ok("doc_new", json!({"name": "Cup"}));
    let r = a.ok("feature_add", json!({"type": "box", "params": {"size": [40, 30, 20], "centered": true}}));
    let id = r["id"].as_str().unwrap().to_string();
    a.ok("feature_add", json!({"type": "shell", "params": {"open": format!("{id}.top"), "t": 1.5}}));
    let w = a.ok("query", json!({"what": "wall"}));
    near(&w["min"], 1.5);
    let w = a.ok("query", json!({"what": "wall", "below": 2}));
    assert_eq!(w["ok"], false, "{w}");
    let p = a.ok("query", json!({"what": "wall", "at": [20, 0, 10]}));
    near(&p["thickness"], 1.5);
    // a box hanging in the air over the cup: its bottom needs support, the cup's floor does not
    a.ok("feature_add", json!({"type": "box", "params": {"size": [10, 10, 4], "at": [0, 0, 30]}}));
    let o = a.ok("query", json!({"what": "overhang"}));
    near(&o["area_needing_support"], 100.0);
    let c = a.ok("query", json!({"what": "clearance", "below": 20}));
    // from a corner of the box down to the rim of the cup
    near(&c["min_gap"], (8.5f64 * 8.5 + 100.0).sqrt());
    assert!(a.ok("query", json!({"what": "clearance"}))["close"].as_array().unwrap().is_empty());
}

#[test]
fn versions_compare_by_geometry() {
    let a = A::new("vercmp");
    a.ok("doc_new", json!({"name": "Block"}));
    a.ok("params_set", json!({"set": {"h": 10}}));
    let r = a.ok("feature_add", json!({"type": "box", "params": {"size": [20, 20, "h"]}}));
    let id = r["id"].as_str().unwrap().to_string();
    a.ok("version", json!({"action": "save", "name": "v1"}));
    let same = a.ok("version", json!({"action": "compare", "name": "v1"}));
    assert_eq!(same["same"], true, "{same}");
    a.ok("params_set", json!({"set": {"h": 15}}));
    a.ok("feature_add", json!({"type": "fillet", "params": {"edges": {"of": format!("{id}.top")}, "r": 2}}));
    let d = a.ok("version", json!({"action": "compare", "name": "v1"}));
    assert_eq!(d["parameters"][0]["name"], "h", "{d}");
    let c = &d["components"][0];
    assert_eq!(c["features_added"].as_array().unwrap().len(), 1, "{d}");
    near(&c["a"]["size"][2], 10.0);
    near(&c["b"]["size"][2], 15.0);
    assert!(c["geometry"]["added_volume"].as_f64().unwrap() > 1000.0, "{d}");
    // the old version did not disturb the document
    near(&a.ok("measure", json!({}))["size"][2], 15.0);
}

#[test]
fn sketch_mirror_and_offset() {
    let a = A::new("skmo");
    a.ok("doc_new", json!({"name": "Plate"}));
    a.ok("params_set", json!({"set": {"gap": 2}}));
    let r = a.ok("sketch", json!({"plane": "XY", "name": "S", "shapes": [{"type": "rect", "center": [0, 0], "w": 40, "h": 20}, {"type": "circle", "center": [10, 0], "d": 4}]}));
    let ids: Vec<String> = r["entities"][0]["ids"].as_array().unwrap().iter().map(|x| x.as_str().unwrap().to_string()).filter(|x| x.starts_with('e')).collect();
    let circle = r["entities"][1]["ids"][0].as_str().unwrap().to_string();
    let lines: Vec<String> = ids.iter().take(4).cloned().collect();
    // a closed outline grows outwards
    let o = a.ok("sketch_edit", json!({"sketch": "S", "offset_curves": {"entities": lines, "distance": "gap"}}));
    assert_eq!(o["fully_defined"], true, "{o}");
    let m = a.ok("sketch_edit", json!({"sketch": "S", "mirror": {"entities": [circle], "about": "y"}}));
    assert_eq!(m["fully_defined"], true, "{m}");
    let g = a.ok("sketch_get", json!({"sketch": "S"}));
    let s = g.to_string();
    assert!(s.contains("-10") || s.contains("-10.0"), "{s}");
    a.ok("feature_add", json!({"type": "extrude", "params": {"profile": "S", "distance": 5}}));
    let mm = a.ok("measure", json!({}));
    near(&mm["size"][0], 44.0);
    near(&mm["size"][1], 24.0);
    // the offset follows its parameter
    a.ok("params_set", json!({"set": {"gap": 3}}));
    near(&a.ok("measure", json!({}))["size"][0], 46.0);
}

#[test]
fn a_sketch_drawn_by_hand_gets_defined() {
    let a = A::new("define");
    a.ok("doc_new", json!({"name": "Free"}));
    // drawn without dimensions, as a person clicks it
    let r = a.ok("sketch", json!({"plane": "XY", "name": "S", "shapes": [{"type": "polyline", "pts": [[0, 0], [30, 0], [30, 20], [0, 20]], "closed": true, "dims": false}, {"type": "circle", "center": [15, 10], "d": 6, "dims": false}]}));
    assert!(r["dof"].as_u64().unwrap_or(0) > 0 || r["fully_defined"] == false, "{r}");
    let before = a.ok("sketch_get", json!({"sketch": "S"}));
    let d = a.ok("sketch_edit", json!({"sketch": "S", "define": true}));
    assert_eq!(d["fully_defined"], true, "{d}");
    // nothing moved
    let after = a.ok("sketch_get", json!({"sketch": "S"}));
    let pts = |v: &Value| v["entities"].as_object().unwrap().values().map(|e| { let mut e = e.clone(); e.as_object_mut().unwrap().retain(|k, _| ["a", "b", "c", "p", "r"].contains(&k.as_str())); e.to_string() }).collect::<Vec<_>>();
    assert_eq!(pts(&before), pts(&after));
    assert!(d["constraints"].as_array().unwrap().len() >= 9, "{d}");
}

#[test]
fn dxf_drawings_come_in_as_sketches() {
    let a = A::new("dxf");
    a.ok("doc_new", json!({"name": "Cut"}));
    a.ok("sketch", json!({"plane": "XY", "name": "S", "shapes": [{"type": "rect", "center": [0, 0], "w": 50, "h": 30, "r": 5}, {"type": "circle", "center": [10, 0], "d": 8}]}));
    let p = a.dir.join("s.dxf");
    a.ok("export_file", json!({"path": p, "sketch": "S"}));
    let r = a.ok("import_file", json!({"path": p}));
    assert_eq!(r["fully_defined"], true, "{r}");
    a.ok("feature_add", json!({"type": "extrude", "params": {"profile": r["id"], "distance": 3}}));
    let m = a.ok("measure", json!({}));
    near(&m["size"][0], 50.0);
    near(&m["size"][1], 30.0);
    near(&m["volume_mm3"], (50.0 * 30.0 - (4.0 - std::f64::consts::PI) * 25.0 - std::f64::consts::PI * 16.0) * 3.0);
    // a polyline with a half circle bulge, in inches
    let t = "0\nSECTION\n2\nHEADER\n9\n$INSUNITS\n70\n1\n0\nENDSEC\n0\nSECTION\n2\nENTITIES\n0\nLWPOLYLINE\n8\n0\n90\n4\n70\n1\n10\n0\n20\n0\n10\n2\n20\n0\n42\n1\n10\n2\n20\n2\n10\n0\n20\n2\n0\nTEXT\n8\n0\n0\nENDSEC\n0\nEOF\n";
    let q = a.dir.join("d.dxf");
    std::fs::write(&q, t).unwrap();
    a.ok("doc_new", json!({"name": "Inch"}));
    let r = a.ok("import_file", json!({"path": q}));
    assert!(r["notes"].to_string().contains("TEXT"), "{r}");
    a.ok("feature_add", json!({"type": "extrude", "params": {"profile": r["id"], "distance": 1}}));
    let m = a.ok("measure", json!({}));
    // 2 x 2 in square with a half disc of 1 in radius on its right side
    near(&m["size"][0], 3.0 * 25.4);
    near(&m["volume_mm3"], (4.0 + std::f64::consts::PI / 2.0) * 25.4 * 25.4);
}

#[test]
fn sketch_chamfer_and_extend() {
    let a = A::new("skce");
    a.ok("doc_new", json!({"name": "Corners"}));
    let r = a.ok("sketch", json!({"plane": "XY", "name": "S", "shapes": [{"type": "rect", "corner": [0, 0], "w": 40, "h": 20}]}));
    let l: Vec<String> = r["entities"][0]["ids"].as_array().unwrap().iter().map(|x| x.as_str().unwrap().to_string()).collect();
    let c = a.ok("sketch_edit", json!({"sketch": "S", "chamfer": [{"lines": [l[0], l[1]], "d": 5}]}));
    assert_eq!(c["fully_defined"], true, "{c}");
    a.ok("feature_add", json!({"type": "extrude", "params": {"profile": "S", "distance": 2}}));
    near(&a.ok("measure", json!({}))["volume_mm3"], (800.0 - 12.5) * 2.0);
    // a short line reaches over to a vertical one
    let r = a.ok("sketch", json!({"plane": "XY", "name": "T", "shapes": [{"type": "line", "a": [0, 0], "b": [10, 0], "fixed": true}, {"type": "line", "a": [30, -5], "b": [30, 5], "fixed": true}]}));
    let id = r["entities"][0]["ids"][0].as_str().unwrap().to_string();
    let e = a.ok("sketch_edit", json!({"sketch": "T", "set": {id.clone(): {"fixed": null}}, "extend": {"entity": id, "at": [9, 0]}}));
    let g = a.ok("sketch_get", json!({"sketch": "T"}));
    assert_eq!(g["entities"][&id]["b"], json!([30.0, 0.0]), "{g} {e}");
    assert!(a.err("sketch_edit", json!({"sketch": "T", "extend": {"entity": id, "at": [31, 0]}})).contains("nothing lies ahead"));
}

#[test]
fn a_lost_face_points_to_the_one_that_took_its_place() {
    let a = A::new("lost");
    a.ok("doc_new", json!({"name": "Lost"}));
    let id = a.ok("feature_add", json!({"type": "box", "params": {"size": [20, 20, 10]}}))["id"].as_str().unwrap().to_string();
    let e = a.err("feature_add", json!({"type": "fillet", "params": {"edges": {"ref": format!("{id}.gone"), "at": [0, 0, 13]}, "r": 1}}));
    assert!(e.contains(&format!("'{id}.top'")) && e.contains("3 mm away"), "{e}");
}

#[test]
fn drawings_with_a_section_and_a_full_title_block() {
    let a = A::new("drawsec");
    a.ok("doc_new", json!({"name": "Housing"}));
    let id = a.ok("feature_add", json!({"type": "box", "params": {"size": [60, 40, 30]}}))["id"].as_str().unwrap().to_string();
    a.ok("feature_add", json!({"type": "shell", "params": {"open": format!("{id}.top"), "t": 2}}));
    a.ok("component_edit", json!({"material": "aluminium"}));
    let r = a.ok("drawing", json!({"section": "XZ", "author": "Tester"}));
    let svg = r["svg"].as_str().unwrap();
    for t in ["A\u{2013}A", "Tester", "ISO 2768-m", "aluminium", " g<"] {
        assert!(svg.contains(t), "{t} missing");
    }
    if let Ok(p) = std::env::var("TENON_DRAWING_OUT") {
        std::fs::write(p, svg).unwrap();
    }
    assert!(a.err("drawing", json!({"section": {"plane": "XZ", "offset": 100}})).contains("misses the part"));
}

#[test]
fn sheet_metal_bends_and_unfolds() {
    let a = A::new("sheet");
    a.ok("doc_new", json!({"name": "Bracket"}));
    a.ok("params_set", json!({"set": {"leg": 30}}));
    a.ok("sketch", json!({"plane": "XZ", "name": "Path", "shapes": [{"type": "polyline", "pts": [[0, "leg"], [0, 0], [40, 0]]}]}));
    let r = a.ok("feature_add", json!({"type": "sheet_metal", "name": "Sheet", "params": {"profile": "Path", "t": 2, "r": 2, "width": 20}}));
    assert_eq!(r["state"], "ok", "{r}");
    let m = a.ok("measure", json!({}));
    let pi = std::f64::consts::PI;
    // two straight plates and a quarter ring between radii 2 and 4, all 20 wide
    near(&m["volume_mm3"], (28.0 * 2.0 + 38.0 * 2.0 + pi / 4.0 * (16.0 - 4.0)) * 20.0);
    let f = a.ok("flat_pattern", json!({"path": a.dir.join("flat.dxf")}));
    near(&f["flat_size"][0], 28.0 + 38.0 + pi / 2.0 * (2.0 + 0.44 * 2.0));
    near(&f["flat_size"][1], 20.0);
    assert_eq!(f["bends"].as_array().unwrap().len(), 1, "{f}");
    let dxf = std::fs::read_to_string(a.dir.join("flat.dxf")).unwrap();
    assert!(dxf.contains("BEND_"), "{dxf}");
    // the blank follows a parameter
    a.ok("params_set", json!({"set": {"leg": 50}}));
    near(&a.ok("flat_pattern", json!({}))["flat_size"][0], 48.0 + 38.0 + pi / 2.0 * (2.0 + 0.44 * 2.0));
    // a bend that does not fit is explained
    assert!(a.ok("find_geometry", json!({"query": {"faces": {"type": "cylinder"}}})).to_string().contains(".bend1_in"));
    let e = a.err("feature_edit", json!({"feature": "Sheet", "params": {"r": 60}}));
    assert!(e.contains("too short for the bends"), "{e}");
}

#[test]
fn a_flange_bends_up_from_the_end_of_a_sheet() {
    let a = A::new("flange");
    a.ok("doc_new", json!({"name": "Tray"}));
    a.ok("sketch", json!({"plane": "XZ", "name": "Path", "shapes": [{"type": "polyline", "pts": [[0, 30], [0, 0], [40, 0]]}]}));
    let r = a.ok("feature_add", json!({"type": "sheet_metal", "name": "Sheet", "params": {"profile": "Path", "t": 2, "r": 2, "width": 20}}));
    let end = format!("{}.edge_end", r["id"].as_str().unwrap_or_else(|| panic!("{r}")));
    let v0 = a.ok("measure", json!({}))["volume_mm3"].as_f64().unwrap();
    // the edges of the far end face: the two short ones run across the thickness
    let found = a.ok("find_geometry", json!({"query": {"edges": {"of": end}}}))["found"].clone();
    let refs: Vec<Value> = found.as_array().unwrap().iter().map(|x| x["ref"].clone()).collect();
    assert_eq!(refs.len(), 4, "{found}");
    let both = a.err("feature_add", json!({"type": "flange", "params": {"edges": end, "length": 15}}));
    assert!(both.contains("across the thickness"), "{both}");
    let long: Vec<Value> = refs.iter().filter(|r| a.t("feature_add", json!({"type": "flange", "params": {"edges": r, "length": 15}})).is_ok() && { a.ok("undo", json!({})); true }).cloned().collect();
    assert_eq!(long.len(), 2, "{found}");
    let names = [long[0].clone()];
    let r = a.ok("feature_add", json!({"type": "flange", "name": "Lip", "params": {"edges": names[0], "length": 15}}));
    assert_eq!(r["state"], "ok", "{r}");
    let m = a.ok("measure", json!({}));
    assert_eq!(m["bodies"], 1, "{m}");
    let pi = std::f64::consts::PI;
    // a quarter ring between radii 2 and 4 and a 15 x 2 leg, 20 wide
    near(&m["volume_mm3"], v0 + (pi / 4.0 * (16.0 - 4.0) + 30.0) * 20.0);
    // the blank grows by the leg and the bend
    let f = a.ok("flat_pattern", json!({}));
    let ba = pi / 2.0 * (2.0 + 0.44 * 2.0);
    near(&f["flat_size"][0], 28.0 + 38.0 + ba + 15.0 + ba);
    assert_eq!(f["bends"].as_array().unwrap().len(), 2, "{f}");
}

#[test]
fn an_atomic_batch_is_all_or_nothing() {
    let a = A::new("atomic");
    a.ok("doc_new", json!({"name": "Atomic"}));
    a.ok("feature_add", json!({"type": "box", "params": {"size": [10, 10, 10]}}));
    let r = a.ok("batch", json!({"atomic": true, "steps": [
        {"tool": "params_set", "args": {"set": {"w": 5}}},
        {"tool": "feature_add", "as": "c", "args": {"type": "cylinder", "params": {"d": "w", "h": 20}}},
        {"tool": "feature_add", "args": {"type": "fillet", "params": {"edges": "nothing.here", "r": 1}}}
    ]}));
    assert_eq!(r["ok"], false, "{r}");
    assert_eq!(r["steps"].as_array().unwrap().last().unwrap()["rolled_back"], 2, "{r}");
    let o = a.ok("doc_overview", json!({}));
    assert_eq!(o["components"][0]["features"], 1, "{o}");
    assert!(!o.to_string().contains("\"w\""), "{o}");
    // without atomic the first steps stay
    let r = a.ok("batch", json!({"steps": [{"tool": "params_set", "args": {"set": {"w": 5}}}, {"tool": "feature_add", "args": {"type": "fillet", "params": {"edges": "nothing.here", "r": 1}}}]}));
    assert_eq!(r["ok"], false);
    assert!(a.ok("doc_overview", json!({})).to_string().contains("\"w\""));
}

#[test]
fn a_parameter_that_hides_a_measure_is_named() {
    let a = A::new("hide");
    a.ok("doc_new", json!({"name": "Hide"}));
    a.ok("params_set", json!({"set": {"wall": 2}}));
    a.ok("feature_add", json!({"type": "box", "params": {"size": [10, 10, 10]}}));
    let r = a.ok("require", json!({"expr": "wall >= 1.5"}));
    assert!(r["note"].as_str().is_some_and(|n| n.contains("wall")), "{r}");
}

/// Timings of a large assembly: `cargo test --release -p tenon-core --test tools large_assembly -- --ignored --nocapture`
#[test]
#[ignore]
fn large_assembly_timings() {
    let a = A::new("large");
    let t = std::time::Instant::now();
    a.ok("doc_new", json!({"name": "Large"}));
    let n = 20;
    // a plate with holes and a screw from the library, each placed n x n times
    let r = a.ok("component_add", json!({"name": "Plate", "place": false}));
    let plate = r["component"].as_str().unwrap().to_string();
    a.ok("sketch", json!({"component": plate, "plane": "XY", "name": "S", "shapes": [{"type": "rect", "center": [0, 0], "w": 40, "h": 40, "r": 3}, {"type": "circle", "center": [-12, -12], "d": 5.5}, {"type": "circle", "center": [12, 12], "d": 5.5}]}));
    a.ok("feature_add", json!({"component": plate, "type": "extrude", "params": {"profile": "S", "distance": 4}}));
    let screw = a.ok("component_add", json!({"plugin": "screw", "args": {"size": "M5", "length": 12}, "place": false}))["component"].as_str().unwrap().to_string();
    let built = t.elapsed();
    let places = |dz: f64| (0..n * n).map(|i| json!({"at": [(i % n) as f64 * 50.0, (i / n) as f64 * 50.0, dz]})).collect::<Vec<_>>();
    let t = std::time::Instant::now();
    a.ok("instance_add", json!({"component": plate, "places": places(0.0)}));
    a.ok("instance_add", json!({"component": screw, "places": places(4.0)}));
    let placed = t.elapsed();
    let t = std::time::Instant::now();
    let m = a.ok("measure", json!({}));
    let measured = t.elapsed();
    let t = std::time::Instant::now();
    a.ok("params_set", json!({"set": {"x": 1}}));
    let touched = t.elapsed();
    let t = std::time::Instant::now();
    let c = a.ok("check", json!({"interference": false}));
    let checked = t.elapsed();
    let t = std::time::Instant::now();
    let q = a.ok("query", json!({"what": "clearance", "below": 2}));
    let gaps = t.elapsed();
    println!("{} parts: parts built {built:?}, placed {placed:?}, measure {measured:?}, a parameter change {touched:?}, check {checked:?}, clearance {gaps:?}", 2 * n * n);
    assert_eq!(m["bodies"], 2 * n * n);
    assert_eq!(c["ok"], true, "{c}");
    let _ = q;
}

#[test]
fn requirements_for_printing_and_fit() {
    let a = A::new("printfit");
    a.ok("doc_new", json!({"name": "Fit"}));
    a.ok("feature_add", json!({"type": "box", "params": {"size": [20, 20, 10]}}));
    a.ok("feature_add", json!({"type": "box", "params": {"size": [10, 10, 4], "at": [0, 0, 13], "op": "new"}}));
    let r = a.ok("require", json!({"expr": "abs(gap - 3) < 0.01 && abs(overhang - 100) < 0.5"}));
    assert_eq!(r["requirements"][0]["state"], "pass", "{r}");
}

#[test]
fn a_pipe_bends_through_points_in_space() {
    let a = A::new("pipe");
    a.ok("doc_new", json!({"name": "Pipe"}));
    a.ok("params_set", json!({"set": {"run": 100}}));
    // L in space: 100 along X, then 80 up Z; centre line bent with r 20; tube 12 x 1.5
    let r = a.ok("feature_add", json!({"type": "pipe", "params": {"points": [[0, 0, 0], ["run", 0, 0], ["run", 0, 80]], "d": 12, "wall": 1.5, "r": 20}}));
    let pi = std::f64::consts::PI;
    let area = pi * (36.0 - 4.5f64.powi(2));
    // straight runs lose r each, the bend is a quarter of a torus: area x the arc of its centre line
    let len = (100.0 - 20.0) + (80.0 - 20.0) + pi / 2.0 * 20.0;
    near(&r["bodies"][0]["volume"], area * len);
    // a 3D corner (not in one plane with the first) and the default radius
    let r = a.ok("feature_add", json!({"type": "pipe", "params": {"points": [[0, 50, 0], [60, 50, 0], [60, 110, 0], [60, 110, 50]], "d": 8, "op": "new"}}));
    let len = 60.0 + 60.0 + 50.0 - 4.0 * 12.0 + 2.0 * pi / 2.0 * 12.0;
    near(&r["bodies"][1]["volume"], pi * 16.0 * len);
    let e = a.err("feature_add", json!({"type": "pipe", "params": {"points": [[0, 0, 0], [10, 0, 0], [10, 10, 0]], "d": 8, "r": 30, "op": "new"}}));
    assert!(e.contains("too short") && e.contains("make r smaller"), "{e}");
    let e = a.err("feature_add", json!({"type": "pipe", "params": {"points": [[0, 0, 0], [50, 0, 0]], "d": 8, "wall": 4, "op": "new"}}));
    assert!(e.contains("half the diameter"), "{e}");
}

#[test]
fn more_standard_fasteners() {
    let a = A::new("fast");
    a.ok("doc_new", json!({"name": "Fasteners"}));
    let r = a.ok("component_add", json!({"plugin": "screw", "args": {"size": "M5", "length": 12, "head": "button"}}));
    let c = a.ok("measure", json!({"component": r["component"]}));
    // ISO 7380 M5: head 9.5 across, 2.75 high, on a 12 mm shank
    let s = c["size"].as_array().unwrap_or_else(|| panic!("{c}"));
    assert!((s[0].as_f64().unwrap() - 9.5).abs() < 0.01 && (s[2].as_f64().unwrap() - 14.75).abs() < 0.01, "{c}");
}

#[test]
fn an_exploded_view_is_kept_and_drawn() {
    let a = A::new("explode");
    a.ok("doc_new", json!({"name": "Stack"}));
    for (n, x) in [("base", 0), ("lid", 30)] {
        a.ok("component_add", json!({"name": n, "at": [x, 0, 0]}));
        a.ok("feature_add", json!({"component": n, "type": "box", "params": {"size": [20, 20, 20]}}));
    }
    let before = a.ok("drawing", json!({})).to_string();
    // one step per part, pulled from the middle by its own distance: the middles are 30 apart, each moves 15
    let r = a.ok("explode", json!({"name": "apart", "auto": 1}));
    assert_eq!(r["saved"], "apart", "{r}");
    let s = a.ok("explode", json!({"name": "apart"}));
    assert_eq!(s["steps"].as_array().unwrap().len(), 2, "{s}");
    near(&s["moved"]["base"][0], -15.0);
    near(&s["moved"]["lid"][0], 15.0);
    // half way through the first step only the first part has moved, half its way
    let h = a.ok("explode", json!({"name": "apart", "step": 0.5}));
    assert_eq!(h["moved"].as_object().unwrap().len(), 1, "{h}");
    // steps by hand, with names of parts, and a part that is not there
    a.ok("explode", json!({"name": "lift", "steps": [{"parts": ["lid"], "move": [0, 0, 25], "note": "take the lid off"}]}));
    near(&a.ok("explode", json!({"name": "lift"}))["moved"]["lid"][2], 25.0);
    assert!(a.err("explode", json!({"name": "bad", "steps": [{"parts": ["roof"], "move": [0, 0, 1]}]})).contains("Parts: base, lid"));
    // a drawing of the view differs from the assembled one
    let after = a.ok("drawing", json!({"explode": "apart"})).to_string();
    assert_ne!(before, after);
    assert!(a.err("drawing", json!({"explode": "nope"})).contains("Kept: apart, lift"));
    // kept in the file
    let o = a.ok("explode", json!({"action": "list"}));
    assert_eq!(o["explodes"].as_array().unwrap().len(), 2, "{o}");
    a.ok("explode", json!({"action": "delete", "name": "lift"}));
    assert_eq!(a.ok("explode", json!({"action": "list"}))["explodes"].as_array().unwrap().len(), 1);
}

#[test]
fn a_part_is_built_against_its_neighbour_in_the_assembly() {
    let a = A::new("context");
    a.ok("doc_new", json!({"name": "Case"}));
    a.ok("component_add", json!({"name": "base"}));
    a.ok("feature_add", json!({"component": "base", "type": "box", "params": {"size": [40, 40, 10]}}));
    a.ok("component_add", json!({"name": "lid", "at": [0, 0, 30]}));
    a.ok("feature_add", json!({"component": "lid", "type": "box", "params": {"size": [10, 10, 2]}}));
    // the base, seen from the lid: 30 below its origin
    let r = a.ok("reference", json!({"component": "lid", "from": "base"}));
    assert_eq!(r["state"], "ok", "{r}");
    // the lid's own mass leaves the copy out
    near(&a.ok("measure", json!({"component": "lid"}))["volume_mm3"], 200.0);
    let top = a.ok("find_geometry", json!({"component": "lid", "query": {"faces": {"normal": "-Z", "min": "Z"}}}))["found"][0].clone();
    near(&top["center"][2], -30.0);
    // a sketch on the base's top face, as the lid sees it, works like any other face
    let up = a.ok("find_geometry", json!({"component": "lid", "query": {"faces": {"normal": "Z", "max": "Z", "body": "Ref base"}}}))["found"][0]["ref"].clone();
    let k = a.ok("sketch", json!({"component": "lid", "plane": up, "name": "On base", "shapes": [{"type": "circle", "center": [0, 0], "d": 6}]}));
    assert!(k.to_string().contains("On base"), "{k}");
    // the copy cannot be changed here
    let e = a.err("feature_add", json!({"component": "lid", "type": "fillet", "params": {"edges": {"edges": {"body": "Ref base"}}, "r": 1}}));
    assert!(e.contains("reference copied from the assembly"), "{e}");
    // when the base changes, the reference says so and follows on update
    a.ok("instance_edit", json!({"instance": "base", "move": [5, 0, 0]}));
    let l = a.ok("reference", json!({"action": "list"}));
    assert_eq!(l["references"][0]["up_to_date"], false, "{l}");
    assert_eq!(a.ok("reference", json!({"action": "update"}))["updated"], 1);
    assert_eq!(a.ok("reference", json!({"action": "list"}))["references"][0]["up_to_date"], true);
    assert!(a.err("reference", json!({"component": "lid", "from": "lid"})).contains("itself"));
}

#[test]
fn surface_extrude_takes_a_whole_sketch_in_a_list() {
    // the window puts a picked sketch into the curves list; it must not be looked up among body edges
    let a = A::new("surface-list");
    a.ok("doc_new", json!({"name": "Walls"}));
    a.ok("sketch", json!({"plane": "XY", "name": "Base", "shapes": [{"type": "rect", "center": [0, 0], "w": 20, "h": 10}]}));
    for curves in [json!(["Base"]), json!("Base")] {
        let r = a.ok("feature_add", json!({"type": "surface_extrude", "params": {"curves": curves, "distance": 15}}));
        assert_eq!(r["state"], "ok", "{r}");
    }
    let m = a.ok("measure", json!({}));
    near(&m["area_mm2"], 2.0 * 60.0 * 15.0);
}

#[test]
fn surfaces_are_stitched_into_a_solid() {
    let a = A::new("surfaces");
    a.ok("doc_new", json!({"name": "Shell"}));
    a.ok("sketch", json!({"plane": "XY", "name": "Base", "shapes": [{"type": "rect", "center": [0, 0], "w": 20, "h": 10}]}));
    a.ok("sketch", json!({"plane": "XY", "offset": 15, "name": "Top", "shapes": [{"type": "rect", "center": [0, 0], "w": 20, "h": 10}]}));
    let r = a.ok("feature_add", json!({"type": "surface_extrude", "name": "Walls", "params": {"curves": "Base", "distance": 15}}));
    assert_eq!(r["state"], "ok", "{r}");
    let m = a.ok("measure", json!({}));
    near(&m["volume_mm3"], 0.0);
    near(&m["area_mm2"], 60.0 * 15.0);
    // a surface is not a solid to cut or fillet
    let e = a.err("feature_add", json!({"type": "extrude", "params": {"profile": "Top", "distance": 5, "op": "join", "targets": "Walls"}}));
    assert!(e.contains("surface"), "{e}");
    a.ok("feature_add", json!({"type": "patch", "name": "Bottom", "params": {"boundary": "Base"}}));
    a.ok("feature_add", json!({"type": "patch", "name": "Lid", "params": {"boundary": "Top"}}));
    let r = a.ok("feature_add", json!({"type": "stitch", "params": {}}));
    assert_eq!(r["state"], "ok", "{r}");
    let m = a.ok("measure", json!({}));
    assert_eq!(m["bodies"], 1, "{m}");
    near(&m["volume_mm3"], 20.0 * 10.0 * 15.0);
    // and the solid can be modelled again
    let r = a.ok("feature_add", json!({"type": "extrude", "params": {"profile": "Top", "distance": 5, "op": "join"}}));
    assert_eq!(r["state"], "ok", "{r}");
    near(&a.ok("measure", json!({}))["volume_mm3"], 20.0 * 10.0 * 20.0);
}

#[test]
fn a_revolved_or_lofted_sheet_is_thickened() {
    let a = A::new("sheets");
    a.ok("doc_new", json!({"name": "Sheets"}));
    a.ok("sketch", json!({"plane": "XZ", "name": "Wall", "shapes": [{"type": "line", "a": [5, 0], "b": [5, 10], "fixed": true}]}));
    let r = a.ok("feature_add", json!({"type": "surface_revolve", "name": "Tube", "params": {"curves": "Wall", "axis": "Z"}}));
    assert_eq!(r["state"], "ok", "{r}");
    let pi = std::f64::consts::PI;
    near(&a.ok("measure", json!({}))["area_mm2"], 2.0 * pi * 5.0 * 10.0);
    let tube = r["id"].as_str().unwrap().to_string();
    let found = a.ok("find_geometry", json!({"query": {"faces": {"of": tube}}}))["found"].clone();
    let f = found[0]["ref"].clone();
    let r = a.ok("feature_add", json!({"type": "thicken", "params": {"faces": f, "t": 1, "op": "new"}}));
    assert_eq!(r["state"], "ok", "{r}");
    let v = a.ok("measure", json!({}))["volume_mm3"].as_f64().unwrap();
    let (out, inn) = (pi * (36.0 - 25.0) * 10.0, pi * (25.0 - 16.0) * 10.0);
    assert!((v - out).abs() < 0.5 || (v - inn).abs() < 0.5, "{v}");
    // a ruled sheet between two open lines: a 10 x 20 rectangle
    a.ok("sketch", json!({"plane": "XY", "offset": 30, "name": "L1", "shapes": [{"type": "line", "a": [0, 0], "b": [10, 0], "fixed": true}]}));
    a.ok("sketch", json!({"plane": "XY", "offset": 50, "name": "L2", "shapes": [{"type": "line", "a": [0, 0], "b": [10, 0], "fixed": true}]}));
    let r = a.ok("feature_add", json!({"type": "surface_loft", "name": "Sheet", "params": {"sections": ["L1", "L2"], "ruled": true}}));
    assert_eq!(r["state"], "ok", "{r}");
    let d = a.ok("describe", json!({}));
    assert!(d.to_string().contains("a surface"), "{d}");
}

#[test]
fn a_surface_is_trimmed_and_extended() {
    let a = A::new("trim");
    a.ok("doc_new", json!({"name": "Trim"}));
    a.ok("sketch", json!({"plane": "XY", "name": "Edge", "shapes": [{"type": "line", "a": [0, 0], "b": [20, 0], "fixed": true}]}));
    let r = a.ok("feature_add", json!({"type": "surface_extrude", "name": "Wall", "params": {"curves": "Edge", "distance": 30}}));
    let wall = r["id"].as_str().unwrap().to_string();
    near(&a.ok("measure", json!({}))["area_mm2"], 600.0);
    // the plane at z = 10 points up: keep what is above, then with flip what is below
    a.ok("feature_add", json!({"type": "plane", "name": "Cut", "params": {"base": "XY", "offset": 10}}));
    let r = a.ok("feature_add", json!({"type": "trim_surface", "name": "Trim", "params": {"surface": "Wall", "by": "Cut"}}));
    assert_eq!(r["state"], "ok", "{r}");
    let m = a.ok("measure", json!({}));
    near(&m["area_mm2"], 400.0);
    near(&m["min"][2], 10.0);
    let t = r["id"].as_str().unwrap().to_string();
    a.ok("feature_edit", json!({"feature": t, "params": {"flip": true}}));
    let m = a.ok("measure", json!({}));
    near(&m["area_mm2"], 200.0);
    near(&m["max"][2], 10.0);
    // the piece nearest to a point
    a.ok("feature_edit", json!({"feature": t, "params": {"flip": false, "keep": [5, 0, 25]}}));
    near(&a.ok("measure", json!({}))["area_mm2"], 400.0);
    // the cut edge is picked by its face and a point, and extended back down
    let face = format!("{wall}.e1");
    let r = a.ok("feature_add", json!({"type": "extend_surface", "params": {"edges": {"ref": face, "at": [10, 0, 10]}, "distance": 5}}));
    assert_eq!(r["state"], "ok", "{r}");
    let m = a.ok("measure", json!({}));
    near(&m["area_mm2"], 500.0);
    near(&m["min"][2], 5.0);
    // a solid is neither trimmed nor extended
    a.ok("feature_add", json!({"type": "box", "name": "Block", "params": {"size": [5, 5, 5], "op": "new"}}));
    let e = a.err("feature_add", json!({"type": "trim_surface", "params": {"surface": "Block", "by": "Cut"}}));
    assert!(e.contains("not a surface"), "{e}");
}

#[test]
fn chamfer_modes_are_exclusive_and_angle_errors_name_the_angle() {
    let a = A::new("chamfer-modes");
    a.ok("doc_new", json!({"name":"Chamfer modes"}));
    let b = a.ok("feature_add", json!({"type":"box","params":{"size":[20,20,20]}}))["id"].as_str().unwrap().to_string();
    let edge = format!("{b}.left|{b}.top");
    let add = |p: Value| {
        let mut p = p;
        p["edges"] = json!([edge]);
        a.t("feature_add", json!({"type":"chamfer","params":p}))
    };
    assert!(add(json!({"d":1,"d2":50,"angle":30})).unwrap_err().contains("not both"));
    for ang in [0, -1, 120, 180] {
        let error = add(json!({"d":1,"angle":ang})).unwrap_err();
        assert!(error.contains("angle"), "{ang}: {error}");
    }
    let id = add(json!({"d":1,"angle":30})).unwrap()["id"].clone();
    assert!(a.err("feature_edit", json!({"feature":id,"params":{"d2":2}})).contains("not both"));
    a.ok("feature_edit", json!({"feature":id,"params":{"angle":null,"d2":2}}));
    a.ok("feature_edit", json!({"feature":id,"params":{"angle":30,"d2":null}}));
    a.ok("feature_edit", json!({"feature":id,"params":{"angle":null}}));
}

#[test]
fn cam_rejects_open_bends_and_obstructed_bores() {
    let a = A::new("cam-bore-wall");
    let preview = || a.ok("cam", json!({"ops":[{"type":"drill"}],"preview":true}));
    for r in [2, 3] {
        a.ok("doc_new", json!({"name":format!("Open bend R{r}")}));
        a.ok("sketch", json!({"plane":"XY","name":"Path","shapes":[{"type":"polyline","pts":[[0,30],[0,0],[40,0]]}]}));
        a.ok("feature_add", json!({"type":"sheet_metal","params":{"profile":"Path","t":1,"r":r,"width":15}}));
        let v = preview();
        assert_eq!(v["ops"], json!([]), "{v}");
        assert!(v["warnings"].to_string().contains("no vertical holes"), "{v}");
    }
    for (name, x, height) in [("Side breakout", 9, 20), ("Opens only downwards", 0, 8)] {
        a.ok("doc_new", json!({"name":name}));
        a.ok("feature_add", json!({"type":"box","params":{"size":[20,20,20]}}));
        a.ok("feature_add", json!({"type":"cylinder","params":{"at":[x,0,0],"d":6,"h":height,"op":"cut"}}));
        assert_eq!(preview()["ops"], json!([]), "{name}");
    }
    a.ok("doc_new", json!({"name":"Counterbore"}));
    a.ok("feature_add", json!({"type":"box","params":{"size":[20,20,20]}}));
    a.ok("feature_add", json!({"type":"hole","params":{"on":{"faces":{"normal":"Z"}},"at":[[0,0]],"kind":"counterbore","d":4,"head_d":8,"head_depth":2}}));
    let v = preview();
    assert_eq!(v["ops"].as_array().unwrap().len(), 2, "{v}");
    assert!(v["ops"].as_array().unwrap().iter().all(|op| op["holes"] == 1), "{v}");
    for (d, depth) in [(4, None), (6, Some(8))] {
        a.ok("doc_new", json!({"name":format!("Bored block {d}")}));
        a.ok("feature_add", json!({"type":"box","params":{"size":[20,20,20]}}));
        assert_eq!(preview()["ops"], json!([]));
        let mut p = json!({"on":{"faces":{"normal":"Z"}},"at":[[0,0]],"d":d});
        if let Some(depth) = depth { p["depth"] = json!(depth); }
        a.ok("feature_add", json!({"type":"hole","params":p}));
        let v = preview();
        assert_eq!(v["ops"][0]["holes"], 1, "{v}");
        assert!(v["ops"][0]["tool"].as_str().unwrap().contains(&format!("⌀{d} mm")), "{v}");
        a.ok("sketch", json!({"plane":"XY","offset":25,"name":"Cover","shapes":[{"type":"rect","center":[0,0],"w":6,"h":6}]}));
        a.ok("feature_add", json!({"type":"extrude","params":{"profile":"Cover","distance":2,"op":"new"}}));
        assert_eq!(preview()["ops"], json!([]), "a separate solid blocks the approach");
    }
}

#[test]
fn a_part_is_milled_into_gcode() {
    let a = A::new("cam");
    a.ok("doc_new", json!({"name": "Plate"}));
    // 60 x 40 x 20 with its base centred on the origin, a 20 x 16 pocket 5 deep and a 5 mm hole through
    a.ok(
        "feature_add",
        json!({"type": "box", "params": {"size": [60, 40, 20]}}),
    );
    a.ok("sketch", json!({"plane": "XY", "offset": 20, "name": "P", "shapes": [{"type": "rect", "center": [-10, 0], "w": 20, "h": 16}]}));
    a.ok(
        "feature_add",
        json!({"type": "extrude", "params": {"profile": "P", "distance": 5, "op": "cut"}}),
    );
    a.ok("feature_add", json!({"type": "hole", "params": {"on": {"faces": {"normal": "Z"}}, "at": [[20, 0]], "d": 5}}));
    let found = a.ok(
        "find_geometry",
        json!({"query": {"faces": {"normal": "Z"}}}),
    )["found"]
        .clone();
    let floor_ref = found
        .as_array()
        .unwrap()
        .iter()
        .find(|f| {
            f["center"][2]
                .as_f64()
                .is_some_and(|z| (z - 15.0).abs() < 1e-6)
        })
        .map(|f| f["ref"].clone())
        .unwrap_or_else(|| panic!("{found}"));
    let pts = |r: &Value, k: &str| -> Vec<[f64; 3]> {
        r["paths"][k]
            .as_array()
            .unwrap()
            .iter()
            .flat_map(|c| {
                c.as_array()
                    .unwrap()
                    .chunks(3)
                    .map(|p| {
                        [
                            p[0].as_f64().unwrap(),
                            p[1].as_f64().unwrap(),
                            p[2].as_f64().unwrap(),
                        ]
                    })
                    .collect::<Vec<_>>()
            })
            .collect()
    };

    // the pocket: the centre of a 6 mm tool keeps 3 mm from the walls and goes down to the floor in 3 levels
    let r = a.ok("cam", json!({"ops": [{"type": "pocket", "faces": floor_ref, "tool": 6, "stepdown": 2}], "preview": true}));
    let c = pts(&r, "cut");
    assert!(!c.is_empty(), "{r}");
    for p in &c {
        assert!(
            p[0] >= -20.0 + 3.0 - 1e-2
                && p[0] <= 0.0 - 3.0 + 1e-2
                && p[1].abs() <= 8.0 - 3.0 + 1e-2,
            "{p:?} is outside the pocket"
        );
    }
    // heights the tool travels at, not just plunges from
    let mut at: std::collections::BTreeMap<i64, usize> = Default::default();
    for p in &c {
        *at.entry((p[2] * 1000.0).round() as i64).or_default() += 1;
    }
    let levels: Vec<i64> = at.iter().filter(|x| *x.1 > 4).map(|x| *x.0).collect();
    assert_eq!(levels, vec![15000, 17000, 19000], "{at:?}");

    // the profile runs 3 mm outside the part, down to its bottom
    let r = a.ok(
        "cam",
        json!({"ops": [{"type": "profile", "tool": 6, "stepdown": 7}], "preview": true}),
    );
    let c = pts(&r, "cut");
    let lowest = c.iter().map(|p| p[2]).fold(f64::MAX, f64::min);
    near(&json!(lowest), 0.0);
    let bottom: Vec<_> = c.iter().filter(|p| p[2].abs() < 1e-6).collect();
    near(
        &json!(bottom.iter().map(|p| p[0]).fold(f64::MAX, f64::min)),
        -33.0,
    );
    near(
        &json!(bottom.iter().map(|p| p[1]).fold(f64::MIN, f64::max)),
        23.0,
    );

    // facing takes the 1 mm of stock on top off in one level
    let r = a.ok(
        "cam",
        json!({"ops": [{"type": "face", "tool": 20}], "preview": true}),
    );
    let c = pts(&r, "cut");
    assert!(
        c.iter()
            .all(|p| (p[2] - 20.0).abs() < 1e-6 || (p[2] - 22.0).abs() < 1e-6),
        "{r}"
    );
    // it goes down outside the stock
    let first = c.iter().find(|p| (p[2] - 20.0).abs() < 1e-6).unwrap();
    assert!(
        first[0].abs() > 30.0 + 9.9 || first[1].abs() > 20.0 + 9.9,
        "{first:?}"
    );

    // drilling: a canned cycle for LinuxCNC, plain moves for GRBL; through holes go past the bottom by the tip
    let ops = json!([{"type": "face", "tool": 20}, {"type": "pocket", "faces": floor_ref, "tool": 6}, {"type": "profile", "tool": 6}, {"type": "drill", "peck": 3}]);
    let r = a.ok(
        "cam",
        json!({"ops": ops, "post": "linuxcnc", "gcode": true}),
    );
    let g = r["gcode"].as_str().unwrap();
    // the pocket and the profile share the 6 mm mill
    assert!(
        g.contains("G98 G83") && g.contains("T3 M6 (5 mm drill)") && !g.contains("T4"),
        "{g}"
    );
    assert_eq!(r["ops"].as_array().unwrap().len(), 4, "{r}");
    assert!(r["minutes"].as_f64().unwrap() > 0.5, "{r}");
    let r = a.ok("cam", json!({"ops": ops, "post": "grbl", "gcode": true}));
    let g = r["gcode"].as_str().unwrap();
    assert!(!g.contains("G83") && g.contains("M0 (T2"), "{g}");
    // zero on the stock top: the hole's bottom is 21 + 1.5 below it
    assert!(g.contains("Z-22.5"), "{g}");

    // a kept program runs by name
    a.ok(
        "cam",
        json!({"action": "save", "name": "Plate", "ops": ops, "post": "fanuc"}),
    );
    let r = a.ok("cam", json!({"name": "Plate", "gcode": true}));
    assert!(r["gcode"].as_str().unwrap().starts_with("%\nO1000"), "{r}");
    assert_eq!(
        a.ok("cam", json!({"action": "list"}))["programs"][0]["ops"],
        4
    );
    // a tool too big for the pocket says so
    let r = a.ok(
        "cam",
        json!({"ops": [{"type": "pocket", "faces": floor_ref, "tool": 30}]}),
    );
    assert!(
        r["warnings"][0].as_str().unwrap().contains("does not fit"),
        "{r}"
    );
}

#[test]
fn a_part_is_dragged_the_way_its_joint_lets_it() {
    let a = A::new("drag");
    a.ok("doc_new", json!({"name": "Hinge"}));
    let b = a.ok("component_add", json!({"name": "Base"}));
    a.ok("feature_add", json!({"component": "Base", "type": "box", "params": {"size": [60, 40, 10]}}));
    a.ok("feature_add", json!({"component": "Base", "type": "hole", "params": {"on": {"faces": {"normal": "Z"}}, "at": [[20, 0]], "screw": "M6"}}));
    a.ok("instance_edit", json!({"instance": b["instance"], "fixed": true}));
    a.ok("component_add", json!({"name": "Arm"}));
    a.ok("feature_add", json!({"component": "Arm", "type": "box", "params": {"size": [50, 12, 5], "at": [20, 0, 0]}}));
    a.ok("feature_add", json!({"component": "Arm", "type": "hole", "params": {"on": {"faces": {"normal": "Z"}}, "at": [[0, 0]], "screw": "M6"}}));
    let edge = |side: &str| json!({"edges": {"type": "circle", (side): "Z"}});
    a.ok("joint_add", json!({"type": "revolute", "a": {"on": "Base", "ref": edge("max")}, "b": {"on": "Arm", "ref": edge("min")}, "name": "pin"}));
    // the far end of the arm, pulled a quarter turn round the pin
    let r = a.ok("instance_drag", json!({"instance": "Arm", "from": [50, 0, 12], "to": [20, 30, 12]}));
    let g = r["values"]["rot"].as_f64().unwrap();
    assert!((g.abs() - 90.0).abs() < 0.5, "{r}");
    near(&r["at"][0], 20.0);
    near(&r["at"][1], 30.0);
    near(&r["at"][2], 12.0);
    // pulled up, it stays on the pin
    let r = a.ok("instance_drag", json!({"instance": "Arm", "from": r["at"], "ray": {"o": [20, 30, 100], "d": [0, 0, -1]}}));
    near(&r["at"][2], 12.0);
    assert!(a.err("instance_drag", json!({"instance": "Base", "from": [0, 0, 10], "to": [10, 0, 10]})).contains("fixed"));
    // a loose part goes where it is pulled
    let l = a.ok("component_add", json!({"name": "Loose"}));
    a.ok("feature_add", json!({"component": "Loose", "type": "box", "params": {"size": [5, 5, 5]}}));
    let r = a.ok("instance_drag", json!({"instance": l["instance"], "from": [0, 0, 5], "to": [10, 0, 5]}));
    assert_eq!(r["moved"], "free");
}

#[test]
fn dragging_a_rigid_tip_drives_its_slide_and_commits_one_undo() {
    let a = A::new("drag-chain");
    let d = a.ok("doc_new", json!({"name":"Drag chain"}))["doc"].clone();
    for name in ["Base", "Carriage", "Tip"] {
        a.ok("component_add", json!({"name":name}));
        a.ok("feature_add", json!({"component":name,"type":"box","params":{"size":[8,8,2]}}));
    }
    a.ok("instance_edit", json!({"instance":"Base","fixed":true}));
    let slider = a.ok("joint_add", json!({"name":"Travel","type":"slider","a":{"on":"Base","ref":"YZ"},"b":{"on":"Carriage","ref":"YZ"},"flip":true,"limits":{"z":[-3,10]}}))["id"].clone();
    a.ok("joint_add", json!({"type":"rigid","a":{"on":"Carriage","ref":"origin"},"b":{"on":"Tip","ref":"origin"},"flip":true,"offset":[0,0,8]}));
    let before = a.e.doc(d.as_str().unwrap()).unwrap().snap().rev;
    let pull = json!({"instance":"Tip","from":[0,0,8],"to":[50,100,8]});
    let mut preview = pull.clone();
    preview["preview"] = json!(true);
    let r = a.ok("instance_drag", preview);
    near(&r["at"][0], 10.0);
    near(&r["at"][1], 0.0);
    near(&r["at"][2], 8.0);
    assert_eq!(r["values"]["z"], json!(10.0), "{r}");
    assert!(r["poses"].is_object(), "{r}");
    assert_eq!(a.e.doc(d.as_str().unwrap()).unwrap().snap().rev, before, "preview wrote the document");
    let mut commit = pull;
    commit["revision"] = r["revision"].clone();
    let r = a.ok("instance_drag", commit.clone());
    near(&r["at"][0], 10.0);
    assert!(a.err("instance_drag", commit).contains("changed during the drag"));
    // Reversing immediately from the real limited position moves just two
    // millimetres. Each physical grab, even a rapid one, is a separate undo.
    let r = a.ok("instance_drag", json!({"instance":"Tip","from":r["at"],"to":[8,0,8]}));
    near(&r["at"][0], 8.0);
    let z = || {
        let s = a.e.doc(d.as_str().unwrap()).unwrap().snap();
        s.view.comps["root"].joints.iter().find(|j| Some(j.id.as_str()) == slider.as_str()).unwrap().p.get("z").and_then(Value::as_f64).unwrap_or(0.0)
    };
    near(&json!(z()), 8.0);
    a.ok("undo", json!({}));
    near(&json!(z()), 10.0);
    a.ok("undo", json!({}));
    near(&json!(z()), 0.0);
    a.ok("undo", json!({"redo":true}));
    near(&json!(z()), 10.0);
    let path = a.dir.join("dragged.tenon");
    a.ok("doc_save", json!({"path":path}));
    a.ok("doc_close", json!({"doc":d}));
    a.ok("doc_open", json!({"path":path}));
    near(&json!(z()), 10.0);
}

#[test]
fn independent_slides_share_a_diagonal_drag_and_the_commit_matches_preview() {
    let a = A::new("diagonal-drag");
    let d = a.ok("doc_new", json!({"name":"Cross slides"}))["doc"].clone();
    for name in ["Base", "Carriage", "Head"] {
        a.ok("component_add", json!({"name":name}));
        a.ok("feature_add", json!({"component":name,"type":"box","params":{"size":[8,8,2]}}));
    }
    a.ok("instance_edit", json!({"instance":"Base","fixed":true}));
    a.ok("joint_add", json!({"name":"X slide","type":"slider","a":{"on":"Base","ref":"YZ"},"b":{"on":"Carriage","ref":"YZ"},"flip":true,"limits":{"z":[-20,20]}}));
    a.ok("joint_add", json!({"name":"Y slide","type":"slider","a":{"on":"Carriage","ref":"Y"},"b":{"on":"Head","ref":"Y"},"flip":true,"limits":{"z":[-15,15]}}));
    let state = || a.e.doc(d.as_str().unwrap()).unwrap().snap();
    let before = state();
    let mut args = json!({"instance":"Head","from":[0,0,2],"ray":{"o":[8,10,100],"d":[0,0,-1]},"preview":true});
    let preview = a.ok("instance_drag", args.clone());
    near(&preview["at"][0], 8.0);
    near(&preview["at"][1], 10.0);
    near(&preview["at"][2], 2.0);
    assert_eq!(preview["joints"].as_object().unwrap().len(), 2);
    assert_eq!(before.rev, state().rev);
    args["preview"] = json!(false);
    args["revision"] = preview["revision"].clone();
    let saved = a.ok("instance_drag", args);
    assert_eq!(preview["at"], saved["at"]);
    let after = state();
    assert_eq!(saved["committed_revision"], json!(after.rev));
    assert_eq!(preview["poses"], json!(after.placed["root"].xf));
    let head = after.view.instance("Head").unwrap().id.clone();
    let base = after.view.instance("Base").unwrap().id.clone();
    assert_eq!(after.placed["root"].xf[&base], before.placed["root"].xf[&base]);
    a.ok("undo", json!({}));
    assert_eq!(state().placed["root"].xf[&head], before.placed["root"].xf[&head]);
    a.ok("undo", json!({"redo":true}));
    assert_eq!(state().placed["root"].xf[&head], after.placed["root"].xf[&head]);
    let limited = a.ok("instance_drag", json!({"instance":"Head","from":saved["at"],"ray":{"o":[-50,-40,100],"d":[0,0,-1]}}));
    near(&limited["at"][0], -20.0);
    near(&limited["at"][1], -15.0);
    let r = a.ok("instance_drag", json!({"instance":"Head","from":limited["at"],"ray":{"o":[-10,0,100],"d":[1,0,0]}}));
    near(&r["at"][0], -20.0); // ray parallel to X: its depth is not observable
    near(&r["at"][1], 0.0);
}

#[test]
fn cylindrical_stops_do_not_spend_movement_on_the_other_freedom() {
    let a = A::new("cylinder-stop-intent");
    let d = a.ok("doc_new", json!({"name":"Cylinder stop"}))["doc"].clone();
    for name in ["Base", "Arm"] { a.ok("component_add", json!({"name":name})); }
    a.ok("instance_edit", json!({"instance":"Base","fixed":true}));
    let j = a.ok("joint_add", json!({"type":"cylindrical","a":{"on":"Base","ref":"XY"},"b":{"on":"Arm","ref":"XY"},"flip":true,
        "limits":{"rot":[-30,55],"z":[-5,14]}}))["id"].clone();
    let before = a.e.doc(d.as_str().unwrap()).unwrap().snap().rev;
    let pull = |p: [f64;3], preview: bool| a.ok("instance_drag", json!({"instance":"Arm","from":[18,-4,19.2],"preview":preview,
        "ray":{"o":[p[0]+100.0,p[1]-100.0,p[2]+80.0],"d":[-1,1,-0.8]}}));
    for (travel, expected) in [(7.,7.), (30.,14.), (-25.,-5.)] {
        let q = pull([18.,-4.,19.2+travel], true);
        near(&q["at"][0],18.); near(&q["at"][1],-4.); near(&q["at"][2],19.2+expected);
        assert!(q["values"]["rot"].as_f64().unwrap_or(0.0).abs() < 1e-6, "{q}");
    }
    assert_eq!(a.e.doc(d.as_str().unwrap()).unwrap().snap().rev, before);
    let at = pull([18.,-4.,49.2], false);
    near(&at["at"][2], 33.2);
    a.ok("undo", json!({}));
    // A real mixed gesture keeps both degrees; an angular stop never
    // creates axial movement just to get closer to the pointer.
    let g = 30_f64.to_radians();
    let point = [18.0*g.cos()+4.0*g.sin(), 18.0*g.sin()-4.0*g.cos(), 19.2];
    let mixed = pull([point[0],point[1],point[2]+8.0],true);
    near(&mixed["values"]["rot"],30.); near(&mixed["values"]["z"],8.);
    a.ok("joint_edit", json!({"joint":j,"limits":{"rot":[-30,15],"z":[-5,14]}}));
    let limited = pull(point, true);
    near(&limited["values"]["rot"],15.);
    near(&limited["at"][2],19.2);
}

#[test]
fn cylindrical_drag_respects_independent_angle_and_travel_limits() {
    let a = A::new("drag-cylinder");
    a.ok("doc_new", json!({"name":"Cylindrical drag"}));
    for name in ["Base", "Shaft"] { a.ok("component_add", json!({"name":name})); }
    a.ok("instance_edit", json!({"instance":"Base","fixed":true}));
    let joint = a.ok("joint_add", json!({"type":"cylindrical","a":{"on":"Base","ref":"origin"},"b":{"on":"Shaft","ref":"origin"},"flip":true,"limits":{"z":[-4,9],"rot":[-30,45]}}))["id"].clone();
    let r = a.ok("instance_drag", json!({"instance":"Shaft","from":[12,0,2],"to":[0,12,52]}));
    near(&r["values"]["rot"], 45.0);
    near(&r["values"]["z"], 9.0);
    near(&r["at"][0], 12.0 / 2.0_f64.sqrt());
    near(&r["at"][1], 12.0 / 2.0_f64.sqrt());
    near(&r["at"][2], 11.0);
    let theta = 35.0_f64.to_radians();
    let point = [12.0 * theta.cos(), 12.0 * theta.sin(), 4.0];
    let moved = a.ok("instance_drag", json!({"instance":"Shaft","from":r["at"],"ray":{"o":[point[0]-30.0,point[1]+60.0,point[2]+100.0],"d":[0.3,-0.6,-1.0]}}));
    near(&moved["values"]["rot"], 35.0);
    near(&moved["values"]["z"], 2.0);
    a.ok("joint_edit", json!({"joint":joint,"rot":45}));

    assert!(a.err("joint_edit", json!({"joint":joint,"limits":{"z":[10,2]}})).contains("minimum motion limit"));
    assert!(a.err("joint_edit", json!({"joint":joint,"limits":{"x":[1,2]}})).contains("no 'x' motion"));
    a.ok("joint_edit", json!({"joint":joint,"type":"revolute","limits":{"rot":[null,60]}}));
    let r = a.ok("instance_drag", json!({"instance":"Shaft","from":[8.485281374,8.485281374,2],"to":[-12,0,20]}));
    near(&r["values"]["rot"], 60.0);
    near(&r["at"][2], 2.0);
}

#[test]
fn surfaces_are_offset_and_their_joins_graded() {
    let a = A::new("offsetsurf");
    a.ok("doc_new", json!({"name": "Shells"}));
    a.ok("sketch", json!({"plane": "XY", "name": "Edge", "shapes": [{"type": "line", "a": [0, 0], "b": [20, 0], "fixed": true}]}));
    a.ok("feature_add", json!({"type": "surface_extrude", "name": "Wall", "params": {"curves": "Edge", "distance": 30}}));
    let r = a.ok("feature_add", json!({"type": "offset_surface", "params": {"surface": "Wall", "distance": 3}}));
    assert_eq!(r["state"], "ok", "{r}");
    let m = a.ok("measure", json!({}));
    near(&m["area_mm2"], 1200.0);
    assert!((m["max"][1].as_f64().unwrap() - m["min"][1].as_f64().unwrap() - 3.0).abs() < 1e-3, "{m}");
    a.ok("feature_edit", json!({"feature": r["id"], "params": {"keep": false}}));
    near(&a.ok("measure", json!({}))["area_mm2"], 600.0);
    // a solid: its box edges are corners, the fillet meets its faces tangent with a jump in curvature
    a.ok("doc_new", json!({"name": "Block"}));
    let b = a.ok("feature_add", json!({"type": "box", "params": {"size": [20, 20, 20]}}));
    a.ok("feature_add", json!({"type": "fillet", "params": {"edges": format!("{0}.front|{0}.top", b["id"].as_str().unwrap()), "r": 4}}));
    let q = a.ok("query", json!({"what": "continuity"}));
    assert_eq!(q["counts"]["G1"], 2, "{q}");
    assert!(q["counts"]["G0"].as_u64().unwrap() >= 9, "{q}");
    near(&q["edges"][0]["radius_min"], 4.0);
}

#[test]
fn drawings_give_each_chamfer_and_radius_once() {
    let a = A::new("drawonce");
    let svg = |a: &A| a.ok("drawing", json!({}))["svg"].as_str().unwrap().to_string();
    let count = |s: &str, t: &str| s.matches(&format!(">{t}<")).count();
    // a plate chamfered all round its top: four chamfer faces, one note for all of them
    a.ok("doc_new", json!({"name": "Plate"}));
    let p = a.ok("feature_add", json!({"type": "box", "params": {"size": [120, 80, 12]}}))["id"].as_str().unwrap().to_string();
    a.ok("feature_add", json!({"type": "chamfer", "params": {"edges": {"of": format!("{p}.top")}, "d": 1}}));
    a.ok("sketch", json!({"name": "P", "plane": format!("{p}.top"), "shapes": [{"type": "rect", "center": [20, 10], "w": 40, "h": 30, "r": 5}]}));
    a.ok("feature_add", json!({"type": "extrude", "params": {"profile": "P", "distance": 5, "op": "cut"}}));
    let s = svg(&a);
    assert_eq!(count(&s, "4x 1\u{d7}45\u{b0}"), 1, "one chamfer note for the sheet");
    assert!(!s.contains("2x 1\u{d7}45\u{b0}"), "no partial counts on other views");
    assert_eq!(count(&s, "4x R5"), 1, "the pocket corners once");
    // a turned shaft: its chamfer is one cone, though the views show it as two lines
    a.ok("doc_new", json!({"name": "Shaft"}));
    a.ok("sketch", json!({"name": "S", "plane": "XZ", "shapes": [{"type": "polyline", "closed": true, "pts": [[0, 0], [15, 0], [15, 20], [10, 20], [10, 120], [6, 124], [6, 150], [0, 150]]}]}));
    a.ok("feature_add", json!({"type": "revolve", "params": {"profile": "S", "axis": "Z"}}));
    let s = svg(&a);
    assert_eq!(count(&s, "4\u{d7}45\u{b0}"), 1, "{}", s.matches("45\u{b0}").count());
    assert!(!s.contains("2x 4\u{d7}45\u{b0}"));
}

#[test]
fn drawings_name_threaded_holes() {
    let a = A::new("drawthread");
    a.ok("doc_new", json!({"name": "Flange"}));
    let id = a.ok("feature_add", json!({"type": "box", "params": {"size": [100, 60, 12]}}))["id"].as_str().unwrap().to_string();
    a.ok("feature_add", json!({"type": "hole", "params": {"on": format!("{id}.top"), "at": [[30, 15], [-30, 15]], "thread": "M8x1"}}));
    a.ok("feature_add", json!({"type": "hole", "params": {"on": format!("{id}.top"), "at": [[30, -15]], "screw": "1/4-20 UNC", "fit": "tap"}}));
    a.ok("feature_add", json!({"type": "hole", "params": {"on": format!("{id}.top"), "at": [[-30, -15]], "screw": "M5"}}));
    a.ok("feature_add", json!({"type": "hole", "params": {"on": format!("{id}.top"), "at": [[0, 0]], "screw": "G1/2"}}));
    let svg = a.ok("drawing", json!({}))["svg"].as_str().unwrap().to_string();
    for t in ["2x M8x1", "1/4-20 UNC", "\u{2300}5.5", "G1/2"] {
        assert!(svg.contains(t), "{t} missing");
    }
    assert!(!svg.contains("\u{2300}7<") && !svg.contains("\u{2300}19<"), "tapped holes keep their drill size off the note");
}

#[test]
fn drawings_name_taper_and_modelled_threads() {
    let a = A::new("drawtaper");
    a.ok("doc_new", json!({"name": "Manifold"}));
    let id = a.ok("feature_add", json!({"type": "box", "params": {"size": [100, 60, 30]}}))["id"].as_str().unwrap().to_string();
    a.ok("feature_add", json!({"type": "hole", "params": {"on": format!("{id}.top"), "at": [[-25, 0]], "thread": "1/2 NPT", "depth": 25}}));
    a.ok("feature_add", json!({"type": "hole", "params": {"on": format!("{id}.top"), "at": [[25, 0]], "thread": "Rc1/2", "depth": 25}}));
    a.ok("feature_add", json!({"type": "hole", "params": {"on": format!("{id}.top"), "at": [[0, 15]], "thread": "M8", "modeled": true, "depth": 15}}));
    let svg = a.ok("drawing", json!({}))["svg"].as_str().unwrap().to_string();
    for t in ["1/2 NPT", "Rc 1/2", "M8"] {
        assert!(svg.contains(t), "{t} missing");
    }
}

#[test]
fn drawings_carry_tolerances_datums_and_a_detail() {
    let a = A::new("drawgdt");
    a.ok("doc_new", json!({"name": "Plate"}));
    let id = a.ok("feature_add", json!({"type": "box", "params": {"size": [80, 50, 10]}}))["id"].as_str().unwrap().to_string();
    a.ok("feature_add", json!({"type": "hole", "params": {"on": format!("{id}.top"), "at": [[20, 15], [-20, 15]], "d": 6}}));
    let r = a.ok("drawing", json!({
        "dim_tol": 0.1, "hole_fit": "H7", "roughness": 3.2,
        "datums": [{"label": "A", "face": format!("{id}.bottom")}],
        "gdt": [{"symbol": "flatness", "value": 0.05, "face": format!("{id}.top")}, {"symbol": "parallelism", "value": 0.02, "datum": "A", "face": format!("{id}.top")}],
        "detail": {"at": [40, 25, 10], "radius": 6, "scale": 2}
    }));
    let svg = r["svg"].as_str().unwrap();
    for t in ["80 \u{b1}0.1", "H7", "Ra 3.2", ">A<", ">0.05<", ">0.02<", "B (", ">B<"] {
        assert!(svg.contains(t), "{t} missing");
    }
    if let Ok(p) = std::env::var("TENON_DRAWING_OUT") {
        std::fs::write(p, svg).unwrap();
    }
    assert!(a.err("drawing", json!({"gdt": [{"symbol": "wobble", "value": 1, "at": [0, 0, 0]}]})).contains("unknown tolerance symbol"));
    assert!(a.err("drawing", json!({"gdt": [{"symbol": "position", "value": 0.1, "at": [0, 0, 0]}]})).contains("datum"));
    assert!(a.err("drawing", json!({"detail": {"at": [500, 500, 500], "radius": 2}})).contains("catches nothing"));
    assert!(a.err("drawing", json!({"section": "XZ", "detail": {"at": [0, 0, 0]}})).contains("two drawings"));
}

#[test]
fn a_held_part_has_natural_frequencies() {
    let a = A::new("modes");
    a.ok("doc_new", json!({"name": "Beam"}));
    let id = a.ok("feature_add", json!({"type": "box", "params": {"size": [100, 10, 8]}}))["id"].as_str().unwrap().to_string();
    a.ok("component_edit", json!({"material": "steel"}));
    let held = json!([{"faces": {"faces": {"min": "X"}}}]);
    let r = a.ok("analyze", json!({"supports": held, "modes": 2, "picture": false}));
    let f: Vec<f64> = r["frequencies_hz"].as_array().unwrap().iter().map(|x| x.as_f64().unwrap()).collect();
    // a steel cantilever 100 x 10 x 8: 668 and 835 Hz by beam theory
    assert!((f[0] / 668.4 - 1.0).abs() < 0.06 && (f[1] / 835.5 - 1.0).abs() < 0.06, "{f:?}");
    assert_eq!(a.ok("analyze", json!({"mode": 2}))["frequency_hz"].as_f64().unwrap(), f[1]);
    assert!(a.err("analyze", json!({"mode": 5})).contains("1 to 2"));
    assert!(a.err("analyze", json!({"modes": 2})).contains("support"));
    let _ = id;
}

#[test]
fn a_broken_stl_is_repaired_into_a_solid() {
    let a = A::new("stlfix");
    // a 20 mm cube as ASCII STL: one side has a missing triangle, another a triangle turned inside out
    let p: Vec<[f32; 3]> = (0..8).map(|i| [(i & 1) as f32 * 20.0, (i >> 1 & 1) as f32 * 20.0, (i >> 2 & 1) as f32 * 20.0]).collect();
    let q = [[0, 2, 3, 1], [4, 5, 7, 6], [0, 1, 5, 4], [2, 6, 7, 3], [0, 4, 6, 2], [1, 3, 7, 5]];
    let mut t: Vec<[usize; 3]> = q.iter().flat_map(|f| [[f[0], f[1], f[2]], [f[0], f[2], f[3]]]).collect();
    t.remove(11);
    t[3] = [t[3][0], t[3][2], t[3][1]];
    let mut s = String::from("solid broken\n");
    for k in &t {
        s += "facet normal 0 0 0\nouter loop\n";
        k.iter().for_each(|i| s += &format!("vertex {} {} {}\n", p[*i][0], p[*i][1], p[*i][2]));
        s += "endloop\nendfacet\n";
    }
    s += "endsolid broken\n";
    let f = a.dir.join("broken.stl");
    std::fs::write(&f, s).unwrap();
    let r = a.ok("import_file", json!({"path": f, "new_doc": true}));
    let notes = r["notes"].to_string();
    assert!(notes.contains("1 hole filled") && notes.contains("1 triangle turned"), "{r}");
    let m = a.ok("measure", json!({}));
    assert!((m["volume_mm3"].as_f64().unwrap() - 8000.0).abs() < 1.0, "{m}");
    // without repair it stays a mesh
    let r = a.ok("import_file", json!({"path": f, "new_doc": true, "repair": false}));
    assert!(r["notes"].to_string().contains("not a closed surface"), "{r}");
}

#[test]
fn heat_flows_through_a_part() {
    let a = A::new("heat");
    a.ok("doc_new", json!({"name": "Bar"}));
    a.ok("feature_add", json!({"type": "box", "params": {"size": [100, 10, 10]}}));
    a.ok("component_edit", json!({"material": "aluminium"}));
    // 200 W/(m K): 0.2 W/(mm K) * 100 mm² * 80 K / 100 mm = 16 W
    let r = a.ok("analyze", json!({"heat": true, "supports": [{"faces": {"faces": {"min": "X"}}, "temperature": 100}, {"faces": {"faces": {"max": "X"}}, "temperature": 20}], "picture": false}));
    let w = r["heat_out_w"].as_array().unwrap().iter().map(|x| x.as_f64().unwrap()).collect::<Vec<_>>();
    assert!((w[1] - 16.0).abs() < 0.3 && (w[0] + 16.0).abs() < 0.3, "{r}");
    assert!((r["max_temperature_c"].as_f64().unwrap() - 100.0).abs() < 0.5 && (r["min_temperature_c"].as_f64().unwrap() - 20.0).abs() < 0.5, "{r}");
    // 2 W into one end, the rest in still air at 20 °C
    let r = a.ok("analyze", json!({"heat": true, "supports": [{"faces": {"faces": {"not": {"max": "X"}}}, "air": true}], "loads": [{"faces": {"faces": {"max": "X"}}, "watts": 2}], "save": "warm"}));
    assert!(r["max_temperature_c"].as_f64().unwrap() > 20.0 + 2.0 / (10.0 * 0.0041) * 0.9, "{r}");
    assert!(r["colors"].as_str().unwrap().contains("coolest"));
    assert!(a.err("analyze", json!({"heat": true, "supports": [{"faces": {"faces": {"min": "X"}}}]})).contains("temperature"));
    assert!(a.err("analyze", json!({"heat": true, "loads": [{"faces": {"faces": {"min": "X"}}, "watts": 1}]})).contains("air"));
    // a kept heat study runs again as heat
    assert!(a.ok("analyze", json!({"study": "warm", "picture": false}))["max_temperature_c"].is_number());
}

#[test]
fn a_long_analysis_can_be_watched_and_stopped() {
    let a = std::sync::Arc::new(A::new("jobs"));
    let d = a.ok("doc_new", json!({"name": "Plate"}))["doc"].as_str().unwrap().to_string();
    a.ok("feature_add", json!({"type": "box", "params": {"size": [200, 100, 5]}}));
    a.ok("component_edit", json!({"material": "steel"}));
    assert_eq!(a.ok("jobs", json!({"doc": d}))["running"], json!([]));
    let b = a.clone();
    let t = std::thread::spawn(move || b.err("analyze", json!({"supports": [{"faces": {"faces": {"min": "X"}}}], "loads": [{"faces": {"faces": {"max": "X"}}, "force": 10}], "quality": "fine", "picture": false})));
    // wait for it to be under way, then stop it
    let mut seen = json!([]);
    for _ in 0..600 {
        seen = a.ok("jobs", json!({"doc": d}))["running"].clone();
        if seen.as_array().unwrap().iter().any(|j| j["rounds"].as_u64().unwrap_or(0) > 0) {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    assert_eq!(seen[0]["what"], "strength", "{seen}");
    assert_eq!(a.ok("jobs", json!({"doc": d, "stop": true}))["stopped"], 1);
    assert!(t.join().unwrap().contains("stopped"));
    assert_eq!(a.ok("jobs", json!({"doc": d}))["running"], json!([]));
}

#[test]
fn an_animation_is_kept_with_eased_keys() {
    let a = A::new("animation");
    a.ok("doc_new", json!({"name": "Show"}));
    for (n, x) in [("base", 0), ("lid", 30)] {
        a.ok("component_add", json!({"name": n, "at": [x, 0, 0]}));
        a.ok("feature_add", json!({"component": n, "type": "box", "params": {"size": [20, 20, 20]}}));
    }
    // a turntable goes once round: the last key is 360 degrees on from the first
    let r = a.ok("animation", json!({"name": "spin", "preset": "turntable", "seconds": 4}));
    assert_eq!(r["saved"], "spin", "{r}");
    let s = a.ok("animation", json!({"name": "spin"}));
    let k = s["keys"].as_array().unwrap();
    assert_eq!((k.len(), s["seconds"].as_f64()), (2, Some(4.0)), "{s}");
    near(&json!(k[1]["yaw"].as_f64().unwrap() - k[0]["yaw"].as_f64().unwrap()), 360.0);
    assert_eq!(k[0]["ease"], "linear");
    // keys by hand, out of order, by named views: the camera takes the short way round
    a.ok("animation", json!({"name": "apart", "seconds": 3, "keys": [{"t": 3, "view": "iso2", "explode": 0}, {"t": 0, "view": "iso", "explode": 0}, {"t": 1.5, "view": [0, -1, 0.2], "explode": 1.2, "size": 80}]}));
    let s = a.ok("animation", json!({"name": "apart"}));
    let k = s["keys"].as_array().unwrap();
    assert_eq!(k.iter().map(|x| x["t"].as_f64().unwrap()).collect::<Vec<_>>(), vec![0.0, 1.5, 3.0]);
    near(&k[0]["yaw"], -45.0);
    near(&k[1]["yaw"], -90.0);
    near(&k[2]["yaw"], -135.0);
    assert_eq!((k[1]["size"].as_f64(), k[1]["explode"].as_f64()), (Some(80.0), Some(1.2)));
    // what is wrong is said
    assert!(a.err("animation", json!({"name": "x", "seconds": 2, "keys": [{"t": 5}]})).contains("outside 0..2"));
    assert!(a.err("animation", json!({"name": "x", "keys": [{"t": 0, "view": "sideways"}]})).contains("unknown view"));
    assert!(a.err("animation", json!({"name": "x", "preset": "motion"})).contains("motion study"));
    assert!(a.err("animation", json!({"name": "nope"})).contains("Kept: spin, apart"));
    // listed, deleted
    assert_eq!(a.ok("animation", json!({}))["animations"].as_array().unwrap().len(), 2);
    a.ok("animation", json!({"action": "delete", "name": "spin"}));
    assert_eq!(a.ok("animation", json!({"action": "list"}))["animations"].as_array().unwrap().len(), 1);
    // a render from the window is written where people chose; nothing but pictures and videos
    let p = std::env::temp_dir().join(format!("tenon-media-{}.png", std::process::id()));
    let w = a.ok("media_save", json!({"path": p, "data": "data:image/png;base64,iVBORw0KGgo="}));
    assert_eq!(std::fs::read(&p).unwrap(), b"\x89PNG\r\n\x1a\n");
    assert_eq!(w["kb"], 1);
    let _ = std::fs::remove_file(&p);
    assert!(a.err("media_save", json!({"path": "/tmp/x.sh", "data": "aGk="})).contains("pictures and videos only"));
    // the window sends the document it works on with every call
    a.ok("media_save", json!({"doc": "Show", "path": p, "data": "aGk="}));
    let _ = std::fs::remove_file(&p);
}

#[test]
fn point_on_slot_keeps_its_region() {
    let a = A::new("slotpoint");
    a.ok("doc_new", json!({"name": "S"}));
    let r = a.ok("sketch", json!({"plane": "XY", "name": "K", "shapes": []}));
    let k = r["id"].as_str().unwrap().to_string();
    let r = a.ok("sketch_edit", json!({"sketch": k, "add": [{"type": "slot", "a": [0, 0], "b": [20, 0], "w": 6, "dims": false}]}));
    assert_eq!(r["regions"].as_array().unwrap().len(), 1, "{r}");
    let ids: Vec<String> = r["added"][0].as_array().unwrap().iter().map(|x| x.as_str().unwrap().to_string()).collect();
    // a point on the arc, on the straight side and at a joint between them
    for (p, on) in [([23.0, 0.0], ids[1].clone()), ([22.93, 0.61], ids[1].clone()), ([10.0, 3.0], ids[2].clone()), ([12.0, 2.98], ids[2].clone()), ([20.0, -3.0], format!("{}.b", ids[0])), ([-2.95, 0.4], ids[3].clone())] {
        let r = a.ok("sketch_edit", json!({"sketch": k, "add": [{"type": "point", "p": p, "dims": false}], "constrain": [{"type": "coincident", "of": ["$1", on]}]}));
        assert_eq!(r["regions"].as_array().map(|x| x.len()), Some(1), "point at {p:?}: {r}");
    }
}

#[test]
fn points_dragged_along_a_slot_keep_its_region() {
    let a = A::new("slotfuzz");
    a.ok("doc_new", json!({"name": "S"}));
    let k = a.ok("sketch", json!({"plane": "XY", "name": "K", "shapes": []}))["id"].as_str().unwrap().to_string();
    let r = a.ok("sketch_edit", json!({"sketch": k, "add": [{"type": "slot", "a": [-25, -15], "b": [25, -15], "w": 20, "dims": false}]}));
    let ids: Vec<String> = r["added"][0].as_array().unwrap().iter().map(|x| x.as_str().unwrap().to_string()).collect();
    let mut bad = vec![];
    for i in 0..24 {
        let t = i as f64 * 0.37;
        let (p, on) = match i % 4 {
            0 => ([35.0 + 0.3 * t.sin(), -15.0 + 9.7 * t.cos()], ids[1].clone()),
            1 => ([-20.0 + 2.0 * t, -5.0 + 0.2 * t.sin()], ids[2].clone()),
            2 => ([-35.0 - 0.3 * t.sin(), -15.0 + 9.7 * t.cos()], ids[3].clone()),
            _ => ([-20.0 + 2.0 * t, -25.0 + 0.2 * t.cos()], ids[0].clone()),
        };
        let r = a.ok("sketch_edit", json!({"sketch": k, "add": [{"type": "point", "p": p, "dims": false}]}));
        let pt = r["added"][0][0].as_str().unwrap().to_string();
        let r = a.t("sketch_edit", json!({"sketch": k, "constrain": [{"type": "coincident", "of": [pt, on]}]}));
        let Ok(r) = r else { continue };
        if r["regions"].as_array().map(|x| x.len()) != Some(1) {
            bad.push(format!("add {i}: {}", r["regions"]));
        }
        let r = a.ok("sketch_edit", json!({"sketch": k, "drag": {"point": pt, "to": [p[0] + 3.0, p[1] + 2.0]}}));
        if r["regions"].as_array().map(|x| x.len()) != Some(1) {
            bad.push(format!("drag {i}: {}", r["regions"]));
        }
    }
    assert!(bad.is_empty(), "{bad:?}");
}

#[test]
fn polygon_sides_and_slot_moves_undo_cleanly() {
    let a = A::new("polysides");
    a.ok("doc_new", json!({"name": "S"}));
    let k = a.ok("sketch", json!({"plane": "XY", "name": "K", "shapes": []}))["id"].as_str().unwrap().to_string();
    let count = |a: &A| { let r = a.ok("sketch_get", json!({"sketch": k})); (r["entities"].as_object().unwrap().len(), r["constraints"].as_object().unwrap().len(), r["dof"].as_u64().unwrap()) };
    let r = a.ok("sketch_edit", json!({"sketch": k, "add": [{"type": "polygon", "center": [0, 0], "n": 6, "d": 20, "dims": false}]}));
    let g = a.ok("sketch_get", json!({"sketch": k}))["entities"][r["added"][0][0].as_str().unwrap()]["group"]["id"].as_str().unwrap().to_string();
    let hex = count(&a);
    assert_eq!(hex.2, 4);
    a.ok("sketch_edit", json!({"sketch": k, "sides": {"shape": g, "n": 8}}));
    let oct = count(&a);
    assert_eq!((oct.0, oct.2), (9, 4), "{oct:?}");
    a.ok("sketch_edit", json!({"sketch": k, "add": [{"type": "slot", "a": [40, 0], "b": [60, 0], "w": 6, "dims": false}]}));
    let slot = count(&a);
    assert_eq!(slot.2, 9);
    let sg = a.ok("sketch_get", json!({"sketch": k}))["entities"].as_object().unwrap().values().find(|e| e["group"]["shape"] == "slot").unwrap()["group"]["id"].as_str().unwrap().to_string();
    a.ok("sketch_edit", json!({"sketch": k, "drag": {"point": format!("g:{sg}"), "to": [5, 5]}}));
    assert_eq!(count(&a), slot);
    a.ok("undo", json!({}));
    assert_eq!(count(&a), slot, "undo the move");
    a.ok("undo", json!({}));
    assert_eq!(count(&a), oct, "undo the slot");
    a.ok("undo", json!({}));
    assert_eq!(count(&a), hex, "undo the sides");
}

/// End points of the polylines drawn in one colour.
fn svg_lines(svg: &str, colour: &str) -> Vec<[f64; 4]> {
    svg.lines()
        .filter(|l| l.starts_with("<polyline") && l.contains(&format!("stroke=\"{colour}\"")))
        .filter_map(|l| {
            let p = l.split("points=\"").nth(1)?.split('"').next()?;
            let q: Vec<f64> = p.split([' ', ',']).filter_map(|x| x.parse().ok()).collect();
            Some([q[0], q[1], q[q.len() - 2], q[q.len() - 1]])
        })
        .collect()
}

#[test]
fn assembly_drawings_carry_balloons_numbered_as_the_parts_list() {
    let a = A::new("balloons");
    a.ok("doc_new", json!({"name": "Stand"}));
    let part = |n: &str, at: Value, f: Value, m: &str| {
        a.ok("component_add", json!({"name": n, "at": at, "material": m}));
        a.ok("feature_add", json!({"component": n, "type": f["type"], "params": f["params"]}));
    };
    part("base", json!([0, 0, 0]), json!({"type": "box", "params": {"size": [80, 50, 10]}}), "steel");
    part("post", json!([-25, 0, 10]), json!({"type": "cylinder", "params": {"d": 10, "h": 40}}), "aluminium");
    a.ok("instance_add", json!({"component": "post", "at": [25, 0, 10]}));
    part("cap", json!([0, 0, 50]), json!({"type": "box", "params": {"size": [70, 20, 6]}}), "PLA");
    let bom = a.ok("bom", json!({}));
    let parts = bom["parts"].as_array().unwrap();
    assert_eq!(parts.len(), 3, "{bom}");
    let item = |n: &str| parts.iter().find(|p| p["name"] == n).unwrap()["item"].as_u64().unwrap();
    // numbered as they first appear in the assembly
    assert_eq!((item("base"), item("post"), item("cap")), (1, 2, 3), "{bom}");
    assert_eq!(parts.iter().find(|p| p["name"] == "post").unwrap()["quantity"], 2);

    let r = a.ok("drawing", json!({"balloons": true, "bom_table": true}));
    let svg = r["svg"].as_str().unwrap();
    assert_eq!(svg.matches("class=\"balloon\"").count(), 3, "{r:#}");
    let b = r["balloons"].as_array().unwrap();
    assert_eq!(b.len(), 3, "{r}");
    for x in b {
        assert_eq!(x["item"].as_u64().unwrap(), item(x["name"].as_str().unwrap()), "{x}");
        assert!(svg.contains(&format!("data-item=\"{}\"", x["item"])), "{x}");
    }
    for t in [">Qty<", ">Material<", ">aluminium<", ">post<"] {
        assert!(svg.contains(t), "{t} missing");
    }
    if let Ok(p) = std::env::var("TENON_DRAWING_OUT") {
        std::fs::write(p, svg).unwrap();
    }
    // by hand, on the front view, and the mistakes said in words
    let r = a.ok("drawing", json!({"balloons": [{"component": "cap", "view": "front"}, {"component": "post", "view": "front", "at": [25, 0, 30]}]}));
    assert_eq!(r["balloons"].as_array().unwrap().len(), 2, "{r}");
    assert!(r["balloons"].to_string().contains("\"view\":\"front\""), "{r}");
    assert!(a.err("drawing", json!({"balloons": [{"component": "lid"}]})).contains("base, post, cap"));
    assert!(a.err("drawing", json!({"balloons": [{"component": "cap", "view": "back"}]})).contains("front, top, side or iso"));
    assert!(a.err("drawing", json!({"balloons": "some"})).contains("\"auto\""));
    // layers of their own in DXF, and the PDF still comes out
    let p = a.dir.join("stand.dxf");
    a.ok("drawing", json!({"balloons": "auto", "centerlines": true, "path": p}));
    let d = std::fs::read_to_string(&p).unwrap();
    for l in ["2\nBALLOON\n", "2\nCENTER\n", "8\nBALLOON\n", "8\nCENTER\n"] {
        assert!(d.contains(l), "{l:?} missing in the DXF");
    }
    let p = a.dir.join("stand.pdf");
    a.ok("drawing", json!({"balloons": true, "bom_table": true, "path": p}));
    assert!(std::fs::read(&p).unwrap().starts_with(b"%PDF"));
}

#[test]
fn assembly_drawing_sets_give_every_part_a_sheet() {
    let a = A::new("drawset");
    a.ok("doc_new", json!({"name": "Stand"}));
    let part = |n: &str, at: Value, f: Value| {
        a.ok("component_add", json!({"name": n, "at": at, "material": "steel"}));
        a.ok("feature_add", json!({"component": n, "type": f["type"], "params": f["params"]}))["id"].as_str().unwrap().to_string()
    };
    let base = part("base", json!([0, 0, 0]), json!({"type": "box", "params": {"size": [80, 50, 10]}}));
    a.ok("feature_add", json!({"component": "base", "type": "hole", "params": {"on": format!("{base}.top"), "at": [[-25, 0], [25, 0]], "d": 6}}));
    part("post", json!([-25, 0, 10]), json!({"type": "cylinder", "params": {"d": 10, "h": 40}}));
    a.ok("instance_add", json!({"component": "post", "at": [25, 0, 10]}));
    let r = a.ok("drawing", json!({"set": true}));
    let sheets = r["sheets"].as_array().unwrap();
    assert_eq!(sheets.len(), 3, "{r:#}");
    let s0 = sheets[0]["svg"].as_str().unwrap();
    assert!(s0.contains("class=\"balloon\"") && s0.contains(">Qty<"), "the assembly sheet carries balloons and the parts list");
    assert!(s0.contains("1/3"), "sheet numbers");
    assert_eq!(sheets[1]["title"], "1. base");
    assert_eq!(sheets[2]["title"], "2. post");
    let s2 = sheets[2]["svg"].as_str().unwrap();
    assert!(s2.contains("qty 2") && s2.contains("3/3"), "the part sheet says how many and which sheet");
    // the base sheet places its holes from the edges: 15 and 65 along 80
    let s1 = sheets[1]["svg"].as_str().unwrap();
    for t in [">15<", ">65<", ">0<"] {
        assert!(s1.contains(t), "{t} missing on the part sheet");
    }
    assert!(!s0.contains(">65<"), "no hole positions on the assembly sheet");
    // where the posts stand on the base: 10 and 60 along x, 20 along y, on top of it at 10
    for t in [">10<", ">60<", ">20<", ">50<"] {
        assert!(s0.contains(t), "{t}: the assembly sheet places its parts");
    }
    if let Ok(p) = std::env::var("TENON_DRAWING_SET") {
        for (i, x) in sheets.iter().enumerate() {
            std::fs::write(format!("{p}-{i}.svg"), x["svg"].as_str().unwrap()).unwrap();
        }
    }
    // a PDF with a page per sheet, SVG files numbered
    let p = a.dir.join("stand.pdf");
    a.ok("drawing", json!({"set": true, "path": p}));
    let pdf = String::from_utf8_lossy(&std::fs::read(&p).unwrap()).to_string();
    assert!(pdf.contains("/Count 3"), "three pages");
    let p = a.dir.join("stand.svg");
    let r = a.ok("drawing", json!({"set": true, "path": p}));
    assert_eq!(r["paths"].as_array().unwrap().len(), 3, "{r}");
    assert!(a.dir.join("stand-3.svg").exists());
    // a part alone stays one sheet; positions can be turned off
    let one = a.ok("drawing", json!({"component": "base", "set": true}));
    assert!(one["svg"].as_str().unwrap().contains(">65<"));
    assert!(!a.ok("drawing", json!({"component": "base", "ordinates": false}))["svg"].as_str().unwrap().contains(">65<"));
    assert!(a.err("drawing", json!({"set": "yes"})).contains("true or false"));
    assert!(a.err("drawing", json!({"path": a.dir.join("x.png")})).contains(".pdf, .svg or .dxf"));
}

#[test]
fn part_drawings_give_every_size_once() {
    let a = A::new("ordinates");
    a.ok("doc_new", json!({"name": "Bracket"}));
    let add = |t: &str, p: Value| a.ok("feature_add", json!({"type": t, "params": p}))["id"].as_str().unwrap().to_string();
    let b = add("box", json!({"size": [80, 50, 10]}));
    let t = add("box", json!({"size": [15, 50, 40], "op": "join"}));
    add("box", json!({"at": [-25, 5, 4], "size": [20, 20, 6], "op": "cut"}));
    add("hole", json!({"on": format!("{b}.top"), "at": [[25, -15], [25, 15]], "d": 6.6}));
    add("fillet", json!({"edges": [format!("{b}.front|{b}.right"), format!("{b}.back|{b}.right")], "r": 5}));
    add("chamfer", json!({"edges": [format!("{t}.left|{t}.top")], "d": 2}));
    let svg = a.ok("drawing", json!({}))["svg"].as_str().unwrap().to_string();
    if let Ok(p) = std::env::var("TENON_DRAWING_ORD") {
        std::fs::write(p, &svg).unwrap();
    }
    let n = |t: &str| svg.matches(&format!(">{t}<")).count();
    // x: pocket 5..25, the upright 32.5..47.5, holes at 65, overall 80; y: pocket 20..40, holes 10 and 40, overall 50;
    // z: pocket floor 4, plate 10, top 40
    for t in ["5", "25", "32.5", "47.5", "65", "80", "20", "50", "4"] {
        assert_eq!(n(t), 1, "{t} once");
    }
    assert_eq!((n("10"), n("40")), (2, 2), "10 and 40 once as y and once as z");
    for t in ["2x \u{2300}6.6", "2x R5", "2\u{d7}45\u{b0}"] {
        assert_eq!(n(t), 1, "note {t}");
    }
    // the far end of the chamfer, the fillet ends and the hole edges are said by their notes
    for t in ["34.5", "38", "75", "61.7", "68.3"] {
        assert_eq!(n(t), 0, "{t} is not a size of its own");
    }
    // a turned part: steps from the bottom, diameters as notes, the one under the shoulder too
    a.ok("doc_new", json!({"name": "Shaft"}));
    add("cylinder", json!({"d": 20, "h": 30}));
    add("cylinder", json!({"d": 12, "h": 20, "at": [0, 0, 30], "op": "join"}));
    add("cylinder", json!({"d": 8, "h": 10, "at": [0, 0, -10], "op": "join"}));
    let svg = a.ok("drawing", json!({}))["svg"].as_str().unwrap().to_string();
    let n = |t: &str| svg.matches(&format!(">{t}<")).count();
    for t in ["10", "40", "60", "\u{2300}8", "\u{2300}12", "\u{2300}20"] {
        assert_eq!(n(t), 1, "{t} once");
    }
}

#[test]
fn hole_patterns_are_placed_by_their_pitch() {
    let a = A::new("patterns");
    let add = |t: &str, p: Value| a.ok("feature_add", json!({"type": t, "params": p}))["id"].as_str().unwrap().to_string();
    // a grid of 4 by 3 holes: the first hole placed, then 3×50 and 2×30
    a.ok("doc_new", json!({"name": "Grid"}));
    let b = add("box", json!({"size": [200, 100, 10]}));
    let at: Vec<Value> = [-75, -25, 25, 75].iter().flat_map(|x| [-30, 0, 30].map(|y| json!([x, y]))).collect();
    add("hole", json!({"on": format!("{b}.top"), "at": at, "d": 8}));
    let svg = a.ok("drawing", json!({}))["svg"].as_str().unwrap().to_string();
    if let Ok(p) = std::env::var("TENON_DRAWING_GRID") {
        std::fs::write(p, &svg).unwrap();
    }
    let n = |t: &str| svg.matches(&format!(">{t}<")).count();
    for t in ["3\u{d7}50 (=150)", "2\u{d7}30 (=60)", "12x \u{2300}8", "25", "20", "200", "100"] {
        assert_eq!(n(t), 1, "{t} once");
    }
    for t in ["75", "125", "175", "50", "80"] {
        assert_eq!(n(t), 0, "{t}: the pitch places that hole");
    }
    // six holes on a circle round a bore: EQS and the diameter of the circle, no position per hole
    a.ok("doc_new", json!({"name": "Flange"}));
    let c = add("cylinder", json!({"d": 120, "h": 10}));
    let at: Vec<Value> = (0..6).map(|i| { let t = (i as f64 * 60f64).to_radians(); json!([40.0 * t.cos(), 40.0 * t.sin()]) }).collect();
    add("hole", json!({"on": format!("{c}.top"), "at": at, "d": 10}));
    add("hole", json!({"on": format!("{c}.top"), "at": [[0, 0]], "d": 30}));
    let svg = a.ok("drawing", json!({}))["svg"].as_str().unwrap().to_string();
    if let Ok(p) = std::env::var("TENON_DRAWING_PCD") {
        std::fs::write(p, &svg).unwrap();
    }
    let n = |t: &str| svg.matches(&format!(">{t}<")).count();
    for t in ["6x \u{2300}10 EQS", "\u{2300}80", "\u{2300}30", "\u{2300}120"] {
        assert_eq!(n(t), 1, "{t} once");
    }
    for t in ["20", "40", "100", "25.36", "94.64"] {
        assert_eq!(n(t), 0, "{t}: the circle of holes places that hole");
    }
}

#[test]
fn scattered_holes_go_in_a_hole_table() {
    let a = A::new("holetable");
    a.ok("doc_new", json!({"name": "Plate"}));
    let b = a.ok("feature_add", json!({"type": "box", "params": {"size": [300, 200, 8]}}))["id"].as_str().unwrap().to_string();
    // 26 holes with no pattern, each at its own x and y: too many single positions for a band
    let at: Vec<Value> = (0..26).map(|i| json!([-130 + i * 10 + (i * 7) % 5, -85 + (i * 37) % 170])).collect();
    a.ok("feature_add", json!({"type": "hole", "params": {"on": format!("{b}.top"), "at": at, "d": 5}}));
    a.ok("feature_add", json!({"type": "hole", "params": {"on": format!("{b}.top"), "at": [[60, 60]], "d": 12}}));
    let svg = a.ok("drawing", json!({}))["svg"].as_str().unwrap().to_string();
    if let Ok(p) = std::env::var("TENON_DRAWING_HOLES") {
        std::fs::write(p, &svg).unwrap();
    }
    let n = |t: &str| svg.matches(&format!(">{t}<")).count();
    // the large hole is A1, the small ones B1..B26, each labelled on the view and listed in the table
    assert_eq!(n("A1"), 2, "A1 on the view and in the table");
    assert_eq!(n("B26"), 2);
    assert_eq!(n("B27"), 0);
    assert_eq!(n("\u{2300}5"), 26, "the size of each row");
    assert_eq!(n("26x \u{2300}5"), 0, "no leader repeats the size the table gives");
    // the outline is still placed on the view
    assert_eq!(n("300"), 1);
    assert_eq!(n("200"), 1);
}

#[test]
fn small_features_of_a_large_part_get_detail_views() {
    let a = A::new("autodetail");
    a.ok("doc_new", json!({"name": "Bed"}));
    let b = a.ok("feature_add", json!({"type": "box", "params": {"size": [2000, 800, 40]}}))["id"].as_str().unwrap().to_string();
    // a few small holes in one corner: specks at the scale of the sheet
    a.ok("feature_add", json!({"type": "hole", "params": {"on": format!("{b}.top"), "at": [[900, 350], [920, 350], [900, 330]], "d": 4}}));
    a.ok("feature_add", json!({"type": "hole", "params": {"on": format!("{b}.top"), "at": [[-600, 0]], "d": 60}}));
    let r = a.ok("drawing", json!({}));
    let svg = r["svg"].as_str().unwrap().to_string();
    if let Ok(p) = std::env::var("TENON_DRAWING_DETAIL") {
        std::fs::write(p, &svg).unwrap();
    }
    let n = |t: &str| svg.matches(&format!(">{t}<")).count();
    let scale = r["scale"].as_str().unwrap().to_string();
    assert!(n(&format!("B ({})", "2:1")) + n("B (1:1)") + n("B (5:1)") + n("B (4:1)") == 1, "one detail B, sheet {scale}");
    assert_eq!(n("B"), 1, "the circle on the view is lettered B");
    // the size of the small holes is on the detail, once; the large hole keeps its note on the view
    assert_eq!(n("3x \u{2300}4"), 1);
    assert_eq!(n("\u{2300}60"), 1);
    // none when told so
    let svg = a.ok("drawing", json!({"details": false}))["svg"].as_str().unwrap().to_string();
    assert!(!svg.contains(">B<"));
    assert!(a.err("drawing", json!({"details": "yes"})).contains("true or false"));
    // the same small fillet at every corner: one detail per view that shows it, not one per corner
    a.ok("doc_new", json!({"name": "Lid"}));
    let b = a.ok("feature_add", json!({"type": "box", "params": {"size": [2000, 800, 40]}}))["id"].as_str().unwrap().to_string();
    a.ok("feature_add", json!({"type": "fillet", "params": {"edges": {"of": format!("{b}.top")}, "r": 2}}));
    let svg = a.ok("drawing", json!({}))["svg"].as_str().unwrap().to_string();
    if let Ok(p) = std::env::var("TENON_DRAWING_DETAIL2") {
        std::fs::write(p, &svg).unwrap();
    }
    let n = |t: &str| svg.matches(&format!(">{t}<")).count();
    assert!((1..=2).contains(&(n("B") + n("C") + n("D"))), "a detail per view at most");
    assert_eq!(n("E"), 0);
}

#[test]
fn part_drawings_have_axes_and_centre_marks() {
    let a = A::new("axes");
    a.ok("doc_new", json!({"name": "Flange"}));
    let id = a.ok("feature_add", json!({"type": "box", "params": {"size": [80, 50, 10]}}))["id"].as_str().unwrap().to_string();
    a.ok("feature_add", json!({"type": "hole", "params": {"on": format!("{id}.top"), "at": [[25, 0]], "d": 8}}));
    a.ok("feature_add", json!({"type": "cylinder", "params": {"d": 20, "h": 30, "at": [-20, 0, 10]}}));
    let r = a.ok("drawing", json!({}));
    let svg = r["svg"].as_str().unwrap();
    if let Ok(p) = std::env::var("TENON_DRAWING_OUT2") {
        std::fs::write(p, svg).unwrap();
    }
    let scale: f64 = {
        let s = r["scale"].as_str().unwrap();
        let (x, y) = s.split_once(':').unwrap();
        x.parse::<f64>().unwrap() / y.parse::<f64>().unwrap()
    };
    let centre = svg_lines(svg, "#3b6fd0");
    let long = |l: &[f64; 4]| (l[2] - l[0]).hypot(l[3] - l[1]);
    // the axis of the boss in the front view runs 2.5 mm past both ends
    assert!(centre.iter().any(|l| (l[0] - l[2]).abs() < 1e-3 && (long(l) - (30.0 * scale + 5.0)).abs() < 0.05), "no axis of the boss: {centre:?}");
    // the hole through the plate seen from the front: 10 mm and the overrun
    assert!(centre.iter().any(|l| (l[0] - l[2]).abs() < 1e-3 && (long(l) - (10.0 * scale + 5.0)).abs() < 0.05), "no axis of the hole: {centre:?}");
    // a cross on the hole and on the boss in the top view
    assert!(centre.iter().filter(|l| (l[1] - l[3]).abs() < 1e-3).count() >= 2, "{centre:?}");
    // none when asked so
    let r = a.ok("drawing", json!({"centerlines": false}));
    assert!(svg_lines(r["svg"].as_str().unwrap(), "#3b6fd0").is_empty());
    assert!(a.err("drawing", json!({"centerlines": "yes"})).contains("true or false"));
}

// --- references keep their history key and signature (decisions/0019)

fn edges_of(a: &A, doc: &str) -> Vec<tenon_kernel::Edge> {
    let snap = a.e.doc(doc).unwrap().snap();
    snap.results["root"].state.bodies.iter().flat_map(|b| b.shape.topo().edges.clone()).collect()
}
fn param(a: &A, doc: &str, f: &str, k: &str) -> Value {
    let snap = a.e.doc(doc).unwrap().snap();
    snap.view.comps["root"].features.iter().find(|x| x.id == f).unwrap().p[k].clone()
}

#[test]
fn references_keep_history_key_and_signature() {
    let a = A::new("pins");
    let doc = a.ok("doc_new", json!({"name": "D"}))["doc"].as_str().unwrap().to_string();
    a.ok("params_set", json!({"set": {"t": 5}}));
    // a "D": both side edges lie between the line and the arc faces and differ only by #1/#2
    a.ok("sketch", json!({"plane": "XY", "name": "D", "shapes": [{"type": "line", "a": [0, 0], "b": [20, 10]}, {"type": "arc", "a": [20, 10], "mid": [15, -5], "b": [0, 0]}]}));
    let ex = a.ok("feature_add", json!({"type": "extrude", "params": {"profile": "D", "distance": "t"}}))["id"].as_str().unwrap().to_string();
    let side: Vec<_> = edges_of(&a, &doc).into_iter().filter(|e| e.name.contains('#') && e.hist.is_some()).collect();
    assert_eq!(side.len(), 2, "{side:?}");
    let at0 = side.iter().find(|e| e.mid.x.abs() < 1e-6).unwrap().clone();
    let other = side.iter().find(|e| e.mid.x.abs() > 1.0).unwrap().clone();
    assert!(at0.hist.as_deref().unwrap().starts_with(&format!("{ex}.")));
    let fl = a.ok("feature_add", json!({"type": "fillet", "params": {"edges": [at0.name], "r": 1}}))["id"].as_str().unwrap().to_string();
    // the string became a reference with the history key and the signature of the edge it found
    let e = param(&a, &doc, &fl, "edges");
    assert_eq!(e[0]["ref"], json!(at0.name), "{e}");
    assert_eq!(e[0]["hist"], json!(at0.hist), "{e}");
    assert_eq!(e[0]["sig"]["len"], json!(5.0), "{e}");
    assert_eq!(e[0]["sig"]["dir"], json!([0.0, 0.0, 1.0]), "{e}");
    // a change of size brings the signature up to date
    a.ok("params_set", json!({"set": {"t": 8}}));
    assert_eq!(param(&a, &doc, &fl, "edges")[0]["sig"]["len"], json!(8.0));
    // describe shows the name, not the object
    let t = a.ok("describe", json!({}))["text"].as_str().unwrap_or_default().to_string();
    assert!(t.contains(&at0.name), "{t}");
    // undo takes back an edit even though the engine then pinned the edges it wrote
    a.ok("feature_edit", json!({"feature": fl, "params": {"edges": [other.name]}}));
    assert_eq!(param(&a, &doc, &fl, "edges")[0]["hist"], json!(other.hist));
    a.ok("undo", json!({}));
    let e = param(&a, &doc, &fl, "edges");
    assert_eq!(e[0]["ref"], json!(at0.name), "{e}");
    assert_eq!(e[0]["hist"], json!(at0.hist), "{e}");
}

#[test]
fn a_change_that_loses_a_reference_says_so() {
    let a = A::new("lost");
    let doc = a.ok("doc_new", json!({"name": "L"}))["doc"].as_str().unwrap().to_string();
    a.ok("sketch", json!({"plane": "XY", "name": "R", "shapes": [{"type": "rect", "corner": [0, 0], "w": 40, "h": 30}]}));
    a.ok("sketch", json!({"plane": "XY", "name": "C", "shapes": [{"type": "circle", "center": [0, 0], "d": 20}]}));
    let ex = a.ok("feature_add", json!({"type": "extrude", "params": {"profile": "R", "distance": 10}}))["id"].as_str().unwrap().to_string();
    let e = edges_of(&a, &doc).into_iter().find(|e| e.name.ends_with(&format!("|{ex}.end")) && e.mid.x > 39.0).unwrap();
    let ch = a.ok("feature_add", json!({"type": "chamfer", "params": {"edges": [e.name], "d": 1}}))["id"].as_str().unwrap().to_string();
    let r = a.ok("feature_edit", json!({"feature": ex, "params": {"profile": "C"}}));
    let notes = r["references"].as_array().unwrap_or_else(|| panic!("{r}"));
    let m = notes[0].as_str().unwrap();
    assert!(m.starts_with(&format!("chamfer {ch}: edge {} is lost (last at [40, 15, 10]); nearest: ", e.name)), "{m}");
    assert!(m.ends_with("Set edges to the right one."), "{m}");
    let t = a.ok("describe", json!({}))["text"].as_str().unwrap_or_default().to_string();
    assert!(t.contains("is lost (last at"), "{t}");
}

#[test]
fn kept_measurements_follow_the_model() {
    let a = A::new("measures");
    a.ok("doc_new", json!({"name": "Measured"}));
    a.ok("params_set", json!({"set": {"thick": 5}}));
    a.ok("sketch", json!({"plane": "XY", "name": "Base", "shapes": [{"type": "rect", "center": [0, 0], "w": 60, "h": 40}]}));
    let plate = a.ok("feature_add", json!({"type": "extrude", "params": {"profile": "Base", "distance": "thick"}}))["id"].as_str().unwrap().to_string();
    let r = a.ok("measure", json!({"a": format!("{plate}.end"), "b": format!("{plate}.start"), "keep": "t"}));
    near(&r["value"], 5.0);
    assert_eq!(r["kind"], "distance", "{r}");
    assert_eq!(r["use"], "m.t", "{r}");
    // a change of size changes the value
    a.ok("params_set", json!({"set": {"thick": 8}}));
    let l = a.ok("params_set", json!({}));
    assert_eq!(l["measurements"][0]["state"], "ok", "{l}");
    near(&l["measurements"][0]["value"], 8.0);
    // a parameter and a feature after the plate use it
    a.ok("params_set", json!({"set": {"boss": "m.t * 2"}}));
    a.ok("sketch", json!({"plane": "XY", "name": "Boss", "shapes": [{"type": "circle", "center": [0, 0], "d": 10}]}));
    let boss = a.ok("feature_add", json!({"type": "extrude", "params": {"profile": "Boss", "distance": "boss"}}))["id"].as_str().unwrap().to_string();
    near(&a.ok("measure", json!({}))["size"][2], 16.0);
    let r = a.ok("require", json!({"expr": "m.t == 8 && boss == 16"}));
    assert_eq!(r["requirements"][0]["state"], "pass", "{r}");
    a.ok("params_set", json!({"set": {"thick": 6}}));
    near(&a.ok("measure", json!({}))["size"][2], 12.0);
    // the plate measured by its own thickness is a circle, and says so
    let e = a.err("feature_edit", json!({"feature": plate, "params": {"distance": "m.t + 1"}}));
    assert!(e.contains("circular reference") && e.contains("m.t"), "{e}");
    // a measurement of the boss is lost when the boss goes, and the document still builds
    a.ok("measure", json!({"a": format!("{boss}.end"), "kind": "area", "keep": "top"}));
    a.ok("params_set", json!({"set": {"boss": 4}}));
    a.ok("feature_delete", json!({"features": [boss]}));
    let l = a.ok("params_set", json!({}));
    let top = l["measurements"].as_array().unwrap().iter().find(|m| m["name"] == "top").unwrap().clone();
    assert_eq!(top["state"], "lost", "{l}");
    near(&a.ok("measure", json!({}))["size"][2], 6.0);
    // bad names and removal
    assert!(a.err("measure", json!({"a": format!("{plate}.end"), "keep": "a.b"})).contains("cannot be a measurement name"));
    a.ok("params_set", json!({"set": {"m.top": null}}));
    assert!(a.err("params_set", json!({"set": {"m.t": 3}})).contains("kept measurement"));
    assert_eq!(a.ok("params_set", json!({}))["measurements"].as_array().unwrap().len(), 1);
}

#[test]
fn a_pattern_says_which_positions_cut_nothing() {
    let a = A::new("pattern-miss");
    a.ok("doc_new", json!({"name": "Plate"}));
    let p = a.ok("feature_add", json!({"type": "box", "params": {"size": [60, 40, 10]}}))["id"].as_str().unwrap().to_string();
    a.ok("sketch", json!({"name": "P", "plane": format!("{p}.top"), "shapes": [{"type": "rect", "center": [0, -4], "w": 10, "h": 5}]}));
    let c = a.ok("feature_add", json!({"type": "extrude", "params": {"profile": "P", "distance": 4, "op": "cut"}}))["id"].as_str().unwrap().to_string();
    // 8 mm apart all three pockets fit; 15 mm apart the third starts beyond the edge
    let ok = a.ok("feature_add", json!({"type": "pattern_linear", "params": {"features": [c.clone()], "dir": "Y", "count": 3, "spacing": 8}}));
    assert!(ok["warnings"].as_array().is_none_or(|w| w.iter().all(|x| !x.as_str().unwrap().contains("positions"))), "{ok}");
    let id = ok["id"].as_str().unwrap().to_string();
    let f = a.ok("feature_edit", json!({"feature": id, "params": {"spacing": 15}}));
    let w = format!("{f}");
    assert!(w.contains("2 of 3 positions") && w.contains("position 3"), "{w}");
    // the box shrinks until the first pocket misses it: the pattern names that operation, not "use bodies"
    a.ok("feature_edit", json!({"feature": p, "params": {"size": [60, 2, 10]}}));
    let st = a.ok("check", json!({}));
    let t = format!("{st}");
    assert!(t.contains("did not rebuild") && !t.contains("Use 'bodies' instead"), "{t}");
}


/// Bodies built right in the document go into a part of their own with the history that makes them (decisions/0064).
#[test]
fn bodies_go_into_a_part_with_their_history() {
    let a = A::new("split");
    let d = a.ok("doc_new", json!({"name": "Desk"}))["doc"].as_str().unwrap().to_string();
    let vol = |c: &str| a.ok("measure", json!({"component": c}))["volume_mm3"].as_f64().unwrap();
    let snap = || a.e.doc(&d).unwrap().snap();
    let base = a.ok("feature_add", json!({"name": "Base", "type": "box", "params": {"size": [60, 40, 10]}}))["id"].as_str().unwrap().to_string();
    // a peg on top of the base, as a body of its own, and a fillet on its end
    let sk = a.ok("sketch", json!({"name": "Peg sketch", "plane": format!("{base}.top"), "shapes": [{"type": "circle", "center": [10, 5], "d": 10}]}))["id"].as_str().unwrap().to_string();
    let peg = a.ok("feature_add", json!({"name": "Peg", "type": "extrude", "params": {"profile": sk, "distance": 20, "op": "new"}}))["id"].as_str().unwrap().to_string();
    a.ok("feature_add", json!({"name": "Round", "type": "fillet", "params": {"edges": {"of": format!("{peg}.end")}, "r": 1}}));
    // one sketch with two holes, used by a cut through both bodies
    let holes = a.ok("sketch", json!({"name": "Holes", "plane": "XY", "shapes": [{"type": "circle", "center": [-20, 0], "d": 4}, {"type": "circle", "center": [10, 5], "d": 2}]}))["id"].as_str().unwrap().to_string();
    a.ok("feature_add", json!({"name": "Drill", "type": "extrude", "params": {"profile": holes, "distance": 100, "start": -50, "op": "cut"}}));
    a.ok("component_edit", json!({"bodies": {format!("{peg}/1"): {"name": "Peg body", "color": "#ff0000"}}}));
    a.ok("measure", json!({"keep": "peg_end", "kind": "area", "a": format!("{peg}.end")}));
    // a cap stands on the peg's end by a joint
    a.ok("component_add", json!({"name": "Cap"}));
    a.ok("feature_add", json!({"component": "Cap", "type": "box", "params": {"size": [8, 8, 2]}}));
    a.ok("joint_add", json!({"a": {"ref": format!("{peg}.end")}, "b": {"on": "Cap", "ref": "origin"}}));
    let all = vol("");
    let peg_vol = snap().result("root").unwrap().state.bodies.iter().find(|b| b.id == format!("{peg}/1")).unwrap().shape.props().volume;
    let cap_at = |s: &tenon_core::engine::Snap| { let i = s.view.comps["root"].instances.iter().find(|i| i.name == "Cap").unwrap().id.clone(); s.placed["root"].xf[&i].0 };
    let cap0 = cap_at(&snap());
    let log0 = snap().view.comps["root"].features.len();

    // something that stays needs the peg: refused, nothing changes
    let e = a.err("component_split", json!({"bodies": ["nope"]}));
    assert!(e.contains("no body 'nope'") && e.contains("Peg body"), "{e}");

    let r = a.ok("component_split", json!({"bodies": ["Peg body"], "name": "Peg"}));
    let part = r["component"].as_str().unwrap().to_string();
    let s = snap();
    let pf: Vec<&str> = s.view.comps[&part].features.iter().map(|f| f.name.as_str()).collect();
    let rf: Vec<&str> = s.view.comps["root"].features.iter().map(|f| f.name.as_str()).collect();
    assert_eq!(pf, ["Peg sketch", "Peg", "Round", "Holes", "Drill"], "{r}");
    assert_eq!(rf, ["Base", "Holes", "Drill"], "{r}");
    assert!(r["copied"].to_string().contains("Holes") && r["copied"].to_string().contains("Drill"), "{r}");
    assert!(r["fixed_planes"].to_string().contains("Peg sketch"), "{r}");
    // the peg is where it was, as large as it was, with its name and colour; the base lost only the peg
    let pb = &s.result(&part).unwrap().state.bodies;
    assert_eq!(pb.len(), 1);
    assert!((pb[0].shape.props().volume - peg_vol).abs() < 1e-6 * peg_vol);
    assert!((vol("") - all).abs() < 1e-6 * all, "the document holds the same material");
    assert_eq!(s.result("root").unwrap().state.bodies.len(), 1);
    assert_eq!(s.view.comps[&part].bodies[&pb[0].id]["name"], "Peg body");
    assert_eq!(tenon_core::export::body_color(&s, &part, &pb[0].id), [255, 0, 0]);
    let inst = s.view.comps["root"].instances.iter().find(|i| i.comp == part).unwrap();
    assert!(inst.fixed && inst.at == [0.0; 3] && inst.rot == [0.0; 3]);
    // the joint holds the peg in the part, the cap does not move; the measurement went along
    let j = &s.view.comps["root"].joints[0];
    assert_eq!(j.p["a"]["on"], inst.id.as_str(), "{:?}", j.p);
    let cap1 = cap_at(&s);
    assert!(cap0.iter().zip(cap1.iter()).all(|(x, y)| (x - y).abs() < 1e-6), "{cap0:?} {cap1:?}");
    assert!(s.view.comps[&part].measures.iter().any(|m| m["name"] == "peg_end"));
    // the history in the part stays editable
    a.ok("feature_edit", json!({"feature": "Peg", "params": {"distance": 30}}));
    assert!(snap().result(&part).unwrap().state.bodies[0].shape.props().volume > peg_vol);
    a.ok("undo", json!({}));
    // one undo brings everything back
    a.ok("undo", json!({}));
    let s = snap();
    assert!(!s.view.comps.contains_key(&part));
    assert_eq!(s.view.comps["root"].features.len(), log0);
    assert_eq!(s.result("root").unwrap().state.bodies.len(), 2);

    // the base goes, the peg stays: the peg's sketch keeps its place on a fixed plane
    let r = a.ok("component_split", json!({"bodies": [format!("{base}/1")]}));
    assert!(r["fixed_planes"].to_string().contains("Peg sketch"), "{r}");
    let s = snap();
    assert_eq!(s.result("root").unwrap().state.bodies.len(), 1);
    assert!((s.result("root").unwrap().state.bodies[0].shape.props().volume - peg_vol).abs() < 1e-6 * peg_vol);
    a.ok("feature_edit", json!({"feature": "Peg", "component": "root", "params": {"distance": 25}}));
    assert!(snap().result("root").unwrap().status.iter().all(|x| x.state != "error"));
    a.ok("undo", json!({}));
    a.ok("undo", json!({}));
    assert_eq!(snap().result("root").unwrap().state.bodies.len(), 2);

    // without bodies everything built in the document goes
    let r = a.ok("component_split", json!({}));
    let part = r["component"].as_str().unwrap().to_string();
    let s = snap();
    assert!(s.view.comps["root"].features.is_empty(), "{r}");
    assert_eq!(s.result(&part).unwrap().state.bodies.len(), 2);
    assert!((vol("") - all).abs() < 1e-6 * all);
    let cap2 = cap_at(&s);
    assert!(cap0.iter().zip(cap2.iter()).all(|(x, y)| (x - y).abs() < 1e-6));
    assert!(a.err("component_split", json!({})).contains("no bodies"));
}

/// The colour of a part shows on all its bodies; a linked part refuses features that would never show.
#[test]
fn part_colour_wins_over_body_colours() {
    let a = A::new("colour");
    let d = a.ok("doc_new", json!({"name": "Paint"}))["doc"].as_str().unwrap().to_string();
    a.ok("component_add", json!({"name": "Box"}));
    let f = a.ok("feature_add", json!({"component": "Box", "type": "box", "params": {"size": [10, 10, 10]}}))["id"].as_str().unwrap().to_string();
    let b = format!("{f}/1");
    a.ok("component_edit", json!({"component": "Box", "bodies": {&b: {"color": "#00ff00", "name": "Cube"}}}));
    let s = a.e.doc(&d).unwrap().snap();
    let c = s.view.comp("Box").unwrap().id.clone();
    assert_eq!(tenon_core::export::body_color(&s, &c, &b), [0, 255, 0]);
    a.ok("component_edit", json!({"component": "Box", "color": "#0000ff"}));
    let s = a.e.doc(&d).unwrap().snap();
    assert_eq!(tenon_core::export::body_color(&s, &c, &b), [0, 0, 255]);
    assert_eq!(s.view.comps[&c].bodies[&b]["name"], "Cube", "the name stays");
    // a body colour given in the same call stays
    a.ok("component_edit", json!({"component": "Box", "color": "#0000ff", "bodies": {&b: {"color": "#ff0000"}}}));
    assert_eq!(tenon_core::export::body_color(&a.e.doc(&d).unwrap().snap(), &c, &b), [255, 0, 0]);
    // a part that lives in its own document takes features there
    a.ok("doc_save", json!({"path": a.dir.join("paint.tenon")}));
    let r = a.ok("component_link", json!({"action": "extract", "component": "Box"}));
    let e = a.err("feature_add", json!({"doc": d, "component": "Box", "type": "box", "params": {"size": [1, 1, 1]}}));
    assert!(e.contains("lives in its own document") && e.contains(r["document"].as_str().unwrap()), "{e}");
}

#[test]
fn a_negative_dimension_puts_the_geometry_on_the_other_side() {
    let a = A::new("negative-dims");
    a.ok("doc_new", json!({"name": "d"}));
    let s = a.ok("sketch", json!({"name": "S", "plane": "XY", "shapes": [{"type": "circle", "center": [7, 7], "d": 5}]}));
    let id = s["id"].clone();
    let get = || a.ok("sketch_get", json!({"sketch": "S"}));
    let dim = |ty: &str| get()["constraints"].as_object().unwrap().iter().find(|c| c.1["type"] == ty).map(|c| (c.0.clone(), c.1.clone())).unwrap();
    let centre = || get()["entities"]["e1"]["c"].clone();
    for (ty, k) in [("distance_x", 0), ("distance_y", 1)] {
        let (c, _) = dim(ty);
        a.ok("sketch_edit", json!({"sketch": id, "set": {c.clone(): {"value": "-7"}}}));
        near(&centre()[k], -7.0);
        let v = dim(ty).1;
        assert!(v["value"] == "7" && v["flip"].is_null(), "{v}");
        // the same again comes back, and an ordinary value stays on the side it is on
        a.ok("sketch_edit", json!({"sketch": id, "set": {c.clone(): {"value": -9}}}));
        near(&centre()[k], 9.0);
        a.ok("sketch_edit", json!({"sketch": id, "set": {c: {"value": 3}}}));
        near(&centre()[k], 3.0);
    }
    // a new dimension typed negative, and one between two points, which has no axis to take a side on
    a.ok("sketch_edit", json!({"sketch": id, "add": [{"type": "point", "at": [13, 3]}]}));
    let p = get()["entities"].as_object().unwrap().iter().find(|e| e.1["type"] == "point").unwrap().0.clone();
    let pins: Vec<String> = get()["constraints"].as_object().unwrap().iter().filter(|c| c.1["of"].as_array().unwrap().iter().any(|r| r.as_str().unwrap().starts_with(&p))).map(|c| c.0.clone()).collect();
    a.ok("sketch_edit", json!({"sketch": id, "remove": pins, "constrain": [{"type": "distance", "of": ["e1.c", p], "value": -10}]}));
    let at = get()["entities"][&p].clone();
    assert!(at.to_string().contains("-7"), "the point went to the other side of the centre: {at}");
}

/// A boss standing in the corner of a shelled box, touching both outer walls, with a hole 0.5 mm from the inner ones.
#[test]
fn a_boss_in_a_corner_leaves_no_line_and_takes_a_chamfer_over_its_hole() {
    let a = A::new("corner-boss");
    let d = a.ok("doc_new", json!({"name": "d"}));
    let b = a.ok("feature_add", json!({"type": "box", "params": {"size": [60, 40, 30], "at": [30, 20, 0]}}));
    let b = b["id"].as_str().unwrap();
    a.ok("feature_add", json!({"type": "shell", "params": {"open": [format!("{b}.top")], "t": 4}}));
    let k = a.ok("sketch", json!({"plane": "XY", "offset": 30, "shapes": [{"type": "circle", "center": [7, 7], "d": 14}, {"type": "circle", "center": [7, 7], "d": 5}]}));
    let boss = a.ok("feature_add", json!({"type": "extrude", "params": {"profile": k["id"], "distance": 10, "reverse": true, "op": "join"}}));
    let boss_volume = boss["bodies"][0]["volume"].as_f64().unwrap();
    let boss = boss["id"].as_str().unwrap();
    let topo = || a.e.doc(d["doc"].as_str().unwrap()).unwrap().snap().result("root").unwrap().state.topo(0);
    let lines: Vec<_> = topo().edges.iter().filter(|e| e.faces.len() == 1 && e.kind != "seam").map(|e| (e.name.clone(), e.mid)).collect();
    assert!(lines.is_empty(), "lines that divide nothing: {lines:?}");

    let edge = topo().edges.iter().find(|e| e.name.contains("front)|") && e.name.ends_with(&format!("{boss}.end"))).unwrap().name.clone();
    let before = boss_volume;
    let c = a.ok("feature_add", json!({"type": "chamfer", "params": {"edges": [edge.clone()], "d": 1}}));
    assert_eq!(c["state"], "ok", "{c}");
    // the hole goes on through the wedge: it adds less than the whole wedge (4.66 mm³ with the hole filled)
    let grew = c["bodies"][0]["volume"].as_f64().unwrap() - before;
    assert!(grew > 3.0 && grew < 4.6, "the wedge must leave the hole open: it grew by {grew}");
    assert!(c["new_faces"].as_array().unwrap().iter().any(|f| f["ref"].as_str().unwrap().ends_with(&format!(".c({edge})"))), "{c}");
}

/// Both edges where the boss meets the two inner walls of the corner, chamfered together (they share a vertex), with a hole
/// inside the strip or breaking through the edge and cutting it in two.
#[test]
fn a_chamfer_over_two_neighbouring_edges_by_a_hole() {
    for (n, (hole, dd)) in [(2.5, 1.0), (3.2, 1.0), (3.6, 1.0), (4.0, 1.0), (2.5, 3.0), (3.2, 0.4), (2.5, 6.0), (2.5, 9.0)].into_iter().enumerate() {
        let a = A::new(&format!("corner-boss2-{n}"));
        let d = a.ok("doc_new", json!({"name": "d"}));
        let b = a.ok("feature_add", json!({"type": "box", "params": {"size": [60, 40, 30], "at": [30, 20, 0]}}));
        let b = b["id"].as_str().unwrap();
        a.ok("feature_add", json!({"type": "shell", "params": {"open": [format!("{b}.top")], "t": 4}}));
        let k = a.ok("sketch", json!({"plane": "XY", "offset": 30, "shapes": [{"type": "circle", "center": [7, 7], "d": 14}, {"type": "circle", "center": [7, 7], "d": hole * 2.0}]}));
        let boss = a.ok("feature_add", json!({"type": "extrude", "params": {"profile": k["id"], "distance": 10, "reverse": true, "op": "join"}}));
        let boss = boss["id"].as_str().unwrap();
        let edges: Vec<String> = a.e.doc(d["doc"].as_str().unwrap()).unwrap().snap().result("root").unwrap().state.topo(0).edges.iter()
            .filter(|e| e.name.contains(".in(") && e.name.contains(&format!("{boss}.end"))).map(|e| e.name.clone()).collect();
        if edges.len() < 2 { continue; }
        let c = a.t("feature_add", json!({"type": "chamfer", "params": {"edges": edges, "d": dd}}));
        // material added in a corner may be larger than the face it rests on: it is trimmed to the face's outline
        let c = c.unwrap_or_else(|e| panic!("hole r{hole} d{dd}: {e}"));
        assert_eq!(c["state"], "ok", "hole r{hole} d{dd}: {c}");
    }
}
