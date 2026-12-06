//! Talks to a running Tenon on this computer, and starts one when needed.
use serde_json::{json, Value};
use std::path::PathBuf;
use std::time::{Duration, Instant};
use tenon_core::engine::data_dir;

pub fn info_file() -> PathBuf {
    data_dir().join("server.json")
}

pub fn running() -> Option<(u16, String)> {
    let v: Value = serde_json::from_str(&std::fs::read_to_string(info_file()).ok()?).ok()?;
    let (port, token) = (v["port"].as_u64()? as u16, v["token"].as_str()?.to_string());
    let a = agent(Duration::from_millis(1500));
    let r = a
        .get(format!("http://127.0.0.1:{port}/api/ping"))
        .header("x-tenon-token", &token)
        .call()
        .ok()?;
    (r.status() == 200).then_some((port, token))
}

fn agent(t: Duration) -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_global(Some(t))
        .http_status_as_error(false)
        .build()
        .into()
}

/// Starts a server without a window that ends by itself when nobody uses it.
pub fn ensure() -> Result<(u16, String), String> {
    if let Some(r) = running() {
        return Ok(r);
    }
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let mut c = std::process::Command::new(exe);
    c.args(["serve", "--background"])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        c.process_group(0);
    }
    c.spawn()
        .map_err(|e| format!("the server could not be started: {e}"))?;
    let t = Instant::now();
    while t.elapsed() < Duration::from_secs(20) {
        std::thread::sleep(Duration::from_millis(80));
        if let Some(r) = running() {
            return Ok(r);
        }
    }
    Err("the server did not start within 20 seconds".into())
}

pub fn post(path: &str, body: &Value, headers: &[(&str, &str)]) -> Result<Value, String> {
    let mut last = String::new();
    for _ in 0..2 {
        let (port, token) = ensure()?;
        let a = agent(Duration::from_secs(3600));
        let mut r = a
            .post(format!("http://127.0.0.1:{port}{path}"))
            .header("x-tenon-token", &token)
            .header("content-type", "application/json");
        for (k, v) in headers {
            r = r.header(*k, *v);
        }
        match r.send(body.to_string()) {
            Ok(mut r) => {
                let t = r
                    .body_mut()
                    .with_config()
                    .limit(1 << 30)
                    .read_to_string()
                    .map_err(|e| e.to_string())?;
                if t.trim().is_empty() {
                    return Ok(Value::Null);
                }
                return serde_json::from_str(&t).map_err(|_| t);
            }
            // the application may just have been closed: start again once
            Err(e) => last = e.to_string(),
        }
    }
    Err(last)
}

pub fn tool(name: &str, args: &Value) -> Result<Value, String> {
    let who = std::env::var("TENON_AGENT").unwrap_or_else(|_| "cli".into());
    let r = post(&format!("/api/tool/{name}"), args, &[("x-agent", &who)])?;
    match r.get("error") {
        Some(e) => Err(e.as_str().unwrap_or("error").to_string()),
        None => Ok(json!({"value": r["ok"], "images": r["images"]})),
    }
}
