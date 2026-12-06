//! Measures an assembly of hundreds of parts: building it, saving, opening, recomputing after a change, describing
//! and meshing everything for the window.
//!
//!   cargo run -p tenon-core --release --example big_assembly -- [instances, default 500] [different parts, default 20]
//!
//! Prints one line per step and a JSON summary at the end, to compare between versions.
use serde_json::{json, Value};
use std::time::Instant;
use tenon_core::engine::Engine;
use tenon_core::tools::{call, Session};

fn main() {
    let a: Vec<usize> = std::env::args().skip(1).filter_map(|x| x.parse().ok()).collect();
    let n = a.first().copied().unwrap_or(500).max(1);
    let kinds = a.get(1).copied().unwrap_or(20).clamp(1, n);
    let dir = std::env::temp_dir().join(format!("tenon-big-assembly-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let e = Engine::new(dir.join("home"));
    let s = Session::new("bench");
    let run = |t: &str, v: Value| call(&e, &s, t, &v).unwrap_or_else(|err| panic!("{t} {v}: {err}")).value;
    let mut times: Vec<(&str, f64)> = vec![];
    let mut step = |name: &'static str, f: &mut dyn FnMut()| {
        let t = Instant::now();
        f();
        let ms = t.elapsed().as_secs_f64() * 1000.0;
        println!("{name:>28}: {ms:9.1} ms");
        times.push((name, ms));
    };
    let path = dir.join("big.tenon");
    let mut doc = String::new();
    let mut fillet = String::new();
    let mut volume = 0.0;
    step("build", &mut || {
        doc = run("doc_new", json!({"name": "Big", "path": path}))["doc"].as_str().unwrap().to_string();
        let per = n.div_ceil(kinds);
        let mut placed = 0;
        for k in 0..kinds {
            let name = format!("Part {k}");
            // a plate with holes and rounded corners, a little different each time
            run("component_add", json!({"name": name, "material": "aluminium", "at": [0, (k * 60) as f64, 0]}));
            run("feature_add", json!({"component": name, "type": "box", "params": {"size": [40 + k % 7, 30, 6 + k % 3]}}));
            run("feature_add", json!({"component": name, "type": "hole", "params": {"on": {"faces": {"normal": "Z"}}, "at": [[-12, -8], [12, -8], [-12, 8], [12, 8]], "screw": "M4"}}));
            let f = run("feature_add", json!({"component": name, "type": "fillet", "params": {"edges": {"edges": {"parallel": "Z"}}, "r": 3}}));
            if k == 0 {
                fillet = f["id"].as_str().unwrap().to_string();
            }
            placed += 1;
            let more = per.min(n - placed.min(n));
            if more > 0 {
                let places: Vec<Value> = (1..=more).map(|i| json!({"at": [(i * 50) as f64, (k * 60) as f64, 0], "rot": [0, 0, (i * 15 % 360) as f64]})).collect();
                run("instance_add", json!({"component": name, "places": places}));
                placed += more;
            }
        }
    });
    step("save", &mut || {
        run("doc_save", json!({"doc": doc}));
    });
    let size = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
    step("close", &mut || {
        run("doc_close", json!({"doc": doc}));
    });
    step("open", &mut || {
        doc = run("doc_open", json!({"path": path}))["doc"].as_str().unwrap().to_string();
    });
    step("describe", &mut || {
        run("describe", json!({"doc": doc}));
    });
    step("mass of everything", &mut || {
        volume = run("measure", json!({"doc": doc}))["volume_mm3"].as_f64().unwrap_or(0.0);
    });
    step("change one part, recompute", &mut || {
        run("feature_edit", json!({"doc": doc, "component": "Part 0", "feature": fillet, "params": {"r": 2}}));
    });
    let out = dir.join("big.glb");
    step("mesh all for the window", &mut || {
        run("export_file", json!({"doc": doc, "path": out}));
    });
    let summary = json!({
        "instances": n, "parts": kinds, "file_kb": size / 1024, "volume_cm3": (volume / 100.0).round() / 10.0,
        "ms": times.iter().map(|(k, v)| (k.to_string(), json!((v * 10.0).round() / 10.0))).collect::<serde_json::Map<_, _>>(),
        "version": env!("CARGO_PKG_VERSION"),
    });
    println!("{summary}");
    let _ = std::fs::remove_dir_all(&dir);
}
