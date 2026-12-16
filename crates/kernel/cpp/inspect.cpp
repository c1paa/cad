// Inspection: topology dump with persistent names, mass properties, meshing, distances.
#include "common.h"
#include <BRepAdaptor_Curve.hxx>
#include <BRepAdaptor_Surface.hxx>
#include <BRepBndLib.hxx>
#include <BRepBuilderAPI_MakeVertex.hxx>
#include <BRepCheck_Analyzer.hxx>
#include <BRepClass3d_SolidClassifier.hxx>
#include <BRepExtrema_DistShapeShape.hxx>
#include <BRepGProp.hxx>
#include <BRepGProp_Face.hxx>
#include <BRepLib_ToolTriangulatedShape.hxx>
#include <BRepMesh_IncrementalMesh.hxx>
#include <BRepTools.hxx>
#include <Bnd_Box.hxx>
#include <GCPnts_AbscissaPoint.hxx>
#include <GCPnts_TangentialDeflection.hxx>
#include <GProp_GProps.hxx>
#include <IntCurvesFace_ShapeIntersector.hxx>
#include <Poly_PolygonOnTriangulation.hxx>
#include <Poly_Triangulation.hxx>
#include <ShapeBuild_ReShape.hxx>
#include <ShapeFix_Shape.hxx>
#include <ShapeFix_Solid.hxx>
#include <algorithm>
#include <cmath>
#include <cstring>
#include <map>

static thread_local std::string g_err;
void tn_set_error(const std::string& e) { g_err = e; }
char* tn_dup(const std::string& s) {
  char* p = (char*)malloc(s.size() + 1);
  memcpy(p, s.c_str(), s.size() + 1);
  return p;
}
gp_Ax3 tn_ax3(const double f[12]) {
  gp_Pnt o(f[0], f[1], f[2]);
  gp_Dir x(f[3], f[4], f[5]), z(f[9], f[10], f[11]);
  return gp_Ax3(o, z, x);
}
void tn_jnum(std::string& o, double v) {
  char b[40];
  if (!std::isfinite(v)) v = 0;
  if (std::fabs(v) < 1e-12) v = 0;
  snprintf(b, sizeof b, "%.10g", v);
  o += b;
}
void tn_jstr(std::string& o, const std::string& v) {
  o += '"';
  for (unsigned char c : v) {
    if (c == '"' || c == '\\') { o += '\\'; o += (char)c; }
    else if (c < 0x20) { char b[8]; snprintf(b, sizeof b, "\\u%04x", c); o += b; }
    else o += (char)c;
  }
  o += '"';
}
// An edge that lies inside one face and divides nothing: where a cylinder touches a flat face, joining leaves the line of
// contact as a slit in that face. It is real geometry, but like a seam it is not an edge of the part, so it is not drawn.
static bool lies_inside(const TopoDS_Edge& e, const TopoDS_Face& f) {
  int n = 0;
  for (TopExp_Explorer x(f, TopAbs_EDGE); x.More(); x.Next()) {
    if (!x.Current().IsSame(e)) continue;
    if (x.Current().Orientation() == TopAbs_INTERNAL || x.Current().Orientation() == TopAbs_EXTERNAL) return true;
    n++;
  }
  return n > 1;
}

static void jvec(std::string& o, const gp_XYZ& p) {
  o += '['; tn_jnum(o, p.X()); o += ','; tn_jnum(o, p.Y()); o += ','; tn_jnum(o, p.Z()); o += ']';
}

// ---- naming -------------------------------------------------------------------------------
static std::string short_name(const std::string& n) {
  if (n.size() <= 160) return n;
  uint64_t h = 1469598103934665603ull;
  for (unsigned char c : n) { h ^= c; h *= 1099511628211ull; }
  char b[24];
  snprintf(b, sizeof b, "~%08x", (unsigned)(h ^ (h >> 32)));
  // keep a readable head, cut at a safe character
  std::string head;
  for (char c : n.substr(0, 60)) head += (c == '(' || c == ')' || c == '|' || c == '&' || c == '#') ? '_' : c;
  return head + b;
}

static long long q(double v) { return (long long)std::llround(v * 1e4); }
struct Key { long long z, y, x; bool operator<(const Key& o) const { return std::tie(z, y, x) < std::tie(o.z, o.y, o.x); } };
static Key key_of(const gp_Pnt& p) { return {q(p.Z()), q(p.Y()), q(p.X())}; }

