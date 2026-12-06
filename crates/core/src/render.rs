//! Software renderer: shaded pictures with edges and labels, without a window or a GPU.
use glam::{DVec3, Vec3};
use rayon::prelude::*;
use serde_json::{json, Value};
use std::sync::Arc;
use tenon_kernel::{Mesh, Shape, Xf};

pub struct Item {
    pub shape: Shape,
    pub xf: Xf,
    pub color: [u8; 3],
    pub name: String,
    /// faces painted in the highlight colour
    pub hot_faces: Vec<usize>,
    pub hot_edges: Vec<usize>,
    /// drawn as a pale ghost
    pub ghost: bool,
    /// triangles in place of the body, in world coordinates, with a colour per corner
    pub paint: Option<Arc<Paint>>,
}

pub struct Paint {
    pub pos: Vec<[f32; 3]>,
    pub nrm: Vec<[f32; 3]>,
    pub idx: Vec<u32>,
    pub col: Vec<[u8; 3]>,
}

#[derive(Clone, Copy, PartialEq)]
pub enum Labels {
    None,
    Faces,
    Edges,
    Bodies,
}

pub struct Opts {
    pub w: usize,
    pub h: usize,
    pub labels: Labels,
    /// explicit box to look at; default: everything
    pub focus: Option<(DVec3, DVec3)>,
    pub zoom: f64,
    pub title: bool,
}

pub struct Image {
    pub w: usize,
    pub h: usize,
    pub px: Vec<[u8; 3]>,
}

const HOT: [u8; 3] = [255, 122, 26];
const SS: usize = 2; // supersampling

/// Direction towards the viewer and the up vector.
pub fn view_dir(name: &Value) -> Result<(DVec3, DVec3, String), String> {
    if let Some(d) = crate::geo::vec3(name) {
        if d.length() < 1e-9 {
            return Err("the view direction is zero".into());
        }
        let d = d.normalize();
        return Ok((
            d,
            if d.z.abs() > 0.99 { DVec3::Y } else { DVec3::Z },
            format!("from [{:.2}, {:.2}, {:.2}]", d.x, d.y, d.z),
        ));
    }
    let n = name.as_str().unwrap_or("iso").to_ascii_lowercase();
    let v = |x: f64, y: f64, z: f64| DVec3::new(x, y, z).normalize();
    let (d, up) = match n.as_str() {
        "iso" | "iso1" => (v(1., -1., 0.8), DVec3::Z),
        "iso2" => (v(-1., -1., 0.8), DVec3::Z),
        "iso3" => (v(-1., 1., 0.8), DVec3::Z),
        "iso4" => (v(1., 1., 0.8), DVec3::Z),
        "iso_bottom" | "below" => (v(1., -1., -0.8), DVec3::Z),
        "front" => (v(0., -1., 0.), DVec3::Z),
        "back" => (v(0., 1., 0.), DVec3::Z),
        "right" => (v(1., 0., 0.), DVec3::Z),
        "left" => (v(-1., 0., 0.), DVec3::Z),
        "top" => (v(0., 0., 1.), DVec3::Y),
        "bottom" => (v(0., 0., -1.), DVec3::NEG_Y),
        _ => return Err(format!("unknown view '{n}' (iso, iso2, iso3, iso4, below, front, back, left, right, top, bottom, or [x,y,z] towards the viewer)")),
    };
    Ok((d, up, n))
}

struct Tri {
    p: [Vec3; 3],
    n: [Vec3; 3],
    c: [u8; 3],
    vc: Option<[[u8; 3]; 3]>,
    id: u32,
    ghost: bool,
}

