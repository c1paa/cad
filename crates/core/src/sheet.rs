//! Sheet metal: a part bent from flat sheet along an open chain of lines, and its flat pattern.
//!
//! The lines of the sketch are one face of the sheet; the material lies to their right (or left with 'flip').
//! Every corner becomes a bend with the inner radius r, whichever face is inside. The flat length counts the
//! straight parts and, for each bend, the arc of the neutral layer at r + k·t (k is the K-factor).
use tenon_kernel::Curve;

pub struct Bend {
    /// angle in degrees: positive turns left along the chain
    pub angle: f64,
    /// distance of the bend's centre line from the start of the flat sheet
    pub at: f64,
    /// length of the bend zone in the flat
    pub allowance: f64,
}

pub struct Plan {
    /// closed outline of the section in sketch coordinates, named after what the faces become:
    /// face1 (the sketch side of the first line), back1 (the other side), bend1_in, bend1_out, start, end
    pub curves: Vec<(String, Curve)>,
    pub flat: f64,
    pub bends: Vec<Bend>,
}

fn unit(a: [f64; 2], b: [f64; 2]) -> ([f64; 2], f64) {
    let d = [b[0] - a[0], b[1] - a[1]];
    let l = d[0].hypot(d[1]);
    ([d[0] / l, d[1] / l], l)
}

/// Orders the lines of a sketch into one open chain of points.
pub fn chain(lines: &[([f64; 2], [f64; 2])]) -> Result<Vec<[f64; 2]>, String> {
    if lines.is_empty() {
        return Err("the profile has no lines: draw the sheet as a chain of lines".into());
    }
    let near = |p: [f64; 2], q: [f64; 2]| (p[0] - q[0]).hypot(p[1] - q[1]) < 1e-6;
    let mut left: Vec<([f64; 2], [f64; 2])> = lines.to_vec();
    let first = left.remove(0);
    let mut pts = vec![first.0, first.1];
    while !left.is_empty() {
        let end = *pts.last().unwrap();
        let start = pts[0];
        if let Some(i) = left.iter().position(|l| near(l.0, end) || near(l.1, end)) {
            let l = left.remove(i);
            pts.push(if near(l.0, end) { l.1 } else { l.0 });
        } else if let Some(i) = left
            .iter()
            .position(|l| near(l.0, start) || near(l.1, start))
        {
            let l = left.remove(i);
            pts.insert(0, if near(l.0, start) { l.1 } else { l.0 });
        } else {
            return Err(
                "the lines of the profile do not form one chain: they must join end to end".into(),
            );
        }
    }
    if pts.len() > 2 && near(pts[0], *pts.last().unwrap()) {
        return Err(
            "the profile is closed: a sheet metal part needs an open chain of lines".into(),
        );
    }
    Ok(pts)
}

