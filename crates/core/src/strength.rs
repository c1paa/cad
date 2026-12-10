//! Strength of parts and assemblies for people and agents: supports and loads on faces, materials from the
//! components, the answer in words and in colours. Studies are kept in the document, so that they can be run again
//! after every change.
use crate::describe::n;
use crate::engine::{mesh_tol, Snap};
use crate::export::{visible, Vis};
use crate::fem::{self, Field, Hold, Material, Push};
use glam::DVec3;
use parking_lot::Mutex;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::Arc;

type R<T> = Result<T, String>;

/// E and Poisson's ratio of the material, the stress at which it yields (metals) or breaks (plastics, wood), and how
/// well it conducts heat, W/(m K).
pub fn material(name: &str) -> Option<Material> {
    const T: &[(&str, f64, f64, f64, f64)] = &[
        ("stainless", 193_000.0, 0.29, 215.0, 16.0),
        ("titanium", 114_000.0, 0.34, 880.0, 7.0),
        ("aluminium", 69_000.0, 0.33, 240.0, 200.0),
        ("aluminum", 69_000.0, 0.33, 240.0, 200.0),
        ("cast iron", 110_000.0, 0.26, 150.0, 50.0),
        ("steel", 210_000.0, 0.30, 235.0, 50.0),
        ("brass", 100_000.0, 0.34, 200.0, 110.0),
        ("copper", 117_000.0, 0.34, 70.0, 390.0),
        ("magnesium", 45_000.0, 0.35, 150.0, 150.0),
        ("zinc", 96_000.0, 0.25, 110.0, 115.0),
        ("pla", 3_500.0, 0.36, 50.0, 0.13),
        ("petg", 2_100.0, 0.38, 45.0, 0.2),
        ("abs", 2_200.0, 0.35, 40.0, 0.17),
        ("asa", 2_000.0, 0.35, 42.0, 0.17),
        ("nylon", 2_700.0, 0.39, 50.0, 0.25),
        ("pa12", 1_700.0, 0.39, 45.0, 0.22),
        ("pom", 2_900.0, 0.35, 60.0, 0.31),
        ("delrin", 2_900.0, 0.35, 60.0, 0.31),
        ("pc", 2_400.0, 0.37, 60.0, 0.2),
        ("acrylic", 3_000.0, 0.37, 65.0, 0.19),
        ("pmma", 3_000.0, 0.37, 65.0, 0.19),
        ("peek", 3_600.0, 0.40, 95.0, 0.25),
        ("tpu", 30.0, 0.48, 25.0, 0.2),
        ("resin", 2_500.0, 0.38, 50.0, 0.2),
        ("carbon", 70_000.0, 0.10, 600.0, 5.0),
        ("fr4", 22_000.0, 0.14, 300.0, 0.3),
        ("glass", 70_000.0, 0.22, 40.0, 1.0),
        ("oak", 11_000.0, 0.35, 50.0, 0.17),
        ("pine", 9_000.0, 0.35, 40.0, 0.12),
        ("plywood", 7_000.0, 0.30, 30.0, 0.13),
        ("mdf", 3_500.0, 0.25, 15.0, 0.1),
        ("concrete", 30_000.0, 0.20, 3.0, 1.7),
        ("rubber", 5.0, 0.49, 15.0, 0.15),
    ];
    let l = name.to_lowercase();
    let (k, e, nu, s, c) = T.iter().find(|x| l.contains(x.0))?;
    Some(Material { name: k.to_string(), e: *e, nu: *nu, strength: *s, density: crate::export::material_density(k).unwrap_or(1.0), conduct: *c })
}

/// The last result of each document, for the window.
pub struct Shown {
    pub field: Field,
    pub max_s: f64,
    pub max_u: f64,
    pub strength: f64,
    pub time: u64,
    /// natural frequencies in Hz with the movement of the surface in each, when vibration was asked for
    pub modes: Vec<(f64, Vec<[f32; 3]>)>,
}

/// The field of one vibration mode (from 1): movement, coloured by how far each point goes.
fn mode_field(f: &Field, modes: &[(f64, Vec<[f32; 3]>)], k: usize) -> Field {
    let mut f = f.clone();
    f.u = modes[k - 1].1.clone();
    f.s = f.u.iter().map(|u| glam::Vec3::from_array(*u).length()).collect();
    f
}

