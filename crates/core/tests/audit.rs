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


/// Two plates 40 x 30 x 10, one on the other, as separate bodies: Bottom from z 0, Top from z 10.
fn plates(a: &A) {
    a.ok("doc_new", json!({"name": "Plates"}));
    for (n, z) in [("Bottom", 0), ("Top", 10)] {
        a.ok("sketch", json!({"plane": "XY", "offset": z, "name": format!("S{n}"), "shapes": [{"type": "rect", "corner": [0, 0], "w": 40, "h": 30}]}));
        a.ok("feature_add", json!({"type": "extrude", "name": n, "params": {"profile": format!("S{n}"), "distance": 10, "op": "new"}}));
    }
}
fn volumes(a: &A) -> (f64, f64) {
    let r = a.ok("doc_overview", json!({"component": "root"}));
    let _ = r;
    let m = |b: &str| a.ok("measure", json!({"a": b}))["volume"].as_f64().unwrap();
    (m("Body1"), m("Body2"))
}
fn hole(kind: &str) -> Value {
    match kind {
        "counterbore" => json!({"on": {"faces": {"max": "Z"}}, "at": [[20, 15]], "d": 6, "kind": "counterbore", "head_d": 11, "head_depth": 3}),
        "countersink" => json!({"on": {"faces": {"max": "Z"}}, "at": [[20, 15]], "d": 6, "kind": "countersink", "head_d": 12, "head_angle": 90}),
        _ => json!({"on": {"faces": {"max": "Z"}}, "at": [[20, 15]], "d": 6}),
    }
}

#[test]
fn hole_cuts_the_bodies_it_is_given() {
    let pi = std::f64::consts::PI;
    // what one through hole takes from a 10 mm plate, per head shape
    let taken = |kind: &str| match kind {
        "counterbore" => pi * (5.5f64.powi(2) * 3.0 + 9.0 * 7.0),
        "countersink" => pi * 3.0 / 3.0 * (36.0 + 18.0 + 9.0) + pi * 9.0 * 7.0,
        _ => pi * 9.0 * 10.0,
    };
    for kind in ["simple", "counterbore", "countersink"] {
        // no targets: every body the hole reaches, as before (the default does not change)
        let a = A::new(&format!("hole-{kind}-all"));
        plates(&a);
        let r = a.ok("feature_add", json!({"type": "hole", "params": hole(kind)}));
        let (b, t) = volumes(&a);
        close(t, 12000.0 - taken(kind), &format!("{kind} default: top"));
        close(b, 12000.0 - pi * 9.0 * 10.0, &format!("{kind} default: bottom"));
        let mut ch: Vec<&str> = r["affected"]["changed"].as_array().unwrap_or_else(|| panic!("{r}")).iter().map(|x| x.as_str().unwrap()).collect();
        ch.sort();
        assert_eq!(ch.len(), 2, "{kind}: the reply names both bodies: {r}");

        // only the top plate
        let a = A::new(&format!("hole-{kind}-top"));
        plates(&a);
        let mut p = hole(kind);
        p["targets"] = json!(["Body2"]);
        let r = a.ok("feature_add", json!({"type": "hole", "params": p}));
        let (b, t) = volumes(&a);
        close(b, 12000.0, &format!("{kind} top only: bottom"));
        close(t, 12000.0 - taken(kind), &format!("{kind} top only: top"));
        assert_eq!(r["affected"]["changed"].as_array().map(|l| l.len()), Some(1), "{kind}: {r}");
        // the preview computes the same cut as the document
        let snap = a.e.doc(a.ok("doc_list", json!({}))["open"][0]["doc"].as_str().unwrap()).unwrap().snap();
        let f = snap.view.feature(r["id"].as_str().unwrap(), None).unwrap().clone();
        let d = a.e.doc(a.ok("doc_list", json!({}))["open"][0]["doc"].as_str().unwrap()).unwrap();
        let pr = a.e.preview(&d, &f.comp, (*f).clone(), None).unwrap();
        let pv: Vec<f64> = pr.state.bodies.iter().map(|b| b.shape.props().volume).collect();
        let cv: Vec<f64> = snap.results[&f.comp].state.bodies.iter().map(|b| b.shape.props().volume).collect();
        assert_eq!(pv.len(), cv.len());
        pv.iter().zip(&cv).for_each(|(x, y)| close(*x, *y, &format!("{kind}: preview = commit")));
        let st = pr.status.iter().find(|s| s.id == f.id).unwrap();
        assert_eq!(st.affected.as_ref().map(|x| x.changed.len()), Some(1), "{kind}: preview names the one body");
        // a change before it and a recompute do not widen the cut to the bottom plate
        a.ok("feature_edit", json!({"feature": "Top", "params": {"distance": 12}}));
        let (b, t) = volumes(&a);
        close(b, 12000.0, &format!("{kind} top only after an edit: bottom"));
        assert!(t < 14400.0 - 1.0, "{kind}: the taller top plate is still cut: {t}");

        // only the bottom plate: the hole goes through the top one without touching it
        let a = A::new(&format!("hole-{kind}-bottom"));
        plates(&a);
        let mut p = hole(kind);
        p["targets"] = json!(["Body1"]);
        a.ok("feature_add", json!({"type": "hole", "params": p}));
        let (b, t) = volumes(&a);
        close(t, 12000.0, &format!("{kind} bottom only: top"));
        // in the bottom plate only the straight part of the hole is left
        close(b, 12000.0 - pi * 9.0 * 10.0, &format!("{kind} bottom only: bottom"));

        // a body that does not exist: refused, nothing added
        let a = A::new(&format!("hole-{kind}-bad"));
        plates(&a);
        let mut p = hole(kind);
        p["targets"] = json!(["Nope"]);
        let e = a.err("feature_add", json!({"type": "hole", "params": p}));
        assert!(e.contains("Nope"), "{kind}: {e}");
        let (b, t) = volumes(&a);
        assert_eq!((b, t), (12000.0, 12000.0), "{kind}: nothing changes after a bad target");
        assert!(a.ok("doc_overview", json!({})).to_string().matches("\"hole\"").count() == 0, "{kind}: no hole feature is left behind");
    }
}

