"""Export to Tenon: saves the open Fusion design with its timeline as an open JSON file.

Install: in Fusion press Shift+S (Scripts and Add-Ins), press +, choose this folder, then Run.
The script only reads the design. It writes NAME.json and, next to it, NAME_steps/ with a STEP file for every
feature that the JSON cannot describe. Import the JSON in Tenon: sketches, parameters and features stay editable.

Format: the "reconstruction" layout of the Fusion 360 Gallery dataset, extended with user parameters,
expressions, occurrences and more feature types. Lengths are centimetres, angles radians, as in the Fusion API.
"""
import json
import os
import re
import traceback

import adsk.core
import adsk.fusion

app = adsk.core.Application.get()


def p3(p):
    return {"type": "Point3D", "x": p.x, "y": p.y, "z": p.z}


def v3(v):
    return {"type": "Vector3D", "x": v.x, "y": v.y, "z": v.z}


def par(p):
    """A model parameter with its expression, so that user parameters keep driving the model."""
    return None if p is None else {"value": p.value, "expression": p.expression, "name": p.name}


def xform(m):
    o, x, y, z = m.getAsCoordinateSystem()
    return {"origin": p3(o), "x_axis": v3(x), "y_axis": v3(y), "z_axis": v3(z)}


def safe(f, default=None):
    """The API raises for properties that do not apply to a particular feature."""
    try:
        return f()
    except Exception:
        return default


def token(e):
    return e.entityToken


# ---------------------------------------------------------------- sketches

CONSTRAINTS = {
    "HorizontalConstraint": ["line"], "VerticalConstraint": ["line"],
    "HorizontalPointsConstraint": ["pointOne", "pointTwo"], "VerticalPointsConstraint": ["pointOne", "pointTwo"],
    "ParallelConstraint": ["lineOne", "lineTwo"], "PerpendicularConstraint": ["lineOne", "lineTwo"],
    "CollinearConstraint": ["lineOne", "lineTwo"], "CoincidentConstraint": ["point", "entity"],
    "ConcentricConstraint": ["entityOne", "entityTwo"], "EqualConstraint": ["curveOne", "curveTwo"],
    "TangentConstraint": ["curveOne", "curveTwo"], "MidPointConstraint": ["point", "midPointCurve"],
    "SymmetryConstraint": ["entityOne", "entityTwo", "symmetryLine"],
}
DIMENSIONS = {
    "SketchLinearDimension": ["entityOne", "entityTwo"], "SketchOffsetDimension": ["line", "entityTwo"],
    "SketchDiameterDimension": ["entity"], "SketchRadialDimension": ["entity"], "SketchAngularDimension": ["lineOne", "lineTwo"],
}


def snake(s):
    return re.sub(r"(?<!^)([A-Z])", r"_\1", s).lower()


def kind(o):
    return o.objectType.split("::")[-1]


def curve(c):
    t = kind(c)
    d = {"type": t, "construction_geom": c.isConstruction, "reference": c.isReference, "fixed": c.isFixed}
    pt = lambda n: token(getattr(c, n))
    if t == "SketchLine":
        d.update(start_point=pt("startSketchPoint"), end_point=pt("endSketchPoint"))
    elif t == "SketchCircle":
        d.update(center_point=pt("centerSketchPoint"), radius=c.radius)
    elif t == "SketchArc":
        d.update(center_point=pt("centerSketchPoint"), start_point=pt("startSketchPoint"), end_point=pt("endSketchPoint"), radius=c.radius)
        # the modeller stores arcs counter-clockwise around the sketch normal
        if c.geometry.normal.z < 0:
            d["start_point"], d["end_point"] = d["end_point"], d["start_point"]
    elif t == "SketchEllipse":
        g = c.geometry
        d.update(center_point=pt("centerSketchPoint"), major_axis=v3(g.majorAxis), major_axis_radius=g.majorRadius, minor_axis_radius=g.minorRadius)
    else:
        g = safe(lambda: c.geometry if t != "SketchConicCurve" else c.geometry)
        ok, poles, degree, knots, rational, weights, periodic = g.getData()
        d.update(type="SketchFittedSpline", degree=degree, knots=list(knots), control_points=[p3(p) for p in poles])
        if rational:
            d["weights"] = list(weights)
        s, e = safe(lambda: c.startSketchPoint), safe(lambda: c.endSketchPoint)
        if s and e:
            d.update(start_point=token(s), end_point=token(e))
    return d