pub fn plan(pts: &[[f64; 2]], t: f64, r: f64, k: f64, flip: bool) -> Result<Plan, String> {
    if t <= 0.0 {
        return Err("the thickness must be positive".into());
    }
    if r < 0.0 {
        return Err("the bend radius cannot be negative".into());
    }
    let n = pts.len();
    let s = if flip { -1.0 } else { 1.0 };
    let segs: Vec<([f64; 2], f64)> = (0..n - 1).map(|i| unit(pts[i], pts[i + 1])).collect();
    if segs.iter().any(|x| x.1 < 1e-9) {
        return Err("the profile has a line of no length".into());
    }
    // material side of each segment: its right normal, or the left one when flipped
    let mat = |d: [f64; 2]| [d[1] * s, -d[0] * s];
    let mut curves = vec![];
    // tangent points on the sketch line: where each segment's straight part starts and ends
    let mut a: Vec<[f64; 2]> = segs.iter().enumerate().map(|(i, _)| pts[i]).collect();
    let mut b: Vec<[f64; 2]> = segs.iter().enumerate().map(|(i, _)| pts[i + 1]).collect();
    let mut bends = vec![];
    let mut cut = vec![0.0; segs.len() * 2];
    for j in 1..n - 1 {
        let (u, v) = (segs[j - 1].0, segs[j].0);
        let th = (u[0] * v[1] - u[1] * v[0]).atan2(u[0] * v[0] + u[1] * v[1]);
        if th.abs() < 1e-9 {
            continue;
        }
        if th.abs() > std::f64::consts::PI - 1e-3 {
            return Err(
                "a corner folds back onto itself: a bend cannot reach 180 degrees here".into(),
            );
        }
        // a turn towards the material puts the other face inside: this face's radius grows by t
        let towards = th * s < 0.0;
        let rl = if towards { r + t } else { r };
        let back = rl * (th.abs() / 2.0).tan();
        cut[2 * (j - 1) + 1] = back;
        cut[2 * j] = back;
        let p = pts[j];
        let t1 = [p[0] - u[0] * back, p[1] - u[1] * back];
        let t2 = [p[0] + v[0] * back, p[1] + v[1] * back];
        b[j - 1] = t1;
        a[j] = t2;
        // the centre lies on the inside of the turn
        let side = if th > 0.0 {
            [-u[1], u[0]]
        } else {
            [u[1], -u[0]]
        };
        let c = [t1[0] + side[0] * rl, t1[1] + side[1] * rl];
        let ro = if towards { rl - t } else { rl + t };
        let ang = |q: [f64; 2]| (q[1] - c[1]).atan2(q[0] - c[0]);
        let (a0, a1) = if th > 0.0 {
            (ang(t1), ang(t1) + th.abs())
        } else {
            (ang(t2), ang(t2) + th.abs())
        };
        let nb = bends.len() + 1;
        for (rad, nm) in [
            (rl, if towards { "out" } else { "in" }),
            (ro, if towards { "in" } else { "out" }),
        ] {
            if rad > 1e-9 {
                curves.push((format!("bend{nb}_{nm}"), Curve::Arc { c, r: rad, a0, a1 }));
            }
        }
        bends.push((th, r));
    }
    for (i, (_, l)) in segs.iter().enumerate() {
        if cut[2 * i] + cut[2 * i + 1] > l + 1e-9 {
            return Err(format!(
                "line {} is {:.2} mm long, too short for the bends at its ends: they take {:.2} mm",
                i + 1,
                l,
                cut[2 * i] + cut[2 * i + 1]
            ));
        }
    }
    // straight parts on both faces
    let mut straight = vec![];
    for (i, (d, _)) in segs.iter().enumerate() {
        let m = mat(*d);
        let off = |p: [f64; 2]| [p[0] + m[0] * t, p[1] + m[1] * t];
        let l = ((b[i][0] - a[i][0]).powi(2) + (b[i][1] - a[i][1]).powi(2)).sqrt();
        straight.push(l);
        if l > 1e-9 {
            curves.push((format!("face{}", i + 1), Curve::Line { a: a[i], b: b[i] }));
            curves.push((
                format!("back{}", i + 1),
                Curve::Line {
                    a: off(a[i]),
                    b: off(b[i]),
                },
            ));
        }
    }
    // the two ends
    let (m0, m1) = (mat(segs[0].0), mat(segs[segs.len() - 1].0));
    curves.push((
        "edge_start".into(),
        Curve::Line {
            a: pts[0],
            b: [pts[0][0] + m0[0] * t, pts[0][1] + m0[1] * t],
        },
    ));
    let e = pts[n - 1];
    curves.push((
        "edge_end".into(),
        Curve::Line {
            a: e,
            b: [e[0] + m1[0] * t, e[1] + m1[1] * t],
        },
    ));
    // the flat: straight parts and the neutral layer of each bend
    let mut at = 0.0;
    let mut out = vec![];
    for (i, l) in straight.iter().enumerate() {
        at += l;
        if let Some((th, r)) = bends.get(i) {
            let ba = th.abs() * (r + k * t);
            out.push(Bend {
                angle: th.to_degrees(),
                at: at + ba / 2.0,
                allowance: ba,
            });
            at += ba;
        }
    }
    Ok(Plan {
        curves,
        flat: at,
        bends: out,
    })
}

