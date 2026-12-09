//! Thread tables for holes: ISO metric coarse and fine, UNC and UNF, pipe G (BSPP), taper pipe NPT and ISO 7-1 (R, Rc, Rp),
//! and the basic profiles that modelled threads cut. See decisions/0010, 0013, 0020 and 0038.
//!
//! Every number comes from the standard named above its table (or from an open reference that repeats it). FreeCAD's
//! `src/Mod/PartDesign/App/FeatureHole.cpp` was used only to cross-check values, nothing is copied from it (decisions/0002).
//! All sizes are in millimetres; inch tables are written in inches as the standards give them and converted here.
use std::sync::OnceLock;

/// A family of threads.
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
    /// American taper pipe thread, ASME B1.20.1, for both sides of the joint
    Npt,
    /// taper pipe thread, external, ISO 7-1 (BSPT)
    R,
    /// taper pipe thread, internal, ISO 7-1 (BSPT)
    Rc,
    /// parallel internal pipe thread that takes an R, ISO 7-1
    Rp,
}

impl Series {
    pub const ALL: [Series; 9] = [Series::IsoCoarse, Series::IsoFine, Series::Unc, Series::Unf, Series::G, Series::Npt, Series::R, Series::Rc, Series::Rp];
    /// The id used in documents and tool arguments (`series` of `hole`).
    pub fn id(self) -> &'static str {
        match self {
            Series::IsoCoarse => "iso",
            Series::IsoFine => "iso_fine",
            Series::Unc => "unc",
            Series::Unf => "unf",
            Series::G => "g",
            Series::Npt => "npt",
            Series::R => "r",
            Series::Rc => "rc",
            Series::Rp => "rp",
        }
    }
    pub fn from_id(s: &str) -> Option<Series> {
        Series::ALL.into_iter().find(|x| x.id() == s)
    }
    /// Every id, for messages: "iso, iso_fine, unc, unf, g, npt, r, rc, rp".
    pub fn ids() -> String {
        Series::ALL.map(|x| x.id()).join(", ")
    }
    /// 55° Whitworth form (ISO 228-1, ISO 7-1); the others are 60°.
    pub fn whitworth(self) -> bool {
        matches!(self, Series::G | Series::R | Series::Rc | Series::Rp)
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
    /// change of diameter per unit length: 1/16 for NPT, R and Rc, 0 for parallel threads
    pub taper: f64,
    /// pipe threads of ISO 7-1 and NPT: the gauge plane and the length of thread
    pub pipe: Option<Pipe>,
}

/// Where a pipe thread of ISO 7-1 or ASME B1.20.1 sits. All in mm.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pipe {
    /// pitch diameter at the small end of the external thread: NPT E0; ISO 7-1 the gauge diameter d2 less a/16
    /// (the same as d2 for the parallel Rp)
    pub e0: f64,
    /// from the small end of the external thread to the gauge plane, where an internal thread opens: NPT L1 (hand-tight
    /// engagement), ISO 7-1 the basic gauge length a
    pub gauge: f64,
    /// length of thread: NPT L2 (effective thread of the external thread), ISO 7-1 the useful thread (minimum)
    pub length: f64,
    /// NPT: drill for a hole reamed to the taper before tapping; none when the tap drill is already the small end of the taper
    pub ream: Option<f64>,
}

/// The basic profile of a thread: a sharp V of height `h_v` (H) cut flat or round at the crest and root. Lengths in mm.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Form {
    /// included angle of the flanks, degrees
    pub angle: f64,
    /// height of the sharp V (fundamental triangle)
    pub h_v: f64,
    /// cut from the V at the major diameter (crest of the external thread)
    pub t_major: f64,
    /// cut from the V at the minor diameter (crest of the internal thread)
    pub t_minor: f64,
    /// radius of crest and root of the 55° form; the model cuts the round flat at its top (decisions/0038)
    pub round: f64,
}