def sketch(s):
    curves = {}
    for c in s.sketchCurves:
        x = safe(lambda: curve(c))
        if x:
            curves[token(c)] = x
    cons, dims = {}, {}
    for i, c in enumerate(s.geometricConstraints):
        f = CONSTRAINTS.get(kind(c))
        if f:
            x = safe(lambda: dict({"type": kind(c)}, **{snake(k): token(getattr(c, k)) for k in f}))
            if x:
                cons[str(i)] = x
    for i, c in enumerate(s.sketchDimensions):
        f = DIMENSIONS.get(kind(c))
        if f:
            x = safe(lambda: dict({"type": kind(c), "is_driving": c.isDriving, "parameter": par(c.parameter)}, **{snake(k): token(getattr(c, k)) for k in f}))
            if x:
                if kind(c) == "SketchLinearDimension":
                    o = c.orientation
                    D = adsk.fusion.DimensionOrientations
                    x["orientation"] = {D.HorizontalDimensionOrientation: "HorizontalDimensionOrientation", D.VerticalDimensionOrientation: "VerticalDimensionOrientation"}.get(o, "AlignedDimensionOrientation")
                dims[str(i)] = x
    profiles = {}
    for i, p in enumerate(s.profiles):
        a = p.areaProperties(adsk.fusion.CalculationAccuracy.HighCalculationAccuracy)
        loops = [{"is_outer": l.isOuter, "profile_curves": [{"curve": token(c.sketchEntity)} for c in l.profileCurves]} for l in p.profileLoops]
        profiles[str(i)] = {"loops": loops, "properties": {"area": a.area, "centroid": p3(a.centroid)}}
    plane = safe(lambda: kind(s.referencePlane), "")
    return {"points": {token(p): p3(p.geometry) for p in s.sketchPoints}, "curves": curves, "constraints": cons, "dimensions": dims,
            "profiles": profiles, "transform": xform(s.transform), "reference_plane": {"type": plane}}


def profile_refs(prof):
    """Which profiles of which sketches a feature uses. Matched by area and position, tokens of profiles change."""
    items = list(prof) if isinstance(prof, adsk.core.ObjectCollection) else [prof]
    out = []
    for p in items:
        p = adsk.fusion.Profile.cast(p)
        if not p:
            raise ValueError("not a sketch profile")
        a = p.areaProperties()
        sk = p.parentSketch
        best = min(range(sk.profiles.count), key=lambda i: abs(sk.profiles.item(i).areaProperties().area - a.area) + sk.profiles.item(i).areaProperties().centroid.distanceTo(a.centroid))
        out.append({"sketch": token(sk), "profile": str(best)})
    return out


# ---------------------------------------------------------------- features

O = adsk.fusion.FeatureOperations
OPS = {O.NewBodyFeatureOperation: "NewBodyFeatureOperation", O.JoinFeatureOperation: "JoinFeatureOperation", O.CutFeatureOperation: "CutFeatureOperation", O.IntersectFeatureOperation: "IntersectFeatureOperation", O.NewComponentFeatureOperation: "NewBodyFeatureOperation"}


def extent(e):
    t = kind(e)
    d = {"type": t}
    if t == "DistanceExtentDefinition":
        d["distance"] = par(e.distance)
    elif t == "SymmetricExtentDefinition":
        d.update(distance=par(e.distance), is_full_length=e.isFullLength)
    elif t == "ToEntityExtentDefinition":
        f = adsk.fusion.BRepFace.cast(e.entity)
        if not f:
            raise ValueError("ends at something that is not a face")
        d["point_on_entity"] = p3(f.pointOnFace)
    return d


def edge(e):
    ok, a, b = e.evaluator.getParameterExtents()
    ok, length = e.evaluator.getLengthAtParameter(a, b)
    ok, m = e.evaluator.getParameterAtLength(a, length / 2)
    ok, p = e.evaluator.getPointAtParameter(m)
    return {"point": p3(p), "length": length}


def axis(a):
    g = safe(lambda: a.geometry) or a
    if hasattr(a, "worldGeometry"):  # a sketch line
        s, e = a.worldGeometry.startPoint, a.worldGeometry.endPoint
        d = s.vectorTo(e)
        d.normalize()
        return {"origin": p3(s), "direction": v3(d)}
    if hasattr(g, "direction"):
        return {"origin": p3(g.origin), "direction": v3(g.direction)}
    if hasattr(g, "axis"):
        return {"origin": p3(g.origin), "direction": v3(g.axis)}
    s, e = g.startPoint, g.endPoint
    d = s.vectorTo(e)
    d.normalize()
    return {"origin": p3(s), "direction": v3(d)}


def names(col):
    return [f.name for f in col if hasattr(f, "name")]


