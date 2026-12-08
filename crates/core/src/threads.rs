//! Thread tables for holes: ISO metric coarse and fine, UNC and UNF, pipe G (BSPP). See decisions/0010, 0013 and 0020.
//!
//! Every number comes from the standard named above its table (or from an open reference that repeats it). FreeCAD's
//! `src/Mod/PartDesign/App/FeatureHole.cpp` was used only to cross-check values, nothing is copied from it (decisions/0002).
//! All sizes are in millimetres; inch tables are written in inches as the standards give them and converted here.
use std::sync::OnceLock;

/// A family of threads. Conical series (NPT, BSPT) come in prompt 20 and get their own variants here.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Series {
    /// ISO metric coarse, ISO 261 / ISO 262
    IsoCoarse,
    /// ISO metric fine, ISO 261 / ISO 262
    IsoFine,
    /// Unified National Coarse, ASME B1.1
    Unc,
    /// Unified National Fine, ASME B1.1
    Unf,
    /// pipe thread, parallel, ISO 228-1 (BSPP)
    G,
}

impl Series {
    pub const ALL: [Series; 5] = [Series::IsoCoarse, Series::IsoFine, Series::Unc, Series::Unf, Series::G];
    /// The id used in documents and tool arguments (`series` of `hole`).
    pub fn id(self) -> &'static str {
        match self {
            Series::IsoCoarse => "iso",
            Series::IsoFine => "iso_fine",
            Series::Unc => "unc",
            Series::Unf => "unf",
            Series::G => "g",
        }
    }
    pub fn from_id(s: &str) -> Option<Series> {
        Series::ALL.into_iter().find(|x| x.id() == s)
    }
    /// Countersink angle of the matching flat head screws: 90° for ISO 10642, 82° for ASME B18.3.
    pub fn csink_angle(self) -> f64 {
        match self {
            Series::Unc | Series::Unf => 82.0,
            _ => 90.0,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Thread {
    pub series: Series,
    /// designation as written on drawings: M8, M8x1, 1/4-20 UNC, #10-32 UNF, G1/2
    pub name: &'static str,
    /// nominal (major) diameter
    pub d: f64,
    pub pitch: f64,
    /// drill for tapping
    pub tap_drill: f64,
    /// clearance hole for a screw of this size: close, normal, loose; none for pipe threads
    pub clearance: Option<[f64; 3]>,
    /// counterbore for a socket head cap screw: diameter, depth
    pub cbore: Option<(f64, f64)>,
    /// countersink diameter for a flat (countersunk) socket head screw
    pub csink: Option<f64>,
    /// change of diameter per unit length (1/16 for NPT and BSPT); 0 for every series here
    pub taper: f64,
}

const IN: f64 = 25.4;

// ISO metric coarse.
// d and pitch: ISO 261 (first, second and third choice sizes M1.6 - M64), basic profile ISO 68-1 / ISO 262.
// tap drill: ISO 2306 / DIN 336, d - P rounded to the drill series.
// clearance (fine, medium, coarse series): ISO 273.
// counterbore for ISO 4762 heads (head diameter dk max, head height k = d): diameter after DIN 974-1, depth k + 0.4.
//   M1.6 - M2.5 have dk max + 0.5 and M2 depth k + 0.3: the values Tenon used before this table, kept so that old
//   documents keep their geometry. Sizes without an ISO 4762 / DIN 912 head (M3.5, M39, M45, M52, M60) have none.
// countersink: ISO 10642, theoretical head diameter dk (sharp edge), M3 - M20. M2 and M2.5 keep Tenon's earlier values
//   (no ISO 10642 size); other sizes have none.
#[rustfmt::skip]
const ISO_COARSE: [(&str, f64, f64, f64, [f64; 3], Option<(f64, f64)>, Option<f64>); 29] = [
    ("M1.6", 1.6, 0.35, 1.25, [1.7, 1.8, 2.0], Some((3.5, 2.0)), None),
    ("M2", 2.0, 0.4, 1.6, [2.2, 2.4, 2.6], Some((4.3, 2.3)), Some(4.4)),
    ("M2.5", 2.5, 0.45, 2.05, [2.7, 2.9, 3.1], Some((5.0, 2.9)), Some(5.5)),
    ("M3", 3.0, 0.5, 2.5, [3.2, 3.4, 3.6], Some((6.5, 3.4)), Some(6.72)),
    ("M3.5", 3.5, 0.6, 2.9, [3.7, 3.9, 4.2], None, None),
    ("M4", 4.0, 0.7, 3.3, [4.3, 4.5, 4.8], Some((8.0, 4.4)), Some(8.96)),
    ("M5", 5.0, 0.8, 4.2, [5.3, 5.5, 5.8], Some((10.0, 5.4)), Some(11.2)),
    ("M6", 6.0, 1.0, 5.0, [6.4, 6.6, 7.0], Some((11.0, 6.4)), Some(13.44)),
    ("M8", 8.0, 1.25, 6.8, [8.4, 9.0, 10.0], Some((15.0, 8.6)), Some(17.92)),
    ("M10", 10.0, 1.5, 8.5, [10.5, 11.0, 12.0], Some((18.0, 10.6)), Some(22.4)),
    ("M12", 12.0, 1.75, 10.2, [13.0, 13.5, 14.5], Some((20.0, 12.6)), Some(26.88)),
    ("M14", 14.0, 2.0, 12.0, [15.0, 15.5, 16.5], Some((24.0, 14.4)), Some(30.8)),
    ("M16", 16.0, 2.0, 14.0, [17.0, 17.5, 18.5], Some((26.0, 16.6)), Some(33.6)),
    ("M18", 18.0, 2.5, 15.5, [19.0, 20.0, 21.0], Some((30.0, 18.4)), None),
    ("M20", 20.0, 2.5, 17.5, [21.0, 22.0, 24.0], Some((33.0, 20.6)), Some(40.32)),
    ("M22", 22.0, 2.5, 19.5, [23.0, 24.0, 26.0], Some((36.0, 22.4)), None),
    ("M24", 24.0, 3.0, 21.0, [25.0, 26.0, 28.0], Some((40.0, 24.4)), None),
    ("M27", 27.0, 3.0, 24.0, [28.0, 30.0, 32.0], Some((46.0, 27.4)), None),
    ("M30", 30.0, 3.5, 26.5, [31.0, 33.0, 35.0], Some((50.0, 30.4)), None),
    ("M33", 33.0, 3.5, 29.5, [34.0, 36.0, 38.0], Some((54.0, 33.4)), None),
    ("M36", 36.0, 4.0, 32.0, [37.0, 39.0, 42.0], Some((58.0, 36.4)), None),
    ("M39", 39.0, 4.0, 35.0, [40.0, 42.0, 45.0], None, None),
    ("M42", 42.0, 4.5, 37.5, [43.0, 45.0, 48.0], Some((69.0, 42.4)), None),
    ("M45", 45.0, 4.5, 40.5, [46.0, 48.0, 52.0], None, None),
    ("M48", 48.0, 5.0, 43.0, [50.0, 52.0, 56.0], Some((78.0, 48.4)), None),
    ("M52", 52.0, 5.0, 47.0, [54.0, 56.0, 62.0], None, None),
    ("M56", 56.0, 5.5, 50.5, [58.0, 62.0, 66.0], Some((93.0, 56.4)), None),
    ("M60", 60.0, 5.5, 54.5, [62.0, 66.0, 70.0], None, None),
    ("M64", 64.0, 6.0, 58.0, [66.0, 70.0, 74.0], Some((106.0, 64.4)), None),
];

// ISO metric fine: the usual fine pitch of each size from ISO 261 (and the second one for M10 and M12).
// tap drill: ISO 2306 / DIN 13-5..10, d - P rounded to the drill series. Clearance, counterbore and countersink depend
// on the screw head only and are those of the coarse size above (ISO 273, DIN 974-1, ISO 10642).
#[rustfmt::skip]
const ISO_FINE: [(&str, f64, f64, f64); 23] = [
    ("M8x1", 8.0, 1.0, 7.0), ("M10x1.25", 10.0, 1.25, 8.8), ("M10x1", 10.0, 1.0, 9.0), ("M12x1.5", 12.0, 1.5, 10.5),
    ("M12x1.25", 12.0, 1.25, 10.8), ("M14x1.5", 14.0, 1.5, 12.5), ("M16x1.5", 16.0, 1.5, 14.5), ("M18x1.5", 18.0, 1.5, 16.5),
    ("M20x1.5", 20.0, 1.5, 18.5), ("M22x1.5", 22.0, 1.5, 20.5), ("M24x2", 24.0, 2.0, 22.0), ("M27x2", 27.0, 2.0, 25.0),
    ("M30x2", 30.0, 2.0, 28.0), ("M33x2", 33.0, 2.0, 31.0), ("M36x3", 36.0, 3.0, 33.0), ("M39x3", 39.0, 3.0, 36.0),
    ("M42x3", 42.0, 3.0, 39.0), ("M45x3", 45.0, 3.0, 42.0), ("M48x3", 48.0, 3.0, 45.0), ("M52x4", 52.0, 4.0, 48.0),
    ("M56x4", 56.0, 4.0, 52.0), ("M60x4", 60.0, 4.0, 56.0), ("M64x4", 64.0, 4.0, 60.0),
];

// Inch sizes shared by UNC and UNF: nominal, basic major diameter (in), clearance close, normal, loose (mm),
// counterbore diameter (in) for ASME B18.3 socket head cap screws, countersink diameter (in) for B18.3 flat
// socket head screws (82°, theoretical sharp head diameter).
// major diameter: ASME B1.1 (#N: 0.060 + 0.013 N).
// clearance: ASME B18.2.8 table of inch clearance holes, given here in mm rounded to 0.1. 9/16 is missing from the
//   reference used and follows the allowances of its neighbours 1/2 and 5/8 (+1/32, +1/16, +7/64 in).
// counterbore: the usual recommendation for B18.3 heads (head diameter plus clearance); depth = head height (= nominal
//   diameter, ASME B18.3) + 0.4 mm, as for metric. #3, #12 and 9/16 have no B18.3 socket head in that list, so none.
#[rustfmt::skip]
const INCH: [(&str, f64, [f64; 3], Option<f64>, Option<f64>); 18] = [
    ("#2", 0.086, [2.4, 2.6, 2.9], Some(3.0 / 16.0), Some(0.197)),
    ("#3", 0.099, [2.7, 2.9, 3.3], None, Some(0.226)),
    ("#4", 0.112, [3.0, 3.3, 3.7], Some(7.0 / 32.0), Some(0.255)),
    ("#5", 0.125, [3.6, 4.0, 4.4], Some(1.0 / 4.0), Some(0.281)),
    ("#6", 0.138, [3.9, 4.3, 4.7], Some(9.0 / 32.0), Some(0.307)),
    ("#8", 0.164, [4.6, 5.0, 5.4], Some(5.0 / 16.0), Some(0.359)),
    ("#10", 0.190, [5.2, 5.6, 6.0], Some(3.0 / 8.0), Some(0.411)),
    ("#12", 0.216, [5.8, 6.2, 6.6], None, None),
    ("1/4", 0.250, [6.8, 7.1, 7.5], Some(7.0 / 16.0), Some(0.531)),
    ("5/16", 0.3125, [8.3, 8.7, 9.1], Some(17.0 / 32.0), Some(0.656)),
    ("3/8", 0.375, [9.9, 10.3, 10.7], Some(5.0 / 8.0), Some(0.781)),
    ("7/16", 0.4375, [11.5, 11.9, 12.3], Some(23.0 / 32.0), Some(0.844)),
    ("1/2", 0.500, [13.5, 14.3, 15.5], Some(13.0 / 16.0), Some(0.938)),
    ("9/16", 0.5625, [15.1, 15.9, 17.1], None, None),
    ("5/8", 0.625, [16.7, 17.5, 18.6], Some(1.0), Some(1.188)),
    ("3/4", 0.750, [19.8, 20.6, 23.0], Some(1.0 + 3.0 / 16.0), Some(1.438)),
    ("7/8", 0.875, [23.0, 23.8, 26.2], Some(1.0 + 3.0 / 8.0), Some(1.688)),
    ("1", 1.000, [26.2, 27.8, 29.4], Some(1.0 + 5.0 / 8.0), Some(1.938)),
];

// UNC: designation, threads per inch (ASME B1.1), tap drill (in) for about 75 % thread depth (the common drill: #2-56 #50,
// 1/4-20 #7 = 0.201, 1/2-13 27/64 ...), in the order of INCH.
#[rustfmt::skip]
const UNC: [(&str, f64, f64); 18] = [
    ("#2-56 UNC", 56.0, 0.0700), ("#3-48 UNC", 48.0, 0.0785), ("#4-40 UNC", 40.0, 0.0890), ("#5-40 UNC", 40.0, 0.1015),
    ("#6-32 UNC", 32.0, 0.1065), ("#8-32 UNC", 32.0, 0.1360), ("#10-24 UNC", 24.0, 0.1495), ("#12-24 UNC", 24.0, 0.1770),
    ("1/4-20 UNC", 20.0, 0.2010), ("5/16-18 UNC", 18.0, 0.2570), ("3/8-16 UNC", 16.0, 0.3125), ("7/16-14 UNC", 14.0, 0.3680),
    ("1/2-13 UNC", 13.0, 27.0 / 64.0), ("9/16-12 UNC", 12.0, 31.0 / 64.0), ("5/8-11 UNC", 11.0, 17.0 / 32.0),
    ("3/4-10 UNC", 10.0, 21.0 / 32.0), ("7/8-9 UNC", 9.0, 49.0 / 64.0), ("1-8 UNC", 8.0, 7.0 / 8.0),
];

// UNF: designation, threads per inch (ASME B1.1), tap drill (in) for about 75 % thread depth (#10-32 #21 = 0.159,
// 1/4-28 #3 = 0.213 ...), in the order of INCH.
#[rustfmt::skip]
const UNF: [(&str, f64, f64); 18] = [
    ("#2-64 UNF", 64.0, 0.0700), ("#3-56 UNF", 56.0, 0.0820), ("#4-48 UNF", 48.0, 0.0935), ("#5-44 UNF", 44.0, 0.1040),
    ("#6-40 UNF", 40.0, 0.1130), ("#8-36 UNF", 36.0, 0.1360), ("#10-32 UNF", 32.0, 0.1590), ("#12-28 UNF", 28.0, 0.1820),
    ("1/4-28 UNF", 28.0, 0.2130), ("5/16-24 UNF", 24.0, 0.2720), ("3/8-24 UNF", 24.0, 0.3320), ("7/16-20 UNF", 20.0, 25.0 / 64.0),
    ("1/2-20 UNF", 20.0, 29.0 / 64.0), ("9/16-18 UNF", 18.0, 33.0 / 64.0), ("5/8-18 UNF", 18.0, 37.0 / 64.0),
    ("3/4-16 UNF", 16.0, 11.0 / 16.0), ("7/8-14 UNF", 14.0, 13.0 / 16.0), ("1-12 UNF", 12.0, 59.0 / 64.0),
];

// G (BSPP): ISO 228-1 table 1, major diameter d (mm) and threads per inch; tap drill (mm) is the usual workshop drill just
// above the minor diameter D1 of ISO 228-1 (1/2: D1 = 18.631, drill 19). Pipe threads take no screw, so no clearance,
// counterbore or countersink.
#[rustfmt::skip]
const G: [(&str, f64, f64, f64); 13] = [
    ("G1/8", 9.728, 28.0, 8.8), ("G1/4", 13.157, 19.0, 11.8), ("G3/8", 16.662, 19.0, 15.25), ("G1/2", 20.955, 14.0, 19.0),
    ("G5/8", 22.911, 14.0, 21.0), ("G3/4", 26.441, 14.0, 24.5), ("G7/8", 30.201, 14.0, 28.25), ("G1", 33.249, 11.0, 30.75),
    ("G1 1/8", 37.897, 11.0, 35.5), ("G1 1/4", 41.910, 11.0, 39.5), ("G1 1/2", 47.803, 11.0, 45.25), ("G1 3/4", 53.746, 11.0, 51.0),
    ("G2", 59.614, 11.0, 57.0),
];

/// Every thread Tenon knows, series after series.
pub fn all() -> &'static [Thread] {
    static T: OnceLock<Vec<Thread>> = OnceLock::new();
    T.get_or_init(|| {
        let mut v = vec![];
        for (name, d, pitch, tap_drill, c, cbore, csink) in ISO_COARSE {
            v.push(Thread { series: Series::IsoCoarse, name, d, pitch, tap_drill, clearance: Some(c), cbore, csink, taper: 0.0 });
        }
        for (name, d, pitch, tap_drill) in ISO_FINE {
            let c = &ISO_COARSE.iter().find(|r| r.1 == d).expect("fine size has a coarse size");
            v.push(Thread { series: Series::IsoFine, name, d, pitch, tap_drill, clearance: Some(c.4), cbore: c.5, csink: c.6, taper: 0.0 });
        }
        for (series, rows) in [(Series::Unc, UNC), (Series::Unf, UNF)] {
            for ((name, tpi, tap), (_, d, c, cb, cs)) in rows.into_iter().zip(INCH) {
                v.push(Thread {
                    series,
                    name,
                    d: d * IN,
                    pitch: IN / tpi,
                    tap_drill: tap * IN,
                    clearance: Some(c),
                    cbore: cb.map(|x| (x * IN, d * IN + 0.4)),
                    csink: cs.map(|x| x * IN),
                    taper: 0.0,
                });
            }
        }
        for (name, d, tpi, tap_drill) in G {
            v.push(Thread { series: Series::G, name, d, pitch: IN / tpi, tap_drill, clearance: None, cbore: None, csink: None, taper: 0.0 });
        }
        v
    })
}

/// The written forms one thread answers to, normalised by `norm`.
fn aliases(t: &Thread) -> Vec<String> {
    let n = norm(t.name);
    let mut v = vec![n.clone()];
    match t.series {
        Series::IsoCoarse => v.push(format!("{n}X{}", crate::draw::num(t.pitch))),
        Series::Unc | Series::Unf => {
            let s = if t.series == Series::Unc { "UNC" } else { "UNF" };
            let base = n.trim_end_matches(s).to_string(); // "1/4-20"
            let size = base.split('-').next().unwrap_or("").to_string(); // "1/4"
            v.push(base.trim_start_matches('#').to_string() + s);
            v.push(format!("{size}{s}"));
            // without the series name the pitch tells it: 1/4-20 is UNC, 1/4-28 is UNF
            v.push(base.clone());
            v.push(base.trim_start_matches('#').to_string());
        }
        Series::G => {
            v.push(n.trim_start_matches('G').to_string() + "BSPP");
            v.push(format!("BSPP{}", n.trim_start_matches('G')));
        }
        Series::IsoFine => {}
    }
    v
}

/// Upper case, no spaces or inch marks, × and * as X, "No.10" as #10, "1 1/2" as 1-1/2.
fn norm(s: &str) -> String {
    let s = s.trim().to_uppercase().replace(['×', '*'], "X").replace(['"', '\u{201d}'], "").replace(',', ".").replace("NO.", "#");
    // a space between a whole number and a fraction joins them with a dash: G1 1/2 -> G1-1/2
    let c: Vec<char> = s.chars().collect();
    let mut o = String::new();
    for (i, ch) in c.iter().enumerate() {
        if ch.is_whitespace() {
            let prev = o.chars().last();
            let rest: String = c[i..].iter().skip_while(|x| x.is_whitespace()).take_while(|x| !x.is_whitespace()).collect();
            if prev.is_some_and(|p| p.is_ascii_digit()) && rest.contains('/') && rest.starts_with(|x: char| x.is_ascii_digit()) && !o.ends_with(|x: char| x == '-') && !o.contains('/') {
                o.push('-');
            }
            continue;
        }
        o.push(*ch);
    }
    // tolerance classes are not part of the size: M8-6H, M8x1-6g, 1/4-20 UNC-2B
    let o = o.replace("UNC-2B", "UNC").replace("UNF-2B", "UNF").replace("UNC-2A", "UNC").replace("UNF-2A", "UNF");
    match o.split_once('-') {
        Some((m, _)) if o.starts_with('M') => m.to_string(),
        _ => o,
    }
}

fn lev(a: &str, b: &str) -> usize {
    let b: Vec<char> = b.chars().collect();
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, ca) in a.chars().enumerate() {
        let mut prev = row[0];
        row[0] = i + 1;
        for j in 0..b.len() {
            let cur = row[j + 1];
            row[j + 1] = (prev + usize::from(ca != b[j])).min(row[j] + 1).min(cur + 1);
            prev = cur;
        }
    }
    row[b.len()]
}

