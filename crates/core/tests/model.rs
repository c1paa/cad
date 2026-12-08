//! End-to-end checks of modelling: document in, solid out, numbers compared with hand calculations.
use serde_json::{json, Value};
use std::f64::consts::PI;
use std::sync::atomic::AtomicBool;
use tenon_core::doc::{between, Store};
use tenon_core::eval::{evaluate, Cache, CompResult};
use tenon_core::sketch::Maker;

struct T {
    s: Store,
    c: Cache,
}

impl T {
    fn new(params: &[(&str, &str)]) -> T {
        let mut s = Store::new("test", "qq");
        s.tag = String::new();
        for (i, (n, e)) in params.iter().enumerate() {
            s.commit("p", "t", vec![(format!("v{i}"), "kind".into(), json!("param")), (format!("v{i}"), "name".into(), json!(n)), (format!("v{i}"), "expr".into(), json!(e))]);
        }
        T { s, c: Cache::default() }
    }
    fn add(&mut self, ty: &str, p: Value) -> String {
        let mut p = p.as_object().unwrap().clone();
        let id = self.s.new_id("f", &[]);
        let v = self.s.view();
        let pos = between(v.comps["root"].features.last().map_or("", |f| f.pos.as_str()), None);
        let mut sets: Vec<(String, String, Value)> = vec![];
        let mut set = |k: &str, v: Value| sets.push((id.clone(), k.into(), v));
        set("kind", json!("feature"));
        set("component", json!("root"));
        set("type", json!(ty));
        set("name", json!(format!("{ty} {id}")));
        set("pos", json!(pos));
        if ty == "sketch" {
            let sc = v.scope();
            let mut m = Maker::new(vec![], vec![], &sc, "");
            for s in p.remove("shapes").unwrap().as_array().unwrap() {
                m.add(s).unwrap();
            }
            for (k, v) in m.ents {
                set(&format!("e.{k}"), v);
            }
            for (k, v) in m.cons {
                set(&format!("c.{k}"), v);
            }
        }
        tenon_core::spec::validate(ty, &p, false).unwrap();
        for (k, v) in p {
            set(&format!("p.{k}"), v);
        }
        self.s.commit("add", "t", sets);
        id
    }
    fn set(&mut self, o: &str, k: &str, v: Value) {
        self.s.commit("set", "t", vec![(o.into(), k.into(), v)]);
    }
    fn raw(&mut self) -> CompResult {
        let v = self.s.view();
        evaluate(&v.comps["root"], &v.scope(), &self.s.blobs, &v.plugins, &mut self.c, None, &AtomicBool::new(false))
    }
    fn ok(&mut self) -> CompResult {
        let r = self.raw();
        for s in &r.status {
            assert!(s.state != "error", "{}: {:?}", s.id, s.messages);
        }
        for b in &r.state.bodies {
            assert_eq!(b.shape.check(), None, "body {} is invalid", b.id);
        }
        r
    }
    fn vol(&mut self) -> f64 {
        self.ok().state.bodies.iter().map(|b| b.shape.props().volume).sum()
    }
}

fn near(a: f64, b: f64) {
    assert!((a - b).abs() < 1e-4 * b.abs().max(1.0), "{a} is not {b}");
}

#[test]
fn plate_with_hole_and_fillets() {
    let mut t = T::new(&[("w", "60"), ("d", "10")]);
    t.add("sketch", json!({"plane": "XY", "shapes": [{"type": "rect", "center": [0, 0], "w": "w", "h": 40}, {"type": "circle", "center": [0, 0], "d": "d"}]}));
    t.add("extrude", json!({"profile": "f1", "distance": 5}));
    near(t.vol(), (2400.0 - PI * 25.0) * 5.0);
    t.add("fillet", json!({"edges": {"parallel": "Z", "convex": true}, "r": 4}));
    let corner = (16.0 - PI * 4.0) * 4.0;
    near(t.vol(), (2400.0 - PI * 25.0 - corner) * 5.0);
    // a parameter change reaches everything
    t.set("v0", "expr", json!("100"));
    near(t.vol(), (4000.0 - PI * 25.0 - corner) * 5.0);
}