#[test]
fn hole_targets_survive_saving() {
    let a = A::new("hole-save");
    let path = std::env::temp_dir().join(format!("tenon-audit-hole-{}.tenon", std::process::id()));
    let _ = std::fs::remove_file(&path);
    a.ok("doc_new", json!({"name": "Plates", "path": path}));
    for (n, z) in [("Bottom", 0), ("Top", 10)] {
        a.ok("sketch", json!({"plane": "XY", "offset": z, "name": format!("S{n}"), "shapes": [{"type": "rect", "corner": [0, 0], "w": 40, "h": 30}]}));
        a.ok("feature_add", json!({"type": "extrude", "name": n, "params": {"profile": format!("S{n}"), "distance": 10, "op": "new"}}));
    }
    let mut p = hole("simple");
    p["targets"] = json!(["Body2"]);
    a.ok("feature_add", json!({"type": "hole", "params": p}));
    a.ok("doc_close", json!({}));
    a.ok("doc_open", json!({"path": path}));
    let (b, t) = volumes(&a);
    close(b, 12000.0, "bottom after reopening");
    close(t, 12000.0 - std::f64::consts::PI * 90.0, "top after reopening");
    let _ = std::fs::remove_file(&path);
}

/// The study of the report: a big gear with an arm that hits a fixed post at 90°, a small gear on a coupling.
fn study(a: &A) {
    a.ok("doc_new", json!({"name": "Study"}));
    let part = |n: &str, feats: Vec<Value>| {
        a.ok("component_add", json!({"name": n}));
        for f in feats {
            a.ok("feature_add", json!({"component": n, "type": f["type"], "params": f["params"]}));
        }
    };
    part("big", vec![json!({"type": "cylinder", "params": {"d": 40, "h": 5}}), json!({"type": "box", "params": {"at": [17.5, 0, 5], "size": [35, 4, 3]}})]);
    part("small", vec![json!({"type": "cylinder", "params": {"d": 20, "h": 5}})]);
    part("post", vec![json!({"type": "box", "params": {"at": [0, 28, 0], "size": [6, 6, 10]}})]);
    part("bar", vec![json!({"type": "box", "params": {"size": [4, 4, 60]}})]);
    a.ok("instance_edit", json!({"instance": "post", "fixed": true}));
    let hinge = |n: &str, at: Value| a.ok("joint_add", json!({"type": "revolute", "a": {"ref": at}, "b": {"on": n, "ref": "origin"}, "flip": true, "name": format!("{n} axle")}));
    hinge("big", json!([0, 0, 0]));
    hinge("small", json!([31, 0, 0]));
    a.ok("joint_add", json!({"type": "slider", "a": {"ref": [-60, 0, 0]}, "b": {"on": "bar", "ref": "origin"}, "flip": true, "name": "bar guide"}));
    a.ok("joint_add", json!({"type": "gear", "a": "big axle", "b": "small axle", "teeth": [20, 10]}));
}