/// Finds a thread by designation: M8, M8x1, M8×1, 1/4-20 UNC, #10-32 UNF, G1/2, G1 1/2. With a series, a bare size
/// of that series also works (1/4 with unc, 1/2 with g, 8 with iso).
pub fn find(s: &str, series: Option<Series>) -> Option<&'static Thread> {
    let n = norm(s);
    if n.is_empty() {
        return None;
    }
    let hit = |n: &str, only: Option<Series>| all().iter().filter(|t| only.is_none_or(|x| t.series == x)).find(|t| aliases(t).iter().any(|a| a == n));
    if let Some(t) = series.and_then(|x| hit(&n, Some(x))) {
        return Some(t);
    }
    if let Some(t) = hit(&n, None) {
        return Some(t);
    }
    let x = series?;
    let with = match x {
        Series::IsoCoarse | Series::IsoFine if !n.starts_with('M') => format!("M{n}"),
        Series::Unc if !n.ends_with("UNC") => format!("{n}UNC"),
        Series::Unf if !n.ends_with("UNF") => format!("{n}UNF"),
        Series::G if !n.starts_with('G') => format!("G{n}"),
        _ => return None,
    };
    hit(&with, Some(x))
}

/// The first number of a normalised designation: 8 of M8X1, 0.25 of 1/4-20UNC, 1.5 of G1-1/2.
fn lead(s: &str) -> Option<f64> {
    let s = s.trim_start_matches(|c: char| !c.is_ascii_digit());
    let end = s.find(|c: char| !(c.is_ascii_digit() || c == '.' || c == '/' || c == '-')).unwrap_or(s.len());
    let s = &s[..end];
    let frac = |x: &str| -> Option<f64> {
        match x.split_once('/') {
            Some((a, b)) => Some(a.parse::<f64>().ok()? / b.parse::<f64>().ok()?),
            None => x.parse().ok(),
        }
    };
    let mut parts = s.split('-');
    let first = parts.next()?;
    let a = frac(first)?;
    match parts.next() {
        // whole and fraction (1-1/2); a thread count after the size (1/4-20) is not part of it
        Some(b) if !first.contains('/') && b.contains('/') => Some(a + frac(b).unwrap_or(0.0)),
        _ => Some(a),
    }
}

