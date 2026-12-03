// Compiles the C++ shim and links the static OpenCASCADE libraries built by scripts/build-occt.sh
use std::path::PathBuf;

fn main() {
    println!("cargo:rerun-if-env-changed=TENON_OCCT_DIR");
    println!("cargo:rerun-if-env-changed=TENON_CHECK_ONLY");
    if std::env::var("TENON_CHECK_ONLY").is_ok() {
        return; // enough for cargo check and cargo clippy on a machine without the kernel
    }
    let occt = std::env::var("TENON_OCCT_DIR").map(PathBuf::from).unwrap_or_else(|_| {
        PathBuf::from(std::env::var("HOME").unwrap_or_default()).join("Library/Caches/tenon-build/occt")
    });
    let inc = occt.join("include/opencascade");
    let lib = occt.join("lib");
    if !lib.join("libTKernel.a").exists() {
        panic!("OpenCASCADE is not built yet: run scripts/build-occt.sh (looked in {})", occt.display());
    }
    let mut b = cc::Build::new();
    b.cpp(true).std("c++17").warnings(false).opt_level(2).include(&inc).flag_if_supported("-Wno-deprecated-declarations");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos") {
        b.flag("-mmacosx-version-min=12.0");
    }
    for f in ["inspect.cpp", "model.cpp", "io.cpp"] {
        b.file(format!("cpp/{f}"));
        println!("cargo:rerun-if-changed=cpp/{f}");
    }
    println!("cargo:rerun-if-changed=cpp/common.h");
    println!("cargo:rerun-if-changed=cpp/shim.h");
    b.compile("tenonshim");
    println!("cargo:rustc-link-search=native={}", lib.display());
    // dependants first, so that single-pass linkers are happy too
    let order = [
        "TKDESTEP", "TKDEIGES", "TKXCAF", "TKVCAF", "TKV3d", "TKService", "TKCAF", "TKLCAF", "TKCDF", "TKXSBase", "TKDE", "TKHelix",
        "TKHLR", "TKFeat", "TKFillet", "TKOffset", "TKBool", "TKBO", "TKPrim", "TKMesh", "TKShHealing", "TKTopAlgo", "TKGeomAlgo",
        "TKBRep", "TKGeomBase", "TKG3d", "TKG2d", "TKMath", "TKernel",
    ];
    for l in order {
        if lib.join(format!("lib{l}.a")).exists() {
            println!("cargo:rustc-link-lib=static={l}");
        }
    }
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos") {
        println!("cargo:rustc-link-lib=framework=AppKit");
        println!("cargo:rustc-link-lib=framework=IOKit");
        println!("cargo:rustc-link-lib=objc");
    }
}