#[test]
fn face_names_survive_dimension_changes() {
    let mut t = T::new(&[("w", "40")]);
    t.add("sketch", json!({"plane": "XY", "shapes": [{"type": "rect", "corner": [0, 0], "w": "w", "h": 30}]}));
    t.add("extrude", json!({"profile": "f1", "distance": 10}));
    let r = t.ok();
    let names: Vec<String> = r.state.topo(0).faces.iter().map(|f| f.name.clone()).collect();
    for n in ["f2.start", "f2.end", "f2.e1", "f2.e2", "f2.e3", "f2.e4"] {
        assert!(names.contains(&n.to_string()), "{n} in {names:?}");
    }
    // the edge between the top and the right side
    t.add("chamfer", json!({"edges": ["f2.e2|f2.end"], "d": 2}));
    near(t.vol(), 40.0 * 30.0 * 10.0 - 2.0 * 30.0);
    t.set("v0", "expr", json!("75"));
    near(t.vol(), 75.0 * 30.0 * 10.0 - 2.0 * 30.0);
    let r = t.ok();
    let c = r.state.topo(0);
    let cf = c.faces.iter().find(|f| f.name.starts_with("f3.")).unwrap();
    assert!((cf.center.x - 74.0).abs() < 1e-6, "{cf:?}");
}

#[test]
fn sketch_on_face_cut_and_boss() {
    let mut t = T::new(&[]);
    t.add("box", json!({"size": [40, 40, 10]}));
    t.add("sketch", json!({"plane": "f1.top", "shapes": [{"type": "circle", "center": [10, 5], "d": 8}]}));
    t.add("extrude", json!({"profile": "f2", "distance": 4, "op": "cut"}));
    near(t.vol(), 16000.0 - PI * 16.0 * 4.0);
    // the hole is where the model coordinates say
    let r = t.ok();
    let topo = r.state.topo(0);
    let h = topo.faces.iter().find(|f| f.kind == "cylinder").unwrap();
    assert!((h.origin.unwrap().x - 10.0).abs() < 1e-9 && (h.origin.unwrap().y - 5.0).abs() < 1e-9 && h.inner);
    t.add("extrude", json!({"profile": "f2", "extent": "through", "op": "cut"}));
    near(t.vol(), 16000.0 - PI * 16.0 * 10.0);
    t.add("sketch", json!({"plane": "f1.top", "shapes": [{"type": "rect", "center": [-10, 0], "w": 6, "h": 6}]}));
    t.add("extrude", json!({"profile": "f5", "distance": 7}));
    near(t.vol(), 16000.0 - PI * 160.0 + 36.0 * 7.0);
    assert_eq!(t.ok().state.bodies.len(), 1);
}

#[test]
fn revolve_sweep_loft_coil() {
    let mut t = T::new(&[]);
    t.add("sketch", json!({"plane": "XZ", "shapes": [{"type": "rect", "corner": [10, 0], "w": 5, "h": 20}]}));
    t.add("revolve", json!({"profile": "f1", "axis": "Z"}));
    near(t.vol(), PI * (225.0 - 100.0) * 20.0);
    let mut t = T::new(&[]);
    t.add("sketch", json!({"plane": "XZ", "shapes": [{"type": "line", "a": [0, 0], "b": [0, 50]}]}));
    t.add("sketch", json!({"plane": "XY", "shapes": [{"type": "circle", "center": [0, 0], "d": 10}, {"type": "circle", "center": [0, 0], "d": 6}]}));
    t.add("sweep", json!({"profile": "f2", "path": "f1"}));
    near(t.vol(), PI * (25.0 - 9.0) * 50.0);
    let mut t = T::new(&[]);
    t.add("sketch", json!({"plane": "XY", "shapes": [{"type": "rect", "center": [0, 0], "w": 20, "h": 20}]}));
    t.add("plane", json!({"base": "XY", "offset": 30}));
    t.add("sketch", json!({"plane": "f2", "shapes": [{"type": "rect", "center": [0, 0], "w": 10, "h": 10}]}));
    t.add("loft", json!({"sections": ["f1", "f3"], "ruled": true}));
    near(t.vol(), 30.0 / 3.0 * (400.0 + 100.0 + 200.0));
    let mut t = T::new(&[]);
    t.add("coil", json!({"diameter": 20, "pitch": 4, "turns": 5, "size": 2}));
    let len = 5.0 * ((PI * 20.0).powi(2) + 16.0f64).sqrt();
    let v = t.vol();
    assert!((v - PI * len).abs() < 0.01 * v, "{v} vs {}", PI * len);
}

