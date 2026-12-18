// Modelling operations. Each operation carries face names from its inputs to its result and
// names the faces it creates after the profile edge, face or edge that produced them.
#include "common.h"
#include <BOPAlgo_Tools.hxx>
#include <BOPTools_AlgoTools3D.hxx>
#include <BRepAdaptor_Curve.hxx>
#include <BRepAdaptor_Surface.hxx>
#include <BRepAlgoAPI_BuilderAlgo.hxx>
#include <BRepAlgoAPI_Common.hxx>
#include <BRepAlgoAPI_Cut.hxx>
#include <BRepAlgoAPI_Defeaturing.hxx>
#include <BRepAlgoAPI_Fuse.hxx>
#include <BRepAlgoAPI_Splitter.hxx>
#include <BRepBndLib.hxx>
#include <BRepBuilderAPI_Copy.hxx>
#include <BRepBuilderAPI_GTransform.hxx>
#include <BRepBuilderAPI_MakeEdge.hxx>
#include <BRepBuilderAPI_MakeFace.hxx>
#include <BRepBuilderAPI_MakePolygon.hxx>
#include <BRepGProp.hxx>
#include <GProp_GProps.hxx>
#include <BRepBuilderAPI_MakeSolid.hxx>
#include <BRepBuilderAPI_MakeWire.hxx>
#include <BRepBuilderAPI_Sewing.hxx>
#include <BRepFill_Filling.hxx>
#include <ShapeAnalysis_FreeBounds.hxx>
#include <TopTools_HSequenceOfShape.hxx>
#include <BRepBuilderAPI_Transform.hxx>
#include <BRepCheck_Analyzer.hxx>
#include <BRepClass3d_SolidClassifier.hxx>
#include <BRepClass_FaceClassifier.hxx>
#include <BRepExtrema_DistShapeShape.hxx>
#include <BRepFilletAPI_MakeChamfer.hxx>
#include <BRepFilletAPI_MakeFillet.hxx>
#include <BRepGProp.hxx>
#include <BRepGProp_Face.hxx>
#include <BRepLib.hxx>
#include <BRepTools_ReShape.hxx>
#include <TopTools_IndexedDataMapOfShapeListOfShape.hxx>
#include <BRepOffsetAPI_DraftAngle.hxx>
#include <BRepOffsetAPI_MakePipeShell.hxx>
#include <BRepOffsetAPI_MakeThickSolid.hxx>
#include <BRepOffsetAPI_ThruSections.hxx>
#include <BRepOffset_MakeOffset.hxx>
#include <BRepPrimAPI_MakeBox.hxx>
#include <BRepPrimAPI_MakeCone.hxx>
#include <BRepPrimAPI_MakeCylinder.hxx>
#include <BRepPrimAPI_MakePrism.hxx>
#include <BRepPrimAPI_MakeRevol.hxx>
#include <BRepPrimAPI_MakeSphere.hxx>
#include <BRepPrimAPI_MakeTorus.hxx>
#include <BRepTools.hxx>
#include <Geom_Plane.hxx>
#include <gp_Ax3.hxx>
#include <gp_Pln.hxx>
#include <BRepTools_History.hxx>
#include <BRepTools_WireExplorer.hxx>
#include <Bnd_Box.hxx>
#include <GCPnts_QuasiUniformAbscissa.hxx>
#include <GProp_GProps.hxx>
#include <Geom2d_Line.hxx>
#include <Geom2d_TrimmedCurve.hxx>
#include <GeomAPI_Interpolate.hxx>
#include <Geom_BSplineCurve.hxx>
#include <Geom_ConicalSurface.hxx>
#include <Geom_CylindricalSurface.hxx>
#include <Geom_Surface.hxx>
#include <IntTools_Context.hxx>
#include <LocOpe_DPrism.hxx>
#include <NCollection_Array1.hxx>
#include <NCollection_HArray1.hxx>
#include <ShapeFix_Shape.hxx>
#include <ShapeUpgrade_UnifySameDomain.hxx>
#include <gp_Circ.hxx>
#include <gp_Elips.hxx>
#include <gp_GTrsf.hxx>
#include <BRepBuilderAPI_MakeVertex.hxx>
#include <Geom2d_Curve.hxx>
#include <algorithm>
#include <array>
#include <functional>
#include <cmath>
#include <map>
#include <set>

void tn_edge_names(const TnShape& t, NameMap& out);

static std::vector<std::pair<TopoDS_Shape, std::string>> ordered(const TnShape& t) {
  std::vector<std::pair<TopoDS_Shape, std::string>> r;
  ShapeMap m;
  TopExp::MapShapes(t.s, TopAbs_FACE, m);
  if (m.IsEmpty() || !t.names.IsBound(m(1))) TopExp::MapShapes(t.s, TopAbs_EDGE, m);
  for (int i = 1; i <= m.Extent(); i++)
    if (t.names.IsBound(m(i))) r.push_back({m(i), t.names.Find(m(i))});
  return r;
}
static void bind_once(NameMap& m, const TopoDS_Shape& s, const std::string& n) { if (!m.IsBound(s)) m.Bind(s, n); }

// named sub-shapes of one kind, sorted by name so that the smallest name wins when two meet
static std::vector<std::pair<TopoDS_Shape, std::string>> named_of(const TnShape& t, TopAbs_ShapeEnum k) {
  std::vector<std::pair<TopoDS_Shape, std::string>> r;
  for (NameMap::Iterator it(t.names); it.More(); it.Next()) if (!it.Key().IsNull() && it.Key().ShapeType() == k) r.push_back({it.Key(), it.Value()});
  std::stable_sort(r.begin(), r.end(), [](auto& a, auto& b) { return a.second < b.second; });
  return r;
}

// copy names of surviving faces through Modified(); history keys of edges and vertices (decisions/0019) go the same way
template <class H> static void carry(const TnShape& in, H& h, const ShapeMap& alive, NameMap& out) {
  auto one = [&](const TopoDS_Shape& s, const std::string& n) {
    const ShapeList& l = h.Modified(s);
    if (!l.IsEmpty()) { for (ShapeList::Iterator it(l); it.More(); it.Next()) if (alive.Contains(it.Value())) bind_once(out, it.Value(), n); }
    else if (alive.Contains(s)) bind_once(out, s, n);
  };
  for (auto& p : ordered(in)) one(p.first, p.second);
  for (auto k : {TopAbs_EDGE, TopAbs_VERTEX})
    for (auto& p : named_of(in, k)) {
      try { one(p.first, p.second); } catch (...) {}
    }
}
static ShapeMap alive_of(const TopoDS_Shape& s) { ShapeMap m; TopExp::MapShapes(s, TopAbs_FACE, m); TopExp::MapShapes(s, TopAbs_EDGE, m); TopExp::MapShapes(s, TopAbs_VERTEX, m); return m; }

static TnShape* finish(TnShape* r, const char* prefix) { tn_name_rest(r, prefix ? prefix : "x"); return r; }

static TnShape* unify(TnShape* r, bool edges) {
  try {
    ShapeUpgrade_UnifySameDomain u(r->s, edges, true, false);
    u.Build();
    if (u.Shape().IsNull()) return r;
    TnShape* n = new TnShape;
    n->s = u.Shape();
    auto h = u.History();
    carry(*r, *h, alive_of(n->s), n->names);
    delete r;
    return n;
  } catch (...) { return r; }
}

static double volume(const TopoDS_Shape& s) { GProp_GProps g; BRepGProp::VolumeProperties(s, g); return g.Mass(); }

// ---- curves -------------------------------------------------------------------------------
// f64 stream, each curve: type, name index, data
//  0 line x1 y1 x2 y2 | 1 circle cx cy r | 2 arc cx cy r a0 a1 (ccw) | 3 ellipse cx cy rx ry rot
//  4 elliptic arc cx cy rx ry rot a0 a1 | 5 bspline degree npoles nknots rational poles.. [weights..] flat-knots..
//  6 interpolation npts closed points..
struct Curve { TopoDS_Edge e; int name; };

static gp_Pnt at(const gp_Ax3& f, double x, double y) { return f.Location().Translated(gp_Vec(f.XDirection()) * x + gp_Vec(f.YDirection()) * y); }

static bool read_curves(const double plane[12], const double* b, int n, std::vector<Curve>& out) {
  gp_Ax3 f = tn_ax3(plane);
  int i = 0;
  auto add = [&](const TopoDS_Edge& e, int nm) { out.push_back({e, nm}); };
  while (i + 1 < n) {
    int ty = (int)b[i], nm = (int)b[i + 1];
    i += 2;
    const double* d = b + i;
    if (ty == 0) {
      gp_Pnt p = at(f, d[0], d[1]), q = at(f, d[2], d[3]);
      if (p.Distance(q) > 1e-7) add(BRepBuilderAPI_MakeEdge(p, q), nm);
      i += 4;
    } else if (ty == 1 || ty == 2) {
      if (d[2] > 1e-7) {
        gp_Circ c(gp_Ax2(at(f, d[0], d[1]), f.Direction(), f.XDirection()), d[2]);
        if (ty == 1) add(BRepBuilderAPI_MakeEdge(c), nm);
        else add(BRepBuilderAPI_MakeEdge(c, d[3], d[4]), nm);
      }
      i += ty == 1 ? 3 : 5;
    } else if (ty == 3 || ty == 4) {
      double rx = d[2], ry = d[3], rot = d[4], off = 0;
      if (ry > rx) { std::swap(rx, ry); rot += M_PI / 2; off = -M_PI / 2; }
      gp_Dir xd(gp_Vec(f.XDirection()) * std::cos(rot) + gp_Vec(f.YDirection()) * std::sin(rot));
      gp_Elips c(gp_Ax2(at(f, d[0], d[1]), f.Direction(), xd), rx, ry);
      if (ty == 3) add(BRepBuilderAPI_MakeEdge(c), nm);
      else add(BRepBuilderAPI_MakeEdge(c, d[5] + off, d[6] + off), nm);
      i += ty == 3 ? 5 : 7;
    } else if (ty == 5) {
      int deg = (int)d[0], np = (int)d[1], nk = (int)d[2], rat = (int)d[3];
      const double* p = d + 4;
      NCollection_Array1<gp_Pnt> poles(1, np);
      NCollection_Array1<double> w(1, np);
      for (int k = 0; k < np; k++) { poles(k + 1) = at(f, p[2 * k], p[2 * k + 1]); w(k + 1) = rat ? p[2 * np + k] : 1.0; }
      const double* kn = p + 2 * np + (rat ? np : 0);
      std::vector<double> ks; std::vector<int> ms;
      for (int k = 0; k < nk; k++) { if (ks.empty() || kn[k] - ks.back() > 1e-12) { ks.push_back(kn[k]); ms.push_back(1); } else ms.back()++; }
      NCollection_Array1<double> K(1, (int)ks.size());
      NCollection_Array1<int> M(1, (int)ks.size());
      for (size_t k = 0; k < ks.size(); k++) { K((int)k + 1) = ks[k]; M((int)k + 1) = ms[k]; }
      occ::handle<Geom_BSplineCurve> c = new Geom_BSplineCurve(poles, w, K, M, deg, false);
      add(BRepBuilderAPI_MakeEdge(c), nm);
      i += 4 + 2 * np + (rat ? np : 0) + nk;
    } else if (ty == 6) {
      int np = (int)d[0]; bool closed = d[1] != 0;
      const double* p = d + 2;
      occ::handle<NCollection_HArray1<gp_Pnt>> pts = new NCollection_HArray1<gp_Pnt>(1, np);
      for (int k = 0; k < np; k++) pts->SetValue(k + 1, at(f, p[2 * k], p[2 * k + 1]));
      GeomAPI_Interpolate ip(pts, closed, 1e-7);
      ip.Perform();
      if (!ip.IsDone()) { tn_set_error("spline could not be interpolated"); return false; }
      add(BRepBuilderAPI_MakeEdge(ip.Curve()), nm);
      i += 2 + 2 * np;
    } else { tn_set_error("unknown curve type"); return false; }
  }
  return true;
}