/// Renders one view. Returns the image and the legend of labels.
pub fn view(items: &[Item], dir: &Value, o: &Opts) -> Result<(Image, Vec<Value>), String> {
    let (d, up, name) = view_dir(dir)?;
    let right = up.cross(d).normalize();
    let upv = d.cross(right);
    let (w, h) = (o.w * SS, o.h * SS);
    let meshes: Vec<Arc<Mesh>> = items
        .iter()
        .map(|i| {
            let (l, a) = crate::engine::mesh_tol(&i.shape);
            i.shape.mesh(l, a)
        })
        .collect::<Result<_, _>>()?;
    // camera box
    let proj = |p: DVec3| DVec3::new(p.dot(right), p.dot(upv), p.dot(d));
    let (mut lo, mut hi) = (DVec3::splat(f64::INFINITY), DVec3::splat(f64::NEG_INFINITY));
    match o.focus {
        Some((a, b)) => {
            for k in 0..8 {
                let q = proj(DVec3::new(
                    if k & 1 == 0 { a.x } else { b.x },
                    if k & 2 == 0 { a.y } else { b.y },
                    if k & 4 == 0 { a.z } else { b.z },
                ));
                lo = lo.min(q);
                hi = hi.max(q);
            }
        }
        None => {
            for (i, m) in items.iter().zip(&meshes) {
                for p in &m.pos {
                    let q = proj(i.xf.pt(DVec3::new(p[0] as f64, p[1] as f64, p[2] as f64)));
                    lo = lo.min(q);
                    hi = hi.max(q);
                }
            }
        }
    }
    if lo.x > hi.x {
        (lo, hi) = (DVec3::splat(-10.0), DVec3::splat(10.0));
    }
    let ext = hi - lo;
    let pad = 1.16 / o.zoom.max(0.01);
    let scale =
        (w as f64 / (ext.x.max(1e-6) * pad)).min((h as f64 * 0.94) / (ext.y.max(1e-6) * pad));
    let c = (lo + hi) / 2.0;
    let to = |p: DVec3| {
        let q = proj(p);
        Vec3::new(
            ((q.x - c.x) * scale + w as f64 / 2.0) as f32,
            (h as f64 / 2.0 - (q.y - c.y) * scale) as f32,
            q.z as f32,
        )
    };
    let diag = (ext.length() as f32).max(1e-3);

    let mut tris: Vec<Tri> = vec![];
    let mut ids: Vec<(usize, usize)> = vec![(usize::MAX, 0)]; // item, face
    for (k, (it, m)) in items.iter().zip(&meshes).enumerate() {
        let v3 = |p: &[f32; 3]| DVec3::new(p[0] as f64, p[1] as f64, p[2] as f64);
        if let Some(pt) = &it.paint {
            let id = ids.len() as u32;
            ids.push((k, 0));
            let pos: Vec<Vec3> = pt.pos.iter().map(|p| to(v3(p))).collect();
            let nrm: Vec<Vec3> = pt
                .nrm
                .iter()
                .map(|n| {
                    let q = v3(n);
                    Vec3::new(q.dot(right) as f32, q.dot(upv) as f32, q.dot(d) as f32)
                })
                .collect();
            for t in pt.idx.chunks(3) {
                let (a, b, c) = (t[0] as usize, t[1] as usize, t[2] as usize);
                tris.push(Tri {
                    p: [pos[a], pos[b], pos[c]],
                    n: [nrm[a], nrm[b], nrm[c]],
                    c: pt.col[a],
                    vc: Some([pt.col[a], pt.col[b], pt.col[c]]),
                    id,
                    ghost: false,
                });
            }
            continue;
        }
        let pos: Vec<Vec3> = m.pos.iter().map(|p| to(it.xf.pt(v3(p)))).collect();
        let nrm: Vec<Vec3> = m
            .nrm
            .iter()
            .map(|n| {
                let q = it.xf.dir(v3(n));
                Vec3::new(q.dot(right) as f32, q.dot(upv) as f32, q.dot(d) as f32)
            })
            .collect();
        for f in 0..m.face_start.len() - 1 {
            let id = ids.len() as u32;
            ids.push((k, f));
            let col = if it.hot_faces.contains(&f) {
                HOT
            } else {
                it.color
            };
            for t in m.idx[m.face_start[f] as usize..m.face_start[f + 1] as usize].chunks(3) {
                let (a, b, c) = (t[0] as usize, t[1] as usize, t[2] as usize);
                tris.push(Tri {
                    p: [pos[a], pos[b], pos[c]],
                    n: [nrm[a], nrm[b], nrm[c]],
                    c: col,
                    vc: None,
                    id,
                    ghost: it.ghost,
                });
            }
        }
    }

    let bg = |y: usize| {
        let t = y as f32 / h as f32;
        [
            (250.0 - 18.0 * t) as u8,
            (251.0 - 16.0 * t) as u8,
            (253.0 - 12.0 * t) as u8,
        ]
    };
    const BAND: usize = 32;
    let mut color = vec![[0u8; 3]; w * h];
    let mut depth = vec![f32::NEG_INFINITY; w * h];
    let mut idbuf = vec![0u32; w * h];
    // triangles sorted into bands, so that threads never share pixels
    let nb = h.div_ceil(BAND);
    let mut bins: Vec<Vec<u32>> = vec![vec![]; nb];
    for (i, t) in tris.iter().enumerate() {
        let y0 =
            t.p.iter()
                .map(|p| p.y)
                .fold(f32::INFINITY, f32::min)
                .max(0.0);
        let y1 =
            t.p.iter()
                .map(|p| p.y)
                .fold(f32::NEG_INFINITY, f32::max)
                .min(h as f32 - 1.0);
        if y1 < y0 {
            continue;
        }
        for b in (y0 as usize / BAND)..=(y1 as usize / BAND).min(nb - 1) {
            bins[b].push(i as u32);
        }
    }
    let key = Vec3::new(-0.35, 0.55, 0.76).normalize();
    let fill = Vec3::new(0.6, -0.1, 0.5).normalize();
    color
        .par_chunks_mut(w * BAND)
        .zip(depth.par_chunks_mut(w * BAND))
        .zip(idbuf.par_chunks_mut(w * BAND))
        .enumerate()
        .for_each(|(b, ((col, dep), idb))| {
            let y_base = b * BAND;
            let rows = col.len() / w;
            for r in 0..rows {
                col[r * w..(r + 1) * w].fill(bg(y_base + r));
            }
            // solid things first, ghosts blend over them
            for pass in 0..2 {
                for &ti in &bins[b] {
                    let t = &tris[ti as usize];
                    if t.ghost != (pass == 1) {
                        continue;
                    }
                    let (a, b2, c2) = (t.p[0], t.p[1], t.p[2]);
                    let area = (b2.x - a.x) * (c2.y - a.y) - (b2.y - a.y) * (c2.x - a.x);
                    if area.abs() < 1e-6 {
                        continue;
                    }
                    let x0 = a.x.min(b2.x).min(c2.x).max(0.0) as usize;
                    let x1 = (a.x.max(b2.x).max(c2.x).min(w as f32 - 1.0)).max(0.0) as usize;
                    let y0 = (a.y.min(b2.y).min(c2.y).max(y_base as f32)) as usize;
                    let y1 = (a.y.max(b2.y).max(c2.y)).min((y_base + rows) as f32 - 1.0);
                    if y1 < y0 as f32 {
                        continue;
                    }
                    let inv = 1.0 / area;
                    for y in y0..=y1 as usize {
                        let py = y as f32 + 0.5;
                        for x in x0..=x1 {
                            let px = x as f32 + 0.5;
                            let w1 = ((px - a.x) * (c2.y - a.y) - (py - a.y) * (c2.x - a.x)) * inv;
                            let w2 = ((b2.x - a.x) * (py - a.y) - (b2.y - a.y) * (px - a.x)) * inv;
                            let w0 = 1.0 - w1 - w2;
                            if w0 < -1e-5 || w1 < -1e-5 || w2 < -1e-5 {
                                continue;
                            }
                            let z = a.z * w0 + b2.z * w1 + c2.z * w2;
                            let i = (y - y_base) * w + x;
                            if z <= dep[i] {
                                continue;
                            }
                            let mut n =
                                (t.n[0] * w0 + t.n[1] * w1 + t.n[2] * w2).normalize_or_zero();
                            if n.z < 0.0 {
                                n = -n; // inside of an open surface
                            }
                            let l = 0.34 + 0.52 * n.dot(key).max(0.0) + 0.2 * n.dot(fill).max(0.0);
                            let spec =
                                (n.dot((key + Vec3::Z).normalize()).max(0.0)).powi(40) * 0.16;
                            let s = |v: u8| ((v as f32 * l).min(255.0) + 255.0 * spec).min(255.0);
                            if t.ghost {
                                let k = 0.22;
                                for q in 0..3 {
                                    col[i][q] =
                                        (col[i][q] as f32 * (1.0 - k) + s(t.c[q]) * k) as u8;
                                }
                            } else {
                                dep[i] = z;
                                idb[i] = t.id;
                                let c = match t.vc {
                                    Some(v) => std::array::from_fn(|q| {
                                        (v[0][q] as f32 * w0
                                            + v[1][q] as f32 * w1
                                            + v[2][q] as f32 * w2)
                                            as u8
                                    }),
                                    None => t.c,
                                };
                                col[i] = [s(c[0]) as u8, s(c[1]) as u8, s(c[2]) as u8];
                            }
                        }
                    }
                }
            }
        });

    let mut cv = Canvas {
        w,
        h,
        px: color,
        depth,
    };
    let bias = diag * 0.0025;
    for (it, m) in items.iter().zip(&meshes) {
        for e in 0..m.edge_start.len() - 1 {
            let hot = it.hot_edges.contains(&e);
            let pts: Vec<Vec3> = m.epos[m.edge_start[e] as usize..m.edge_start[e + 1] as usize]
                .iter()
                .map(|p| to(it.xf.pt(DVec3::new(p[0] as f64, p[1] as f64, p[2] as f64))))
                .collect();
            let (c, th, a) = if hot {
                (HOT, 3.2, 1.0)
            } else if it.ghost {
                ([120, 130, 145], 1.0, 0.35)
            } else {
                ([38, 44, 54], 1.3, 0.85)
            };
            for s in pts.windows(2) {
                cv.line(s[0], s[1], c, th * SS as f32 * 0.5, bias, a, hot);
            }
        }
    }

    // labels sit on the visible pixel of the element that is closest to its middle
    let mut legend = vec![];
    if o.labels != Labels::None {
        let mut anchors: Vec<(f32, f32, Value)> = vec![];
        match o.labels {
            Labels::Edges => {
                for (it, m) in items.iter().zip(&meshes) {
                    let t = it.shape.topo();
                    for (e, info) in t.edges.iter().enumerate() {
                        if info.name.is_empty() || info.convexity == "smooth" {
                            continue;
                        }
                        let pts: Vec<Vec3> = m.epos
                            [m.edge_start[e] as usize..m.edge_start[e + 1] as usize]
                            .iter()
                            .map(|p| {
                                to(it.xf.pt(DVec3::new(p[0] as f64, p[1] as f64, p[2] as f64)))
                            })
                            .collect();
                        let mut dense = vec![];
                        for s in pts.windows(2) {
                            for k in 0..8 {
                                dense.push(s[0].lerp(s[1], k as f32 / 8.0));
                            }
                        }
                        let vis: Vec<Vec3> = dense
                            .into_iter()
                            .filter(|p| cv.visible(*p, bias * 1.5))
                            .collect();
                        if vis.len() > 2 {
                            let p = vis[vis.len() / 2];
                            anchors.push((p.x, p.y, json!({"ref": info.name, "type": info.kind, "length": (info.length * 1e3).round() / 1e3, "body": it.name})));
                        }
                    }
                }
            }
            _ => {
                let faces = o.labels == Labels::Faces;
                let mut acc: std::collections::BTreeMap<usize, (f64, f64, f64)> =
                    Default::default();
                let slot = |id: u32| {
                    if faces {
                        id as usize
                    } else {
                        ids[id as usize].0 + 1
                    }
                };
                for y in (0..h).step_by(2) {
                    for x in (0..w).step_by(2) {
                        let id = idbuf[y * w + x];
                        if id != 0 {
                            let a = acc.entry(slot(id)).or_default();
                            a.0 += x as f64;
                            a.1 += y as f64;
                            a.2 += 1.0;
                        }
                    }
                }
                let mut best: std::collections::BTreeMap<usize, (f64, usize, usize)> =
                    Default::default();
                for y in (0..h).step_by(2) {
                    for x in (0..w).step_by(2) {
                        let id = idbuf[y * w + x];
                        if id == 0 {
                            continue;
                        }
                        let a = acc[&slot(id)];
                        let d = (x as f64 - a.0 / a.2).powi(2) + (y as f64 - a.1 / a.2).powi(2);
                        let b = best.entry(slot(id)).or_insert((f64::INFINITY, x, y));
                        if d < b.0 {
                            *b = (d, x, y);
                        }
                    }
                }
                for (s, (_, x, y)) in best {
                    if acc[&s].2 < 14.0 {
                        continue;
                    }
                    let v = if faces {
                        let (k, f) = ids[s];
                        let t = items[k].shape.topo();
                        let i = &t.faces[f];
                        json!({"ref": i.name, "type": i.kind, "area": (i.area * 1e3).round() / 1e3, "body": items[k].name})
                    } else {
                        json!({"body": items[s - 1].name})
                    };
                    anchors.push((x as f32, y as f32, v));
                }
            }
        }
        anchors.sort_by(|a, b| (a.1 as i32 / 40, a.0 as i32).cmp(&(b.1 as i32 / 40, b.0 as i32)));
        anchors.truncate(80);
        for (n, (x, y, mut v)) in anchors.into_iter().enumerate() {
            cv.tag(x, y, &format!("{}", n + 1));
            v["label"] = json!(n + 1);
            legend.push(v);
        }
    }

    if o.title {
        // axes in the corner
        let (ox, oy, len) = (
            34.0 * SS as f32,
            h as f32 - 34.0 * SS as f32,
            20.0 * SS as f32,
        );
        let mut ax: Vec<(DVec3, [u8; 3], &str)> = vec![
            (DVec3::X, [214, 60, 60], "X"),
            (DVec3::Y, [52, 150, 70], "Y"),
            (DVec3::Z, [50, 100, 220], "Z"),
        ];
        ax.sort_by(|a, b| a.0.dot(d).total_cmp(&b.0.dot(d)));
        for (v, c, n) in ax {
            let (x, y) = (v.dot(right) as f32, -v.dot(upv) as f32);
            if x.hypot(y) < 0.05 {
                continue;
            }
            cv.line(
                Vec3::new(ox, oy, 0.),
                Vec3::new(ox + x * len, oy + y * len, 0.),
                c,
                1.6 * SS as f32 * 0.5,
                0.,
                1.0,
                true,
            );
            cv.text(
                ox + x * len * 1.35 - 4.0 * SS as f32,
                oy + y * len * 1.35 - 4.0 * SS as f32,
                n,
                c,
                SS,
            );
        }
        cv.text(8.0 * SS as f32, 8.0 * SS as f32, &name, [70, 78, 92], SS);
        let s = format!("{:.1} mm wide", w as f64 / scale);
        cv.text(
            w as f32 - (s.len() * 8 * SS) as f32 - 8.0 * SS as f32,
            h as f32 - 16.0 * SS as f32,
            &s,
            [130, 138, 150],
            SS,
        );
    }
    Ok((cv.down(), legend))
}

