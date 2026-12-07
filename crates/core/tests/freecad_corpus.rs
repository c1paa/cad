//! FreeCAD's own sample documents, imported one by one (decisions/0009).
//!
//! The files are LGPL and are not kept here: `scripts/fetch-freecad-corpus.sh` puts them in the build cache. Without the
//! cache the test says how to get it and passes. With it every file is imported and compared with the table below:
//! how many features were rebuilt, how many steps fell back to the geometry stored in the file, which sketch
//! constraints did not come over, and that the volume of each part is the volume FreeCAD saved.
//!
//! When the importer gets better, a row changes: run the test, read the "now" line it prints and update the row.
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::path::PathBuf;
use tenon_core::engine::Engine;
use tenon_core::tools::{call, Session};

/// Must be the commit in scripts/fetch-freecad-corpus.sh.
const COMMIT: &str = "705c418c174b1987210c89cbc2c69c844baa02ec";

struct Case {
    file: &'static str,
    /// features in the imported document, all parts together; for a failed import the start of the error
    features: usize,
    /// steps replaced by the shape stored in the file
    replaced: usize,
    /// constraint kinds (FreeCAD's names) that were not carried over, and how many
    lost: &'static [(&'static str, usize)],
    /// why the file is not imported fully yet, or what it covers
    why: &'static str,
}