#[test]
fn motion_says_what_it_checked() {
    let a = A::new("motion");
    study(&a);
    // 12 intervals: 13 positions, the post is hit at 90°
    let m = a.ok("motion", json!({"joint": "big axle", "steps": 12, "frames": true}));
    let c = &m["checked"];
    assert_eq!((c["steps"].clone(), c["positions"].clone(), c["unit"].clone(), c["from"].clone(), c["to"].clone()), (json!(12), json!(13), json!("deg"), json!(0.0), json!(360.0)), "{m}");
    assert_eq!(c["every"], json!(30.0));
    assert_eq!(c["collisions_checked"], true);
    assert_eq!(c["driven"]["joint"], "big axle");
    assert_eq!(m["frames"].as_array().unwrap().len(), 13);
    let hit = &m["collisions"][0];
    assert_eq!((hit["a"].clone(), hit["b"].clone()), (json!("big"), json!("post")), "{m}");
    assert!(hit["steps"].as_array().unwrap().iter().any(|k| m["values"][k.as_u64().unwrap() as usize] == 90.0), "{m}");
    close(hit["volume"].as_f64().unwrap(), 72.0, "overlap at 90°");
    // one interval: the two ends only, and the reply says so instead of a plain all-clear
    let m = a.ok("motion", json!({"joint": "big axle", "steps": 1, "frames": true}));
    assert_eq!((m["checked"]["positions"].clone(), m["checked"]["steps"].clone()), (json!(2), json!(1)), "{m}");
    assert!(m["collisions"].as_array().unwrap().is_empty());
    let t = m["text"].as_str().unwrap();
    assert!(t.contains("2 positions checked") && t.contains("no collisions were looked for") && t.contains("use more steps"), "{t}");
    assert_eq!(m["checked"]["pairs_watched"], 0);
    // two intervals: 0, 180 and 360; the arm passes the post between them unseen, which the reply says
    let m = a.ok("motion", json!({"joint": "big axle", "steps": 2, "frames": true}));
    assert!(m["collisions"].as_array().unwrap().is_empty());
    let t = m["text"].as_str().unwrap();
    assert!(t.contains("no collisions at the 3 positions checked") && t.contains("between those positions it was not checked"), "{t}");
    // what is not a whole number of intervals from 1 to 360 is refused, not replaced by another study
    for bad in [json!(-1), json!(0), json!(2.5), json!(999), json!("abc"), json!(true)] {
        let e = a.err("motion", json!({"joint": "big axle", "steps": bad}));
        assert!(e.contains("steps"), "{bad}: {e}");
        let e = a.err("motion", json!({"action": "save", "name": "x", "joint": "big axle", "steps": bad}));
        assert!(e.contains("steps"), "{bad}: {e}");
    }
    assert!(a.ok("motion", json!({"action": "list"}))["motions"].as_array().unwrap().is_empty());
    assert_eq!(a.ok("motion", json!({"joint": "big axle", "steps": "6"}))["checked"]["positions"], 7);
    assert_eq!(a.ok("motion", json!({"joint": "big axle", "steps": 360, "check": false}))["checked"]["positions"], 361);
    assert_eq!(a.ok("motion", json!({"joint": "big axle"}))["checked"]["steps"], 24);
    // backwards from 90 to 0
    let m = a.ok("motion", json!({"joint": "big axle", "from": 90, "to": 0, "steps": 3, "frames": true}));
    assert_eq!(m["values"], json!([90.0, 60.0, 30.0, 0.0]), "{m}");
    assert_eq!(m["checked"]["every"], json!(-30.0));
    assert!(m["collisions"][0]["steps"].as_array().unwrap().contains(&json!(0)), "{m}");
    // a slider is measured in mm
    let m = a.ok("motion", json!({"joint": "bar guide", "from": 0, "to": 10, "steps": 2}));
    assert_eq!(m["checked"]["unit"], "mm", "{m}");
    // the driven gear follows: it cannot be the driver, and the error names who drives it
    let e = a.err("motion", json!({"joint": "small axle", "steps": 4}));
    assert!(e.contains("big axle") && e.contains("cannot be driven"), "{e}");
}

#[test]
fn motions_kept_with_odd_steps_still_play() {
    let a = A::new("motion-kept");
    study(&a);
    let id = a.ok("doc_list", json!({}))["open"][0]["doc"].as_str().unwrap().to_string();
    let d = a.e.doc(&id).unwrap();
    // as an older version kept it: steps 2.5 was then run as 24
    a.e.edit(&d, "old motion", "tester", |_, _| Ok((vec![tenon_core::tools::set("mo1", "kind", json!("motion")), tenon_core::tools::set("mo1", "name", json!("old")), tenon_core::tools::set("mo1", "p", json!({"joint": "big axle", "steps": 2.5}))], ()))).unwrap();
    let sc = tenon_core::publish::scene(&d.snap(), "root", "t").unwrap();
    assert_eq!(sc.value["motions"][0]["frames"].as_array().unwrap().len(), 25);
    // run by name it is refused with the reason, and runs with steps given
    assert!(a.err("motion", json!({"name": "old"})).contains("steps"));
    assert_eq!(a.ok("motion", json!({"name": "old", "steps": 4}))["checked"]["positions"], 5);
}


