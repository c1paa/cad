// cargo run -p tenon-core --example import_report -- files...   prints what an import made of each file
use serde_json::json;
use tenon_core::tools::{call, Session};
fn main() {
    let dir = std::env::temp_dir().join(format!("tenon-fc-{}", std::process::id()));
    let e = tenon_core::engine::Engine::new(dir.clone());
    for f in std::env::args().skip(1) {
        let s = Session::new("x");
        let t = std::time::Instant::now();
        let r = call(&e, &s, "import_file", &json!({"path": f, "new_doc": true})).map(|r| r.value);
        println!(
            "\n== {} ({:.1} s)",
            f.rsplit('/').next().unwrap(),
            t.elapsed().as_secs_f64()
        );
        match r {
            Err(e) => println!("   ERROR {e}"),
            Ok(v) => {
                println!(
                    "   features {} replaced {} parameters {}",
                    v["features"], v["replaced_by_geometry"], v["parameters"]
                );
                for c in v["components"].as_array().into_iter().flatten().take(12) {
                    println!("   {c}");
                }
                for n in v["notes"].as_array().into_iter().flatten().take(20) {
                    println!("   - {}", n.as_str().unwrap_or(""));
                }
                let o = call(&e, &s, "doc_overview", &json!({"full": true}))
                    .unwrap()
                    .value;
                for c in o["components"].as_array().unwrap().iter().take(3) {
                    println!(
                        "   {}: {}",
                        c["name"],
                        c["features"]
                            .as_array()
                            .unwrap()
                            .iter()
                            .take(40)
                            .map(|f| format!(
                                "{}{}",
                                f["type"].as_str().unwrap(),
                                if f["state"].is_null() {
                                    String::new()
                                } else {
                                    format!("[{}: {}]", f["state"], f["messages"])
                                }
                            ))
                            .collect::<Vec<_>>()
                            .join(", ")
                    );
                }
                if std::env::var("PNG").is_ok() {
                    if let Ok(r) = call(&e, &s, "render", &json!({})) {
                        std::fs::write(format!("{f}.png"), &r.images[0]).unwrap();
                    }
                }
            }
        }
    }
    let _ = std::fs::remove_dir_all(dir);
}