// turns equal names into name#1, name#2... ordered by position, so that order does not depend on the kernel
static void disambiguate(std::vector<std::string>& names, const std::vector<gp_Pnt>& at) {
  std::map<std::string, std::vector<int>> by;
  for (int i = 0; i < (int)names.size(); i++) if (!names[i].empty()) by[names[i]].push_back(i);
  for (auto& kv : by) {
    if (kv.second.size() < 2) continue;
    std::sort(kv.second.begin(), kv.second.end(), [&](int a, int b) {
      Key ka = key_of(at[a]), kb = key_of(at[b]);
      if (ka < kb) return true; if (kb < ka) return false; return a < b; });
    int k = 1;
    for (int i : kv.second) names[i] = kv.first + "#" + std::to_string(k++);
  }
}

static gp_Pnt face_point(const TopoDS_Face& f, gp_Dir* n) {
  TopLoc_Location loc;
  if (BRep_Tool::Surface(f, loc).IsNull()) {
    // bare triangles: the first one stands for the face
    occ::handle<Poly_Triangulation> tr = BRep_Tool::Triangulation(f, loc);
    if (n) *n = gp_Dir(0, 0, 1);
    if (tr.IsNull() || tr->NbTriangles() == 0) return gp_Pnt();
    int i1, i2, i3; tr->Triangle(1).Get(i1, i2, i3);
    gp_Pnt a = tr->Node(i1).Transformed(loc), b = tr->Node(i2).Transformed(loc), c = tr->Node(i3).Transformed(loc);
    gp_Vec m = gp_Vec(a, b).Crossed(gp_Vec(a, c));
    if (n && m.Magnitude() > 1e-12) *n = gp_Dir(m);
    return gp_Pnt((a.XYZ() + b.XYZ() + c.XYZ()) / 3);
  }
  BRepGProp_Face gf(f);
  double u1, u2, v1, v2;
  gf.Bounds(u1, u2, v1, v2);
  gp_Pnt p; gp_Vec nv;
  gf.Normal((u1 + u2) / 2, (v1 + v2) / 2, p, nv);
  if (n) { if (nv.Magnitude() > 1e-12) *n = gp_Dir(nv); else *n = gp_Dir(0, 0, 1); }
  return p;
}

static std::vector<std::string> raw_face_names(const TnShape& t, const ShapeMap& faces) {
  std::vector<std::string> r(faces.Extent());
  for (int i = 1; i <= faces.Extent(); i++)
    if (t.names.IsBound(faces(i))) r[i - 1] = t.names.Find(faces(i));
    else r[i - 1] = "?";
  return r;
}

void tn_edge_names(const TnShape& t, NameMap& out) { // edge -> "faceA|faceB"
  AncMap anc;
  TopExp::MapShapesAndAncestors(t.s, TopAbs_EDGE, TopAbs_FACE, anc);
  for (int i = 1; i <= anc.Extent(); i++) {
    std::vector<std::string> ns;
    TopoDS_Shape prev;
    for (ShapeList::Iterator it(anc(i)); it.More(); it.Next()) {
      if (!prev.IsNull() && prev.IsSame(it.Value())) continue;
      prev = it.Value();
      ns.push_back(t.names.IsBound(it.Value()) ? t.names.Find(it.Value()) : std::string("?"));
    }
    std::sort(ns.begin(), ns.end());
    std::string s;
    for (auto& n : ns) { if (!s.empty()) s += "|"; s += n; }
    out.Bind(anc.FindKey(i), s);
  }
}

template <class T> static T* out_copy(const std::vector<T>& v) {
  T* p = (T*)malloc(v.size() * sizeof(T) + 8);
  if (!v.empty()) memcpy(p, v.data(), v.size() * sizeof(T));
  return p;
}