def feature(f, before):
    """`before` reads geometry that the feature consumes: the timeline marker stands in front of it."""
    t = kind(f)
    d = {}
    if t == "ExtrudeFeature":
        E = adsk.fusion.FeatureExtentTypes
        d.update(profiles=profile_refs(f.profile), operation=OPS[f.operation])
        d["extent_type"] = {E.TwoSidesFeatureExtentType: "TwoSidesFeatureExtentType", E.SymmetricFeatureExtentType: "SymmetricFeatureExtentType"}.get(f.extentType, "OneSideFeatureExtentType")
        d["extent_one"] = extent(f.extentOne if f.extentType != E.SymmetricFeatureExtentType else f.symmetricExtent)
        d["extent_one"]["taper_angle"] = par(safe(lambda: f.taperAngleOne))
        if f.extentType == E.TwoSidesFeatureExtentType:
            d["extent_two"] = extent(f.extentTwo)
        so = f.startExtent
        d["start_extent"] = {"type": kind(so)}
        if kind(so) == "OffsetStartDefinition":
            d["start_extent"]["offset"] = par(so.offset)
        elif kind(so) == "FromEntityStartDefinition":
            raise ValueError("starts at another object")
    elif t == "RevolveFeature":
        e = f.extentDefinition
        d.update(profiles=profile_refs(f.profile), operation=OPS[f.operation], axis=axis(f.axis))
        if kind(e) != "AngleExtentDefinition":
            raise ValueError("ends at another object")
        d.update(angle=par(e.angle), symmetric=e.isSymmetric)
    elif t == "FilletFeature":
        d["edge_sets"] = before(lambda: [{"edges": [edge(e) for e in s.edges], "radius": par(s.radius)} for s in f.edgeSets])
    elif t == "ChamferFeature":
        def sets():
            out = []
            for s in f.edgeSets:
                x = {"edges": [edge(e) for e in s.edges]}
                k = kind(s)
                if k == "EqualDistanceChamferEdgeSet":
                    x["distance"] = par(s.distance)
                elif k == "TwoDistancesChamferEdgeSet":
                    x.update(distance=par(s.distanceOne), distance_two=par(s.distanceTwo))
                else:
                    x.update(distance=par(s.distance), angle=par(s.angle))
                out.append(x)
            return out
        d["edge_sets"] = before(sets)
    elif t == "ShellFeature":
        d["faces_removed"] = before(lambda: [{"point": p3(q.pointOnFace)} for q in f.inputEntities if adsk.fusion.BRepFace.cast(q)])
        d.update(thickness_inside=par(safe(lambda: f.insideThickness)), thickness_outside=par(safe(lambda: f.outsideThickness)))
    elif t == "HoleFeature":
        H = adsk.fusion.HoleTypes
        d.update(hole_type={H.CounterboreHoleType: "counterbore", H.CountersinkHoleType: "countersink"}.get(f.holeType, "simple"), diameter=par(f.holeDiameter), tip_angle=par(safe(lambda: f.tipAngle)), direction=v3(f.direction), positions=[p3(f.position)])
        e = f.extentDefinition
        d["depth"] = par(e.distance) if kind(e) == "DistanceExtentDefinition" else None
        if d["hole_type"] == "counterbore":
            d.update(counterbore_diameter=par(f.counterboreDiameter), counterbore_depth=par(f.counterboreDepth))
        elif d["hole_type"] == "countersink":
            d.update(countersink_diameter=par(f.countersinkDiameter), countersink_angle=par(f.countersinkAngle))
    elif t == "MirrorFeature":
        g = safe(lambda: f.mirrorPlane.geometry)
        d.update(features=names(f.inputEntities), plane={"origin": p3(g.origin), "normal": v3(g.normal)})
    elif t == "RectangularPatternFeature":
        S = adsk.fusion.PatternDistanceType
        d.update(features=names(f.inputEntities), direction_one=axis(f.directionOneEntity)["direction"], quantity_one=par(f.quantityOne), distance_one=par(f.distanceOne),
                 distance_type="spacing" if f.patternDistanceType == S.SpacingPatternDistanceType else "extent", symmetric_one=f.isSymmetricInDirectionOne)
        if f.quantityTwo and f.quantityTwo.value > 1:
            d.update(direction_two=axis(f.directionTwoEntity)["direction"], quantity_two=par(f.quantityTwo), distance_two=par(f.distanceTwo))
    elif t == "CircularPatternFeature":
        d.update(features=names(f.inputEntities), axis=axis(f.axis), quantity=par(f.quantity), total_angle=par(f.totalAngle))
    elif t == "CombineFeature":
        body = lambda b: {"volume": b.volume, "center_of_mass": p3(b.physicalProperties.centerOfMass)}
        d.update(before(lambda: {"target": body(f.targetBody), "tools": [body(b) for b in f.toolBodies]}), operation=OPS[f.operation], keep_tools=f.isKeepToolBodies)
    elif t == "ConstructionPlane":
        g = f.geometry
        d["plane"] = {"origin": p3(g.origin), "normal": v3(g.normal), "u_direction": v3(g.uDirection)}
    else:
        raise ValueError("not described by the format")
    return d


def volume(comp):
    return sum(b.volume for b in comp.bRepBodies if b.isSolid)