/// Shows another mode of the last vibration result without computing again.
pub fn show_mode(doc: &str, k: usize) -> R<Value> {
    let mut l = LAST.lock();
    let m = l.get_or_insert_default();
    let x = m.get(doc).cloned().ok_or("there is no vibration result yet: run analyze with 'modes'")?;
    if x.modes.is_empty() {
        return Err("the last result is not a vibration: run analyze with 'modes'".into());
    }
    if k == 0 || k > x.modes.len() {
        return Err(format!("mode {k} was not computed: 1 to {}", x.modes.len()));
    }
    let s = Shown { field: mode_field(&x.field, &x.modes, k), max_s: 1.0, max_u: 1.0, strength: x.strength, time: crate::doc::now_ms(), modes: x.modes.clone() };
    m.insert(doc.to_string(), Arc::new(s));
    Ok(json!({"mode": k, "frequency_hz": r1(x.modes[k - 1].0)}))
}
fn r1(v: f64) -> f64 {
    (v * 10.0).round() / 10.0
}
pub static LAST: Mutex<Option<HashMap<String, Arc<Shown>>>> = Mutex::new(None);

fn faces_of(snap: &Snap, top: &str, parts: &[Vis], v: &Value) -> R<fem::Faces> {
    let on = v["on"].as_str().unwrap_or("");
    let path = if on.is_empty() {
        String::new()
    } else {
        // an instance by name, or a path of ids
        on.split('/').map(|p| snap.view.instance(p).map(|i| i.id.clone())).collect::<R<Vec<_>>>()?.join("/")
    };
    let mine: Vec<(usize, &Vis)> = parts.iter().enumerate().filter(|(_, x)| x.path == path || (!on.is_empty() && x.path.ends_with(&format!("/{path}")))).collect();
    let comp = mine.first().map(|x| x.1.comp.clone()).unwrap_or_else(|| top.to_string());
    let st = &snap.result(&comp)?.state;
    let q = if v["faces"].is_null() { v.clone() } else { v["faces"].clone() };
    let q = crate::feature::resolve(&snap.scope, &q);
    let mut out = vec![];
    for l in q.as_array().cloned().unwrap_or_else(|| vec![q.clone()]) {
        for a in st.faces(&l)? {
            let id = &st.bodies[a.body].id;
            match mine.iter().find(|x| x.1.body.id == *id && x.1.comp == comp) {
                Some((i, _)) => out.push((*i as u32, a.idx as u32)),
                None => return Err(format!("the face {} is on a body that is hidden or not part of this analysis", l)),
            }
        }
    }
    if out.is_empty() {
        return Err(format!("no face matches {q}"));
    }
    Ok(out)
}

fn vec3(snap: &Snap, v: &Value) -> R<DVec3> {
    crate::feature::nums3(&snap.scope, v)
}