struct Canvas {
    w: usize,
    h: usize,
    px: Vec<[u8; 3]>,
    depth: Vec<f32>,
}

impl Canvas {
    fn visible(&self, p: Vec3, bias: f32) -> bool {
        let (x, y) = (p.x as isize, p.y as isize);
        if x < 0 || y < 0 || x >= self.w as isize || y >= self.h as isize {
            return false;
        }
        // an edge is seen when nothing is clearly in front of it in its neighbourhood
        let mut ok = 0;
        for (dx, dy) in [(0, 0), (2, 0), (-2, 0), (0, 2), (0, -2)] {
            let (a, b) = (x + dx, y + dy);
            if a >= 0
                && b >= 0
                && a < self.w as isize
                && b < self.h as isize
                && p.z + bias >= self.depth[b as usize * self.w + a as usize]
            {
                ok += 1;
            }
        }
        ok >= 2
    }
    fn blend(&mut self, x: isize, y: isize, c: [u8; 3], a: f32) {
        if x >= 0 && y >= 0 && x < self.w as isize && y < self.h as isize {
            let p = &mut self.px[y as usize * self.w + x as usize];
            for k in 0..3 {
                p[k] = (p[k] as f32 * (1.0 - a) + c[k] as f32 * a) as u8;
            }
        }
    }
    #[allow(clippy::too_many_arguments)]
    fn line(&mut self, a: Vec3, b: Vec3, c: [u8; 3], th: f32, bias: f32, alpha: f32, on_top: bool) {
        let d = b - a;
        let len = d.x.hypot(d.y);
        if !len.is_finite() || len > 1e5 {
            return;
        }
        let n = (len.ceil() as usize).max(1);
        let r = (th.ceil() as isize).max(1);
        for i in 0..=n {
            let p = a + d * (i as f32 / n as f32);
            if !on_top && !self.visible(p, bias) {
                continue;
            }
            let (cx, cy) = (p.x as isize, p.y as isize);
            for y in -r..=r {
                for x in -r..=r {
                    let q = ((x * x + y * y) as f32).sqrt();
                    if q <= th * 0.5 + 0.3 {
                        self.blend(cx + x, cy + y, c, alpha);
                    }
                }
            }
        }
    }
    fn text(&mut self, x: f32, y: f32, s: &str, c: [u8; 3], k: usize) {
        use font8x8::UnicodeFonts;
        for (i, ch) in s.chars().enumerate() {
            let g = font8x8::BASIC_FONTS
                .get(ch)
                .or_else(|| font8x8::BASIC_FONTS.get('?'))
                .unwrap();
            for (r, row) in g.iter().enumerate() {
                for b in 0..8 {
                    if row >> b & 1 == 1 {
                        for v in 0..k {
                            for u in 0..k {
                                self.blend(
                                    x as isize + ((i * 8 + b) * k + u) as isize,
                                    y as isize + (r * k + v) as isize,
                                    c,
                                    1.0,
                                );
                            }
                        }
                    }
                }
            }
        }
    }
    fn tag(&mut self, x: f32, y: f32, s: &str) {
        let k = SS;
        let (tw, th) = ((s.len() * 8 * k) as f32, (8 * k) as f32);
        let (x0, y0) = (
            (x - tw / 2.0 - 4.0).clamp(2.0, (self.w as f32 - tw - 10.0).max(2.0)),
            (y - th / 2.0 - 4.0).clamp(2.0, (self.h as f32 - th - 10.0).max(2.0)),
        );
        for v in 0..(th + 8.0) as isize {
            for u in 0..(tw + 8.0) as isize {
                let border = v < 2 || u < 2 || v >= th as isize + 6 || u >= tw as isize + 6;
                self.blend(
                    x0 as isize + u,
                    y0 as isize + v,
                    if border {
                        [30, 60, 120]
                    } else {
                        [255, 255, 255]
                    },
                    if border { 1.0 } else { 0.92 },
                );
            }
        }
        self.text(x0 + 4.0, y0 + 4.0, s, [20, 40, 90], k);
    }
    fn down(self) -> Image {
        let (w, h) = (self.w / SS, self.h / SS);
        let px = (0..w * h)
            .into_par_iter()
            .map(|i| {
                let (x, y) = (i % w, i / w);
                let mut s = [0u32; 3];
                for v in 0..SS {
                    for u in 0..SS {
                        let p = self.px[(y * SS + v) * self.w + x * SS + u];
                        for k in 0..3 {
                            s[k] += p[k] as u32;
                        }
                    }
                }
                s.map(|v| (v / (SS * SS) as u32) as u8)
            })
            .collect();
        Image { w, h, px }
    }
}

