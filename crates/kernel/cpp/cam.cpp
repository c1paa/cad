// 2.5D milling: the closed paths the centre of a flat end mill follows at one height.
#include "common.h"
#include <BOPAlgo_Tools.hxx>
#include <BRepAdaptor_Curve.hxx>
#include <BRepAlgoAPI_Fuse.hxx>
#include <BRepAlgoAPI_Common.hxx>
#include <BRepAlgoAPI_Cut.hxx>
#include <BRepBndLib.hxx>
#include <Bnd_Box.hxx>
#include <BRepAlgoAPI_Section.hxx>
#include <BRepBuilderAPI_MakeFace.hxx>
#include <BRepBuilderAPI_Transform.hxx>
#include <BRepOffsetAPI_MakeOffset.hxx>
#include <BRepTools.hxx>
#include <BRepTools_WireExplorer.hxx>
#include <GCPnts_TangentialDeflection.hxx>
#include <ShapeUpgrade_UnifySameDomain.hxx>
#include <cmath>
#include <vector>

namespace {

// The regions where a solid cuts the plane at height zs, with their holes, laid on the plane at height z.
TopoDS_Shape regions_at(const TopoDS_Shape& s, double zs, double z) {
  TopoDS_Compound none; BRep_Builder b; b.MakeCompound(none);
  Bnd_Box bb; BRepBndLib::Add(s, bb);
  if (bb.IsVoid()) return none;
  double x0, y0, z0, x1, y1, z1; bb.Get(x0, y0, z0, x1, y1, z1);
  if (zs < z0 || zs > z1) return none;
  double m = std::max(x1 - x0, y1 - y0) + 10;
  TopoDS_Face pl = BRepBuilderAPI_MakeFace(gp_Pln(gp_Pnt(0, 0, zs), gp_Dir(0, 0, 1)), x0 - m, x1 + m, y0 - m, y1 + m).Face();
  BRepAlgoAPI_Common c(s, pl);
  if (!c.IsDone() || c.HasErrors()) return none;
  TopoDS_Shape r = c.Shape();
  if (std::fabs(z - zs) > 0) { gp_Trsf t; t.SetTranslation(gp_Vec(0, 0, z - zs)); r = BRepBuilderAPI_Transform(r, t, true).Shape(); }
  return r;
}

bool has_face(const TopoDS_Shape& s) { return !s.IsNull() && TopExp_Explorer(s, TopAbs_FACE).More(); }

double signed_area(const std::vector<double>& p) {
  double a = 0; size_t n = p.size() / 2;
  for (size_t i = 0; i < n; i++) { size_t j = (i + 1) % n; a += p[2 * i] * p[2 * j + 1] - p[2 * j] * p[2 * i + 1]; }
  return a / 2;
}

// Points along a closed wire, in order; counter-clockwise seen from above unless cw.
std::vector<double> points(const TopoDS_Wire& w, bool cw, double tol) {
  std::vector<double> p;
  for (BRepTools_WireExplorer ex(w); ex.More(); ex.Next()) {
    BRepAdaptor_Curve c(ex.Current());
    GCPnts_TangentialDeflection d(c, 0.1, tol);
    std::vector<gp_Pnt> q;
    for (int i = 1; i <= d.NbPoints(); i++) q.push_back(d.Value(i));
    if (ex.Current().Orientation() == TopAbs_REVERSED) std::reverse(q.begin(), q.end());
    for (size_t i = p.empty() ? 0 : 1; i < q.size(); i++) { p.push_back(q[i].X()); p.push_back(q[i].Y()); }
  }
  // closed: drop the repeated first point
  if (p.size() >= 4 && std::hypot(p[0] - p[p.size() - 2], p[1] - p[p.size() - 1]) < 1e-6) { p.pop_back(); p.pop_back(); }
  if (p.size() >= 6 && (signed_area(p) < 0) != cw) {
    std::vector<double> r;
    for (size_t i = p.size() / 2; i-- > 0;) { r.push_back(p[2 * i]); r.push_back(p[2 * i + 1]); }
    p = r;
  }
  return p;
}

// The rings of an offset: built into faces so outer wires and the wires around islands are told apart.
void put_rings(std::string& o, bool& first, const TopoDS_Shape& wires, int g, int k, double tol, bool outer_only) {
  TopoDS_Shape faces;
  if (!BOPAlgo_Tools::WiresToFaces(wires, faces, 1e-5) || faces.IsNull()) return;
  for (TopExp_Explorer f(faces, TopAbs_FACE); f.More(); f.Next()) {
    TopoDS_Face fc = TopoDS::Face(f.Current());
    TopoDS_Wire ow = BRepTools::OuterWire(fc);
    for (TopoDS_Iterator it(fc); it.More(); it.Next()) {
      if (it.Value().ShapeType() != TopAbs_WIRE) continue;
      bool hole = !it.Value().IsSame(ow);
      if (hole && outer_only) continue;
      std::vector<double> p = points(TopoDS::Wire(it.Value()), hole, tol);
      if (p.size() < 6) continue;
      if (!first) o += ',';
      first = false;
      o += "{\"g\":" + std::to_string(g) + ",\"k\":" + std::to_string(k) + ",\"h\":" + (hole ? "true" : "false") + ",\"p\":[";
      for (size_t i = 0; i < p.size(); i++) { if (i) o += ','; tn_jnum(o, p[i]); }
      o += "]}";
    }
  }
}

TopoDS_Shape offset(const TopoDS_Face& f, double d) {
  BRepOffsetAPI_MakeOffset mk(f, GeomAbs_Arc, false);
  mk.Perform(d);
  if (!mk.IsDone()) return TopoDS_Shape();
  return mk.Shape();
}

} // namespace