impl Form {
    /// Depth of thread: crest to crest of the two sides.
    pub fn depth(&self) -> f64 {
        self.h_v - self.t_major - self.t_minor
    }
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

// NPT: ASME B1.20.1 table 2 (repeated in Machinery's Handbook, "American National Standard Taper Pipe Threads"):
// designation, threads per inch, outside diameter of the pipe D, pitch diameter E0 at the small end of the external
// thread, hand-tight engagement L1, effective thread length L2 (all in inches); tap drills (in) from the usual tap drill
// charts that repeat the standard's appendix: without reaming, and before a taper reamer.
// The taper is 1:16 on the diameter (B1.20.1 2.1). FreeCAD's FeatureHole.cpp was used only to cross-check.
#[rustfmt::skip]
const NPT: [(&str, f64, f64, f64, f64, f64, f64, f64); 10] = [
    ("1/16 NPT", 27.0, 0.3125, 0.27118, 0.160, 0.2611, 0.2460, 15.0 / 64.0),
    ("1/8 NPT", 27.0, 0.405, 0.36351, 0.1615, 0.2639, 0.3390, 21.0 / 64.0),
    ("1/4 NPT", 18.0, 0.540, 0.47739, 0.2278, 0.4018, 7.0 / 16.0, 27.0 / 64.0),
    ("3/8 NPT", 18.0, 0.675, 0.61201, 0.240, 0.4078, 37.0 / 64.0, 9.0 / 16.0),
    ("1/2 NPT", 14.0, 0.840, 0.75843, 0.320, 0.5337, 23.0 / 32.0, 45.0 / 64.0),
    ("3/4 NPT", 14.0, 1.050, 0.96768, 0.339, 0.5457, 59.0 / 64.0, 29.0 / 32.0),
    ("1 NPT", 11.5, 1.315, 1.21363, 0.400, 0.6828, 1.0 + 5.0 / 32.0, 1.0 + 9.0 / 64.0),
    ("1 1/4 NPT", 11.5, 1.660, 1.55713, 0.420, 0.7068, 1.5, 1.0 + 31.0 / 64.0),
    ("1 1/2 NPT", 11.5, 1.900, 1.79609, 0.420, 0.7235, 1.0 + 47.0 / 64.0, 1.0 + 23.0 / 32.0),
    ("2 NPT", 11.5, 2.375, 2.26902, 0.436, 0.7565, 2.0 + 7.0 / 32.0, 2.0 + 3.0 / 16.0),
];

// ISO 7-1 table 1 (taper pipe threads R / Rc and parallel Rp; the same diameters as ISO 228-1): size, threads per inch,
// at the gauge plane the major d, pitch d2 and minor d1 diameter, basic gauge length a, useful thread length of the
// external thread (minimum), all in mm. Rc and Rp take the same useful length for the internal thread.
// Taper 1:16 on the diameter (ISO 7-1 4.1). Tap drill of Rc (and of R, for its mate): the minor diameter at the end of
// the useful thread, d1 - l/16, rounded down to 0.05 mm, so that the taper drilled from it is the minor cone.
// Tap drill of Rp: as G of ISO 228-1 above (Rp 1/16, not in that table: 6.8, just above d1 like the others).
#[rustfmt::skip]
const BSPT: [(&str, f64, f64, f64, f64, f64, f64); 10] = [
    ("1/16", 28.0, 7.723, 7.142, 6.561, 4.0, 6.5),
    ("1/8", 28.0, 9.728, 9.147, 8.566, 4.0, 6.5),
    ("1/4", 19.0, 13.157, 12.301, 11.445, 6.0, 9.7),
    ("3/8", 19.0, 16.662, 15.806, 14.950, 6.4, 10.1),
    ("1/2", 14.0, 20.955, 19.793, 18.631, 8.2, 13.2),
    ("3/4", 14.0, 26.441, 25.279, 24.117, 9.5, 14.5),
    ("1", 11.0, 33.249, 31.770, 30.291, 10.4, 16.8),
    ("1 1/4", 11.0, 41.910, 40.431, 38.952, 12.7, 19.1),
    ("1 1/2", 11.0, 47.803, 46.324, 44.845, 12.7, 19.1),
    ("2", 11.0, 59.614, 58.135, 56.656, 15.9, 23.4),
];
/// Names of R, Rc and Rp in the order of BSPT, written as ISO 7-1 writes them: "Rc 1/2".
#[rustfmt::skip]
const BSPT_NAMES: [[&str; 3]; 10] = [
    ["R 1/16", "Rc 1/16", "Rp 1/16"], ["R 1/8", "Rc 1/8", "Rp 1/8"], ["R 1/4", "Rc 1/4", "Rp 1/4"], ["R 3/8", "Rc 3/8", "Rp 3/8"],
    ["R 1/2", "Rc 1/2", "Rp 1/2"], ["R 3/4", "Rc 3/4", "Rp 3/4"], ["R 1", "Rc 1", "Rp 1"], ["R 1 1/4", "Rc 1 1/4", "Rp 1 1/4"],
    ["R 1 1/2", "Rc 1 1/2", "Rp 1 1/2"], ["R 2", "Rc 2", "Rp 2"],
];

/// Every thread Tenon knows, series after series.
pub fn all() -> &'static [Thread] {
    static T: OnceLock<Vec<Thread>> = OnceLock::new();
    T.get_or_init(|| {
        let mut v = vec![];
        for (name, d, pitch, tap_drill, c, cbore, csink) in ISO_COARSE {
            v.push(Thread { series: Series::IsoCoarse, name, d, pitch, tap_drill, clearance: Some(c), cbore, csink, taper: 0.0, pipe: None });
        }
        for (name, d, pitch, tap_drill) in ISO_FINE {
            let c = &ISO_COARSE.iter().find(|r| r.1 == d).expect("fine size has a coarse size");
            v.push(Thread { series: Series::IsoFine, name, d, pitch, tap_drill, clearance: Some(c.4), cbore: c.5, csink: c.6, taper: 0.0, pipe: None });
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
                    pipe: None,
                });
            }
        }
        for (name, d, tpi, tap_drill) in G {
            v.push(Thread { series: Series::G, name, d, pitch: IN / tpi, tap_drill, clearance: None, cbore: None, csink: None, taper: 0.0, pipe: None });
        }
        for (name, tpi, od, e0, l1, l2, drill, ream) in NPT {
            let pipe = Some(Pipe { e0: e0 * IN, gauge: l1 * IN, length: l2 * IN, ream: Some(ream * IN) });
            v.push(Thread { series: Series::Npt, name, d: od * IN, pitch: IN / tpi, tap_drill: drill * IN, clearance: None, cbore: None, csink: None, taper: 1.0 / 16.0, pipe });
        }
        for ((size, tpi, d, d2, d1, a, l), names) in BSPT.into_iter().zip(BSPT_NAMES) {
            let taper_drill = ((d1 - l / 16.0) * 20.0).floor() / 20.0;
            let g = G.iter().find(|r| r.0 == format!("G{size}")).map_or(6.8, |r| r.3);
            for (k, series) in [Series::R, Series::Rc, Series::Rp].into_iter().enumerate() {
                let (taper, e0, tap_drill) = if series == Series::Rp { (0.0, d2, g) } else { (1.0 / 16.0, d2 - a / 16.0, taper_drill) };
                let pipe = Some(Pipe { e0, gauge: a, length: l, ream: None });
                v.push(Thread { series, name: names[k], d, pitch: IN / tpi, tap_drill, clearance: None, cbore: None, csink: None, taper, pipe });
            }
        }
        v
    })
}