/// The plan of a sketch whose lines form an open chain.
pub fn from_sketch(
    k: &crate::geo::SketchOut,
    t: f64,
    r: f64,
    kf: f64,
    flip: bool,
) -> Result<Plan, String> {
    let all = k.solved.curves();
    let lines: Vec<([f64; 2], [f64; 2])> = all
        .iter()
        .filter_map(|(_, c)| {
            if let Curve::Line { a, b } = c {
                Some((*a, *b))
            } else {
                None
            }
        })
        .collect();
    if all.len() != lines.len() {
        return Err(
            "the profile of sheet metal is made of lines only; bends come from the corners".into(),
        );
    }
    plan(&chain(&lines)?, t, r, kf, flip)
}

/// The section of a flange in the plane across its edge. The sheet lies at x <= 0 with its faces at y = 0 and
/// y = -t; the flange grows from the end face x = 0, bends by 'angle' degrees (positive towards +y) with the inner
/// radius r, then runs straight for 'length'. The curves are named after the faces they become.
pub fn flange_section(
    t: f64,
    r: f64,
    angle: f64,
    length: f64,
) -> Result<Vec<(String, Curve)>, String> {
    if t <= 0.0 {
        return Err("the sheet has no thickness here".into());
    }
    if r < 0.0 {
        return Err("the bend radius cannot be negative".into());
    }
    if length <= 0.0 {
        return Err("the flange length must be positive".into());
    }
    if angle.abs() < 1e-6 || angle.abs() >= 180.0 - 1e-3 {
        return Err("the flange angle must be between 0 and 180 degrees, either way".into());
    }
    let th = angle.abs().to_radians();
    // bent up; a flange bent down is the same mirrored about the middle of the sheet, y -> -t - y
    let (p0, p1) = (
        -std::f64::consts::FRAC_PI_2,
        -std::f64::consts::FRAC_PI_2 + th,
    );
    let c = [0.0, r];
    let at = |rad: f64, a: f64| [c[0] + rad * a.cos(), c[1] + rad * a.sin()];
    let d = [-p1.sin(), p1.cos()];
    let (pi, po) = (at(r, p1), at(r + t, p1));
    let (qi, qo) = (
        [pi[0] + d[0] * length, pi[1] + d[1] * length],
        [po[0] + d[0] * length, po[1] + d[1] * length],
    );
    let mut l: Vec<(String, Curve)> = vec![];
    if r > 1e-9 {
        l.push((
            "bend_in".into(),
            Curve::Arc {
                c,
                r,
                a0: p0,
                a1: p1,
            },
        ));
    }
    l.push((
        "bend_out".into(),
        Curve::Arc {
            c,
            r: r + t,
            a0: p0,
            a1: p1,
        },
    ));
    l.push((
        "root".into(),
        Curve::Line {
            a: [0.0, 0.0],
            b: [0.0, -t],
        },
    ));
    l.push(("inner".into(), Curve::Line { a: pi, b: qi }));
    l.push(("outer".into(), Curve::Line { a: po, b: qo }));
    l.push(("end".into(), Curve::Line { a: qi, b: qo }));
    if angle < 0.0 {
        let m = |q: [f64; 2]| [q[0], -t - q[1]];
        for (_, cv) in l.iter_mut() {
            *cv = match *cv {
                Curve::Line { a, b } => Curve::Line { a: m(a), b: m(b) },
                Curve::Arc { c, r, a0, a1 } => Curve::Arc {
                    c: m(c),
                    r,
                    a0: -a1,
                    a1: -a0,
                },
                ref x => x.clone(),
            };
        }
    }
    Ok(l)
}

/// The length a bend of 'angle' degrees takes in the flat, with inner radius r and K-factor k.
pub fn allowance(angle: f64, r: f64, t: f64, k: f64) -> f64 {
    angle.abs().to_radians() * (r + k * t)
}

