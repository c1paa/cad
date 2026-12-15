// C ABI over OpenCASCADE used by the Rust kernel crate.
// Every function returning a pointer returns NULL on failure; call tn_last_error() for the reason.
#pragma once
#include <cstddef>
#include <cstdint>

struct TnShape; // a TopoDS_Shape plus persistent names for its faces (or edges, for profiles)

struct TnMesh {
  float* pos;       uint32_t npos;      // xyz triplets count
  float* nrm;                           // same count as pos
  uint32_t* idx;    uint32_t nidx;      // triangle indices count
  uint32_t* face_start; uint32_t nfaces; // nfaces+1 offsets into idx
  float* epos;      uint32_t nepos;     // edge polyline points
  uint32_t* edge_start; uint32_t nedges; // nedges+1 offsets into epos (points)
};

extern "C" {
const char* tn_last_error();
void tn_init();
void tn_free(TnShape*);
void tn_free_str(char*);
void tn_free_mesh(TnMesh*);
void tn_free_bytes(uint8_t*);
TnShape* tn_clone(const TnShape*);

// --- inspection
char* tn_topology(const TnShape*, int with_edges);
int tn_shape_kind(const TnShape*); // TopAbs_ShapeEnum, -1 when null
int tn_count(const TnShape*, int kind);
int tn_props(const TnShape*, double out[20]); // vol, area, com3, inertia9 (row major, about com), bbox6
int tn_mass_props(const TnShape*, double out[13]); // refined vol, com3, inertia9; 0 means keep tn_props
int tn_check(const TnShape*, char** report);
TnShape* tn_heal(const TnShape*);
TnMesh* tn_mesh(const TnShape*, double lin, double ang);
double tn_distance(const TnShape* a, int ka, int ia, const TnShape* b, int kb, int ib, double out[6]);
int tn_contains(const TnShape*, const double p[3]);
int tn_ray(const TnShape*, const double org[3], const double dir[3], double out[4], int* face);

// --- naming
int tn_set_name(TnShape*, int face, const char* name);
void tn_prefix_names(TnShape*, const char* prefix);
void tn_name_rest(TnShape*, const char* prefix);

// --- profiles. Curve encoding is documented in curves.cpp
// returns a compound of planar faces, one per minimal closed region; edges are named by names[i]
TnShape* tn_regions(const double plane[12], const double* buf, int n, const char* const* names, char** info);
TnShape* tn_wires(const double plane[12], const double* buf, int n, const char* const* names);
TnShape* tn_sub(const TnShape*, int kind, int index); // keeps names
TnShape* tn_compound(const TnShape* const*, int n);
TnShape* tn_face_profile(const TnShape*, int face, const char* prefix); // face as profile, edges named
TnShape* tn_merge_faces(const TnShape* compound_of_faces);
TnShape* tn_wire_from_edges(const TnShape* const*, const int* edge_idx, int n);
int tn_project(const TnShape*, int kind, int index, const double plane[12], double* out, int cap);

// --- modelling
TnShape* tn_prism(const TnShape* profile, const double vec[3], const char* prefix);
TnShape* tn_prism_taper(const TnShape* profile, const double vec[3], double angle, const char* prefix);
TnShape* tn_revolve(const TnShape* profile, const double org[3], const double dir[3], double angle, const char* prefix);
TnShape* tn_sweep(const TnShape* profile, const TnShape* spine, int frenet, const char* prefix);
TnShape* tn_loft(const TnShape* const* sections, int n, int ruled, int closed, const char* prefix);
TnShape* tn_helix(const double frame[12], double radius, double pitch, double turns, double taper, int left);
TnShape* tn_box(const double frame[12], double x, double y, double z, const char* prefix);
TnShape* tn_cylinder(const double frame[12], double r1, double r2, double h, const char* prefix);
TnShape* tn_sphere(const double frame[12], double r, const char* prefix);
TnShape* tn_torus(const double frame[12], double r1, double r2, const char* prefix);
TnShape* tn_boolean(int op, const TnShape* const* args, int na, const TnShape* const* tools, int nt, int unify, double fuzzy);
TnShape* tn_fillet(const TnShape*, const int* edges, const double* r1, const double* r2, int n, const char* prefix);
TnShape* tn_chamfer(const TnShape*, const int* edges, int n, double d1, double d2, double angle, const char* prefix);
TnShape* tn_shell(const TnShape*, const int* faces, int n, double t, const char* prefix);
TnShape* tn_draft(const TnShape*, const int* faces, int n, const double org[3], const double dir[3], double angle);
TnShape* tn_thicken(const TnShape*, const int* faces, int n, double t, int both, const char* prefix);
TnShape* tn_offset_faces(const TnShape*, const int* faces, int n, double d, const char* prefix);
TnShape* tn_delete_faces(const TnShape*, const int* faces, int n);
TnShape* tn_split(const TnShape*, const TnShape* const* tools, int nt, const char* prefix);
TnShape* tn_plane_face(const double plane[12], double half);
TnShape* tn_surface_extended(const TnShape*, int face, double grow);
TnShape* tn_transform(const TnShape*, const double m[12], int copy);
TnShape* tn_solids(const TnShape*); // compound that holds only valid solids

// --- drawing
char* tn_hlr(const TnShape* const*, int n, const double frame[12], double tol);
char* tn_section(const TnShape*, const double plane[12], double tol);
char* tn_section_curves(const TnShape*, const double plane[12]);

// --- exchange
uint8_t* tn_to_brep(const TnShape*, size_t* len);
TnShape* tn_from_brep(const uint8_t*, size_t len);
TnShape* tn_from_mesh(const float* pos, uint32_t npos, const uint32_t* idx, uint32_t nidx, int* solid);
// assembly json + list of shapes: shapes are returned through out (caller frees each and the array with tn_free_list)
char* tn_read_cad(const char* path, int iges, TnShape*** out, int* n);
void tn_free_list(TnShape**);
int tn_write_cad(const char* path, int iges, const TnShape* const* shapes, const char* const* names,
                 const double* colors, const double* xf, const int* parent, int n);
}
