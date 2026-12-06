//! A catalogue of custom features: an index and one JavaScript file per package. The same layout works as a folder on
//! any web server, for instance in a git repository; a Tenon server also accepts new packages from its accounts.
use parking_lot::Mutex;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

pub struct Catalog {
    dir: PathBuf,
    lock: Mutex<()>,
}

pub fn digest(t: &[u8]) -> String {
    use sha2::Digest;
    sha2::Sha256::digest(t)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

pub fn name_ok(n: &str) -> bool {
    n.len() <= 60
        && n.chars().next().is_some_and(|c| c.is_ascii_lowercase())
        && n.chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
}

impl Catalog {
    pub fn open(data: &Path) -> Catalog {
        Catalog {
            dir: data.join("catalog"),
            lock: Mutex::new(()),
        }
    }
    pub fn index(&self) -> Value {
        std::fs::read(self.dir.join("index.json"))
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_else(|| json!({"tenon_catalog": 1, "packages": []}))
    }
    pub fn file(&self, f: &str) -> Option<Vec<u8>> {
        let n = f.strip_suffix(".js")?;
        name_ok(n).then(|| std::fs::read(self.dir.join(f)).ok())?
    }
    /// Only the author of a package, or an administrator, replaces it.
    pub fn publish(&self, v: &Value, user: &str, admin: bool) -> Result<Value, String> {
        let name = v["name"].as_str().unwrap_or("");
        let src = v["source"].as_str().unwrap_or("");
        if !name_ok(name) {
            return Err("a package name has lower case letters, digits and _".into());
        }
        if src.is_empty() || src.len() > 400_000 {
            return Err("the source is empty or too long".into());
        }
        let _g = self.lock.lock();
        let mut ix = self.index();
        let l = ix["packages"]
            .as_array_mut()
            .ok_or("the catalogue is damaged")?;
        let mut ver = 1;
        if let Some(old) = l.iter().find(|p| p["name"] == name) {
            if old["author"] != user && !admin {
                return Err(format!(
                    "'{name}' belongs to {}: choose another name",
                    old["author"].as_str().unwrap_or("somebody else")
                ));
            }
            ver = old["version"].as_u64().unwrap_or(0) + 1;
        }
        l.retain(|p| p["name"] != name);
        let t = |k: &str, n: usize| {
            v[k].as_str()
                .unwrap_or("")
                .chars()
                .take(n)
                .collect::<String>()
        };
        let e = json!({"name": name, "label": t("label", 80), "doc": t("doc", 600), "group": t("group", 40), "features": v["features"], "author": user, "version": ver, "license": t("license", 40), "file": format!("{name}.js"), "sha256": digest(src.as_bytes()), "updated": tenon_doc::doc::now_ms()});
        l.push(e.clone());
        l.sort_by(|a, b| a["name"].as_str().cmp(&b["name"].as_str()));
        std::fs::create_dir_all(&self.dir).map_err(|e| e.to_string())?;
        crate::write_atomic(&self.dir.join(format!("{name}.js")), src.as_bytes())?;
        crate::write_atomic(
            &self.dir.join("index.json"),
            serde_json::to_string_pretty(&ix)
                .unwrap_or_default()
                .as_bytes(),
        )?;
        Ok(e)
    }
    pub fn remove(&self, name: &str, user: &str, admin: bool) -> Result<(), String> {
        let _g = self.lock.lock();
        let mut ix = self.index();
        let l = ix["packages"]
            .as_array_mut()
            .ok_or("the catalogue is damaged")?;
        let i = l
            .iter()
            .position(|p| p["name"] == name)
            .ok_or("no such package")?;
        if l[i]["author"] != user && !admin {
            return Err("only its author may remove a package".into());
        }
        l.remove(i);
        let _ = std::fs::remove_file(self.dir.join(format!("{name}.js")));
        crate::write_atomic(
            &self.dir.join("index.json"),
            serde_json::to_string_pretty(&ix)
                .unwrap_or_default()
                .as_bytes(),
        )
    }
}