fn sheet(a: &A, name: &str, x: f64) {
    a.ok("sketch", json!({"plane": "XY", "name": name, "shapes": [{"type": "rect", "corner": [x, 0], "w": 40, "h": 20}]}));
    a.ok("feature_add", json!({"type": "patch", "params": {"boundary": name}}));
}

#[test]
fn stitch_says_what_it_joined() {
    // two sheets apart: allowed, but the reply says nothing was joined
    let a = A::new("stitch-apart");
    a.ok("doc_new", json!({"name": "Apart"}));
    sheet(&a, "A", 0.0);
    sheet(&a, "B", 100.0);
    let r = a.ok("feature_add", json!({"type": "stitch", "params": {"solid": false}}));
    assert_eq!(r["state"], "warning", "{r}");
    let m = r["messages"][0].as_str().unwrap();
    assert!(m.contains("nothing was stitched") && m.contains("2 separate sheets") && m.contains("8 open edges"), "{m}");
    // two sheets edge to edge: joined into one, no warning, the shared edge is gone
    let a = A::new("stitch-joined");
    a.ok("doc_new", json!({"name": "Joined"}));
    sheet(&a, "A", 0.0);
    sheet(&a, "B", 40.0);
    let r = a.ok("feature_add", json!({"type": "stitch", "params": {"solid": false}}));
    assert_eq!(r["state"], "ok", "{r}");
    assert_eq!(r["bodies"].as_array().unwrap().len(), 1);
    assert_eq!(open_edges(&a).iter().filter(|e| e["convexity"] == "open").count(), 6, "{:?}", open_edges(&a));
    // two joined, one apart
    let a = A::new("stitch-part");
    a.ok("doc_new", json!({"name": "Part"}));
    sheet(&a, "A", 0.0);
    sheet(&a, "B", 40.0);
    sheet(&a, "C", 200.0);
    let r = a.ok("feature_add", json!({"type": "stitch", "params": {"solid": false}}));
    let m = r["messages"][0].as_str().unwrap_or_else(|| panic!("{r}"));
    assert!(m.contains("stitched 1 edge pairs") && m.contains("2 separate sheets"), "{m}");
    // closed surfaces still become a solid: tools.rs surfaces_are_stitched_into_a_solid
}

#[test]
fn strength_keeps_small_displacements() {
    // steel 100 x 10 x 10, 100 N along it: FL/EA = 0.0005 mm
    let a = A::new("strength");
    a.ok("doc_new", json!({"name": "Bar"}));
    a.ok("feature_add", json!({"type": "box", "params": {"size": [100, 10, 10], "at": [50, 0, 0]}}));
    a.ok("component_edit", json!({"material": "steel"}));
    let r = a.ok("analyze", json!({"supports": [{"faces": {"min": "X"}}], "loads": [{"faces": {"max": "X"}, "force": [100, 0, 0]}], "picture": false, "quality": "draft"}));
    let u = r["max_displacement_mm"].as_f64().unwrap();
    assert!((u - 0.0005).abs() < 0.00005, "{r}");
    let t = r["summary"].as_str().unwrap();
    assert!(t.contains(&format!("Largest displacement {} mm", tenon_core::strength::sig(u, 2))) && !t.contains("Largest displacement 0 mm"), "{t}");
    // nothing holds it: refused, no result
    let e = a.err("analyze", json!({"loads": [{"faces": {"max": "X"}, "force": [100, 0, 0]}], "picture": false, "quality": "draft"}));
    assert!(e.contains("nothing holds"), "{e}");
}

