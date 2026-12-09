//! Times the sketch solver on one large connected sketch: a grid of rectangles, each with horizontal and vertical
//! sides, two sizes and its corner placed from the neighbour, so that the whole grid is one component. Every 50th
//! rectangle repeats a constraint (redundant); with `conflicts`, every 97th gets a diagonal that cannot hold.
//!
//!   cargo run -p tenon-core --release --example big_sketch -- [elements ...] [conflicts]
//!
//! Elements are lines (four per rectangle), default 500 1000 2000. Also times 2000 solves of a small sketch (eight
//! linked rectangles), the case that must not get slower. Prints one line per sketch and a JSON summary at the end.
use serde_json::{json, Value};
use std::time::Instant;
use tenon_core::expr::Scope;
use tenon_core::sketch::{solve, Items, Solved};
use tenon_core::sketch_check::{analyse, default_tol};

/// A grid of `n / 4` rectangles 20 x 12, 30 apart in x and 20 in y, drawn a little off.
pub fn grid(n: usize, conflicts: bool) -> (Items, Items) {
    let rects = (n / 4).max(1);
    let cols = (rects as f64).sqrt().ceil() as usize;
    let (mut ents, mut cons): (Items, Items) = (vec![], vec![]);
    let mut c = |v: Value| cons.push((format!("c{}", cons.len() + 1), v));
    // a fixed, small, deterministic wobble
    let wob = |k: usize, i: usize| ((k * 7 + i * 13) % 11) as f64 * 0.05 - 0.25;
    for k in 0..rects {
        let (gx, gy) = (k % cols, k / cols);
        let (x, y) = (gx as f64 * 30.0, gy as f64 * 20.0);
        let p = [[x, y], [x + 20.0, y], [x + 20.0, y + 12.0], [x, y + 12.0]];
        let e: Vec<String> = (1..=4).map(|i| format!("e{}", 4 * k + i)).collect();
        for i in 0..4 {
            let (a, b) = (p[i], p[(i + 1) % 4]);
            ents.push((e[i].clone(), json!({"type": "line", "a": [a[0] + wob(k, i), a[1] - wob(k, i + 1)], "b": [b[0] - wob(k, i + 2), b[1] + wob(k, i + 3)]})));
        }
        for i in 0..4 {
            c(json!({"type": "coincident", "of": [format!("{}.b", e[i]), format!("{}.a", e[(i + 1) % 4])]}));
        }
        c(json!({"type": "horizontal", "of": [e[0]]}));
        c(json!({"type": "horizontal", "of": [e[2]]}));
        c(json!({"type": "vertical", "of": [e[1]]}));
        c(json!({"type": "vertical", "of": [e[3]]}));
        c(json!({"type": "distance", "of": [e[0]], "value": 20}));
        c(json!({"type": "distance", "of": [e[1]], "value": 12}));
        let me = format!("{}.a", e[0]);
        if k == 0 {
            c(json!({"type": "coincident", "of": [me, "o"]}));
        } else if gx > 0 {
            let left = format!("e{}.a", 4 * (k - 1) + 1);
            c(json!({"type": "horizontal", "of": [left, me]}));
            c(json!({"type": "distance_x", "of": [left, me], "value": 30}));
        } else {
            let below = format!("e{}.a", 4 * (k - cols) + 1);
            c(json!({"type": "vertical", "of": [below, me]}));
            c(json!({"type": "distance_y", "of": [below, me], "value": 20}));
        }
        if k % 50 == 25 {
            c(json!({"type": "parallel", "of": [e[0], e[2]]}));
        }
        if conflicts && k % 97 == 48 {
            c(json!({"type": "distance", "of": [format!("{}.a", e[0]), format!("{}.b", e[1])], "value": 25}));
        }
    }
    (ents, cons)
}

fn run(ents: &Items, cons: &Items) -> Solved {
    solve(ents, cons, &Scope::default(), &|_| Err("no external geometry".into()), None)
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let conflicts = args.iter().any(|a| a == "conflicts");
    let mut sizes: Vec<usize> = args.iter().filter_map(|x| x.parse().ok()).collect();
    if sizes.is_empty() {
        sizes = vec![500, 1000, 2000];
    }
    let mut out = vec![];
    // the small case: 2000 solves of eight linked rectangles
    let (se, sc) = grid(32, false);
    let t = Instant::now();
    for _ in 0..2000 {
        assert!(run(&se, &sc).dof == 0);
    }
    let small = t.elapsed().as_secs_f64() * 1000.0 / 2000.0;
    println!("{:>6} elements: {small:9.3} ms per solve", 32);
    for n in sizes {
        let (ents, cons) = grid(n, conflicts);
        let t = Instant::now();
        let s = run(&ents, &cons);
        let ms = t.elapsed().as_secs_f64() * 1000.0;
        let t = Instant::now();
        let a = analyse(&s, default_tol(&s));
        let ams = t.elapsed().as_secs_f64() * 1000.0;
        println!(
            "{n:>6} elements, {} constraints: solve {ms:9.1} ms, analyse {ams:7.1} ms; solved {}, dof {}, groups {}, suggest {}, open ends {}",
            cons.len(),
            s.solved,
            s.dof,
            s.groups.len(),
            s.suggest.len(),
            a.open.len()
        );
        out.push(json!({"elements": n, "constraints": cons.len(), "solve_ms": ms, "analyse_ms": ams, "solved": s.solved, "dof": s.dof, "groups": s.groups.len()}));
    }
    println!("{}", json!({"small_ms": small, "conflicts": conflicts, "sketches": out}));
}