// splits curves at their intersections; result keeps names
static bool split_curves(const std::vector<Curve>& cs, const char* const* names, TopoDS_Compound& comp, NameMap& nm) {
  BRep_Builder bb;
  bb.MakeCompound(comp);
  if (cs.size() == 1) { bb.Add(comp, cs[0].e); nm.Bind(cs[0].e, names[cs[0].name]); return true; }
  BRepAlgoAPI_BuilderAlgo bf;
  ShapeList args;
  for (auto& c : cs) args.Append(c.e);
  bf.SetArguments(args);
  bf.SetRunParallel(false);
  bf.SetNonDestructive(true);
  bf.SetFuzzyValue(1e-5);
  bf.Build();
  if (bf.HasErrors()) { tn_set_error("sketch curves could not be intersected"); return false; }
  NCollection_Map<TopoDS_Shape, TopTools_ShapeMapHasher> seen;
  for (auto& c : cs) {
    const ShapeList& l = bf.Modified(c.e);
    if (l.IsEmpty()) { if (!bf.IsDeleted(c.e) && seen.Add(c.e)) { bb.Add(comp, c.e); bind_once(nm, c.e, names[c.name]); } }
    else for (ShapeList::Iterator it(l); it.More(); it.Next()) { if (seen.Add(it.Value())) bb.Add(comp, it.Value()); bind_once(nm, it.Value(), names[c.name]); }
  }
  return true;
}

// Names the vertices of a profile after the sketch curves that end there: "e3.a" is the start of e3, "e3.b" its end
// (decisions/0019). Where several curves end, the smallest name wins; a crossing that is no curve's end is "e1+e2".
static void name_vertices(const std::vector<Curve>& cs, const char* const* names, const TopoDS_Shape& s, const NameMap& en, NameMap& nm) {
  struct End { gp_Pnt p; std::string n; };
  std::vector<End> ends;
  for (auto& c : cs) {
    BRepAdaptor_Curve a(c.e);
    std::string n = names[c.name];
    ends.push_back({a.Value(a.FirstParameter()), n + ".a"});
    ends.push_back({a.Value(a.LastParameter()), n + ".b"});
  }
  AncMap anc; TopExp::MapShapesAndAncestors(s, TopAbs_VERTEX, TopAbs_EDGE, anc);
  for (int i = 1; i <= anc.Extent(); i++) {
    gp_Pnt p = BRep_Tool::Pnt(TopoDS::Vertex(anc.FindKey(i)));
    std::string best;
    for (auto& e : ends) if (e.p.Distance(p) < 1e-5 && (best.empty() || e.n < best)) best = e.n;
    if (best.empty()) {
      std::set<std::string> on;
      for (ShapeList::Iterator it(anc(i)); it.More(); it.Next()) if (en.IsBound(it.Value())) on.insert(en.Find(it.Value()));
      for (auto& x : on) { if (!best.empty()) best += "+"; best += x; }
    }
    if (!best.empty()) bind_once(nm, anc.FindKey(i), best);
  }
}

static void to2d(const gp_Ax3& f, const gp_Pnt& p, double& x, double& y) {
  gp_Vec v(f.Location(), p);
  x = v * gp_Vec(f.XDirection()); y = v * gp_Vec(f.YDirection());
}

static TopoDS_Face orient_to(const TopoDS_Face& f, const gp_Dir& z) {
  BRepGProp_Face g(f);
  double u1, u2, v1, v2; g.Bounds(u1, u2, v1, v2);
  gp_Pnt p; gp_Vec n; g.Normal((u1 + u2) / 2, (v1 + v2) / 2, p, n);
  return n * gp_Vec(z) < 0 ? TopoDS::Face(f.Reversed()) : f;
}

