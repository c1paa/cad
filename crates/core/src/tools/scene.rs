//! Animations kept in the document: the camera flying round the model, the parts coming apart and back, a motion study
//! playing, between key moments. The window plays them, renders them photo-real and records them as video.
use super::*;
use base64::Engine as _;

/// Towards the viewer from a named view, as turn about Z and height in degrees.
fn named(v: &str) -> Option<(f64, f64)> {
    let d: [f64; 3] = match v {
        "iso" => [1.0, -1.0, 0.8],
        "iso2" => [-1.0, -1.0, 0.8],
        "iso3" => [-1.0, 1.0, 0.8],
        "iso4" => [1.0, 1.0, 0.8],
        "front" => [0.0, -1.0, 0.0],
        "back" => [0.0, 1.0, 0.0],
        "left" => [-1.0, 0.0, 0.0],
        "right" => [1.0, 0.0, 0.0],
        "top" => [0.0, -0.001, 1.0],
        "bottom" => [0.0, -0.001, -1.0],
        _ => return None,
    };
    Some(dir(d))
}
fn dir(d: [f64; 3]) -> (f64, f64) {
    let h = (d[0] * d[0] + d[1] * d[1]).sqrt();
    (d[1].atan2(d[0]).to_degrees(), d[2].atan2(h).to_degrees())
}
fn r2(x: f64) -> f64 {
    (x * 100.0).round() / 100.0
}

/// One key moment, checked and in the stored form: {t, yaw, pitch, size?, target?, explode?, step?, motion?, ease}.
fn key(k: &Value, i: usize, seconds: f64, prev_yaw: Option<f64>) -> R<Value> {
    let at = |m: &str| format!("key {}: {m}", i + 1);
    let t = k["t"].as_f64().ok_or_else(|| at("'t' is the time in seconds"))?;
    if !(0.0..=seconds + 1e-9).contains(&t) {
        return Err(at(&format!("t = {t} is outside 0..{seconds} seconds")));
    }
    let (mut yaw, mut pitch) = match &k["view"] {
        Value::Null => (k["yaw"].as_f64().unwrap_or(-45.0), k["pitch"].as_f64().unwrap_or(25.0)),
        Value::String(s) => named(s).ok_or_else(|| at(&format!("unknown view '{s}': iso, iso2, iso3, iso4, front, back, left, right, top, bottom or [x,y,z]")))?,
        Value::Array(a) if a.len() == 3 => {
            let d: Vec<f64> = a.iter().map(|x| x.as_f64().unwrap_or(0.0)).collect();
            if d.iter().all(|x| x.abs() < 1e-12) {
                return Err(at("'view' [x,y,z] points towards the viewer and cannot be zero"));
            }
            dir([d[0], d[1], d[2]])
        }
        _ => return Err(at("'view' is a name such as iso or front, or [x,y,z] towards the viewer")),
    };
    if !k["yaw"].is_null() && !k["view"].is_null() {
        yaw = k["yaw"].as_f64().unwrap_or(yaw);
    }
    if let Some(p) = k["pitch"].as_f64() {
        pitch = p;
    }
    pitch = pitch.clamp(-89.0, 89.0);
    // the shortest way round from the key before, unless the yaw was given as it is (a turntable goes past 360)
    if let (Some(p), true) = (prev_yaw, k["yaw"].is_null()) {
        yaw += ((p - yaw) / 360.0).round() * 360.0;
    }
    let mut o = json!({"t": t, "yaw": r2(yaw), "pitch": r2(pitch), "ease": k["ease"].as_str().unwrap_or("smooth")});
    if !matches!(o["ease"].as_str(), Some("smooth" | "linear")) {
        return Err(at("'ease' is smooth or linear"));
    }
    if let Some(z) = k["size"].as_f64() {
        if z <= 0.0 {
            return Err(at("'size' is the height the view shows, in mm, above 0"));
        }
        o["size"] = json!(z);
    }
    if let Some(p) = k["target"].as_array() {
        let p: Vec<f64> = p.iter().filter_map(|x| x.as_f64()).collect();
        if p.len() != 3 {
            return Err(at("'target' is the point looked at, [x,y,z]"));
        }
        o["target"] = json!(p);
    }
    for (n, lo, hi) in [("explode", 0.0, 5.0), ("step", 0.0, 1e4), ("motion", 0.0, 1.0)] {
        if let Some(x) = k[n].as_f64() {
            if !(lo..=hi).contains(&x) {
                return Err(at(&format!("'{n}' = {x} is outside {lo}..{hi}")));
            }
            o[n] = json!(x);
        }
    }
    Ok(o)
}