#[test]
fn sketch_shape_and_its_constraints_undo_together() {
    let a = A::new("sketchundo");
    a.ok("doc_new", json!({"name": "S"}));
    let k = a.ok("sketch", json!({"shapes": [{"type": "line", "a": [0, 0], "b": [10, 0]}], "name": "K"}))["id"].as_str().unwrap().to_string();
    let counts = || {
        let g = a.ok("sketch_get", json!({"sketch": k}));
        (g["entities"].as_object().unwrap().len(), g["constraints"].as_object().unwrap().len())
    };
    let first = a.ok("sketch_get", json!({"sketch": k}))["entities"].as_object().unwrap().keys().next().unwrap().clone();
    let start = counts();
    // the old way: two calls, two undo steps
    let r = a.ok("sketch_edit", json!({"sketch": k, "label": "Draw: line", "add": [{"type": "line", "a": [10, 0], "b": [10, 8]}]}));
    let id = r["added"][0][0].as_str().unwrap().to_string();
    a.ok("sketch_edit", json!({"sketch": k, "constrain": [{"type": "coincident", "of": [format!("{id}.a"), format!("{first}.b")]}, {"type": "vertical", "of": [id]}]}));
    let two = counts();
    a.ok("undo", json!({}));
    assert_eq!(counts().0, two.0, "one undo after two calls leaves the line");
    a.ok("undo", json!({}));
    assert_eq!(counts(), start);
    // one call: the shape and its constraints by placeholder
    let r = a.ok("sketch_edit", json!({"sketch": k, "label": "Draw: line", "add": [{"type": "line", "a": [10, 0], "b": [10, 8]}],
        "constrain": [{"type": "coincident", "of": ["$1.a", format!("{first}.b")]}, {"type": "vertical", "of": ["$1"]}]}));
    let id = r["added"][0][0].as_str().unwrap().to_string();
    let g = a.ok("sketch_get", json!({"sketch": k}));
    let of: Vec<Value> = g["constraints"].as_object().unwrap().values().map(|c| c["of"].clone()).collect();
    assert!(of.contains(&json!([format!("{id}.a"), format!("{first}.b")])) && of.contains(&json!([id])), "{of:?}");
    let one = counts();
    assert_eq!(one, two);
    a.ok("undo", json!({}));
    assert_eq!(counts(), start, "one undo removes the line and its constraints");
    a.ok("undo", json!({"redo": true}));
    assert_eq!(counts(), one, "one redo brings both back");
    // bad placeholders are refused and change nothing
    for p in ["$2", "$1.5", "$0", "$x"] {
        let e = a.err("sketch_edit", json!({"sketch": k, "add": [{"type": "line", "a": [0, 5], "b": [5, 5]}], "constrain": [{"type": "horizontal", "of": [p]}]}));
        assert!(e.contains(p), "{e}");
    }
    assert_eq!(counts(), one);
}

#[test]
fn two_kept_milling_programs_are_listed_and_opened() {
    let a = A::new("camtwo");
    let path = std::env::temp_dir().join(format!("tenon-audit-cam-{}.tenon", std::process::id()));
    let _ = std::fs::remove_file(&path);
    a.ok("doc_new", json!({"name": "Plate", "path": path}));
    a.ok("feature_add", json!({"type": "box", "params": {"size": [60, 40, 20]}}));
    a.ok("cam", json!({"action": "save", "name": "A-demo", "ops": [{"type": "face", "tool": 10}]}));
    a.ok("cam", json!({"action": "save", "name": "B-demo", "ops": [{"type": "face", "tool": 6}, {"type": "profile", "tool": 6}], "post": "linuxcnc"}));
    a.ok("doc_close", json!({}));
    a.ok("doc_open", json!({"path": path}));
    let l = a.ok("cam", json!({"action": "list"}))["programs"].clone();
    let names: Vec<&str> = l.as_array().unwrap().iter().map(|p| p["name"].as_str().unwrap()).collect();
    assert_eq!(names, ["A-demo", "B-demo"], "{l}");
    assert_eq!((l[0]["ops"].clone(), l[1]["ops"].clone()), (json!(1), json!(2)));
    let ids: Vec<String> = l.as_array().unwrap().iter().map(|p| p["id"].as_str().expect("list gives ids").to_string()).collect();
    assert_ne!(ids[0], ids[1]);
    for (key, ops) in [(&json!("A-demo"), 1), (&json!("B-demo"), 2), (&json!(ids[0]), 1), (&json!(ids[1]), 2)] {
        let r = a.ok("cam", json!({"name": key, "gcode": true}));
        assert_eq!(r["ops"].as_array().map(|o| o.len()), Some(ops), "{key}: {r}");
        assert_eq!(r["post"], if ops == 1 { "grbl" } else { "linuxcnc" }, "{key}");
    }
    assert!(a.ok("cam", json!({"name": "B-demo", "gcode": true}))["gcode"].as_str().unwrap().len() > 100);
    let e = a.err("cam", json!({"name": "C-demo"}));
    assert!(e.contains("A-demo") && e.contains("B-demo"), "{e}");
    let _ = std::fs::remove_file(&path);
}