/// The flat pattern as a DXF drawing: the outline of the blank and its bend lines on a layer of their own.
pub fn flat_dxf(p: &Plan, width: f64) -> String {
    let mut o = String::from(
        "0\nSECTION\n2\nHEADER\n9\n$INSUNITS\n70\n4\n0\nENDSEC\n0\nSECTION\n2\nENTITIES\n",
    );
    let mut line = |layer: &str, a: [f64; 2], b: [f64; 2]| {
        o += &format!(
            "0\nLINE\n8\n{layer}\n10\n{}\n20\n{}\n30\n0\n11\n{}\n21\n{}\n31\n0\n",
            a[0], a[1], b[0], b[1]
        );
    };
    let (l, w) = (p.flat, width);
    for (a, b) in [
        ([0.0, 0.0], [l, 0.0]),
        ([l, 0.0], [l, w]),
        ([l, w], [0.0, w]),
        ([0.0, w], [0.0, 0.0]),
    ] {
        line("OUTLINE", a, b);
    }
    for b in &p.bends {
        line(
            if b.angle > 0.0 {
                "BEND_UP"
            } else {
                "BEND_DOWN"
            },
            [b.at, 0.0],
            [b.at, w],
        );
    }
    o += "0\nENDSEC\n0\nEOF\n";
    o
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn an_l_bracket_unfolds_by_the_k_factor() {
        // 40 and 30 mm legs along the inside, 2 mm sheet, inner radius 2, k 0.44
        let p = plan(
            &[[0.0, 30.0], [0.0, 0.0], [40.0, 0.0]],
            2.0,
            2.0,
            0.44,
            false,
        )
        .unwrap();
        // the line face is inside the bend here: straight parts lose r each
        let ba = std::f64::consts::FRAC_PI_2 * (2.0 + 0.44 * 2.0);
        assert!((p.flat - (28.0 + 38.0 + ba)).abs() < 1e-9, "{}", p.flat);
        assert_eq!(p.bends.len(), 1);
        assert!((p.bends[0].angle - 90.0).abs() < 1e-9);
        // flipped, the line face is outside: the radius on it is r + t
        let q = plan(
            &[[0.0, 30.0], [0.0, 0.0], [40.0, 0.0]],
            2.0,
            2.0,
            0.44,
            true,
        )
        .unwrap();
        assert!((q.flat - (26.0 + 36.0 + ba)).abs() < 1e-9, "{}", q.flat);
        assert!(plan(
            &[[0.0, 1.0], [0.0, 0.0], [40.0, 0.0]],
            2.0,
            2.0,
            0.44,
            false
        )
        .is_err());
    }
    #[test]
    fn a_flange_section_closes_up_and_down() {
        for ang in [90.0, -90.0, 45.0, -135.0] {
            let l = flange_section(2.0, 1.0, ang, 20.0).unwrap();
            // every end point meets another curve's end point
            let mut ends = vec![];
            for (_, c) in &l {
                match c {
                    Curve::Line { a, b } => ends.extend([*a, *b]),
                    Curve::Arc { c, r, a0, a1 } => ends.extend([
                        [c[0] + r * a0.cos(), c[1] + r * a0.sin()],
                        [c[0] + r * a1.cos(), c[1] + r * a1.sin()],
                    ]),
                    _ => unreachable!(),
                }
            }
            for p in &ends {
                let n = ends
                    .iter()
                    .filter(|q| (q[0] - p[0]).hypot(q[1] - p[1]) < 1e-9)
                    .count();
                assert_eq!(n, 2, "angle {ang}: {p:?} in {ends:?}");
            }
        }
        // a 90 degree flange up ends at x = r + t, from y = r to y = r + 20
        let l = flange_section(2.0, 1.0, 90.0, 20.0).unwrap();
        let Some((_, Curve::Line { a, b })) = l.iter().find(|x| x.0 == "outer") else {
            panic!()
        };
        assert!(
            (a[0] - 3.0).abs() < 1e-9 && (a[1] - 1.0).abs() < 1e-9 && (b[1] - 21.0).abs() < 1e-9,
            "{a:?} {b:?}"
        );
        assert!(flange_section(2.0, 1.0, 180.0, 5.0).is_err());
    }
}