impl Thread {
    /// The basic profile of the series: 60° after ISO 68-1 (metric), ASME B1.1 (UNC, UNF) and B1.20.1 (NPT, flat crest
    /// and root, h = 0.8 P); 55° Whitworth after ISO 228-1 and ISO 7-1 (H = 0.960491 P, h = 0.640327 P, r = 0.137329 P).
    pub fn form(&self) -> Form {
        let p = self.pitch;
        if self.series.whitworth() {
            let h_v = 0.960491 * p;
            return Form { angle: 55.0, h_v, t_major: h_v / 6.0, t_minor: h_v / 6.0, round: 0.137329 * p };
        }
        let h_v = 0.866025 * p;
        if self.series == Series::Npt {
            // B1.20.1: h = 0.8 P, equal flats at crest and root
            let t = (h_v - 0.8 * p) / 2.0;
            return Form { angle: 60.0, h_v, t_major: t, t_minor: t, round: 0.0 };
        }
        // ISO 68-1 and B1.1: flat P/8 at the major diameter (H/8 off the V), P/4 at the minor (H/4)
        Form { angle: 60.0, h_v, t_major: h_v / 8.0, t_minor: h_v / 4.0, round: 0.0 }
    }

    /// Pitch diameter of the internal thread at depth `z` from where it opens (the gauge plane of a taper thread).
    pub fn pitch_d_in(&self, z: f64) -> f64 {
        match self.pipe {
            Some(pp) => pp.e0 + (pp.gauge - z) * self.taper,
            None => self.d - 2.0 * (self.form().h_v / 2.0 - self.form().t_major),
        }
    }

    /// Pitch diameter of the external thread at `z` from its small end (for parallel threads, anywhere).
    pub fn pitch_d_out(&self, z: f64) -> f64 {
        match self.pipe {
            Some(pp) => pp.e0 + z * self.taper,
            None => self.pitch_d_in(0.0),
        }
    }

    /// Length of thread that the standard gives for a pipe thread (NPT L2, ISO 7-1 useful thread).
    pub fn length(&self) -> Option<f64> {
        self.pipe.map(|p| p.length)
    }

