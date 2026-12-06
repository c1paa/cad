// Surfaces: offset sheets, and how smoothly faces meet along their shared edges.
#include "common.h"
#include <BRepAdaptor_Curve.hxx>
#include <BRepAdaptor_Surface.hxx>
#include <BRepLProp_SLProps.hxx>
#include <BRepOffsetAPI_MakeOffsetShape.hxx>
#include <BRepOffset_MakeSimpleOffset.hxx>
#include <Geom2d_Curve.hxx>
#include <TopTools_IndexedDataMapOfShapeListOfShape.hxx>
#include <algorithm>
#include <cmath>

extern "C" {
void tn_name_rest(TnShape* t, const char* prefix);

// A sheet moved along its normals by d; joins between its faces are kept by the simple offset.
TnShape* tn_offset_surface(const TnShape* s, double d, const char* prefix) {
  TN_TRY
  TopoDS_Shape out;
  BRepOffset_MakeSimpleOffset so(s->s, d);
  so.Perform();
  if (so.IsDone()) out = so.GetResultShape();
  if (out.IsNull()) {
    BRepOffsetAPI_MakeOffsetShape mk;
    mk.PerformByJoin(s->s, d, 1e-4, BRepOffset_Skin, false, false, GeomAbs_Arc);
    if (!mk.IsDone()) TN_FAIL("could not offset the surface: try a smaller distance");
    out = mk.Shape();
  }
  TnShape* r = new TnShape; r->s = out;
  tn_name_rest(r, prefix ? prefix : "x");
  return r;
  TN_CATCH(nullptr)
}

// For each edge index: sampled along it, the largest gap between its two faces, the largest angle between their
// normals (degrees) and the largest jump in curvature across it. JSON [[gap, angle, jump, kmax], ...];
// null for an edge that does not have two faces.
char* tn_continuity(const TnShape* s, const int* edges, int n, int samples) {
  TN_TRY
  ShapeMap em; TopExp::MapShapes(s->s, TopAbs_EDGE, em);
  TopTools_IndexedDataMapOfShapeListOfShape ef; TopExp::MapShapesAndAncestors(s->s, TopAbs_EDGE, TopAbs_FACE, ef);
  std::string o = "[";
  for (int i = 0; i < n; i++) {
    if (i) o += ",";
    if (edges[i] < 0 || edges[i] >= em.Extent()) { o += "null"; continue; }
    const TopoDS_Edge& e = TopoDS::Edge(em(edges[i] + 1));
    if (!ef.Contains(e)) { o += "null"; continue; }
    std::vector<TopoDS_Face> fs;
    for (ShapeList::Iterator it(ef.FindFromKey(e)); it.More(); it.Next()) {
      TopoDS_Face f = TopoDS::Face(it.Value());
      if (std::none_of(fs.begin(), fs.end(), [&](const TopoDS_Face& g) { return g.IsSame(f); })) fs.push_back(f);
    }
    if (fs.size() != 2 || BRep_Tool::Degenerated(e)) { o += "null"; continue; }
    double gap = 0, ang = 0, jump = 0, kmax = 0;
    double a0, a1; Handle(Geom2d_Curve) c0 = BRep_Tool::CurveOnSurface(e, fs[0], a0, a1);
    double b0, b1; Handle(Geom2d_Curve) c1 = BRep_Tool::CurveOnSurface(e, fs[1], b0, b1);
    if (c0.IsNull() || c1.IsNull()) { o += "null"; continue; }
    BRepAdaptor_Surface s0(fs[0]), s1(fs[1]);
    double t0, t1; BRep_Tool::Range(e, t0, t1);
    BRepAdaptor_Curve ce(e);
    int m = std::max(3, samples);
    for (int k = 0; k < m; k++) {
      double q = (k + 0.5) / m;
      gp_Pnt2d u0 = c0->Value(a0 + (a1 - a0) * q), u1 = c1->Value(b0 + (b1 - b0) * q);
      BRepLProp_SLProps p0(s0, u0.X(), u0.Y(), 2, 1e-7), p1(s1, u1.X(), u1.Y(), 2, 1e-7);
      if (!p0.IsNormalDefined() || !p1.IsNormalDefined()) continue;
      gap = std::max(gap, p0.Value().Distance(p1.Value()));
      gp_Dir n0 = p0.Normal(), n1 = p1.Normal();
      if (fs[0].Orientation() == TopAbs_REVERSED) n0.Reverse();
      if (fs[1].Orientation() == TopAbs_REVERSED) n1.Reverse();
      ang = std::max(ang, n0.Angle(n1) * 180.0 / M_PI);
      if (!p0.IsCurvatureDefined() || !p1.IsCurvatureDefined()) continue;
      // normal curvature across the edge: the direction on the surface square to the edge
      gp_Pnt pe; gp_Vec te; ce.D1(t0 + (t1 - t0) * q, pe, te);
      if (te.Magnitude() < 1e-12) continue;
      gp_Vec cr = gp_Vec(n0).Crossed(te);
      if (cr.Magnitude() < 1e-12) continue;
      gp_Dir across(cr);
      auto kn = [&](BRepLProp_SLProps& p, bool rev) {
        gp_Dir d1, d2; p.CurvatureDirections(d1, d2);
        double c = across.Dot(d1), s = across.Dot(d2), k = p.MaxCurvature() * c * c + p.MinCurvature() * s * s;
        return rev ? -k : k;
      };
      double k0 = kn(p0, fs[0].Orientation() == TopAbs_REVERSED), k1 = kn(p1, fs[1].Orientation() == TopAbs_REVERSED);
      jump = std::max(jump, std::fabs(k0 - k1));
      kmax = std::max({kmax, std::fabs(k0), std::fabs(k1)});
    }
    o += "["; tn_jnum(o, gap); o += ","; tn_jnum(o, ang); o += ","; tn_jnum(o, jump); o += ","; tn_jnum(o, kmax); o += "]";
  }
  o += "]";
  return tn_dup(o);
  TN_CATCH(nullptr)
}
}
