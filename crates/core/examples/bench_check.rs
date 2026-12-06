//! Scores what an agent built for benchmark tasks.
//!
//!   cargo run -p tenon-core --release --example bench_check -- bench/tasks results/
//!
//! `results/` holds one .tenon file per task, named after the task id (plate-four-holes.tenon ...).
//! Each file is copied before it is opened, so the agent's work stays as it was. Prints one line per task
//! and a JSON summary at the end.
use serde_json::{json, Value};
use tenon_core::engine::Engine;
use tenon_core::tools::{call, Session};

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let (tasks, results) = match a.as_slice() {
        [t, r] => (std::path::PathBuf::from(t), std::path::PathBuf::from(r)),
        _ => {
            eprintln!("usage: bench_check <tasks folder> <results folder>");
            std::process::exit(2);
        }
    };
    let mut files: Vec<_> = std::fs::read_dir(&tasks)
        .expect("tasks folder")
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "json"))
        .collect();
    files.sort();
    let tmp = std::env::temp_dir().join(format!("tenon-bench-check-{}", std::process::id()));
    let e = Engine::new(tmp.join("home"));
    let s = Session::new("bench");
    let (mut solved, mut total, mut rows) = (0, 0, vec![]);
    for f in files {
        let t: Value = serde_json::from_slice(&std::fs::read(&f).unwrap()).unwrap();
        let id = t["id"].as_str().unwrap_or("?").to_string();
        total += 1;
        let src = results.join(format!("{id}.tenon"));
        let row = (|| -> Result<(usize, usize, Vec<String>), String> {
            if !src.exists() {
                return Err("no model".into());
            }
            let copy = tmp.join(format!("{id}.tenon"));
            std::fs::create_dir_all(&tmp).map_err(|e| e.to_string())?;
            std::fs::copy(&src, &copy).map_err(|e| e.to_string())?;
            let d = call(&e, &s, "doc_open", &json!({"path": copy})).map_err(|e| e.to_string())?;
            let doc = d.value["id"].as_str().unwrap_or("").to_string();
            let mut notes = vec![];
            for c in t["checks"].as_array().into_iter().flatten() {
                call(&e, &s, "require", &json!({"doc": doc, "expr": c}))
                    .map_err(|e| e.to_string())?;
            }
            let r = call(&e, &s, "require", &json!({"doc": doc}))
                .map_err(|e| e.to_string())?
                .value;
            let l = r["requirements"].as_array().cloned().unwrap_or_default();
            // the model's own requirements count too: only the task's checks decide
            let mine: Vec<&Value> = l
                .iter()
                .filter(|q| {
                    t["checks"]
                        .as_array()
                        .is_some_and(|c| c.iter().any(|x| *x == q["expr"]))
                })
                .collect();
            let pass = mine.iter().filter(|q| q["state"] == "pass").count();
            for q in mine.iter().filter(|q| q["state"] != "pass") {
                notes.push(format!(
                    "{} -> {} {}",
                    q["expr"].as_str().unwrap_or(""),
                    q["state"].as_str().unwrap_or(""),
                    q.get("error")
                        .map_or_else(|| q["values"].to_string(), |e| e.to_string())
                ));
            }
            let _ = call(&e, &s, "doc_close", &json!({"doc": doc}));
            Ok((pass, mine.len(), notes))
        })();
        match row {
            Ok((p, n, notes)) => {
                let ok = p == n && n > 0;
                solved += ok as usize;
                println!("{} {id}: {p}/{n} checks", if ok { "PASS" } else { "FAIL" });
                for x in &notes {
                    println!("     {x}");
                }
                rows.push(json!({"task": id, "passed": ok, "checks": n, "checks_passed": p, "failures": notes}));
            }
            Err(x) => {
                println!("FAIL {id}: {x}");
                rows.push(json!({"task": id, "passed": false, "error": x}));
            }
        }
    }
    let _ = std::fs::remove_dir_all(&tmp);
    println!(
        "{}",
        json!({"solved": solved, "tasks": total, "share": if total > 0 { solved as f64 / total as f64 } else { 0.0 }, "results": rows})
    );
}