    /// The same size for the other side of the joint where ISO 7-1 names the sides: a hole cuts Rc for an R, a shaft
    /// cuts R for an Rc. Rp takes an R but is parallel itself, so a shaft cannot cut it.
    pub fn side(&'static self, internal: bool) -> Result<&'static Thread, String> {
        let twin = |s: Series| all().iter().find(|t| t.series == s && t.d == self.d && t.pitch == self.pitch).ok_or_else(|| format!("{} has no {} twin", self.name, s.id()));
        match (self.series, internal) {
            (Series::R, true) => twin(Series::Rc),
            (Series::Rc, false) => twin(Series::R),
            (Series::Rp, false) => Err(format!("{} is a parallel internal thread; a shaft that screws into it is cut R {}: write \"thread\": \"R{}\"", self.name, self.name.trim_start_matches("Rp "), self.name.trim_start_matches("Rp "))),
            _ => Ok(self),
        }
    }

    /// Diameter of the drilled cone of a taper thread at its small end: the reamer drill (NPT), else the tap drill.
    pub fn cone_drill(&self) -> f64 {
        self.pipe.and_then(|p| p.ream).unwrap_or(self.tap_drill)
    }

    /// The space one turn of thread cuts, in the plane through the axis: a closed outline of points [radial offset from
    /// the pitch line (outwards), offset along the axis]. Internal: the groove in the nut, room for a tooth of the screw;
    /// external: the groove between two teeth of the screw. The side that lies in empty space (inside the drilled hole,
    /// outside the shaft) goes on by half the flat, so that the cut overlaps it; turns never touch each other.
    pub fn groove(&self, internal: bool) -> Vec<[f64; 2]> {
        let f = self.form();
        let (p, tan) = (self.pitch, (f.angle / 2.0).to_radians().tan());
        // width of the nut's groove at offset u from the pitch line; the screw's groove is the rest of the pitch
        let w = |u: f64| if internal { p / 2.0 - 2.0 * u * tan } else { p / 2.0 + 2.0 * u * tan };
        let (lo, hi) = if internal {
            (-f.h_v / 2.0 + f.t_minor * 0.5, f.h_v / 2.0 - f.t_major)
        } else {
            (-f.h_v / 2.0 + f.t_minor, f.h_v / 2.0 - f.t_major * 0.5)
        };
        vec![[lo, -w(lo) / 2.0], [hi, -w(hi) / 2.0], [hi, w(hi) / 2.0], [lo, w(lo) / 2.0]]
    }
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
        Series::Npt => {
            // 1/2 NPT, 1/2-14 NPT, NPT 1/2
            let size = n.trim_end_matches("NPT").to_string();
            v.push(format!("{size}-{}NPT", crate::draw::num(IN / t.pitch)));
            v.push(format!("NPT{size}"));
        }
        Series::Rc => {
            // BSPT names the taper without saying which side; a hole is the usual case
            let size = n.trim_start_matches("RC").to_string();
            v.push(format!("{size}BSPT"));
            v.push(format!("BSPT{size}"));
        }
        Series::IsoFine | Series::R | Series::Rp => {}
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
        Series::Npt if !n.ends_with("NPT") => format!("{n}NPT"),
        Series::R if !n.starts_with('R') => format!("R{n}"),
        Series::Rc if !n.starts_with("RC") => format!("RC{n}"),
        Series::Rp if !n.starts_with("RP") => format!("RP{n}"),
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
            "unknown thread '{s}'{}. Nearest: {}. Write metric as M8 or M8x1, inch as 1/4-20 UNC or #10-32 UNF, pipe as G1/2, taper pipe as 1/2 NPT, R1/2 (external), Rc1/2 or Rp1/2 (internal)",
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
        .filter(|t| t.series != Series::R && (t.d - outer).abs() < 0.02 * outer && (0.7..0.95).contains(&(inner / outer)) && (inner - t.tap_drill).abs() <= t.pitch.max(0.1 * outer))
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
        assert_eq!((n(Series::Npt), n(Series::R), n(Series::Rc), n(Series::Rp)), (10, 10, 10, 10));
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
            assert_eq!(t.taper > 0.0, matches!(t.series, Series::Npt | Series::R | Series::Rc), "{} taper", t.name);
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
        assert_eq!(between(17.8, 20.955).map(|t| t.name), Some("Rc 1/2"));
        assert_eq!(between(23.0 / 32.0 * 25.4, 21.336).map(|t| t.name), Some("1/2 NPT"));
    }