/// Runs a study: `{supports: [{faces, on, kind}], loads: [{faces, on, force | pressure | moment}], gravity, quality}`.
pub fn run(snap: &Snap, doc: &str, top: &str, a: &Value) -> R<(Value, Arc<Shown>)> {
    let parts: Vec<Vis> = visible(snap, top).into_iter().filter(|v| !v.hidden && v.body.solid()).collect();
    if parts.is_empty() {
        return Err("there is no solid to analyse".into());
    }
    // every component without a material is named at once, with the way to give it one in the window and in the tools
    let mut bare: Vec<String> = vec![];
    for v in &parts {
        let c = &snap.view.comps[&v.comp];
        let m = a["materials"][&c.name].as_str().or(a["material"].as_str()).unwrap_or(&c.material);
        if m.is_empty() && !bare.contains(&c.name) {
            bare.push(c.name.clone());
        }
    }
    if !bare.is_empty() {
        return Err(format!("no material for {}: right-click the component in the Browser and choose Material…, or set one with component_edit, for example steel, aluminium, PLA", bare.iter().map(|n| format!("'{n}'")).collect::<Vec<_>>().join(", ")));
    }
    let mut mats = vec![];
    for v in &parts {
        let c = &snap.view.comps[&v.comp];
        let m = a["materials"][&c.name].as_str().or(a["material"].as_str()).unwrap_or(&c.material);
        mats.push(material(m).ok_or_else(|| if m.is_empty() { format!("'{}' has no material: set one with component_edit, for example steel, aluminium, PLA", c.name) } else { format!("'{m}' of '{}' is not a known material: steel, stainless, aluminium, titanium, brass, copper, PLA, PETG, ABS, nylon, POM, PC, oak, plywood...", c.name) })?);
    }
    let q = match a["quality"].as_str().unwrap_or("normal") {
        "draft" => 2500,
        "normal" => 9000,
        "fine" => 30000,
        x => return Err(format!("unknown quality '{x}' (draft, normal, fine)")),
    };
    let meshes: Vec<_> = parts.iter().map(|v| { let (l, ang) = mesh_tol(&v.body.shape); v.body.shape.mesh(l * 0.5, ang * 0.6) }).collect::<Result<_, _>>()?;
    let heat = a["heat"] == true;
    let job = crate::jobs::start(doc, if heat { "heat" } else if a["modes"].is_null() || a["modes"] == false { "strength" } else { "vibration" });
    if heat {
        return run_heat(snap, doc, top, a, &parts, &mats, meshes, q, &job);
    }
    let mut holds = vec![];
    for s in a["supports"].as_array().into_iter().flatten() {
        let k = match s["kind"].as_str().unwrap_or("fixed") {
            "fixed" => Hold::Fixed,
            "slide" | "sliding" | "roller" => Hold::Slide,
            x => return Err(format!("unknown support '{x}' (fixed, slide)")),
        };
        holds.push((faces_of(snap, top, &parts, s)?, k));
    }
    let mut pushes = vec![];
    let mut said = vec![];
    for l in a["loads"].as_array().into_iter().flatten() {
        let f = faces_of(snap, top, &parts, l)?;
        let p = if !l["force"].is_null() {
            let v = match &l["force"] {
                Value::Array(_) => vec3(snap, &l["force"])?,
                x => {
                    // a number pushes into the face
                    let t = crate::tri::Tris::new(&[(&*meshes[f[0].0 as usize], parts[f[0].0 as usize].xf)]);
                    let nrm = t.of.iter().position(|o| o.1 == f[0].1).map(|i| t.normal(i)).unwrap_or(DVec3::Z);
                    -nrm * snap.scope.num(x)?
                }
            };
            said.push(format!("{} N on {}", n(v.length()), l["faces"]));
            Push::Force(v)
        } else if !l["pressure"].is_null() {
            let v = snap.scope.num(&l["pressure"])?;
            said.push(format!("{} MPa on {}", n(v), l["faces"]));
            Push::Pressure(v)
        } else if !l["moment"].is_null() {
            let m = &l["moment"];
            let st = &snap.result(&parts[f[0].0 as usize].comp)?.state;
            let (o, d) = st.axis(&m["axis"]).map_err(|e| format!("moment axis: {e}"))?;
            let x = parts[f[0].0 as usize].xf;
            Push::Moment(x.pt(o), x.dir(d).normalize(), snap.scope.num(&m["value"]).map_err(|e| format!("moment value in N mm: {e}"))?)
        } else {
            return Err("a load needs 'force' (N, [x,y,z] or a number into the face), 'pressure' (MPa) or 'moment' ({axis, value} in N mm)".into());
        };
        pushes.push((f, p));
    }
    let gravity = match &a["gravity"] {
        Value::Bool(true) => DVec3::new(0.0, 0.0, -9810.0),
        Value::Array(_) => vec3(snap, &a["gravity"])? * 1000.0,
        _ => DVec3::ZERO,
    };
    let modes = match &a["modes"] {
        Value::Null | Value::Bool(false) => 0,
        Value::Bool(true) => 4,
        v => v.as_u64().filter(|n| (1..=12).contains(n)).ok_or("modes: how many natural frequencies, 1 to 12")? as usize,
    };
    if modes == 0 && pushes.is_empty() && gravity == DVec3::ZERO {
        return Err("give at least one load, or gravity: true, or modes to find natural frequencies".into());
    }
    if holds.is_empty() && modes > 0 {
        return Err("vibration is computed for a held part: add a support where it is mounted".into());
    }
    // vibration takes a solve per vector and round: a coarser grid by default
    let q = if modes > 0 && a["quality"].is_null() { 2500 } else { q };
    let p = fem::Problem { parts: meshes.into_iter().zip(&parts).zip(&mats).map(|((m, v), mt)| (m, v.xf, mt.clone())).collect(), holds, pushes, gravity, cells: q, modes, heat: false, watch: job.0.watch.clone() };
    let t = std::time::Instant::now();
    let r = fem::solve(&p).map_err(|e| name_parts(e, &parts.iter().map(|v| v.name.clone()).collect::<Vec<_>>()))?;
    let ms = t.elapsed().as_millis();
    if modes > 0 {
        let hz: Vec<f64> = r.modes.iter().map(|m| r1(m.0)).collect();
        let mat = &mats[0];
        let text = format!(
            "Natural frequencies: {} Hz. {}",
            hz.iter().map(|f| n(*f)).collect::<Vec<_>>().join(", "),
            if hz[0] < 50.0 { "The lowest is below 50 Hz: motors, fans and footsteps can shake it, so stiffen it or move the support." } else if hz[0] < 200.0 { "Keep running speeds and other sources of shaking away from these." } else { "Stiff: little that runs nearby reaches these." }
        );
        let o = json!({"frequencies_hz": hz, "mode_shown": 1, "material": mat.name, "summary": text, "grid": {"cells": r.cells, "cell_mm": n(r.cell.max_element()), "unknowns": r.unknowns, "rounds": r.rounds, "ms": ms}});
        let shown = Arc::new(Shown { field: mode_field(&r.field, &r.modes, 1), max_s: 1.0, max_u: 1.0, strength: mat.strength, time: crate::doc::now_ms(), modes: r.modes });
        LAST.lock().get_or_insert_default().insert(doc.to_string(), shown.clone());
        return Ok((o, shown));
    }
    let f = &r.field;
    let pt = |i: usize| glam::Vec3::from_array(f.pos[i]).as_dvec3();
    let face_at = |i: usize| -> String {
        // the face of the first triangle that uses the point
        let k = f.idx.iter().position(|x| *x as usize == i).unwrap_or(0) / 3;
        let (b, fi) = f.of[k];
        let v = &parts[b as usize];
        format!("{} of {}", v.body.shape.topo().faces.get(fi as usize).map_or("?".into(), |x| x.name.clone()), v.name)
    };
    let worst = |far: bool| (0..f.s.len()).filter(|i| !far || !f.near[*i]).max_by(|a, b| (f.s[*a] / mats[f.part[*a] as usize].strength as f32).total_cmp(&(f.s[*b] / mats[f.part[*b] as usize].strength as f32)));
    let (iu, umax) = (0..f.u.len()).map(|i| (i, glam::Vec3::from_array(f.u[i]).length() as f64)).max_by(|a, b| a.1.total_cmp(&b.1)).unwrap_or((0, 0.0));
    let w = worst(true).or(worst(false)).ok_or("no result")?;
    let wa = worst(false).unwrap_or(w);
    let mat = &mats[f.part[w] as usize];
    let smax = f.s[w] as f64;
    let sf = mat.strength / smax.max(1e-12);
    let mut o = json!({
        "max_stress_mpa": (smax * 10.0).round() / 10.0, "where": crate::tools::v3(pt(w)), "on": face_at(w), "material": mat.name, "strength_mpa": mat.strength,
        "safety_factor": (sf * 100.0).round() / 100.0,
        "max_displacement_mm": sig(umax, 4), "displacement_at": crate::tools::v3(pt(iu)),
        "reactions_n": r.reactions.iter().map(|x| crate::tools::v3(*x)).collect::<Vec<_>>(),
        "grid": {"cells": r.cells, "cell_mm": n(r.cell.max_element()), "unknowns": r.unknowns, "ms": ms},
    });
    let mut text = format!("Highest stress {} MPa at {} on {} ({}, {} MPa: safety factor {}). Largest displacement {} mm at {}.", n(smax), p3(pt(w)), face_at(w), mat.name, n(mat.strength), n(sf), small(umax), p3(pt(iu)));
    if wa != w && f.s[wa] as f64 > smax * 1.15 {
        let _ = std::fmt::Write::write_fmt(&mut text, format_args!(" At a support it reaches {} MPa, but there it depends on how ideal the support is.", n(f.s[wa] as f64)));
        o["at_support_mpa"] = json!((f.s[wa] as f64 * 10.0).round() / 10.0);
    }
    text += &format!(" {}", if sf < 1.0 { "It fails." } else if sf < 1.5 { "Too close to the limit for most uses." } else if sf < 3.0 { "Fine for steady loads; look again for shocks and fatigue." } else { "Strong enough with a wide margin." });
    if !said.is_empty() {
        o["loads"] = json!(said);
    }
    o["summary"] = json!(text);
    let max_s = f.s.iter().copied().fold(0.0, f32::max) as f64;
    let shown = Arc::new(Shown { field: r.field, max_s: smax.max(1e-9).min(max_s), max_u: umax, strength: mat.strength, time: crate::doc::now_ms(), modes: vec![] });
    LAST.lock().get_or_insert_default().insert(doc.to_string(), shown.clone());
    Ok((o, shown))
}
/// Steady heat: faces kept at a temperature, faces in air, heat flowing in. The colours run from the coolest to the
/// hottest point.
#[allow(clippy::too_many_arguments)]
fn run_heat(snap: &Snap, doc: &str, top: &str, a: &Value, parts: &[Vis], mats: &[Material], meshes: Vec<Arc<tenon_kernel::Mesh>>, q: usize, job: &crate::jobs::Running) -> R<(Value, Arc<Shown>)> {
    let mut holds = vec![];
    let mut names = vec![];
    for s in a["supports"].as_array().into_iter().flatten() {
        let k = if !s["temperature"].is_null() {
            Hold::Temp(snap.scope.num(&s["temperature"])?)
        } else if !s["air"].is_null() && s["air"] != false {
            // still air about 10 W/(m² K), a fan 25 to 100
            let h = if s["air"] == true { 10.0 } else { snap.scope.num(&s["air"])? };
            if h <= 0.0 {
                return Err("air: the heat transfer coefficient in W/(m² K) is above 0: about 10 in still air, 25 to 100 with a fan".into());
            }
            Hold::Film(h, if s["air_temperature"].is_null() { 20.0 } else { snap.scope.num(&s["air_temperature"])? })
        } else {
            return Err("in a heat study a support is 'temperature' (°C, the face is kept at it) or 'air' (true, or W/(m² K); with 'air_temperature', 20 °C if not given)".into());
        };
        names.push(match k { Hold::Temp(t) => format!("{} at {} °C", s["faces"], n(t)), Hold::Film(h, t) => format!("{} in air {} W/(m² K) at {} °C", s["faces"], n(h), n(t)), _ => String::new() });
        holds.push((faces_of(snap, top, parts, s)?, k));
    }
    if holds.is_empty() {
        return Err("give faces a temperature or air to lose heat to: supports [{faces, temperature}] or [{faces, air: true}]".into());
    }
    let mut pushes = vec![];
    for l in a["loads"].as_array().into_iter().flatten() {
        let w = l.get("watts").or(l.get("heat")).filter(|v| !v.is_null()).ok_or("in a heat study a load is heat flowing in: {faces, watts}")?;
        pushes.push((faces_of(snap, top, parts, l)?, Push::Heat(snap.scope.num(w)?)));
    }
    let p = fem::Problem { parts: meshes.into_iter().zip(parts).zip(mats).map(|((m, v), mt)| (m, v.xf, mt.clone())).collect(), holds, pushes, gravity: DVec3::ZERO, cells: q, modes: 0, heat: true, watch: job.0.watch.clone() };
    let t = std::time::Instant::now();
    let r = fem::solve(&p).map_err(|e| name_parts(e, &parts.iter().map(|v| v.name.clone()).collect::<Vec<_>>()))?;
    let ms = t.elapsed().as_millis();
    let mut f = r.field;
    let pt = |i: usize| glam::Vec3::from_array(f.pos[i]).as_dvec3();
    let (hi, lo) = (0..f.s.len()).fold((0, 0), |(h, l), i| (if f.s[i] > f.s[h] { i } else { h }, if f.s[i] < f.s[l] { i } else { l }));
    let (th, tl) = (f.s[hi] as f64, f.s[lo] as f64);
    let out: Vec<f64> = r.reactions.iter().map(|x| (x.x * 1000.0).round() / 1000.0).collect();
    let text = format!(
        "Hottest {} °C at {}, coolest {} °C at {}. Heat leaving through each support: {} W.",
        n(th),
        p3(pt(hi)),
        n(tl),
        p3(pt(lo)),
        out.iter().map(|w| n(*w)).collect::<Vec<_>>().join(", ")
    );
    let o = json!({
        "max_temperature_c": (th * 10.0).round() / 10.0, "where": crate::tools::v3(pt(hi)), "min_temperature_c": (tl * 10.0).round() / 10.0, "coolest_at": crate::tools::v3(pt(lo)),
        "heat_out_w": out, "supports": names, "materials": mats.iter().map(|m| format!("{} {} W/(m K)", m.name, n(m.conduct))).collect::<Vec<_>>(),
        "summary": text, "grid": {"cells": r.cells, "cell_mm": n(r.cell.max_element()), "unknowns": r.unknowns, "ms": ms},
    });
    // colours from the coolest point: the field holds the rise above it
    f.s.iter_mut().for_each(|v| *v -= tl as f32);
    let shown = Arc::new(Shown { field: f, max_s: (th - tl).max(1e-9), max_u: 0.0, strength: 0.0, time: crate::doc::now_ms(), modes: vec![] });
    LAST.lock().get_or_insert_default().insert(doc.to_string(), shown.clone());
    Ok((o, shown))
}