/// The three designations closest to a mistyped one.
pub fn nearest(s: &str, series: Option<Series>) -> Vec<&'static str> {
    let n = norm(s);
    let mut l: Vec<(usize, usize, usize, &'static str)> = all()
        .iter()
        .enumerate()
        .filter(|(_, t)| series.is_none_or(|x| t.series == x))
        .map(|(i, t)| {
            let al = aliases(t);
            let e = al.iter().map(|a| lev(&n, a)).min().unwrap_or(usize::MAX);
            // among equally close spellings, the nearest size: M7 gives M6 and M8 before M2
            let size = match (lead(&n), lead(&al[0])) {
                (Some(a), Some(b)) => ((a - b).abs() * 1000.0) as usize,
                _ => usize::MAX,
            };
            (e, size, i, t.name)
        })
        .collect();
    l.sort();
    l.into_iter().take(3).map(|x| x.3).collect()
}

/// `find`, or an error that names the three closest designations and the forms that are understood.
pub fn lookup(s: &str, series: Option<Series>) -> Result<&'static Thread, String> {
    find(s, series).ok_or_else(|| {
        format!(
            "unknown thread '{s}'{}. Nearest: {}. Write metric as M8 or M8x1, inch as 1/4-20 UNC or #10-32 UNF, pipe as G1/2",
            series.map(|x| format!(" in series {}", x.id())).unwrap_or_default(),
            nearest(s, series).join(", ")
        )
    })
}

