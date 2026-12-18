//! Milling programs kept in the document and written out as G-code.
use super::*;
use crate::cam;
use glam::DVec3;

fn find<'a>(v: &'a View, name: &str) -> R<&'a Value> {
    v.cams.iter().find(|c| c["name"] == name).or_else(|| v.cams.iter().find(|c| c["id"] == name)).ok_or_else(|| {
        let l: Vec<&str> = v.cams.iter().filter_map(|c| c["name"].as_str()).collect();
        format!(
            "no milling program '{name}'. Programs: {}",
            if l.is_empty() {
                "none yet".into()
            } else {
                l.join(", ")
            }
        )
    })
}

fn list(v: &View) -> Value {
    json!({"programs": v.cams.iter().map(|c| json!({"id": c["id"], "name": c["name"], "ops": c["ops"].as_array().map_or(0, |l| l.len())})).collect::<Vec<_>>()})
}

fn cam(c: &Cx, a: &Value) -> R<Reply> {
    let d = c.doc(a)?;
    let s = d.snap();
    let name = a["name"].as_str();
    let act = a["action"].as_str().unwrap_or("run");
    match act {
        "list" => return Ok(list(&s.view).into()),
        "delete" => {
            let n = name.ok_or("say which program in 'name'")?;
            let id = find(&s.view, n)?["id"].as_str().unwrap_or("").to_string();
            c.e.edit(
                &d,
                &format!("delete milling program {n}"),
                c.by(),
                |_, _| Ok((vec![set(&id, "_del", json!(true))], ())),
            )?;
            return Ok(list(&d.snap().view).into());
        }
        "save" | "run" => {}
        o => return Err(format!("action '{o}': run, save, list or delete")),
    }
    // a kept program, with anything given here on top
    let kept = name.and_then(|n| find(&s.view, n).ok()).cloned();
    if act == "run" && a["ops"].is_null() && kept.is_none() {
        return Err(match name {
            Some(n) => find(&s.view, n).map(|_| ()).unwrap_err(),
            None => "give 'ops' [{type: face | pocket | profile | drill, tool, ...}] or the 'name' of a kept program".into(),
        });
    }
    let ops_v = if a["ops"].is_null() {
        kept.as_ref()
            .map(|k| k["ops"].clone())
            .unwrap_or(Value::Null)
    } else {
        a["ops"].clone()
    };
    let mut setup_v = kept
        .as_ref()
        .map(|k| k["setup"].clone())
        .unwrap_or(json!({}));
    for k in ["stock", "origin", "post", "clearance", "rapid"] {
        if !a[k].is_null() {
            setup_v[k] = a[k].clone();
        }
    }
    let comp = if a["component"].is_null() {
        kept.as_ref()
            .and_then(|k| k["component"].as_str().map(String::from))
            .filter(|x| !x.is_empty())
            .map_or_else(|| comp_id(&s.view, a), Ok)?
    } else {
        comp_id(&s.view, a)?
    };
    let ops = cam::ops_of(&s, &ops_v)?;
    let st = s.result(&comp)?.state.clone();
    let solids: Vec<_> = st
        .bodies
        .iter()
        .filter(|b| b.solid() && !b.reference)
        .collect();
    if solids.is_empty() {
        return Err(format!(
            "'{}' has no solid to machine: CAM works on one part, open it or give 'component'",
            s.view.comps[&comp].name
        ));
    }
    let (mut lo, mut hi) = (DVec3::splat(f64::INFINITY), DVec3::splat(f64::NEG_INFINITY));
    for b in &solids {
        let p = b.shape.props();
        lo = lo.min(p.min);
        hi = hi.max(p.max);
    }
    let setup = cam::setup_of(&s, &setup_v, lo, hi)?;
    let (outs, warn) = cam::run(&st, &setup, &ops)?;
    let start = DVec3::new(setup.origin.x, setup.origin.y, setup.clearance);
    let mut total = 0.0;
    let mut l = vec![];
    for o in &outs {
        let t = cam::stats(&o.steps, start, &setup);
        total += t.time;
        let mut v = json!({"name": o.op.name, "type": o.op.kind, "tool": format!("T{} ⌀{} mm", o.tool, r4(o.op.d)), "cut_mm": r4(t.cut), "minutes": r4(t.time)});
        if o.op.kind == "drill" {
            v["holes"] = json!(o.steps.len());
        }
        if let Some(n) = &o.note {
            v["note"] = json!(n);
        }
        l.push(v);
    }
    let prog = name.unwrap_or("program");
    let g = cam::gcode(prog, &setup, &outs);
    let mut out = json!({
        "ops": l, "minutes": r4(total), "post": setup.post,
        "stock": {"min": v3(setup.stock_min), "max": v3(setup.stock_max)}, "zero": format!("{} ({})", setup.origin_name, v3(setup.origin)),
        "lines": g.lines().count(),
    });
    if !warn.is_empty() {
        out["warnings"] = json!(warn);
    }
    if act == "save" {
        let n = name.ok_or("a kept program needs a 'name'")?.to_string();
        let (n2, ops2, set2, comp2) = (n.clone(), ops_v.clone(), setup_v.clone(), comp.clone());
        c.e.edit(&d, &format!("milling program {n}"), c.by(), move |st, v| {
            let id = v
                .cams
                .iter()
                .find(|x| x["name"] == n2.as_str())
                .and_then(|x| x["id"].as_str().map(String::from))
                .unwrap_or_else(|| st.new_id("cam", &[]));
            Ok((
                vec![
                    set(&id, "kind", json!("cam")),
                    set(&id, "name", json!(n2)),
                    set(&id, "component", json!(comp2)),
                    set(&id, "setup", set2),
                    set(&id, "ops", ops2),
                ],
                (),
            ))
        })?;
        out["saved"] = json!(n);
    }
    if let Some(p) = a["path"].as_str() {
        let p = super::docs::expand(p);
        if !p.extension().and_then(|e| e.to_str()).is_some_and(|e| {
            ["nc", "gcode", "ngc", "tap", "cnc", "txt"].contains(&e.to_lowercase().as_str())
        }) {
            return Err("G-code is written to .nc, .gcode, .ngc, .tap or .cnc".into());
        }
        std::fs::write(&p, &g).map_err(|e| format!("{}: {e}", p.display()))?;
        out["file"] = json!(p);
    }
    if a["gcode"] == true {
        out["gcode"] = json!(g);
    } else if a["path"].is_null() {
        out["head"] = json!(g.lines().take(30).collect::<Vec<_>>().join("\n"));
    }
    if a["preview"] == true {
        out["paths"] = cam::preview(&outs, &setup);
    }
    Ok(out.into())
}

