// Generated from cpp/shim.h by scripts/gen-ffi.py. Do not edit.
#![allow(dead_code)]
use std::os::raw::{c_char, c_int};

#[repr(C)]
pub struct TnShape {
    _p: [u8; 0],
}

#[repr(C)]
pub struct TnMesh {
    pub pos: *mut f32,
    pub npos: u32,
    pub nrm: *mut f32,
    pub idx: *mut u32,
    pub nidx: u32,
    pub face_start: *mut u32,
    pub nfaces: u32,
    pub epos: *mut f32,
    pub nepos: u32,
    pub edge_start: *mut u32,
    pub nedges: u32,
}

extern "C" {
    pub fn tn_last_error() -> *const c_char;
    pub fn tn_init();
    pub fn tn_free(a0: *mut TnShape);
    pub fn tn_free_str(a0: *mut c_char);
    pub fn tn_free_mesh(a0: *mut TnMesh);
    pub fn tn_free_bytes(a0: *mut u8);
    pub fn tn_clone(a0: *const TnShape) -> *mut TnShape;
    pub fn tn_topology(a0: *const TnShape, with_edges: c_int) -> *mut c_char;
    pub fn tn_shape_kind(a0: *const TnShape) -> c_int;
    pub fn tn_count(a0: *const TnShape, kind: c_int) -> c_int;
    pub fn tn_props(a0: *const TnShape, out: *mut f64) -> c_int;
    pub fn tn_check(a0: *const TnShape, report: *mut *mut c_char) -> c_int;
    pub fn tn_heal(a0: *const TnShape) -> *mut TnShape;
    pub fn tn_mesh(a0: *const TnShape, lin: f64, ang: f64) -> *mut TnMesh;
    pub fn tn_distance(
        a: *const TnShape,
        ka: c_int,
        ia: c_int,
        b: *const TnShape,
        kb: c_int,
        ib: c_int,
        out: *mut f64,
    ) -> f64;
    pub fn tn_contains(a0: *const TnShape, p: *const f64) -> c_int;
    pub fn tn_ray(
        a0: *const TnShape,
        org: *const f64,
        dir: *const f64,
        out: *mut f64,
        face: *mut c_int,
    ) -> c_int;
    pub fn tn_set_name(a0: *mut TnShape, face: c_int, name: *const c_char) -> c_int;
    pub fn tn_prefix_names(a0: *mut TnShape, prefix: *const c_char);
    pub fn tn_name_rest(a0: *mut TnShape, prefix: *const c_char);
    pub fn tn_regions(
        plane: *const f64,
        buf: *const f64,
        n: c_int,
        names: *const *const c_char,
        info: *mut *mut c_char,
    ) -> *mut TnShape;
    pub fn tn_wires(
        plane: *const f64,
        buf: *const f64,
        n: c_int,
        names: *const *const c_char,
    ) -> *mut TnShape;
    pub fn tn_sub(a0: *const TnShape, kind: c_int, index: c_int) -> *mut TnShape;
    pub fn tn_compound(a0: *const *const TnShape, n: c_int) -> *mut TnShape;
    pub fn tn_face_profile(a0: *const TnShape, face: c_int, prefix: *const c_char) -> *mut TnShape;
    pub fn tn_merge_faces(compound_of_faces: *const TnShape) -> *mut TnShape;
    pub fn tn_wire_from_edges(
        a0: *const *const TnShape,
        edge_idx: *const c_int,
        n: c_int,
    ) -> *mut TnShape;
    pub fn tn_project(
        a0: *const TnShape,
        kind: c_int,
        index: c_int,
        plane: *const f64,
        out: *mut f64,
        cap: c_int,
    ) -> c_int;
    pub fn tn_prism(
        profile: *const TnShape,
        vec: *const f64,
        prefix: *const c_char,
    ) -> *mut TnShape;
    pub fn tn_prism_taper(
        profile: *const TnShape,
        vec: *const f64,
        angle: f64,
        prefix: *const c_char,
    ) -> *mut TnShape;
    pub fn tn_revolve(
        profile: *const TnShape,
        org: *const f64,
        dir: *const f64,
        angle: f64,
        prefix: *const c_char,
    ) -> *mut TnShape;
    pub fn tn_sweep(
        profile: *const TnShape,
        spine: *const TnShape,
        frenet: c_int,
        prefix: *const c_char,
    ) -> *mut TnShape;
    pub fn tn_loft(
        sections: *const *const TnShape,
        n: c_int,
        ruled: c_int,
        closed: c_int,
        prefix: *const c_char,
    ) -> *mut TnShape;
    pub fn tn_helix(
        frame: *const f64,
        radius: f64,
        pitch: f64,
        turns: f64,
        taper: f64,
        left: c_int,
    ) -> *mut TnShape;
    pub fn tn_box(frame: *const f64, x: f64, y: f64, z: f64, prefix: *const c_char)
        -> *mut TnShape;
    pub fn tn_cylinder(
        frame: *const f64,
        r1: f64,
        r2: f64,
        h: f64,
        prefix: *const c_char,
    ) -> *mut TnShape;
    pub fn tn_sphere(frame: *const f64, r: f64, prefix: *const c_char) -> *mut TnShape;
    pub fn tn_torus(frame: *const f64, r1: f64, r2: f64, prefix: *const c_char) -> *mut TnShape;
    pub fn tn_boolean(
        op: c_int,
        args: *const *const TnShape,
        na: c_int,
        tools: *const *const TnShape,
        nt: c_int,
        unify: c_int,
        fuzzy: f64,
    ) -> *mut TnShape;
    pub fn tn_fillet(
        a0: *const TnShape,
        edges: *const c_int,
        r1: *const f64,
        r2: *const f64,
        n: c_int,
        prefix: *const c_char,
    ) -> *mut TnShape;
    pub fn tn_chamfer(
        a0: *const TnShape,
        edges: *const c_int,
        n: c_int,
        d1: f64,
        d2: f64,
        angle: f64,
        prefix: *const c_char,
    ) -> *mut TnShape;
    pub fn tn_shell(
        a0: *const TnShape,
        faces: *const c_int,
        n: c_int,
        t: f64,
        prefix: *const c_char,
    ) -> *mut TnShape;
    pub fn tn_draft(
        a0: *const TnShape,
        faces: *const c_int,
        n: c_int,
        org: *const f64,
        dir: *const f64,
        angle: f64,
    ) -> *mut TnShape;
    pub fn tn_thicken(
        a0: *const TnShape,
        faces: *const c_int,
        n: c_int,
        t: f64,
        both: c_int,
        prefix: *const c_char,
    ) -> *mut TnShape;
    pub fn tn_offset_faces(
        a0: *const TnShape,
        faces: *const c_int,
        n: c_int,
        d: f64,
        prefix: *const c_char,
    ) -> *mut TnShape;
    pub fn tn_delete_faces(a0: *const TnShape, faces: *const c_int, n: c_int) -> *mut TnShape;
    pub fn tn_split(
        a0: *const TnShape,
        tools: *const *const TnShape,
        nt: c_int,
        prefix: *const c_char,
    ) -> *mut TnShape;
    pub fn tn_plane_face(plane: *const f64, half: f64) -> *mut TnShape;
    pub fn tn_surface_extended(a0: *const TnShape, face: c_int, grow: f64) -> *mut TnShape;
    pub fn tn_transform(a0: *const TnShape, m: *const f64, copy: c_int) -> *mut TnShape;
    pub fn tn_solids(a0: *const TnShape) -> *mut TnShape;
    pub fn tn_sew(
        l: *const *const TnShape,
        n: c_int,
        tol: f64,
        make_solid: c_int,
        prefix: *const c_char,
    ) -> *mut TnShape;
    pub fn tn_trim(
        s: *const TnShape,
        tool: *const TnShape,
        keep: *const f64,
        has_keep: c_int,
        flip: c_int,
        prefix: *const c_char,
    ) -> *mut TnShape;
    pub fn tn_extend(
        s: *const TnShape,
        edges: *const c_int,
        n: c_int,
        dist: f64,
        prefix: *const c_char,
    ) -> *mut TnShape;
    pub fn tn_fill(a0: *const TnShape, prefix: *const c_char) -> *mut TnShape;
    pub fn tn_loft_surface(
        sections: *const *const TnShape,
        n: c_int,
        ruled: c_int,
        prefix: *const c_char,
    ) -> *mut TnShape;
    pub fn tn_hlr(a0: *const *const TnShape, n: c_int, frame: *const f64, tol: f64) -> *mut c_char;
    pub fn tn_cam_rings(
        part: *const TnShape,
        bound: *const TnShape,
        zs: f64,
        z: f64,
        r: f64,
        step: f64,
        mode: c_int,
        tol: f64,
    ) -> *mut c_char;
    pub fn tn_section(a0: *const TnShape, plane: *const f64, tol: f64) -> *mut c_char;
    pub fn tn_to_brep(a0: *const TnShape, len: *mut usize) -> *mut u8;
    pub fn tn_from_brep(a0: *const u8, len: usize) -> *mut TnShape;
    pub fn tn_from_mesh(
        pos: *const f32,
        npos: u32,
        idx: *const u32,
        nidx: u32,
        solid: *mut c_int,
    ) -> *mut TnShape;
    pub fn tn_read_cad(
        path: *const c_char,
        iges: c_int,
        out: *mut *mut *mut TnShape,
        n: *mut c_int,
    ) -> *mut c_char;
    pub fn tn_free_list(a0: *mut *mut TnShape);
    pub fn tn_write_cad(
        path: *const c_char,
        iges: c_int,
        shapes: *const *const TnShape,
        names: *const *const c_char,
        colors: *const f64,
        xf: *const f64,
        parent: *const c_int,
        n: c_int,
    ) -> c_int;
}
