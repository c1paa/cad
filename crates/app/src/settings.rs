//! Personal settings, kept in one JSON file.
use serde_json::{json, Value};
use tenon_core::engine::{data_dir, write_atomic};

fn file() -> std::path::PathBuf {
    data_dir().join("settings.json")
}
pub fn load() -> Value {
    std::fs::read_to_string(file())
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .filter(|v: &Value| v.is_object())
        .unwrap_or_else(|| json!({}))
}
pub fn save(ch: &Value) -> Result<Value, String> {
    let mut v = load();
    for (k, x) in ch.as_object().ok_or("settings must be an object")? {
        v[k] = x.clone();
    }
    write_atomic(
        &file(),
        serde_json::to_string_pretty(&v)
            .unwrap_or_default()
            .as_bytes(),
    )?;
    Ok(v)
}
pub fn user_name() -> String {
    load()["name"]
        .as_str()
        .filter(|s| !s.is_empty())
        .map(String::from)
        .unwrap_or_else(|| {
            std::env::var("USER")
                .or_else(|_| std::env::var("USERNAME"))
                .unwrap_or_else(|_| "me".into())
        })
}