const fn ok(file: &'static str, features: usize, replaced: usize, lost: &'static [(&'static str, usize)], why: &'static str) -> Case {
    Case { file, features, replaced, lost, why }
}

static CASES: &[Case] = &[
    ok("data/examples/EngineBlock.FCStd", 4, 3, &[], "Part booleans: Crankcase and Block with headbolts differ after rebuilding; a Draft BSpline is extruded, not a sketch"),
    ok("data/examples/PartDesignExample.FCStd", 17, 0, &[("Coincident on external geometry", 3), ("Symmetric on external geometry", 1)], "external geometry on edges of other sketches or datums is not projected"),
    ok("data/tests/Crank.fcstd", 6, 6, &[], "plain Part::Feature shapes made by Draft: nothing to rebuild; two flat solids of no volume are skipped"),
    ok("data/tests/PadTest.fcstd", 7, 1, &[], "Pad001 goes up to an inclined datum plane: the 'to' extent takes only faces of a body"),
    ok("data/tests/PocketTest.fcstd", 8, 2, &[], "both pockets go up to an inclined datum plane, as in PadTest"),
    ok("src/Mod/CAM/CAMTests/Drilling_1.FCStd", 34, 2, &[("InternalAlignment", 8)], "InternalAlignment of ellipses waits for prompt 08; LinearPattern and PolarPattern of a pocket remove too little, cause not found yet"),
    ok("src/Mod/CAM/CAMTests/Fixtures/OpHelix_v0-21.FCStd", 1, 1, &[], "CAM stock is a Python object: taken as stored geometry"),
    ok("src/Mod/CAM/CAMTests/Fixtures/test_17748_cam_profile.FCStd", 3, 1, &[], "CAM stock is a Python object"),
    ok("src/Mod/CAM/CAMTests/Fixtures/test_28534_truncated_pocket.FCStd", 3, 1, &[], "CAM stock is a Python object"),
    ok("src/Mod/CAM/CAMTests/Tools/Shape/test-path-tool-bit-shape-00.fcstd", 2, 0, &[], "fully rebuilt"),
    ok("src/Mod/CAM/CAMTests/boxtest.fcstd", 4, 4, &[], "CAM model clones and stocks are Python objects"),
    ok("src/Mod/CAM/CAMTests/dressuptest.FCStd", 3, 3, &[], "CAM model clone and stocks are Python objects"),
    ok("src/Mod/CAM/CAMTests/test_adaptive.fcstd", 5, 0, &[], "fully rebuilt"),
    ok("src/Mod/CAM/CAMTests/test_geomop.fcstd", 26, 4, &[], "Part booleans with Part Design bodies inside: a body inside a boolean is not rebuilt"),
    ok("src/Mod/CAM/CAMTests/test_holes00.fcstd", 2, 0, &[], "fully rebuilt"),
    ok("src/Mod/CAM/CAMTests/test_profile.fcstd", 2, 0, &[], "fully rebuilt"),
    ok("src/Mod/CAM/DemoParts/hole_puzzle.fcstd", 26, 22, &[], "the parts are plain Part::Feature shapes (imported STEP); Pocket015 then has nothing to cut"),
    ok("src/Mod/CAM/DemoParts/motor_mount_inch.fcstd", 6, 0, &[], "external geometry on pad edges comes over as projected references"),
    ok("src/Mod/CAM/DemoParts/strange_part_with_holes.fcstd", 11, 0, &[], "fully rebuilt"),
    ok("src/Mod/CAM/Tools/Shape/ballend.fcstd", 2, 0, &[], "tool bit: sketch and revolution driven by an attributes object"),
    ok("src/Mod/CAM/Tools/Shape/bullnose.fcstd", 2, 0, &[], "tool bit: sketch and revolution driven by an attributes object"),
    ok("src/Mod/CAM/Tools/Shape/chamfer.fcstd", 2, 0, &[], "tool bit: sketch and revolution driven by an attributes object"),
    ok("src/Mod/CAM/Tools/Shape/dovetail.fcstd", 2, 0, &[("Horizontal", 1)], "a line of no length becomes a point; its Horizontal means nothing"),
    ok("src/Mod/CAM/Tools/Shape/drill.fcstd", 2, 0, &[], "tool bit: sketch and revolution driven by an attributes object"),
    ok("src/Mod/CAM/Tools/Shape/endmill.fcstd", 2, 0, &[], "tool bit: sketch and revolution driven by an attributes object"),
    ok("src/Mod/CAM/Tools/Shape/keyway.fcstd", 2, 0, &[], "tool bit: sketch and revolution driven by an attributes object"),
    ok("src/Mod/CAM/Tools/Shape/lollipop.fcstd", 2, 0, &[], "tool bit: sketch and revolution driven by an attributes object"),
    ok("src/Mod/CAM/Tools/Shape/probe.fcstd", 2, 0, &[], "tool bit: sketch and revolution driven by an attributes object"),
    ok("src/Mod/CAM/Tools/Shape/radius.fcstd", 2, 0, &[], "tool bit: sketch and revolution driven by an attributes object"),
    ok("src/Mod/CAM/Tools/Shape/reamer.fcstd", 2, 0, &[], "tool bit: sketch and revolution driven by an attributes object"),
    ok("src/Mod/CAM/Tools/Shape/slittingsaw.fcstd", 2, 0, &[], "tool bit: sketch and revolution driven by an attributes object"),
    ok("src/Mod/CAM/Tools/Shape/tap.fcstd", 2, 0, &[], "tool bit: sketch and revolution driven by an attributes object"),
    ok("src/Mod/CAM/Tools/Shape/taperedballnose.fcstd", 2, 0, &[], "tool bit: sketch and revolution driven by an attributes object"),
    ok("src/Mod/CAM/Tools/Shape/thread-mill.fcstd", 2, 0, &[], "tool bit: sketch and revolution driven by an attributes object"),
    ok("src/Mod/CAM/Tools/Shape/v-bit.fcstd", 2, 0, &[], "tool bit: sketch and revolution driven by an attributes object"),
    ok("src/Mod/CAM/Tools/ToolHolder/ToolHolderTemplate.FCStd", 1, 0, &[], "fully rebuilt"),
    ok("src/Mod/Part/parttests/TestTangentMode3-0.21.FCStd", 8, 0, &[], "perpendiculars between arcs and lines come over as 'centre on the line'"),
    ok("src/Mod/Sketcher/SketcherTests/TestSketchCarbonCopyReverseMapping.FCStd", 8, 0, &[("Angle on external geometry", 2), ("Coincident on external geometry", 3), ("Symmetric on external geometry", 1)], "external geometry on edges of another sketch is not projected"),
    ok("tests/src/Mod/PartDesign/App/TestModels/ModelFromV021.FCStd", 5, 0, &[], "fully rebuilt"),
    ok("tests/src/Mod/PartDesign/App/TestModels/TwoLengthsPadCrossObjectRef.FCStd", 4, 0, &[], "fully rebuilt"),
    ok("tests/src/Mod/PartDesign/App/TestModels/TwoLengthsPadCyclicExpr.FCStd", 2, 0, &[], "fully rebuilt"),
    ok("tests/src/Mod/PartDesign/App/TestModels/TwoLengthsPadWithExpression.FCStd", 2, 0, &[], "fully rebuilt"),
];

fn corpus() -> PathBuf {
    if let Some(d) = std::env::var_os("TENON_FREECAD_CORPUS") {
        return d.into();
    }
    let cache = std::env::var_os("TENON_BUILD_CACHE").map(PathBuf::from).unwrap_or_else(|| {
        let home = PathBuf::from(std::env::var_os("HOME").unwrap_or_default());
        let base = if cfg!(target_os = "macos") { home.join("Library/Caches") } else { std::env::var_os("XDG_CACHE_HOME").map(PathBuf::from).unwrap_or(home.join(".cache")) };
        base.join("tenon-build")
    });
    cache.join("freecad-corpus")
}

struct Got {
    features: usize,
    replaced: usize,
    lost: BTreeMap<String, usize>,
    error: Option<String>,
    notes: Vec<String>,
    problems: Vec<String>,
}

fn import(path: &std::path::Path, n: usize) -> Got {
    let dir = std::env::temp_dir().join(format!("tenon-fccorpus-{}-{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let (e, s) = (Engine::new(dir.join("home")), Session::new("t"));
    let run = |t: &str, a: Value| call(&e, &s, t, &a).map(|r| r.value);
    let mut g = Got { features: 0, replaced: 0, lost: BTreeMap::new(), error: None, notes: vec![], problems: vec![] };
    let r = match run("import_file", json!({"path": path, "new_doc": true})) {
        Ok(r) => r,
        Err(m) => {
            g.error = Some(m);
            let _ = std::fs::remove_dir_all(&dir);
            return g;
        }
    };
    g.features = r["features"].as_u64().unwrap_or(0) as usize;
    g.replaced = r["replaced_by_geometry"].as_u64().unwrap_or(0) as usize;
    g.notes = r["notes"].as_array().into_iter().flatten().filter_map(|x| x.as_str().map(String::from)).collect();
    if let Some(m) = r["lost_constraints"].as_object() {
        g.lost = m.iter().map(|(k, v)| (k.clone(), v.as_u64().unwrap_or(0) as usize)).collect();
    }
    // translated, but refused by the sketch solver (redundant or conflicting there): "3 of 22 constraints could not ..."
    for n in &g.notes {
        if let Some(k) = n.split_once(": ").and_then(|x| x.1.split_once(" of ")).and_then(|x| x.0.parse::<usize>().ok()).filter(|_| n.contains("constraints could not be carried over")) {
            *g.lost.entry("refused by the solver".into()).or_default() += k;
        }
        if n.ends_with("the geometry is fixed as drawn") {
            *g.lost.entry("whole sketch refused by the solver".into()).or_default() += 1;
        }
    }
    for c in r["components"].as_array().into_iter().flatten() {
        let Some(want) = c["original_volume_mm3"].as_f64() else { continue };
        let name = c["name"].as_str().unwrap_or("?");
        if c["matches_original"] != json!(true) {
            g.problems.push(format!("{name} does not match the original"));
        }
        match run("measure", json!({"component": c["id"]})).map(|m| m["volume_mm3"].as_f64().unwrap_or(0.0)) {
            Ok(v) if (v - want).abs() <= 1e-3 * want.abs().max(1e-9) => {}
            Ok(v) => g.problems.push(format!("{name}: volume {v} is not {want} from the file")),
            Err(m) => g.problems.push(format!("{name}: measure failed: {m}")),
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
    g
}

#[test]
fn freecad_corpus() {
    let dir = corpus();
    let stamp = std::fs::read_to_string(dir.join("COMMIT")).unwrap_or_default();
    if stamp.trim() != COMMIT {
        eprintln!(
            "freecad_corpus: skipped, no FreeCAD files of commit {COMMIT} in {}.\n  Get them with: scripts/fetch-freecad-corpus.sh",
            dir.display()
        );
        return;
    }
    let only = std::env::var("TENON_CORPUS_ONLY").ok();
    let (mut bad, mut features, mut replaced, mut files) = (vec![], 0, 0, 0);
    let mut lost: BTreeMap<String, usize> = BTreeMap::new();
    let mut why: BTreeMap<String, usize> = BTreeMap::new();
    for (i, c) in CASES.iter().enumerate() {
        if only.as_deref().is_some_and(|o| !c.file.contains(o)) {
            continue;
        }
        let path = dir.join(c.file);
        if !path.exists() {
            bad.push(format!("{}: missing, run scripts/fetch-freecad-corpus.sh again", c.file));
            continue;
        }
        let t = std::time::Instant::now();
        let g = import(&path, i);
        files += 1;
        features += g.features;
        replaced += g.replaced;
        for (k, n) in &g.lost {
            *lost.entry(k.clone()).or_default() += n;
        }
        for n in g.notes.iter().filter(|n| n.contains("exact geometry was taken")) {
            // "Label: reason; its exact geometry ..." -> the reason
            let r = n.split_once(": ").map_or(n.as_str(), |x| x.1).split("; its exact").next().unwrap_or("");
            *why.entry(r.to_string()).or_default() += 1;
        }
        let lost_now: Vec<String> = g.lost.iter().map(|(k, n)| format!("(\"{k}\", {n})")).collect();
        eprintln!(
            "now {:.1}s: ok(\"{}\", {}, {}, &[{}], ...){}",
            t.elapsed().as_secs_f64(),
            c.file,
            g.features,
            g.replaced,
            lost_now.join(", "),
            g.error.as_ref().map(|e| format!("  error: {e}")).unwrap_or_default()
        );
        if only.is_some() {
            for n in &g.notes {
                eprintln!("    note: {n}");
            }
        }
        let want_lost: BTreeMap<String, usize> = c.lost.iter().map(|(k, n)| (k.to_string(), *n)).collect();
        if g.error.is_some() {
            bad.push(format!("{}: import failed: {}", c.file, g.error.as_deref().unwrap_or("")));
        }
        if (g.features, g.replaced) != (c.features, c.replaced) || g.lost != want_lost {
            bad.push(format!("{}: {} features, {} replaced, lost {:?}; the table says {}, {}, {:?} ({})", c.file, g.features, g.replaced, g.lost, c.features, c.replaced, want_lost, c.why));
        }
        for p in g.problems {
            bad.push(format!("{}: {p}", c.file));
        }
    }
    eprintln!("\nFreeCAD corpus at {COMMIT}: {files} files, {features} features rebuilt, {replaced} steps taken as stored geometry");
    eprintln!("constraints not carried over: {lost:?}");
    for (r, n) in &why {
        eprintln!("  replaced {n}x: {r}");
    }
    assert!(bad.is_empty(), "the FreeCAD corpus differs from the table:\n{}", bad.join("\n"));
}