/// The thread that a ring between these two diameters belongs to: a screw of nominal diameter `outer` in a hole drilled
/// for tapping, `inner` wide. Of the threads whose nominal diameter fits, the one whose tap drill is closest wins.
pub fn between(inner: f64, outer: f64) -> Option<&'static Thread> {
    all()
        .iter()
        .filter(|t| (t.d - outer).abs() < 0.02 * outer && (0.7..0.95).contains(&(inner / outer)) && (inner - t.tap_drill).abs() <= t.pitch.max(0.1 * outer))
        .min_by(|a, b| (inner - a.tap_drill).abs().total_cmp(&(inner - b.tap_drill).abs()))
}

/// Designations by series, for dialogs: {"iso": ["M1.6", ...], ...}.
pub fn sizes() -> serde_json::Value {
    let mut m = serde_json::Map::new();
    for s in Series::ALL {
        m.insert(s.id().into(), all().iter().filter(|t| t.series == s).map(|t| t.name).collect::<Vec<_>>().into());
    }
    m.into()
}

/// The diameters each designation gives, for the hole dialog to show what an empty field will be:
/// {"M6": {"tap": 5, "clearance": [6.4, 6.6, 7], "cbore": [11, 6], "csink": 12.6}}.
pub fn table() -> serde_json::Value {
    all().iter().map(|t| (t.name.to_string(), serde_json::json!({"tap": t.tap_drill, "clearance": t.clearance, "cbore": t.cbore, "csink": t.csink}))).collect::<serde_json::Map<_, _>>().into()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: f64, b: f64, tol: f64) {
        assert!((a - b).abs() <= tol, "{a} != {b}");
    }

    #[test]
    fn sample_values_match_the_standards() {
        let m8 = find("M8", None).unwrap();
        assert_eq!((m8.series, m8.pitch, m8.tap_drill), (Series::IsoCoarse, 1.25, 6.8));
        assert_eq!(m8.clearance, Some([8.4, 9.0, 10.0]));
        let unc = find("1/4-20 UNC", None).unwrap();
        close(unc.tap_drill, 5.1, 0.01); // drill #7 = 0.201"
        close(unc.d, 6.35, 1e-9);
        close(unc.pitch, 1.27, 1e-9);
        let g = find("G1/2", None).unwrap();
        close(g.d, 20.955, 1e-9);
        close(g.pitch, 1.814, 0.001);
        let f = find("M10x1.25", None).unwrap();
        assert_eq!((f.series, f.pitch, f.clearance), (Series::IsoFine, 1.25, Some([10.5, 11.0, 12.0])));
        let u = find("#10-32 UNF", None).unwrap();
        close(u.d, 4.826, 1e-9);
        close(u.tap_drill, 0.159 * 25.4, 1e-9);
        assert_eq!(find("M64", None).unwrap().pitch, 6.0);
        assert_eq!(find("1-8 UNC", None).unwrap().series, Series::Unc);
        assert_eq!(find("G2", None).unwrap().d, 59.614);
    }

    #[test]
    fn tables_are_complete_and_sane() {
        let n = |s| all().iter().filter(|t| t.series == s).count();
        assert_eq!((n(Series::IsoCoarse), n(Series::IsoFine), n(Series::Unc), n(Series::Unf), n(Series::G)), (29, 23, 18, 18, 13));
        for t in all() {
            assert!(t.tap_drill < t.d && t.tap_drill > 0.75 * t.d && t.pitch > 0.0, "{}", t.name);
            if let Some(c) = t.clearance {
                assert!(t.d < c[0] && c[0] < c[1] && c[1] < c[2], "{} clearance", t.name);
                if let Some((cd, cdep)) = t.cbore {
                    assert!(cd > c[2] && cdep > 0.0, "{} counterbore", t.name);
                }
                if let Some(cs) = t.csink {
                    assert!(cs > c[2], "{} countersink", t.name);
                }
            }
            assert_eq!(find(t.name, None), Some(t), "{} finds itself", t.name);
            assert_eq!(t.taper, 0.0);
        }
    }

    #[test]
    fn designations_parse() {
        let name = |s: &str| find(s, None).map(|t| t.name);
        assert_eq!(name("M8"), Some("M8"));
        assert_eq!(name(" m8 "), Some("M8"));
        assert_eq!(name("M8x1.25"), Some("M8"));
        assert_eq!(name("M8x1"), Some("M8x1"));
        assert_eq!(name("M8×1"), Some("M8x1"));
        assert_eq!(name("M8-6H"), Some("M8"));
        assert_eq!(name("M5x0.8"), Some("M5"));
        assert_eq!(name("M8 x 1"), Some("M8x1"));
        assert_eq!(name("1/4-20 UNC"), Some("1/4-20 UNC"));
        assert_eq!(name("1/4-20UNC"), Some("1/4-20 UNC"));
        assert_eq!(name("1/4-20"), Some("1/4-20 UNC"));
        assert_eq!(name("1/4\"-28 UNF"), Some("1/4-28 UNF"));
        assert_eq!(name("1/4 UNF"), Some("1/4-28 UNF"));
        assert_eq!(name("#10-32 UNF"), Some("#10-32 UNF"));
        assert_eq!(name("10-32 UNF"), Some("#10-32 UNF"));
        assert_eq!(name("No.10-24"), Some("#10-24 UNC"));
        assert_eq!(name("G1/2"), Some("G1/2"));
        assert_eq!(name("G 1/2"), Some("G1/2"));
        assert_eq!(name("G1 1/2"), Some("G1 1/2"));
        assert_eq!(name("G1-1/2"), Some("G1 1/2"));
        assert_eq!(name("1/2 BSPP"), Some("G1/2"));
        assert_eq!(name("1/4"), None);
        assert_eq!(find("1/4", Some(Series::Unc)).map(|t| t.name), Some("1/4-20 UNC"));
        assert_eq!(find("1/2", Some(Series::G)).map(|t| t.name), Some("G1/2"));
        assert_eq!(find("M8x1", Some(Series::IsoCoarse)).map(|t| t.name), Some("M8x1"));
    }

    #[test]
    fn unknown_names_the_nearest() {
        let e = lookup("M7", None).unwrap_err();
        assert!(e.contains("unknown thread 'M7'") && e.contains("Nearest: "), "{e}");
        assert_eq!(nearest("M7", None).len(), 3);
        assert!(nearest("M7", None).contains(&"M6") || nearest("M7", None).contains(&"M8"), "{:?}", nearest("M7", None));
        assert!(nearest("G1/3", None).contains(&"G1/2"), "{:?}", nearest("G1/3", None));
        assert!(nearest("1/4-21 UNC", None).contains(&"1/4-20 UNC"), "{:?}", nearest("1/4-21 UNC", None));
    }

    #[test]
    fn rings_tell_the_thread() {
        assert_eq!(between(6.8, 8.0).map(|t| t.name), Some("M8"));
        assert_eq!(between(7.0, 8.0).map(|t| t.name), Some("M8x1"));
        assert_eq!(between(5.0, 6.0).map(|t| t.name), Some("M6"));
        assert_eq!(between(5.1, 6.35).map(|t| t.name), Some("1/4-20 UNC"));
        assert_eq!(between(19.0, 20.955).map(|t| t.name), Some("G1/2"));
        assert_eq!(between(2.0, 8.0), None);
    }
}
