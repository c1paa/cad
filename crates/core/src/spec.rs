//! Catalogue of feature types. One table drives validation, the agent documentation and the dialogs of the interface.
use serde::Serialize;
use serde_json::{json, Map, Value};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Ty {
    Length,
    Angle,
    Number,
    Int,
    Bool,
    Text,
    Enum,
    /// sketch or flat faces
    Profile,
    Regions,
    Sketch,
    Plane,
    Axis,
    Point,
    /// [x, y, z] of lengths
    Vec,
    Faces,
    Edges,
    Bodies,
    Features,
    Any,
}

#[derive(Clone, Copy, Debug, Serialize)]
pub struct Param {
    pub name: &'static str,
    #[serde(rename = "type")]
    pub ty: Ty,
    pub label: &'static str,
    /// JSON text; empty when there is no default
    pub default: &'static str,
    pub required: bool,
    #[serde(skip_serializing_if = "str::is_empty")]
    pub options: &'static str,
    pub doc: &'static str,
    /// shown only when another parameter has one of these values: "extent=blind,symmetric"
    #[serde(skip_serializing_if = "str::is_empty")]
    pub when: &'static str,
}

#[derive(Clone, Copy, Debug, Serialize)]
pub struct Spec {
    #[serde(rename = "type")]
    pub ty: &'static str,
    pub label: &'static str,
    pub group: &'static str,
    pub doc: &'static str,
    pub params: &'static [Param],
    /// JSON example of params
    pub example: &'static str,
}

const fn p(name: &'static str, ty: Ty, label: &'static str, default: &'static str, doc: &'static str) -> Param {
    Param { name, ty, label, default, required: false, options: "", doc, when: "" }
}
const fn req(name: &'static str, ty: Ty, label: &'static str, doc: &'static str) -> Param {
    Param { name, ty, label, default: "", required: true, options: "", doc, when: "" }
}
const fn en(name: &'static str, label: &'static str, options: &'static str, default: &'static str, doc: &'static str) -> Param {
    Param { name, ty: Ty::Enum, label, default, required: false, options, doc, when: "" }
}
const fn when(q: Param, when: &'static str) -> Param {
    Param { when, ..q }
}

const OP: Param = en("op", "Operation", "join,cut,intersect,new", "", "join adds to existing bodies, cut removes, new starts a separate body. Default: join, or new when there is no body yet");
const TARGETS: Param = p("targets", Ty::Bodies, "Bodies", "", "bodies to change; default: every body the tool touches");
const PROFILE: Param = req("profile", Ty::Profile, "Profile", "sketch id or name, or a flat face reference");
const REGIONS: Param = p("regions", Ty::Regions, "Regions", "\"outer\"", "which closed regions of the sketch: \"outer\" (filled outlines with their holes), \"all\", a list of [x,y] points inside the wanted regions, or {\"bounded_by\":[\"e1\",...]}");