#[test]
fn holes_patterns_mirror() {
    let mut t = T::new(&[("n", "6")]);
    t.add("cylinder", json!({"d": 60, "h": 8}));
    t.add("hole", json!({"on": "f1.top", "at": [[22, 0]], "d": 5}));
    t.add("pattern_circular", json!({"features": ["f2"], "axis": "Z", "count": "n"}));
    let disc = PI * 900.0 * 8.0;
    near(t.vol(), disc - 6.0 * PI * 6.25 * 8.0);
    t.set("v0", "expr", json!("8"));
    near(t.vol(), disc - 8.0 * PI * 6.25 * 8.0);
    let mut t = T::new(&[]);
    t.add("box", json!({"size": [60, 30, 20]}));
    t.add("hole", json!({"on": "f1.top", "at": [[20, 0]], "screw": "M5", "kind": "counterbore"}));
    t.add("mirror", json!({"features": ["f2"], "plane": "YZ"}));
    let one = PI * 2.75f64.powi(2) * (20.0 - 5.4) + PI * 25.0 * 5.4;
    near(t.vol(), 36000.0 - 2.0 * one);
    t.add("pattern_linear", json!({"bodies": "f1/1", "dir": "Y", "count": 2, "spacing": 50, "op": "new"}));
    assert_eq!(t.ok().state.bodies.len(), 2);
}

#[test]
fn holes_take_sizes_from_thread_tables() {
    let through = |d: f64| PI * (d / 2.0).powi(2) * 20.0;
    let cbore = |d: f64, hd: f64, hh: f64| PI * (d / 2.0).powi(2) * (20.0 - hh) + PI * (hd / 2.0).powi(2) * hh;
    let one = |p: Value| {
        let mut t = T::new(&[]);
        t.add("box", json!({"size": [60, 30, 20]}));
        t.add("hole", p);
        36000.0 - t.vol()
    };
    // the sizes of the old M2..M20 table: an M8 document builds as before
    near(one(json!({"on": "f1.top", "at": [[0, 0]], "screw": "M8"})), through(9.0));
    near(one(json!({"on": "f1.top", "at": [[0, 0]], "screw": "M8", "kind": "counterbore"})), cbore(9.0, 15.0, 8.6));
    near(one(json!({"on": "f1.top", "at": [[0, 0]], "screw": "M8", "fit": "tap", "thread": "M8"})), through(6.8));
    // a thread alone sizes a tapped hole; fine and pipe threads have their own drills
    near(one(json!({"on": "f1.top", "at": [[0, 0]], "thread": "M8"})), through(6.8));
    near(one(json!({"on": "f1.top", "at": [[0, 0]], "thread": "M8x1"})), through(7.0));
    near(one(json!({"on": "f1.top", "at": [[0, 0]], "screw": "G1/2"})), through(19.0));
    // inch: ASME B18.2.8 normal clearance 7.1, counterbore 7/16" deep 1/4" + 0.4
    near(one(json!({"on": "f1.top", "at": [[0, 0]], "screw": "1/4-20 UNC", "kind": "counterbore"})), cbore(7.1, 7.0 / 16.0 * 25.4, 6.35 + 0.4));
    near(one(json!({"on": "f1.top", "at": [[0, 0]], "screw": "1/4", "series": "unc", "fit": "tap"})), through(0.201 * 25.4));
    // unknown sizes name the nearest ones
    let mut t = T::new(&[]);
    t.add("box", json!({"size": [60, 30, 20]}));
    t.add("hole", json!({"on": "f1.top", "at": [[0, 0]], "screw": "M7"}));
    let r = t.raw();
    let m = r.status.iter().find(|s| s.state == "error").map(|s| s.messages.join(" ")).unwrap_or_default();
    assert!(m.contains("unknown thread 'M7'") && m.contains("M6") && m.contains("M8"), "{m}");
    let mut t = T::new(&[]);
    t.add("box", json!({"size": [60, 30, 20]}));
    t.add("hole", json!({"on": "f1.top", "at": [[0, 0]], "screw": "G1/2", "fit": "normal"}));
    let r = t.raw();
    assert!(r.status.iter().any(|s| s.messages.iter().any(|m| m.contains("pipe thread"))), "{:?}", r.status.iter().map(|s| &s.messages).collect::<Vec<_>>());
}