/// A value rounded to `digits` significant digits: small displacements must not round to nothing.
pub fn sig(v: f64, digits: i32) -> f64 {
    if v == 0.0 || !v.is_finite() {
        return v;
    }
    let k = 10f64.powi(digits - 1 - v.abs().log10().floor() as i32);
    (v * k).round() / k
}

/// As n(), but a small non-zero value keeps two significant digits instead of becoming 0.
fn small(v: f64) -> String {
    if v != 0.0 && v.abs() < 0.1 { format!("{}", sig(v, 2)) } else { n(v) }
}

fn stopped(e: String) -> String {
    if e == "stopped" { "the analysis was stopped".into() } else { e }
}

/// Puts the names of the parts into an error that carries their numbers as "[parts: 2, 3]".
fn name_parts(e: String, names: &[String]) -> String {
    let Some((head, tail)) = e.split_once(" [parts: ") else { return stopped(e) };
    let list: Vec<String> = tail.trim_end_matches(']').split(", ").filter_map(|k| k.parse::<usize>().ok()).filter_map(|k| names.get(k - 1)).map(|n| format!("'{n}'")).collect();
    if list.is_empty() { head.to_string() } else { format!("{head}: not tied to a support: {}", list.join(", ")) }
}

fn p3(p: DVec3) -> String {
    format!("({}, {}, {})", n(p.x), n(p.y), n(p.z))
}

/// Blue, cyan, green, yellow, red.
pub fn ramp(t: f64) -> [u8; 3] {
    let t = t.clamp(0.0, 1.0);
    let k = [(0.0, [40.0, 80.0, 220.0]), (0.25, [30.0, 190.0, 230.0]), (0.5, [60.0, 200.0, 80.0]), (0.75, [245.0, 210.0, 40.0]), (1.0, [225.0, 40.0, 30.0])];
    let i = ((t * 4.0).floor() as usize).min(3);
    let f = (t - k[i].0) * 4.0;
    std::array::from_fn(|c| (k[i].1[c] + (k[i + 1].1[c] - k[i].1[c]) * f) as u8)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn small_values_keep_their_digits() {
        assert_eq!(small(0.0005), "0.0005");
        assert_eq!(small(0.000512345), "0.00051");
        assert_eq!(small(0.0), "0");
        assert_eq!(small(1.234), "1.23");
        assert_eq!(sig(0.00049999, 4), 0.0005);
        assert_eq!(sig(12.3456, 4), 12.35);
    }
}