extern "C" {

const char* tn_last_error() { return g_err.c_str(); }
void tn_init() { BRepBuilderAPI_MakeVertex warm(gp_Pnt(0, 0, 0)); (void)warm; }
void tn_free(TnShape* s) { delete s; }
void tn_free_str(char* s) { free(s); }
void tn_free_bytes(uint8_t* b) { free(b); }
TnShape* tn_clone(const TnShape* s) { return s ? new TnShape(*s) : nullptr; }
int tn_shape_kind(const TnShape* s) { return (!s || s->s.IsNull()) ? -1 : (int)s->s.ShapeType(); }
int tn_count(const TnShape* s, int kind) {
  if (!s || s->s.IsNull()) return 0;
  ShapeMap m;
  TopExp::MapShapes(s->s, (TopAbs_ShapeEnum)kind, m);
  return m.Extent();
}

int tn_set_name(TnShape* t, int face, const char* name) {
  ShapeMap m;
  TopExp::MapShapes(t->s, TopAbs_FACE, m);
  if (face < 0 || face >= m.Extent()) return 0;
  t->names.Bind(m(face + 1), name);
  return 1;
}
void tn_prefix_names(TnShape* t, const char* prefix) {
  NameMap n;
  for (NameMap::Iterator it(t->names); it.More(); it.Next())
    n.Bind(it.Key(), short_name(std::string(prefix) + "(" + it.Value() + ")"));
  t->names = n;
}
void tn_name_rest(TnShape* t, const char* prefix) {
  ShapeMap m;
  TopExp::MapShapes(t->s, TopAbs_FACE, m);
  std::vector<std::pair<Key, int>> un;
  for (int i = 1; i <= m.Extent(); i++) {
    if (t->names.IsBound(m(i))) {
      const std::string& n = t->names.Find(m(i));
      if (n.size() > 160) t->names.Bind(m(i), short_name(n));
      continue;
    }
    un.push_back({key_of(face_point(TopoDS::Face(m(i)), nullptr)), i});
  }
  std::sort(un.begin(), un.end(), [](auto& a, auto& b) { if (a.first < b.first) return true; if (b.first < a.first) return false; return a.second < b.second; });
  int k = 1;
  for (auto& u : un) t->names.Bind(m(u.second), std::string(prefix) + ".f" + std::to_string(k++));
}

char* tn_topology(const TnShape* t, int with_edges) {
  TN_TRY
  std::string o = "{\"faces\":[";
  ShapeMap faces, edges, verts;
  TopExp::MapShapes(t->s, TopAbs_FACE, faces);
  TopExp::MapShapes(t->s, TopAbs_EDGE, edges);
  TopExp::MapShapes(t->s, TopAbs_VERTEX, verts);
  auto fn = raw_face_names(*t, faces);
  std::vector<std::string> raw = fn;
  std::vector<gp_Pnt> fc(faces.Extent());
  std::vector<gp_Dir> fd(faces.Extent(), gp_Dir(0, 0, 1));
  std::vector<double> fa(faces.Extent());
  for (int i = 1; i <= faces.Extent(); i++) {
    const TopoDS_Face& f = TopoDS::Face(faces(i));
    TopLoc_Location loc;
    if (BRep_Tool::Surface(f, loc).IsNull()) {
      // a face of bare triangles (a mesh that does not close): measured from them
      occ::handle<Poly_Triangulation> tr = BRep_Tool::Triangulation(f, loc);
      gp_XYZ c(0, 0, 0), n(0, 0, 0);
      double a = 0;
      for (int k = 1; tr && k <= tr->NbTriangles(); k++) {
        int i1, i2, i3; tr->Triangle(k).Get(i1, i2, i3);
        gp_Pnt p1 = tr->Node(i1).Transformed(loc), p2 = tr->Node(i2).Transformed(loc), p3 = tr->Node(i3).Transformed(loc);
        gp_XYZ m = (p2.XYZ() - p1.XYZ()).Crossed(p3.XYZ() - p1.XYZ());
        double ak = m.Modulus() / 2;
        a += ak; n += m; c += (p1.XYZ() + p2.XYZ() + p3.XYZ()) * (ak / 3);
      }
      fa[i - 1] = a;
      fc[i - 1] = a > 0 ? gp_Pnt(c / a) : gp_Pnt();
      if (n.Modulus() > 1e-12) fd[i - 1] = gp_Dir(n);
      continue;
    }
    GProp_GProps g;
    BRepGProp::SurfaceProperties(f, g);
    fa[i - 1] = g.Mass();
    fc[i - 1] = g.Mass() > 1e-14 ? g.CentreOfMass() : face_point(f, nullptr);
    face_point(f, &fd[i - 1]);
  }
  disambiguate(fn, fc);
  for (int i = 1; i <= faces.Extent(); i++) {
    const TopoDS_Face& f = TopoDS::Face(faces(i));
    if (i > 1) o += ',';
    o += "{\"n\":"; tn_jstr(o, fn[i - 1]);
    if (BRep_Tool::Surface(f).IsNull()) {
      o += ",\"t\":\"mesh\",\"a\":"; tn_jnum(o, fa[i - 1]);
      o += ",\"c\":"; jvec(o, fc[i - 1].XYZ());
      o += ",\"d\":"; jvec(o, fd[i - 1].XYZ());
      o += ",\"e\":[]}";
      continue;
    }
    BRepAdaptor_Surface s(f);
    const char* ty = "other";
    double r = 0, r2 = 0;
    gp_XYZ ax(0, 0, 0), org(0, 0, 0);
    bool has_ax = false;
    switch (s.GetType()) {
      case GeomAbs_Plane: ty = "plane"; break;
      case GeomAbs_Cylinder: ty = "cylinder"; r = s.Cylinder().Radius(); ax = s.Cylinder().Axis().Direction().XYZ(); org = s.Cylinder().Location().XYZ(); has_ax = true; break;
      case GeomAbs_Cone: ty = "cone"; r = s.Cone().RefRadius(); r2 = s.Cone().SemiAngle() * 180 / M_PI; ax = s.Cone().Axis().Direction().XYZ(); org = s.Cone().Apex().XYZ(); has_ax = true; break;
      case GeomAbs_Sphere: ty = "sphere"; r = s.Sphere().Radius(); org = s.Sphere().Location().XYZ(); has_ax = true; ax = gp_XYZ(0, 0, 1); break;
      case GeomAbs_Torus: ty = "torus"; r = s.Torus().MajorRadius(); r2 = s.Torus().MinorRadius(); ax = s.Torus().Axis().Direction().XYZ(); org = s.Torus().Location().XYZ(); has_ax = true; break;
      case GeomAbs_BezierSurface: case GeomAbs_BSplineSurface: ty = "spline"; break;
      case GeomAbs_SurfaceOfRevolution: ty = "revolved"; break;
      case GeomAbs_SurfaceOfExtrusion: ty = "extruded"; break;
      case GeomAbs_OffsetSurface: ty = "offset"; break;
      default: break;
    }
    o += ",\"t\":\""; o += ty; o += "\",\"a\":"; tn_jnum(o, fa[i - 1]);
    o += ",\"c\":"; jvec(o, fc[i - 1].XYZ());
    o += ",\"d\":"; jvec(o, fd[i - 1].XYZ());
    if (has_ax) { o += ",\"ax\":"; jvec(o, ax); o += ",\"o\":"; jvec(o, org); }
    if (r) { o += ",\"r\":"; tn_jnum(o, r); }
    if (r2) { o += ",\"r2\":"; tn_jnum(o, r2); }
    // is the material outside (hole) or inside (boss) for curved faces
    if (s.GetType() == GeomAbs_Cylinder || s.GetType() == GeomAbs_Cone || s.GetType() == GeomAbs_Sphere) {
      gp_Pnt p = face_point(f, nullptr);
      gp_Dir n; face_point(f, &n);
      gp_Vec rad(gp_Pnt(org), p);
      if (s.GetType() != GeomAbs_Sphere) rad -= gp_Vec(ax) * (rad * gp_Vec(ax));
      o += rad * gp_Vec(n) < 0 ? ",\"in\":true" : "";
    }
    o += ",\"e\":[";
    bool first = true;
    if (with_edges) {
      ShapeMap fe;
      TopExp::MapShapes(f, TopAbs_EDGE, fe);
      for (int k = 1; k <= fe.Extent(); k++) { if (!first) o += ','; first = false; o += std::to_string(edges.FindIndex(fe(k)) - 1); }
    }
    o += "]}";
  }
  o += "],\"edges\":[";
  if (with_edges) {
    AncMap anc;
    TopExp::MapShapesAndAncestors(t->s, TopAbs_EDGE, TopAbs_FACE, anc);
    NameMap en;
    tn_edge_names(*t, en);
    std::vector<std::string> names(edges.Extent());
    std::vector<gp_Pnt> mid(edges.Extent());
    std::vector<std::string> body(edges.Extent());
    for (int i = 1; i <= edges.Extent(); i++) {
      const TopoDS_Edge& e = TopoDS::Edge(edges(i));
      std::string& b = body[i - 1];
      if (BRep_Tool::Degenerated(e)) { b = "\"t\":\"degenerate\""; continue; }
      BRepAdaptor_Curve c(e);
      double u0 = c.FirstParameter(), u1 = c.LastParameter();
      gp_Pnt pa = c.Value(u0), pb = c.Value(u1), pm; gp_Vec tm;
      double len = GCPnts_AbscissaPoint::Length(c);
      double um = (u0 + u1) / 2;
      c.D1(um, pm, tm);
      mid[i - 1] = pm;
      std::vector<TopoDS_Face> fs;
      bool seam = false;
      if (anc.Contains(e)) for (ShapeList::Iterator it(anc.FindFromKey(e)); it.More(); it.Next()) {
        bool dup = false;
        for (auto& g : fs) dup |= g.IsSame(it.Value());
        if (dup) { seam = fs.size() == 1; continue; }
        fs.push_back(TopoDS::Face(it.Value()));
      }
      if (fs.size() == 1 && (BRep_Tool::IsClosed(e, fs[0]) || lies_inside(e, fs[0]))) seam = true;
      const char* ty = "curve";
      if (c.GetType() == GeomAbs_Line) ty = "line";
      else if (c.GetType() == GeomAbs_Circle) ty = std::fabs(std::fabs(u1 - u0) - 2 * M_PI) < 1e-6 ? "circle" : "arc";
      else if (c.GetType() == GeomAbs_Ellipse) ty = "ellipse";
      if (seam) ty = "seam";
      b = "\"t\":\""; b += ty; b += "\",\"l\":"; tn_jnum(b, len);
      b += ",\"m\":"; jvec(b, pm.XYZ()); b += ",\"a\":"; jvec(b, pa.XYZ()); b += ",\"b\":"; jvec(b, pb.XYZ());
      if (c.GetType() == GeomAbs_Line) { b += ",\"d\":"; jvec(b, c.Line().Direction().XYZ()); }
      else if (c.GetType() == GeomAbs_Circle) {
        b += ",\"d\":"; jvec(b, c.Circle().Axis().Direction().XYZ());
        b += ",\"o\":"; jvec(b, c.Circle().Location().XYZ());
        b += ",\"r\":"; tn_jnum(b, c.Circle().Radius());
      } else if (c.GetType() == GeomAbs_Ellipse) {
        b += ",\"d\":"; jvec(b, c.Ellipse().Axis().Direction().XYZ());
        b += ",\"o\":"; jvec(b, c.Ellipse().Location().XYZ());
      }
      b += ",\"f\":[";
      for (size_t k = 0; k < fs.size(); k++) { if (k) b += ','; b += std::to_string(faces.FindIndex(fs[k]) - 1); }
      b += "]";
      const char* cv = "open";
      if (seam) cv = "smooth";
      else if (fs.size() == 2 && tm.Magnitude() > 1e-12) {
        gp_Dir n[2];
        bool ok = true;
        for (int k = 0; k < 2; k++) {
          gp_Pnt2d uv;
          double f0, l0;
          occ::handle<Geom2d_Curve> pc = BRep_Tool::CurveOnSurface(e, fs[k], f0, l0);
          if (pc.IsNull()) { ok = false; break; }
          uv = pc->Value((f0 + l0) / 2);
          BRepGProp_Face gf(fs[k]);
          gp_Pnt p; gp_Vec nv;
          gf.Normal(uv.X(), uv.Y(), p, nv);
          if (nv.Magnitude() < 1e-12) { ok = false; break; }
          n[k] = gp_Dir(nv);
        }
        if (ok) {
          gp_Vec T = tm;
          // orientation of the edge inside the first face
          for (TopExp_Explorer ex(fs[0].Oriented(TopAbs_FORWARD), TopAbs_EDGE); ex.More(); ex.Next())
            if (ex.Current().IsSame(e)) {
              bool rev = ex.Current().Orientation() == TopAbs_REVERSED;
              if (fs[0].Orientation() == TopAbs_REVERSED) rev = !rev;
              if (rev) T.Reverse();
              break;
            }
          gp_Vec in = gp_Vec(n[0]).Crossed(T);
          double s = gp_Vec(n[1]) * in.Normalized();
          double cosang = n[0].Dot(n[1]);
          if (cosang > std::cos(0.02)) cv = "smooth";
          else cv = s < 0 ? "convex" : "concave";
        }
      }
      b += ",\"cv\":\""; b += cv; b += "\"";
      if (!seam) names[i - 1] = en.IsBound(e) ? en.Find(e) : "?";
      // history key: the sketch vertex that swept this edge out (decisions/0019)
      if (t->names.IsBound(e)) { b += ",\"h\":"; tn_jstr(b, t->names.Find(e)); }
    }
    disambiguate(names, mid);
    for (int i = 0; i < edges.Extent(); i++) {
      if (i) o += ',';
      o += "{\"n\":"; tn_jstr(o, names[i]); o += ','; o += body[i]; o += '}';
    }
  }
  o += "],\"verts\":[";
  if (with_edges) {
    AncMap anc;
    TopExp::MapShapesAndAncestors(t->s, TopAbs_VERTEX, TopAbs_FACE, anc);
    std::vector<std::string> names(verts.Extent());
    std::vector<gp_Pnt> at(verts.Extent());
    for (int i = 1; i <= verts.Extent(); i++) {
      at[i - 1] = BRep_Tool::Pnt(TopoDS::Vertex(verts(i)));
      std::vector<std::string> ns;
      if (anc.Contains(verts(i))) for (ShapeList::Iterator it(anc.FindFromKey(verts(i))); it.More(); it.Next())
        ns.push_back(raw[faces.FindIndex(it.Value()) - 1]);
      std::sort(ns.begin(), ns.end());
      ns.erase(std::unique(ns.begin(), ns.end()), ns.end());
      std::string s;
      for (auto& n : ns) { if (!s.empty()) s += "&"; s += n; }
      names[i - 1] = ns.size() < 2 ? "" : s; // seam and free vertices have no name of their own
    }
    disambiguate(names, at);
    for (int i = 0; i < verts.Extent(); i++) {
      if (i) o += ',';
      o += "{\"n\":"; tn_jstr(o, names[i]); o += ",\"p\":"; jvec(o, at[i].XYZ());
      if (t->names.IsBound(verts(i + 1))) { o += ",\"h\":"; tn_jstr(o, t->names.Find(verts(i + 1))); }
      o += '}';
    }
  }
  o += "]}";
  return tn_dup(o);
  TN_CATCH(nullptr)
}

// The fast quadrature can badly undercount a trimmed spline face, even on a valid solid.
static bool has_spline_faces(const TopoDS_Shape& solid) {
  bool spline = false;
  for (TopExp_Explorer ex(solid, TopAbs_FACE); ex.More(); ex.Next()) {
    const auto face = TopoDS::Face(ex.Current());
    TopLoc_Location loc;
    // The span-aware integrator skips mesh-only faces altogether; do not use partial results.
    if (BRep_Tool::Surface(face, loc).IsNull()) return false;
    const auto type = BRepAdaptor_Surface(face, false).GetType();
    spline = spline || type == GeomAbs_BSplineSurface || type == GeomAbs_BezierSurface;
  }
  return spline;
}

static bool spline_volume_properties(const TopoDS_Shape& solid, GProp_GProps& out) {
  try {
    if (!has_spline_faces(solid)) return false;
    GProp_GProps precise;
    // Use spline knot spans, and compute the centroid and inertia together with signed volume.
    const double err = BRepGProp::VolumePropertiesGK(solid, precise, 1e-6, false, true, true, true);
    if (err < 0.0 || !std::isfinite(err) || !std::isfinite(precise.Mass()) || precise.Mass() == 0.0)
      return false;
    const auto center = precise.CentreOfMass();
    const auto inertia = precise.MatrixOfInertia();
    bool finite = std::isfinite(center.X()) && std::isfinite(center.Y()) && std::isfinite(center.Z());
    for (int i = 1; i <= 3; i++)
      for (int j = 1; j <= 3; j++) finite = finite && std::isfinite(inertia(i, j));
    if (!finite) return false;
    out = precise;
    return true;
  } catch (const Standard_Failure&) {
    // A solid the span-aware method cannot integrate still gets the original estimate.
    return false;
  }
}

int tn_mass_props(const TnShape* t, double out[13]) {
  TN_TRY
  GProp_GProps v;
  TopExp_Explorer solids(t->s, TopAbs_SOLID);
  if (!solids.More()) return 0;
  if (t->s.ShapeType() == TopAbs_SOLID) {
    if (!spline_volume_properties(t->s, v)) return 0;
  } else {
    // Compute each solid locally before composing mass and tensor. Free faces add no volume.
    for (; solids.More(); solids.Next()) {
      GProp_GProps part;
      if (!spline_volume_properties(solids.Current(), part))
        BRepGProp::VolumeProperties(solids.Current(), part);
      v.Add(part);
    }
  }
  out[0] = v.Mass();
  auto c = v.Mass() != 0 ? v.CentreOfMass() : gp_Pnt(0, 0, 0);
  out[1] = c.X(); out[2] = c.Y(); out[3] = c.Z();
  auto inertia = v.MatrixOfInertia();
  for (int i = 0; i < 3; i++) for (int j = 0; j < 3; j++) out[4 + i * 3 + j] = inertia(i + 1, j + 1);
  return 1;
  TN_CATCH(0)
}

int tn_props(const TnShape* t, double out[20]) {
  TN_TRY
  GProp_GProps v, s;
  BRepGProp::SurfaceProperties(t->s, s);
  bool solid = TopExp_Explorer(t->s, TopAbs_SOLID).More();
  if (solid) BRepGProp::VolumeProperties(t->s, v);
  const GProp_GProps& g = solid ? v : s;
  out[0] = solid ? v.Mass() : 0;
  out[1] = s.Mass();
  gp_Pnt c = g.Mass() != 0 ? g.CentreOfMass() : gp_Pnt(0, 0, 0);
  out[2] = c.X(); out[3] = c.Y(); out[4] = c.Z();
  gp_Mat m = g.MatrixOfInertia();
  for (int i = 0; i < 3; i++) for (int j = 0; j < 3; j++) out[5 + i * 3 + j] = m(i + 1, j + 1);
  Bnd_Box b;
  BRepBndLib::AddOptimal(t->s, b, false, false);
  if (b.IsVoid()) { for (int i = 14; i < 20; i++) out[i] = 0; return 1; }
  b.SetGap(0);
  b.Get(out[14], out[15], out[16], out[17], out[18], out[19]);
  return 1;
  TN_CATCH(0)
}

int tn_check(const TnShape* t, char** report) {
  TN_TRY
  BRepCheck_Analyzer a(t->s, true);
  if (report) *report = nullptr;
  if (a.IsValid()) return 1;
  if (report) {
    std::string r;
    ShapeMap fm;
    TopExp::MapShapes(t->s, TopAbs_FACE, fm);
    int bad = 0;
    for (int i = 1; i <= fm.Extent(); i++)
      if (!a.IsValid(fm(i))) { bad++; if (bad <= 5) { if (!r.empty()) r += ", "; r += t->names.IsBound(fm(i)) ? t->names.Find(fm(i)) : "?"; } }
    *report = tn_dup(bad ? "invalid faces: " + r : "invalid topology");
  }
  return 0;
  TN_CATCH(0)
}

TnShape* tn_heal(const TnShape* t) {
  TN_TRY
  ShapeFix_Shape fx(t->s);
  fx.Perform();
  TnShape* r = new TnShape;
  r->s = fx.Shape();
  for (NameMap::Iterator it(t->names); it.More(); it.Next()) {
    TopoDS_Shape n = fx.Context()->Apply(it.Key());
    if (!n.IsNull()) for (TopExp_Explorer ex(n, TopAbs_FACE); ex.More(); ex.Next()) r->names.Bind(ex.Current(), it.Value());
  }
  return r;
  TN_CATCH(nullptr)
}

void tn_free_mesh(TnMesh* m) {
  if (!m) return;
  free(m->pos); free(m->nrm); free(m->idx); free(m->face_start); free(m->epos); free(m->edge_start);
  delete m;
}

TnMesh* tn_mesh(const TnShape* t, double lin, double ang) {
  TN_TRY
  BRepMesh_IncrementalMesh mk(t->s, lin, false, ang, true);
  std::vector<float> pos, nrm, epos;
  std::vector<uint32_t> idx, fs{0}, es{0};
  ShapeMap faces, edges;
  TopExp::MapShapes(t->s, TopAbs_FACE, faces);
  TopExp::MapShapes(t->s, TopAbs_EDGE, edges);
  for (int i = 1; i <= faces.Extent(); i++) {
    const TopoDS_Face& f = TopoDS::Face(faces(i));
    TopLoc_Location loc;
    occ::handle<Poly_Triangulation> tri = BRep_Tool::Triangulation(f, loc);
    if (!tri.IsNull() && tri->NbTriangles() > 0) {
      if (!tri->HasNormals()) BRepLib_ToolTriangulatedShape::ComputeNormals(f, tri);
      uint32_t base = pos.size() / 3;
      const gp_Trsf& tr = loc.Transformation();
      bool rev = f.Orientation() == TopAbs_REVERSED;
      bool hasn = tri->HasNormals();
      for (int k = 1; k <= tri->NbNodes(); k++) {
        gp_Pnt p = tri->Node(k).Transformed(tr);
        gp_Dir n = hasn ? tri->Normal(k).Transformed(tr) : gp_Dir(0, 0, 1);
        double s = rev ? -1 : 1;
        pos.push_back(p.X()); pos.push_back(p.Y()); pos.push_back(p.Z());
        nrm.push_back(n.X() * s); nrm.push_back(n.Y() * s); nrm.push_back(n.Z() * s);
      }
      bool flip = rev != tr.IsNegative();
      for (int k = 1; k <= tri->NbTriangles(); k++) {
        int a, b, c;
        tri->Triangle(k).Get(a, b, c);
        if (flip) std::swap(b, c);
        idx.push_back(base + a - 1); idx.push_back(base + b - 1); idx.push_back(base + c - 1);
      }
    }
    fs.push_back(idx.size());
  }
  AncMap anc;
  TopExp::MapShapesAndAncestors(t->s, TopAbs_EDGE, TopAbs_FACE, anc);
  for (int i = 1; i <= edges.Extent(); i++) {
    const TopoDS_Edge& e = TopoDS::Edge(edges(i));
    bool done = BRep_Tool::Degenerated(e);
    if (!done && anc.Contains(e)) {
      const ShapeList& l = anc.FindFromKey(e);
      if (!l.IsEmpty()) {
        const TopoDS_Face& f = TopoDS::Face(l.First());
        if ((BRep_Tool::IsClosed(e, f) || lies_inside(e, f)) && l.Extent() >= 1) {
          bool one = true;
          for (ShapeList::Iterator it(l); it.More(); it.Next()) one &= it.Value().IsSame(f);
          if (one) done = true; // seam: not drawn
        }
        if (!done) {
          TopLoc_Location loc;
          occ::handle<Poly_Triangulation> tri = BRep_Tool::Triangulation(f, loc);
          occ::handle<Poly_PolygonOnTriangulation> pl;
          if (!tri.IsNull()) pl = BRep_Tool::PolygonOnTriangulation(e, tri, loc);
          if (!pl.IsNull()) {
            for (int k = 1; k <= pl->NbNodes(); k++) {
              gp_Pnt p = tri->Node(pl->Node(k)).Transformed(loc.Transformation());
              epos.push_back(p.X()); epos.push_back(p.Y()); epos.push_back(p.Z());
            }
            done = true;
          }
        }
      }
    }
    if (!done) {
      BRepAdaptor_Curve c(e);
      GCPnts_TangentialDeflection d(c, ang, lin);
      for (int k = 1; k <= d.NbPoints(); k++) {
        gp_Pnt p = d.Value(k);
        epos.push_back(p.X()); epos.push_back(p.Y()); epos.push_back(p.Z());
      }
    }
    es.push_back(epos.size() / 3);
  }
  TnMesh* m = new TnMesh;
  m->pos = out_copy(pos); m->npos = pos.size() / 3; m->nrm = out_copy(nrm);
  m->idx = out_copy(idx); m->nidx = idx.size();
  m->face_start = out_copy(fs); m->nfaces = faces.Extent();
  m->epos = out_copy(epos); m->nepos = epos.size() / 3;
  m->edge_start = out_copy(es); m->nedges = edges.Extent();
  return m;
  TN_CATCH(nullptr)
}

// a C++ helper inside the C interface: MSVC needs it marked
extern "C++" {
static TopoDS_Shape pick(const TnShape* t, int kind, int idx) {
  if (kind <= 0) return t->s;
  ShapeMap m;
  TopExp::MapShapes(t->s, kind == 1 ? TopAbs_FACE : kind == 2 ? TopAbs_EDGE : TopAbs_VERTEX, m);
  if (idx < 0 || idx >= m.Extent()) return TopoDS_Shape();
  return m(idx + 1);
}
}

double tn_distance(const TnShape* a, int ka, int ia, const TnShape* b, int kb, int ib, double out[6]) {
  TN_TRY
  TopoDS_Shape x = pick(a, ka, ia), y = pick(b, kb, ib);
  if (x.IsNull() || y.IsNull()) { tn_set_error("element not found"); return -1; }
  BRepExtrema_DistShapeShape d(x, y);
  if (!d.IsDone() || d.NbSolution() < 1) { tn_set_error("distance could not be computed"); return -1; }
  gp_Pnt p = d.PointOnShape1(1), q = d.PointOnShape2(1);
  out[0] = p.X(); out[1] = p.Y(); out[2] = p.Z(); out[3] = q.X(); out[4] = q.Y(); out[5] = q.Z();
  return d.Value();
  TN_CATCH(-1)
}

int tn_contains(const TnShape* t, const double p[3]) {
  TN_TRY
  for (TopExp_Explorer ex(t->s, TopAbs_SOLID); ex.More(); ex.Next()) {
    BRepClass3d_SolidClassifier c(ex.Current(), gp_Pnt(p[0], p[1], p[2]), 1e-6);
    if (c.State() == TopAbs_IN) return 1;
    if (c.State() == TopAbs_ON) return 2;
  }
  return 0;
  TN_CATCH(-1)
}

int tn_ray(const TnShape* t, const double org[3], const double dir[3], double out[4], int* face) {
  TN_TRY
  IntCurvesFace_ShapeIntersector it;
  it.Load(t->s, 1e-6);
  it.PerformNearest(gp_Lin(gp_Pnt(org[0], org[1], org[2]), gp_Dir(dir[0], dir[1], dir[2])), 1e-6, 1e9);
  if (!it.IsDone() || it.NbPnt() < 1) return 0;
  gp_Pnt p = it.Pnt(1);
  out[0] = p.X(); out[1] = p.Y(); out[2] = p.Z(); out[3] = it.WParameter(1);
  ShapeMap m;
  TopExp::MapShapes(t->s, TopAbs_FACE, m);
  *face = m.FindIndex(it.Face(1)) - 1;
  return 1;
  TN_CATCH(0)
}

} // extern C