# ---------------------------------------------------------------- the design

def export(design, folder, name, progress):
    tl = design.timeline
    steps = os.path.join(folder, name + "_steps")
    comps = {}
    order = []

    def comp_of(c):
        k = c.id
        if k not in comps:
            comps[k] = {"id": k, "name": c.name, "root": c == design.rootComponent, "timeline": [], "entities": {}, "properties": {"volume": 0.0}}
            order.append(c)
        return comps[k]

    items = []
    for i in range(tl.count):
        t = tl.item(i)
        if t.isGroup:
            continue
        items.append(t)
    end = tl.markerPosition
    for n, t in enumerate(items):
        progress.progressValue = int(100 * n / max(1, len(items)))
        adsk.doEvents()
        if progress.wasCancelled:
            break
        e = safe(lambda: t.entity)
        if e is None or t.index >= end:
            continue
        k = kind(e)
        owner = safe(lambda: e.parentComponent) or design.rootComponent
        if k in ("Occurrence", "Joint", "AsBuiltJoint", "JointOrigin", "Snapshot", "Canvas"):
            continue
        c = comp_of(owner)
        d = {"name": safe(lambda: e.name, k), "type": k, "suppressed": t.isSuppressed}
        key = token(e)
        if not t.isSuppressed:
            def before(f):
                # edges that a fillet consumes exist only while the marker stands in front of it
                t.rollTo(True)
                try:
                    return f()
                finally:
                    tl.markerPosition = end
            try:
                if k == "Sketch":
                    t.rollTo(False)
                    d.update(sketch(e))
                else:
                    d.update(feature(e, before))
                    t.rollTo(False)
                    d["volume_after"] = volume(owner)
            except Exception as x:
                d["not_described"] = str(x)
                if k != "Sketch" and not k.startswith("Construction"):
                    t.rollTo(False)
                    d["volume_after"] = volume(owner)
                    os.makedirs(steps, exist_ok=True)
                    f = "%03d.step" % t.index
                    m = design.exportManager
                    if m.execute(m.createSTEPExportOptions(os.path.join(steps, f), owner)):
                        d["step"] = name + "_steps/" + f
        c["entities"][key] = d
        c["timeline"].append({"index": t.index, "entity": key})
    tl.markerPosition = end
    for c in order:
        comps[c.id]["properties"]["volume"] = volume(c)

    occ = []

    def walk(parent, items):
        for o in items:
            comp_of(o.component)
            occ.append({"component": o.component.id, "parent": parent.id, "name": o.name.split(":")[0], "transform": xform(o.transform2), "grounded": o.isGrounded})
    seen = set()

    def tree(c):
        if c.id in seen:
            return
        seen.add(c.id)
        walk(c, c.occurrences)
        for o in c.occurrences:
            tree(o.component)
    tree(design.rootComponent)
    comp_of(design.rootComponent)
    for c in order:
        comps[c.id]["properties"]["volume"] = volume(c)
    return {
        "tenon_fusion": 1, "name": design.rootComponent.name, "units": "cm", "fusion": app.version,
        "parameters": [{"name": p.name, "expression": p.expression, "unit": p.unit, "value": p.value, "comment": p.comment} for p in design.userParameters],
        "components": [comps[c.id] for c in order], "occurrences": occ,
    }


def run(context):
    ui = app.userInterface
    progress = None
    try:
        design = adsk.fusion.Design.cast(app.activeProduct)
        if not design:
            ui.messageBox("Open a design first.")
            return
        if design.designType != adsk.fusion.DesignTypes.ParametricDesignType:
            ui.messageBox("This design has no timeline (direct modelling). Export STEP instead and use Recognize Features in Tenon.")
            return
        dlg = ui.createFileDialog()
        dlg.title, dlg.filter = "Export to Tenon", "Tenon exchange (*.json)"
        dlg.initialFilename = re.sub(r"[^\w\- ]", "_", design.rootComponent.name) + ".json"
        if dlg.showSave() != adsk.core.DialogResults.DialogOK:
            return
        folder, file = os.path.split(dlg.filename)
        progress = ui.createProgressDialog()
        progress.show("Export to Tenon", "Reading the timeline: %p %", 0, 100)
        data = export(design, folder, os.path.splitext(file)[0], progress)
        progress.hide()
        with open(dlg.filename, "w", encoding="utf-8") as f:
            json.dump(data, f)
        feats = [e for c in data["components"] for e in c["entities"].values()]
        odd = [e["name"] for e in feats if "not_described" in e]
        ui.messageBox("%d steps saved.%s" % (len(feats), "" if not odd else "\nAs plain geometry: " + ", ".join(odd[:20])))
    except Exception:
        if progress:
            progress.hide()
        ui.messageBox("Export failed:\n" + traceback.format_exc())