extern "C" {

// mode 0: clear what lies inside the section of `bound` and outside the section of `part`, in rings from the walls inwards,
//         the first r from the walls, then every `step`;
// mode 1: once around the outside of the part's section, r away (a profile).
// zs is the height to take the sections at, z the height of the result. Returns [{g, k, h, p: [x, y, ...]}]:
// g the region, k the ring counted from the walls, h around an island; outer rings run counter-clockwise, rings around islands clockwise.
char* tn_cam_rings(const TnShape* part, const TnShape* bound, double zs, double z, double r, double step, int mode, double tol) {
  TN_TRY
  std::string o = "[";
  bool first = true;
  TopoDS_Shape m = regions_at(part->s, zs, z);
  if (mode == 1) {
    if (has_face(m)) {
      // the outlines of the material, grown by r and merged where they meet
      ShapeList args;
      for (TopExp_Explorer f(m, TopAbs_FACE); f.More(); f.Next()) {
        TopoDS_Face of = BRepBuilderAPI_MakeFace(BRepTools::OuterWire(TopoDS::Face(f.Current())), true).Face();
        TopoDS_Shape w = offset(of, r);
        TopoDS_Shape fs;
        if (!w.IsNull() && BOPAlgo_Tools::WiresToFaces(w, fs, 1e-5) && !fs.IsNull()) for (TopExp_Explorer x(fs, TopAbs_FACE); x.More(); x.Next()) args.Append(x.Current());
      }
      if (args.Extent() > 0) {
        TopoDS_Shape all;
        if (args.Extent() == 1) all = args.First();
        else {
          ShapeList rest = args; TopoDS_Shape a0 = rest.First(); rest.RemoveFirst();
          ShapeList one; one.Append(a0);
          BRepAlgoAPI_Fuse fz; fz.SetArguments(one); fz.SetTools(rest); fz.Build();
          all = fz.IsDone() ? fz.Shape() : TopoDS_Shape();
          if (!all.IsNull()) { ShapeUpgrade_UnifySameDomain u(all, true, true, true); u.Build(); all = u.Shape(); }
        }
        int g = 0;
        if (!all.IsNull()) for (TopExp_Explorer f(all, TopAbs_FACE); f.More(); f.Next(), g++) {
          TopoDS_Compound c; BRep_Builder b; b.MakeCompound(c); b.Add(c, BRepTools::OuterWire(TopoDS::Face(f.Current())));
          put_rings(o, first, c, g, 0, tol, true);
        }
      }
    }
  } else {
    TopoDS_Shape bd = regions_at(bound->s, zs, z);
    if (has_face(bd)) {
      TopoDS_Shape reg = bd;
      if (has_face(m)) {
        BRepAlgoAPI_Cut cut(bd, m);
        if (!cut.IsDone()) TN_FAIL("could not take the material away from the region");
        reg = cut.Shape();
      }
      int g = 0;
      for (TopExp_Explorer f(reg, TopAbs_FACE); f.More(); f.Next(), g++) {
        TopoDS_Face fc = TopoDS::Face(f.Current());
        for (int k = 0; k < 4000; k++) {
          TopoDS_Shape w;
          try { w = offset(fc, -(r + k * step)); } catch (...) { break; }
          if (w.IsNull() || !TopExp_Explorer(w, TopAbs_EDGE).More()) break;
          size_t before = o.size();
          put_rings(o, first, w, g, k, tol, false);
          if (o.size() == before) break;
        }
      }
    }
  }
  o += "]";
  return tn_dup(o);
  TN_CATCH(nullptr)
}

} // extern C