/// Keys made for a kind of animation, as given by people: they are checked like any others.
fn preset(kind: &str, seconds: f64, a: &Value, motion: bool, steps: Option<usize>) -> R<Vec<Value>> {
    let turns = a["turns"].as_f64().unwrap_or(1.0);
    let pitch = a["pitch"].as_f64().unwrap_or(22.0);
    let s = seconds;
    Ok(match kind {
        "turntable" => vec![json!({"t": 0, "yaw": -45, "pitch": pitch, "ease": "linear"}), json!({"t": s, "yaw": -45.0 + 360.0 * turns, "pitch": pitch, "ease": "linear"})],
        "explode" => {
            let far = a["apart"].as_f64().unwrap_or(1.0);
            let (lo, hi) = match steps {
                Some(n) => (json!({"step": 0}), json!({"step": n})),
                None => (json!({"explode": 0}), json!({"explode": far})),
            };
            let k = |t: f64, yaw: f64, x: &Value| {
                let mut o = json!({"t": t, "yaw": yaw, "pitch": pitch});
                o.as_object_mut().unwrap().extend(x.as_object().unwrap().clone());
                o
            };
            vec![k(0.0, -60.0, &lo), k(s * 0.1, -55.0, &lo), k(s * 0.45, -20.0, &hi), k(s * 0.6, 0.0, &hi), k(s * 0.95, 30.0, &lo), k(s, 32.0, &lo)]
        }
        "motion" => {
            if !motion {
                return Err("a motion animation plays a kept motion study: save one with the motion tool first".into());
            }
            vec![json!({"t": 0, "yaw": -50, "pitch": pitch, "motion": 0}), json!({"t": s, "yaw": -20, "pitch": pitch, "motion": 1})]
        }
        x => return Err(format!("unknown preset '{x}': turntable, explode or motion")),
    })
}

fn animation(c: &Cx, a: &Value) -> R<Reply> {
    let d = c.doc(a)?;
    let s = d.snap();
    let act = a["action"].as_str().unwrap_or(if a["keys"].is_null() && a["preset"].is_null() { if a["name"].is_null() { "list" } else { "show" } } else { "save" }).to_string();
    let list = |v: &View| json!({"animations": v.anims.iter().map(|e| json!({"name": e["name"], "seconds": e["seconds"], "keys": e["keys"].as_array().map_or(0, |l| l.len())})).collect::<Vec<_>>()});
    let find = |v: &View, n: &str| -> R<Value> {
        v.anims.iter().find(|e| e["name"] == n).cloned().ok_or_else(|| {
            let l: Vec<&str> = v.anims.iter().filter_map(|e| e["name"].as_str()).collect();
            format!("no animation '{n}'. Kept: {}", if l.is_empty() { "none".into() } else { l.join(", ") })
        })
    };
    let name = a["name"].as_str();
    match act.as_str() {
        "list" => Ok(list(&s.view).into()),
        "show" => {
            let mut e = find(&s.view, name.ok_or("say which animation in 'name'")?)?;
            e.as_object_mut().unwrap().remove("id");
            Ok(e.into())
        }
        "delete" => {
            let n = name.ok_or("say which animation in 'name'")?;
            let id = find(&s.view, n)?["id"].as_str().unwrap_or("").to_string();
            c.e.edit(&d, &format!("delete animation {n}"), c.by(), |_, _| Ok((vec![set(&id, "_del", json!(true))], ())))?;
            Ok(list(&d.snap().view).into())
        }
        "save" => {
            let n = name.ok_or("an animation needs a 'name'")?.to_string();
            let seconds = a["seconds"].as_f64().unwrap_or(6.0);
            if !(0.2..=600.0).contains(&seconds) {
                return Err(format!("'seconds' = {seconds}: an animation lasts 0.2 to 600 seconds"));
            }
            // the kept motion study and exploded view it plays, by name; the first ones when not said
            let pick = |l: &[Value], k: &str, what: &str| -> R<Option<String>> {
                match a[k].as_str() {
                    Some(m) => l.iter().find(|x| x["name"] == m).map(|_| Some(m.to_string())).ok_or_else(|| format!("no {what} '{m}'. Kept: {}", l.iter().filter_map(|x| x["name"].as_str()).collect::<Vec<_>>().join(", "))),
                    None => Ok(l.first().and_then(|x| x["name"].as_str()).map(String::from)),
                }
            };
            let motion = pick(&s.view.motions, "motion", "motion study")?;
            let view = if a["explode_view"].is_null() { None } else { pick(&s.view.explodes, "explode_view", "exploded view")? };
            let steps = view.as_ref().and_then(|v| s.view.explodes.iter().find(|x| x["name"] == v.as_str())).map(|e| e["steps"].as_array().map_or(0, |l| l.len()));
            let raw = match (a["keys"].as_array(), a["preset"].as_str()) {
                (Some(k), _) => k.clone(),
                (None, Some(p)) => preset(p, seconds, a, motion.is_some(), steps)?,
                _ => return Err("give 'keys' [{t, view, size, explode, motion}] or a 'preset': turntable, explode or motion".into()),
            };
            if raw.is_empty() {
                return Err("an animation needs at least one key".into());
            }
            let mut keys: Vec<Value> = vec![];
            let mut order: Vec<&Value> = raw.iter().collect();
            order.sort_by(|x, y| x["t"].as_f64().unwrap_or(0.0).total_cmp(&y["t"].as_f64().unwrap_or(0.0)));
            for (i, k) in order.into_iter().enumerate() {
                let k = key(k, i, seconds, keys.last().and_then(|p| p["yaw"].as_f64()))?;
                if keys.last().is_some_and(|p| (p["t"].as_f64().unwrap_or(0.0) - k["t"].as_f64().unwrap_or(0.0)).abs() < 1e-6) {
                    return Err(format!("two keys at t = {}", k["t"]));
                }
                keys.push(k);
            }
            if keys.iter().any(|k| !k["motion"].is_null()) && motion.is_none() {
                return Err("'motion' plays a kept motion study, and there is none: save one with the motion tool first".into());
            }
            if keys.iter().any(|k| !k["explode"].is_null() || !k["step"].is_null()) && s.view.comps[&comp_id(&s.view, a)?].instances.len() < 2 {
                return Err("only an assembly of two or more parts can come apart".into());
            }
            let look = a["look"].clone();
            let n2 = n.clone();
            let comp = comp_id(&s.view, a)?;
            c.e.edit(&d, &format!("animation {n}"), c.by(), move |st, v| {
                let id = v.anims.iter().find(|x| x["name"] == n2.as_str()).and_then(|x| x["id"].as_str().map(String::from)).unwrap_or_else(|| st.new_id("an", &[]));
                Ok((vec![set(&id, "kind", json!("anim")), set(&id, "name", json!(n2)), set(&id, "component", json!(comp)), set(&id, "seconds", json!(seconds)), set(&id, "keys", json!(keys)), set(&id, "motion", json!(motion)), set(&id, "explode_view", json!(view)), set(&id, "look", look)], ()))
            })?;
            let mut o = list(&d.snap().view);
            o["saved"] = json!(n);
            Ok(o.into())
        }
        x => Err(format!("unknown action '{x}' (save, show, list, delete)")),
    }
}