pub static SPECS: &[Spec] = &[
    Spec {
        ty: "sketch", label: "Sketch", group: "create",
        doc: "2D drawing on a plane or a flat face. Use the sketch tools to fill it. On a face, coordinates are the projection of the model origin, so they match the model.",
        params: &[req("plane", Ty::Plane, "Plane", "XY (top view), XZ (front view, x right, z up), YZ (right view), a datum plane, or a flat face"), p("offset", Ty::Length, "Offset", "0", "moves the sketch along the plane normal")],
        example: r#"{"plane":"XY"}"#,
    },
    Spec {
        ty: "extrude", label: "Extrude", group: "create",
        doc: "Pushes a profile along its normal. Positive distance goes out of the plane or face; a cut on a face goes into the body by itself.",
        params: &[
            PROFILE, REGIONS,
            en("extent", "Extent", "blind,symmetric,two_sides,through,to,next,to_body", "\"blind\"", "blind: one distance; symmetric: distance is the total, centred on the plane; through: all the way; to: up to a face; next: up to the next body in front (a join stops where it first meets material, a cut goes through the first layer of material and stops where the whole profile is out of it); to_body: up to the surface of the body to_body, the end takes its shape"),
            when(p("distance", Ty::Length, "Distance", "10", "length of the extrusion; negative reverses it"), "extent=blind,symmetric,two_sides"),
            when(p("distance2", Ty::Length, "Second distance", "10", "length on the other side"), "extent=two_sides"),
            when(p("to", Ty::Faces, "Up to face", "", "face that stops the extrusion"), "extent=to"),
            when(p("to_body", Ty::Bodies, "Up to body", "", "body whose surface stops the extrusion; it may be a reference copied from the assembly"), "extent=to_body"),
            when(p("offset", Ty::Length, "End offset", "0", "moves the end along the extrusion: positive goes past the face or body, negative stops short of it"), "extent=to,next,to_body"),
            p("reverse", Ty::Bool, "Reverse", "false", "go the other way"),
            p("taper", Ty::Angle, "Taper", "0", "draft angle: positive widens along the way, negative narrows"),
            p("start", Ty::Length, "Start offset", "0", "gap between the sketch plane and the start"),
            p("require_overlap", Ty::Bool, "Require solid overlap", "false", "set for new and edited intersections; legacy extrusions without this parameter keep their original result"),
            OP, TARGETS,
        ],
        example: r#"{"profile":"f1","distance":"height","op":"join"}"#,
    },
    Spec {
        ty: "revolve", label: "Revolve", group: "create",
        doc: "Turns a profile about an axis. The profile has to lie on one side of the axis.",
        params: &[
            PROFILE, REGIONS, req("axis", Ty::Axis, "Axis", "X, Y, Z, a sketch line such as f1.e2, a datum axis, an edge or a cylindrical face"),
            p("angle", Ty::Angle, "Angle", "360", "degrees"), p("symmetric", Ty::Bool, "Symmetric", "false", "half of the angle to each side"), p("reverse", Ty::Bool, "Reverse", "false", ""),
            OP, TARGETS,
        ],
        example: r#"{"profile":"f1","axis":"Z"}"#,
    },
    Spec {
        ty: "sweep", label: "Sweep", group: "create",
        doc: "Moves a profile along a path. The profile should sit at the start of the path and cross it.",
        params: &[
            PROFILE, REGIONS, req("path", Ty::Any, "Path", "sketch whose open curves form the path, a list of sketch curves [\"f2.e1\"], or edges of a body"),
            en("twist", "Orientation", "minimal,frenet,discrete", "\"minimal\"", "how the profile turns along the path; frenet suits helices"), OP, TARGETS,
        ],
        example: r#"{"profile":"f2","path":"f1"}"#,
    },
    Spec {
        ty: "loft", label: "Loft", group: "create",
        doc: "Blends two or more profiles on different planes.",
        params: &[
            req("sections", Ty::Any, "Sections", "ordered list of sketches or flat faces; the first or last may be a point"),
            p("ruled", Ty::Bool, "Straight", "false", "straight sides instead of smooth ones"), p("closed", Ty::Bool, "Closed", "false", "join the last section to the first"), OP, TARGETS,
        ],
        example: r#"{"sections":["f1","f2"]}"#,
    },
    Spec {
        ty: "pipe", label: "Pipe", group: "create",
        doc: "Tube or rod through points in space, bent at each corner with radius r: pipes, wiring, handrails. A wall makes it hollow; the ends are named start and end, the outside outer, the inside inner.",
        params: &[
            req("points", Ty::Any, "Points", "[[x,y,z], ...] along the centre line, at least two; numbers or expressions"), req("d", Ty::Length, "Diameter", "outside diameter"),
            p("wall", Ty::Length, "Wall", "0", "wall thickness; 0 makes a solid rod"), p("r", Ty::Length, "Bend radius", "0", "radius of the centre line at the corners; 0 takes 1.5 x d"), OP, TARGETS,
        ],
        example: r#"{"points":[[0,0,0],[100,0,0],[100,80,0],[100,80,60]],"d":12,"wall":1.5}"#,
    },
    Spec {
        ty: "coil", label: "Coil", group: "create",
        doc: "Helix with a round, square or triangular section: springs and modelled threads.",
        params: &[
            p("axis", Ty::Axis, "Axis", "\"Z\"", "axis of the helix"), p("at", Ty::Vec, "Start", "[0,0,0]", "point on the axis where the helix starts"),
            req("diameter", Ty::Length, "Diameter", "diameter of the centre line"), req("pitch", Ty::Length, "Pitch", "rise per turn"), p("turns", Ty::Number, "Turns", "5", "number of turns"),
            en("section", "Section", "circle,square,triangle_out,triangle_in", "\"circle\"", "shape of the wire; triangles point away from or towards the axis"), req("size", Ty::Length, "Section size", "diameter or side of the section"),
            p("taper", Ty::Angle, "Taper", "0", "cone angle"), p("left", Ty::Bool, "Left-handed", "false", ""), OP, TARGETS,
        ],
        example: r#"{"diameter":20,"pitch":4,"turns":8,"size":2}"#,
    },
    Spec {
        ty: "box", label: "Box", group: "primitives", doc: "Rectangular block.",
        params: &[
            p("plane", Ty::Plane, "Plane", "\"XY\"", "base plane or flat face"), p("at", Ty::Vec, "Position", "[0,0,0]", "position in plane coordinates (x, y, height)"),
            req("size", Ty::Vec, "Size", "[x, y, z]"), p("centered", Ty::Bool, "Centred", "true", "centre the base on the position; false puts a corner there"), OP, TARGETS,
        ],
        example: r#"{"size":[40,20,10]}"#,
    },
    Spec {
        ty: "cylinder", label: "Cylinder", group: "primitives", doc: "Cylinder or cone.",
        params: &[
            p("plane", Ty::Plane, "Plane", "\"XY\"", "base plane or flat face"), p("at", Ty::Vec, "Position", "[0,0,0]", "centre of the base in plane coordinates"),
            req("d", Ty::Length, "Diameter", "diameter of the base"), p("d2", Ty::Length, "Top diameter", "", "makes a cone; 0 for a point"), req("h", Ty::Length, "Height", "height"), OP, TARGETS,
        ],
        example: r#"{"d":20,"h":30}"#,
    },
    Spec {
        ty: "sphere", label: "Sphere", group: "primitives", doc: "Ball.",
        params: &[p("at", Ty::Vec, "Centre", "[0,0,0]", "centre"), req("d", Ty::Length, "Diameter", "diameter"), OP, TARGETS],
        example: r#"{"d":20}"#,
    },
    Spec {
        ty: "torus", label: "Torus", group: "primitives", doc: "Ring.",
        params: &[p("plane", Ty::Plane, "Plane", "\"XY\"", "plane of the ring"), p("at", Ty::Vec, "Centre", "[0,0,0]", "centre in plane coordinates"), req("d", Ty::Length, "Ring diameter", "diameter of the centre line"), req("d2", Ty::Length, "Tube diameter", "diameter of the tube"), OP, TARGETS],
        example: r#"{"d":40,"d2":6}"#,
    },
    Spec {
        ty: "hole", label: "Hole", group: "modify",
        doc: "Drilled holes at points of a face: plain, counterbored or countersunk. A screw or thread size fills in the right diameters from the standard tables: ISO metric coarse (M1.6..M64) and fine (M8x1..M64x4), UNC and UNF (#2..1\"), pipe G (G1/8..G2), taper pipe NPT (1/16..2 NPT) and ISO 7-1 Rc / Rp (1/16..2). NPT and Rc holes are drilled as 1:16 cones. Threads are cosmetic unless 'modeled' (slow: model only those that need it).",
        params: &[
            req("on", Ty::Plane, "Face", "flat face or plane where the holes start; they go into the material"),
            req("at", Ty::Any, "Positions", "list of [x,y] in plane coordinates, or a sketch whose points and circle centres mark the holes"),
            en("kind", "Type", "simple,counterbore,countersink", "\"simple\"", "head shape"),
            en("series", "Thread series", "iso,iso_fine,unc,unf,g,npt,rc,rp", "", "thread family; only needed for a bare size such as \"1/4\" with unc, since a full designation says its series"),
            p("screw", Ty::Text, "Screw", "", "thread designation that sets the diameters: M8, M8x1, 1/4-20 UNC, #10-32 UNF, G1/2, 1/2 NPT, Rc1/2; explicit values win"), en("fit", "Fit", "close,normal,loose,tap", "\"normal\"", "clearance for the screw (ISO 273, ASME B18.2.8), or tap for a hole drilled to cut the thread; default tap for pipe threads"),
            p("d", Ty::Length, "Diameter", "", "hole diameter"), p("depth", Ty::Length, "Depth", "", "depth of the cylindrical part; empty means through"),
            p("tip", Ty::Angle, "Drill tip", "118", "tip angle of a blind hole; 180 is flat"),
            when(p("head_d", Ty::Length, "Head diameter", "", "counterbore or countersink diameter"), "kind=counterbore,countersink"),
            when(p("head_depth", Ty::Length, "Head depth", "", "counterbore depth"), "kind=counterbore"),
            when(p("head_angle", Ty::Angle, "Head angle", "90", "countersink angle"), "kind=countersink"),
            p("thread", Ty::Text, "Thread note", "", "thread cut in the hole, for example M5, 1/4-20 UNC or 1/2 NPT: shown on drawings, modelled only with 'modeled'. Without 'screw' and 'd' it also sizes the hole for tapping"),
            p("modeled", Ty::Bool, "Model thread", "false", "cut the real helical thread; needs a tapped hole ('thread')"),
            p("thread_depth", Ty::Length, "Thread depth", "", "modelled thread length; default depth - 1 pitch"),
            p("left", Ty::Bool, "Left-hand thread", "false", ""), TARGETS,
        ],
        example: r#"{"on":"f2.end","at":[[10,10],[-10,10]],"kind":"counterbore","screw":"M4"}"#,
    },
    Spec {
        ty: "thread", label: "Thread", group: "modify",
        doc: "Cuts a helical thread into a cylindrical face of a shaft or hole, from its free end, fading out over 2 turns. Slow: for printing and fit checks only. Faces: <id>.thread, <id>.runout, <id>.crest.",
        params: &[
            req("face", Ty::Faces, "Face", "the cylindrical face of a shaft or of a hole"),
            p("thread", Ty::Text, "Thread", "", "M20, 1/2-13 UNC, 1/2 NPT, R1/2...; default: from the diameter"),
            p("length", Ty::Length, "Length", "", "default: the whole face"),
            p("modeled", Ty::Bool, "Model thread", "true", "false: cosmetic only"),
            p("left", Ty::Bool, "Left-hand thread", "false", ""),
            p("reverse", Ty::Bool, "From the other end", "false", ""),
        ],
        example: r#"{"face":"f2.side","thread":"M20","length":30}"#,
    },
    Spec {
        ty: "fillet", label: "Fillet", group: "modify", doc: "Rounds edges. Tangent neighbours follow along.",
        params: &[req("edges", Ty::Edges, "Edges", "edge references, a face (all its edges), or a selector"), req("r", Ty::Length, "Radius", "radius"), p("r2", Ty::Length, "End radius", "", "makes the radius change along the edge")],
        example: r#"{"edges":{"parallel":"Z","convex":true},"r":3}"#,
    },
    Spec {
        ty: "chamfer", label: "Chamfer", group: "modify", doc: "Bevels edges.",
        params: &[req("edges", Ty::Edges, "Edges", "edge references, a face, or a selector"), req("d", Ty::Length, "Distance", "distance"), p("d2", Ty::Length, "Second distance", "", "for an unequal chamfer"), p("angle", Ty::Angle, "Angle", "", "instead of the second distance")],
        example: r#"{"edges":"f2.end","d":1}"#,
    },
    Spec {
        ty: "shell", label: "Shell", group: "modify", doc: "Hollows a body, leaving walls of the given thickness.",
        params: &[p("open", Ty::Faces, "Open faces", "", "faces to remove; none makes a closed cavity"), req("t", Ty::Length, "Thickness", "wall thickness"), p("outside", Ty::Bool, "Outside", "false", "grow the walls outwards"), p("body", Ty::Bodies, "Body", "", "needed when no face is open and there are several bodies")],
        example: r#"{"open":"f2.end","t":2}"#,
    },
    Spec {
        ty: "draft", label: "Draft", group: "modify", doc: "Tilts faces for moulding.",
        params: &[req("faces", Ty::Faces, "Faces", "faces to tilt"), req("neutral", Ty::Plane, "Neutral plane", "plane where the size stays"), req("angle", Ty::Angle, "Angle", "degrees"), p("reverse", Ty::Bool, "Reverse", "false", "tilt the other way")],
        example: r#"{"faces":{"parallel":"Z"},"neutral":"XY","angle":2}"#,
    },
    Spec {
        ty: "thicken", label: "Thicken", group: "create", doc: "Makes a solid by giving faces a thickness.",
        params: &[req("faces", Ty::Faces, "Faces", "faces to thicken"), req("t", Ty::Length, "Thickness", "thickness, negative goes inwards"), p("both", Ty::Bool, "Both sides", "false", "half to each side"), OP, TARGETS],
        example: r#"{"faces":"f2.end","t":2,"op":"new"}"#,
    },
    Spec {
        ty: "surface_extrude", label: "Extruded Surface", group: "surface",
        doc: "A sheet made by moving curves, open or closed, in a straight line. Surfaces bound no volume: stitch them into a solid, or thicken them.",
        params: &[
            req("curves", Ty::Any, "Curves", "a sketch, some of its curves [\"f1.e2\"], or edges of bodies"), req("distance", Ty::Length, "Distance", "how far"),
            p("direction", Ty::Vec, "Direction", "", "[x,y,z]; default the sketch normal"), p("symmetric", Ty::Bool, "Symmetric", "false", "half the distance to each side"), p("reverse", Ty::Bool, "Reverse", "false", "the other way"),
        ],
        example: r#"{"curves":"f1","distance":20}"#,
    },
    Spec {
        ty: "surface_revolve", label: "Revolved Surface", group: "surface",
        doc: "A sheet made by turning curves about an axis.",
        params: &[
            req("curves", Ty::Any, "Curves", "a sketch, some of its curves, or edges of bodies"), req("axis", Ty::Axis, "Axis", "X, Y, Z, a sketch line, a datum axis or an edge"),
            p("angle", Ty::Angle, "Angle", "360", "degrees"),
        ],
        example: r#"{"curves":"f1","axis":"Y"}"#,
    },
    Spec {
        ty: "surface_loft", label: "Lofted Surface", group: "surface",
        doc: "A sheet blended through two or more curves, open or closed, without caps.",
        params: &[req("sections", Ty::Any, "Sections", "ordered list of sketches or curve lists"), p("ruled", Ty::Bool, "Straight", "false", "straight between the sections")],
        example: r#"{"sections":["f1","f2"]}"#,
    },
    Spec {
        ty: "patch", label: "Patch", group: "surface",
        doc: "Fills a closed loop of curves or edges with a face: flat when the loop is flat, smooth otherwise. Closes the openings of surfaces before stitching.",
        params: &[req("boundary", Ty::Any, "Boundary", "a sketch, sketch curves or edges that make one closed loop")],
        example: r#"{"boundary":["f3.edge_end"]}"#,
    },
    Spec {
        ty: "trim_surface", label: "Trim Surface", group: "surface",
        doc: "Cuts a surface with a plane, a face or another surface and keeps one side: where the tool's normal points, the other side with flip, or the piece nearest to the point keep.",
        params: &[
            req("surface", Ty::Bodies, "Surface", "the surface body to trim"), req("by", Ty::Any, "Tool", "plane, face or surface body that cuts"),
            p("keep", Ty::Vec, "Keep near", "", "[x,y,z]: keep the piece nearest to this point"), p("flip", Ty::Bool, "Flip", "false", "keep the other side"),
        ],
        example: r#"{"surface":"Walls","by":"XY","flip":true}"#,
    },
    Spec {
        ty: "extend_surface", label: "Extend Surface", group: "surface",
        doc: "Makes a surface larger past its open edges, along the same surface.",
        params: &[req("edges", Ty::Edges, "Edges", "open edges of a surface"), req("distance", Ty::Length, "Distance", "how far")],
        example: r#"{"edges":{"ref":"f2.e1","at":[10,0,0]},"distance":10}"#,
    },
    Spec {
        ty: "offset_surface", label: "Offset Surface", group: "surface",
        doc: "A copy of a surface moved along its normals; a negative distance goes the other way. The original stays unless keep is false.",
        params: &[req("surface", Ty::Bodies, "Surface", "the surface body to offset"), req("distance", Ty::Length, "Distance", "along the normals, negative for the other side"), p("keep", Ty::Bool, "Keep original", "true", "keep the surface it was made from")],
        example: r#"{"surface":"Surface1","distance":3}"#,
    },
    Spec {
        ty: "stitch", label: "Stitch", group: "surface",
        doc: "Joins surfaces along shared edges into one; when they close up a volume the result is a solid.",
        params: &[
            p("bodies", Ty::Bodies, "Surfaces", "", "surfaces to join; default all"), p("tolerance", Ty::Length, "Tolerance", "0.01", "largest gap to close"),
            p("solid", Ty::Bool, "Make solid", "true", "make a solid when the surfaces enclose a volume"),
        ],
        example: r#"{"bodies":["Side","Top","Bottom"]}"#,
    },
    Spec {
        ty: "sheet_metal", label: "Sheet Metal", group: "create",
        doc: "A part bent from flat sheet: the lines of an open chain in a sketch are one face of the sheet, every corner becomes a bend with the inner radius. flat_pattern unfolds it.",
        params: &[
            req("profile", Ty::Profile, "Profile", "sketch with an open chain of lines"), req("t", Ty::Length, "Thickness", "sheet thickness"),
            p("r", Ty::Length, "Bend radius", "", "inner radius of the bends; default the thickness"), req("width", Ty::Length, "Width", "how far the sheet runs along the sketch normal"),
            p("flip", Ty::Bool, "Flip", "false", "put the material on the other side of the lines"), p("k", Ty::Number, "K-factor", "0.44", "where the neutral layer lies, as a share of the thickness from the inside"),
            p("symmetric", Ty::Bool, "Symmetric", "false", "centre the width on the sketch plane"), OP, TARGETS,
        ],
        example: r#"{"profile":"f1","t":2,"r":2,"width":30}"#,
    },
    Spec {
        ty: "flange", label: "Flange", group: "create",
        doc: "Bends a flange up from straight edges of a sheet: the edge lies between a face of the sheet and its narrow end face, the flange grows from the end face, bends by 'angle' with the inner radius r and runs on straight for 'length'. The thickness is the end face's. flat_pattern counts flanges on the ends of a sheet metal part.",
        params: &[
            req("edges", Ty::Edges, "Edges", "straight edges along the end of the sheet, on the side the flange bends to"), req("length", Ty::Length, "Length", "straight part after the bend"),
            p("angle", Ty::Angle, "Angle", "90", "bend angle; negative bends to the other face"), p("r", Ty::Length, "Bend radius", "", "inner radius; default the thickness"),
            p("k", Ty::Number, "K-factor", "0.44", "where the neutral layer lies, as a share of the thickness from the inside"),
        ],
        example: r#"{"edges":"f2.edge_end|f2.face2","length":15}"#,
    },
    Spec {
        ty: "offset_face", label: "Press Pull", group: "modify", doc: "Moves flat or cylindrical faces along their normal. Works on imported geometry without any history.",
        params: &[req("faces", Ty::Faces, "Faces", "flat faces, or complete cylinders (a positive distance makes a hole smaller and a boss larger)"), req("d", Ty::Length, "Distance", "outwards is positive")],
        example: r#"{"faces":"f2.end","d":5}"#,
    },
    Spec {
        ty: "delete_face", label: "Delete Face", group: "modify", doc: "Removes faces and heals the body: takes away holes, fillets and bosses from imported geometry.",
        params: &[req("faces", Ty::Faces, "Faces", "faces to remove")],
        example: r#"{"faces":{"type":"cylinder","radius":3}}"#,
    },
    Spec {
        ty: "combine", label: "Combine", group: "modify", doc: "Boolean operation between bodies.",
        params: &[req("target", Ty::Bodies, "Target", "body that is changed"), req("tools", Ty::Bodies, "Tools", "other bodies"), en("op", "Operation", "join,cut,intersect", "\"join\"", "operation"), p("keep", Ty::Bool, "Keep tools", "false", "leave the tool bodies in place")],
        example: r#"{"target":"f2/1","tools":["f4/1"],"op":"cut"}"#,
    },
    Spec {
        ty: "split", label: "Split", group: "modify", doc: "Cuts bodies in two with a plane or a surface.",
        params: &[p("bodies", Ty::Bodies, "Bodies", "", "bodies to split; default: all"), req("by", Ty::Any, "Splitting plane", "plane, datum or face; a curved face is used as a surface"), en("keep", "Keep", "both,positive,negative", "\"both\"", "which side stays")],
        example: r#"{"by":"XZ"}"#,
    },
    Spec {
        ty: "move", label: "Move/Copy", group: "modify", doc: "Moves or copies bodies.",
        params: &[req("bodies", Ty::Bodies, "Bodies", "bodies"), p("by", Ty::Vec, "Translation", "[0,0,0]", "translation"), p("axis", Ty::Axis, "Rotation axis", "", "axis of rotation"), p("angle", Ty::Angle, "Angle", "0", "rotation angle"), p("copy", Ty::Bool, "Copy", "false", "leave the original")],
        example: r#"{"bodies":"f2/1","by":[0,0,20],"copy":true}"#,
    },
    Spec {
        ty: "scale", label: "Scale", group: "modify", doc: "Scales bodies.",
        params: &[p("bodies", Ty::Bodies, "Bodies", "", "bodies; default: all"), req("factor", Ty::Any, "Factor", "number, or [x,y,z]"), p("about", Ty::Point, "About", "[0,0,0]", "fixed point")],
        example: r#"{"factor":25.4}"#,
    },
    Spec {
        ty: "mirror", label: "Mirror", group: "pattern", doc: "Mirrors features or bodies.",
        params: &[p("features", Ty::Features, "Features", "", "features that add or remove material"), p("bodies", Ty::Bodies, "Bodies", "", "or whole bodies"), req("plane", Ty::Plane, "Plane", "mirror plane"), en("op", "Result", "join,new", "\"join\"", "for bodies: merge with the original or stay separate"), TARGETS],
        example: r#"{"features":["f3"],"plane":"YZ"}"#,
    },
    Spec {
        ty: "pattern_linear", label: "Linear Pattern", group: "pattern", doc: "Repeats features or bodies along one or two directions.",
        params: &[
            p("features", Ty::Features, "Features", "", "features that add or remove material"), p("bodies", Ty::Bodies, "Bodies", "", "or whole bodies"),
            req("dir", Ty::Axis, "Direction", "direction"), req("count", Ty::Int, "Count", "number including the original"), req("spacing", Ty::Length, "Spacing", "distance between neighbours"), p("centered", Ty::Bool, "Centred", "false", "spread to both sides of the original"),
            p("dir2", Ty::Axis, "Second direction", "", "direction"), p("count2", Ty::Int, "Second count", "1", "number"), p("spacing2", Ty::Length, "Second spacing", "10", "distance"),
            en("op", "Result", "join,new", "\"join\"", "for bodies: merge or stay separate"), TARGETS,
        ],
        example: r#"{"features":["f3"],"dir":"X","count":4,"spacing":12}"#,
    },
    Spec {
        ty: "pattern_circular", label: "Circular Pattern", group: "pattern", doc: "Repeats features or bodies around an axis.",
        params: &[
            p("features", Ty::Features, "Features", "", "features that add or remove material"), p("bodies", Ty::Bodies, "Bodies", "", "or whole bodies"),
            req("axis", Ty::Axis, "Axis", "axis"), req("count", Ty::Int, "Count", "number including the original"), p("angle", Ty::Angle, "Total angle", "360", "a full turn is divided evenly; a smaller angle includes both ends"),
            en("op", "Result", "join,new", "\"join\"", "for bodies: merge or stay separate"), TARGETS,
        ],
        example: r#"{"features":["f3"],"axis":"Z","count":6}"#,
    },
    Spec {
        ty: "pattern_points", label: "Point Pattern", group: "pattern",
        doc: "Repeats features or bodies at points: the points and circle centres of a sketch, or a list of points. Copies are moved, not turned, from where the original sits; a point where the original already is gets no copy. Copies are named like other patterns: f5.i2.wall is the wall of the second one.",
        params: &[
            p("features", Ty::Features, "Features", "", "features that add or remove material"), p("bodies", Ty::Bodies, "Bodies", "", "or whole bodies"),
            req("points", Ty::Any, "Points", "a sketch whose points and circle centres mark the copies, or a list: sketch points such as \"f4.e3\" or \"f4.e5.c\", vertices, [x,y,z]"),
            p("from", Ty::Point, "Original at", "", "where the original sits; default the centre of the original, and copies keep its height above the sketch plane"),
            en("align", "Orientation", "none,sketch", "\"none\"", "none: copies are only moved; sketch: copies are also turned so that base_plane lies on the plane of the points' sketch"),
            when(p("base_plane", Ty::Plane, "Original's plane", "", "plane or flat face the original was made on, for align sketch"), "align=sketch"),
            en("op", "Result", "join,new", "\"join\"", "for bodies: merge or stay separate"), TARGETS,
        ],
        example: r#"{"features":["f3"],"points":"f4"}"#,
    },
    Spec {
        ty: "pattern_path", label: "Path Pattern", group: "pattern",
        doc: "Repeats features or bodies along a curve. The original is taken to sit at the start of the path; copies follow it at equal distances along the curve and, with align tangent, turn with it.",
        params: &[
            p("features", Ty::Features, "Features", "", "features that add or remove material"), p("bodies", Ty::Bodies, "Bodies", "", "or whole bodies"),
            req("path", Ty::Any, "Path", "edges of a body, a sketch with one chain of curves, or sketch curves [\"f4.e1\"]"),
            req("count", Ty::Int, "Count", "number including the original"),
            p("spacing", Ty::Length, "Spacing", "", "distance along the path between neighbours; empty spreads the copies over the whole path"),
            p("fill", Ty::Bool, "Fill path", "false", "spread the copies evenly from the start to the end of the path, or around a closed one; spacing is ignored"),
            en("align", "Orientation", "tangent,fixed", "\"tangent\"", "tangent: each copy turns as the path turns; fixed: copies are only moved"),
            p("reverse", Ty::Bool, "Reverse", "false", "start from the other end of the path"),
            en("op", "Result", "join,new", "\"join\"", "for bodies: merge or stay separate"), TARGETS,
        ],
        example: r#"{"features":["f3"],"path":"f4","count":5,"fill":true}"#,
    },
    Spec {
        ty: "delete_body", label: "Remove Body", group: "modify", doc: "Removes bodies from here on.",
        params: &[req("bodies", Ty::Bodies, "Bodies", "bodies")],
        example: r#"{"bodies":["f2/1"]}"#,
    },
    Spec {
        ty: "plane", label: "Datum Plane", group: "construct",
        doc: "Reference plane. Ways to place it: base (+ offset, + axis and angle to tilt it about a line); mid of two parallel planes; three points; a line and a point (line + at); tangent to a round face (tangent + at or angle); normal to a curve (normal_to + at). offset then moves any of them along the normal.",
        params: &[
            p("base", Ty::Plane, "Base", "\"XY\"", "plane or flat face to start from"), p("offset", Ty::Length, "Offset", "0", "distance along the normal"),
            p("axis", Ty::Axis, "Tilt axis", "", "axis to turn about"),
            p("angle", Ty::Angle, "Angle", "0", "turn angle: about 'axis'; with tangent, about the face's own axis (the plane stays tangent); with line, about the line; with normal_to, about the curve tangent (turns the sketch axes)"),
            p("mid", Ty::Plane, "Midplane with", "", "second plane: the result lies halfway"), p("points", Ty::Any, "Through points", "", "three points instead of a base"),
            p("line", Ty::Axis, "Through line", "", "straight edge, sketch line or datum axis the plane contains; needs a point 'at' off the line"),
            p("tangent", Ty::Faces, "Tangent to", "", "cylindrical, conical, spherical or other face the plane touches; the touching line is on the side of 'at' (default: the middle of the face), turned by 'angle' about the face axis"),
            p("normal_to", Ty::Any, "Normal to curve", "", "edge, sketch curve (f1.e2), sketch with one chain of curves, or axis; the plane is perpendicular to it at 'at' (start of a sweep path)"),
            p("at", Ty::Point, "At", "", "with line or tangent: a point; with normal_to: fraction of the curve length from 0 (start) to 1 (end), 0.5 is the middle, or a point whose nearest place on the curve is taken"),
        ],
        example: r#"{"base":"XY","offset":25}"#,
    },
    Spec {
        ty: "axis", label: "Datum Axis", group: "construct",
        doc: "Reference axis. Ways to place it: of (an edge, a cylindrical face, a circle or arc: through its centre perpendicular to its plane) with an optional point at; two points (at + to); two planes; normal to a face at a point (normal_to + at); tangent to a curve (tangent + at).",
        params: &[
            p("of", Ty::Axis, "Along", "", "edge, cylindrical face, sketch line, circle or arc (its centre axis), or direction"),
            p("at", Ty::Point, "Through", "", "point it passes through; with tangent: fraction of the curve length 0..1 or a point"),
            p("to", Ty::Point, "Second point", "", "makes the axis pass through two points"), p("planes", Ty::Any, "Planes", "", "two planes: the axis is their intersection"),
            p("normal_to", Ty::Faces, "Normal to face", "", "the axis is the face normal at the point of the face nearest to 'at' (default: the middle of the face), pointing out of the material"),
            p("tangent", Ty::Any, "Tangent to curve", "", "edge or sketch curve; the axis touches it at 'at'"),
        ],
        example: r#"{"of":"Z","at":[10,0,0]}"#,
    },
    Spec {
        ty: "point", label: "Datum Point", group: "construct",
        doc: "Reference point: at a place (at); on a curve at a fraction of its length or nearest to a point (on + at); where a curve crosses a plane (on + plane); centre of mass of faces or a body (center_of).",
        params: &[
            p("at", Ty::Point, "At", "", "[x,y,z], vertex, centre of a circular edge or a sketch point; with on: fraction of the curve length 0..1 (0.5 the middle) or a point to take the nearest place on the curve; with on and plane: picks the crossing nearest to this point"),
            p("on", Ty::Any, "On curve", "", "edge, sketch curve (f1.e2), sketch with one chain of curves, or datum axis"),
            p("plane", Ty::Plane, "Crossing plane", "", "with on: the point where the curve crosses this plane (the first from the curve start unless 'at' is given)"),
            p("center_of", Ty::Any, "Centre of mass of", "", "faces (centre by area) or a body such as f1/1 (centre by volume)"),
        ],
        example: r#"{"at":[0,0,10]}"#,
    },
    Spec {
        ty: "import", label: "Imported Body", group: "insert", doc: "Geometry that came from a file. Made by the import tool.",
        params: &[req("blob", Ty::Text, "Data", "content hash"), p("source", Ty::Text, "Source", "", "file it came from"), OP],
        example: r#"{"blob":"..."}"#,
    },
    Spec {
        ty: "reference", label: "Reference", group: "insert",
        doc: "A copy of a neighbouring part of the assembly, where it sits relative to this part, to build against: sketch on its faces, project its edges, extrude up to it. It is not part of this part's mass, drawings or exports. Made and updated by the tool reference.",
        params: &[req("blob", Ty::Text, "Data", "content hash"), req("from", Ty::Text, "From", "instance path of the neighbour"), p("assembly", Ty::Text, "Assembly", "\"root\"", "assembly both parts are in"), p("at", Ty::Text, "Instance", "", "instance path of this part in that assembly")],
        example: r#"{"blob":"...","from":"i3"}"#,
    },
    Spec {
        ty: "custom", label: "Custom Feature", group: "insert", doc: "Feature written in JavaScript: standard parts, gears and everything from the plugin library. See guide 'plugins'.",
        params: &[req("plugin", Ty::Text, "Plugin", "name of the plugin feature"), p("args", Ty::Any, "Arguments", "{}", "arguments that the plugin declares"),
            p("plane", Ty::Plane, "Plane", "\"XY\"", "base plane or flat face to stand on"), p("at", Ty::Vec, "Position", "[0,0,0]", "position in plane coordinates (x, y, height)"), p("angle", Ty::Angle, "Angle", "0", "turn about the normal"), OP, TARGETS],
        example: r#"{"plugin":"spur_gear","args":{"module":2,"teeth":24,"width":10},"at":[0,0,4]}"#,
    },
];