    #[test]
    fn taper_pipe_threads_match_the_standards() {
        // ASME B1.20.1 table 2: 1/2-14 NPT, D = 0.840", E0 = 0.75843", L1 = 0.320", L2 = 0.5337"
        let n = find("1/2 NPT", None).unwrap();
        assert_eq!(n.series, Series::Npt);
        close(25.4 / n.pitch, 14.0, 1e-9);
        close(n.d, 21.336, 1e-9);
        let p = n.pipe.unwrap();
        close(p.e0, 19.264, 0.001);
        close(p.gauge, 0.320 * 25.4, 1e-9);
        close(p.length, 0.5337 * 25.4, 1e-9);
        close(n.taper, 1.0 / 16.0, 1e-12);
        assert!(n.cone_drill() < n.tap_drill);
        // ISO 7-1: R 1/2, 14 threads per inch, P = 1.814, major diameter at the gauge plane 20.955, gauge length 8.2
        let r = find("R1/2", None).unwrap();
        assert_eq!((r.series, r.name), (Series::R, "R 1/2"));
        close(r.pitch, 1.814, 0.001);
        close(25.4 / r.pitch, 14.0, 1e-9);
        close(r.d, 20.955, 1e-9);
        // the pitch diameter at the gauge plane is d2 = 19.793
        close(r.pitch_d_out(8.2), 19.793, 1e-9);
        close(find("Rc1/2", None).unwrap().pitch_d_in(0.0), 19.793, 1e-9);
        let rp = find("Rp1/2", None).unwrap();
        assert_eq!((rp.taper, rp.tap_drill), (0.0, 19.0));
        close(rp.pitch_d_in(5.0), 19.793, 1e-9);
        // the 55° form gives d2 = d - 0.640327 P, as the table of ISO 228-1
        close(find("G1/2", None).unwrap().pitch_d_in(0.0), 19.793, 0.001);
        // and the 60° metric form d2 = d - 0.649519 P (ISO 724: M8 7.188)
        close(find("M8", None).unwrap().pitch_d_in(0.0), 7.188, 0.001);
    }

    #[test]
    fn taper_designations_parse() {
        let name = |s: &str| find(s, None).map(|t| t.name);
        assert_eq!(name("1/2 NPT"), Some("1/2 NPT"));
        assert_eq!(name("1/2-14 NPT"), Some("1/2 NPT"));
        assert_eq!(name("1/2\"-14NPT"), Some("1/2 NPT"));
        assert_eq!(name("npt 1/2"), Some("1/2 NPT"));
        assert_eq!(name("1 1/4 NPT"), Some("1 1/4 NPT"));
        assert_eq!(name("1-1/4-11.5 NPT"), Some("1 1/4 NPT"));
        assert_eq!(name("R1/2"), Some("R 1/2"));
        assert_eq!(name("R 1/2"), Some("R 1/2"));
        assert_eq!(name("Rc1/2"), Some("Rc 1/2"));
        assert_eq!(name("RC 1/2"), Some("Rc 1/2"));
        assert_eq!(name("Rp1/2"), Some("Rp 1/2"));
        assert_eq!(name("Rp 1 1/2"), Some("Rp 1 1/2"));
        assert_eq!(name("1/2 BSPT"), Some("Rc 1/2"));
        assert_eq!(find("1/2", Some(Series::Npt)).map(|t| t.name), Some("1/2 NPT"));
        assert_eq!(find("3/4", Some(Series::Rc)).map(|t| t.name), Some("Rc 3/4"));
        let e = lookup("Rc5/8", None).unwrap_err();
        assert!(e.contains("Nearest: ") && e.contains("Rc1/2"), "{e}");
        assert!(nearest("3/4 NTP", None).contains(&"3/4 NPT"), "{:?}", nearest("3/4 NTP", None));
    }

    #[test]
    fn grooves_do_not_touch_the_next_turn() {
        for t in all() {
            for internal in [true, false] {
                let g = t.groove(internal);
                let wide = g.iter().map(|q| q[1].abs() * 2.0).fold(0.0, f64::max);
                assert!(wide < t.pitch * 0.999 && g[0][0] < g[1][0], "{} {internal}: {g:?}", t.name);
            }
            let f = t.form();
            // ISO 68-1 5H/8, B1.20.1 0.8 P, ISO 228-1 0.640327 P
            let want = if t.series.whitworth() { 0.640327 } else if t.series == Series::Npt { 0.8 } else { 0.541266 };
            close(f.depth() / t.pitch, want, 1e-5);
        }
    }
}
