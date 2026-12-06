//! Regressions for the cases of the December 2026 audit (revision 2963005): each test rebuilds the scenario of the report.
use serde_json::{json, Value};
use std::sync::Arc;
use tenon_core::engine::Engine;
use tenon_core::tools::{call, Session};

struct A {
    e: Arc<Engine>,
    s: Arc<Session>,
}
impl A {
    fn new(name: &str) -> A {
        let dir = std::env::temp_dir().join(format!("tenon-audit-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        A { e: Engine::new(dir.join("home")), s: Session::new("tester") }
    }
    fn t(&self, n: &str, a: Value) -> Result<Value, String> {
        call(&self.e, &self.s, n, &a).map(|r| r.value)
    }
    fn ok(&self, n: &str, a: Value) -> Value {
        self.t(n, a.clone()).unwrap_or_else(|e| panic!("{n} {a}: {e}"))
    }
    fn err(&self, n: &str, a: Value) -> String {
        self.t(n, a.clone()).err().unwrap_or_else(|| panic!("{n} {a} should fail"))
    }
}

fn edge_at(a: &A, mid: [f64; 3]) -> String {
    let g = a.ok("find_geometry", json!({"query": {"edges": {}}, "limit": 400}));
    let l = g["found"].as_array().unwrap_or_else(|| panic!("{g}"));
    let d = |e: &Value| (0..3).map(|k| (e["mid"][k].as_f64().unwrap() - mid[k]).powi(2)).sum::<f64>();
    let e = l.iter().min_by(|x, y| d(x).total_cmp(&d(y))).unwrap();
    assert!(d(e) < 1e-6, "no edge at {mid:?}: {g}");
    e["ref"].as_str().unwrap().to_string()
}

fn rot_of(r: &Value, n: &str) -> f64 {
    r["instances"].as_array().unwrap().iter().find(|i| i["name"] == n).unwrap_or_else(|| panic!("no {n} in {r}"))["rot"][2].as_f64().unwrap()
}
fn at_of(r: &Value, n: &str) -> [f64; 3] {
    let a = &r["instances"].as_array().unwrap().iter().find(|i| i["name"] == n).unwrap()["at"];
    [0, 1, 2].map(|k| a[k].as_f64().unwrap())
}
fn close(a: f64, b: f64, what: &str) {
    assert!((a - b).abs() < 1e-3 * b.abs().max(1.0), "{what}: {a} is not {b}");
}
fn joint_params(a: &A, name: &str) -> Value {
    let o = a.ok("doc_overview", json!({}));
    let mut found = Value::Null;
    for c in o["components"].as_array().unwrap() {
        for j in c["joints"].as_array().into_iter().flatten() {
            if j["name"] == name {
                found = j["params"].clone();
            }
        }
    }
    assert!(!found.is_null(), "no joint {name} in {o}");
    found
}

/// Two gears on revolute joints, a slider with a rack bar, and the four couplings tied to them.
fn drive(a: &A) {
    let part = |n: &str, f: Value| {
        a.ok("component_add", json!({"name": n}));
        a.ok("feature_add", json!({"component": n, "type": f["type"], "params": f["params"]}));
    };
    part("big", json!({"type": "cylinder", "params": {"d": 40, "h": 5}}));
    part("small", json!({"type": "cylinder", "params": {"d": 20, "h": 5}}));
    part("bar", json!({"type": "box", "params": {"size": [4, 4, 60]}}));
    let hinge = |n: &str, at: Value| a.ok("joint_add", json!({"type": "revolute", "a": {"ref": at}, "b": {"on": n, "ref": "origin"}, "flip": true, "name": format!("{n} axle")}));
    hinge("big", json!([0, 0, 0]));
    hinge("small", json!([31, 0, 0]));
    a.ok("joint_add", json!({"type": "slider", "a": {"ref": [-60, 0, 0]}, "b": {"on": "bar", "ref": "origin"}, "flip": true, "name": "bar guide"}));
}

#[test]
fn gear_coupling_edit_is_saved() {
    let a = A::new("gear-edit");
    let path = std::env::temp_dir().join(format!("tenon-audit-gear-{}.tenon", std::process::id()));
    let _ = std::fs::remove_file(&path);
    a.ok("doc_new", json!({"name": "Gears", "path": path}));
    drive(&a);
    let g = a.ok("joint_add", json!({"type": "gear", "a": "big axle", "b": "small axle", "ratio": 2, "name": "G"}));
    assert!(g["problem"].is_null(), "{g}");
    let r = a.ok("joint_edit", json!({"joint": "big axle", "rot": 30}));
    close(rot_of(&r, "small"), -60.0, "ratio 2 before the edit");
    a.ok("joint_edit", json!({"joint": "big axle", "rot": 0}));
    // exactly what the Coupling dialog sends on Save for a gear: ratio as text, teeth cleared, reverse
    a.ok("joint_edit", json!({"joint": "G", "teeth": null, "ratio": "3", "reverse": true}));
    let r = a.ok("joint_edit", json!({"joint": "big axle", "rot": 30}));
    close(rot_of(&r, "small"), 90.0, "ratio 3 reversed");
    let p = joint_params(&a, "G");
    assert_eq!(p["ratio"], "3", "{p}");
    assert_eq!(p["reverse"], true, "{p}");
    // a bad edit is refused and leaves the coupling as it was
    for bad in [json!({"ratio": 0}), json!({"ratio": "abc"}), json!({"teeth": [20]}), json!({"teeth": [20, 0]}), json!({"lead": 2}), json!({"d": 40}), json!({"reverse": "yes"}), json!({"rot": 5}), json!({"ratio": 4, "teeth": [20, 0]})] {
        let mut q = bad.clone();
        q["joint"] = json!("G");
        let e = a.err("joint_edit", q);
        assert!(!e.contains("has no argument"), "{bad}: {e}");
        let p2 = joint_params(&a, "G");
        assert_eq!(p2, p, "{bad} changed the coupling: {e}");
    }
    let r = a.ok("joint_edit", json!({"joint": "big axle", "rot": 30}));
    close(rot_of(&r, "small"), 90.0, "after refused edits");
    // teeth instead of the ratio
    a.ok("joint_edit", json!({"joint": "G", "teeth": ["20", "10"], "ratio": null, "reverse": false}));
    let r = a.ok("joint_edit", json!({"joint": "big axle", "rot": 30}));
    close(rot_of(&r, "small"), -60.0, "teeth 20:10");
    // plain joints are still edited as before
    let r = a.ok("joint_edit", json!({"joint": "bar guide", "z": 5}));
    close(at_of(&r, "bar")[0] - at_of(&r, "big")[0], -60.0, "bar guide x");
    a.ok("joint_edit", json!({"joint": "small axle", "name": "small shaft"}));
    a.ok("joint_edit", json!({"joint": "small shaft", "name": "small axle"}));
    // the edit survives saving and opening again
    a.ok("joint_edit", json!({"joint": "G", "ratio": 3, "teeth": null, "reverse": true}));
    a.ok("joint_edit", json!({"joint": "big axle", "rot": 0}));
    a.ok("doc_close", json!({}));
    a.ok("doc_open", json!({"path": path}));
    let p = joint_params(&a, "G");
    assert_eq!((p["ratio"].clone(), p["reverse"].clone()), (json!(3), json!(true)), "{p}");
    let r = a.ok("joint_edit", json!({"joint": "big axle", "rot": 30}));
    close(rot_of(&r, "small"), 90.0, "after reopening");
    let _ = std::fs::remove_file(&path);
}

#[test]
fn belt_rack_and_screw_couplings_are_edited() {
    let a = A::new("couplings-edit");
    a.ok("doc_new", json!({"name": "Couplings"}));
    drive(&a);
    // belt: pulleys 30 and 60 turn the same way at half speed
    a.ok("joint_add", json!({"type": "belt", "a": "big axle", "b": "small axle", "d": [30, 60], "name": "B"}));
    close(rot_of(&a.ok("joint_edit", json!({"joint": "big axle", "rot": 360})), "small"), 180.0, "belt 30:60");
    a.ok("joint_edit", json!({"joint": "big axle", "rot": 0}));
    a.ok("joint_edit", json!({"joint": "B", "d": ["60", "30"], "ratio": null, "reverse": false}));
    close(rot_of(&a.ok("joint_edit", json!({"joint": "big axle", "rot": 90})), "small"), 180.0, "belt 60:30");
    a.ok("joint_edit", json!({"joint": "big axle", "rot": 0}));
    a.ok("joint_edit", json!({"joint": "B", "d": null, "ratio": "0.5", "reverse": false}));
    close(rot_of(&a.ok("joint_edit", json!({"joint": "big axle", "rot": 90})), "small"), 45.0, "belt ratio 0.5");
    a.ok("joint_edit", json!({"joint": "big axle", "rot": 0}));
    let before = joint_params(&a, "B");
    for bad in [json!({"d": [30]}), json!({"d": [30, 0]}), json!({"teeth": [20, 10]}), json!({"lead": 2})] {
        let mut q = bad.clone();
        q["joint"] = json!("B");
        a.err("joint_edit", q);
        assert_eq!(joint_params(&a, "B"), before, "{bad}");
    }
    a.ok("joint_edit", json!({"joint": "B", "delete": true}));
    // rack: the pinion of pitch diameter d moves the bar pi d per turn
    a.ok("joint_add", json!({"type": "rack", "a": "big axle", "b": "bar guide", "d": 40, "name": "R"}));
    let z0 = at_of(&a.ok("joint_edit", json!({"joint": "big axle", "rot": 0})), "bar")[2];
    let z1 = at_of(&a.ok("joint_edit", json!({"joint": "big axle", "rot": 360})), "bar")[2];
    close((z1 - z0).abs(), std::f64::consts::PI * 40.0, "rack d 40");
    a.ok("joint_edit", json!({"joint": "big axle", "rot": 0}));
    a.ok("joint_edit", json!({"joint": "R", "d": "20"}));
    let z2 = at_of(&a.ok("joint_edit", json!({"joint": "big axle", "rot": 360})), "bar")[2];
    close((z2 - z0).abs(), std::f64::consts::PI * 20.0, "rack d 20");
    a.ok("joint_edit", json!({"joint": "big axle", "rot": 0}));
    let before = joint_params(&a, "R");
    for bad in [json!({"d": 0}), json!({"d": [20, 10]}), json!({"teeth": [20, 10]}), json!({"lead": 2})] {
        let mut q = bad.clone();
        q["joint"] = json!("R");
        a.err("joint_edit", q);
        assert_eq!(joint_params(&a, "R"), before, "{bad}");
    }
    a.ok("joint_edit", json!({"joint": "R", "delete": true}));
    // screw: lead per turn
    a.ok("joint_add", json!({"type": "screw", "a": "big axle", "b": "bar guide", "lead": 2, "name": "S"}));
    let z0 = at_of(&a.ok("joint_edit", json!({"joint": "big axle", "rot": 0})), "bar")[2];
    let z1 = at_of(&a.ok("joint_edit", json!({"joint": "big axle", "rot": 360})), "bar")[2];
    close((z1 - z0).abs(), 2.0, "screw lead 2");
    a.ok("joint_edit", json!({"joint": "big axle", "rot": 0}));
    a.ok("joint_edit", json!({"joint": "S", "lead": "5", "reverse": true}));
    let z2 = at_of(&a.ok("joint_edit", json!({"joint": "big axle", "rot": 360})), "bar")[2];
    close(z2 - z0, -(z1 - z0) * 2.5, "screw lead 5 reversed");
    a.ok("joint_edit", json!({"joint": "big axle", "rot": 0}));
    let before = joint_params(&a, "S");
    for bad in [json!({"lead": 0}), json!({"lead": [2, 3]}), json!({"d": 10}), json!({"teeth": [1, 2]})] {
        let mut q = bad.clone();
        q["joint"] = json!("S");
        a.err("joint_edit", q);
        assert_eq!(joint_params(&a, "S"), before, "{bad}");
    }
}

#[test]
fn explore_extend() {
    let a = A::new("x-extend");
    a.ok("doc_new", json!({"name": "S"}));
    a.ok("sketch", json!({"plane": "XY", "name": "R", "shapes": [{"type": "rect", "corner": [0, 0], "w": 40, "h": 20}]}));
    a.ok("feature_add", json!({"type": "patch", "params": {"boundary": "R"}}));
    for (mid, form) in [([0.0, 10.0, 0.0], 0), ([0.0, 10.0, 0.0], 1), ([20.0, 0.0, 0.0], 0)] {
        let r = edge_at(&a, mid);
        let e = if form == 0 { json!({"ref": r, "at": mid}) } else { json!(r) };
        let x = a.t("feature_add", json!({"type": "extend_surface", "params": {"edges": e, "distance": 3}}));
        println!("{e}: {:?}", x.as_ref().map(|_| "ok"));
        println!("{}", a.ok("measure", json!({})));
        if x.is_ok() { a.ok("undo", json!({})); }
    }
}
