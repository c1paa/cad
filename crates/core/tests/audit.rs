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

fn open_edges(a: &A) -> Vec<Value> {
    a.ok("find_geometry", json!({"query": {"edges": {}}, "limit": 400}))["found"].as_array().unwrap().clone()
}
fn bounds(a: &A) -> ([f64; 3], [f64; 3], f64) {
    let m = a.ok("measure", json!({}));
    let v = |k: &str| [0, 1, 2].map(|i| m[k][i].as_f64().unwrap());
    (v("min"), v("max"), m["area_mm2"].as_f64().unwrap())
}
/// A flat 40 x 20 surface from (x0, y0), sketched on `plane`, the outline drawn either way round.
fn flat(a: &A, plane: &str, ccw: bool) {
    a.ok("doc_new", json!({"name": "Sheet"}));
    let mut pts = vec![json!([0, 0]), json!([40, 0]), json!([40, 20]), json!([0, 20])];
    if !ccw {
        pts.reverse();
    }
    a.ok("sketch", json!({"plane": plane, "name": "R", "shapes": [{"type": "polyline", "pts": pts, "closed": true}]}));
    a.ok("feature_add", json!({"type": "patch", "params": {"boundary": "R"}}));
}
/// Lines of the boundary as (direction axis, coordinates across it): what must not move.
fn sides(a: &A) -> Vec<(usize, [i64; 2])> {
    let mut l: Vec<(usize, [i64; 2])> = open_edges(a)
        .iter()
        .map(|e| {
            let d = [0, 1, 2].map(|k| e["dir"][k].as_f64().unwrap().abs());
            let ax = (0..3).max_by(|x, y| d[*x].total_cmp(&d[*y])).unwrap();
            let m = [0, 1, 2].map(|k| (e["mid"][k].as_f64().unwrap() * 1000.0).round() as i64);
            let across: Vec<i64> = (0..3).filter(|k| *k != ax).map(|k| m[k]).collect();
            (ax, [across[0], across[1]])
        })
        .collect();
    l.sort();
    l
}

#[test]
fn extend_surface_moves_only_the_chosen_side() {
    // every side of the control rectangle, picked by its plain reference and by reference and point,
    // on XY drawn both ways round
    for ccw in [true, false] {
        for (k, mid) in [[0.0, 10.0, 0.0], [40.0, 10.0, 0.0], [20.0, 0.0, 0.0], [20.0, 20.0, 0.0]].iter().enumerate() {
            for with_point in [false, true] {
                let a = A::new("extend");
                flat(&a, "XY", ccw);
                let before = sides(&a);
                assert_eq!(before.len(), 4);
                let r = edge_at(&a, *mid);
                let e = if with_point { json!({"ref": r, "at": mid}) } else { json!(r) };
                a.ok("feature_add", json!({"type": "extend_surface", "params": {"edges": e, "distance": 3}}));
                let (lo, hi, area) = bounds(&a);
                let mut want = ([0.0, 0.0, 0.0], [40.0, 20.0, 0.0]);
                match k {
                    0 => want.0[0] = -3.0,
                    1 => want.1[0] = 43.0,
                    2 => want.0[1] = -3.0,
                    _ => want.1[1] = 23.0,
                }
                let case = format!("side {k}, ccw {ccw}, point {with_point}, edge {e}");
                for i in 0..3 {
                    close(lo[i], want.0[i], &format!("{case}: min {i}"));
                    close(hi[i], want.1[i], &format!("{case}: max {i}"));
                }
                close(area, 800.0 + 3.0 * if k < 2 { 20.0 } else { 40.0 }, &format!("{case}: area"));
                // still one face with four sides; the three other lines did not move across
                let after = sides(&a);
                assert_eq!(after.len(), 4, "{case}: {after:?}");
                let kept = before.iter().filter(|s| after.contains(s)).count();
                assert_eq!(kept, 3, "{case}: before {before:?} after {after:?}");
            }
        }
    }
}

