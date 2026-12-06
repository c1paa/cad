//! Reading 2D drawings from DXF files as sketch shapes: lines, circles, arcs, polylines with bulges, splines, points.
//! Only geometry is read; layers, blocks and dimensions of the drawing are not.
use serde_json::{json, Value};
use std::f64::consts::PI;

/// Pairs of group code and value.
fn pairs(t: &str) -> Vec<(i32, String)> {
    let mut l = t.lines().map(|x| x.trim_end_matches('\r'));
    let mut out = vec![];
    while let (Some(c), Some(v)) = (l.next(), l.next()) {
        if let Ok(c) = c.trim().parse::<i32>() {
            out.push((c, v.trim().to_string()));
        }
    }
    out
}

/// Millimetres per drawing unit, from $INSUNITS.
fn scale(p: &[(i32, String)]) -> f64 {
    let i = p.iter().position(|x| x.0 == 9 && x.1 == "$INSUNITS");
    match i.and_then(|i| p.get(i + 1)).map(|x| x.1.as_str()) {
        Some("1") => 25.4,
        Some("2") => 304.8,
        Some("5") => 10.0,
        Some("6") => 1000.0,
        Some("8") => 25.4e-6,
        Some("13") => 1e-3,
        _ => 1.0,
    }
}

fn r6(x: f64) -> f64 {
    (x * 1e6).round() / 1e6
}

/// The arc from p to q that a polyline bulge describes, as {c, a, b} counter-clockwise.
fn bulge_arc(p: [f64; 2], q: [f64; 2], b: f64) -> Value {
    let th = 4.0 * b.atan();
    let (dx, dy) = (q[0] - p[0], q[1] - p[1]);
    let d = dx.hypot(dy);
    let r = d / (2.0 * (th / 2.0).sin()).abs();
    let s = r * (th / 2.0).cos().abs() * if th.abs() > PI { -1.0 } else { 1.0 };
    // left of the chord for counter-clockwise bulges
    let n = if b > 0.0 {
        [-dy / d, dx / d]
    } else {
        [dy / d, -dx / d]
    };
    let c = [
        (p[0] + q[0]) / 2.0 + n[0] * s,
        (p[1] + q[1]) / 2.0 + n[1] * s,
    ];
    let (a, e) = if b > 0.0 { (p, q) } else { (q, p) };
    json!({"type": "arc", "c": [r6(c[0]), r6(c[1])], "a": [r6(a[0]), r6(a[1])], "b": [r6(e[0]), r6(e[1])], "fixed": true})
}

/// Sketch shapes of the drawing, in millimetres, each one fixed where it is.
pub fn read(text: &str) -> Result<(Vec<Value>, Vec<String>), String> {
    let p = pairs(text);
    let k = scale(&p);
    let start = p
        .iter()
        .position(|x| x.0 == 2 && x.1 == "ENTITIES")
        .ok_or("the file has no ENTITIES section: is it a DXF drawing in text form?")?;
    let mut shapes = vec![];
    let mut skipped: std::collections::BTreeMap<String, usize> = Default::default();
    let mut i = start + 1;
    let pt = |x: f64, y: f64| json!([r6(x * k), r6(y * k)]);
    while i < p.len() {
        if p[i].0 != 0 {
            i += 1;
            continue;
        }
        let kind = p[i].1.clone();
        if kind == "ENDSEC" {
            break;
        }
        let mut j = i + 1;
        while j < p.len() && p[j].0 != 0 {
            j += 1;
        }
        let g = &p[i + 1..j];
        let f = |c: i32| {
            g.iter()
                .find(|x| x.0 == c)
                .and_then(|x| x.1.parse::<f64>().ok())
        };
        let all = |c: i32| {
            g.iter()
                .filter(|x| x.0 == c)
                .filter_map(|x| x.1.parse::<f64>().ok())
                .collect::<Vec<_>>()
        };
        match kind.as_str() {
            "LINE" => shapes.push(json!({"type": "line", "a": pt(f(10).unwrap_or(0.0), f(20).unwrap_or(0.0)), "b": pt(f(11).unwrap_or(0.0), f(21).unwrap_or(0.0)), "fixed": true})),
            "CIRCLE" => shapes.push(json!({"type": "circle", "center": pt(f(10).unwrap_or(0.0), f(20).unwrap_or(0.0)), "r": r6(f(40).unwrap_or(0.0) * k), "dims": false, "fixed": true})),
            "ARC" => {
                let (c, r) = ([f(10).unwrap_or(0.0) * k, f(20).unwrap_or(0.0) * k], f(40).unwrap_or(0.0) * k);
                let (t0, t1) = (f(50).unwrap_or(0.0).to_radians(), f(51).unwrap_or(360.0).to_radians());
                let q = |t: f64| json!([r6(c[0] + r * t.cos()), r6(c[1] + r * t.sin())]);
                shapes.push(json!({"type": "arc", "c": [r6(c[0]), r6(c[1])], "a": q(t0), "b": q(t1), "fixed": true}));
            }
            "POINT" => shapes.push(json!({"type": "point", "p": pt(f(10).unwrap_or(0.0), f(20).unwrap_or(0.0)), "dims": false, "fixed": true})),
            "LWPOLYLINE" => {
                let closed = f(70).is_some_and(|x| (x as i64) & 1 == 1);
                // vertices in order, each with the bulge of the segment that starts there
                let mut v: Vec<([f64; 2], f64)> = vec![];
                for x in g {
                    match x.0 {
                        10 => v.push(([x.1.parse::<f64>().unwrap_or(0.0) * k, 0.0], 0.0)),
                        20 => {
                            if let Some(l) = v.last_mut() {
                                l.0[1] = x.1.parse::<f64>().unwrap_or(0.0) * k;
                            }
                        }
                        42 => {
                            if let Some(l) = v.last_mut() {
                                l.1 = x.1.parse::<f64>().unwrap_or(0.0);
                            }
                        }
                        _ => {}
                    }
                }
                let n = if closed { v.len() } else { v.len().saturating_sub(1) };
                for s in 0..n {
                    let (a, b) = (v[s], v[(s + 1) % v.len()]);
                    if (a.0[0] - b.0[0]).hypot(a.0[1] - b.0[1]) < 1e-9 {
                        continue;
                    }
                    shapes.push(if a.1.abs() > 1e-9 { bulge_arc(a.0, b.0, a.1) } else { json!({"type": "line", "a": [r6(a.0[0]), r6(a.0[1])], "b": [r6(b.0[0]), r6(b.0[1])], "fixed": true}) });
                }
            }
            "SPLINE" => {
                // fit points when the drawing has them, otherwise the control points
                let (fx, fy) = (all(11), all(21));
                let (xs, ys) = if fx.len() >= 2 && fx.len() == fy.len() { (fx, fy) } else { (all(10), all(20)) };
                if xs.len() >= 2 && xs.len() == ys.len() {
                    shapes.push(json!({"type": "spline", "pts": xs.iter().zip(&ys).map(|(x, y)| pt(*x, *y)).collect::<Vec<_>>(), "fixed": true}));
                }
            }
            "ENDSEC" | "SEQEND" => {}
            x => *skipped.entry(x.to_string()).or_default() += 1,
        }
        i = j;
    }
    if shapes.is_empty() {
        return Err("the drawing has no lines, arcs, circles, polylines or splines".into());
    }
    let notes = skipped
        .into_iter()
        .map(|(k, n)| format!("{n} {k} left out"))
        .collect();
    Ok((shapes, notes))
}