/// Pictures and videos made in the window (a photo-real render, a recorded animation) written where people chose.
fn media_save(_c: &Cx, a: &Value) -> R<Reply> {
    let p = a["path"].as_str().ok_or("'path' is where to write the file")?;
    let path = docs::expand(p);
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
    if !matches!(ext.as_str(), "png" | "jpg" | "jpeg" | "webm" | "mp4" | "mov") {
        return Err(format!("'{p}': pictures and videos only, .png, .jpg, .webm, .mp4 or .mov"));
    }
    let data = a["data"].as_str().ok_or("'data' is the file in base64")?;
    let data = data.split_once(";base64,").map_or(data, |x| x.1);
    let bytes = base64::engine::general_purpose::STANDARD.decode(data.trim()).map_err(|e| format!("'data' is not base64: {e}"))?;
    if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    std::fs::write(&path, &bytes).map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(json!({"file": path.display().to_string(), "kb": bytes.len().div_ceil(1024)}).into())
}

pub const TOOLS: &[Tool] = &[
    Tool {
        name: "animation", group: "inspect",
        doc: "Animations kept in the document, for showing a design: the camera turns round the model, the parts of an assembly come apart and back, a kept motion study plays, between key moments that are eased into each other. The window plays them, renders them photo-real and records video. 'preset' makes the keys: turntable (one turn, or 'turns'), explode (apart and back while the camera swings) or motion (plays the kept motion study). Keys by hand: [{t seconds, view (iso, front, [x,y,z] towards the viewer) or yaw/pitch degrees, size (visible height mm; default fits), target [x,y,z], explode (0 together, 1 apart by their distance), step (of a kept exploded view), motion (0..1 through the motion study), ease (smooth or linear)}].",
        props: r#"{"doc":null,"component":null,"action":{"type":"string","enum":["save","show","list","delete"],"description":"default save with keys or preset, show with a name, else list"},"name":{"type":"string","description":"name of the animation"},"seconds":{"type":"number","description":"length, default 6"},"preset":{"type":"string","enum":["turntable","explode","motion"],"description":"make the keys: the camera goes round, the parts come apart and back, or the motion study plays"},"keys":{"type":"array","items":{"type":"object"},"description":"[{t, view | yaw & pitch, size, target, explode | step, motion, ease}]"},"turns":{"type":"number","description":"turntable: how many turns, default 1"},"pitch":{"type":"number","description":"presets: camera height in degrees, default 22"},"apart":{"type":"number","description":"explode preset: how far apart, default 1"},"motion":{"type":"string","description":"kept motion study to play; default the first"},"explode_view":{"type":"string","description":"kept exploded view whose steps 'step' plays"},"look":{"type":"object","description":"{environment: studio, daylight, dark or sunset; floor: true}"}}"#,
        required: &[], read: false, run: animation,
    },
    Tool {
        name: "media_save", group: "inspect",
        doc: "Writes a picture or video given in base64 (PNG, JPEG, WebM, MP4, MOV) to a file. The window saves its photo-real renders and recorded animations with it.",
        props: r#"{"doc":null,"path":{"type":"string","description":"file to write; the extension says the kind"},"data":{"type":"string","description":"the file in base64, or a data: URL"}}"#,
        required: &["path", "data"], read: true, run: media_save,
    },
];