pub fn spec(ty: &str) -> Option<&'static Spec> {
    SPECS.iter().find(|s| s.ty == ty)
}

/// Full description of a type, for agents and dialogs.
pub fn describe(s: &Spec) -> Value {
    let params: Vec<Value> = s
        .params
        .iter()
        .map(|q| {
            let mut m = Map::new();
            m.insert("name".into(), json!(q.name));
            m.insert("type".into(), json!(q.ty));
            m.insert("label".into(), json!(q.label));
            if q.required {
                m.insert("required".into(), json!(true));
            }
            if !q.default.is_empty() {
                m.insert("default".into(), serde_json::from_str(q.default).unwrap_or(Value::Null));
            }
            if !q.options.is_empty() {
                m.insert("options".into(), json!(q.options.split(',').collect::<Vec<_>>()));
            }
            if !q.when.is_empty() {
                m.insert("when".into(), json!(q.when));
            }
            m.insert("doc".into(), json!(q.doc));
            if (s.ty == "hole" && q.name == "screw") || (s.ty == "thread" && q.name == "thread") {
                // the sizes of each series, for the dialog
                m.insert("sizes".into(), crate::threads::sizes());
            }
            Value::Object(m)
        })
        .collect();
    json!({"type": s.ty, "label": s.label, "group": s.group, "doc": s.doc, "params": params, "example": serde_json::from_str::<Value>(s.example).unwrap_or(Value::Null)})
}

