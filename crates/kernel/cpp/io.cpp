// Files (BREP, STEP, IGES, meshes) and drawing views (hidden line removal, sections).
#include "common.h"
#include <BRepAdaptor_Curve.hxx>
#include <BRepAlgoAPI_Section.hxx>
#include <BRep_Tool.hxx>
#include <GeomConvert.hxx>
#include <Geom_BSplineCurve.hxx>
#include <Geom_TrimmedCurve.hxx>
#include <BRepBuilderAPI_MakeFace.hxx>
#include <BRepBuilderAPI_MakePolygon.hxx>
#include <BRepBuilderAPI_MakeSolid.hxx>
#include <BRepBuilderAPI_Sewing.hxx>
#include <BRepGProp.hxx>
#include <BRepLib.hxx>
#include <BRepTools.hxx>
#include <BinTools.hxx>
#include <GCPnts_TangentialDeflection.hxx>
#include <GProp_GProps.hxx>
#include <HLRAlgo_Projector.hxx>
#include <HLRBRep_Algo.hxx>
#include <HLRBRep_HLRToShape.hxx>
#include <IFSelect_ReturnStatus.hxx>
#include <IGESCAFControl_Reader.hxx>
#include <IGESCAFControl_Writer.hxx>
#include <IGESControl_Controller.hxx>
#include <Interface_Static.hxx>
#include <Message.hxx>
#include <Message_Messenger.hxx>
#include <Poly_Triangulation.hxx>
#include <Quantity_Color.hxx>
#include <STEPCAFControl_Reader.hxx>
#include <STEPCAFControl_Writer.hxx>
#include <STEPControl_Controller.hxx>
#include <ShapeFix_Solid.hxx>
#include <ShapeUpgrade_UnifySameDomain.hxx>
#include <TDF_Label.hxx>
#include <NCollection_Sequence.hxx>
#include <TDF_Tool.hxx>
#include <TDataStd_Name.hxx>
#include <TDocStd_Document.hxx>
#include <XCAFApp_Application.hxx>
#include <XCAFDoc_ColorTool.hxx>
#include <XCAFDoc_DocumentTool.hxx>
#include <XCAFDoc_ShapeTool.hxx>
#include <Geom_Line.hxx>
#include <Geom_Plane.hxx>
#include <array>
#include <cmath>
#include <cstring>
#include <map>
#include <mutex>
#include <sstream>

static std::mutex g_io; // the exchange library keeps global state