#[test]
fn extend_surface_on_other_planes_and_whole_outline() {
    // on XZ the sides lie along other parameter directions of the surface
    let a = A::new("extend-xz");
    flat(&a, "XZ", true);
    let l = open_edges(&a);
    let short = l.iter().find(|e| (e["length"].as_f64().unwrap() - 20.0).abs() < 1e-6).unwrap().clone();
    let mid = [0, 1, 2].map(|k| short["mid"][k].as_f64().unwrap());
    let (lo0, hi0, _) = bounds(&a);
    a.ok("feature_add", json!({"type": "extend_surface", "params": {"edges": short["ref"], "distance": 3}}));
    let (lo, hi, area) = bounds(&a);
    close(area, 860.0, "XZ area");
    let grew: Vec<usize> = (0..3).filter(|i| (lo[*i] - lo0[*i]).abs() > 1e-6 || (hi[*i] - hi0[*i]).abs() > 1e-6).collect();
    assert_eq!(grew, vec![0], "XZ: only x grows, {lo:?} {hi:?}");
    assert!((lo[0] - lo0[0] + 3.0).abs() < 1e-6 && mid[0].abs() < 1e-6 || (hi[0] - hi0[0] - 3.0).abs() < 1e-6, "XZ: the chosen end moved");

    // a rectangle turned 30 degrees in its plane: not along the axes of the model
    let a = A::new("extend-turned");
    a.ok("doc_new", json!({"name": "Turned"}));
    let (c, s) = (30f64.to_radians().cos(), 30f64.to_radians().sin());
    let p = |x: f64, y: f64| json!([x * c - y * s, x * s + y * c]);
    a.ok("sketch", json!({"plane": "XY", "name": "R", "shapes": [{"type": "polyline", "pts": [p(0., 0.), p(40., 0.), p(40., 20.), p(0., 20.)], "closed": true}]}));
    a.ok("feature_add", json!({"type": "patch", "params": {"boundary": "R"}}));
    let mid = [20.0 * c - 20.0 * s, 20.0 * s + 20.0 * c, 0.0]; // the far long side
    let r = edge_at(&a, mid);
    a.ok("feature_add", json!({"type": "extend_surface", "params": {"edges": r, "distance": 3}}));
    let (_, _, area) = bounds(&a);
    close(area, 920.0, "turned: area");
    let has = |x: f64, y: f64| open_edges(&a).iter().any(|e| (e["mid"][0].as_f64().unwrap() - x).abs() < 1e-3 && (e["mid"][1].as_f64().unwrap() - y).abs() < 1e-3);
    assert!(has(20.0 * c - 23.0 * s, 20.0 * s + 23.0 * c), "turned: the far side moved out by 3 along its normal: {:?}", open_edges(&a));
    assert!(has(20.0 * c, 20.0 * s), "turned: the opposite side stays");
    assert_eq!(open_edges(&a).len(), 4);

    // a sheet that does not fill its rectangle (a triangle) is refused and stays as it was
    let a = A::new("extend-triangle");
    a.ok("doc_new", json!({"name": "Tri"}));
    a.ok("sketch", json!({"plane": "XY", "name": "T", "shapes": [{"type": "polyline", "pts": [[0, 0], [40, 0], [0, 20]], "closed": true}]}));
    a.ok("feature_add", json!({"type": "patch", "params": {"boundary": "T"}}));
    let r = edge_at(&a, [20.0, 0.0, 0.0]);
    let e = a.err("feature_add", json!({"type": "extend_surface", "params": {"edges": r, "distance": 3}}));
    assert!(e.contains("cannot be extended"), "{e}");
    let (_, _, area) = bounds(&a);
    close(area, 400.0, "triangle unchanged");

    // the whole outline only when asked for: every edge of the face
    let a = A::new("extend-all");
    flat(&a, "XY", true);
    a.ok("feature_add", json!({"type": "extend_surface", "params": {"edges": {"faces": {"type": "plane"}}, "distance": 3}}));
    let (lo, hi, _) = bounds(&a);
    assert_eq!((lo.map(|x| x.round()), hi.map(|x| x.round())), ([-3.0, -3.0, 0.0], [43.0, 23.0, 0.0]));
}

