//! Fetches a part studio from Onshape with the user's own API keys.
//!
//! One request gets the feature list. The list names picked edges and faces only by id, so for features that pick
//! geometry the model before them is fetched as well. The number of requests is printed, because plans limit them.
use base64::Engine as _;
use serde_json::{json, Map, Value};

pub struct Keys {
    pub access: String,
    pub secret: String,
}

impl Keys {
    pub fn find() -> Result<Keys, String> {
        let s = crate::settings::load();
        let g = |e: &str, k: &str| {
            std::env::var(e)
                .ok()
                .or_else(|| s[k].as_str().map(String::from))
                .filter(|v| !v.is_empty())
        };
        match (g("ONSHAPE_ACCESS_KEY", "onshape_access_key"), g("ONSHAPE_SECRET_KEY", "onshape_secret_key")) {
            (Some(access), Some(secret)) => Ok(Keys { access, secret }),
            _ => Err("Onshape keys are missing. Create them in the Onshape developer portal and set ONSHAPE_ACCESS_KEY and ONSHAPE_SECRET_KEY".into()),
        }
    }
}

/// (host, document, w/v/m, version, element)
fn parts(url: &str) -> Option<(String, String, String, String, String)> {
    let rest = url.split("://").nth(1)?;
    let s: Vec<&str> = rest.split(['/', '?', '#']).collect();
    let d = s.iter().position(|x| *x == "documents")?;
    let get = |i: usize| s.get(d + i).map(|x| x.to_string());
    (s.get(d + 4) == Some(&"e")).then_some(())?;
    Some((s[0].into(), get(1)?, get(2)?, get(3)?, get(5)?))
}

/// Only Onshape itself may see the keys.
fn trusted(host: &str) -> bool {
    host == "onshape.com" || host.ends_with(".onshape.com")
}

pub fn fetch(url: &str, k: &Keys) -> Result<Value, String> {
    let (host, did, wvm, wid, eid) = parts(url)
        .ok_or("the address looks like https://cad.onshape.com/documents/.../w/.../e/...")?;
    if !trusted(&host) {
        return Err(format!("{host} is not an Onshape address"));
    }
    let base = format!("https://{host}/api/v9/partstudios/d/{did}/{wvm}/{wid}/e/{eid}");
    let auth = format!(
        "Basic {}",
        base64::engine::general_purpose::STANDARD.encode(format!("{}:{}", k.access, k.secret))
    );
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(std::time::Duration::from_secs(60)))
        .http_status_as_error(false)
        .max_redirects(0)
        .build()
        .into();
    let calls = std::cell::Cell::new(0);
    let get = |path: &str| -> Result<Value, String> {
        calls.set(calls.get() + 1);
        let mut r = agent
            .get(format!("{base}{path}"))
            .header("authorization", &auth)
            .header("accept", "application/json")
            .call()
            .map_err(|e| e.to_string())?;
        let t = r
            .body_mut()
            .with_config()
            .limit(1 << 28)
            .read_to_string()
            .map_err(|e| e.to_string())?;
        match r.status().as_u16() {
            200 => serde_json::from_str(&t).map_err(|e| e.to_string()),
            401 | 403 => Err("Onshape refused the keys, or they may not read this document".into()),
            402 => Err("the yearly number of Onshape API calls is used up".into()),
            404 => Err("this is not a part studio, or it does not exist".into()),
            s => Err(format!(
                "Onshape answered {s}: {}",
                t.chars().take(200).collect::<String>()
            )),
        }
    };
    let list = get("/features")?;
    let feats = list["features"].as_array().cloned().unwrap_or_default();
    let (mut details, mut planes) = (Map::new(), Map::new());
    // sketch planes follow from the same points in 2D and in 3D
    let flat = get("/sketches?includeGeometry=true&output3D=false")?;
    let deep = get("/sketches?includeGeometry=true&output3D=true")?;
    for s in deep["sketches"].as_array().into_iter().flatten() {
        let id = s["featureId"].as_str().unwrap_or("");
        let f = flat["sketches"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|x| x["featureId"] == id);
        if let Some(p) = f.and_then(|f| plane(&f["geomEntities"], &s["geomEntities"])) {
            planes.insert(id.into(), p);
        }
    }
    for (i, f) in feats.iter().enumerate() {
        let t = f["featureType"]
            .as_str()
            .or(f["message"]["featureType"].as_str())
            .unwrap_or("");
        if matches!(
            t,
            "fillet"
                | "chamfer"
                | "shell"
                | "mirror"
                | "linearPattern"
                | "circularPattern"
                | "revolve"
        ) {
            let id = f["featureId"]
                .as_str()
                .or(f["message"]["featureId"].as_str())
                .unwrap_or("")
                .to_string();
            details.insert(id, get(&format!("/bodydetails?rollbackBarIndex={i}"))?);
        }
    }
    let mass = get("/massproperties?massAsGroup=true").unwrap_or(Value::Null);
    let volume = mass["bodies"]
        .as_object()
        .and_then(|b| b.values().next())
        .and_then(|b| b["volume"][0].as_f64());
    eprintln!("Onshape API calls used: {}", calls.get());
    Ok(
        json!({"onshape": {"url": url, "api_calls": calls.get()}, "features": feats, "details": details, "planes": planes, "volume": volume}),
    )
}