extern "C" {

uint8_t* tn_to_brep(const TnShape* t, size_t* len) {
  TN_TRY
  std::ostringstream os(std::ios::binary);
  BinTools::Write(t->s, os, false, false, BinTools_FormatVersion_CURRENT);
  std::string s = os.str();
  uint8_t* p = (uint8_t*)malloc(s.size() + 1);
  memcpy(p, s.data(), s.size());
  *len = s.size();
  return p;
  TN_CATCH(nullptr)
}

TnShape* tn_from_brep(const uint8_t* d, size_t len) {
  TN_TRY
  TnShape* r = new TnShape;
  std::string head((const char*)d, std::min<size_t>(len, 64));
  std::istringstream is(std::string((const char*)d, len), std::ios::binary);
  // both flavours mention "CASCADE Topology", the binary one starts with "Open"
  if (head.find("DBRep_DrawableShape") != std::string::npos || (head.find("CASCADE Topology") != std::string::npos && head.find("Open CASCADE") == std::string::npos)) {
    BRep_Builder b;
    BRepTools::Read(r->s, is, b);
  } else BinTools::Read(r->s, is);
  if (r->s.IsNull()) { delete r; TN_FAIL("the BREP data could not be read"); }
  return r;
  TN_CATCH(nullptr)
}

TnShape* tn_from_mesh(const float* p, uint32_t np, const uint32_t* idx, uint32_t ni, int* solid) {
  TN_TRY
  *solid = 0;
  BRep_Builder b;
  TnShape* r = new TnShape;
  // the triangles are known to share vertices, so the shell is built directly instead of by sewing
  double lo[3] = {1e300, 1e300, 1e300}, hi[3] = {-1e300, -1e300, -1e300};
  for (uint32_t i = 0; i < np; i++) for (int k = 0; k < 3; k++) { lo[k] = std::min(lo[k], (double)p[3 * i + k]); hi[k] = std::max(hi[k], (double)p[3 * i + k]); }
  double size = std::sqrt((hi[0] - lo[0]) * (hi[0] - lo[0]) + (hi[1] - lo[1]) * (hi[1] - lo[1]) + (hi[2] - lo[2]) * (hi[2] - lo[2]));
  double cell = std::max(2e-6, size * 2e-7);
  std::map<std::array<long long, 3>, int> grid;
  std::vector<int> rep(np);
  std::vector<gp_Pnt> pts;
  for (uint32_t i = 0; i < np; i++) {
    std::array<long long, 3> k = {llround(p[3 * i] / cell), llround(p[3 * i + 1] / cell), llround(p[3 * i + 2] / cell)};
    auto it = grid.find(k);
    if (it == grid.end()) { grid[k] = rep[i] = (int)pts.size(); pts.push_back(gp_Pnt(p[3 * i], p[3 * i + 1], p[3 * i + 2])); }
    else rep[i] = it->second;
  }
  std::vector<std::array<int, 3>> tris;
  for (uint32_t i = 0; i + 2 < ni; i += 3) {
    std::array<int, 3> t = {rep[idx[i]], rep[idx[i + 1]], rep[idx[i + 2]]};
    if (t[0] != t[1] && t[1] != t[2] && t[0] != t[2]) tris.push_back(t);
  }
  struct E { TopoDS_Edge e; int fwd = 0, bwd = 0; };
  std::map<std::pair<int, int>, E> edges;
  for (auto& t : tris) for (int k = 0; k < 3; k++) { int u = t[k], v = t[(k + 1) % 3]; E& e = edges[{std::min(u, v), std::max(u, v)}]; (u < v ? e.fwd : e.bwd)++; }
  bool closed = !tris.empty();
  for (auto& kv : edges) if (kv.second.fwd != 1 || kv.second.bwd != 1) { closed = false; break; }
  if (closed && tris.size() <= 40000) {
    double tol = cell * 2;
    std::vector<TopoDS_Vertex> vs(pts.size());
    for (size_t i = 0; i < pts.size(); i++) b.MakeVertex(vs[i], pts[i], tol);
    for (auto& kv : edges) {
      int u = kv.first.first, v = kv.first.second;
      gp_Vec d(pts[u], pts[v]);
      double len = d.Magnitude();
      TopoDS_Edge e;
      b.MakeEdge(e, new Geom_Line(pts[u], gp_Dir(d)), tol);
      b.Add(e, vs[u].Oriented(TopAbs_FORWARD)); b.Add(e, vs[v].Oriented(TopAbs_REVERSED));
      b.Range(e, 0, len);
      kv.second.e = e;
    }
    // connected groups of triangles become separate solids
    std::vector<int> root(pts.size());
    for (size_t i = 0; i < root.size(); i++) root[i] = (int)i;
    auto find = [&](int a) { while (root[a] != a) a = root[a] = root[root[a]]; return a; };
    for (auto& kv : edges) root[find(kv.first.first)] = find(kv.first.second);
    std::map<int, TopoDS_Shell> shells;
    bool bad = false;
    for (auto& t : tris) {
      gp_Vec n = gp_Vec(pts[t[0]], pts[t[1]]).Crossed(gp_Vec(pts[t[0]], pts[t[2]]));
      // a sliver without a direction cannot carry a plane
      if (n.Magnitude() < 1e-12) { bad = true; break; }
      TopoDS_Face f; b.MakeFace(f, new Geom_Plane(pts[t[0]], gp_Dir(n)), tol);
      TopoDS_Wire w; b.MakeWire(w);
      for (int k = 0; k < 3; k++) { int u = t[k], v = t[(k + 1) % 3]; b.Add(w, edges[{std::min(u, v), std::max(u, v)}].e.Oriented(u < v ? TopAbs_FORWARD : TopAbs_REVERSED)); }
      w.Closed(true);
      b.Add(f, w);
      TopoDS_Shell& s = shells[find(t[0])];
      if (s.IsNull()) b.MakeShell(s);
      b.Add(s, f);
    }
    if (!bad) {
      TopoDS_Compound c; b.MakeCompound(c);
      for (auto& kv : shells) {
        kv.second.Closed(true);
        TopoDS_Solid so; b.MakeSolid(so); b.Add(so, kv.second);
        BRepLib::OrientClosedSolid(so);
        b.Add(c, so);
      }
      r->s = c;
      // flat areas become single faces
      ShapeUpgrade_UnifySameDomain u(c, true, true, false);
      u.SetLinearTolerance(tol); u.SetAngularTolerance(2e-4);
      try { u.Build(); if (!u.Shape().IsNull() && TopExp_Explorer(u.Shape(), TopAbs_SOLID).More()) r->s = u.Shape(); } catch (...) {}
      *solid = 1;
      return r;
    }
  }
  // not watertight or too large: keep as a triangulated face
  occ::handle<Poly_Triangulation> tri = new Poly_Triangulation(np, ni / 3, false);
  for (uint32_t i = 0; i < np; i++) tri->SetNode(i + 1, gp_Pnt(p[3 * i], p[3 * i + 1], p[3 * i + 2]));
  for (uint32_t i = 0; i + 2 < ni; i += 3) tri->SetTriangle(i / 3 + 1, Poly_Triangle(idx[i] + 1, idx[i + 1] + 1, idx[i + 2] + 1));
  tri->ComputeNormals();
  TopoDS_Face f; b.MakeFace(f, tri);
  r->s = f;
  return r;
  TN_CATCH(nullptr)
}

void tn_free_list(TnShape** l) { free(l); }

// a C++ helper inside the C interface: MSVC needs it marked
extern "C++" {
static std::string label_name(const TDF_Label& l) {
  occ::handle<TDataStd_Name> n;
  if (l.FindAttribute(TDataStd_Name::GetID(), n)) {
    TCollection_AsciiString s(n->Get(), 0);
    const TCollection_ExtendedString& e = n->Get();
    std::string r(e.LengthOfCString() + 1, '\0');
    char* buf = &r[0];
    int len = e.ToUTF8CString(buf);
    r.resize(len);
    return r;
  }
  return "";
}
}

struct Reader {
  occ::handle<XCAFDoc_ShapeTool> st;
  occ::handle<XCAFDoc_ColorTool> ct;
  std::vector<TnShape*> shapes;
  std::map<std::string, int> seen;
  void color(std::string& o, const TDF_Label& l, const TopoDS_Shape& s) {
    Quantity_Color c;
    if (ct->GetColor(l, XCAFDoc_ColorSurf, c) || ct->GetColor(l, XCAFDoc_ColorGen, c) || (!s.IsNull() && (ct->GetColor(s, XCAFDoc_ColorSurf, c) || ct->GetColor(s, XCAFDoc_ColorGen, c)))) {
      double r, g, b;
      c.Values(r, g, b, Quantity_TOC_sRGB);
      char h[8]; snprintf(h, sizeof h, "%02x%02x%02x", (int)(r * 255 + .5), (int)(g * 255 + .5), (int)(b * 255 + .5));
      o += ",\"color\":\"#"; o += h; o += "\"";
    }
  }
  void node(std::string& o, const TDF_Label& l, int depth) {
    TDF_Label ref = l;
    if (st->IsReference(l)) st->GetReferredShape(l, ref);
    TopLoc_Location loc = st->GetLocation(l);
    std::string nm = label_name(l), rn = label_name(ref);
    if (nm.empty()) nm = rn;
    o += "{\"name\":"; tn_jstr(o, nm);
    o += ",\"part\":"; tn_jstr(o, rn);
    TCollection_AsciiString entry; TDF_Tool::Entry(ref, entry);
    o += ",\"key\":"; tn_jstr(o, entry.ToCString());
    const gp_Trsf& t = loc.Transformation();
    o += ",\"xf\":[";
    for (int i = 1; i <= 3; i++) for (int j = 1; j <= 4; j++) { if (i > 1 || j > 1) o += ','; tn_jnum(o, t.Value(i, j)); }
    o += "]";
    if (st->IsAssembly(ref) && depth < 64) {
      o += ",\"children\":[";
      NCollection_Sequence<TDF_Label> cs; st->GetComponents(ref, cs);
      for (int i = 1; i <= cs.Length(); i++) { if (i > 1) o += ','; node(o, cs.Value(i), depth + 1); }
      o += "]";
    } else {
      auto it = seen.find(entry.ToCString());
      int k;
      TopoDS_Shape s = st->GetShape(ref);
      if (it == seen.end()) {
        k = shapes.size(); seen[entry.ToCString()] = k;
        TnShape* x = new TnShape; x->s = s; shapes.push_back(x);
      } else k = it->second;
      o += ",\"shape\":" + std::to_string(k);
      color(o, ref, s);
    }
    o += "}";
  }
};

// a C++ helper inside the C interface: MSVC needs it marked
extern "C++" {
static occ::handle<TDocStd_Document> new_doc() {
  occ::handle<TDocStd_Document> doc;
  XCAFApp_Application::GetApplication()->NewDocument("MDTV-XCAF", doc);
  return doc;
}
}

char* tn_read_cad(const char* path, int iges, TnShape*** out, int* n) {
  std::lock_guard<std::mutex> g(g_io);
  TN_TRY
  Message::DefaultMessenger()->ChangePrinters().Clear();
  occ::handle<TDocStd_Document> doc = new_doc();
  if (iges) {
    IGESCAFControl_Reader r;
    r.SetNameMode(true); r.SetColorMode(true);
    if (r.ReadFile(path) != IFSelect_RetDone) TN_FAIL("the IGES file could not be read");
    if (!r.Transfer(doc)) TN_FAIL("the IGES file has no usable geometry");
  } else {
    STEPCAFControl_Reader r;
    r.SetNameMode(true); r.SetColorMode(true);
    if (r.ReadFile(path) != IFSelect_RetDone) TN_FAIL("the STEP file could not be read");
    if (!r.Transfer(doc)) TN_FAIL("the STEP file has no usable geometry");
  }
  Reader rd;
  rd.st = XCAFDoc_DocumentTool::ShapeTool(doc->Main());
  rd.ct = XCAFDoc_DocumentTool::ColorTool(doc->Main());
  NCollection_Sequence<TDF_Label> free_;
  rd.st->GetFreeShapes(free_);
  std::string o = "[";
  for (int i = 1; i <= free_.Length(); i++) { if (i > 1) o += ','; rd.node(o, free_.Value(i), 0); }
  o += "]";
  *n = rd.shapes.size();
  *out = (TnShape**)malloc(sizeof(TnShape*) * (rd.shapes.size() + 1));
  for (size_t i = 0; i < rd.shapes.size(); i++) (*out)[i] = rd.shapes[i];
  XCAFApp_Application::GetApplication()->Close(doc);
  return tn_dup(o);
  TN_CATCH(nullptr)
}

// nodes: parent[i] < i or -1; shapes[i] may be NULL for a pure assembly node; the same pointer may repeat (shared part)
int tn_write_cad(const char* path, int iges, const TnShape* const* shapes, const char* const* names, const double* colors, const double* xf, const int* parent, int n) {
  std::lock_guard<std::mutex> g(g_io);
  TN_TRY
  Message::DefaultMessenger()->ChangePrinters().Clear();
  occ::handle<TDocStd_Document> doc = new_doc();
  occ::handle<XCAFDoc_ShapeTool> st = XCAFDoc_DocumentTool::ShapeTool(doc->Main());
  occ::handle<XCAFDoc_ColorTool> ct = XCAFDoc_DocumentTool::ColorTool(doc->Main());
  XCAFDoc_ShapeTool::SetAutoNaming(false);
  std::vector<TDF_Label> def(n);
  std::map<const TnShape*, TDF_Label> parts;
  auto nm = [&](const TDF_Label& l, const char* s) { TDataStd_Name::Set(l, TCollection_ExtendedString(s, true)); };
  for (int i = 0; i < n; i++) {
    if (shapes[i]) {
      auto it = parts.find(shapes[i]);
      if (it == parts.end()) {
        def[i] = st->AddShape(shapes[i]->s, false);
        nm(def[i], names[i]);
        if (colors[3 * i] >= 0) ct->SetColor(def[i], Quantity_Color(colors[3 * i], colors[3 * i + 1], colors[3 * i + 2], Quantity_TOC_sRGB), XCAFDoc_ColorSurf);
        parts[shapes[i]] = def[i];
      } else def[i] = it->second;
    } else { def[i] = st->NewShape(); nm(def[i], names[i]); }
    if (parent[i] >= 0) {
      const double* m = xf + 12 * i;
      gp_Trsf t; t.SetValues(m[0], m[1], m[2], m[3], m[4], m[5], m[6], m[7], m[8], m[9], m[10], m[11]);
      TDF_Label c = st->AddComponent(def[parent[i]], def[i], TopLoc_Location(t));
      nm(c, names[i]);
    }
  }
  st->UpdateAssemblies();
  bool ok;
  if (iges) {
    IGESControl_Controller::Init();
    IGESCAFControl_Writer w; w.SetColorMode(true); w.SetNameMode(true);
    ok = w.Transfer(doc) && w.Write(path);
  } else {
    STEPControl_Controller::Init();
    Interface_Static::SetIVal("write.surfacecurve.mode", 1);
    Interface_Static::SetCVal("write.step.schema", "AP214IS");
    STEPCAFControl_Writer w; w.SetColorMode(true); w.SetNameMode(true);
    ok = w.Transfer(doc, STEPControl_AsIs) && w.Write(path) == IFSelect_RetDone;
  }
  XCAFApp_Application::GetApplication()->Close(doc);
  if (!ok) { tn_set_error("the file could not be written"); return 0; }
  return 1;
  TN_CATCH(0)
}

// ---- drawing -------------------------------------------------------------------------------
static void edge2d(std::string& o, const TopoDS_Edge& e, double tol, bool& first, const char* kind) {
  BRepAdaptor_Curve c(e);
  double u0 = c.FirstParameter(), u1 = c.LastParameter();
  if (!std::isfinite(u0) || !std::isfinite(u1) || u1 - u0 < 1e-12) return;
  if (!first) o += ','; first = false;
  o += "{\"k\":\""; o += kind; o += "\",";
  auto pt = [&](const gp_Pnt& p) { tn_jnum(o, p.X()); o += ','; tn_jnum(o, p.Y()); };
  if (c.GetType() == GeomAbs_Line) { o += "\"t\":\"line\",\"p\":["; pt(c.Value(u0)); o += ','; pt(c.Value(u1)); o += "]}"; return; }
  if (c.GetType() == GeomAbs_Circle) {
    gp_Circ k = c.Circle();
    if (std::fabs(std::fabs(k.Axis().Direction().Z()) - 1) < 1e-6) {
      bool full = std::fabs(u1 - u0 - 2 * M_PI) < 1e-6;
      o += full ? "\"t\":\"circle\",\"p\":[" : "\"t\":\"arc\",\"p\":[";
      pt(k.Location()); o += ','; tn_jnum(o, k.Radius());
      if (!full) {
        gp_Pnt a = c.Value(u0), b = c.Value(u1);
        double a0 = std::atan2(a.Y() - k.Location().Y(), a.X() - k.Location().X()), a1 = std::atan2(b.Y() - k.Location().Y(), b.X() - k.Location().X());
        if (k.Axis().Direction().Z() < 0) std::swap(a0, a1);
        while (a1 <= a0 + 1e-12) a1 += 2 * M_PI;
        o += ','; tn_jnum(o, a0); o += ','; tn_jnum(o, a1);
      }
      o += "]}"; return;
    }
  }
  GCPnts_TangentialDeflection d(c, 0.15, tol);
  o += "\"t\":\"poly\",\"p\":[";
  for (int i = 1; i <= d.NbPoints(); i++) { if (i > 1) o += ','; pt(d.Value(i)); }
  o += "]}";
}

char* tn_hlr(const TnShape* const* l, int n, const double fr[12], double tol) {
  TN_TRY
  // frame: z towards the viewer, x to the right
  gp_Ax3 f = tn_ax3(fr);
  occ::handle<HLRBRep_Algo> h = new HLRBRep_Algo;
  for (int i = 0; i < n; i++) h->Add(l[i]->s);
  h->Projector(HLRAlgo_Projector(f.Ax2()));
  h->Update();
  h->Hide();
  HLRBRep_HLRToShape s(h);
  std::string o = "["; bool first = true;
  auto put = [&](TopoDS_Shape c, const char* k) {
    if (c.IsNull()) return;
    BRepLib::BuildCurves3d(c);
    for (TopExp_Explorer ex(c, TopAbs_EDGE); ex.More(); ex.Next()) edge2d(o, TopoDS::Edge(ex.Current()), tol, first, k);
  };
  put(s.VCompound(), "visible");
  put(s.OutLineVCompound(), "visible");
  put(s.Rg1LineVCompound(), "smooth");
  put(s.HCompound(), "hidden");
  put(s.OutLineHCompound(), "hidden");
  o += "]";
  return tn_dup(o);
  TN_CATCH(nullptr)
}

char* tn_section(const TnShape* t, const double pl[12], double tol) {
  TN_TRY
  gp_Ax3 f = tn_ax3(pl);
  BRepAlgoAPI_Section sec(t->s, gp_Pln(f), false);
  sec.ComputePCurveOn1(false); sec.Approximation(true);
  sec.Build();
  if (!sec.IsDone()) TN_FAIL("section failed");
  gp_Trsf tr; tr.SetTransformation(f);
  TopoDS_Shape s = sec.Shape().Moved(TopLoc_Location(tr));
  std::string o = "["; bool first = true;
  for (TopExp_Explorer ex(s, TopAbs_EDGE); ex.More(); ex.Next()) edge2d(o, TopoDS::Edge(ex.Current()), tol, first, "section");
  o += "]";
  return tn_dup(o);
  TN_CATCH(nullptr)
}

// The curves where a plane cuts a shape, in the plane's coordinates, as JSON in the form of `Curve` on the Rust side:
// lines, circles and arcs exactly, every other curve as a B-spline (sketch geometry `ref` with `mode: intersection`).
char* tn_section_curves(const TnShape* t, const double pl[12]) {
  TN_TRY
  gp_Ax3 f = tn_ax3(pl);
  BRepAlgoAPI_Section sec(t->s, gp_Pln(f), false);
  sec.ComputePCurveOn1(false); sec.Approximation(true);
  sec.Build();
  if (!sec.IsDone()) TN_FAIL("section failed");
  gp_Trsf tr; tr.SetTransformation(f);
  TopoDS_Shape s = sec.Shape().Moved(TopLoc_Location(tr));
  std::string o = "["; bool first = true;
  auto pt = [&](double x, double y) { o += '['; tn_jnum(o, x); o += ','; tn_jnum(o, y); o += ']'; };
  for (TopExp_Explorer ex(s, TopAbs_EDGE); ex.More(); ex.Next()) {
    const TopoDS_Edge& e = TopoDS::Edge(ex.Current());
    if (BRep_Tool::Degenerated(e)) continue;
    BRepAdaptor_Curve c(e);
    double u0 = c.FirstParameter(), u1 = c.LastParameter();
    if (!std::isfinite(u0) || !std::isfinite(u1) || u1 - u0 < 1e-12) continue;
    if (!first) o += ','; first = false;
    if (c.GetType() == GeomAbs_Line) {
      gp_Pnt a = c.Value(u0), b = c.Value(u1);
      o += "{\"t\":\"line\",\"a\":"; pt(a.X(), a.Y()); o += ",\"b\":"; pt(b.X(), b.Y()); o += '}';
      continue;
    }
    if (c.GetType() == GeomAbs_Circle && std::fabs(std::fabs(c.Circle().Axis().Direction().Z()) - 1) < 1e-6) {
      gp_Circ k = c.Circle();
      gp_Pnt m = k.Location();
      bool full = std::fabs(u1 - u0 - 2 * M_PI) < 1e-6;
      o += full ? "{\"t\":\"circle\",\"c\":" : "{\"t\":\"arc\",\"c\":"; pt(m.X(), m.Y());
      o += ",\"r\":"; tn_jnum(o, k.Radius());
      if (!full) {
        gp_Pnt a = c.Value(u0), b = c.Value(u1);
        double a0 = std::atan2(a.Y() - m.Y(), a.X() - m.X()), a1 = std::atan2(b.Y() - m.Y(), b.X() - m.X());
        if (k.Axis().Direction().Z() < 0) std::swap(a0, a1);
        while (a1 <= a0 + 1e-12) a1 += 2 * M_PI;
        o += ",\"a0\":"; tn_jnum(o, a0); o += ",\"a1\":"; tn_jnum(o, a1);
      }
      o += '}';
      continue;
    }
    double f0, f1;
    occ::handle<Geom_Curve> g = BRep_Tool::Curve(e, f0, f1);
    if (g.IsNull()) { tn_set_error("a section edge has no curve"); return nullptr; }
    occ::handle<Geom_BSplineCurve> b = GeomConvert::CurveToBSplineCurve(new Geom_TrimmedCurve(g, f0, f1));
    o += "{\"t\":\"bspline\",\"degree\":"; o += std::to_string(b->Degree()); o += ",\"poles\":[";
    for (int i = 1; i <= b->NbPoles(); i++) { if (i > 1) o += ','; gp_Pnt p = b->Pole(i); pt(p.X(), p.Y()); }
    o += "],\"weights\":[";
    if (b->IsRational()) for (int i = 1; i <= b->NbPoles(); i++) { if (i > 1) o += ','; tn_jnum(o, b->Weight(i)); }
    o += "],\"knots\":[";
    bool k1 = true;
    for (int i = 1; i <= b->NbKnots(); i++) for (int j = 0; j < b->Multiplicity(i); j++) { if (!k1) o += ','; k1 = false; tn_jnum(o, b->Knot(i)); }
    o += "]}";
  }
  o += "]";
  return tn_dup(o);
  TN_CATCH(nullptr)
}

} // extern C