#[test]
fn shell_draft_split_offset_delete() {
    let mut t = T::new(&[]);
    t.add("box", json!({"size": [40, 30, 20]}));
    t.add("shell", json!({"open": "f1.top", "t": 2}));
    near(t.vol(), 24000.0 - 36.0 * 26.0 * 18.0);
    t.add("split", json!({"by": "YZ"}));
    assert_eq!(t.ok().state.bodies.len(), 2);
    let mut t = T::new(&[]);
    t.add("box", json!({"size": [40, 30, 20]}));
    t.add("offset_face", json!({"faces": "f1.right", "d": 5}));
    near(t.vol(), 45.0 * 30.0 * 20.0);
    // the moved face keeps its name
    t.add("offset_face", json!({"faces": "f1.right", "d": -10}));
    near(t.vol(), 35.0 * 30.0 * 20.0);
    t.add("hole", json!({"on": "f1.top", "at": [[0, 0]], "d": 6}));
    t.add("offset_face", json!({"faces": {"type": "cylinder"}, "d": -1}));
    near(t.vol(), 21000.0 - PI * 16.0 * 20.0);
    t.add("delete_face", json!({"faces": {"type": "cylinder"}}));
    near(t.vol(), 21000.0);
    t.add("draft", json!({"faces": "f1.left", "neutral": "XY", "angle": 5}));
    assert!((t.vol() - 21000.0).abs() > 100.0);
}

#[test]
fn extrude_extents_and_taper() {
    let mut t = T::new(&[]);
    t.add("box", json!({"size": [40, 40, 10], "at": [0, 0, 50]}));
    t.add("sketch", json!({"plane": "XY", "shapes": [{"type": "circle", "center": [0, 0], "d": 10}]}));
    t.add("extrude", json!({"profile": "f2", "extent": "to", "to": "f1.bottom"}));
    near(t.vol(), 16000.0 + PI * 25.0 * 50.0);
    assert_eq!(t.ok().state.bodies.len(), 1);
    let mut t = T::new(&[]);
    t.add("sketch", json!({"plane": "XY", "shapes": [{"type": "rect", "center": [0, 0], "w": 20, "h": 20}]}));
    t.add("extrude", json!({"profile": "f1", "extent": "symmetric", "distance": 10}));
    let r = t.ok();
    assert!((r.state.bounds().0.z + 5.0).abs() < 1e-6);
    let mut t = T::new(&[]);
    t.add("sketch", json!({"plane": "XY", "shapes": [{"type": "rect", "center": [0, 0], "w": 20, "h": 20}]}));
    t.add("extrude", json!({"profile": "f1", "distance": 10, "taper": -10}));
    let b = 20.0 - 2.0 * 10.0 * (10f64).to_radians().tan();
    near(t.vol(), 10.0 / 3.0 * (400.0 + b * b + 20.0 * b));
    // round and rounded profiles take other paths through the kernel
    for (a, sh) in [(5.0f64, json!([{"type": "circle", "center": [0, 0], "d": 20}])), (-5.0, json!([{"type": "circle", "center": [0, 0], "d": 20}]))] {
        let mut t = T::new(&[]);
        t.add("sketch", json!({"plane": "XY", "shapes": sh}));
        t.add("extrude", json!({"profile": "f1", "distance": 10, "taper": a}));
        let r = 10.0 + 10.0 * a.to_radians().tan();
        near(t.vol(), PI * 10.0 / 3.0 * (100.0 + r * r + 10.0 * r));
    }
    let mut t = T::new(&[]);
    t.add("sketch", json!({"plane": "XY", "shapes": [{"type": "rect", "center": [0, 0], "w": 40, "h": 20, "r": 5}]}));
    t.add("extrude", json!({"profile": "f1", "distance": 10, "taper": -5}));
    let full = (800.0 - (100.0 - PI * 25.0)) * 10.0;
    let v = t.vol();
    assert!(v < full * 0.97 && v > full * 0.85, "{v} {full}");
}

#[test]
fn errors_explain_themselves() {
    let mut t = T::new(&[]);
    t.add("box", json!({"size": [40, 40, 10]}));
    t.add("fillet", json!({"edges": "f1.nose", "r": 2}));
    let r = t.raw();
    assert!(r.status[1].messages[0].contains("f1.top"), "{:?}", r.status[1]);
    // the model before the broken feature stays
    assert_eq!(r.state.bodies.len(), 1);
    t.add("sketch", json!({"plane": "XY", "shapes": [{"type": "circle", "center": [100, 0], "d": 8}]}));
    t.add("extrude", json!({"profile": "f3", "distance": 5, "op": "cut"}));
    let r = t.raw();
    assert!(r.status[3].messages[0].contains("removes nothing"), "{:?}", r.status[3]);
    t.add("fillet", json!({"edges": "f1.top", "r": 30}));
    assert_eq!(t.raw().status[4].state, "error");
}

