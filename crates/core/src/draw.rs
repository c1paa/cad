//! Drawing sheets: projected views with hidden lines, overall dimensions, hole notes and a title block.
use crate::engine::Snap;
use crate::export::{placed_shapes, visible};
use glam::DVec3;
use serde_json::Value;
use tenon_kernel::{Draw2, Frame, Shape};

type R<T> = Result<T, String>;

pub enum Item {
    /// kind, points in sheet millimetres (y down)
    Path(&'static str, Vec<[f64; 2]>, bool),
    Circle(&'static str, [f64; 2], f64),
    Text([f64; 2], f64, String, &'static str, f64), // position, height, text, anchor, rotation
    Arrow([f64; 2], [f64; 2]),                      // tip, direction
    /// a filled dot where a leader starts on a face: kind, centre, radius
    Dot(&'static str, [f64; 2], f64),
    /// an item number in a circle: centre, radius, number
    Balloon([f64; 2], f64, usize),
}

pub struct Sheet {
    pub w: f64,
    pub h: f64,
    pub size_name: &'static str,
    pub scale: f64,
    pub items: Vec<Item>,
    /// the item numbers put on the sheet: {item, component, name, view}
    pub balloons: Vec<Value>,
    /// what could not be drawn as asked, in words for the agent
    pub notes: Vec<String>,
    /// the document's length unit and millimetres in one of it: sizes on the sheet are written in it (decisions/0051)
    pub unit: String,
    pub per: f64,
    /// what the title block names: the component, with its item number on a part sheet of a set
    pub title: String,
}

struct View {
    prims: Vec<Draw2>,
    lo: [f64; 2],
    hi: [f64; 2],
    name: &'static str,
}

fn bounds(p: &[Draw2]) -> ([f64; 2], [f64; 2]) {
    let (mut lo, mut hi) = ([f64::INFINITY; 2], [f64::NEG_INFINITY; 2]);
    let mut add = |x: f64, y: f64| {
        lo = [lo[0].min(x), lo[1].min(y)];
        hi = [hi[0].max(x), hi[1].max(y)];
    };
    for d in p {
        match d.t.as_str() {
            "circle" => {
                add(d.p[0] - d.p[2], d.p[1] - d.p[2]);
                add(d.p[0] + d.p[2], d.p[1] + d.p[2]);
            }
            _ => poly(d).iter().for_each(|q| add(q[0], q[1])),
        }
    }
    (lo, hi)
}

fn poly(d: &Draw2) -> Vec<[f64; 2]> {
    match d.t.as_str() {
        "arc" | "circle" => {
            let (a0, a1) = if d.t == "arc" { (d.p[3], d.p[4]) } else { (0.0, std::f64::consts::TAU) };
            let n = (((a1 - a0).abs() / 0.09).ceil() as usize).max(2);
            (0..=n).map(|i| { let t = a0 + (a1 - a0) * i as f64 / n as f64; [d.p[0] + d.p[2] * t.cos(), d.p[1] + d.p[2] * t.sin()] }).collect()
        }
        _ => d.p.chunks(2).map(|c| [c[0], c[1]]).collect(),
    }
}

pub fn num(v: f64) -> String {
    let s = format!("{:.2}", v);
    s.trim_end_matches('0').trim_end_matches('.').to_string()
}

pub fn view_frame(name: &str) -> Frame {
    let (d, up, _) = crate::render::view_dir(&Value::String(name.into())).expect("known view");
    let x = up.cross(d).normalize();
    Frame { o: DVec3::ZERO, x, y: d.cross(x), z: d }
}

/// The sheets of a drawing: one, or with `set` for an assembly the assembly sheet (balloons and parts list unless told otherwise)
/// and then one sheet per row of the parts list, each part alone in its own coordinates (decisions/0027).
pub fn sheets(snap: &Snap, top: &str, opts: &Value) -> R<Vec<Sheet>> {
    let set = match &opts["set"] {
        Value::Null | Value::Bool(false) => false,
        Value::Bool(true) => true,
        _ => return Err("'set' is true or false".into()),
    };
    let drawable = |c: &str| visible(snap, c).iter().any(|v| !v.hidden && !v.body.mesh);
    let rows: Vec<_> = if set { crate::export::bom_rows(snap, top).into_iter().filter(|r| r.comp != top && drawable(&r.comp)).collect() } else { vec![] };
    if rows.is_empty() {
        return Ok(vec![sheet(snap, top, opts)?]);
    }
    let n = rows.len() + 1;
    let mut a = opts.clone();
    for (k, v) in [("balloons", Value::from("auto")), ("bom_table", Value::Bool(true))] {
        if a[k].is_null() {
            a[k] = v;
        }
    }
    a["_page"] = serde_json::json!([1, n]);
    let first = sheet(snap, top, &a)?;
    // what a part sheet keeps of the options: the general ones, not those that point at the assembly
    let keep = ["projection", "tolerance", "roughness", "hole_fit", "dim_tol", "author", "centerlines", "ordinates"];
    let parts: Vec<Sheet> = {
        use rayon::prelude::*;
        rows.par_iter()
            .enumerate()
            .map(|(i, r)| {
                let mut o = serde_json::Map::new();
                for k in keep {
                    if !opts[k].is_null() {
                        o.insert(k.into(), opts[k].clone());
                    }
                }
                o.insert("_page".into(), serde_json::json!([i + 2, n]));
                o.insert("_item".into(), r.item.into());
                o.insert("_qty".into(), r.quantity.into());
                sheet(snap, &r.comp, &Value::Object(o)).map_err(|e| format!("sheet {} ({}): {e}", i + 2, snap.view.comps[&r.comp].name))
            })
            .collect::<R<Vec<_>>>()?
    };
    Ok(std::iter::once(first).chain(parts).collect())
}

/// Writes sheets by the extension: one PDF with a page each, or for SVG and DXF a file each (name-1.svg, name-2.svg…).
pub fn write(sheets: &[Sheet], path: &std::path::Path) -> R<Value> {
    let ext = path.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    let put = |p: &std::path::Path, d: &[u8]| std::fs::write(p, d).map_err(|e| format!("{}: {e}", p.display()));
    let one = |s: &Sheet| -> Vec<u8> { if ext == "svg" { s.svg().into_bytes() } else { s.dxf().into_bytes() } };
    let first = &sheets[0];
    let mut o = serde_json::json!({"path": path, "sheet": first.size_name, "scale": first.scale_text()});
    if ext == "pdf" {
        let d = pdf_pages(sheets);
        put(path, &d)?;
        o["bytes"] = d.len().into();
    } else if sheets.len() == 1 {
        let d = one(first);
        put(path, &d)?;
        o["bytes"] = d.len().into();
    } else {
        let stem = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        let mut paths = vec![];
        for (i, s) in sheets.iter().enumerate() {
            let p = path.with_file_name(format!("{stem}-{}.{ext}", i + 1));
            put(&p, &one(s))?;
            paths.push(p);
        }
        o["path"] = serde_json::json!(paths[0]);
        o["paths"] = serde_json::json!(paths);
    }
    if sheets.len() > 1 {
        o["sheets"] = sheets.iter().map(|s| serde_json::json!({"title": s.title, "sheet": s.size_name, "scale": s.scale_text()})).collect();
    }
    Ok(o)
}

pub fn sheet(snap: &Snap, top: &str, opts: &Value) -> R<Sheet> {
    let mut l: Vec<_> = visible(snap, top).into_iter().filter(|v| !v.hidden && !v.body.mesh).collect();
    if l.is_empty() {
        return Err("there is nothing to draw: the component has no visible solid bodies".into());
    }
    if let Some(n) = opts["explode"].as_str() {
        let e = crate::explode::find(snap, n)?;
        crate::explode::apply(&mut l, &crate::explode::offsets(&crate::explode::steps(e), opts["step"].as_f64()));
    }
    let shapes: Vec<Shape> = placed_shapes(&l)?.into_iter().map(without_thread).collect();
    let comps: Vec<String> = l.iter().map(|v| v.comp.clone()).collect();
    let mut rows = crate::export::bom_rows(snap, top);
    rows.retain(|r| comps.contains(&r.comp));
    let bom_table = match &opts["bom_table"] {
        Value::Null | Value::Bool(false) => false,
        Value::Bool(true) => true,
        _ => return Err("'bom_table' is true or false".into()),
    };
    let tab_h = if bom_table { TAB_ROW * (rows.len() + 1) as f64 } else { 0.0 };
    let wants = balloon_requests(snap, opts, &rows)?;
    let (mut lo, mut hi) = (DVec3::splat(f64::INFINITY), DVec3::splat(f64::NEG_INFINITY));
    for s in &shapes {
        let p = s.props();
        lo = lo.min(p.min);
        hi = hi.max(p.max);
    }
    let tol = (hi - lo).length() * 0.0005;
    let mk = |name: &'static str| -> R<View> {
        let prims: Vec<Draw2> = Shape::hlr(&shapes, &view_frame(name), tol)?.into_iter().map(as_arc).collect();
        let (lo, hi) = bounds(&prims);
        Ok(View { prims, lo, hi, name })
    };
    let first_angle = opts["projection"].as_str() != Some("third");
    // each view on its own thread: hidden line removal dominates the time
    let views: Vec<View> = {
        use rayon::prelude::*;
        ["front", "top", if first_angle { "left" } else { "right" }, "iso"].into_par_iter().map(mk).collect::<R<Vec<_>>>()?
    };
    let sz = |v: &View| (v.hi[0] - v.lo[0], v.hi[1] - v.lo[1]);
    let ((fw, fh), (_, th), (sw, _), (iw, ih)) = (sz(&views[0]), sz(&views[1]), sz(&views[2]), sz(&views[3]));
    let (gap, m) = (26.0, 12.0);
    let unit = if snap.view.units.is_empty() { "mm".to_string() } else { snap.view.units.clone() };
    let per = crate::tools::docs::LENGTH_UNITS.iter().find(|u| u.0 == unit).map_or(1.0, |u| u.1);
    // on a part every size, once, as ordinates from one side per axis; on an assembly where each part sits (decisions/0028)
    let part = comps.iter().all(|c| c == top);
    let ord_on = match &opts["ordinates"] {
        Value::Null => true,
        Value::Bool(b) => *b,
        _ => return Err("'ordinates' is true or false".into()),
    };
    // the tolerance written after the overall sizes
    let dt = match &opts["dim_tol"] { Value::Number(n) => format!(" \u{b1}{}", fmt_len(per, n.as_f64().unwrap_or(0.0))), Value::String(t) if !t.is_empty() => format!(" {t}"), _ => String::new() };
    // rows, grids and circles of equal holes: the first one placed, then the pitch (decisions/0029)
    let pats: Vec<Vec<Pat>> = (0..3).map(|i| if ord_on && part { patterns(&views[i]) } else { vec![] }).collect();
    let (ords, tabled): (Vec<Option<Ords>>, [bool; 3]) = match (ord_on, part) {
        (true, true) => ordinates(&views, &pats, per, &dt),
        (true, false) if opts["explode"].is_null() => (placements(&views, &shapes.iter().map(|s| { let p = s.props(); (p.min, p.max) }).collect::<Vec<_>>(), per, &dt), [false; 3]),
        _ => ((0..3).map(|_| None).collect(), [false; 3]),
    };
    let fit = opts["hole_fit"].as_str().unwrap_or("");
    let threads = thread_notes(snap, &l.iter().map(|v| v.comp.as_str()).collect::<Vec<_>>());
    let mut notes: Vec<Vec<Note>> = (0..3).map(|i| notes_of(&views[i], &pats[i], per, fit, &threads, ord_on && part)).collect();
    if ord_on && part {
        once_on_sheet(&mut notes, &shapes, per);
    }
    let holes = hole_rows(&views, &pats, &tabled, per, fit, &threads);
    // the size of a hole in the table is in its row, not again on a leader
    for (i, n) in notes.iter_mut().enumerate() {
        n.retain(|n| !holes.iter().any(|h| h.view == i && (n.text == h.size || n.text.ends_with(&format!("x {}", h.size)))));
    }
    let tab_h = tab_h + if holes.is_empty() { 0.0 } else { HOLE_ROW * (holes.len() + 1) as f64 + 4.0 };
    // bands and notes take room on the sheet whatever the scale: left of a view, below it and above it
    let pad_l = |i: usize| ords[i].as_ref().filter(|o| !o.ys.is_empty()).map_or(0.0, |o| ORD_OFF + o.ly + 2.0);
    let pad_b = |i: usize| ords[i].as_ref().filter(|o| !o.xs.is_empty()).map_or(0.0, |o| ORD_OFF + o.lx + 2.0);
    let pad_t = |i: usize| notes_h(&notes[i]);
    let top_row = if first_angle { pad_t(0).max(pad_t(2)) } else { pad_t(1) };
    let above_all = top_row + if first_angle { pad_t(1) } else { pad_t(0).max(pad_t(2)) };
    let left1 = pad_l(0).max(pad_l(1));
    let below = if first_angle { pad_b(0).max(pad_b(2)) } else { pad_b(1) };
    let below_all = below + if first_angle { pad_b(1) } else { pad_b(0).max(pad_b(2)) };
    let want = opts["size"].as_str().unwrap_or("");
    let sizes: Vec<(&'static str, f64, f64)> = vec![("A4", 297., 210.), ("A3", 420., 297.), ("A2", 594., 420.), ("A1", 841., 594.), ("A0", 1189., 841.)];
    let std_scales = [10., 5., 4., 2., 1., 0.5, 0.4, 0.25, 0.2, 0.1, 0.05, 0.04, 0.02, 0.01, 0.005, 0.002, 0.001];
    let fits: Vec<(&'static str, f64, f64, f64)> = sizes
        .iter()
        .filter(|s| want.is_empty() || s.0.eq_ignore_ascii_case(want))
        .map(|(n, w, h)| {
            let (aw, ah) = (w - 2.0 * m - 2.0 * gap - 12.0 - left1 - pad_l(2), h - 2.0 * m - 36.0 - 1.5 * gap - tab_h - below_all - above_all);
            (*n, *w, *h, std_scales.iter().copied().find(|s| (fw + sw) * s <= aw * 0.86 && (fh + th) * s <= ah).unwrap_or(0.001))
        })
        .collect();
    // full size on A4 or A3 when it fits there, else the smallest sheet that keeps 1:2, else the largest sheet
    let pick = fits.iter().take(2).find(|f| f.3 >= 1.0).or_else(|| fits.iter().find(|f| f.3 >= 0.5)).or(fits.last()).copied();
    let (size_name, w, h, scale) = pick.ok_or("unknown sheet size: A4, A3, A2, A1 or A0")?;
    let mut sh = Sheet { w, h, size_name, scale, items: vec![], balloons: vec![], notes: vec![], unit, per, title: String::new() };
    let fr = |a: f64| vec![[a, a], [w - a, a], [w - a, h - a], [a, h - a]];
    sh.items.push(Item::Path("frame", fr(m * 0.6), true));

    // the front view sits top left in first angle projection (top below, left to the right)
    let x0 = m + gap * 0.9 + left1;
    let x1 = x0 + fw * scale + gap + pad_l(2);
    let (yf, yt) = if first_angle {
        (m + gap * 0.5 + top_row, m + gap * 0.5 + top_row + fh * scale + gap + below + pad_t(1))
    } else {
        (m + gap * 0.5 + top_row + th * scale + gap + below + pad_t(0).max(pad_t(2)), m + gap * 0.5 + top_row)
    };
    let place = [(0usize, x0, yf), (1, x0, yt), (2, x1, yf)];
    for (i, x, y) in place {
        put(&mut sh, &views[i], x, y, scale, true);
    }
    // in the free corner an isometric view, or the section when one is asked for
    // two free places on the right: beside the top view, and beside the front and side views; a tall part gets the one
    // that leaves its view bigger
    let rx = w - m - 8.0 - x1.max(x0 + fw * scale + gap);
    let (ry, y_iso) = if first_angle { (h - m - 42.0 - yt - tab_h, yt) } else { (yf - m - 10.0, m + 8.0) };
    let rx2 = rx - sw * scale - gap;
    let (ry2, y_iso2) = if first_angle { (yt - gap - m - 8.0, m + 8.0) } else { (h - m - 12.0 - tab_h - yf, yf) };
    let room = |rx: f64, ry: f64| (rx / iw.max(1e-9)).min(ry / ih.max(1e-9));
    let (rx, ry, y_iso) = if rx2 > 0.0 && ry2 > 0.0 && room(rx2, ry2) > room(rx, ry) { (rx2, ry2, y_iso2) } else { (rx, ry, y_iso) };
    let sec = section_view(&shapes, opts, (lo + hi) / 2.0, tol)?;
    let det = detail_view(&views, opts, first_angle)?;
    if sec.is_some() && det.is_some() {
        return Err("a section and a detail view share the free corner of the sheet: make two drawings".into());
    }
    let auto_on = match &opts["details"] {
        Value::Null => true,
        Value::Bool(b) => *b,
        _ => return Err("'details' is true or false".into()),
    };
    // features too small to read at the scale of the sheet get circled and drawn larger in the free corner (decisions/0031)
    let autos = if auto_on && part && sec.is_none() && det.is_none() && wants.is_empty() { auto_details(&views, &notes, scale) } else { vec![] };
    // half the corner when every detail fits there, and the isometric view keeps the other half
    let (half, rest) = if rx > ry { ([w - m - 8.0 - rx, y_iso, rx / 2.0, ry], (rx / 2.0, ry, y_iso)) } else { ([w - m - 8.0 - rx, y_iso + ry / 2.0, rx, ry / 2.0], (rx, ry / 2.0, y_iso)) };
    let split = !autos.is_empty() && detail_grid(None, &views, &place, &mut notes, &autos, scale, half, false) == autos.len();
    let drawn = !autos.is_empty() && detail_grid(Some(&mut sh), &views, &place, &mut notes, &autos, scale, if split { half } else { [w - m - 8.0 - rx, y_iso, rx, ry] }, marks_on(opts)?) > 0 && !split;
    let (rx, ry, y_iso) = if split { rest } else { (rx, ry, y_iso) };
    let (cw, ch) = match (&sec, &det) { (Some((v, ..)), _) => sz(v), (_, Some((v, ..))) => sz(v), _ => (iw, ih) };
    let cap = match &det { Some((.., want)) => want.unwrap_or(scale * 4.0), None => scale };
    // balloons on the isometric view need a ring of free space around it
    let ring = if sec.is_none() && det.is_none() && wants.iter().any(|b| b.view.is_none() || b.view == Some(3)) && ((rx - 2.0 * RING) / cw).min((ry - 2.0 * RING) / ch).min(cap) * 0.92 > scale * 0.15 { RING } else { 0.0 };
    let mut s_iso = ((rx - 2.0 * ring) / cw).min((ry - 2.0 * ring - if sec.is_some() || det.is_some() { 8.0 } else { 0.0 }) / ch).min(cap) * 0.92;
    let mut iso_at = None;
    if det.is_some() {
        s_iso = std_scales.iter().copied().find(|x| *x <= s_iso / 0.92).unwrap_or(s_iso);
        s_iso = s_iso.max(scale);
    }
    if sec.is_some() {
        // a section is measured from: it gets a standard scale
        s_iso = std_scales.iter().copied().find(|x| *x <= s_iso).unwrap_or(s_iso);
    }
    if s_iso > scale * 0.15 && !drawn {
        let ix = w - m - 8.0 - rx / 2.0 - cw * s_iso / 2.0;
        let iy = y_iso + (ry - ch * s_iso) / 2.0;
        match &sec {
            None if det.is_some() => {
                let (v, k, c, r, _) = det.as_ref().unwrap();
                put(&mut sh, v, ix, iy, s_iso, true);
                sh.items.push(Item::Circle("dim", [ix + r * s_iso, iy + r * s_iso], r * s_iso));
                sh.items.push(Item::Text([ix + cw * s_iso / 2.0, iy - 4.0], 4.0, format!("B ({})", scale_text(s_iso)), "middle", 0.0));
                // the circle on the view it is taken from
                let (vk, vx, vy) = (&views[*k], place[*k].1, place[*k].2);
                let q = [vx + (c[0] - vk.lo[0]) * scale, vy + (vk.hi[1] - c[1]) * scale];
                sh.items.push(Item::Circle("dim", q, r * scale));
                sh.items.push(Item::Text([q[0] + r * scale + 1.5, q[1] + r * scale * 0.5 + 1.4], 4.0, "B".into(), "start", 0.0));
            }
            None => {
                put(&mut sh, &views[3], ix, iy, s_iso, false);
                iso_at = Some((ix, iy, s_iso));
            }
            Some((v, hatch, n, d)) => {
                put(&mut sh, v, ix, iy, s_iso, false);
                let t = |p: [f64; 2]| [ix + (p[0] - v.lo[0]) * s_iso, iy + (v.hi[1] - p[1]) * s_iso];
                for l in hatch {
                    sh.items.push(Item::Path("dim", vec![t(l[0]), t(l[1])], false));
                }
                let label = if s_iso == scale { "A\u{2013}A".to_string() } else { format!("A\u{2013}A ({})", scale_text(s_iso)) };
                sh.items.push(Item::Text([ix + cw * s_iso / 2.0, iy - 4.0], 4.0, label, "middle", 0.0));
                // where the cut runs, on the view that sees the plane edge on
                let k = if v.name == "front" { 1 } else { 0 };
                let (vx, vy) = (place[k].1, place[k].2);
                let f = view_frame(views[k].name);
                let vk = &views[k];
                let tk = |p: [f64; 2]| [vx + (p[0] - vk.lo[0]) * scale, vy + (vk.hi[1] - p[1]) * scale];
                let (a, b) = if n.dot(f.x).abs() > 0.9 {
                    let u = d * n.dot(f.x).signum();
                    ([u, vk.lo[1] - 4.0 / scale], [u, vk.hi[1] + 4.0 / scale])
                } else {
                    let u = d * n.dot(f.y).signum();
                    ([vk.lo[0] - 4.0 / scale, u], [vk.hi[0] + 4.0 / scale, u])
                };
                let (pa, pb) = (tk(a), tk(b));
                sh.items.push(Item::Path("center", vec![pa, pb], false));
                for (q, off) in [(pa, -1.0), (pb, 1.0)] {
                    let dir = [(pb[0] - pa[0]) * off, (pb[1] - pa[1]) * off];
                    let l = dir[0].hypot(dir[1]).max(1e-9);
                    sh.items.push(Item::Text([q[0] + dir[0] / l * 3.5 - dir[1].abs() / l * 3.5, q[1] + dir[1] / l * 3.5 - dir[0].abs() / l * 2.5 + 1.4], 4.0, "A".into(), "middle", 0.0));
                }
            }
        }
    }
    // overall sizes, with a tolerance when one is given
    let (lfw, lfh, lth) = (sh.len(fw), sh.len(fh), sh.len(th));
    // with ordinates the far edge of each band is the overall size
    if ords.iter().all(|o| o.is_none()) {
        dim_h(&mut sh, x0, x0 + fw * scale, yf + fh * scale, 8.0, &format!("{}{dt}", lfw));
        dim_v(&mut sh, x0, yf, yf + fh * scale, -9.0, &format!("{}{dt}", lfh));
        dim_v(&mut sh, x0, yt, yt + th * scale, -9.0, &format!("{}{dt}", lth));
    }
    // centre marks on circles always, axes of turned faces on parts: unless told otherwise
    let (marks_on, axes_on) = (marks_on(opts)?, match &opts["centerlines"] { Value::Bool(b) => *b, _ => part });
    for (i, x, y) in place {
        if marks_on {
            marks(&mut sh, &views[i], x, y, scale);
        }
        thread_roots(&mut sh, &views[i], x, y, scale, &threads);
        leaders(&mut sh, &views[i], x, y, scale, &notes[i]);
        if let Some(o) = &ords[i] {
            ordinate(&mut sh, &views[i], o, x, y, scale);
        }
        pattern_dims(&mut sh, &views[i], &pats[i], x, y, scale);
        for h in holes.iter().filter(|h| h.view == i) {
            let (v, r) = (&views[i], h.r * scale);
            let c = [x + (h.c[0] - v.lo[0]) * scale, y + (v.hi[1] - h.c[1]) * scale];
            sh.items.push(Item::Text([c[0] + r * 0.7 + 0.4, c[1] - r * 0.7 - 0.4], 2.5, h.label.clone(), "start", 0.0));
        }
        if axes_on {
            axes(&mut sh, &shapes, &views[i], x, y, scale);
        }
    }
    annotate(&mut sh, opts, &views, &place, scale, first_angle)?;
    if !wants.is_empty() {
        let mut at: Vec<(usize, f64, f64, f64)> = place.iter().map(|(i, x, y)| (*i, *x, *y, scale)).collect();
        if let Some((x, y, s)) = iso_at {
            at.push((3, x, y, s));
        }
        balloons(&mut sh, &wants, &rows, snap, &shapes, &comps, &views, &at)?;
    }
    if bom_table {
        table(&mut sh, snap, &rows);
    }
    hole_table(&mut sh, &holes, if bom_table { TAB_ROW * (rows.len() + 1) as f64 } else { 0.0 });
    roughness(&mut sh, opts, tab_h);
    title(&mut sh, snap, top, opts, l.len());
    Ok(sh)
}

fn scale_text(s: f64) -> String {
    if s >= 1.0 { format!("{}:1", num(s)) } else { format!("1:{}", num(1.0 / s)) }
}

/// A section through the middle of the part, seen square on: what lies towards the viewer is cut away, the cut
/// faces are hatched. Returns the view, hatch lines in its coordinates, the plane's normal and its distance.
#[allow(clippy::type_complexity)]
fn section_view(shapes: &[Shape], opts: &Value, centre: DVec3, tol: f64) -> R<Option<(View, Vec<[[f64; 2]; 2]>, DVec3, f64)>> {
    let q = &opts["section"];
    let (plane, off) = match q {
        Value::Null | Value::Bool(false) => return Ok(None),
        Value::String(p) => (p.to_ascii_uppercase(), 0.0),
        Value::Object(o) => (o.get("plane").and_then(|v| v.as_str()).unwrap_or("XZ").to_ascii_uppercase(), o.get("offset").and_then(|v| v.as_f64()).unwrap_or(0.0)),
        _ => return Err("'section' is a plane (XZ, YZ, XY) or {plane, offset}".into()),
    };
    let name: &'static str = match plane.as_str() {
        "XZ" | "ZX" => "front",
        "YZ" | "ZY" => "right",
        "XY" | "YX" => "top",
        x => return Err(format!("unknown section plane '{x}': XZ, YZ or XY")),
    };
    let f = view_frame(name);
    let n = f.z;
    let d = centre.dot(n) + off;
    let cut = Frame { o: n * d, ..f };
    let mut kept = vec![];
    let mut hatch_src = vec![];
    for s in shapes {
        let p = s.props();
        let size = (p.max - p.min).length() + 1.0;
        let tool = Shape::cuboid(&Frame { o: n * d + f.x * (-2.0 * size + centre.dot(f.x)) + f.y * (-2.0 * size + centre.dot(f.y)), ..f }, DVec3::new(4.0 * size, 4.0 * size, 4.0 * size), "section")?;
        let r = Shape::boolean(tenon_kernel::BoolOp::Cut, &[s.clone()], &[tool], false)?;
        if r.solid_count() > 0 {
            kept.push(r);
        }
        hatch_src.extend(s.section(&cut, tol).unwrap_or_default());
    }
    if kept.is_empty() || hatch_src.is_empty() {
        return Err("the section plane misses the part: give an offset that crosses it".into());
    }
    let prims = Shape::hlr(&kept, &f, tol)?;
    let (lo, hi) = bounds(&prims);
    // 45 degree lines, even-odd inside the outlines of the cut
    let segs: Vec<([f64; 2], [f64; 2])> = hatch_src.iter().flat_map(|d| { let p = poly(d); p.windows(2).map(|w| (w[0], w[1])).collect::<Vec<_>>() }).collect();
    let mut hatch = vec![];
    let step = ((hi[0] - lo[0]).max(hi[1] - lo[1]) / 40.0).max(0.5);
    let rot = |p: [f64; 2]| [(p[0] + p[1]) / std::f64::consts::SQRT_2, (p[1] - p[0]) / std::f64::consts::SQRT_2];
    let back = |p: [f64; 2]| [(p[0] - p[1]) / std::f64::consts::SQRT_2, (p[0] + p[1]) / std::f64::consts::SQRT_2];
    let r: Vec<([f64; 2], [f64; 2])> = segs.iter().map(|(a, b)| (rot(*a), rot(*b))).collect();
    let (y0, y1) = r.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |m, (a, b)| (m.0.min(a[1]).min(b[1]), m.1.max(a[1]).max(b[1])));
    let mut y = (y0 / step).floor() * step + step / 2.0;
    while y < y1 {
        let mut xs: Vec<f64> = r.iter().filter(|(a, b)| (a[1] <= y) != (b[1] <= y)).map(|(a, b)| a[0] + (y - a[1]) / (b[1] - a[1]) * (b[0] - a[0])).collect();
        xs.sort_by(f64::total_cmp);
        for p in xs.chunks_exact(2) {
            hatch.push([back([p[0], y]), back([p[1], y])]);
        }
        y += step;
    }
    // the outline of the cut, drawn as visible lines
    let mut prims = prims;
    prims.extend(hatch_src.into_iter().map(|mut x| { x.k = "visible".into(); x }));
    Ok(Some((View { prims, lo, hi, name }, hatch, n, d)))
}

fn put(sh: &mut Sheet, v: &View, x: f64, y: f64, s: f64, hidden: bool) {
    let t = |p: [f64; 2]| [x + (p[0] - v.lo[0]) * s, y + (v.hi[1] - p[1]) * s];
    for pass in ["hidden", "smooth", "visible"] {
        if pass != "visible" && !hidden {
            continue;
        }
        for d in v.prims.iter().filter(|d| d.k == pass) {
            let k = match pass { "visible" => "visible", "hidden" => "hidden", _ => "smooth" };
            if d.t == "circle" {
                sh.items.push(Item::Circle(k, t([d.p[0], d.p[1]]), d.p[2] * s));
            } else {
                sh.items.push(Item::Path(k, poly(d).into_iter().map(t).collect(), false));
            }
        }
    }
    let _ = v.name;
}

fn dim_h(sh: &mut Sheet, a: f64, b: f64, y: f64, off: f64, t: &str) {
    let d = y + off;
    sh.items.push(Item::Path("dim", vec![[a, y + 1.0], [a, d + 1.5]], false));
    sh.items.push(Item::Path("dim", vec![[b, y + 1.0], [b, d + 1.5]], false));
    sh.items.push(Item::Path("dim", vec![[a, d], [b, d]], false));
    sh.items.push(Item::Arrow([a, d], [-1.0, 0.0]));
    sh.items.push(Item::Arrow([b, d], [1.0, 0.0]));
    sh.items.push(Item::Text([(a + b) / 2.0, d - 1.2], 3.2, t.into(), "middle", 0.0));
}
fn dim_v(sh: &mut Sheet, x: f64, a: f64, b: f64, off: f64, t: &str) {
    let d = x + off;
    sh.items.push(Item::Path("dim", vec![[x - 1.0, a], [d - 1.5, a]], false));
    sh.items.push(Item::Path("dim", vec![[x - 1.0, b], [d - 1.5, b]], false));
    sh.items.push(Item::Path("dim", vec![[d, a], [d, b]], false));
    sh.items.push(Item::Arrow([d, a], [0.0, -1.0]));
    sh.items.push(Item::Arrow([d, b], [0.0, 1.0]));
    sh.items.push(Item::Text([d - 1.2, (a + b) / 2.0], 3.2, t.into(), "middle", -90.0));
}

/// Threaded holes of these components: drill diameter and the designation to write instead of it (M8x1, 1/4-20 UNC, G1/2).
/// A hole is threaded when it has a `thread` note or is drilled for tapping (`fit: tap`, or a pipe thread).
/// A threaded circle: its diameter, the designation to write, the diameter of the thin root line.
type ThreadNote = (f64, String, Option<f64>);

fn thread_notes(snap: &Snap, comps: &[&str]) -> Vec<ThreadNote> {
    let mut out: Vec<ThreadNote> = vec![];
    let mut seen = std::collections::BTreeSet::new();
    for c in comps {
        if !seen.insert(*c) {
            continue;
        }
        let Some(k) = snap.view.comps.get(*c) else { continue };
        let sc = snap.scope_of(c);
        for f in k.features.iter().filter(|f| f.ty == "hole" && !f.suppressed) {
            let s = |n: &str| f.p.get(n).and_then(|v| v.as_str()).unwrap_or("").to_string();
            let d = f.p.get("d").filter(|v| !v.is_null()).and_then(|v| sc.num(v).ok());
            let (thread, series) = (s("thread"), s("series"));
            let Ok(th) = crate::feature::hole_thread(&s("screw"), &thread, &series, d.is_some()) else { continue };
            let tap = match f.p.get("fit").and_then(|v| v.as_str()) {
                Some(x) => x == "tap",
                None => th.is_some_and(|t| t.1),
            };
            let drill = match (d, th) {
                (Some(d), _) => d,
                (None, Some((t, _))) if tap => t.tap_drill,
                (None, Some((t, _))) => match (f.p.get("fit").and_then(|v| v.as_str()).unwrap_or("normal"), t.clearance) {
                    (_, None) => continue,
                    ("close", Some(c)) => c[0],
                    ("loose", Some(c)) => c[2],
                    (_, Some(c)) => c[1],
                },
                _ => continue,
            };
            let se = crate::threads::Series::from_id(&series);
            let named = crate::threads::find(&thread, se).and_then(|t| t.side(true).ok());
            let cut = if !thread.trim().is_empty() { named } else if tap { th.map(|t| t.0) } else { None };
            let note = match cut {
                Some(t) => t.name.to_string(),
                None => thread.trim().to_string(),
            };
            // a taper thread opens wider than its drill: the circle seen is the mouth of the cone
            let drill = match th {
                Some((t, _)) if d.is_none() && tap && t.taper > 0.0 => crate::feature::hole_mouth(t, drill),
                _ => drill,
            };
            if !note.is_empty() && !out.iter().any(|o| (o.0 - drill).abs() < 0.005) {
                out.push((drill, note, cut.map(|t| root_d(t, true))));
            }
        }
        // threads on faces: the shaft is the thread's major diameter, the hole its tap drill
        for f in k.features.iter().filter(|f| f.ty == "thread" && !f.suppressed) {
            let Some(t) = f.p.get("thread").and_then(|v| v.as_str()).and_then(|s| crate::threads::find(s, None)) else { continue };
            let internal = matches!(t.series, crate::threads::Series::Rc | crate::threads::Series::Rp);
            for (internal, t) in [(internal, Ok(t)), (!internal, t.side(!internal))] {
                let Ok(t) = t else { continue };
                let d = if internal { t.tap_drill } else { t.d };
                if !out.iter().any(|o| (o.0 - d).abs() < 0.005) {
                    out.push((d, t.name.to_string(), Some(root_d(t, internal))));
                }
            }
        }
    }
    out
}

/// The diameter of the thin line that shows a thread: the major diameter of an internal thread at its mouth, the minor
/// diameter of an external one at its free end.
fn root_d(t: &crate::threads::Thread, internal: bool) -> f64 {
    let f = t.form();
    if internal {
        t.pitch_d_in(0.0) + 2.0 * (f.h_v / 2.0 - f.t_major)
    } else {
        t.pitch_d_out(0.0) - 2.0 * (f.h_v / 2.0 - f.t_minor)
    }
}

/// The shape as drawn: a modelled thread is shown as a cosmetic one, so its helical faces (`.thread`, `.runout`,
/// `.crest`) are taken out and the drilled hole or the plain shaft closes over them again. Unchanged when that fails.
fn without_thread(s: Shape) -> Shape {
    let t = s.topo();
    let l: Vec<usize> = t.faces.iter().enumerate().filter(|(_, f)| { let n = f.name.split('#').next().unwrap_or(""); n.ends_with(".thread") || n.ends_with(".runout") || n.ends_with(".crest") }).map(|(i, _)| i).collect();
    if l.is_empty() {
        return s;
    }
    match s.delete_faces(&l) {
        Ok(x) if x.check().is_none() => x,
        _ => s,
    }
}

/// How far the band of ordinate sizes lies from the edge of its view.
const ORD_OFF: f64 = 15.0;
/// Text height of ordinate sizes, and the least distance between two of them along the band.
const ORD_H: f64 = 3.0;
const ORD_STEP: f64 = 3.4;
/// Height of a row of notes on leaders above a view.
const NOTE_ROW: f64 = 4.6;

/// One ordinate size: where it is in view coordinates, the other coordinate where its extension line starts (the point of the
/// feature nearest the band), and whether it is the far edge of the part (it carries the tolerance of overall sizes).
#[derive(Clone, Copy)]
struct Tick {
    v: f64,
    from: f64,
    far: bool,
    /// the centre of a hole and nothing else: a hole table can take it over
    hole: bool,
}

/// The ordinate sizes of a view: along the band under it (x) and left of it (y), measured from the datum of each world axis,
/// which is the side of the part with the least coordinate (x0, y0 in view coordinates); the longest text of each band in sheet mm.
struct Ords {
    xs: Vec<Tick>,
    ys: Vec<Tick>,
    x0: f64,
    y0: f64,
    lx: f64,
    ly: f64,
    /// the tolerance of overall sizes, after the far edge
    dt: String,
}

/// World axis and sign of a view direction.
fn axis_of(v: DVec3) -> (usize, f64) {
    let i = if v.x.abs() > 0.9 { 0 } else if v.y.abs() > 0.9 { 1 } else { 2 };
    (i, v[i].signum())
}

fn key(w: f64) -> i64 {
    (w * 1000.0).round() as i64
}

/// Every size a part needs, each once (decisions/0028): the position of every edge that runs square to a view, of every hole
/// and arc centre and of the ends of slanted edges, along each world axis from the side with the least coordinate. A position
/// goes on the view that shows it best: a hole centre where the hole is a circle, an edge where it is visible rather than
/// hidden, the far edge on the band that already carries that axis. What a note says is left out: the sides of a hole or a
/// round part (its diameter), the ends of a 45° chamfer (its note), the centre of a round outline.
fn ordinates(views: &[View], pats: &[Vec<Pat>], per: f64, dt: &str) -> (Vec<Option<Ords>>, [bool; 3]) {
    use std::collections::{BTreeMap, HashSet};
    let ax: Vec<[(usize, f64); 2]> = views[..3].iter().map(|v| { let f = view_frame(v.name); [axis_of(f.x), axis_of(f.y)] }).collect();
    let near = |a: f64, b: f64| (a - b).abs() < 0.002;
    // the extent of the part along each world axis
    let mut ext = [[0.0f64; 2]; 3];
    for (i, v) in views[..3].iter().enumerate() {
        for dir in 0..2 {
            let (a, sg) = ax[i][dir];
            let (l, h) = (v.lo[dir] * sg, v.hi[dir] * sg);
            ext[a] = [l.min(h), l.max(h)];
        }
    }
    // (view, direction, view coordinate, from, rank: 0 circle centre, 1 visible edge, 2 hidden only)
    let mut cands: BTreeMap<(usize, i64), Vec<(usize, usize, f64, f64, u8)>> = BTreeMap::new();
    let mut said: HashSet<(usize, i64)> = HashSet::new();
    let mut round = [false; 3];
    let mut cham: Vec<(usize, usize, i64)> = vec![];
    // holes of a pattern past the first: their pitch places them
    let mut by_pitch: HashSet<(usize, i64)> = HashSet::new();
    // where a pattern starts: placed whatever else happens to the holes
    let mut anchors: HashSet<(usize, i64)> = HashSet::new();
    for (i, v) in views[..3].iter().enumerate() {
        let mut add = |dir: usize, u: f64, from: f64, rank: u8| {
            let (a, sg) = ax[i][dir];
            cands.entry((a, key(u * sg))).or_default().push((i, dir, u, from, rank));
        };
        for p in &pats[i] {
            match p {
                Pat::Lin { dir, vals, .. } => {
                    vals[1..].iter().for_each(|u| { by_pitch.insert((ax[i][*dir].0, key(u * ax[i][*dir].1))); });
                    anchors.insert((ax[i][*dir].0, key(vals[0] * ax[i][*dir].1)));
                }
                Pat::Circ { c, r, holes, .. } => {
                    for h in holes {
                        for dir in 0..2 {
                            by_pitch.insert((ax[i][dir].0, key(h[dir] * ax[i][dir].1)));
                        }
                    }
                    // the centre of the circle of holes is placed instead
                    for dir in 0..2 {
                        add(dir, c[dir], c[1 - dir] - r, 0);
                        anchors.insert((ax[i][dir].0, key(c[dir] * ax[i][dir].1)));
                    }
                }
            }
        }
        for dir in 0..2 {
            for e in [v.lo[dir], v.hi[dir]] {
                add(dir, e, v.lo[1 - dir], 1);
            }
        }
        for d in &v.prims {
            let vis = d.k == "visible";
            if !vis && d.k != "hidden" {
                continue;
            }
            match d.t.as_str() {
                "circle" | "arc" => {
                    if d.t == "arc" && (d.p[4] - d.p[3]).abs() < std::f64::consts::PI - 0.01 {
                        continue; // a fillet: its radius note says it all
                    }
                    let (c, r) = ([d.p[0], d.p[1]], d.p[2]);
                    for dir in 0..2 {
                        let (a, sg) = ax[i][dir];
                        let (w0, w1) = ((c[dir] - r) * sg, (c[dir] + r) * sg);
                        let (w0, w1) = (w0.min(w1), w0.max(w1));
                        if near(w0, ext[a][0]) && near(w1, ext[a][1]) {
                            // a round outline: the diameter is the size, its centre is no position
                            round[a] = true;
                            said.insert((a, key(c[dir] * sg)));
                            continue;
                        }
                        for w in [w0, w1] {
                            if !near(w, ext[a][0]) && !near(w, ext[a][1]) {
                                said.insert((a, key(w)));
                            }
                        }
                        add(dir, c[dir], c[1 - dir] - r, if vis { 0 } else { 2 });
                    }
                }
                "line" | "poly" => {
                    let n = d.p.len();
                    if n < 4 {
                        continue;
                    }
                    let (p, q) = ([d.p[0], d.p[1]], [d.p[n - 2], d.p[n - 1]]);
                    if d.t == "poly" {
                        // a circle edge seen side-on comes as a straight polyline; a curve is not measured
                        let (mut lo, mut hi) = ([f64::INFINITY; 2], [f64::NEG_INFINITY; 2]);
                        for c in d.p.chunks(2) {
                            for j in 0..2 {
                                lo[j] = lo[j].min(c[j]);
                                hi[j] = hi[j].max(c[j]);
                            }
                        }
                        let l = (hi[0] - lo[0]).hypot(hi[1] - lo[1]);
                        let rank = if vis { 1 } else { 2 };
                        if l > 1e-6 && hi[0] - lo[0] < 1e-4 * l {
                            add(0, (lo[0] + hi[0]) / 2.0, lo[1], rank);
                        } else if l > 1e-6 && hi[1] - lo[1] < 1e-4 * l {
                            add(1, (lo[1] + hi[1]) / 2.0, lo[0], rank);
                        }
                        continue;
                    }
                    let (dx, dy) = ((q[0] - p[0]).abs(), (q[1] - p[1]).abs());
                    let l = dx.hypot(dy);
                    if l < 1e-6 {
                        continue;
                    }
                    let rank = if vis { 1 } else { 2 };
                    if dx < 1e-4 * l {
                        add(0, (p[0] + q[0]) / 2.0, p[1].min(q[1]), rank);
                    } else if dy < 1e-4 * l {
                        add(1, (p[1] + q[1]) / 2.0, p[0].min(q[0]), rank);
                    } else if (dx - dy).abs() < 1e-3 * l {
                        // a 45° chamfer: its note gives the size, so one of its ends needs no position of its own
                        for z in [p, q] {
                            for dir in 0..2 {
                                let (a, sg) = ax[i][dir];
                                let w = z[dir] * sg;
                                if !near(w, ext[a][0]) && !near(w, ext[a][1]) {
                                    cham.push((i, a, key(w)));
                                }
                            }
                        }
                    } else if (dx.min(dy) / dx.max(dy) - 31f64.to_radians().tan()).abs() < 0.01 {
                        // the 118° point of a drilled hole: standard, the depth to the full diameter says it
                    } else {
                        for z in [p, q] {
                            add(0, z[0], z[1], rank);
                            add(1, z[1], z[0], rank);
                        }
                    }
                }
                _ => {}
            }
        }
    }
    // a chamfer end that is also the end of a straight edge in the same view is that edge's position: keep it
    for (i, a, k) in cham {
        if !cands.get(&(a, k)).is_some_and(|cs| cs.iter().any(|c| c.0 == i && c.4 == 1)) {
            said.insert((a, k));
        }
    }
    let mut out: Vec<[Vec<Tick>; 2]> = (0..3).map(|_| [vec![], vec![]]).collect();
    let mut fars = vec![];
    let pick = |cs: &[(usize, usize, f64, f64, u8)], best: (usize, usize)| -> Tick {
        let c = cs.iter().find(|c| (c.0, c.1) == best).unwrap();
        Tick { v: c.2, from: cs.iter().filter(|c| (c.0, c.1) == best).map(|c| c.3).fold(f64::INFINITY, f64::min), far: false, hole: c.4 == 0 && cs.iter().all(|c| c.4 != 1) }
    };
    for ((a, k), cs) in &cands {
        let w = *k as f64 / 1000.0;
        if near(w, ext[*a][0]) || said.contains(&(*a, *k)) || by_pitch.contains(&(*a, *k)) && !cs.iter().any(|c| c.4 == 1) {
            continue;
        }
        if near(w, ext[*a][1]) {
            if !round[*a] {
                fars.push((*a, cs.clone()));
            }
            continue;
        }
        let b = cs.iter().min_by_key(|c| (c.4, c.0)).unwrap();
        let mut t = pick(cs, (b.0, b.1));
        t.hole &= !anchors.contains(&(*a, *k));
        out[b.0][b.1].push(t);
    }
    // a view with more single holes than a band can carry readably lists them in a hole table instead (decisions/0029)
    let mut tabled = [false; 3];
    for (i, o) in out.iter_mut().enumerate() {
        if o.iter().any(|l| l.iter().filter(|t| t.hole).count() > HOLE_TABLE_FROM) {
            tabled[i] = true;
            o.iter_mut().for_each(|l| l.retain(|t| !t.hole));
        }
    }
    // the overall size goes on the band that already measures that axis, else on the first view that shows it
    for (_, cs) in fars {
        let best = cs.iter().max_by_key(|c| (out[c.0][c.1].len(), std::cmp::Reverse(c.0))).map(|c| (c.0, c.1)).unwrap();
        let mut t = pick(&cs, best);
        t.far = true;
        out[best.0][best.1].push(t);
    }
    (pack(views, &ax, out, per, dt), tabled)
}

/// Where each part of an assembly sits: the near side of every part along each world axis, once, from the near side of the
/// whole, and the overall size. Lengths along X and Y go on the top view, heights on the front view.
fn placements(views: &[View], parts: &[(DVec3, DVec3)], per: f64, dt: &str) -> Vec<Option<Ords>> {
    let ax: Vec<[(usize, f64); 2]> = views[..3].iter().map(|v| { let f = view_frame(v.name); [axis_of(f.x), axis_of(f.y)] }).collect();
    let (mut lo, mut hi) = (DVec3::splat(f64::INFINITY), DVec3::splat(f64::NEG_INFINITY));
    for (a, b) in parts {
        lo = lo.min(*a);
        hi = hi.max(*b);
    }
    let mut out: Vec<[Vec<Tick>; 2]> = (0..3).map(|_| [vec![], vec![]]).collect();
    for a in 0..3 {
        // the view and direction that carry this axis: the top view for X and Y, the front for heights
        let Some((i, dir)) = [1usize, 0, 2].iter().find_map(|&i| (0..2).find(|&d| ax[i][d].0 == a).map(|d| (i, d))) else { continue };
        let (sg, (b, so)) = (ax[i][dir].1, ax[i][1 - dir]);
        let mut seen = std::collections::HashSet::new();
        let mut ticks = vec![];
        for (p, q) in parts {
            let w = p[a];
            if (w - lo[a]).abs() < 0.002 || (w - hi[a]).abs() < 0.002 || !seen.insert(key(w)) {
                continue;
            }
            ticks.push(Tick { v: w * sg, from: (p[b] * so).min(q[b] * so), far: false, hole: false });
        }
        ticks.push(Tick { v: hi[a] * sg, from: (lo[b] * so).min(hi[b] * so), far: true, hole: false });
        out[i][dir] = ticks;
    }
    pack(views, &ax, out, per, dt)
}

fn pack(views: &[View], ax: &[[(usize, f64); 2]], out: Vec<[Vec<Tick>; 2]>, per: f64, dt: &str) -> Vec<Option<Ords>> {
    out.into_iter()
        .enumerate()
        .map(|(i, [xs, ys])| {
            if (xs.is_empty() && ys.is_empty()) || xs.len() > 40 || ys.len() > 40 {
                return None;
            }
            let v = &views[i];
            let x0 = if ax[i][0].1 > 0.0 { v.lo[0] } else { v.hi[0] };
            let y0 = if ax[i][1].1 > 0.0 { v.lo[1] } else { v.hi[1] };
            let wide = |l: &[Tick], o: f64| l.iter().map(|t| fmt_len(per, (t.v - o).abs()).chars().count() + if t.far { dt.chars().count() } else { 0 }).max().unwrap_or(0) as f64 * ORD_H * 0.6;
            Some(Ords { lx: wide(&xs, x0), ly: wide(&ys, y0), xs, ys, x0, y0, dt: dt.to_string() })
        })
        .collect()
}

/// Ordinate sizes (ISO 129-1): a 0 at the datum of each band, then every position; numbers too close together are moved apart
/// with a jog in the extension line.
fn ordinate(sh: &mut Sheet, v: &View, o: &Ords, x: f64, y: f64, s: f64) {
    let sx = |u: f64| x + (u - v.lo[0]) * s;
    let sy = |u: f64| y + (v.hi[1] - u) * s;
    let bottom = sy(v.lo[1]);
    let (band_y, band_x) = (bottom + ORD_OFF, x - ORD_OFF);
    let text = |sh: &Sheet, t: &Tick, o0: f64| if t.far { format!("{}{}", sh.len((t.v - o0).abs()), o.dt) } else { sh.len((t.v - o0).abs()) };
    if !o.xs.is_empty() {
        let mut l: Vec<(f64, f64, String)> = vec![(sx(o.x0), bottom + 1.0, "0".into())];
        l.extend(o.xs.iter().map(|t| (sx(t.v), sy(t.from) + 1.0, text(sh, t, o.x0))));
        l.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut last = f64::NEG_INFINITY;
        for (p, start, t) in l {
            let tx = p.max(last + ORD_STEP);
            last = tx;
            sh.items.push(Item::Path("dim", vec![[p, start], [p, band_y - 3.0], [tx, band_y - 1.0]], false));
            sh.items.push(Item::Text([tx + 1.1, band_y], ORD_H, t, "end", -90.0));
        }
    }
    if !o.ys.is_empty() {
        let mut l: Vec<(f64, f64, String)> = vec![(sy(o.y0), x - 1.0, "0".into())];
        l.extend(o.ys.iter().map(|t| (sy(t.v), sx(t.from) - 1.0, text(sh, t, o.y0))));
        l.sort_by(|a, b| b.0.total_cmp(&a.0));
        let mut last = f64::INFINITY;
        for (p, start, t) in l {
            let ty = p.min(last - ORD_STEP);
            last = ty;
            sh.items.push(Item::Path("dim", vec![[start, p], [band_x + 3.0, p], [band_x + 1.0, ty]], false));
            sh.items.push(Item::Text([band_x, ty + 1.1], ORD_H, t, "end", 0.0));
        }
    }
}

/// A note on a leader above its view: where the leader ends (view coordinates) and how far out from there, and the text.
struct Note {
    at: [f64; 2],
    r: f64,
    text: String,
}

/// The notes of a view: "4x ⌀5.5" or "4x M8" for groups of equal visible circles, and on a part radii of fillets ("4x R5")
/// and 45° chamfers ("4x 1×45°").
fn notes_of(v: &View, pats: &[Pat], per: f64, fit: &str, threads: &[ThreadNote], part: bool) -> Vec<Note> {
    use std::collections::BTreeMap;
    let mut out = vec![];
    // groups by size: points to pick the leader from, and centres so a circle split in pieces counts once
    let group = |out: &mut Vec<Note>, g: BTreeMap<i64, Vec<([f64; 2], [f64; 2])>>, n: usize, r_of: &dyn Fn(f64) -> f64, txt: &dyn Fn(f64) -> String| {
        for (k, mut c) in g.into_iter().rev().take(n) {
            let d = k as f64 / 1000.0;
            c.sort_by(|a, b| (b.0[0] + b.0[1]).total_cmp(&(a.0[0] + a.0[1])));
            let t = txt(d);
            out.push(Note { at: c[0].0, r: r_of(d), text: if c.len() > 1 { format!("{}x {t}", c.len()) } else { t } });
        }
    };
    let push = |g: &mut BTreeMap<i64, Vec<([f64; 2], [f64; 2])>>, k: i64, at: [f64; 2], c: [f64; 2]| {
        let e = g.entry(k).or_default();
        if !e.iter().any(|q| (q.1[0] - c[0]).hypot(q.1[1] - c[1]) < 0.01) {
            e.push((at, c));
        }
    };
    let mut holes = BTreeMap::new();
    // a part's hidden circles too: a spigot or a hole seen from the other side has its size only there
    for d in v.prims.iter().filter(|d| d.t == "circle" && (d.k == "visible" || part && d.k == "hidden")) {
        push(&mut holes, (d.p[2] * 2000.0).round() as i64, [d.p[0], d.p[1]], [d.p[0], d.p[1]]);
    }
    group(&mut out, holes, 6, &|d| d / 2.0, &|d| {
        let thread = threads.iter().find(|n| (n.0 - d).abs() < 0.005).map(|n| n.1.clone());
        let t = match thread {
            Some(t) => t,
            None if !fit.is_empty() => format!("\u{2300}{} {fit}", fmt_len(per, d)),
            None => format!("\u{2300}{}", fmt_len(per, d)),
        };
        // equally spaced on a circle: ISO 129-1 says EQS
        if pats.iter().any(|p| matches!(p, Pat::Circ { d: pd, .. } if (pd - d).abs() < 0.001)) { format!("{t} EQS") } else { t }
    });
    // the diameter of each circle of holes, on a leader to that circle
    for p in pats {
        if let Pat::Circ { c, r, .. } = p {
            let a = std::f64::consts::FRAC_PI_4;
            out.push(Note { at: [c[0] + r * a.cos(), c[1] + r * a.sin()], r: 0.0, text: format!("\u{2300}{}", fmt_len(per, 2.0 * r)) });
        }
    }
    if !part {
        return out;
    }
    let (mut radii, mut chamfers) = (BTreeMap::new(), BTreeMap::new());
    for d in v.prims.iter().filter(|d| d.k == "visible") {
        if d.t == "arc" && (d.p[4] - d.p[3]).abs() < std::f64::consts::PI - 0.01 {
            let m = (d.p[3] + d.p[4]) / 2.0;
            push(&mut radii, (d.p[2] * 1000.0).round() as i64, [d.p[0] + d.p[2] * m.cos(), d.p[1] + d.p[2] * m.sin()], [d.p[0], d.p[1]]);
        } else if d.t == "line" {
            let (dx, dy) = ((d.p[2] - d.p[0]).abs(), (d.p[3] - d.p[1]).abs());
            let l = dx.hypot(dy);
            if l > 1e-6 && dx > 1e-4 * l && dy > 1e-4 * l && (dx - dy).abs() < 1e-3 * l {
                let mid = [(d.p[0] + d.p[2]) / 2.0, (d.p[1] + d.p[3]) / 2.0];
                push(&mut chamfers, (dx * 1000.0).round() as i64, mid, mid);
            }
        }
    }
    group(&mut out, radii, 3, &|_| 0.0, &|r| format!("R{}", fmt_len(per, r)));
    group(&mut out, chamfers, 2, &|_| 0.0, &|c| format!("{}\u{d7}45\u{b0}", fmt_len(per, c)));
    out
}

/// Fillets and 45° chamfers of the part as the model has them: the radius of each partial cylinder face, and how many plane
/// or cone faces lie at 45°. A view shows a chamfer of a turned part as two lines and the same fillet in two views.
fn model_rounds(shapes: &[Shape]) -> (Vec<f64>, usize) {
    let (mut radii, mut chamfers) = (vec![], 0);
    let h = std::f64::consts::FRAC_1_SQRT_2;
    for sp in shapes {
        let topo = sp.topo();
        for fc in &topo.faces {
            match fc.kind.as_str() {
                "cylinder" => {
                    let (Some(ax), Some(o), Some(r)) = (fc.axis, fc.origin, fc.radius) else { continue };
                    let ax = ax.normalize();
                    let (mut t0, mut t1) = (f64::INFINITY, f64::NEG_INFINITY);
                    for e in fc.edges.iter().filter_map(|i| topo.edges.get(*i)) {
                        for p in [e.start, e.end, e.mid] {
                            t0 = t0.min((p - o).dot(ax));
                            t1 = t1.max((p - o).dot(ax));
                        }
                    }
                    // less than half way round: a fillet, not a hole or a boss
                    if t1 - t0 > 1e-6 && r > 0.0 && fc.area / (r * (t1 - t0)) < std::f64::consts::PI - 0.01 {
                        radii.push(r);
                    }
                }
                "cone" => {
                    if let Some(ax) = fc.axis {
                        if (fc.normal.normalize().dot(ax.normalize()).abs() - h).abs() < 0.01 {
                            chamfers += 1;
                        }
                    }
                }
                "plane" => {
                    let mut n = fc.normal.normalize().abs().to_array();
                    n.sort_by(|a, b| a.total_cmp(b));
                    if n[0] < 0.01 && (n[1] - h).abs() < 0.01 && (n[2] - h).abs() < 0.01 {
                        chamfers += 1;
                    }
                }
                _ => {}
            }
        }
    }
    (radii, chamfers)
}

/// A radius or chamfer note stands on one view only, the one that shows most of them, and counts the faces of the model rather
/// than the lines of that view: "4x 1×45°" once, not "2x" in front, "2x" at the side and "4x" on top.
fn once_on_sheet(notes: &mut [Vec<Note>], shapes: &[Shape], per: f64) {
    let base = |t: &str| -> (usize, String) {
        match t.split_once("x ") {
            Some((n, b)) if n.chars().all(|c| c.is_ascii_digit()) && !n.is_empty() => (n.parse().unwrap_or(1), b.to_string()),
            _ => (1, t.to_string()),
        }
    };
    let is_r = |b: &str| b.strip_prefix('R').is_some_and(|r| !r.is_empty() && r.chars().all(|c| c.is_ascii_digit() || c == '.' || c == ','));
    let is_ch = |b: &str| b.ends_with("\u{d7}45\u{b0}");
    let (radii, chamfers) = model_rounds(shapes);
    let mut sizes: Vec<String> = vec![];
    for n in notes.iter().flatten() {
        let b = base(&n.text).1;
        if (is_r(&b) || is_ch(&b)) && !sizes.contains(&b) {
            sizes.push(b);
        }
    }
    let one_chamfer = sizes.iter().filter(|b| is_ch(b)).count() == 1;
    for b in sizes {
        // where it stands, and how many that view shows
        let mut at: Vec<(usize, usize, usize)> = vec![];
        for (k, ns) in notes.iter().enumerate() {
            for (i, n) in ns.iter().enumerate() {
                let (c, nb) = base(&n.text);
                if nb == b {
                    at.push((k, i, c));
                }
            }
        }
        let shown = at.iter().map(|a| a.2).max().unwrap_or(1);
        let model = if is_r(&b) { radii.iter().filter(|r| format!("R{}", fmt_len(per, **r)) == b).count() } else if one_chamfer { chamfers } else { 0 };
        let count = if model > 0 { model } else { shown };
        let keep = at.iter().max_by(|x, y| x.2.cmp(&y.2).then(y.0.cmp(&x.0))).map(|a| (a.0, a.1));
        for (k, i, _) in at.iter().rev() {
            if Some((*k, *i)) == keep {
                notes[*k][*i].text = if count > 1 { format!("{count}x {b}") } else { b.clone() };
            } else {
                notes[*k].remove(*i);
            }
        }
    }
}

/// A pattern of equal holes on a view, placed by its first hole and its pitch instead of a position per hole (decisions/0029).
#[derive(Clone)]
enum Pat {
    /// equally spaced along a view direction: the positions in order, the lowest edge of the holes across it
    Lin { dir: usize, vals: Vec<f64>, from: f64, d: f64 },
    /// equally spaced on a circle: its centre and radius, the hole diameter, the hole centres
    Circ { c: [f64; 2], r: f64, d: f64, holes: Vec<[f64; 2]> },
}

/// Patterns among the visible holes of a view: three or more equal holes equally spaced on a circle, or on a full grid whose
/// rows or columns are equally spaced. At most two rows per direction: that is the room between a view and its band.
fn patterns(v: &View) -> Vec<Pat> {
    use std::collections::BTreeMap;
    let mut g: BTreeMap<i64, Vec<[f64; 3]>> = BTreeMap::new();
    for d in v.prims.iter().filter(|d| d.t == "circle" && d.k == "visible") {
        let e = g.entry((d.p[2] * 2000.0).round() as i64).or_default();
        if !e.iter().any(|q| (q[0] - d.p[0]).hypot(q[1] - d.p[1]) < 0.01) {
            e.push([d.p[0], d.p[1], d.p[2]]);
        }
    }
    let (mut out, mut lins) = (vec![], vec![]);
    for (k, cs) in g.into_iter().rev() {
        let n = cs.len();
        if n < 3 {
            continue;
        }
        let c = [cs.iter().map(|q| q[0]).sum::<f64>() / n as f64, cs.iter().map(|q| q[1]).sum::<f64>() / n as f64];
        let r = (cs[0][0] - c[0]).hypot(cs[0][1] - c[1]);
        if r > 1e-3 && cs.iter().all(|q| ((q[0] - c[0]).hypot(q[1] - c[1]) - r).abs() < 0.002) {
            let mut an: Vec<f64> = cs.iter().map(|q| (q[1] - c[1]).atan2(q[0] - c[0])).collect();
            an.sort_by(f64::total_cmp);
            let step = std::f64::consts::TAU / n as f64;
            if (0..n).all(|j| ((if j + 1 < n { an[j + 1] } else { an[0] + std::f64::consts::TAU }) - an[j] - step).abs() < 1e-3) {
                out.push(Pat::Circ { c, r, d: k as f64 / 1000.0, holes: cs.iter().map(|q| [q[0], q[1]]).collect() });
                continue;
            }
        }
        let uniq = |dir: usize| {
            let mut u: Vec<f64> = cs.iter().map(|q| q[dir]).collect();
            u.sort_by(f64::total_cmp);
            u.dedup_by(|a, b| (*a - *b).abs() < 0.002);
            u
        };
        let u = [uniq(0), uniq(1)];
        if u[0].len() * u[1].len() != n {
            continue;
        }
        for dir in 0..2 {
            let l = &u[dir];
            let p = if l.len() >= 3 { l[1] - l[0] } else { 0.0 };
            if p > 1e-3 && l.windows(2).all(|w| (w[1] - w[0] - p).abs() < 0.002) {
                lins.push(Pat::Lin { dir, vals: l.clone(), from: cs.iter().map(|q| q[1 - dir] - q[2]).fold(f64::INFINITY, f64::min), d: k as f64 / 1000.0 });
            }
        }
    }
    for dir in 0..2 {
        out.extend(lins.iter().filter(|p| matches!(p, Pat::Lin { dir: d, .. } if *d == dir)).take(2).cloned());
    }
    out
}

/// The pitch of each row of holes as "4×25 (=100)" from the first hole to the last, between the view and its band of
/// ordinates; a chain line through the centres of each circle of holes.
fn pattern_dims(sh: &mut Sheet, v: &View, pats: &[Pat], x: f64, y: f64, s: f64) {
    let sx = |u: f64| x + (u - v.lo[0]) * s;
    let sy = |u: f64| y + (v.hi[1] - u) * s;
    let mut row = [0usize; 2];
    for p in pats {
        match p {
            Pat::Circ { c, r, .. } => sh.items.push(Item::Circle("center", [sx(c[0]), sy(c[1])], r * s)),
            Pat::Lin { dir, vals, from, .. } => {
                let (a, b) = (vals[0], vals[vals.len() - 1]);
                let k = vals.len() - 1;
                let t = format!("{k}\u{d7}{} (={})", sh.len((b - a) / k as f64), sh.len(b - a));
                let off = 6.0 + 4.5 * row[*dir] as f64;
                row[*dir] += 1;
                if *dir == 0 {
                    let (pa, pb, start, d) = (sx(a), sx(b), sy(*from) + 1.0, sy(v.lo[1]) + off);
                    for q in [pa, pb] {
                        sh.items.push(Item::Path("dim", vec![[q, start], [q, d + 1.5]], false));
                    }
                    sh.items.push(Item::Path("dim", vec![[pa, d], [pb, d]], false));
                    sh.items.push(Item::Arrow([pa, d], [-1.0, 0.0]));
                    sh.items.push(Item::Arrow([pb, d], [1.0, 0.0]));
                    sh.items.push(Item::Text([(pa + pb) / 2.0, d - 1.0], 3.0, t, "middle", 0.0));
                } else {
                    let (pa, pb, start, d) = (sy(a), sy(b), sx(*from) - 1.0, x - off);
                    for q in [pa, pb] {
                        sh.items.push(Item::Path("dim", vec![[start, q], [d - 1.5, q]], false));
                    }
                    sh.items.push(Item::Path("dim", vec![[d, pa], [d, pb]], false));
                    sh.items.push(Item::Arrow([d, pa], [0.0, 1.0]));
                    sh.items.push(Item::Arrow([d, pb], [0.0, -1.0]));
                    sh.items.push(Item::Text([d - 1.0, (pa + pb) / 2.0], 3.0, t, "middle", -90.0));
                }
            }
        }
    }
}

/// More single hole positions than this on one band of a view, and that view's holes go in a hole table.
const HOLE_TABLE_FROM: usize = 20;
/// Height of a row of the hole table.
const HOLE_ROW: f64 = 5.0;

/// A hole in the hole table: its label on the view, where it is (view coordinates) and the cells of its row.
struct HoleRow {
    view: usize,
    label: String,
    c: [f64; 2],
    r: f64,
    /// position along world X, Y and Z from the datum of each, "-" along the hole
    at: [String; 3],
    size: String,
}

/// The single holes of the views whose holes go in a table: labelled by size (A for the largest, then B…) and numbered in
/// reading order, positions from the same datums as the ordinates. Holes of a pattern stay with their pitch.
fn hole_rows(views: &[View], pats: &[Vec<Pat>], tabled: &[bool; 3], per: f64, fit: &str, threads: &[ThreadNote]) -> Vec<HoleRow> {
    use std::collections::BTreeMap;
    let mut out = vec![];
    let mut letters: BTreeMap<std::cmp::Reverse<i64>, Vec<(usize, [f64; 3])>> = BTreeMap::new();
    for i in (0..3).filter(|i| tabled[*i]) {
        let in_pat = |d: f64| pats[i].iter().any(|p| match p { Pat::Lin { d: pd, .. } | Pat::Circ { d: pd, .. } => (pd - d).abs() < 0.001 });
        for d in views[i].prims.iter().filter(|d| d.t == "circle" && d.k == "visible" && !in_pat(d.p[2] * 2.0)) {
            let e = letters.entry(std::cmp::Reverse((d.p[2] * 2000.0).round() as i64)).or_default();
            if !e.iter().any(|q| q.0 == i && (q.1[0] - d.p[0]).hypot(q.1[1] - d.p[1]) < 0.01) {
                e.push((i, [d.p[0], d.p[1], d.p[2]]));
            }
        }
    }
    for (n, (std::cmp::Reverse(k), mut hs)) in letters.into_iter().enumerate() {
        let d = k as f64 / 1000.0;
        let size = match threads.iter().find(|t| (t.0 - d).abs() < 0.005) {
            Some(t) => t.1.clone(),
            None if !fit.is_empty() => format!("\u{2300}{} {fit}", fmt_len(per, d)),
            None => format!("\u{2300}{}", fmt_len(per, d)),
        };
        hs.sort_by(|a, b| a.0.cmp(&b.0).then(b.1[1].total_cmp(&a.1[1])).then(a.1[0].total_cmp(&b.1[0])));
        let letter = if n < 26 { char::from(b'A' + n as u8).to_string() } else { format!("Z{}", n - 25) };
        for (j, (i, h)) in hs.into_iter().enumerate() {
            let v = &views[i];
            let f = view_frame(v.name);
            let mut at = [String::from("-"), String::from("-"), String::from("-")];
            for (dir, axis) in [f.x, f.y].into_iter().enumerate() {
                let (a, sg) = axis_of(axis);
                let datum = if sg > 0.0 { v.lo[dir] } else { v.hi[dir] };
                at[a] = fmt_len(per, (h[dir] - datum).abs());
            }
            out.push(HoleRow { view: i, label: format!("{letter}{}", j + 1), c: [h[0], h[1]], r: h[2], at, size: size.clone() });
        }
    }
    out
}

/// The hole table above the title block, and above the parts list when there is one.
fn hole_table(sh: &mut Sheet, holes: &[HoleRow], lift: f64) {
    if holes.is_empty() {
        return;
    }
    // only the axes some hole has a position along
    let axes: Vec<usize> = (0..3).filter(|a| holes.iter().any(|h| h.at[*a] != "-")).collect();
    let (w, bottom) = (sh.w - 7.2, sh.h - 7.2 - 36.0 - lift - 4.0);
    let mut cols: Vec<(String, f64)> = vec![("".into(), 12.0)];
    cols.extend(axes.iter().map(|a| (["X", "Y", "Z"][*a].to_string(), 20.0)));
    cols.push(("\u{2300}".into(), 24.0));
    let width: f64 = cols.iter().map(|c| c.1).sum();
    let x = w - width;
    let top = bottom - HOLE_ROW * (holes.len() + 1) as f64;
    sh.items.push(Item::Path("frame", vec![[x, top], [w, top], [w, bottom], [x, bottom]], true));
    let mut cx = x;
    for (j, c) in cols.iter().enumerate() {
        if j > 0 {
            sh.items.push(Item::Path("dim", vec![[cx, top], [cx, bottom]], false));
        }
        cx += c.1;
    }
    for i in 0..=holes.len() {
        let yb = top + HOLE_ROW * (i + 1) as f64;
        if i < holes.len() {
            sh.items.push(Item::Path(if i == 0 { "frame" } else { "dim" }, vec![[x, yb], [w, yb]], false));
        }
        let cells: Vec<String> = if i == 0 {
            cols.iter().map(|c| c.0.clone()).collect()
        } else {
            let h = &holes[i - 1];
            std::iter::once(h.label.clone()).chain(axes.iter().map(|a| h.at[*a].clone())).chain(std::iter::once(h.size.clone())).collect()
        };
        let mut cx = x;
        for (c, t) in cols.iter().zip(cells) {
            sh.items.push(Item::Text([cx + c.1 / 2.0, yb - HOLE_ROW / 2.0 + 1.0], 2.8, t, "middle", 0.0));
            cx += c.1;
        }
    }
}

/// Room the notes of a view take above it, in sheet mm.
fn notes_h(n: &[Note]) -> f64 {
    if n.is_empty() { 0.0 } else { n.len() as f64 * NOTE_ROW + 1.0 }
}

/// Centre marks on the visible circles of a view.
fn marks(sh: &mut Sheet, v: &View, x: f64, y: f64, s: f64) {
    let mut seen: Vec<[f64; 3]> = vec![];
    for d in v.prims.iter().filter(|d| d.t == "circle" && d.k == "visible") {
        let c = [x + (d.p[0] - v.lo[0]) * s, y + (v.hi[1] - d.p[1]) * s, d.p[2] * s];
        if seen.iter().any(|q| (q[0] - c[0]).hypot(q[1] - c[1]) < 0.05 && (q[2] - c[2]).abs() < 0.05) {
            continue;
        }
        seen.push(c);
        let m = c[2] + 1.5;
        sh.items.push(Item::Path("center", vec![[c[0] - m, c[1]], [c[0] + m, c[1]]], false));
        sh.items.push(Item::Path("center", vec![[c[0], c[1] - m], [c[0], c[1] + m]], false));
    }
}

/// The thin three-quarter circle of a thread's root on each visible threaded circle of a view (ISO 6410-1), open at the
/// top right.
fn thread_roots(sh: &mut Sheet, v: &View, x: f64, y: f64, s: f64, threads: &[ThreadNote]) {
    let mut seen: Vec<[f64; 2]> = vec![];
    for d in v.prims.iter().filter(|d| d.t == "circle" && d.k == "visible") {
        let Some(rd) = threads.iter().find(|n| (n.0 - 2.0 * d.p[2]).abs() < 0.005).and_then(|n| n.2) else { continue };
        let q = [x + (d.p[0] - v.lo[0]) * s, y + (v.hi[1] - d.p[1]) * s];
        if seen.iter().any(|c| (c[0] - q[0]).hypot(c[1] - q[1]) < 0.05) {
            continue;
        }
        seen.push(q);
        let rr = rd / 2.0 * s;
        let pts: Vec<[f64; 2]> = (0..=36).map(|i| (90.0 + 270.0 * i as f64 / 36.0f64).to_radians()).map(|a| [q[0] + rr * a.cos(), q[1] - rr * a.sin()]).collect();
        sh.items.push(Item::Path("dim", pts, false));
    }
}

/// The notes of a view on leaders, stacked above its top right corner.
fn leaders(sh: &mut Sheet, v: &View, x: f64, y: f64, s: f64, notes: &[Note]) {
    let right = x + (v.hi[0] - v.lo[0]) * s;
    // the lowest point gets the lowest row: leaders fan out without crossing
    let mut order: Vec<&Note> = notes.iter().collect();
    let tip = |n: &Note| n.at[1] + n.r * 0.7;
    order.sort_by(|a, b| tip(a).total_cmp(&tip(b)).then(b.at[0].total_cmp(&a.at[0])));
    for (i, n) in order.into_iter().enumerate() {
        let q = [x + (n.at[0] - v.lo[0]) * s, y + (v.hi[1] - n.at[1]) * s];
        let r = n.r * s;
        let ey = y - 3.0 - NOTE_ROW * i as f64;
        // to the right of its point, but not across a wide view
        let ex = (q[0] + 6.0).max(right - 14.0).min(q[0] + 40.0);
        let (dx, dy) = (ex - q[0], ey - q[1]);
        let l = dx.hypot(dy).max(1e-9);
        let tip = [q[0] + dx / l * r, q[1] + dy / l * r];
        let w = n.text.chars().count() as f64 * 1.8 + 2.0;
        sh.items.push(Item::Path("dim", vec![tip, [ex, ey], [ex + w, ey]], false));
        sh.items.push(Item::Arrow(tip, [-dx / l, -dy / l]));
        sh.items.push(Item::Text([ex + 1.0, ey - 0.9], 3.0, n.text.clone(), "start", 0.0));
    }
}

/// Height of a row of the parts list on the sheet.
const TAB_ROW: f64 = 6.0;
/// Free space kept around the isometric view when it carries balloons.
const RING: f64 = 17.0;
/// Radius of a balloon.
const BALLOON_R: f64 = 4.5;

/// One balloon asked for: the component, the view (0 front, 1 top, 2 side, 3 iso; None: the isometric view when it
/// is drawn, else the front), and where its leader starts, when given.
pub struct Want {
    comp: String,
    view: Option<usize>,
    at: Option<DVec3>,
}

/// Reads `balloons`: true or "auto" for one balloon per part, or a list [{component, view, at}].
fn balloon_requests(snap: &Snap, opts: &Value, rows: &[crate::export::BomRow]) -> R<Vec<Want>> {
    let names = || rows.iter().map(|r| snap.view.comps[&r.comp].name.clone()).collect::<Vec<_>>().join(", ");
    match &opts["balloons"] {
        Value::Null | Value::Bool(false) => Ok(vec![]),
        Value::Bool(true) => Ok(rows.iter().map(|r| Want { comp: r.comp.clone(), view: None, at: None }).collect()),
        Value::String(s) if s == "auto" => Ok(rows.iter().map(|r| Want { comp: r.comp.clone(), view: None, at: None }).collect()),
        Value::Array(l) => {
            let mut out: Vec<Want> = vec![];
            for b in l {
                let n = b["component"].as_str().ok_or_else(|| format!("each balloon needs 'component': one of {}", names()))?;
                let r = rows
                    .iter()
                    .find(|r| r.comp == n || snap.view.comps[&r.comp].name.eq_ignore_ascii_case(n))
                    .ok_or_else(|| format!("'{n}' is not a part on this drawing: {}", names()))?;
                let view = match b["view"].as_str() {
                    None => None,
                    Some("iso") => Some(3),
                    Some(_) => Some(view_index(b, true).or_else(|_| view_index(b, false)).map_err(|_| format!("there is no '{}' view for balloons: front, top, side or iso", b["view"].as_str().unwrap_or("")))?),
                };
                let at = match &b["at"] {
                    Value::Null => None,
                    v => Some(crate::geo::vec3(v).ok_or("a balloon's 'at' is a point [x,y,z] on the part")?),
                };
                out.push(Want { comp: r.comp.clone(), view, at });
            }
            Ok(out)
        }
        _ => Err("'balloons' is true, \"auto\" or a list [{component, view, at}]".into()),
    }
}

/// A point of a part that the viewer sees, in the coordinates of the view: rays along the view direction over a
/// grid on the part's outline, the hit nearest the middle of the part wins. None when other parts hide it.
fn seen_point(shapes: &[Shape], comps: &[String], comp: &str, f: &Frame) -> Option<[f64; 2]> {
    struct Box2 {
        lo: [f64; 2],
        hi: [f64; 2],
        mid: [f64; 2],
        near: f64,
    }
    let boxes: Vec<Box2> = shapes
        .iter()
        .map(|s| {
            let p = s.props();
            let (mut lo, mut hi, mut near) = ([f64::INFINITY; 2], [f64::NEG_INFINITY; 2], f64::NEG_INFINITY);
            for i in 0..8 {
                let c = DVec3::new(if i & 1 == 0 { p.min.x } else { p.max.x }, if i & 2 == 0 { p.min.y } else { p.max.y }, if i & 4 == 0 { p.min.z } else { p.max.z });
                let q = to2(f, c);
                lo = [lo[0].min(q[0]), lo[1].min(q[1])];
                hi = [hi[0].max(q[0]), hi[1].max(q[1])];
                near = near.max(c.dot(f.z));
            }
            Box2 { lo, hi, mid: to2(f, p.com), near }
        })
        .collect();
    let front = boxes.iter().map(|b| b.near).fold(f64::NEG_INFINITY, f64::max) + 10.0;
    let mut best: Option<(f64, [f64; 2])> = None;
    for (_, b) in boxes.iter().enumerate().filter(|(i, _)| comps[*i] == comp) {
        let n = 9;
        // which grid points show the part: a dot whose neighbours show it too is inside it, not on the edge of another part
        let mut shows = vec![vec![None; n]; n];
        for a in 0..n {
            for c in 0..n {
                let u = b.lo[0] + (b.hi[0] - b.lo[0]) * (0.1 + 0.8 * a as f64 / (n - 1) as f64);
                let v = b.lo[1] + (b.hi[1] - b.lo[1]) * (0.1 + 0.8 * c as f64 / (n - 1) as f64);
                let o = f.x * u + f.y * v + f.z * front;
                let mut hit: Option<(f64, usize)> = None;
                for (j, bj) in boxes.iter().enumerate() {
                    if u < bj.lo[0] || u > bj.hi[0] || v < bj.lo[1] || v > bj.hi[1] {
                        continue;
                    }
                    if let Some((d, ..)) = shapes[j].ray(o, -f.z) {
                        if hit.is_none_or(|h| d < h.0) {
                            hit = Some((d, j));
                        }
                    }
                }
                if let Some((_, j)) = hit.filter(|h| comps[h.1] == comp) {
                    shows[a][c] = Some(((u - boxes[j].mid[0]).hypot(v - boxes[j].mid[1]), [u, v]));
                }
            }
        }
        let inside = |a: usize, c: usize| a > 0 && c > 0 && a + 1 < n && c + 1 < n && [(a - 1, c), (a + 1, c), (a, c - 1), (a, c + 1)].iter().all(|q| shows[q.0][q.1].is_some());
        for pass in [true, false] {
            for a in 0..n {
                for c in 0..n {
                    if let Some((k, q)) = shows[a][c].filter(|_| !pass || inside(a, c)) {
                        if best.is_none_or(|x| k < x.0) {
                            best = Some((k, q));
                        }
                    }
                }
            }
            if best.is_some() {
                break;
            }
        }
        if best.is_some() {
            // the first placed piece that shows is enough
            break;
        }
    }
    best.map(|b| b.1)
}

/// Item numbers in circles around a view, each with a leader to a dot on its part. The balloons stand on an
/// ellipse around the view, in the order of the angles of their dots seen from the middle of the view, pushed
/// apart until they no longer touch: leaders in the same order do not cross.
#[allow(clippy::too_many_arguments)]
fn balloons(sh: &mut Sheet, wants: &[Want], rows: &[crate::export::BomRow], snap: &Snap, shapes: &[Shape], comps: &[String], views: &[View], at: &[(usize, f64, f64, f64)]) -> R<()> {
    let default = if at.iter().any(|a| a.0 == 3) { 3 } else { 0 };
    let names = ["front", "top", "side", "iso"];
    for k in 0..4 {
        let mine: Vec<&Want> = wants.iter().filter(|w| w.view.unwrap_or(default) == k).collect();
        if mine.is_empty() {
            continue;
        }
        let Some(&(_, x, y, s)) = at.iter().find(|a| a.0 == k) else {
            return Err("the isometric view is not on this sheet (a section or detail view takes its place, or there is no room): put the balloons on view front, top or side".into());
        };
        let v = &views[k];
        let f = view_frame(v.name);
        let t = |p: [f64; 2]| [x + (p[0] - v.lo[0]) * s, y + (v.hi[1] - p[1]) * s];
        let mut dots: Vec<(f64, [f64; 2], usize, &str)> = vec![];
        let c = [x + (v.hi[0] - v.lo[0]) * s / 2.0, y + (v.hi[1] - v.lo[1]) * s / 2.0];
        for w in mine {
            let row = rows.iter().find(|r| r.comp == w.comp).expect("checked");
            if dots.iter().any(|d| d.2 == row.item) {
                continue;
            }
            let p = match w.at {
                Some(p) => Some(to2(&f, p)),
                None => seen_point(shapes, comps, &w.comp, &f),
            };
            let name = &snap.view.comps[&w.comp].name;
            let Some(p) = p else {
                sh.notes.push(format!("{name} (item {}) is hidden by other parts in the {} view: give its balloon another view or 'at'", row.item, names[k]));
                continue;
            };
            let q = t(p);
            let a = (q[1] - c[1]).atan2(q[0] - c[0]);
            dots.push((a, q, row.item, &w.comp));
        }
        dots.sort_by(|a, b| a.0.total_cmp(&b.0));
        let off = if k == 3 { 11.5 } else { 16.0 };
        let (ea, eb) = ((v.hi[0] - v.lo[0]) * s / 2.0 + off, (v.hi[1] - v.lo[1]) * s / 2.0 + off);
        let n = dots.len();
        let gap = ((2.0 * BALLOON_R + 2.0) / ea.min(eb)).min(std::f64::consts::TAU / n.max(1) as f64);
        let mut ang: Vec<f64> = dots.iter().map(|d| d.0).collect();
        for _ in 0..200 {
            let mut moved = false;
            for i in 0..n {
                if n < 2 {
                    break;
                }
                let j = (i + 1) % n;
                let mut d = ang[j] - ang[i];
                if j == 0 {
                    d += std::f64::consts::TAU;
                }
                if d < gap - 1e-9 {
                    let e = (gap - d) / 2.0;
                    ang[i] -= e;
                    ang[j] += e;
                    moved = true;
                }
            }
            if !moved {
                break;
            }
        }
        let (lo, hi) = (7.2 + BALLOON_R + 1.0, [sh.w - 7.2 - BALLOON_R - 1.0, sh.h - 7.2 - BALLOON_R - 1.0]);
        for (i, (_, q, item, comp)) in dots.iter().enumerate() {
            let b = [(c[0] + ea * ang[i].cos()).clamp(lo, hi[0]), (c[1] + eb * ang[i].sin()).clamp(lo, hi[1])];
            let (dx, dy) = (b[0] - q[0], b[1] - q[1]);
            let l = dx.hypot(dy).max(1e-9);
            sh.items.push(Item::Path("balloon", vec![*q, [b[0] - dx / l * BALLOON_R, b[1] - dy / l * BALLOON_R]], false));
            sh.items.push(Item::Dot("balloon", *q, 0.5));
            sh.items.push(Item::Balloon(b, BALLOON_R, *item));
            sh.balloons.push(serde_json::json!({"item": item, "component": comp, "name": snap.view.comps[*comp].name, "view": names[k]}));
        }
    }
    sh.balloons.sort_by_key(|b| b["item"].as_u64());
    Ok(())
}

/// Axes of turned faces seen from the side: a long dash dot line along each cylinder or cone, 2.5 mm past its ends.
/// Faces that go less than half way round (fillets) get none; one line where several faces share an axis.
fn axes(sh: &mut Sheet, shapes: &[Shape], v: &View, x: f64, y: f64, s: f64) {
    let f = view_frame(v.name);
    let mut lines: Vec<([f64; 2], [f64; 2])> = vec![];
    for sp in shapes {
        let topo = sp.topo();
        for fc in topo.faces.iter().filter(|fc| fc.kind == "cylinder" || fc.kind == "cone") {
            let (Some(ax), Some(o)) = (fc.axis, fc.origin) else { continue };
            let ax = ax.normalize();
            if ax.dot(f.z).abs() > 0.02 {
                continue;
            }
            let (mut t0, mut t1) = (f64::INFINITY, f64::NEG_INFINITY);
            let mut radii = vec![];
            for e in fc.edges.iter().filter_map(|i| topo.edges.get(*i)) {
                for p in [Some(e.start), Some(e.end), Some(e.mid), e.origin.filter(|_| e.kind == "circle")].into_iter().flatten() {
                    let t = (p - o).dot(ax);
                    t0 = t0.min(t);
                    t1 = t1.max(t);
                }
                if e.kind == "circle" {
                    radii.extend(e.radius);
                }
            }
            let len = t1 - t0;
            if !(len > 1e-6) {
                continue;
            }
            // how far round the face goes, from its area
            let r = if radii.is_empty() { fc.radius.unwrap_or(0.0) } else { radii.iter().sum::<f64>() / radii.len() as f64 };
            let dr = if radii.len() >= 2 { radii.iter().cloned().fold(f64::NEG_INFINITY, f64::max) - radii.iter().cloned().fold(f64::INFINITY, f64::min) } else { 0.0 };
            if r <= 0.0 || fc.area / (r * len.hypot(dr)) < 3.0 {
                continue;
            }
            let (a, b) = (to2(&f, o + ax * t0), to2(&f, o + ax * t1));
            // one line per axis
            let d = [b[0] - a[0], b[1] - a[1]];
            let dl = d[0].hypot(d[1]);
            let u = [d[0] / dl, d[1] / dl];
            let tol = 1e-3 * (v.hi[0] - v.lo[0]).max(v.hi[1] - v.lo[1]).max(1.0);
            let same = lines.iter().position(|(p, q)| {
                let w = [q[0] - p[0], q[1] - p[1]];
                let off = |z: [f64; 2]| ((z[0] - p[0]) * u[1] - (z[1] - p[1]) * u[0]).abs();
                (w[0] * u[1] - w[1] * u[0]).abs() < tol * 10.0 && off(a) < tol && off(b) < tol
            });
            match same {
                Some(i) => {
                    let (p, q) = lines[i];
                    let pr = |z: [f64; 2]| (z[0] - p[0]) * u[0] + (z[1] - p[1]) * u[1];
                    let ts = [pr(p), pr(q), pr(a), pr(b)];
                    let (lo, hi) = (ts.iter().cloned().fold(f64::INFINITY, f64::min), ts.iter().cloned().fold(f64::NEG_INFINITY, f64::max));
                    lines[i] = ([p[0] + u[0] * lo, p[1] + u[1] * lo], [p[0] + u[0] * hi, p[1] + u[1] * hi]);
                }
                None => lines.push((a, b)),
            }
        }
    }
    let t = |p: [f64; 2]| [x + (p[0] - v.lo[0]) * s, y + (v.hi[1] - p[1]) * s];
    for (a, b) in lines {
        let (p, q) = (t(a), t(b));
        let (dx, dy) = (q[0] - p[0], q[1] - p[1]);
        let l = dx.hypot(dy);
        if l < 1.0 {
            continue;
        }
        let (ex, ey) = (dx / l * 2.5, dy / l * 2.5);
        sh.items.push(Item::Path("center", vec![[p[0] - ex, p[1] - ey], [q[0] + ex, q[1] + ey]], false));
    }
}

/// The parts list above the title block: header at the bottom, item 1 just above it, as ISO 7573 has it.
fn table(sh: &mut Sheet, snap: &Snap, rows: &[crate::export::BomRow]) {
    let (w, bottom) = (sh.w - 7.2, sh.h - 7.2 - 36.0);
    let x = w - 120.0;
    let top = bottom - TAB_ROW * (rows.len() + 1) as f64;
    let cols = [(0.0, "item", 12.0), (12.0, "name", 46.0), (58.0, "qty", 12.0), (70.0, "material", 28.0), (98.0, "mass", 22.0)];
    sh.items.push(Item::Path("frame", vec![[x, top], [w, top], [w, bottom], [x, bottom]], true));
    for (cx, ..) in cols.iter().skip(1) {
        sh.items.push(Item::Path("dim", vec![[x + cx, top], [x + cx, bottom]], false));
    }
    let fit = |t: String, width: f64, h: f64| {
        let n = ((width - 2.0) / (h * 0.55)).floor().max(1.0) as usize;
        if t.chars().count() > n { t.chars().take(n.saturating_sub(1)).collect::<String>() + "\u{2026}" } else { t }
    };
    for i in 0..=rows.len() {
        let yb = bottom - TAB_ROW * i as f64;
        if i > 0 {
            sh.items.push(Item::Path(if i == 1 { "frame" } else { "dim" }, vec![[x, yb], [w, yb]], false));
        }
        let cells: Vec<String> = if i == 0 {
            vec!["Item".into(), "Name".into(), "Qty".into(), "Material".into(), "Mass".into()]
        } else {
            let r = &rows[i - 1];
            let c = &snap.view.comps[&r.comp];
            let mass = r.mass.map_or("-".into(), |g| if g >= 1000.0 { format!("{} kg", num(g / 1000.0)) } else { format!("{} g", num(g)) });
            vec![r.item.to_string(), c.name.clone(), r.quantity.to_string(), if c.material.is_empty() { "-".into() } else { c.material.clone() }, mass]
        };
        let h = if i == 0 { 2.4 } else { 2.8 };
        for ((cx, _, cw), t) in cols.iter().zip(cells) {
            let centred = matches!(*cx as i64, 0 | 58);
            let t = fit(t, *cw, h);
            let px = if centred { x + cx + cw / 2.0 } else { x + cx + 1.5 };
            sh.items.push(Item::Text([px, yb - TAB_ROW / 2.0 + h * 0.36], h, t, if centred { "middle" } else { "start" }, 0.0));
        }
    }
}

/// Which of the three placed views an annotation goes on: 0 front, 1 top, 2 the side view.
fn view_index(v: &Value, first_angle: bool) -> R<usize> {
    let side = if first_angle { "left" } else { "right" };
    match v["view"].as_str().unwrap_or("front") {
        "front" => Ok(0),
        "top" => Ok(1),
        "side" => Ok(2),
        x if x == side => Ok(2),
        x => Err(format!("there is no '{x}' view on the sheet: front, top or {side}")),
    }
}

fn at_of(v: &Value, what: &str) -> R<DVec3> {
    crate::geo::vec3(&v["at"]).ok_or_else(|| format!("{what} needs 'face' (a reference) or 'at' [x,y,z]"))
}

fn to2(f: &Frame, p: DVec3) -> [f64; 2] {
    [(p - f.o).dot(f.x), (p - f.o).dot(f.y)]
}

/// The lines of one view inside a circle, for a detail view: (view, which view, centre, radius, wanted scale).
#[allow(clippy::type_complexity)]
fn detail_view(views: &[View], opts: &Value, first_angle: bool) -> R<Option<(View, usize, [f64; 2], f64, Option<f64>)>> {
    let dv = &opts["detail"];
    if dv.is_null() {
        return Ok(None);
    }
    let k = view_index(dv, first_angle)?;
    let v = &views[k];
    let c = to2(&view_frame(v.name), at_of(dv, "a detail view")?);
    let r = dv["radius"].as_f64().unwrap_or(0.12 * (v.hi[0] - v.lo[0]).max(v.hi[1] - v.lo[1]));
    if r <= 0.0 {
        return Err("the detail radius must be more than 0".into());
    }
    let prims = clip(&v.prims, c, r);
    if prims.is_empty() {
        return Err(format!("the detail circle catches nothing of the {} view: move it onto the part", v.name));
    }
    let want = dv["scale"].as_f64().filter(|s| *s > 0.0);
    Ok(Some((View { prims, lo: [c[0] - r, c[1] - r], hi: [c[0] + r, c[1] + r], name: v.name }, k, c, r, want)))
}

fn marks_on(opts: &Value) -> R<bool> {
    match &opts["centerlines"] {
        Value::Null => Ok(true),
        Value::Bool(b) => Ok(*b),
        _ => Err("'centerlines' is true or false".into()),
    }
}

/// A circle on a view whose inside is drawn again larger: (view, centre, radius, smallest feature in it).
struct AutoDetail {
    k: usize,
    c: [f64; 2],
    r: f64,
    small: f64,
}

/// Holes under 1.5 mm and fillets under 0.8 mm across on the sheet, grouped where they lie within 20 mm of each other on the
/// sheet: each group one detail, the four with most features in them.
fn auto_details(views: &[View], notes: &[Vec<Note>], scale: f64) -> Vec<AutoDetail> {
    let mut out = vec![];
    for (k, v) in views[..3].iter().enumerate() {
        // centre, size across, reach from the centre
        let mut smalls: Vec<([f64; 2], f64, f64)> = vec![];
        for d in v.prims.iter().filter(|d| d.k == "visible") {
            let c = [d.p[0], d.p[1]];
            let small = match d.t.as_str() {
                "circle" if 2.0 * d.p[2] * scale < 1.5 => Some((c, 2.0 * d.p[2], d.p[2])),
                "arc" if d.p[2] * scale < 0.8 && (d.p[4] - d.p[3]).abs() < std::f64::consts::PI - 0.01 => Some((c, d.p[2], d.p[2])),
                _ => None,
            };
            if let Some(f) = small.filter(|f| f.1 > 1e-6 && !smalls.iter().any(|q| (q.0[0] - f.0[0]).hypot(q.0[1] - f.0[1]) < 1e-6 && (q.1 - f.1).abs() < 1e-6)) {
                smalls.push(f);
            }
        }
        // single link groups
        let near = 20.0 / scale;
        let mut group: Vec<usize> = (0..smalls.len()).collect();
        let find = |g: &mut Vec<usize>, mut i: usize| { while g[i] != i { g[i] = g[g[i]]; i = g[i]; } i };
        for i in 0..smalls.len() {
            for j in i + 1..smalls.len() {
                let (a, b) = (&smalls[i], &smalls[j]);
                if (a.0[0] - b.0[0]).hypot(a.0[1] - b.0[1]) - a.2 - b.2 < near {
                    let (x, y) = (find(&mut group, i), find(&mut group, j));
                    group[x] = y;
                }
            }
        }
        let mut sets: std::collections::BTreeMap<usize, Vec<usize>> = Default::default();
        for i in 0..smalls.len() {
            let g = find(&mut group, i);
            sets.entry(g).or_default().push(i);
        }
        for ids in sets.values() {
            let (mut lo, mut hi) = ([f64::INFINITY; 2], [f64::NEG_INFINITY; 2]);
            let (mut small, mut reach) = (f64::INFINITY, 0.0f64);
            for f in ids.iter().map(|i| &smalls[*i]) {
                for a in 0..2 {
                    lo[a] = lo[a].min(f.0[a] - f.2);
                    hi[a] = hi[a].max(f.0[a] + f.2);
                }
                small = small.min(f.1);
                reach = reach.max(f.2);
            }
            let c = [(lo[0] + hi[0]) / 2.0, (lo[1] + hi[1]) / 2.0];
            // room round the features so the outline next to them shows where they are
            let r = ((hi[0] - lo[0]).hypot(hi[1] - lo[1]) / 2.0 + 3.0 * reach).max(6.0 * reach).max(3.0 / scale);
            let mut sig: Vec<i64> = ids.iter().map(|i| key(smalls[*i].1)).collect();
            sig.sort();
            // of equal places the one a note points into is drawn: the note goes with it
            let noted = notes[k].iter().any(|n| (n.at[0] - c[0]).hypot(n.at[1] - c[1]) <= r);
            out.push((ids.len(), sig, AutoDetail { k, c, r, small }, noted));
        }
    }
    out.sort_by(|a, b| b.0.cmp(&a.0).then(b.3.cmp(&a.3)).then(a.2.k.cmp(&b.2.k)));
    // the same corner four times over is drawn once: the fillets of a plate, a hole repeated along a beam
    let mut seen: Vec<(usize, Vec<i64>)> = vec![];
    // and a place without a note whose sizes another place already shows, in this view or another, tells nothing new
    out.retain(|x| {
        let dup = seen.iter().any(|s| s.1 == x.1 && (s.0 == x.2.k || !x.3));
        if !dup {
            seen.push((x.2.k, x.1.clone()));
        }
        !dup
    });
    out.into_iter().take(4).map(|x| x.2).collect()
}

/// The automatic details in the free corner `[x, y, w, h]`, side by side or in a grid, each at the largest standard scale that
/// fits its cell and at most makes its smallest feature 10 mm across. The notes whose features lie inside move onto the
/// detail. Returns how many are drawn (or would be, without a sheet): none fit at twice the sheet scale, and the corner stays
/// for the isometric view.
#[allow(clippy::too_many_arguments)]
fn detail_grid(sh: Option<&mut Sheet>, views: &[View], place: &[(usize, f64, f64); 3], notes: &mut [Vec<Note>], autos: &[AutoDetail], scale: f64, area: [f64; 4], marks_on: bool) -> usize {
    let std_scales = [50., 20., 10., 5., 4., 2., 1., 0.5, 0.4, 0.25, 0.2, 0.1, 0.05, 0.04, 0.02, 0.01, 0.005, 0.002, 0.001];
    let n = autos.len();
    let [ax, ay, aw, ah] = area;
    // the layout that gives the details the most room
    let (cols, rows) = (1..=n).map(|c| (c, n.div_ceil(c))).max_by(|a, b| (aw / a.0 as f64).min(ah / a.1 as f64).total_cmp(&(aw / b.0 as f64).min(ah / b.1 as f64))).unwrap();
    let (cw, chh) = (aw / cols as f64, ah / rows as f64);
    // each detail with its notes, its scale and its view
    let mut plan = vec![];
    for a in autos {
        let v = &views[a.k];
        let inside = |p: [f64; 2]| (p[0] - a.c[0]).hypot(p[1] - a.c[1]) <= a.r;
        let mine: Vec<Note> = notes[a.k].iter().filter(|q| inside(q.at)).map(|q| Note { at: q.at, r: q.r, text: q.text.clone() }).collect();
        let room = (cw - 6.0).min(chh - 10.0 - notes_h(&mine));
        let s = std_scales.iter().copied().find(|s| 2.0 * a.r * s <= room && a.small * s <= 10.0);
        match s {
            Some(s) if s >= 2.0 * scale => plan.push((a, mine, s, View { prims: clip(&v.prims, a.c, a.r), lo: [a.c[0] - a.r, a.c[1] - a.r], hi: [a.c[0] + a.r, a.c[1] + a.r], name: v.name })),
            _ => {}
        }
    }
    let Some(sh) = sh else { return plan.len() };
    let n = plan.len();
    for (j, (a, mine, s, dv)) in plan.into_iter().enumerate() {
        let letter = char::from(b'B' + j as u8).to_string();
        let (col, row) = (j % cols, j / cols);
        let d = 2.0 * a.r * s;
        let x = ax + cw * col as f64 + (cw - d) / 2.0;
        let y = ay + chh * row as f64 + (chh - d + notes_h(&mine) + 6.0) / 2.0;
        put(sh, &dv, x, y, s, true);
        sh.items.push(Item::Circle("dim", [x + d / 2.0, y + d / 2.0], d / 2.0));
        sh.items.push(Item::Text([x + d / 2.0, y + d + 6.0], 4.0, format!("{letter} ({})", scale_text(s)), "middle", 0.0));
        if marks_on {
            marks(sh, &dv, x, y, s);
        }
        leaders(sh, &dv, x, y, s, &mine);
        // the circle on the view it is taken from, and its notes gone from there
        let (vk, vx, vy) = (&views[a.k], place[a.k].1, place[a.k].2);
        let q = [vx + (a.c[0] - vk.lo[0]) * scale, vy + (vk.hi[1] - a.c[1]) * scale];
        sh.items.push(Item::Circle("dim", q, a.r * scale));
        sh.items.push(Item::Text([q[0] + a.r * scale * 0.75 + 1.0, q[1] + a.r * scale * 0.75 + 3.5], 4.0, letter, "start", 0.0));
        notes[a.k].retain(|q| !mine.iter().any(|m| m.at == q.at && m.text == q.text));
    }
    n
}

/// A polyline whose points all lie on one circle back as that arc or circle: hidden line removal hands some arcs (the ends
/// of fillets) over as an approximation within some 0.2 % of the radius, and a note or a detail view needs the radius.
fn as_arc(d: Draw2) -> Draw2 {
    if d.t != "poly" || d.p.len() < 8 {
        return d;
    }
    let pts: Vec<[f64; 2]> = d.p.chunks_exact(2).map(|q| [q[0], q[1]]).collect();
    let (o, last) = (pts[0], pts[pts.len() - 1]);
    let closed = (o[0] - last[0]).hypot(o[1] - last[1]) < 1e-9;
    // the centre: equally far from three points, worked out from the first so far coordinates keep their digits
    let rel = |p: [f64; 2]| [p[0] - o[0], p[1] - o[1]];
    let (m, b) = (rel(pts[pts.len() / 2]), rel(if closed { pts[pts.len() / 4] } else { last }));
    let det = 2.0 * (m[0] * b[1] - m[1] * b[0]);
    if det.abs() < 1e-12 {
        return d;
    }
    let (sm, sb) = (m[0] * m[0] + m[1] * m[1], b[0] * b[0] + b[1] * b[1]);
    let c = [o[0] + (b[1] * sm - m[1] * sb) / det, o[1] + (m[0] * sb - b[0] * sm) / det];
    let r = (o[0] - c[0]).hypot(o[1] - c[1]);
    if !pts.iter().all(|p| ((p[0] - c[0]).hypot(p[1] - c[1]) - r).abs() < 1e-6 + 4e-3 * r) {
        return d;
    }
    // then the circle nearest all the points (least squares on x² + y² + Dx + Ey + F), so the radius is not off by the
    // error of three of them
    let (mut a3, mut v3) = ([[0.0f64; 3]; 3], [0.0f64; 3]);
    for p in pts.iter().map(|p| rel(*p)) {
        let row = [p[0], p[1], 1.0];
        let z = -(p[0] * p[0] + p[1] * p[1]);
        for i in 0..3 {
            for j in 0..3 {
                a3[i][j] += row[i] * row[j];
            }
            v3[i] += row[i] * z;
        }
    }
    let det3 = |m: [[f64; 3]; 3]| m[0][0] * (m[1][1] * m[2][2] - m[1][2] * m[2][1]) - m[0][1] * (m[1][0] * m[2][2] - m[1][2] * m[2][0]) + m[0][2] * (m[1][0] * m[2][1] - m[1][1] * m[2][0]);
    let dd = det3(a3);
    let (c, r) = if dd.abs() > 1e-18 {
        let col = |k: usize| { let mut m = a3; for i in 0..3 { m[i][k] = v3[i]; } det3(m) / dd };
        let (dx, ey, f) = (col(0), col(1), col(2));
        let q = [-dx / 2.0, -ey / 2.0];
        let rr = q[0] * q[0] + q[1] * q[1] - f;
        if rr > 0.0 { ([o[0] + q[0], o[1] + q[1]], rr.sqrt()) } else { (c, r) }
    } else {
        (c, r)
    };
    // the approximation lies a little inside the true arc: a radius that close to a round hundredth is that hundredth
    let r = if ((r * 100.0).round() / 100.0 - r).abs() < 2e-3 * r { (r * 100.0).round() / 100.0 } else { r };
    let ang = |p: [f64; 2]| (p[1] - c[1]).atan2(p[0] - c[0]);
    // the turn from point to point, summed: its sign says which way the points run
    let turn: f64 = pts.windows(2).map(|w| (ang(w[1]) - ang(w[0]) + 3.0 * std::f64::consts::PI).rem_euclid(2.0 * std::f64::consts::PI) - std::f64::consts::PI).sum();
    if closed || turn.abs() > 2.0 * std::f64::consts::PI - 1e-6 {
        return Draw2 { k: d.k, t: "circle".into(), p: vec![c[0], c[1], r] };
    }
    let (s0, mut s1) = if turn > 0.0 { (ang(pts[0]), ang(pts[pts.len() - 1])) } else { (ang(pts[pts.len() - 1]), ang(pts[0])) };
    while s1 <= s0 + 1e-12 {
        s1 += 2.0 * std::f64::consts::PI;
    }
    Draw2 { k: d.k, t: "arc".into(), p: vec![c[0], c[1], r, s0, s1] }
}

/// Polylines cut to the inside of a circle.
fn clip(prims: &[Draw2], c: [f64; 2], r: f64) -> Vec<Draw2> {
    fn flush(cur: &mut Vec<f64>, out: &mut Vec<Draw2>, k: &str) {
        if cur.len() >= 4 {
            out.push(Draw2 { k: k.into(), t: "poly".into(), p: std::mem::take(cur) });
        }
        cur.clear();
    }
    let mut out = vec![];
    for d in prims {
        // a circle or arc wholly inside stays one: it keeps its centre mark and its note
        if (d.t == "circle" || d.t == "arc") && (d.p[0] - c[0]).hypot(d.p[1] - c[1]) + d.p[2] <= r {
            out.push(d.clone());
            continue;
        }
        let mut cur: Vec<f64> = vec![];
        for w in poly(d).windows(2) {
            let (a, b) = (w[0], w[1]);
            let (dx, dy, fx, fy) = (b[0] - a[0], b[1] - a[1], a[0] - c[0], a[1] - c[1]);
            let (qa, qb, qc) = (dx * dx + dy * dy, 2.0 * (fx * dx + fy * dy), fx * fx + fy * fy - r * r);
            let disc = qb * qb - 4.0 * qa * qc;
            if qa < 1e-18 || disc <= 0.0 {
                flush(&mut cur, &mut out, &d.k);
                continue;
            }
            let sq = disc.sqrt();
            let (t0, t1) = (((-qb - sq) / (2.0 * qa)).max(0.0), ((-qb + sq) / (2.0 * qa)).min(1.0));
            if t0 >= t1 {
                flush(&mut cur, &mut out, &d.k);
                continue;
            }
            if cur.is_empty() || t0 > 1e-9 {
                flush(&mut cur, &mut out, &d.k);
                cur.extend([a[0] + dx * t0, a[1] + dy * t0]);
            }
            cur.extend([a[0] + dx * t1, a[1] + dy * t1]);
            if t1 < 1.0 - 1e-9 {
                flush(&mut cur, &mut out, &d.k);
            }
        }
        flush(&mut cur, &mut out, &d.k);
    }
    out
}

pub const GDT: [&str; 14] = ["straightness", "flatness", "circularity", "cylindricity", "profile_line", "profile_surface", "parallelism", "perpendicularity", "angularity", "position", "concentricity", "symmetry", "runout", "total_runout"];

/// Datum flags and feature control frames, with leaders to the faces they are about.
fn annotate(sh: &mut Sheet, opts: &Value, views: &[View], place: &[(usize, f64, f64); 3], s: f64, first_angle: bool) -> R<()> {
    let tk = |k: usize, p: [f64; 2]| {
        let (v, x, y) = (&views[k], place[k].1, place[k].2);
        [x + (p[0] - v.lo[0]) * s, y + (v.hi[1] - p[1]) * s]
    };
    for d in opts["datums"].as_array().into_iter().flatten() {
        let k = view_index(d, first_angle)?;
        let label = d["label"].as_str().filter(|l| !l.is_empty()).ok_or("a datum needs a 'label' such as A")?;
        let q = tk(k, to2(&view_frame(views[k].name), at_of(d, "a datum")?));
        // the flag stands off the outline, away from the middle of the view
        let v = &views[k];
        let m = tk(k, [(v.lo[0] + v.hi[0]) / 2.0, (v.lo[1] + v.hi[1]) / 2.0]);
        let (ex, ey) = (q[0] - m[0], q[1] - m[1]);
        let u = if ex.abs() > ey.abs() { [ex.signum(), 0.0] } else if ey.abs() > 1e-9 { [0.0, ey.signum()] } else { [0.0, 1.0] };
        let n = [-u[1], u[0]];
        // off the middle of the edge, where the overall size is written, and past the dimension line
        let half = if u[0] == 0.0 { (v.hi[0] - v.lo[0]) * s / 2.0 } else { (v.hi[1] - v.lo[1]) * s / 2.0 };
        let q = [q[0] + n[0] * half * 0.4, q[1] + n[1] * half * 0.4];
        let at = |a: f64, b: f64| [q[0] + u[0] * a + n[0] * b, q[1] + u[1] * a + n[1] * b];
        sh.items.push(Item::Path("visible", vec![at(0.0, -1.6), at(0.0, 1.6), at(2.6, 0.0)], true));
        sh.items.push(Item::Path("dim", vec![at(2.6, 0.0), at(13.0, 0.0)], false));
        let c = at(16.0, 0.0);
        sh.items.push(Item::Path("visible", vec![[c[0] - 3.0, c[1] - 3.0], [c[0] + 3.0, c[1] - 3.0], [c[0] + 3.0, c[1] + 3.0], [c[0] - 3.0, c[1] + 3.0]], true));
        sh.items.push(Item::Text([c[0], c[1] + 1.2], 3.5, label.into(), "middle", 0.0));
    }
    // frames stand in a row above their view, each with a leader down to its face
    let mut next = [f64::NEG_INFINITY; 3];
    for g in opts["gdt"].as_array().into_iter().flatten() {
        let k = view_index(g, first_angle)?;
        let sym = g["symbol"].as_str().unwrap_or("");
        if !GDT.contains(&sym) {
            return Err(format!("unknown tolerance symbol '{sym}': {}", GDT.join(", ")));
        }
        let val = g["value"].as_f64().filter(|v| *v > 0.0).ok_or("a tolerance frame needs 'value' in mm")?;
        let dia = g["diameter"].as_bool().unwrap_or(matches!(sym, "position" | "concentricity"));
        let datums: Vec<String> = match &g["datum"] {
            Value::String(d) => d.split(['|', ',']).map(|x| x.trim().to_string()).filter(|x| !x.is_empty()).collect(),
            Value::Array(a) => a.iter().filter_map(|x| x.as_str().map(String::from)).collect(),
            _ => vec![],
        };
        if datums.is_empty() && matches!(sym, "parallelism" | "perpendicularity" | "angularity" | "position" | "concentricity" | "symmetry" | "runout" | "total_runout") {
            return Err(format!("{sym} is measured from a datum: give 'datum', such as \"A\""));
        }
        let q = tk(k, to2(&view_frame(views[k].name), at_of(g, "a tolerance frame")?));
        let text = format!("{}{}", if dia { "\u{2300}" } else { "" }, sh.len(val));
        let tw = text.chars().count() as f64 * 1.9 + 3.0;
        let (h, cw) = (6.0, 7.0);
        let fw = cw + tw + 6.0 * datums.len() as f64;
        let top = (place[k].2 - 7.0 - h).max(9.0);
        let fx = (q[0] + 4.0).max(next[k]);
        next[k] = fx + fw + 4.0;
        sh.items.push(Item::Path("visible", vec![[fx, top], [fx + fw, top], [fx + fw, top + h], [fx, top + h]], true));
        let mut x = fx + cw;
        sh.items.push(Item::Path("visible", vec![[x, top], [x, top + h]], false));
        symbol(sh, sym, [fx + cw / 2.0, top + h / 2.0]);
        sh.items.push(Item::Text([x + 1.5, top + h / 2.0 + 1.2], 3.2, text, "start", 0.0));
        x += tw;
        for d in &datums {
            sh.items.push(Item::Path("visible", vec![[x, top], [x, top + h]], false));
            sh.items.push(Item::Text([x + 3.0, top + h / 2.0 + 1.2], 3.2, d.clone(), "middle", 0.0));
            x += 6.0;
        }
        // leader from under the frame to the face
        let b = [fx + 3.5, top + h];
        let (dx, dy) = (q[0] - b[0], q[1] - b[1]);
        let l = dx.hypot(dy).max(1e-9);
        sh.items.push(Item::Path("dim", vec![b, q], false));
        sh.items.push(Item::Arrow(q, [dx / l, dy / l]));
    }
    Ok(())
}

/// A tolerance symbol drawn with lines, so that it looks the same in svg, pdf and dxf; c is the middle of its cell.
fn symbol(sh: &mut Sheet, sym: &str, c: [f64; 2]) {
    let p = |l: &[(f64, f64)]| l.iter().map(|(x, y)| [c[0] + x, c[1] - y]).collect::<Vec<_>>();
    let arc = |r: f64, a0: f64, a1: f64, dy: f64| (0..=16).map(|i| { let t = a0 + (a1 - a0) * i as f64 / 16.0; [c[0] + r * t.cos(), c[1] - dy - r * t.sin()] }).collect::<Vec<_>>();
    let pi = std::f64::consts::PI;
    let mut l: Vec<(Vec<[f64; 2]>, bool)> = vec![];
    match sym {
        "straightness" => l.push((p(&[(-2.2, 0.0), (2.2, 0.0)]), false)),
        "flatness" => l.push((p(&[(-2.4, -1.2), (1.0, -1.2), (2.4, 1.2), (-1.0, 1.2)]), true)),
        "circularity" => sh.items.push(Item::Circle("visible", c, 1.8)),
        "cylindricity" => {
            sh.items.push(Item::Circle("visible", c, 1.3));
            l.push((p(&[(-2.4, -2.0), (-0.2, 2.0)]), false));
            l.push((p(&[(0.2, -2.0), (2.4, 2.0)]), false));
        }
        "profile_line" => l.push((arc(2.0, 0.0, pi, 1.0), false)),
        "profile_surface" => {
            let mut a = arc(2.0, 0.0, pi, 1.0);
            a.push(a[0]);
            l.push((a, false));
        }
        "parallelism" => {
            l.push((p(&[(-2.0, -2.0), (-0.4, 2.0)]), false));
            l.push((p(&[(0.4, -2.0), (2.0, 2.0)]), false));
        }
        "perpendicularity" => {
            l.push((p(&[(-2.2, -1.8), (2.2, -1.8)]), false));
            l.push((p(&[(0.0, -1.8), (0.0, 2.2)]), false));
        }
        "angularity" => l.push((p(&[(2.2, 1.6), (-2.2, -1.8), (2.2, -1.8)]), false)),
        "position" => {
            sh.items.push(Item::Circle("visible", c, 1.3));
            l.push((p(&[(-2.4, 0.0), (2.4, 0.0)]), false));
            l.push((p(&[(0.0, -2.4), (0.0, 2.4)]), false));
        }
        "concentricity" => {
            sh.items.push(Item::Circle("visible", c, 0.9));
            sh.items.push(Item::Circle("visible", c, 2.0));
        }
        "symmetry" => {
            l.push((p(&[(-1.3, 1.2), (1.3, 1.2)]), false));
            l.push((p(&[(-2.4, 0.0), (2.4, 0.0)]), false));
            l.push((p(&[(-1.3, -1.2), (1.3, -1.2)]), false));
        }
        _ => {
            // runout: an arrow up and to the right, two of them for total runout
            let n = if sym == "total_runout" { 2 } else { 1 };
            for i in 0..n {
                let dx = if n == 2 { -1.0 + 2.0 * i as f64 } else { 0.0 };
                let (a, b) = ([c[0] - 1.6 + dx, c[1] + 2.0], [c[0] + 1.0 + dx, c[1] - 2.2]);
                l.push((vec![a, b], false));
                let (vx, vy) = (b[0] - a[0], b[1] - a[1]);
                let n = vx.hypot(vy);
                sh.items.push(Item::Arrow(b, [vx / n, vy / n]));
            }
        }
    }
    for (pts, closed) in l {
        sh.items.push(Item::Path("visible", pts, closed));
    }
}

/// The general surface finish, as the check mark with Ra above the title block.
fn roughness(sh: &mut Sheet, opts: &Value, lift: f64) {
    let t = match &opts["roughness"] {
        Value::Number(n) => format!("Ra {}", num(n.as_f64().unwrap_or(0.0))),
        Value::String(t) if !t.is_empty() => t.clone(),
        _ => return,
    };
    let (x, y) = (sh.w - 7.2 - 118.0, sh.h - 7.2 - 36.0 - 3.0 - lift);
    sh.items.push(Item::Path("visible", vec![[x, y - 4.0], [x + 2.2, y], [x + 7.0, y - 9.5], [x + 22.0, y - 9.5]], false));
    sh.items.push(Item::Text([x + 8.0, y - 10.6], 3.2, t, "start", 0.0));
    // (✓): every other surface the same
    let (bx, by) = (x + 26.0, y - 2.0);
    sh.items.push(Item::Text([bx, by], 4.2, "(".into(), "start", 0.0));
    sh.items.push(Item::Path("visible", vec![[bx + 1.8, by - 2.4], [bx + 2.6, by - 1.0], [bx + 4.0, by - 4.2]], false));
    sh.items.push(Item::Text([bx + 4.4, by], 4.2, ")".into(), "start", 0.0));
}

fn title(sh: &mut Sheet, snap: &Snap, top: &str, opts: &Value, bodies: usize) {
    let c = &snap.view.comps[top];
    let (w, h) = (sh.w - 7.2, sh.h - 7.2);
    let (bw, bh) = (120.0, 36.0);
    let (x, y) = (w - bw, h - bh);
    sh.items.push(Item::Path("frame", vec![[x, y], [w, y], [w, h], [x, h]], true));
    sh.items.push(Item::Path("dim", vec![[x, y + 12.0], [w, y + 12.0]], false));
    sh.items.push(Item::Path("dim", vec![[x, y + 24.0], [w, y + 24.0]], false));
    for k in [40.0, 70.0, 95.0] {
        sh.items.push(Item::Path("dim", vec![[x + k, y + 12.0], [x + k, h]], false));
    }
    let item = opts["_item"].as_u64();
    sh.title = match item { Some(i) => format!("{i}. {}", c.name), None => c.name.clone() };
    sh.items.push(Item::Text([x + 3.0, y + 8.0], if sh.title.chars().count() > 22 { 3.6 } else { 5.0 }, sh.title.clone(), "start", 0.0));
    let doc = match (item, opts["_qty"].as_u64()) { (Some(_), Some(q)) => format!("{} \u{b7} qty {q}", snap.view.name), _ => snap.view.name.clone() };
    sh.items.push(Item::Text([w - 3.0, y + 8.0], 3.0, doc, "end", 0.0));
    let mat = if c.material.is_empty() { if bodies > 1 { format!("{bodies} bodies") } else { "-".into() } } else { c.material.clone() };
    let note = opts["note"].as_str().unwrap_or("").to_string();
    // the mass when every part has a material
    let l: Vec<_> = visible(snap, top).into_iter().filter(|v| !v.hidden && !v.body.mesh).collect();
    let mass = l.iter().try_fold(0.0, |m, v| {
        let k = &snap.view.comps[&v.comp];
        let dn = crate::export::material_density(&k.material).filter(|_| !k.material.is_empty())?;
        Some(m + v.body.shape.props().volume / 1000.0 * dn)
    });
    let mass = mass.map_or("-".to_string(), |g| if g >= 1000.0 { format!("{} kg", num(g / 1000.0)) } else { format!("{} g", num(g)) });
    let by = opts["author"].as_str().unwrap_or("").to_string();
    let tol = opts["tolerance"].as_str().unwrap_or("ISO 2768-m").to_string();
    let rows = [
        [("material", mat, 0.0), ("scale", sh.scale_text(), 40.0), ("units", sh.unit.clone(), 70.0), ("sheet", match opts["_page"].as_array() { Some(p) => format!("{} \u{b7} {}/{}", sh.size_name, p[0], p[1]), None => sh.size_name.to_string() }, 95.0)],
        [("mass", mass, 0.0), ("drawn by", if by.is_empty() { "-".into() } else { by }, 40.0), ("date", today(), 70.0), ("tolerances", tol, 95.0)],
    ];
    for (i, row) in rows.into_iter().enumerate() {
        let dy = 12.0 * i as f64;
        for (l, v, dx) in row {
            sh.items.push(Item::Text([x + dx + 2.0, y + dy + 15.6], 2.1, l.into(), "start", 0.0));
            sh.items.push(Item::Text([x + dx + 2.0, y + dy + 21.6], if v.len() > 12 { 2.4 } else { 3.4 }, v, "start", 0.0));
        }
    }
    if !note.is_empty() {
        sh.items.push(Item::Text([12.0, h - 3.0], 3.2, note, "start", 0.0));
    }
}

/// Today as 2026-12-04, from the system clock (UTC).
fn today() -> String {
    let days = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() / 86400) as i64;
    // days since 1970-01-01 to a civil date (Howard Hinnant's algorithm)
    let z = days + 719468;
    let era = z.div_euclid(146097);
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + (m <= 2) as i64;
    format!("{y:04}-{m:02}-{d:02}")
}

fn fmt_len(per: f64, v: f64) -> String {
    if per == 1.0 {
        return num(v);
    }
    let s = format!("{:.*}", if per > 10.0 { 3 } else { 2 }, v / per);
    s.trim_end_matches('0').trim_end_matches('.').to_string()
}

fn style(k: &str) -> (&'static str, f64, &'static str) {
    match k {
        "visible" => ("#101418", 0.45, ""),
        "frame" => ("#101418", 0.6, ""),
        "hidden" => ("#7a828e", 0.22, "2 1.2"),
        "smooth" => ("#a8b0bb", 0.18, ""),
        // long dash, dot: axes and centre marks (ISO 128 type 04)
        "center" => ("#3b6fd0", 0.15, "6 1.2 0.6 1.2"),
        "balloon" => ("#101418", 0.25, ""),
        _ => ("#2c4c86", 0.18, ""),
    }
}

impl Sheet {
    /// A length in mm written in the document's unit: two decimals for mm and cm, three for the larger units.
    pub fn len(&self, v: f64) -> String {
        fmt_len(self.per, v)
    }
    pub fn scale_text(&self) -> String {
        if self.scale >= 1.0 { format!("{}:1", num(self.scale)) } else { format!("1:{}", num(1.0 / self.scale)) }
    }

    pub fn svg(&self) -> String {
        let mut o = format!("<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{0}mm\" height=\"{1}mm\" viewBox=\"0 0 {0} {1}\" font-family=\"Helvetica, Arial, sans-serif\"><rect width=\"{0}\" height=\"{1}\" fill=\"#fff\"/>\n", self.w, self.h);
        for i in &self.items {
            match i {
                Item::Path(k, p, closed) => {
                    let (c, w, d) = style(k);
                    let pts: Vec<String> = p.iter().map(|q| format!("{:.3},{:.3}", q[0], q[1])).collect();
                    let dash = if d.is_empty() { String::new() } else { format!(" stroke-dasharray=\"{d}\"") };
                    o += &format!("<{} points=\"{}\" fill=\"none\" stroke=\"{c}\" stroke-width=\"{w}\" stroke-linecap=\"round\" stroke-linejoin=\"round\"{dash}/>\n", if *closed { "polygon" } else { "polyline" }, pts.join(" "));
                }
                Item::Circle(k, c, r) => {
                    let (s, w, d) = style(k);
                    let dash = if d.is_empty() { String::new() } else { format!(" stroke-dasharray=\"{d}\"") };
                    o += &format!("<circle cx=\"{:.3}\" cy=\"{:.3}\" r=\"{r:.3}\" fill=\"none\" stroke=\"{s}\" stroke-width=\"{w}\"{dash}/>\n", c[0], c[1]);
                }
                Item::Text(p, h, t, a, r) => {
                    let t = t.replace('&', "&amp;").replace('<', "&lt;");
                    let rot = if *r != 0.0 { format!(" transform=\"rotate({r} {:.3} {:.3})\"", p[0], p[1]) } else { String::new() };
                    o += &format!("<text x=\"{:.3}\" y=\"{:.3}\" font-size=\"{h}\" text-anchor=\"{a}\" fill=\"#1b2a44\"{rot}>{t}</text>\n", p[0], p[1]);
                }
                Item::Dot(k, c, r) => {
                    let (s, ..) = style(k);
                    o += &format!("<circle cx=\"{:.3}\" cy=\"{:.3}\" r=\"{r:.3}\" fill=\"{s}\"/>\n", c[0], c[1]);
                }
                Item::Balloon(c, r, n) => {
                    let (s, w, _) = style("balloon");
                    o += &format!("<g class=\"balloon\" data-item=\"{n}\"><circle cx=\"{:.3}\" cy=\"{:.3}\" r=\"{r:.3}\" fill=\"#fff\" stroke=\"{s}\" stroke-width=\"{w}\"/><text x=\"{:.3}\" y=\"{:.3}\" font-size=\"{:.2}\" text-anchor=\"middle\" fill=\"#1b2a44\">{n}</text></g>\n", c[0], c[1], c[0], c[1] + r * 0.36, r * 0.9);
                }
                Item::Arrow(p, d) => {
                    let (l, w) = (2.4, 0.42);
                    let b = [p[0] - d[0] * l, p[1] - d[1] * l];
                    o += &format!("<polygon points=\"{:.3},{:.3} {:.3},{:.3} {:.3},{:.3}\" fill=\"#2c4c86\"/>\n", p[0], p[1], b[0] - d[1] * w, b[1] + d[0] * w, b[0] + d[1] * w, b[1] - d[0] * w);
                }
            }
        }
        o + "</svg>\n"
    }

    /// Lines in real size on layers, dimensions as plain lines and text.
    pub fn dxf(&self) -> String {
        let mut d = Dxf::new();
        for i in &self.items {
            match i {
                Item::Path(k, p, closed) => d.poly(k, &p.iter().map(|q| [q[0], self.h - q[1]]).collect::<Vec<_>>(), *closed),
                Item::Circle(k, c, r) => d.circle(k, [c[0], self.h - c[1]], *r),
                Item::Text(p, h, t, _, r) => d.text("dim", [p[0], self.h - p[1]], *h, t, -*r),
                Item::Dot(k, c, r) => d.circle(k, [c[0], self.h - c[1]], *r),
                Item::Balloon(c, r, n) => {
                    d.circle("balloon", [c[0], self.h - c[1]], *r);
                    let t = n.to_string();
                    let h = r * 0.9;
                    d.text("balloon", [c[0] - t.len() as f64 * h * 0.3, self.h - c[1] - h * 0.36], h, &t, 0.0);
                }
                Item::Arrow(p, v) => d.poly("dim", &[[p[0] - v[0] * 2.4 - v[1] * 0.4, self.h - (p[1] - v[1] * 2.4 + v[0] * 0.4)], [p[0], self.h - p[1]], [p[0] - v[0] * 2.4 + v[1] * 0.4, self.h - (p[1] - v[1] * 2.4 - v[0] * 0.4)]], false),
            }
        }
        d.end()
    }

    /// A small vector PDF, one page.
    pub fn pdf(&self) -> Vec<u8> {
        pdf_pages(std::slice::from_ref(self))
    }

    /// The page content stream in PDF points.
    fn pdf_content(&self) -> String {
        let k = 72.0 / 25.4;
        let mut s = format!("{k} 0 0 {k} 0 0 cm 1 J 1 j\n");
        let col = |c: &str| { let v = crate::render::parse_color(c).unwrap_or([0; 3]); format!("{:.3} {:.3} {:.3}", v[0] as f64 / 255., v[1] as f64 / 255., v[2] as f64 / 255.) };
        let y = |v: f64| self.h - v;
        for i in &self.items {
            match i {
                Item::Path(kd, p, closed) => {
                    let (c, w, d) = style(kd);
                    s += &format!("{} RG {w} w [{d}] 0 d\n", col(c));
                    for (n, q) in p.iter().enumerate() {
                        s += &format!("{:.3} {:.3} {}\n", q[0], y(q[1]), if n == 0 { "m" } else { "l" });
                    }
                    s += if *closed { "s\n" } else { "S\n" };
                }
                Item::Circle(kd, c, r) => {
                    let (cc, w, d) = style(kd);
                    s += &format!("{} RG {w} w [{d}] 0 d {}", col(cc), circle_path(c[0], y(c[1]), *r));
                    s += "S\n";
                }
                Item::Text(p, h, t, a, r) => {
                    // WinAnsi has no diameter sign: the letter O with stroke looks the same
                    let enc: String = t.chars().map(|c| match c { '\u{2300}' => "\\330".into(), '(' | ')' | '\\' => format!("\\{c}"), c if (c as u32) < 256 => if (c as u32) < 128 { c.to_string() } else { format!("\\{:03o}", c as u32) }, _ => "?".into() }).collect();
                    let w = t.chars().count() as f64 * h * 0.52;
                    let dx = match *a { "middle" => -w / 2.0, "end" => -w, _ => 0.0 };
                    let (sn, cs) = (-r).to_radians().sin_cos();
                    s += &format!("BT 0.1 0.16 0.27 rg /F1 {h} Tf {cs:.4} {sn:.4} {:.4} {cs:.4} {:.3} {:.3} Tm ({enc}) Tj ET\n", -sn, p[0] + dx * cs, y(p[1]) + dx * sn);
                }
                Item::Dot(kd, c, r) => {
                    let (cc, ..) = style(kd);
                    s += &format!("{} rg {}", col(cc), circle_path(c[0], y(c[1]), *r));
                    s += "f\n";
                }
                Item::Balloon(c, r, n) => {
                    let (cc, w, _) = style("balloon");
                    s += &format!("1 1 1 rg {} RG {w} w [] 0 d {}", col(cc), circle_path(c[0], y(c[1]), *r));
                    s += "B\n";
                    let t = n.to_string();
                    let h = r * 0.9;
                    let dx = -(t.len() as f64) * h * 0.52 / 2.0;
                    s += &format!("BT 0.1 0.16 0.27 rg /F1 {h:.3} Tf 1 0 0 1 {:.3} {:.3} Tm ({t}) Tj ET\n", c[0] + dx, y(c[1]) - h * 0.36);
                }
                Item::Arrow(p, d) => {
                    let (l, w) = (2.4, 0.42);
                    let b = [p[0] - d[0] * l, p[1] - d[1] * l];
                    s += &format!("{} rg {:.3} {:.3} m {:.3} {:.3} l {:.3} {:.3} l f\n", col("#2c4c86"), p[0], y(p[1]), b[0] - d[1] * w, y(b[1] + d[0] * w), b[0] + d[1] * w, y(b[1] - d[0] * w));
                }
            }
        }
        s
    }
}

/// A vector PDF with a page for each sheet, each page the size of its sheet.
pub fn pdf_pages(sheets: &[Sheet]) -> Vec<u8> {
    let k = 72.0 / 25.4;
    // 1 catalog, 2 page tree, 3 font, then a page and its content for each sheet
    let kids: Vec<String> = (0..sheets.len()).map(|i| format!("{} 0 R", 4 + 2 * i)).collect();
    let mut objs = vec![
        "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
        format!("<< /Type /Pages /Kids [{}] /Count {} >>", kids.join(" "), sheets.len()),
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding >>".to_string(),
    ];
    for (i, sh) in sheets.iter().enumerate() {
        let s = sh.pdf_content();
        objs.push(format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {:.2} {:.2}] /Contents {} 0 R /Resources << /Font << /F1 3 0 R >> >> >>", sh.w * k, sh.h * k, 5 + 2 * i));
        objs.push(format!("<< /Length {} >>\nstream\n{s}endstream", s.len()));
    }
    {
        let mut o = String::from("%PDF-1.4\n");
        let mut off = vec![];
        for (i, b) in objs.iter().enumerate() {
            off.push(o.len());
            o += &format!("{} 0 obj\n{b}\nendobj\n", i + 1);
        }
        let x = o.len();
        o += &format!("xref\n0 {}\n0000000000 65535 f \n", objs.len() + 1);
        off.iter().for_each(|f| o += &format!("{f:010} 00000 n \n"));
        o += &format!("trailer << /Size {} /Root 1 0 R >>\nstartxref\n{x}\n%%EOF\n", objs.len() + 1);
        o.into_bytes()
    }
}

/// A circle as four Bézier curves in PDF path operators, not yet stroked or filled.
fn circle_path(cx: f64, cy: f64, r: f64) -> String {
    let q = r * 0.5522847;
    let mut s = format!("{:.3} {cy:.3} m ", cx + r);
    for (a, b, e, f, g, h) in [(cx + r, cy + q, cx + q, cy + r, cx, cy + r), (cx - q, cy + r, cx - r, cy + q, cx - r, cy), (cx - r, cy - q, cx - q, cy - r, cx, cy - r), (cx + q, cy - r, cx + r, cy - q, cx + r, cy)] {
        s += &format!("{a:.3} {b:.3} {e:.3} {f:.3} {g:.3} {h:.3} c ");
    }
    s
}

/// DXF layer of a kind of line: axes and centre marks on CENTER, item numbers and their leaders on BALLOON.
fn layer(k: &str) -> &str {
    match k {
        "center" => "CENTER",
        "balloon" => "BALLOON",
        k => k,
    }
}

struct Dxf(String);
impl Dxf {
    fn new() -> Dxf {
        let mut s = String::from("0\nSECTION\n2\nHEADER\n9\n$ACADVER\n1\nAC1009\n9\n$INSUNITS\n70\n4\n0\nENDSEC\n0\nSECTION\n2\nTABLES\n0\nTABLE\n2\nLAYER\n70\n7\n");
        for (n, c) in [("visible", 7), ("hidden", 8), ("smooth", 9), ("CENTER", 5), ("dim", 3), ("frame", 7), ("BALLOON", 1)] {
            s += &format!("0\nLAYER\n2\n{n}\n70\n0\n62\n{c}\n6\nCONTINUOUS\n");
        }
        Dxf(s + "0\nENDTAB\n0\nENDSEC\n0\nSECTION\n2\nENTITIES\n")
    }
    fn line(&mut self, k: &str, a: [f64; 2], b: [f64; 2]) {
        let k = layer(k);
        self.0 += &format!("0\nLINE\n8\n{k}\n10\n{:.6}\n20\n{:.6}\n30\n0\n11\n{:.6}\n21\n{:.6}\n31\n0\n", a[0], a[1], b[0], b[1]);
    }
    fn poly(&mut self, k: &str, p: &[[f64; 2]], closed: bool) {
        if p.len() == 2 {
            return self.line(k, p[0], p[1]);
        }
        let k = layer(k);
        self.0 += &format!("0\nPOLYLINE\n8\n{k}\n66\n1\n10\n0\n20\n0\n30\n0\n70\n{}\n", closed as i32);
        p.iter().for_each(|q| self.0 += &format!("0\nVERTEX\n8\n{k}\n10\n{:.6}\n20\n{:.6}\n30\n0\n", q[0], q[1]));
        self.0 += &format!("0\nSEQEND\n8\n{k}\n");
    }
    fn circle(&mut self, k: &str, c: [f64; 2], r: f64) {
        let k = layer(k);
        self.0 += &format!("0\nCIRCLE\n8\n{k}\n10\n{:.6}\n20\n{:.6}\n30\n0\n40\n{r:.6}\n", c[0], c[1]);
    }
    fn arc(&mut self, k: &str, c: [f64; 2], r: f64, a0: f64, a1: f64) {
        let k = layer(k);
        self.0 += &format!("0\nARC\n8\n{k}\n10\n{:.6}\n20\n{:.6}\n30\n0\n40\n{r:.6}\n50\n{:.6}\n51\n{:.6}\n", c[0], c[1], a0.to_degrees().rem_euclid(360.0), a1.to_degrees().rem_euclid(360.0));
    }
    fn text(&mut self, k: &str, p: [f64; 2], h: f64, t: &str, rot: f64) {
        let k = layer(k);
        self.0 += &format!("0\nTEXT\n8\n{k}\n10\n{:.6}\n20\n{:.6}\n30\n0\n40\n{h}\n1\n{}\n50\n{rot}\n", p[0], p[1], t.replace('\u{2300}', "%%c"));
    }
    fn end(self) -> String {
        self.0 + "0\nENDSEC\n0\nEOF\n"
    }
}

/// Real-size outlines for cutting machines.
pub fn dxf(p: &[Draw2]) -> String {
    let mut d = Dxf::new();
    for q in p {
        let k = if q.k.is_empty() { "visible" } else { &q.k };
        match q.t.as_str() {
            "circle" => d.circle(k, [q.p[0], q.p[1]], q.p[2]),
            "arc" => d.arc(k, [q.p[0], q.p[1]], q.p[2], q.p[3], q.p[4]),
            _ => d.poly(k, &poly(q), false),
        }
    }
    d.end()
}

pub fn plain_svg(p: &[Draw2]) -> String {
    let (lo, hi) = bounds(p);
    let (w, h) = (hi[0] - lo[0] + 2.0, hi[1] - lo[1] + 2.0);
    let mut o = format!("<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{w:.3}mm\" height=\"{h:.3}mm\" viewBox=\"0 0 {w:.3} {h:.3}\">\n");
    let t = |q: [f64; 2]| [q[0] - lo[0] + 1.0, hi[1] - q[1] + 1.0];
    for d in p {
        if d.t == "circle" {
            let c = t([d.p[0], d.p[1]]);
            o += &format!("<circle cx=\"{:.4}\" cy=\"{:.4}\" r=\"{:.4}\" fill=\"none\" stroke=\"#000\" stroke-width=\"0.1\"/>\n", c[0], c[1], d.p[2]);
        } else {
            let pts: Vec<String> = poly(d).into_iter().map(|q| { let q = t(q); format!("{:.4},{:.4}", q[0], q[1]) }).collect();
            o += &format!("<polyline points=\"{}\" fill=\"none\" stroke=\"#000\" stroke-width=\"0.1\"/>\n", pts.join(" "));
        }
    }
    o + "</svg>\n"
}