extern "C" {

TnShape* tn_regions(const double plane[12], const double* buf, int n, const char* const* names, char** info) {
  TN_TRY
  std::vector<Curve> cs;
  if (!read_curves(plane, buf, n, cs)) return nullptr;
  gp_Ax3 f = tn_ax3(plane);
  TnShape* r = new TnShape;
  TopoDS_Compound res;
  BRep_Builder bb;
  bb.MakeCompound(res);
  r->s = res;
  std::string o = "[";
  if (!cs.empty()) {
    TopoDS_Compound edges;
    NameMap nm;
    if (!split_curves(cs, names, edges, nm)) { delete r; return nullptr; }
    TopoDS_Shape wires, faces;
    BOPAlgo_Tools::EdgesToWires(edges, wires, true, 1e-5);
    if (!wires.IsNull()) BOPAlgo_Tools::WiresToFaces(wires, faces, 1e-5);
    struct R { TopoDS_Face f; TopoDS_Face outer; gp_Pnt in; double area; gp_Pnt c; int depth; };
    std::vector<R> rs;
    if (!faces.IsNull()) for (TopExp_Explorer ex(faces, TopAbs_FACE); ex.More(); ex.Next()) {
      R x;
      x.f = orient_to(TopoDS::Face(ex.Current()), f.Direction());
      GProp_GProps g; BRepGProp::SurfaceProperties(x.f, g);
      x.area = g.Mass(); x.c = g.CentreOfMass(); x.depth = 0;
      if (x.area < 1e-8) continue;
      gp_Pnt2d uv;
      occ::handle<IntTools_Context> ctx = new IntTools_Context;
      if (BOPTools_AlgoTools3D::PointInFace(x.f, x.in, uv, ctx) != 0) x.in = x.c;
      TopoDS_Wire ow = BRepTools::OuterWire(x.f);
      BRepBuilderAPI_MakeFace mf(gp_Pln(f), ow, true);
      if (mf.IsDone()) x.outer = mf.Face();
      rs.push_back(x);
    }
    for (size_t i = 0; i < rs.size(); i++) for (size_t j = 0; j < rs.size(); j++) {
      if (i == j || rs[j].outer.IsNull() || rs[j].area < 0) continue;
      BRepClass_FaceClassifier c(rs[j].outer, rs[i].in, 1e-7);
      if (c.State() == TopAbs_IN) {
        BRepClass_FaceClassifier self(rs[j].f, rs[i].in, 1e-7);
        if (self.State() != TopAbs_IN) rs[i].depth++;
      }
    }
    std::stable_sort(rs.begin(), rs.end(), [](const R& a, const R& b) { return a.area > b.area + 1e-7; });
    for (size_t i = 0; i < rs.size(); i++) {
      bb.Add(r->s, rs[i].f);
      double cx, cy, px, py;
      to2d(f, rs[i].c, cx, cy); to2d(f, rs[i].in, px, py);
      if (i) o += ',';
      o += "{\"area\":"; tn_jnum(o, rs[i].area); o += ",\"centroid\":["; tn_jnum(o, cx); o += ','; tn_jnum(o, cy);
      o += "],\"point\":["; tn_jnum(o, px); o += ','; tn_jnum(o, py); o += "],\"depth\":" + std::to_string(rs[i].depth) + ",\"loops\":[";
      TopoDS_Wire ow = BRepTools::OuterWire(rs[i].f);
      bool first = true;
      for (int pass = 0; pass < 2; pass++) for (TopoDS_Iterator w(rs[i].f); w.More(); w.Next()) {
        if (w.Value().ShapeType() != TopAbs_WIRE) continue;
        bool isout = w.Value().IsSame(ow);
        if (isout != (pass == 0)) continue;
        std::set<std::string> ns;
        for (TopExp_Explorer ee(w.Value(), TopAbs_EDGE); ee.More(); ee.Next()) if (nm.IsBound(ee.Current())) ns.insert(nm.Find(ee.Current()));
        if (!first) o += ','; first = false;
        o += '['; bool ff = true;
        for (auto& s : ns) { if (!ff) o += ','; ff = false; tn_jstr(o, s); }
        o += ']';
      }
      o += "]}";
      for (TopExp_Explorer ee(rs[i].f, TopAbs_EDGE); ee.More(); ee.Next()) if (nm.IsBound(ee.Current())) bind_once(r->names, ee.Current(), nm.Find(ee.Current()));
    }
    NameMap vn; name_vertices(cs, names, r->s, nm, vn);
    for (NameMap::Iterator it(vn); it.More(); it.Next()) bind_once(r->names, it.Key(), it.Value());
  }
  o += "]";
  if (info) *info = tn_dup(o);
  return r;
  TN_CATCH(nullptr)
}

TnShape* tn_wires(const double plane[12], const double* buf, int n, const char* const* names) {
  TN_TRY
  std::vector<Curve> cs;
  if (!read_curves(plane, buf, n, cs)) return nullptr;
  if (cs.empty()) TN_FAIL("the sketch has no curves");
  TopoDS_Compound edges;
  NameMap nm;
  if (!split_curves(cs, names, edges, nm)) return nullptr;
  TopoDS_Shape wires;
  BOPAlgo_Tools::EdgesToWires(edges, wires, true, 1e-5);
  if (wires.IsNull()) TN_FAIL("the sketch curves do not form a path");
  TnShape* r = new TnShape;
  r->s = wires; r->names = nm;
  NameMap vn; name_vertices(cs, names, wires, nm, vn);
  for (NameMap::Iterator it(vn); it.More(); it.Next()) bind_once(r->names, it.Key(), it.Value());
  return r;
  TN_CATCH(nullptr)
}

TnShape* tn_sub(const TnShape* t, int kind, int index) {
  TN_TRY
  ShapeMap m;
  TopExp::MapShapes(t->s, (TopAbs_ShapeEnum)kind, m);
  if (index < 0 || index >= m.Extent()) TN_FAIL("sub-shape index out of range");
  TnShape* r = new TnShape;
  r->s = m(index + 1);
  ShapeMap a = alive_of(r->s);
  for (NameMap::Iterator it(t->names); it.More(); it.Next()) if (a.Contains(it.Key())) r->names.Bind(it.Key(), it.Value());
  return r;
  TN_CATCH(nullptr)
}

TnShape* tn_compound(const TnShape* const* l, int n) {
  TN_TRY
  TopoDS_Compound c; BRep_Builder b; b.MakeCompound(c);
  TnShape* r = new TnShape;
  for (int i = 0; i < n; i++) { b.Add(c, l[i]->s); for (NameMap::Iterator it(l[i]->names); it.More(); it.Next()) bind_once(r->names, it.Key(), it.Value()); }
  r->s = c;
  return r;
  TN_CATCH(nullptr)
}

TnShape* tn_face_profile(const TnShape* t, int face, const char* prefix) {
  TN_TRY
  ShapeMap m; TopExp::MapShapes(t->s, TopAbs_FACE, m);
  if (face < 0 || face >= m.Extent()) TN_FAIL("face index out of range");
  NameMap en; tn_edge_names(*t, en);
  TnShape* r = new TnShape;
  TopoDS_Compound c; BRep_Builder b; b.MakeCompound(c); b.Add(c, m(face + 1));
  r->s = c;
  for (TopExp_Explorer ex(m(face + 1), TopAbs_EDGE); ex.More(); ex.Next())
    if (en.IsBound(ex.Current())) bind_once(r->names, ex.Current(), std::string(prefix) + "(" + en.Find(ex.Current()) + ")");
  return r;
  TN_CATCH(nullptr)
}

TnShape* tn_merge_faces(const TnShape* t) {
  TN_TRY
  ShapeMap m; TopExp::MapShapes(t->s, TopAbs_FACE, m);
  if (m.Extent() < 2) return new TnShape(*t);
  TopoDS_Shell sh; BRep_Builder b; b.MakeShell(sh);
  for (int i = 1; i <= m.Extent(); i++) b.Add(sh, m(i));
  TnShape in; in.s = sh; in.names = t->names;
  ShapeUpgrade_UnifySameDomain u(sh, true, true, false);
  u.Build();
  TnShape* r = new TnShape;
  TopoDS_Compound c; b.MakeCompound(c);
  ShapeMap out; TopExp::MapShapes(u.Shape(), TopAbs_FACE, out);
  for (int i = 1; i <= out.Extent(); i++) b.Add(c, out(i));
  r->s = c;
  auto h = u.History();
  carry(in, *h, alive_of(c), r->names);
  return r;
  TN_CATCH(nullptr)
}

TnShape* tn_wire_from_edges(const TnShape* const* shapes, const int* idx, int n) {
  TN_TRY
  ShapeList l;
  for (int i = 0; i < n; i++) {
    ShapeMap m; TopExp::MapShapes(shapes[i]->s, TopAbs_EDGE, m);
    if (idx[i] < 0 || idx[i] >= m.Extent()) TN_FAIL("edge index out of range");
    l.Append(m(idx[i] + 1));
  }
  BRepBuilderAPI_MakeWire mw; mw.Add(l);
  if (!mw.IsDone()) TN_FAIL("the edges do not form one connected path");
  TnShape* r = new TnShape; r->s = mw.Wire();
  return r;
  TN_CATCH(nullptr)
}

int tn_project(const TnShape* t, int kind, int index, const double plane[12], double* out, int cap) {
  TN_TRY
  gp_Ax3 f = tn_ax3(plane);
  ShapeMap m; TopExp::MapShapes(t->s, kind == 2 ? TopAbs_EDGE : TopAbs_VERTEX, m);
  if (index < 0 || index >= m.Extent()) { tn_set_error("element not found"); return 0; }
  if (kind == 3) { to2d(f, BRep_Tool::Pnt(TopoDS::Vertex(m(index + 1))), out[1], out[2]); out[0] = -1; return 3; }
  BRepAdaptor_Curve c(TopoDS::Edge(m(index + 1)));
  double u0 = c.FirstParameter(), u1 = c.LastParameter();
  if (c.GetType() == GeomAbs_Line) {
    out[0] = 0; out[1] = 0;
    to2d(f, c.Value(u0), out[2], out[3]); to2d(f, c.Value(u1), out[4], out[5]);
    return 6;
  }
  if (c.GetType() == GeomAbs_Circle && c.Circle().Axis().Direction().IsParallel(f.Direction(), 1e-6)) {
    double cx, cy, ax, ay, bx, by;
    to2d(f, c.Circle().Location(), cx, cy);
    double r = c.Circle().Radius();
    out[1] = 0; out[2] = cx; out[3] = cy; out[4] = r;
    if (std::fabs(u1 - u0 - 2 * M_PI) < 1e-7) { out[0] = 1; return 5; }
    to2d(f, c.Value(u0), ax, ay); to2d(f, c.Value(u1), bx, by);
    double a0 = std::atan2(ay - cy, ax - cx), a1 = std::atan2(by - cy, bx - cx);
    if (c.Circle().Axis().Direction().Dot(f.Direction()) < 0) std::swap(a0, a1);
    while (a1 <= a0 + 1e-12) a1 += 2 * M_PI;
    out[0] = 2; out[5] = a0; out[6] = a1;
    return 7;
  }
  int np = 24;
  if (4 + 2 * np > cap) np = (cap - 4) / 2;
  bool closed = c.Value(u0).Distance(c.Value(u1)) < 1e-7;
  out[0] = 6; out[1] = 0; out[2] = np; out[3] = closed ? 1 : 0;
  for (int i = 0; i < np; i++) to2d(f, c.Value(u0 + (u1 - u0) * i / (closed ? np : np - 1)), out[4 + 2 * i], out[5 + 2 * i]);
  return 4 + 2 * np;
  TN_CATCH(0)
}

// ---- solids from profiles ------------------------------------------------------------------

static void name_generated(BRepBuilderAPI_MakeShape& mk, const TnShape& profile, const std::string& prefix, const ShapeMap& alive, NameMap& out) {
  for (auto& p : ordered(profile)) {
    const ShapeList& l = mk.Generated(p.first);
    for (ShapeList::Iterator it(l); it.More(); it.Next()) if (it.Value().ShapeType() == TopAbs_FACE && alive.Contains(it.Value())) bind_once(out, it.Value(), prefix + "." + p.second);
  }
}

// Edges swept out by a named profile vertex get the history key "<prefix>.<vertex>", their ends
// "<prefix>.<vertex>@start" (where the profile was) and "@end" (decisions/0019).
static void name_vertex_edges(BRepBuilderAPI_MakeShape& mk, const TnShape& profile, const TopoDS_Shape* only, const std::string& prefix, const ShapeMap& alive, NameMap& out) {
  ShapeMap in;
  if (only) TopExp::MapShapes(*only, TopAbs_VERTEX, in);
  for (auto& p : named_of(profile, TopAbs_VERTEX)) {
    if (only && !in.Contains(p.first)) continue;
    const ShapeList* l = nullptr;
    try { l = &mk.Generated(p.first); } catch (...) { continue; }
    gp_Pnt at = BRep_Tool::Pnt(TopoDS::Vertex(p.first));
    for (ShapeList::Iterator it(*l); it.More(); it.Next()) {
      if (it.Value().ShapeType() != TopAbs_EDGE || !alive.Contains(it.Value()) || BRep_Tool::Degenerated(TopoDS::Edge(it.Value()))) continue;
      std::string n = prefix + "." + p.second;
      bind_once(out, it.Value(), n);
      for (TopExp_Explorer ve(it.Value(), TopAbs_VERTEX); ve.More(); ve.Next())
        bind_once(out, ve.Current(), n + (BRep_Tool::Pnt(TopoDS::Vertex(ve.Current())).Distance(at) < 1e-6 ? "@start" : "@end"));
    }
  }
}

TnShape* tn_prism(const TnShape* t, const double v[3], const char* prefix) {
  TN_TRY
  gp_Vec vec(v[0], v[1], v[2]);
  if (vec.Magnitude() < 1e-7) TN_FAIL("extrude distance is zero");
  BRepPrimAPI_MakePrism mk(t->s, vec, true);
  TnShape* r = new TnShape;
  r->s = mk.Shape();
  ShapeMap al = alive_of(r->s);
  std::string px = prefix;
  for (TopExp_Explorer ex(t->s, TopAbs_FACE); ex.More(); ex.Next()) {
    bind_once(r->names, mk.FirstShape(ex.Current()), px + ".start");
    bind_once(r->names, mk.LastShape(ex.Current()), px + ".end");
  }
  // with Copy=true the generator is copied, so map profile edges to the copied ones by order
  name_generated(mk, *t, px, al, r->names);
  name_vertex_edges(mk, *t, nullptr, px, al, r->names);
  return finish(r, prefix);
  TN_CATCH(nullptr)
}

TnShape* tn_prism_taper(const TnShape* t, const double v[3], double angle, const char* prefix) {
  TnShape* base = tn_prism(t, v, prefix);
  if (!base || std::fabs(angle) < 1e-9) return base;
  TN_TRY
  gp_Vec vec(v[0], v[1], v[2]);
  std::string px = prefix;
  TopoDS_Face start;
  for (TopExp_Explorer ex(base->s, TopAbs_FACE); ex.More(); ex.Next()) if (base->names.IsBound(ex.Current()) && base->names.Find(ex.Current()) == px + ".start") start = TopoDS::Face(ex.Current());
  BRepAdaptor_Surface sa(start);
  BRepOffsetAPI_DraftAngle d(base->s);
  for (auto& p : ordered(*base)) {
    if (p.first.ShapeType() != TopAbs_FACE || p.second == px + ".start" || p.second == px + ".end") continue;
    d.Add(TopoDS::Face(p.first), gp_Dir(vec), angle, sa.Plane());
    if (!d.AddDone()) break;
  }
  bool ok = d.AddDone();
  if (ok) { try { d.Build(); ok = d.IsDone(); } catch (...) { ok = false; } }
  if (ok) {
    TnShape* r = new TnShape; r->s = d.Shape();
    carry(*base, d, alive_of(r->s), r->names);
    delete base;
    return finish(r, prefix);
  }
  // fallback: loft-like tapered prism
  std::vector<TnShape*> parts;
  for (TopExp_Explorer ex(t->s, TopAbs_FACE); ex.More(); ex.Next()) {
    LocOpe_DPrism dp(TopoDS::Face(ex.Current()), vec.Magnitude(), angle);
    if (!dp.IsDone()) { delete base; TN_FAIL("taper angle is too large for this profile"); }
    TnShape* r = new TnShape; r->s = dp.Shape();
    for (auto& p : ordered(*t)) { const ShapeList& l = dp.Shapes(p.first); for (ShapeList::Iterator it(l); it.More(); it.Next()) bind_once(r->names, it.Value(), px + "." + p.second); }
    for (TopExp_Explorer e2(dp.FirstShape(), TopAbs_FACE); e2.More(); e2.Next()) bind_once(r->names, e2.Current(), px + ".start");
    for (TopExp_Explorer e2(dp.LastShape(), TopAbs_FACE); e2.More(); e2.Next()) bind_once(r->names, e2.Current(), px + ".end");
    parts.push_back(finish(r, prefix));
  }
  delete base;
  TnShape* r = parts.size() == 1 ? parts[0] : tn_compound(parts.data(), (int)parts.size());
  return r;
  TN_CATCH(nullptr)
}

TnShape* tn_revolve(const TnShape* t, const double o[3], const double d[3], double angle, const char* prefix) {
  TN_TRY
  gp_Ax1 ax(gp_Pnt(o[0], o[1], o[2]), gp_Dir(d[0], d[1], d[2]));
  bool full = std::fabs(std::fabs(angle) - 2 * M_PI) < 1e-9;
  BRepPrimAPI_MakeRevol mk = full ? BRepPrimAPI_MakeRevol(t->s, ax, true) : BRepPrimAPI_MakeRevol(t->s, ax, angle, true);
  if (!mk.IsDone()) TN_FAIL("revolve failed: the profile must lie on one side of the axis");
  TnShape* r = new TnShape; r->s = mk.Shape();
  std::string px = prefix;
  if (!full) for (TopExp_Explorer ex(t->s, TopAbs_FACE); ex.More(); ex.Next()) {
    bind_once(r->names, mk.FirstShape(ex.Current()), px + ".start");
    bind_once(r->names, mk.LastShape(ex.Current()), px + ".end");
  }
  ShapeMap al = alive_of(r->s);
  name_generated(mk, *t, px, al, r->names);
  name_vertex_edges(mk, *t, nullptr, px, al, r->names);
  TopExp_Explorer so(r->s, TopAbs_SOLID);
  if (so.More()) BRepLib::OrientClosedSolid(const_cast<TopoDS_Solid&>(TopoDS::Solid(so.Current())));
  return finish(r, prefix);
  TN_CATCH(nullptr)
}

TnShape* tn_sweep(const TnShape* t, const TnShape* spine, int mode, const char* prefix) {
  TN_TRY
  TopExp_Explorer sw(spine->s, TopAbs_WIRE);
  if (!sw.More()) TN_FAIL("the sweep path is empty");
  TopoDS_Wire path = TopoDS::Wire(sw.Current());
  std::string px = prefix;
  std::vector<TnShape*> parts;
  auto one = [&](const TopoDS_Wire& w, bool solid, const std::string& p2) -> TnShape* {
    BRepOffsetAPI_MakePipeShell mk(path);
    if (mode == 1) mk.SetMode(true);
    else if (mode == 2) mk.SetDiscreteMode();
    else mk.SetMode(false);
    mk.SetTransitionMode(BRepBuilderAPI_RightCorner);
    mk.Add(w, false, false);
    if (!mk.IsReady()) return nullptr;
    mk.Build();
    if (!mk.IsDone()) return nullptr;
    if (solid && !mk.MakeSolid()) return nullptr;
    TnShape* r = new TnShape; r->s = mk.Shape();
    ShapeMap al = alive_of(r->s);
    for (TopExp_Explorer ee(w, TopAbs_EDGE); ee.More(); ee.Next()) if (t->names.IsBound(ee.Current())) {
      const ShapeList& l = mk.Generated(ee.Current());
      for (ShapeList::Iterator it(l); it.More(); it.Next()) for (TopExp_Explorer fe(it.Value(), TopAbs_FACE); fe.More(); fe.Next()) if (al.Contains(fe.Current())) bind_once(r->names, fe.Current(), p2 + "." + t->names.Find(ee.Current()));
    }
    name_vertex_edges(mk, *t, &w, p2, al, r->names);
    for (TopExp_Explorer fe(mk.FirstShape(), TopAbs_FACE); fe.More(); fe.Next()) bind_once(r->names, fe.Current(), p2 + ".start");
    for (TopExp_Explorer fe(mk.LastShape(), TopAbs_FACE); fe.More(); fe.Next()) bind_once(r->names, fe.Current(), p2 + ".end");
    if (volume(r->s) < 0) r->s.Reverse();
    return finish(r, prefix);
  };
  for (TopExp_Explorer ex(t->s, TopAbs_FACE); ex.More(); ex.Next()) {
    TopoDS_Face f = TopoDS::Face(ex.Current());
    TopoDS_Wire ow = BRepTools::OuterWire(f);
    TnShape* body = one(ow, true, px);
    if (!body) TN_FAIL("sweep failed: check that the path starts at the profile and has no bends tighter than the profile");
    for (TopoDS_Iterator w(f); w.More(); w.Next()) {
      if (w.Value().ShapeType() != TopAbs_WIRE || w.Value().IsSame(ow)) continue;
      TnShape* hole = one(TopoDS::Wire(w.Value()), true, px);
      if (!hole) { delete body; TN_FAIL("sweep of an inner loop failed"); }
      const TnShape* a = body; const TnShape* b = hole;
      TnShape* c = tn_boolean(1, &a, 1, &b, 1, 0, 0);
      delete body; delete hole;
      if (!c) return nullptr;
      body = c;
    }
    parts.push_back(body);
  }
  if (parts.empty()) TN_FAIL("the profile has no closed region");
  if (parts.size() == 1) return parts[0];
  TnShape* r = tn_compound(parts.data(), (int)parts.size());
  for (auto p : parts) delete p;
  return r;
  TN_CATCH(nullptr)
}

TnShape* tn_loft(const TnShape* const* sec, int n, int ruled, int closed, const char* prefix) {
  TN_TRY
  if (n < 2) TN_FAIL("loft needs at least two sections");
  std::string px = prefix;
  std::vector<std::vector<TopoDS_Wire>> ws(n);
  size_t inner = 1000;
  for (int i = 0; i < n; i++) {
    if (sec[i]->s.ShapeType() == TopAbs_VERTEX) { continue; }
    TopExp_Explorer ex(sec[i]->s, TopAbs_FACE);
    if (!ex.More()) TN_FAIL("loft section has no closed region");
    TopoDS_Face f = TopoDS::Face(ex.Current());
    TopoDS_Wire ow = BRepTools::OuterWire(f);
    ws[i].push_back(ow);
    for (TopoDS_Iterator w(f); w.More(); w.Next()) if (w.Value().ShapeType() == TopAbs_WIRE && !w.Value().IsSame(ow)) ws[i].push_back(TopoDS::Wire(w.Value()));
    inner = std::min(inner, ws[i].size() - 1);
  }
  auto one = [&](size_t k) -> TnShape* {
    BRepOffsetAPI_ThruSections mk(true, ruled != 0, 1e-6);
    mk.CheckCompatibility(true);
    for (int i = 0; i < n; i++) {
      if (sec[i]->s.ShapeType() == TopAbs_VERTEX) mk.AddVertex(TopoDS::Vertex(sec[i]->s));
      else mk.AddWire(ws[i][k]);
    }
    if (closed && !ws[0].empty()) mk.AddWire(ws[0][k]);
    mk.Build();
    if (!mk.IsDone()) return nullptr;
    TnShape* r = new TnShape; r->s = mk.Shape();
    ShapeMap al = alive_of(r->s);
    if (!ws[0].empty()) for (TopExp_Explorer ee(ws[0][k], TopAbs_EDGE); ee.More(); ee.Next()) {
      TopoDS_Shape g;
      try { g = mk.GeneratedFace(ee.Current()); } catch (...) {}
      if (!g.IsNull() && sec[0]->names.IsBound(ee.Current()) && al.Contains(g)) bind_once(r->names, g, px + "." + sec[0]->names.Find(ee.Current()));
    }
    if (!mk.FirstShape().IsNull()) for (TopExp_Explorer fe(mk.FirstShape(), TopAbs_FACE); fe.More(); fe.Next()) bind_once(r->names, fe.Current(), px + ".start");
    if (!mk.LastShape().IsNull()) for (TopExp_Explorer fe(mk.LastShape(), TopAbs_FACE); fe.More(); fe.Next()) bind_once(r->names, fe.Current(), px + ".end");
    if (volume(r->s) < 0) r->s.Reverse();
    return finish(r, prefix);
  };
  TnShape* body = one(0);
  if (!body) TN_FAIL("loft failed: sections are incompatible or cross each other");
  if (inner == 1000) inner = 0;
  for (size_t k = 1; k <= inner; k++) {
    TnShape* h = one(k);
    if (!h) continue;
    const TnShape* a = body; const TnShape* b = h;
    TnShape* c = tn_boolean(1, &a, 1, &b, 1, 0, 0);
    delete h;
    if (c) { delete body; body = c; }
  }
  return body;
  TN_CATCH(nullptr)
}

TnShape* tn_helix(const double fr[12], double radius, double pitch, double turns, double taper, int left) {
  TN_TRY
  gp_Ax3 f = tn_ax3(fr);
  occ::handle<Geom_Surface> surf;
  double h = pitch * turns;
  if (std::fabs(taper) < 1e-9) surf = new Geom_CylindricalSurface(f, radius);
  else surf = new Geom_ConicalSurface(f, taper, radius);
  double vlen = std::fabs(taper) < 1e-9 ? h : h / std::cos(taper);
  double ang = 2 * M_PI * turns * (left ? -1 : 1);
  gp_Vec2d dv(ang, vlen);
  occ::handle<Geom2d_Line> ln = new Geom2d_Line(gp_Pnt2d(0, 0), gp_Dir2d(dv));
  TopoDS_Edge e = BRepBuilderAPI_MakeEdge(ln, surf, 0.0, dv.Magnitude());
  BRepLib::BuildCurves3d(e);
  BRepLib::BuildCurve3d(e, 1e-5, GeomAbs_C1, 14, 400);
  TnShape* r = new TnShape; r->s = BRepBuilderAPI_MakeWire(e).Wire();
  return r;
  TN_CATCH(nullptr)
}

// ---- primitives ----------------------------------------------------------------------------
static TnShape* name_by_direction(TnShape* r, const gp_Ax3& f, const char* prefix, bool round) {
  std::string px = prefix;
  for (TopExp_Explorer ex(r->s, TopAbs_FACE); ex.More(); ex.Next()) {
    TopoDS_Face fc = TopoDS::Face(ex.Current());
    BRepAdaptor_Surface s(fc);
    if (s.GetType() != GeomAbs_Plane) { bind_once(r->names, fc, px + ".side"); continue; }
    BRepGProp_Face g(fc); double a, b, c, d; g.Bounds(a, b, c, d); gp_Pnt p; gp_Vec n; g.Normal((a + b) / 2, (c + d) / 2, p, n);
    double x = n * gp_Vec(f.XDirection()), y = n * gp_Vec(f.YDirection()), z = n * gp_Vec(f.Direction());
    const char* nm = "side";
    if (z > 0.9) nm = "top"; else if (z < -0.9) nm = "bottom";
    else if (!round) nm = x > 0.9 ? "right" : x < -0.9 ? "left" : y > 0.9 ? "back" : "front";
    bind_once(r->names, fc, px + "." + nm);
  }
  return finish(r, prefix);
}
TnShape* tn_box(const double fr[12], double x, double y, double z, const char* prefix) {
  TN_TRY
  gp_Ax3 f = tn_ax3(fr);
  TnShape* r = new TnShape; r->s = BRepPrimAPI_MakeBox(f.Ax2(), x, y, z).Solid();
  return name_by_direction(r, f, prefix, false);
  TN_CATCH(nullptr)
}
TnShape* tn_cylinder(const double fr[12], double r1, double r2, double h, const char* prefix) {
  TN_TRY
  gp_Ax3 f = tn_ax3(fr);
  TnShape* r = new TnShape;
  if (std::fabs(r1 - r2) < 1e-9) r->s = BRepPrimAPI_MakeCylinder(f.Ax2(), r1, h).Solid();
  else r->s = BRepPrimAPI_MakeCone(f.Ax2(), r1, r2, h).Solid();
  return name_by_direction(r, f, prefix, true);
  TN_CATCH(nullptr)
}
TnShape* tn_sphere(const double fr[12], double rad, const char* prefix) {
  TN_TRY
  TnShape* r = new TnShape; r->s = BRepPrimAPI_MakeSphere(tn_ax3(fr).Ax2(), rad).Solid();
  return name_by_direction(r, tn_ax3(fr), prefix, true);
  TN_CATCH(nullptr)
}
TnShape* tn_torus(const double fr[12], double r1, double r2, const char* prefix) {
  TN_TRY
  TnShape* r = new TnShape; r->s = BRepPrimAPI_MakeTorus(tn_ax3(fr).Ax2(), r1, r2).Solid();
  return name_by_direction(r, tn_ax3(fr), prefix, true);
  TN_CATCH(nullptr)
}

// ---- booleans ------------------------------------------------------------------------------
TnShape* tn_boolean(int op, const TnShape* const* a, int na, const TnShape* const* t, int nt, int uni, double fuzzy) {
  TN_TRY
  ShapeList la, lt;
  for (int i = 0; i < na; i++) la.Append(a[i]->s);
  for (int i = 0; i < nt; i++) lt.Append(t[i]->s);
  std::unique_ptr<BRepAlgoAPI_BooleanOperation> mk;
  if (op == 0) mk.reset(new BRepAlgoAPI_Fuse); else if (op == 1) mk.reset(new BRepAlgoAPI_Cut); else mk.reset(new BRepAlgoAPI_Common);
  mk->SetArguments(la); mk->SetTools(lt);
  mk->SetRunParallel(true); mk->SetNonDestructive(true); mk->SetUseOBB(true);
  if (fuzzy > 0) mk->SetFuzzyValue(fuzzy);
  mk->Build();
  if (!mk->IsDone() || mk->HasErrors()) TN_FAIL(op == 0 ? "join failed" : op == 1 ? "cut failed" : "intersect failed");
  TnShape* r = new TnShape; r->s = mk->Shape();
  ShapeMap al = alive_of(r->s);
  for (int i = 0; i < na; i++) carry(*a[i], *mk, al, r->names);
  for (int i = 0; i < nt; i++) carry(*t[i], *mk, al, r->names);
  if (uni) r = unify(r, true);
  return r;
  TN_CATCH(nullptr)
}

TnShape* tn_split(const TnShape* s, const TnShape* const* t, int nt, const char* prefix) {
  TN_TRY
  ShapeList la, lt;
  la.Append(s->s);
  for (int i = 0; i < nt; i++) lt.Append(t[i]->s);
  BRepAlgoAPI_Splitter mk;
  mk.SetArguments(la); mk.SetTools(lt); mk.SetRunParallel(true); mk.SetNonDestructive(true);
  mk.Build();
  if (!mk.IsDone() || mk.HasErrors()) TN_FAIL("split failed");
  TnShape* r = new TnShape; r->s = mk.Shape();
  ShapeMap al = alive_of(r->s);
  carry(*s, mk, al, r->names);
  for (int i = 0; i < nt; i++) for (TopExp_Explorer ex(t[i]->s, TopAbs_FACE); ex.More(); ex.Next()) {
    const ShapeList& l = mk.Modified(ex.Current());
    for (ShapeList::Iterator it(l); it.More(); it.Next()) if (al.Contains(it.Value())) bind_once(r->names, it.Value(), std::string(prefix) + ".cut");
  }
  return finish(r, prefix);
  TN_CATCH(nullptr)
}

TnShape* tn_plane_face(const double pl[12], double h) {
  TN_TRY
  TnShape* r = new TnShape; r->s = BRepBuilderAPI_MakeFace(gp_Pln(tn_ax3(pl)), -h, h, -h, h).Face();
  return r;
  TN_CATCH(nullptr)
}
TnShape* tn_surface_extended(const TnShape* t, int face, double grow) {
  TN_TRY
  ShapeMap m; TopExp::MapShapes(t->s, TopAbs_FACE, m);
  if (face < 0 || face >= m.Extent()) TN_FAIL("face index out of range");
  TopoDS_Face f = TopoDS::Face(m(face + 1));
  BRepAdaptor_Surface a(f);
  TnShape* r = new TnShape;
  if (a.GetType() == GeomAbs_Plane) r->s = BRepBuilderAPI_MakeFace(a.Plane(), -grow, grow, -grow, grow).Face();
  else if (a.GetType() == GeomAbs_Cylinder) r->s = BRepBuilderAPI_MakeFace(a.Cylinder(), 0, 2 * M_PI, -grow, grow).Face();
  else r->s = f;
  return r;
  TN_CATCH(nullptr)
}

// ---- dress-up ------------------------------------------------------------------------------
static void name_blend(BRepBuilderAPI_MakeShape& mk, const TnShape& in, TnShape& out, const std::string& px, const char* tag) {
  ShapeMap al = alive_of(out.s);
  carry(in, mk, al, out.names);
  NameMap en; tn_edge_names(in, en);
  ShapeMap edges; TopExp::MapShapes(in.s, TopAbs_EDGE, edges);
  for (int i = 1; i <= edges.Extent(); i++) {
    const ShapeList& l = mk.Generated(edges(i));
    for (ShapeList::Iterator it(l); it.More(); it.Next()) if (it.Value().ShapeType() == TopAbs_FACE && al.Contains(it.Value()) && en.IsBound(edges(i))) bind_once(out.names, it.Value(), px + "." + tag + "(" + en.Find(edges(i)) + ")");
  }
}

TnShape* tn_fillet(const TnShape* t, const int* ei, const double* r1, const double* r2, int n, const char* prefix) {
  TN_TRY
  ShapeMap m; TopExp::MapShapes(t->s, TopAbs_EDGE, m);
  BRepFilletAPI_MakeFillet mk(t->s);
  for (int i = 0; i < n; i++) {
    if (ei[i] < 0 || ei[i] >= m.Extent()) TN_FAIL("edge index out of range");
    const TopoDS_Edge& e = TopoDS::Edge(m(ei[i] + 1));
    if (mk.Contour(e) > 0) continue; // already reached through tangent propagation
    if (std::fabs(r1[i] - r2[i]) < 1e-12) mk.Add(r1[i], e); else mk.Add(r1[i], r2[i], e);
  }
  if (mk.NbContours() == 0) TN_FAIL("no edge can be filleted");
  mk.Build();
  if (!mk.IsDone()) {
    std::string msg = "fillet failed: radius is too large for the neighbouring faces or the edges meet in a way the kernel cannot blend";
    if (mk.NbFaultyContours() > 0) msg += " (" + std::to_string(mk.NbFaultyContours()) + " of " + std::to_string(mk.NbContours()) + " edge chains failed)";
    TN_FAIL(msg);
  }
  TnShape* r = new TnShape; r->s = mk.Shape();
  name_blend(mk, *t, *r, prefix, "r");
  return finish(r, prefix);
  TN_CATCH(nullptr)
}

// A chamfer that runs over a hole of one of its faces: MakeChamfer cannot trim the hole, so the wedge is built as a prism
// and joined (inner corner) or cut away (outer corner). Only for straight edges between flat faces, where the chamfer
// stays inside the outer outline of both and a hole is what stands in the way. Null when the case is anything else.
static TnShape* chamfer_over_holes(const TnShape& in, const int* ei, int n, double d1, double d2, const std::string& px) {
  ShapeMap m; TopExp::MapShapes(in.s, TopAbs_EDGE, m);
  AncMap anc; TopExp::MapShapesAndAncestors(in.s, TopAbs_EDGE, TopAbs_FACE, anc);
  NameMap en; tn_edge_names(in, en);
  struct Wedge { TopoDS_Shape s; TopoDS_Face slant; std::vector<TopoDS_Face> slants; bool add; std::string name; std::vector<TopoDS_Face> gaps[2]; };
  std::vector<Wedge> wedges;
  bool holed = false;
  for (int i = 0; i < n; i++) {
    const TopoDS_Edge& e = TopoDS::Edge(m(ei[i] + 1));
    BRepAdaptor_Curve c(e);
    const ShapeList& fl = anc.FindFromKey(e);
    if (c.GetType() != GeomAbs_Line || fl.Extent() != 2) return nullptr;
    gp_Pnt a = c.Value(c.FirstParameter()), b = c.Value(c.LastParameter()), mid((a.XYZ() + b.XYZ()) / 2);
    gp_Vec t(a, b);
    TopoDS_Face f[2] = { TopoDS::Face(fl.First()), TopoDS::Face(fl.Last()) };
    gp_Vec nrm[2], u[2];
    std::vector<TopoDS_Face> gaps[2];
    double reach[2] = {0, 0};
    double d[2] = { d1, d2 > 0 ? d2 : d1 };
    for (int k = 0; k < 2; k++) {
      BRepAdaptor_Surface sf(f[k]);
      if (sf.GetType() != GeomAbs_Plane) return nullptr;
      gp_Pln pl = sf.Plane();
      nrm[k] = gp_Vec(pl.XAxis().Direction().Crossed(pl.YAxis().Direction()));
      if (f[k].Orientation() == TopAbs_REVERSED) nrm[k].Reverse();
      u[k] = nrm[k].Crossed(t).Normalized();
      BRepClass_FaceClassifier in_face(f[k], mid.Translated(u[k] * 1e-4), 1e-7);
      if (in_face.State() != TopAbs_IN) u[k].Reverse();
      TopoDS_Wire outer = BRepTools::OuterWire(f[k]);
      double room = 0;
      for (TopExp_Explorer w(f[k], TopAbs_WIRE); w.More(); w.Next())
        for (TopExp_Explorer x(w.Current(), TopAbs_EDGE); x.More(); x.Next()) {
          BRepAdaptor_Curve q(TopoDS::Edge(x.Current()));
          for (int j = 0; j <= 32; j++) {
            double h = gp_Vec(a, q.Value(q.FirstParameter() + (q.LastParameter() - q.FirstParameter()) * j / 32)).Dot(u[k]);
            if (w.Current().IsSame(outer)) room = std::max(room, h);
          }
        }
      reach[k] = room;
      if (room < 1e-7) return nullptr;
      // what is missing from the strip the chamfer covers on this face: a hole inside it, or one that breaks through its edge
      BRepBuilderAPI_MakePolygon sw(a, b, b.Translated(u[k] * d[k]), a.Translated(u[k] * d[k]), true);
      TopoDS_Face strip = BRepBuilderAPI_MakeFace(sw.Wire(), true).Face();
      ShapeList sa, st; sa.Append(strip); st.Append(f[k]);
      BRepAlgoAPI_Cut gap; gap.SetArguments(sa); gap.SetTools(st); gap.SetNonDestructive(true); gap.Build();
      if (!gap.IsDone() || gap.HasErrors()) return nullptr;
      for (TopExp_Explorer x(gap.Shape(), TopAbs_FACE); x.More(); x.Next()) {
        GProp_GProps g; BRepGProp::SurfaceProperties(x.Current(), g);
        if (g.Mass() > 1e-6) { gaps[k].push_back(TopoDS::Face(x.Current())); holed = true; }
      }
    }
    gp_Pnt p1 = a.Translated(u[0] * d[0]), p2 = a.Translated(u[1] * d[1]);
    BRepBuilderAPI_MakePolygon tri(a, p1, p2, true);
    BRepPrimAPI_MakePrism prism(BRepBuilderAPI_MakeFace(tri.Wire(), true).Face(), t);
    Wedge w;
    w.s = prism.Shape();
    w.add = u[1].Dot(nrm[0]) > 0;
    // material added in a corner is trimmed to the outline of the faces (beyond it there is nothing to rest on); a cut must fit
    if (!w.add && (reach[0] < d[0] - 1e-7 || reach[1] < d[1] - 1e-7)) return nullptr;
    w.name = en.IsBound(e) ? en.Find(e) : "?";
    // the sloping face is the one whose normal is square to neither leg
    for (TopExp_Explorer x(w.s, TopAbs_FACE); x.More(); x.Next()) {
      BRepAdaptor_Surface sf(TopoDS::Face(x.Current()));
      gp_Vec v(sf.Plane().Axis().Direction());
      if (std::fabs(v.Dot(t.Normalized())) < 1e-6 && std::fabs(v.Dot(u[0])) > 1e-6 && std::fabs(v.Dot(u[1])) > 1e-6) w.slant = TopoDS::Face(x.Current());
    }
    if (w.slant.IsNull()) return nullptr;
    // material added in a corner must not close a hole that opens there: the hole goes on through it, as in Fusion
    w.slants.push_back(w.slant);
    if (w.add) {
      ShapeList holes;
      for (int k = 0; k < 2; k++)
        for (const TopoDS_Face& g : gaps[k]) holes.Append(BRepPrimAPI_MakePrism(g, nrm[k].Normalized() * (d[0] + d[1] + 1.0)).Shape());
      if (!holes.IsEmpty()) {
        ShapeList la; la.Append(w.s);
        BRepAlgoAPI_Cut cut; cut.SetArguments(la); cut.SetTools(holes); cut.SetNonDestructive(true); cut.Build();
        if (!cut.IsDone() || cut.HasErrors()) return nullptr;
        w.s = cut.Shape();
        w.slants.clear();
        const ShapeList& ml = cut.Modified(w.slant);
        for (ShapeList::Iterator it(ml); it.More(); it.Next()) w.slants.push_back(TopoDS::Face(it.Value()));
        if (ml.IsEmpty()) w.slants.push_back(w.slant);
      }
    }
    wedges.push_back(w);
  }
  if (!holed) return nullptr;
  std::unique_ptr<TnShape> r(new TnShape(in));
  for (bool add : { true, false }) {
    ShapeList la, lt;
    la.Append(r->s);
    for (auto& w : wedges) if (w.add == add) lt.Append(w.s);
    if (lt.IsEmpty()) continue;
    std::unique_ptr<BRepAlgoAPI_BooleanOperation> mk;
    if (add) mk.reset(new BRepAlgoAPI_Fuse); else mk.reset(new BRepAlgoAPI_Cut);
    mk->SetArguments(la); mk->SetTools(lt); mk->SetNonDestructive(true);
    mk->Build();
    if (!mk->IsDone() || mk->HasErrors()) return nullptr;
    std::unique_ptr<TnShape> next(new TnShape);
    next->s = mk->Shape();
    ShapeMap al = alive_of(next->s);
    carry(*r, *mk, al, next->names);
    for (auto& w : wedges) {
      if (w.add != add) continue;
      for (const TopoDS_Face& sl : w.slants) {
        const ShapeList& l = mk->Modified(sl);
        if (l.IsEmpty() && al.Contains(sl)) bind_once(next->names, sl, px + ".c(" + w.name + ")");
        for (ShapeList::Iterator it(l); it.More(); it.Next()) if (al.Contains(it.Value())) bind_once(next->names, it.Value(), px + ".c(" + w.name + ")");
      }
    }
    r = std::move(next);
  }
  return unify(r.release(), true);
}

TnShape* tn_chamfer(const TnShape* t, const int* ei, int n, double d1, double d2, double angle, const char* prefix) {
  TN_TRY
  ShapeMap m; TopExp::MapShapes(t->s, TopAbs_EDGE, m);
  AncMap anc; TopExp::MapShapesAndAncestors(t->s, TopAbs_EDGE, TopAbs_FACE, anc);
  BRepFilletAPI_MakeChamfer mk(t->s);
  for (int i = 0; i < n; i++) {
    if (ei[i] < 0 || ei[i] >= m.Extent()) TN_FAIL("edge index out of range");
    const TopoDS_Edge& e = TopoDS::Edge(m(ei[i] + 1));
    if (mk.Contour(e) > 0) continue;
    const TopoDS_Face& f = TopoDS::Face(anc.FindFromKey(e).First());
    if (angle > 0) mk.AddDA(d1, angle, e, f);
    else if (d2 > 0 && std::fabs(d1 - d2) > 1e-12) mk.Add(d1, d2, e, f);
    else mk.Add(d1, e);
  }
  try { mk.Build(); } catch (const Standard_Failure&) {}
  if (!mk.IsDone()) {
    if (angle <= 0)
      if (TnShape* w = chamfer_over_holes(*t, ei, n, d1, d2, prefix)) return finish(w, prefix);
    if (angle > 0) TN_FAIL("chamfer failed: this distance and angle do not fit the neighbouring faces; try a different angle or a smaller distance");
    TN_FAIL("chamfer failed: the distance is too large for the neighbouring faces");
  }
  TnShape* r = new TnShape; r->s = mk.Shape();
  name_blend(mk, *t, *r, prefix, "c");
  return finish(r, prefix);
  TN_CATCH(nullptr)
}

TnShape* tn_shell(const TnShape* t, const int* fi, int n, double th, const char* prefix) {
  TN_TRY
  ShapeMap m; TopExp::MapShapes(t->s, TopAbs_FACE, m);
  ShapeList open;
  for (int i = 0; i < n; i++) { if (fi[i] < 0 || fi[i] >= m.Extent()) TN_FAIL("face index out of range"); open.Append(m(fi[i] + 1)); }
  std::string px = prefix;
  TopoDS_Shape solid = t->s;
  if (solid.ShapeType() == TopAbs_COMPOUND) { TopExp_Explorer ex(solid, TopAbs_SOLID); if (ex.More()) solid = ex.Current(); }
  if (n == 0) {
    BRepOffsetAPI_MakeOffsetShape off;
    off.PerformByJoin(solid, -th, 1e-4, BRepOffset_Skin, false, false, GeomAbs_Intersection);
    if (!off.IsDone()) TN_FAIL("shell failed: thickness is too large");
    TnShape in; in.s = off.Shape();
    for (auto& p : ordered(*t)) { const ShapeList& l = off.Generated(p.first); for (ShapeList::Iterator it(l); it.More(); it.Next()) bind_once(in.names, it.Value(), px + ".in(" + p.second + ")"); }
    TopoDS_Shape is = in.s;
    if (is.ShapeType() == TopAbs_SHELL) in.s = BRepBuilderAPI_MakeSolid(TopoDS::Shell(is)).Solid();
    const TnShape* a = t; const TnShape* b = &in;
    TnShape* r = tn_boolean(th > 0 ? 1 : 1, th > 0 ? &a : &b, 1, th > 0 ? &b : &a, 1, 0, 0);
    return r ? finish(r, prefix) : nullptr;
  }
  auto build = [&](GeomAbs_JoinType j) -> TnShape* {
    BRepOffsetAPI_MakeThickSolid mk;
    mk.MakeThickSolidByJoin(solid, open, -th, 1e-4, BRepOffset_Skin, false, false, j);
    if (!mk.IsDone()) return nullptr;
    TnShape* r = new TnShape; r->s = mk.Shape();
    if (!TopExp_Explorer(r->s, TopAbs_SOLID).More()) { delete r; return nullptr; }
    ShapeMap al = alive_of(r->s);
    carry(*t, mk, al, r->names);
    for (auto& p : ordered(*t)) { const ShapeList& l = mk.Generated(p.first); for (ShapeList::Iterator it(l); it.More(); it.Next()) if (al.Contains(it.Value()) && it.Value().ShapeType() == TopAbs_FACE) bind_once(r->names, it.Value(), px + ".in(" + p.second + ")"); }
    if (volume(r->s) < 0) r->s.Reverse();
    return finish(r, prefix);
  };
  TnShape* r = nullptr;
  try { r = build(GeomAbs_Intersection); } catch (...) {}
  if (!r || !BRepCheck_Analyzer(r->s).IsValid()) { TnShape* r2 = nullptr; try { r2 = build(GeomAbs_Arc); } catch (...) {} if (r2) { delete r; r = r2; } }
  if (!r) TN_FAIL("shell failed: thickness is larger than a fillet radius or the part is too thin");
  return r;
  TN_CATCH(nullptr)
}

TnShape* tn_draft(const TnShape* t, const int* fi, int n, const double o[3], const double d[3], double angle) {
  TN_TRY
  ShapeMap m; TopExp::MapShapes(t->s, TopAbs_FACE, m);
  gp_Dir dir(d[0], d[1], d[2]);
  gp_Pln pl(gp_Pnt(o[0], o[1], o[2]), dir);
  BRepOffsetAPI_DraftAngle mk(t->s);
  for (int i = 0; i < n; i++) {
    if (fi[i] < 0 || fi[i] >= m.Extent()) TN_FAIL("face index out of range");
    mk.Add(TopoDS::Face(m(fi[i] + 1)), dir, angle, pl);
    if (!mk.AddDone()) TN_FAIL("draft cannot be applied to one of the faces (only planes, cylinders and cones)");
  }
  mk.Build();
  if (!mk.IsDone()) TN_FAIL("draft failed: the angle is too large");
  TnShape* r = new TnShape; r->s = mk.Shape();
  carry(*t, mk, alive_of(r->s), r->names);
  return finish(r, "draft");
  TN_CATCH(nullptr)
}

TnShape* tn_thicken(const TnShape* t, const int* fi, int n, double th, int both, const char* prefix) {
  TN_TRY
  ShapeMap m; TopExp::MapShapes(t->s, TopAbs_FACE, m);
  std::string px = prefix;
  auto side = [&](double d) -> TnShape* {
    TopoDS_Shell sh; BRep_Builder b; b.MakeShell(sh);
    for (int i = 0; i < n; i++) b.Add(sh, m(fi[i] + 1));
    BRepOffset_MakeOffset mk;
    mk.Initialize(sh, d, 1e-4, BRepOffset_Skin, false, false, GeomAbs_Intersection, true);
    mk.MakeOffsetShape();
    if (!mk.IsDone()) return nullptr;
    TnShape* r = new TnShape; r->s = mk.Shape();
    if (volume(r->s) < 0) r->s.Reverse();
    for (int i = 0; i < n; i++) if (t->names.IsBound(m(fi[i] + 1))) {
      const std::string& nm = t->names.Find(m(fi[i] + 1));
      const ShapeList& l = mk.Generated(m(fi[i] + 1));
      for (ShapeList::Iterator it(l); it.More(); it.Next()) if (it.Value().ShapeType() == TopAbs_FACE) bind_once(r->names, it.Value(), px + ".out(" + nm + ")");
    }
    return finish(r, prefix);
  };
  TnShape* a = side(both ? th / 2 : th);
  if (!a) TN_FAIL("thicken failed");
  if (!both) return a;
  TnShape* b = side(-th / 2);
  if (!b) { delete a; TN_FAIL("thicken failed on the second side"); }
  const TnShape* pa = a; const TnShape* pb = b;
  TnShape* r = tn_boolean(0, &pa, 1, &pb, 1, 1, 0);
  delete a; delete b;
  return r ? finish(r, prefix) : nullptr;
  TN_CATCH(nullptr)
}

TnShape* tn_offset_faces(const TnShape* t, const int* fi, int n, double d, const char* prefix) {
  TN_TRY
  ShapeMap m; TopExp::MapShapes(t->s, TopAbs_FACE, m);
  std::string px = prefix;
  NameMap en; tn_edge_names(*t, en);
  std::vector<TnShape*> add, cut;
  for (int i = 0; i < n; i++) {
    if (fi[i] < 0 || fi[i] >= m.Extent()) TN_FAIL("face index out of range");
    TopoDS_Face f = TopoDS::Face(m(fi[i] + 1));
    BRepAdaptor_Surface s(f);
    std::string fname = t->names.IsBound(f) ? t->names.Find(f) : px;
    BRepGProp_Face g(f); double a, b, c, e; g.Bounds(a, b, c, e);
    gp_Pnt p; gp_Vec nv; g.Normal((a + b) / 2, (c + e) / 2, p, nv); nv.Normalize();
    if (s.GetType() == GeomAbs_Plane) {
      BRepPrimAPI_MakePrism mk(f, nv * d, true);
      TnShape* r = new TnShape; r->s = mk.Shape();
      bind_once(r->names, mk.LastShape(), fname);
      for (TopExp_Explorer ex(f, TopAbs_EDGE); ex.More(); ex.Next()) { const ShapeList& l = mk.Generated(ex.Current()); for (ShapeList::Iterator it(l); it.More(); it.Next()) bind_once(r->names, it.Value(), px + ".s(" + (en.IsBound(ex.Current()) ? en.Find(ex.Current()) : "?") + ")"); }
      (d > 0 ? add : cut).push_back(finish(r, prefix));
    } else if (s.GetType() == GeomAbs_Cylinder) {
      gp_Ax3 ax = s.Cylinder().Position();
      double r0 = s.Cylinder().Radius(), v0 = std::min(c, e), v1 = std::max(c, e);
      if (b - a < 2 * M_PI - 1e-6) TN_FAIL("only complete cylindrical faces can be offset; edit the sketch or the fillet radius instead");
      gp_Vec rad(ax.Location(), p); rad -= gp_Vec(ax.Direction()) * (rad * gp_Vec(ax.Direction()));
      bool hole = rad * nv < 0;
      double r1 = hole ? r0 - d : r0 + d;
      if (r1 < 1e-6) TN_FAIL("offset is larger than the radius");
      gp_Ax2 base(ax.Location().Translated(gp_Vec(ax.Direction()) * v0), ax.Direction(), ax.XDirection());
      double rin = std::min(r0, r1), rout = std::max(r0, r1);
      TopoDS_Shape outer = BRepPrimAPI_MakeCylinder(base, rout, v1 - v0).Solid();
      TnShape* r = new TnShape;
      if (hole && r1 > r0) r->s = outer; // a bigger hole is cut as a plain cylinder
      else r->s = BRepAlgoAPI_Cut(outer, BRepPrimAPI_MakeCylinder(base, rin, v1 - v0).Solid()).Shape();
      for (TopExp_Explorer ex(r->s, TopAbs_FACE); ex.More(); ex.Next()) { BRepAdaptor_Surface q(TopoDS::Face(ex.Current())); if (q.GetType() == GeomAbs_Cylinder && std::fabs(q.Cylinder().Radius() - r1) < 1e-9) bind_once(r->names, ex.Current(), fname); }
      ((hole ? r1 < r0 : r1 > r0) ? add : cut).push_back(finish(r, prefix));
    } else TN_FAIL("offset supports planar and complete cylindrical faces");
  }
  TnShape* cur = new TnShape(*t);
  for (int pass = 0; pass < 2; pass++) {
    auto& v = pass ? cut : add;
    if (v.empty()) continue;
    // the moved face replaces the old one, so the old name must not win
    TnShape base(*cur);
    for (int i = 0; i < n; i++) if (base.names.IsBound(m(fi[i] + 1))) base.names.ChangeFind(m(fi[i] + 1)) = px + ".old";
    const TnShape* a = &base;
    TnShape* r = tn_boolean(pass ? 1 : 0, &a, 1, v.data(), (int)v.size(), 1, 0);
    for (auto p : v) delete p;
    delete cur;
    if (!r) return nullptr;
    cur = r;
  }
  return finish(cur, prefix);
  TN_CATCH(nullptr)
}

TnShape* tn_delete_faces(const TnShape* t, const int* fi, int n) {
  TN_TRY
  ShapeMap m; TopExp::MapShapes(t->s, TopAbs_FACE, m);
  BRepAlgoAPI_Defeaturing mk;
  mk.SetShape(t->s); mk.SetRunParallel(true);
  for (int i = 0; i < n; i++) { if (fi[i] < 0 || fi[i] >= m.Extent()) TN_FAIL("face index out of range"); mk.AddFaceToRemove(m(fi[i] + 1)); }
  mk.Build();
  if (!mk.IsDone() || mk.HasErrors()) TN_FAIL("the faces cannot be removed: the neighbours do not close the gap");
  TnShape* r = new TnShape; r->s = mk.Shape();
  if (mk.HasWarnings()) {
    int before = m.Extent(); ShapeMap m2; TopExp::MapShapes(r->s, TopAbs_FACE, m2);
    if (m2.Extent() >= before) { delete r; TN_FAIL("the faces cannot be removed: the neighbours do not close the gap"); }
  }
  carry(*t, mk, alive_of(r->s), r->names);
  return finish(r, "healed");
  TN_CATCH(nullptr)
}

TnShape* tn_transform(const TnShape* t, const double m[12], int copy) {
  TN_TRY
  // row-major 3x4
  gp_XYZ c0(m[0], m[4], m[8]), c1(m[1], m[5], m[9]), c2(m[2], m[6], m[10]);
  double s0 = c0.Modulus(), s1 = c1.Modulus(), s2 = c2.Modulus();
  bool ortho = std::fabs(c0.Dot(c1)) < 1e-9 * s0 * s1 && std::fabs(c0.Dot(c2)) < 1e-9 * s0 * s2 && std::fabs(c1.Dot(c2)) < 1e-9 * s1 * s2;
  TnShape* r = new TnShape;
  ShapeMap a, b;
  if (ortho && std::fabs(s0 - s1) < 1e-9 * s0 && std::fabs(s0 - s2) < 1e-9 * s0) {
    gp_Trsf tr;
    tr.SetValues(m[0], m[1], m[2], m[3], m[4], m[5], m[6], m[7], m[8], m[9], m[10], m[11]);
    BRepBuilderAPI_Transform mk(t->s, tr, copy != 0 || tr.IsNegative() || std::fabs(s0 - 1) > 1e-12);
    r->s = mk.Shape();
  } else {
    gp_GTrsf g;
    for (int i = 0; i < 3; i++) for (int j = 0; j < 4; j++) g.SetValue(i + 1, j + 1, m[i * 4 + j]);
    r->s = BRepBuilderAPI_GTransform(t->s, g, true).Shape();
  }
  for (auto k : {TopAbs_FACE, TopAbs_EDGE, TopAbs_VERTEX}) {
    ShapeMap x, y; TopExp::MapShapes(t->s, k, x); TopExp::MapShapes(r->s, k, y);
    if (x.Extent() == y.Extent()) for (int i = 1; i <= x.Extent(); i++) if (t->names.IsBound(x(i))) r->names.Bind(y(i), t->names.Find(x(i)));
  }
  return r;
  TN_CATCH(nullptr)
}

TnShape* tn_solids(const TnShape* t) {
  TN_TRY
  TopoDS_Compound c; BRep_Builder b; b.MakeCompound(c);
  ShapeMap m; TopExp::MapShapes(t->s, TopAbs_SOLID, m);
  for (int i = 1; i <= m.Extent(); i++) if (std::fabs(volume(m(i))) > 1e-9) b.Add(c, m(i));
  TnShape* r = new TnShape; r->s = c; r->names = t->names;
  return r;
  TN_CATCH(nullptr)
}

// Surfaces: faces that bound no volume. Sewing joins them along shared edges and makes a solid
// of the result when it closes up.
TnShape* tn_sew(const TnShape* const* l, int n, double tol, int make_solid, const char* prefix) {
  TN_TRY
  BRepBuilderAPI_Sewing sw(tol > 0 ? tol : 1e-3);
  for (int i = 0; i < n; i++) sw.Add(l[i]->s);
  sw.Perform();
  TopoDS_Shape out = sw.SewedShape();
  if (out.IsNull()) TN_FAIL("nothing to stitch");
  TnShape* r = new TnShape;
  r->s = out;
  if (make_solid) {
    TopExp_Explorer sh(out, TopAbs_SHELL);
    if (sh.More()) {
      TopoDS_Shell shell = TopoDS::Shell(sh.Current());
      sh.Next();
      if (!sh.More() && BRep_Tool::IsClosed(shell)) {
        BRepBuilderAPI_MakeSolid ms(shell);
        if (ms.IsDone()) {
          TopoDS_Solid so = ms.Solid();
          BRepLib::OrientClosedSolid(so);
          r->s = so;
          if (volume(r->s) < 0) r->s.Reverse();
        }
      }
    }
  }
  ShapeMap al = alive_of(r->s);
  for (int i = 0; i < n; i++) for (NameMap::Iterator it(l[i]->names); it.More(); it.Next()) {
    TopoDS_Shape k = it.Key();
    try { if (sw.IsModifiedSubShape(k)) k = sw.ModifiedSubShape(k); } catch (...) {}
    if (al.Contains(k)) bind_once(r->names, k, it.Value());
  }
  return finish(r, prefix);
  TN_CATCH(nullptr)
}

// A patch over a closed boundary: a plane when the boundary is flat, else a smooth filling.
TnShape* tn_fill(const TnShape* t, const char* prefix) {
  TN_TRY
  std::string px = prefix;
  Handle(TopTools_HSequenceOfShape) es = new TopTools_HSequenceOfShape, ws;
  for (TopExp_Explorer e(t->s, TopAbs_EDGE); e.More(); e.Next()) es->Append(e.Current());
  if (es->IsEmpty()) TN_FAIL("the patch needs boundary edges");
  ShapeAnalysis_FreeBounds::ConnectEdgesToWires(es, 1e-4, false, ws);
  if (ws->Length() != 1) TN_FAIL("the boundary of a patch must be one closed loop");
  TopoDS_Wire w = TopoDS::Wire(ws->Value(1));
  if (!BRep_Tool::IsClosed(w)) TN_FAIL("the boundary of a patch is not closed");
  TopoDS_Face f;
  BRepBuilderAPI_MakeFace pf(w, true);
  if (pf.IsDone()) f = pf.Face();
  else {
    BRepFill_Filling fl;
    for (TopExp_Explorer e(w, TopAbs_EDGE); e.More(); e.Next()) fl.Add(TopoDS::Edge(e.Current()), GeomAbs_C0, true);
    fl.Build();
    if (!fl.IsDone()) TN_FAIL("could not fill the boundary");
    f = fl.Face();
  }
  TnShape* r = new TnShape; r->s = f;
  r->names.Bind(f, px + ".face");
  return finish(r, prefix);
  TN_CATCH(nullptr)
}

// A lofted sheet through open or closed curves; no caps.
TnShape* tn_loft_surface(const TnShape* const* sec, int n, int ruled, const char* prefix) {
  TN_TRY
  if (n < 2) TN_FAIL("loft needs at least two sections");
  std::string px = prefix;
  BRepOffsetAPI_ThruSections mk(false, ruled != 0, 1e-6);
  mk.CheckCompatibility(true);
  std::vector<TopoDS_Wire> ws;
  for (int i = 0; i < n; i++) {
    TopExp_Explorer we(sec[i]->s, TopAbs_WIRE);
    TopoDS_Wire w;
    if (we.More()) w = TopoDS::Wire(we.Current());
    else {
      BRepBuilderAPI_MakeWire mw;
      for (TopExp_Explorer e(sec[i]->s, TopAbs_EDGE); e.More(); e.Next()) mw.Add(TopoDS::Edge(e.Current()));
      if (!mw.IsDone()) TN_FAIL("a loft section is not one connected curve");
      w = mw.Wire();
    }
    ws.push_back(w);
    mk.AddWire(w);
  }
  mk.Build();
  if (!mk.IsDone()) TN_FAIL("loft failed");
  TnShape* r = new TnShape; r->s = mk.Shape();
  ShapeMap al = alive_of(r->s);
  for (TopExp_Explorer ee(ws[0], TopAbs_EDGE); ee.More(); ee.Next()) {
    TopoDS_Shape g;
    try { g = mk.GeneratedFace(ee.Current()); } catch (...) {}
    if (!g.IsNull() && sec[0]->names.IsBound(ee.Current()) && al.Contains(g)) bind_once(r->names, g, px + "." + sec[0]->names.Find(ee.Current()));
  }
  return finish(r, prefix);
  TN_CATCH(nullptr)
}

// A point that lies on the face, not in a hole or outside a trimmed boundary.
static gp_Pnt face_point(const TopoDS_Face& f) {
  double u0, u1, v0, v1; BRepTools::UVBounds(f, u0, u1, v0, v1);
  BRepAdaptor_Surface a(f);
  for (int k = 0; k < 5; k++) for (int i = 0; i <= 2 * k; i++) for (int j = 0; j <= 2 * k; j++) {
    double u = u0 + (u1 - u0) * (i + 0.5) / (2 * k + 1), v = v0 + (v1 - v0) * (j + 0.5) / (2 * k + 1);
    BRepClass_FaceClassifier c(f, gp_Pnt2d(u, v), 1e-7);
    if (c.State() == TopAbs_IN) return a.Value(u, v);
  }
  return a.Value((u0 + u1) / 2, (v0 + v1) / 2);
}

// Which side of a tool a point is on: the sign along the tool's normal at the nearest point.
static double side_of(const gp_Pnt& p, const TopoDS_Shape& tool) {
  BRepExtrema_DistShapeShape d(BRepBuilderAPI_MakeVertex(p).Vertex(), tool);
  if (!d.IsDone() || d.NbSolution() == 0) return 0;
  gp_Pnt q = d.PointOnShape2(1);
  gp_Vec n;
  if (d.SupportTypeShape2(1) == BRepExtrema_IsInFace) {
    TopoDS_Face f = TopoDS::Face(d.SupportOnShape2(1));
    double u, v; d.ParOnFaceS2(1, u, v);
    BRepAdaptor_Surface a(f); gp_Pnt x; gp_Vec du, dv; a.D1(u, v, x, du, dv);
    n = du.Crossed(dv);
    if (f.Orientation() == TopAbs_REVERSED) n.Reverse();
  } else {
    // nearest to an edge or a corner of the tool: use the normal of the first face found there
    TopExp_Explorer e(tool, TopAbs_FACE);
    if (!e.More()) return 0;
    TopoDS_Face f = TopoDS::Face(e.Current());
    BRepAdaptor_Surface a(f); double u = (a.FirstUParameter() + a.LastUParameter()) / 2, v = (a.FirstVParameter() + a.LastVParameter()) / 2;
    gp_Pnt x; gp_Vec du, dv; a.D1(u, v, x, du, dv);
    n = du.Crossed(dv);
    if (f.Orientation() == TopAbs_REVERSED) n.Reverse();
  }
  return gp_Vec(q, p).Dot(n);
}

// Cuts a sheet with a tool and keeps the pieces on one side: the side the tool's normal points to
// (the other with flip), or the piece nearest to a given point.
TnShape* tn_trim(const TnShape* s, const TnShape* tool, const double keep[3], int has_keep, int flip, const char* prefix) {
  TN_TRY
  std::string px = prefix;
  ShapeList la, lt; la.Append(s->s); lt.Append(tool->s);
  BRepAlgoAPI_Splitter mk;
  mk.SetArguments(la); mk.SetTools(lt); mk.SetNonDestructive(true);
  mk.Build();
  if (!mk.IsDone() || mk.HasErrors()) TN_FAIL("trim failed");
  TopoDS_Shape res = mk.Shape();
  ShapeMap fm; TopExp::MapShapes(res, TopAbs_FACE, fm);
  TopTools_IndexedDataMapOfShapeListOfShape ef; TopExp::MapShapesAndAncestors(res, TopAbs_EDGE, TopAbs_FACE, ef);
  auto on_tool = [&](const TopoDS_Shape& e) {
    BRepAdaptor_Curve c(TopoDS::Edge(e));
    gp_Pnt m = c.Value((c.FirstParameter() + c.LastParameter()) / 2);
    BRepExtrema_DistShapeShape d(BRepBuilderAPI_MakeVertex(m).Vertex(), tool->s);
    return d.IsDone() && d.NbSolution() > 0 && d.Value() < 1e-4;
  };
  std::vector<int> up(fm.Extent() + 1);
  for (size_t i = 0; i < up.size(); i++) up[i] = (int)i;
  std::function<int(int)> root = [&](int i) { return up[i] == i ? i : up[i] = root(up[i]); };
  for (int i = 1; i <= ef.Extent(); i++) {
    const ShapeList& l = ef(i);
    if (on_tool(ef.FindKey(i))) continue;
    int a = -1;
    for (ShapeList::Iterator it(l); it.More(); it.Next()) {
      int k = fm.FindIndex(it.Value());
      if (a < 0) a = k; else up[root(k)] = root(a);
    }
  }
  std::map<int, std::vector<int>> comps;
  for (int i = 1; i <= fm.Extent(); i++) comps[root(i)].push_back(i);
  if (comps.size() < 2) TN_FAIL("the tool does not cut the surface");
  std::set<int> kept;
  if (has_keep) {
    BRepBuilderAPI_MakeVertex kv(gp_Pnt(keep[0], keep[1], keep[2]));
    double best = 1e300; int bk = -1;
    for (auto& c : comps) for (int f : c.second) {
      BRepExtrema_DistShapeShape d(kv.Vertex(), fm(f));
      if (d.IsDone() && d.Value() < best) { best = d.Value(); bk = c.first; }
    }
    kept.insert(bk);
  } else {
    for (auto& c : comps) {
      double sd = side_of(face_point(TopoDS::Face(fm(c.second[0]))), tool->s);
      if ((sd > 0) != (flip != 0) && std::fabs(sd) > 1e-9) kept.insert(c.first);
    }
  }
  if (kept.empty()) TN_FAIL("nothing of the surface is on that side of the tool");
  TopoDS_Shell sh; BRep_Builder b; b.MakeShell(sh);
  for (int k : kept) for (int f : comps[k]) b.Add(sh, fm(f));
  TnShape* r = new TnShape; r->s = sh;
  ShapeMap al = alive_of(r->s);
  carry(*s, mk, al, r->names);
  return finish(r, prefix);
  TN_CATCH(nullptr)
}

// Makes a sheet larger past the given boundary edges, along the surface.
TnShape* tn_extend(const TnShape* s, const int* edges, int n, double dist, const char* prefix) {
  TN_TRY
  ShapeMap em; TopExp::MapShapes(s->s, TopAbs_EDGE, em);
  TopTools_IndexedDataMapOfShapeListOfShape ef; TopExp::MapShapesAndAncestors(s->s, TopAbs_EDGE, TopAbs_FACE, ef);
  // per face: which of its four parameter bounds to extend
  std::map<int, std::array<bool, 4>> want;
  // faces worked on: a flat face whose sides do not run along the axes of its plane gets a plane turned to them
  std::map<int, TopoDS_Face> work;
  ShapeMap fm; TopExp::MapShapes(s->s, TopAbs_FACE, fm);
  // which parameter bound the whole edge lies on (start, middle and end), or -1
  auto side_of = [](const TopoDS_Edge& e, const TopoDS_Face& f) -> int {
    double u0, u1, v0, v1; BRepTools::UVBounds(f, u0, u1, v0, v1);
    double a, z; Handle(Geom2d_Curve) pc = BRep_Tool::CurveOnSurface(e, f, a, z);
    if (pc.IsNull() || u1 - u0 < 1e-12 || v1 - v0 < 1e-12) return -1;
    double worst[4] = {0, 0, 0, 0};
    for (double t : {a, (a + z) / 2, z}) {
      gp_Pnt2d m = pc->Value(t);
      double d[4] = {std::fabs(m.X() - u0) / (u1 - u0), std::fabs(m.X() - u1) / (u1 - u0), std::fabs(m.Y() - v0) / (v1 - v0), std::fabs(m.Y() - v1) / (v1 - v0)};
      for (int k = 0; k < 4; k++) worst[k] = std::max(worst[k], d[k]);
    }
    int k = (int)(std::min_element(worst, worst + 4) - worst);
    return worst[k] > 1e-3 ? -1 : k;
  };
  // the face fills its parameter rectangle: extending rebuilds it from that rectangle, so a trimmed outline would be lost
  auto untrimmed = [&](const TopoDS_Face& f) -> bool {
    int wires = 0;
    for (TopExp_Explorer x(f, TopAbs_WIRE); x.More(); x.Next()) wires++;
    if (wires != 1) return false;
    for (TopExp_Explorer x(f, TopAbs_EDGE); x.More(); x.Next()) {
      const TopoDS_Edge& e = TopoDS::Edge(x.Current());
      if (!BRep_Tool::Degenerated(e) && side_of(e, f) < 0) return false;
    }
    return true;
  };
  for (int i = 0; i < n; i++) {
    if (edges[i] < 0 || edges[i] >= em.Extent()) TN_FAIL("edge index out of range");
    const TopoDS_Edge& e = TopoDS::Edge(em(edges[i] + 1));
    const ShapeList& l = ef.FindFromKey(e);
    if (l.Extent() != 1) TN_FAIL("only an open edge of a surface can be extended");
    int fi = fm.FindIndex(l.First());
    TopoDS_Face f = work.count(fi) ? work[fi] : TopoDS::Face(l.First());
    int k = untrimmed(f) ? side_of(e, f) : -1;
    if (k < 0 && !want.count(fi)) {
      // a flat face turned in its plane: the same plane with its x axis along this straight edge
      TopLoc_Location loc;
      Handle(Geom_Plane) pl = Handle(Geom_Plane)::DownCast(BRep_Tool::Surface(f, loc));
      BRepAdaptor_Curve c(e);
      if (!pl.IsNull() && c.GetType() == GeomAbs_Line) {
        gp_Pln p = pl->Pln().Transformed(loc.Transformation());
        gp_Dir x = c.Line().Direction();
        if (std::fabs(x.Dot(p.Axis().Direction())) < 1e-9) {
          gp_Ax3 ax(p.Location(), p.Axis().Direction(), x);
          if (!p.Direct()) ax.YReverse(); // the same normal as before
          BRepBuilderAPI_MakeFace mf(gp_Pln(ax), BRepTools::OuterWire(f));
          if (mf.IsDone()) {
            // the outline must be a rectangle in the turned plane, so that this edge is a parameter bound
            TopoDS_Face g = mf.Face();
            int k2 = untrimmed(g) ? side_of(e, g) : -1;
            if (k2 >= 0) { f = g; k = k2; work[fi] = g; }
          }
        }
      }
    }
    if (k < 0) TN_FAIL("this edge cannot be extended alone: only a side of a four-sided sheet whose sides follow the surface can be extended; trimmed outlines and holes are not supported yet, and nothing was changed");
    want[fi][k] = true;
  }
  Handle(BRepTools_ReShape) rs = new BRepTools_ReShape;
  NameMap names;
  for (auto& w : want) {
    TopoDS_Face f = TopoDS::Face(fm(w.first)), g;
    BRepLib::ExtendFace(work.count(w.first) ? work[w.first] : f, dist, w.second[0], w.second[1], w.second[2], w.second[3], g);
    if (g.IsNull()) TN_FAIL("could not extend the surface");
    g.Orientation(f.Orientation());
    rs->Replace(f, g);
    if (s->names.IsBound(f)) names.Bind(g, s->names.Find(f));
  }
  TopoDS_Shape out = rs->Apply(s->s);
  TnShape* r = new TnShape; r->s = out;
  ShapeMap al = alive_of(out);
  for (NameMap::Iterator it(s->names); it.More(); it.Next()) if (al.Contains(it.Key())) bind_once(r->names, it.Key(), it.Value());
  for (NameMap::Iterator it(names); it.More(); it.Next()) bind_once(r->names, it.Key(), it.Value());
  if (fm.Extent() > 1) {
    // neighbours lost their shared edges: sew them back
    const TnShape* one[1] = {r};
    TnShape* sewn = tn_sew(one, 1, 1e-3, 0, prefix);
    delete r;
    if (!sewn) return nullptr;
    return sewn;
  }
  return finish(r, prefix);
  TN_CATCH(nullptr)
}

} // extern C