#[test]
fn regions_and_text() {
    let mut t = T::new(&[]);
    t.add("sketch", json!({"plane": "XY", "shapes": [{"type": "circle", "center": [0, 0], "d": 20}, {"type": "circle", "center": [12, 0], "d": 20}]}));
    t.add("extrude", json!({"profile": "f1", "distance": 1, "regions": [[6, 0]]}));
    let (r, d) = (10.0f64, 12.0f64);
    let lens = 2.0 * r * r * (d / 2.0 / r).acos() - d / 2.0 * (4.0 * r * r - d * d).sqrt();
    near(t.vol(), lens);
    t.add("extrude", json!({"profile": "f1", "distance": 2, "op": "new"}));
    near(t.vol(), lens + 2.0 * (2.0 * PI * 100.0 - lens));
    let mut t = T::new(&[]);
    t.add("box", json!({"size": [80, 20, 4]}));
    t.add("sketch", json!({"plane": "f1.top", "shapes": [{"type": "text", "text": "TENON 8", "size": 8, "at": [-30, -4]}]}));
    t.add("extrude", json!({"profile": "f2", "distance": 1}));
    let v = t.vol();
    assert!(v > 6400.0 + 80.0 && v < 6400.0 + 400.0, "{v}");
}

#[test]
fn cache_reuses_what_did_not_change() {
    let mut t = T::new(&[]);
    t.add("box", json!({"size": [40, 40, 10]}));
    t.add("sketch", json!({"plane": "XY", "shapes": [{"type": "circle", "center": [0, 0], "d": 8}]}));
    t.add("fillet", json!({"edges": "f1.top", "r": 2}));
    t.ok();
    // an unused sketch costs only itself
    t.set("f2", "p.offset", json!(5));
    let r = t.ok();
    assert_eq!(r.status.iter().map(|s| s.cached).collect::<Vec<_>>(), [true, false, true]);
}