/// Checks names and presence of parameters before anything is stored.
pub fn validate(ty: &str, p: &Map<String, Value>, partial: bool) -> Result<(), String> {
    let s = spec(ty).ok_or_else(|| format!("unknown feature type '{ty}'. Types: {}", SPECS.iter().map(|s| s.ty).collect::<Vec<_>>().join(", ")))?;
    for (k, v) in p {
        let Some(q) = s.params.iter().find(|q| q.name == k) else {
            return Err(format!("'{ty}' has no parameter '{k}'. Parameters: {}", s.params.iter().map(|q| q.name).collect::<Vec<_>>().join(", ")));
        };
        if v.is_null() {
            continue;
        }
        let bad = |what: &str| Err(format!("{ty}.{k} must be {what}, got {v}"));
        match q.ty {
            Ty::Length | Ty::Angle | Ty::Number | Ty::Int if !(v.is_number() || v.is_string()) => return bad("a number or an expression"),
            Ty::Bool if !v.is_boolean() => return bad("true or false"),
            Ty::Text if !v.is_string() => return bad("text"),
            Ty::Enum if !v.as_str().is_some_and(|x| q.options.split(',').any(|o| o == x)) => return bad(&format!("one of {}", q.options)),
            Ty::Vec if v.as_array().is_none_or(|a| a.len() != 3) => return bad("[x, y, z]"),
            _ => {}
        }
    }
    if ty == "chamfer" && ["d2", "angle"].iter().all(|k| p.get(*k).is_some_and(|v| !v.is_null())) {
        return Err("chamfer: choose either the second distance (d2) or the angle, not both; clear the unused parameter".into());
    }
    if !partial {
        for q in s.params.iter().filter(|q| q.required) {
            if p.get(q.name).is_none_or(|v| v.is_null()) {
                return Err(format!("{ty} needs '{}': {}", q.name, q.doc));
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn table_is_consistent() {
        for s in SPECS {
            let e: Value = serde_json::from_str(s.example).unwrap_or_else(|_| panic!("{} example", s.ty));
            validate(s.ty, e.as_object().unwrap(), false).unwrap();
            for q in s.params {
                assert!(q.default.is_empty() || serde_json::from_str::<Value>(q.default).is_ok(), "{}.{} default", s.ty, q.name);
                if let Some((k, _)) = q.when.split_once('=') {
                    assert!(s.params.iter().any(|x| x.name == k), "{}.{} when", s.ty, q.name);
                }
            }
        }
    }
}