type P2 = [f64; 2];
type P3 = [f64; 3];

fn pairs(a: &Value, b: &Value) -> Vec<(P2, P3)> {
    let mut out = vec![];
    for (x, y) in a
        .as_array()
        .into_iter()
        .flatten()
        .zip(b.as_array().into_iter().flatten())
    {
        for k in ["startPoint", "endPoint", "centerPoint", "center", "point"] {
            if let (Some(p), Some(q)) = (
                x[k].as_array().filter(|p| p.len() >= 2),
                y[k].as_array().filter(|q| q.len() == 3),
            ) {
                let g = |v: &Value| v.as_f64().unwrap_or(0.0);
                out.push(([g(&p[0]), g(&p[1])], [g(&q[0]), g(&q[1]), g(&q[2])]));
            }
        }
    }
    out
}

/// Frame that maps the 2D points onto the 3D ones.
fn plane(a: &Value, b: &Value) -> Option<Value> {
    let p = pairs(a, b);
    let (a0, b0) = *p.first()?;
    let d = |q: &(P2, P3)| {
        (
            [q.0[0] - a0[0], q.0[1] - a0[1]],
            [q.1[0] - b0[0], q.1[1] - b0[1], q.1[2] - b0[2]],
        )
    };
    let u = p.iter().map(d).find(|x| x.0[0].hypot(x.0[1]) > 1e-7)?;
    let v = p
        .iter()
        .map(d)
        .find(|x| (u.0[0] * x.0[1] - u.0[1] * x.0[0]).abs() > 1e-12)?;
    // solve [x y] from two independent differences
    let det = u.0[0] * v.0[1] - u.0[1] * v.0[0];
    let x: Vec<f64> = (0..3)
        .map(|i| (u.1[i] * v.0[1] - v.1[i] * u.0[1]) / det)
        .collect();
    let y: Vec<f64> = (0..3)
        .map(|i| (v.1[i] * u.0[0] - u.1[i] * v.0[0]) / det)
        .collect();
    let o: Vec<f64> = (0..3)
        .map(|i| b0[i] - x[i] * a0[0] - y[i] * a0[1])
        .collect();
    let n = [
        x[1] * y[2] - x[2] * y[1],
        x[2] * y[0] - x[0] * y[2],
        x[0] * y[1] - x[1] * y[0],
    ];
    Some(json!({"origin": o, "x": x, "normal": n}))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn plane_from_points() {
        // front plane, 2 mm forward: u = X, v = Z
        let a = json!([{"startPoint": [0.01, 0.02], "endPoint": [0.05, 0.02]}, {"centerPoint": [0.03, 0.09]}]);
        let b = json!([{"startPoint": [0.01, -0.002, 0.02], "endPoint": [0.05, -0.002, 0.02]}, {"centerPoint": [0.03, -0.002, 0.09]}]);
        let p = plane(&a, &b).unwrap();
        let g = |k: &str, i: usize| p[k][i].as_f64().unwrap();
        assert!(
            (g("origin", 1) + 0.002).abs() < 1e-12
                && (g("x", 0) - 1.0).abs() < 1e-9
                && (g("normal", 1) + 1.0).abs() < 1e-9,
            "{p}"
        );
    }
    #[test]
    fn addresses() {
        let u = "https://cad.onshape.com/documents/aaa/w/bbb/e/ccc?x=1";
        assert_eq!(parts(u).unwrap().4, "ccc");
        assert!(!trusted("onshape.com.evil.example") && trusted("company.onshape.com"));
        assert!(parts("https://cad.onshape.com/documents/aaa").is_none());
    }
}
