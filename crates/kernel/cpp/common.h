#pragma once
#include "shim.h"
#include <BRep_Builder.hxx>
#include <BRep_Tool.hxx>
#include <NCollection_DataMap.hxx>
#include <NCollection_IndexedDataMap.hxx>
#include <NCollection_IndexedMap.hxx>
#include <NCollection_List.hxx>
#include <NCollection_Map.hxx>
#include <Standard_Failure.hxx>
#include <TopAbs.hxx>
#include <TopExp.hxx>
#include <TopExp_Explorer.hxx>
#include <TopTools_ShapeMapHasher.hxx>
#include <TopoDS.hxx>
#include <TopoDS_Compound.hxx>
#include <TopoDS_Edge.hxx>
#include <TopoDS_Face.hxx>
#include <TopoDS_Iterator.hxx>
#include <TopoDS_Shape.hxx>
#include <TopoDS_Solid.hxx>
#include <TopoDS_Vertex.hxx>
#include <TopoDS_Wire.hxx>
#include <gp_Ax1.hxx>
#include <gp_Ax2.hxx>
#include <gp_Ax3.hxx>
#include <gp_Pln.hxx>
#include <gp_Pnt.hxx>
#include <gp_Trsf.hxx>
#include <string>
#include <vector>

using ShapeList = NCollection_List<TopoDS_Shape>;
using ShapeMap = NCollection_IndexedMap<TopoDS_Shape, TopTools_ShapeMapHasher>;
using AncMap = NCollection_IndexedDataMap<TopoDS_Shape, ShapeList, TopTools_ShapeMapHasher>;
using NameMap = NCollection_DataMap<TopoDS_Shape, std::string, TopTools_ShapeMapHasher>;

struct TnShape {
  TopoDS_Shape s;
  NameMap names;
};

void tn_set_error(const std::string&);
char* tn_dup(const std::string&);
gp_Ax3 tn_ax3(const double f[12]); // origin, x dir, y dir, z dir (12 doubles)
void tn_jnum(std::string& o, double v);
void tn_jstr(std::string& o, const std::string& v);

#define TN_TRY try {
#define TN_CATCH(ret)                                                                              \
  }                                                                                                \
  catch (Standard_Failure const& e) {                                                              \
    const char* m = e.what();                                                                      \
    tn_set_error(m && *m ? std::string("geometry kernel: ") + m : "geometry kernel failure");      \
    return ret;                                                                                    \
  }                                                                                                \
  catch (std::exception const& e) {                                                                \
    tn_set_error(std::string("kernel exception: ") + e.what());                                    \
    return ret;                                                                                    \
  }                                                                                                \
  catch (...) {                                                                                    \
    tn_set_error("unknown kernel exception");                                                      \
    return ret;                                                                                    \
  }
#define TN_FAIL(msg)                                                                               \
  do {                                                                                             \
    tn_set_error(msg);                                                                             \
    return nullptr;                                                                                \
  } while (0)