pub static TOOLS: &[Tool] = &[Tool {
    name: "cam", group: "inspect",
    doc: "2.5D milling of one part with flat end mills and drills, written as G-code. Operations in order: face (the stock top down to the part's top), pocket (cleared down to the floor faces given, walls and islands kept), profile (around the outside of the part, climb milling, down to its bottom and 'below' further) and drill (vertical round holes with a closed circular rim and a clear approach from above, all or the faces given; a drill per hole size unless 'tool' is given). The tool works down in even levels no deeper than stepdown; rings are stepover apart; leave keeps stock on the walls for a finishing pass. Returns the time and length of every operation and the start of the G-code; 'path' writes it out, 'gcode' returns all of it, 'preview' the paths. 'save' keeps the program in the document under 'name'; a kept program runs by name.",
    props: r#"{"doc":null,"component":null,"action":{"type":"string","enum":["run","save","list","delete"],"description":"default run"},"name":{"type":"string","description":"program name, or its id from list"},"ops":{"type":"array","items":{"type":"object"},"description":"[{type: face|pocket|profile|drill, name, tool: diameter mm, stepdown, stepover mm, feed mm/min, plunge mm/min, rpm, leave, faces, below, peck}]; defaults: 6 mm tool, stepdown half of it, stepover 40 %, feed 800, plunge 250, 12000 rpm"},"stock":{"description":"{margin: n | [x, y, top]} around the part (default 1 mm on top) or {min, max}"},"origin":{"description":"work zero: top_corner (default), top_center, bottom_corner or [x,y,z]"},"post":{"type":"string","enum":["grbl","linuxcnc","fanuc"],"description":"controller, default grbl"},"clearance":{"type":"number","description":"safe height above the stock, default 5"},"path":{"type":"string","description":"write the G-code to this .nc / .gcode / .ngc / .tap file"},"gcode":{"type":"boolean","description":"return the whole G-code"},"preview":{"type":"boolean","description":"return the paths: cut and rapid chains of x y z"}}"#,
    required: &[], read: false, run: cam,
}];