impl Image {
    /// Puts pictures next to each other, two per row.
    pub fn grid(l: Vec<Image>) -> Image {
        if l.len() == 1 {
            return l.into_iter().next().unwrap();
        }
        let cols = 2;
        let (cw, ch) = (l[0].w, l[0].h);
        let rows = l.len().div_ceil(cols);
        let (w, h) = (cw * cols + (cols - 1) * 2, ch * rows + (rows - 1) * 2);
        let mut px = vec![[205, 210, 218]; w * h];
        for (i, m) in l.iter().enumerate() {
            let (x0, y0) = ((i % cols) * (cw + 2), (i / cols) * (ch + 2));
            for y in 0..m.h {
                px[(y0 + y) * w + x0..(y0 + y) * w + x0 + m.w]
                    .copy_from_slice(&m.px[y * m.w..(y + 1) * m.w]);
            }
        }
        Image { w, h, px }
    }
    pub fn png(&self) -> Vec<u8> {
        let mut out = vec![];
        {
            let mut e = png::Encoder::new(&mut out, self.w as u32, self.h as u32);
            e.set_color(png::ColorType::Rgb);
            e.set_depth(png::BitDepth::Eight);
            e.set_compression(png::Compression::Default);
            let mut w = e.write_header().expect("png header");
            w.write_image_data(self.px.as_flattened())
                .expect("png data");
        }
        out
    }
}

pub fn parse_color(s: &str) -> Option<[u8; 3]> {
    let s = s.trim_start_matches('#');
    if s.len() != 6 {
        return None;
    }
    let v = u32::from_str_radix(s, 16).ok()?;
    Some([(v >> 16) as u8, (v >> 8) as u8, v as u8])
}

/// Pleasant distinct colours for parts without their own.
pub fn auto_color(i: usize) -> [u8; 3] {
    const C: [[u8; 3]; 10] = [
        [168, 181, 198],
        [126, 168, 214],
        [150, 196, 160],
        [222, 178, 120],
        [196, 156, 206],
        [214, 148, 144],
        [130, 194, 198],
        [204, 200, 130],
        [164, 160, 220],
        [186, 170, 154],
    ];
    C[i % C.len()]
}