#[test]
fn library_parts_build() {
    let mut t = T::new(&[]);
    for f in ["fasteners", "gears", "profiles", "mechanics"] {
        let src = std::fs::read_to_string(format!("{}/../../libs/{f}.js", env!("CARGO_MANIFEST_DIR"))).unwrap();
        for (i, m) in tenon_core::plugin::describe(&src).unwrap().into_iter().enumerate() {
            let n = m["name"].as_str().unwrap();
            let o = format!("g{f}{i}");
            t.s.commit("p", "t", vec![(o.clone(), "kind".into(), json!("plugin")), (o.clone(), "name".into(), json!(n)), (o, "source".into(), json!(src))]);
        }
    }
    t.s.commit("b", "t", vec![]);
    let names: Vec<(String, Value)> = t.s.view().plugins.iter().map(|(n, (_, s))| (n.clone(), tenon_core::plugin::describe(s).unwrap().into_iter().find(|m| m["name"] == n.as_str()).unwrap()["example"].clone())).collect();
    let mut bad = vec![];
    for (n, ex) in names {
        let mut t2 = T { s: t.s.clone(), c: Cache::default() };
        let mut ex = ex;
        if n == "vent_grid" {
            t2.add("box", json!({"size": [60, 40, 3]}));
            ex["on"] = json!("f1.top");
        }
        let id = t2.add("custom", json!({"plugin": n, "args": ex}));
        let time = std::time::Instant::now();
        let r = t2.raw();
        let s = r.status.iter().find(|s| s.id == id).unwrap();
        let ok = s.state == "ok" && r.state.bodies.iter().all(|b| b.shape.check().is_none() && b.shape.props().volume > 0.0);
        println!("{n}: {} bodies, {:.0} ms {}", r.state.bodies.len(), time.elapsed().as_secs_f64() * 1e3, if ok { "" } else { "BAD" });
        if !ok {
            bad.push(format!("{n}: {:?} {:?}", s.messages, r.state.bodies.iter().map(|b| b.shape.check()).collect::<Vec<_>>()));
        }
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

// --- history keys and signatures of references (decisions/0019)

/// The side edges of an extruded "D" both lie between f2.e1 and f2.e2; their #1/#2 numbers follow position.
fn d_part(h: &str) -> T {
    let mut t = T::new(&[("h", h)]);
    t.add("sketch", json!({"plane": "XY", "shapes": [
        {"type": "line", "a": [0, 0], "b": [20, "h"]},
        {"type": "arc", "c": [10, "h/2"], "a": [20, "h"], "b": [0, 0]}]}));
    t.add("extrude", json!({"profile": "f1", "distance": 5}));
    t
}

fn fillet_x(t: &mut T) -> f64 {
    let r = t.ok();
    let topo = r.state.topo(0);
    topo.faces.iter().find(|f| f.name.starts_with("f3.")).unwrap().center.x
}

#[test]
fn a_history_key_tells_apart_edges_between_the_same_faces() {
    let mut t = d_part("5");
    let r = t.ok();
    let topo = r.state.topo(0);
    let start = topo.edges.iter().find(|e| e.hist.as_deref() == Some("f2.e1.a")).unwrap();
    assert!(start.mid.x.abs() < 1e-6, "{start:?}");
    assert_eq!(start.name, "f2.e1|f2.e2#1");
    t.add("fillet", json!({"edges": [{"ref": "f2.e1|f2.e2#1", "hist": "f2.e1.a"}], "r": 1}));
    assert!(fillet_x(&mut t) < 2.0);
    // the line now runs downwards: the edge at the origin becomes #2, the history key still finds it
    t.set("v0", "expr", json!("-5"));
    assert!(fillet_x(&mut t) < 2.0);
    let mut t = d_part("-5");
    let r = t.ok();
    assert_eq!(r.state.topo(0).edges.iter().find(|e| e.hist.as_deref() == Some("f2.e1.b")).map(|e| e.name.clone()), Some("f2.e1|f2.e2#1".into()));
    // the history key alone names the edge too
    t.add("fillet", json!({"edges": ["f2.e1.a"], "r": 1}));
    assert!(fillet_x(&mut t) < 2.0);
}

#[test]
fn a_signature_picks_between_equal_names() {
    let mut t = d_part("-5");
    t.add("fillet", json!({"edges": [{"ref": "f2.e1|f2.e2#1", "sig": {"c": [0, 0, 2.5], "dir": [0, 0, 1], "len": 5}}], "r": 1}));
    assert!(fillet_x(&mut t) < 2.0);
}

#[test]
fn a_lost_edge_is_an_error_that_says_where_it_was() {
    let mut t = T::new(&[]);
    t.add("sketch", json!({"plane": "XY", "shapes": [{"type": "rect", "corner": [0, 0], "w": 40, "h": 30}]}));
    t.add("sketch", json!({"plane": "XY", "shapes": [{"type": "circle", "center": [0, 0], "d": 20}]}));
    t.add("extrude", json!({"profile": "f1", "distance": 10}));
    let r = t.ok();
    let e = r.state.topo(0).edges.iter().find(|e| e.name == "f3.e2|f3.end").unwrap().clone();
    let sig = json!({"c": [e.mid.x, e.mid.y, e.mid.z], "dir": [0, 1, 0], "len": e.length});
    let f = t.add("chamfer", json!({"edges": [{"ref": "f3.e2|f3.end", "sig": sig}], "d": 1}));
    t.ok();
    // the extrusion now takes the circle: there is no such edge, nothing like it, and the chamfer is not built
    t.set("f3", "p.profile", json!("f2"));
    let r = t.raw();
    let s = r.status.iter().find(|s| s.id == f).unwrap();
    assert_eq!(s.state, "error");
    assert_eq!(s.messages[0], format!("chamfer {f}: edge f3.e2|f3.end is lost (last at [40, 15, 10]); nearest: f3.e1|f3.end. Set edges to the right one."));
    // an old reference without a signature keeps the old message
    t.set(&f, "p.edges", json!(["f3.e2|f3.end"]));
    let r = t.raw();
    let s = r.status.iter().find(|s| s.id == f).unwrap();
    assert!(s.messages[0].starts_with("no edge 'f3.e2|f3.end'"), "{:?}", s.messages);
}

#[test]
fn an_edge_found_by_its_signature_moves_with_a_warning() {
    let mut t = T::new(&[]);
    t.add("box", json!({"size": [40, 30, 10]}));
    let r = t.ok();
    let e = r.state.topo(0).edges.iter().find(|e| e.name == "f1.right|f1.top").unwrap().clone();
    let sig = json!({"c": [e.mid.x, e.mid.y, e.mid.z], "dir": [0, 1, 0], "len": e.length});
    // a name that no longer exists, with the signature of the edge that is there
    let f = t.add("fillet", json!({"edges": [{"ref": "f9.e2|f9.end", "sig": sig}], "r": 2}));
    let r = t.ok();
    let s = r.status.iter().find(|s| s.id == f).unwrap();
    assert_eq!(s.state, "warning");
    assert!(s.messages[0].contains("took f1.right|f1.top by its last position"), "{:?}", s.messages);
    assert_eq!(s.pins.len(), 1);
    assert_eq!(s.pins[0].r, "f9.e2|f9.end");
}

// ---- taper pipe threads and modelled threads (decisions/0038)

fn removed_by(p: Value) -> f64 {
    let mut t = T::new(&[]);
    t.add("box", json!({"size": [40, 40, 30]}));
    t.add("hole", p);
    40.0 * 40.0 * 30.0 - t.vol()
}

fn errors(t: &mut T) -> String {
    t.raw().status.iter().filter(|s| s.state == "error").flat_map(|s| s.messages.clone()).collect::<Vec<_>>().join(" ")
}

#[test]
fn taper_pipe_holes_are_cones() {
    // 1/2 NPT: a cone 1:16 over L2 = 0.5337" from the reamer drill 45/64" at its small end, then that drill
    let (r, l) = (45.0 / 64.0 * 25.4 / 2.0, 0.5337 * 25.4);
    let mouth = r + l / 32.0;
    let cone = PI * l * (mouth * mouth + mouth * r + r * r) / 3.0;
    let flat = |depth: f64| cone + PI * r * r * (depth - l);
    near(removed_by(json!({"on": "f1.top", "at": [[0, 0]], "thread": "1/2 NPT", "depth": 25, "tip": 180})), flat(25.0));
    // wider at the mouth than at the bottom
    let mut t = T::new(&[]);
    t.add("box", json!({"size": [40, 40, 30]}));
    t.add("hole", json!({"on": "f1.top", "at": [[0, 0]], "thread": "1/2 NPT", "depth": 25}));
    let res = t.ok();
    let topo = res.state.topo(0);
    let taper = topo.faces.iter().find(|f| f.name == "f2.taper").expect("the cone is named taper");
    assert_eq!(taper.kind, "cone");
    let s = &res.state.bodies[0].shape;
    let at = |x: f64, z: f64| s.contains(glam::DVec3::new(x, 0.0, z));
    assert!(!at(mouth - 0.05, 29.9) && at(mouth - 0.05, 30.0 - l + 0.5) && at(r + 0.05, 10.0), "the cone opens towards the face");
    // ISO 7-1: Rc (and R, cut as Rc in a hole) drills a cone from d1 - l/16; Rp a parallel hole
    let rc = removed_by(json!({"on": "f1.top", "at": [[0, 0]], "screw": "Rc1/2", "depth": 25, "tip": 180}));
    near(removed_by(json!({"on": "f1.top", "at": [[0, 0]], "thread": "R1/2", "depth": 25, "tip": 180})), rc);
    let (r2, l2) = (17.8 / 2.0, 13.2);
    let m2 = r2 + l2 / 32.0;
    near(rc, PI * l2 * (m2 * m2 + m2 * r2 + r2 * r2) / 3.0 + PI * r2 * r2 * (25.0 - l2));
    near(removed_by(json!({"on": "f1.top", "at": [[0, 0]], "thread": "Rp1/2", "depth": 25, "tip": 180})), PI * 9.5 * 9.5 * 25.0);
    // a through hole: the cone, then the drill to the far side
    near(removed_by(json!({"on": "f1.top", "at": [[0, 0]], "thread": "1/2 NPT"})), flat(30.0));
}

#[test]
fn modelled_threads_cut_a_helix() {
    let plain = |d: f64| PI * (d / 2.0).powi(2) * 15.0;
    let start = std::time::Instant::now();
    let m8 = removed_by(json!({"on": "f1.top", "at": [[0, 0]], "thread": "M8", "modeled": true, "depth": 15, "tip": 180}));
    eprintln!("modelled M8 hole 15 deep: {:?}", start.elapsed());
    assert!(m8 > plain(6.8) && m8 < plain(8.0), "{m8} between {} and {}", plain(6.8), plain(8.0));
    // a cosmetic thread is the drill alone, as before
    near(removed_by(json!({"on": "f1.top", "at": [[0, 0]], "thread": "M8", "depth": 15, "tip": 180})), plain(6.8));
    let left = removed_by(json!({"on": "f1.top", "at": [[0, 0]], "thread": "M8", "modeled": true, "left": true, "depth": 15, "tip": 180}));
    assert!((left - m8).abs() < 1e-3 * m8, "left {left} right {m8}");
    // through a plate 20 thick (the case the prompt times)
    let mut t = T::new(&[]);
    t.add("box", json!({"size": [40, 40, 20]}));
    t.add("hole", json!({"on": "f1.top", "at": [[0, 0]], "thread": "M8", "modeled": true}));
    let start = std::time::Instant::now();
    let r = t.ok();
    eprintln!("modelled M8 through 20: {:?}", start.elapsed());
    let removed = 40.0 * 40.0 * 20.0 - r.state.bodies[0].shape.props().volume;
    assert!(removed > PI * 3.4 * 3.4 * 20.0 && removed < PI * 16.0 * 20.0, "{removed}");
    // the helix is one name, not one per turn
    let topo = r.state.topo(0);
    let names: Vec<&String> = topo.faces.iter().map(|f| &f.name).collect();
    assert!(names.iter().any(|n| n.starts_with("f2.thread")), "{names:?}");
    assert!(names.iter().all(|n| n.starts_with("f1.") || n.starts_with("f2.")), "{names:?}");
    // a taper thread modelled in its cone
    let npt = removed_by(json!({"on": "f1.top", "at": [[0, 0]], "thread": "1/2 NPT", "modeled": true, "depth": 25}));
    assert!(npt > removed_by(json!({"on": "f1.top", "at": [[0, 0]], "thread": "1/2 NPT", "depth": 25})), "{npt}");
    // a clearance hole has no thread to model
    let mut t = T::new(&[]);
    t.add("box", json!({"size": [40, 40, 20]}));
    t.add("hole", json!({"on": "f1.top", "at": [[0, 0]], "screw": "M8", "modeled": true}));
    let m = errors(&mut t);
    assert!(m.contains("drilled for tapping"), "{m}");
}

#[test]
fn external_threads_on_shafts() {
    let shaft = |p: Value| {
        let mut t = T::new(&[]);
        t.add("cylinder", json!({"d": 20, "h": 50}));
        let f = t.add("thread", p);
        let start = std::time::Instant::now();
        let r = t.ok();
        eprintln!("thread {f}: {:?}", start.elapsed());
        (r.state.bodies.iter().map(|b| b.shape.props().volume).sum::<f64>(), r)
    };
    let cyl = |d: f64, h: f64| PI * (d / 2.0).powi(2) * h;
    let (v, r) = shaft(json!({"face": "f1.side", "thread": "M20", "length": 40}));
    // M20: minor d1 = 20 - 1.0825 * 2.5 = 17.29
    assert!(v < cyl(20.0, 50.0) && v > cyl(17.29, 40.0) + cyl(20.0, 10.0), "{v}");
    let topo = r.state.topo(0);
    let names: Vec<&String> = topo.faces.iter().map(|f| &f.name).collect();
    assert!(names.iter().any(|n| n.starts_with("f2.thread")), "{names:?}");
    assert!(names.iter().any(|n| n.starts_with("f2.runout")), "{names:?}");
    let (vl, _) = shaft(json!({"face": "f1.side", "thread": "M20", "length": 40, "left": true}));
    assert!((vl - v).abs() < 1e-3 * v, "left {vl} right {v}");
    // the size comes from the diameter when none is named; cosmetic changes nothing
    let (vd, _) = shaft(json!({"face": "f1.side", "length": 40}));
    near(vd, v);
    let (vc, _) = shaft(json!({"face": "f1.side", "modeled": false}));
    near(vc, cyl(20.0, 50.0));
    // a wrong size says what fits
    let mut t = T::new(&[]);
    t.add("cylinder", json!({"d": 20, "h": 50}));
    t.add("thread", json!({"face": "f1.side", "thread": "M12"}));
    let m = errors(&mut t);
    assert!(m.contains("M20"), "{m}");
    // a taper pipe thread on its pipe: 1/2 NPT on the 0.840" pipe
    let mut t = T::new(&[]);
    t.add("cylinder", json!({"d": 21.336, "h": 30}));
    t.add("thread", json!({"face": "f1.side", "thread": "1/2 NPT"}));
    let v = t.vol();
    assert!(v < cyl(21.336, 30.0) && v > cyl(17.0, 30.0), "{v}");
}
