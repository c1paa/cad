# Coming from Fusion, Onshape or SolidWorks

Most of what you know carries over. This page lists what things are called here, how to bring your models along, and
what works differently. In the window, Cmd+K finds a command by its name in those programs too: type "press pull" or "mate".

## Settings to change first

- **Mouse.** Settings → Mouse: like Fusion (middle moves, Shift+middle turns), like Onshape (right turns, middle moves), or
  like SolidWorks (middle turns, Ctrl+middle moves, Shift+middle zooms). Tenon's own turns with the right button or two
  fingers on a trackpad. In all of them a left drag (one finger) selects in a box, and on a part of the open assembly it
  moves the part the way its joints let it: a revolute turns, a slider slides, a loose part follows the pointer.
- **Tabs.** The toolbar has tabs as in Fusion: Solid, Surfaces, Sheet Metal, Assemble, Inspect, Simulation, Manufacture
  and Drawings.
- **Keys.** Shift+/ shows every shortcut. The layout there can be Fusion's (Q press pull, P project) or Onshape's (Shift+E
  extrude, U use, Q construction). Click a key to change it.
- **Trackpad.** Two fingers move the view, pinch zooms, Shift+two fingers turn it. Settings can make two fingers turn instead.

## What it is called here

| Fusion | Onshape | SolidWorks | Tenon |
|---|---|---|---|
| Create Sketch | Sketch | Sketch | Sketch |
| Extrude | Extrude | Extruded Boss / Cut | Extrude (op: join, cut, new) |
| Press Pull | Move face | Move Face | Press Pull (`offset_face`) |
| Hole | Hole | Hole Wizard | Hole (screw sizes, counterbore, countersink) |
| Shell | Shell | Shell | Shell |
| Combine | Boolean | Combine | Combine |
| Coil | Helix + Sweep | Helix and Spiral | Coil |
| Pipe | Sweep along a 3D sketch | Routing, Swept Boss | Pipe (points in space, bend radius, wall) |
| Flange, Flat Pattern | Sheet metal model, Flat | Base Flange, Flatten | Sheet Metal, Flat Pattern |
| Extrude / Revolve / Loft (surface) | Extrude, Revolve, Loft surface | Extruded, Revolved, Lofted Surface | Extruded Surface, Revolved Surface, Lofted Surface |
| Patch | Fill | Filled Surface | Patch |
| Offset (surface) | Offset surface | Offset Surface | Offset Surface |
| Zebra, Curvature Map Analysis | Zebra stripes, Curvature analysis | Zebra Stripes, Curvature | Zebra, Curvature (Inspect tab); Continuity lists edges as G0, G1 or G2 (`query` continuity) |
| Trim, Extend | Split, Extend surface | Trim Surface, Extend Surface | Trim Surface (by a plane, face or surface), Extend Surface |
| Stitch | Enclose | Knit Surface | Stitch: a closed set of surfaces becomes a solid |
| Manufacture: Face, 2D Pocket, 2D Contour, Drill, Post Process | CAM Studio | CAM: Face, Pocket, Contour, Hole | Milling (tool `cam`): face, pocket, profile, drill; G-code for GRBL, LinuxCNC or Fanuc; programs kept in the document |
| Flange (on an edge) | Flange | Edge Flange | Flange: a bend and a leg on a long edge of the sheet's end |
| Change Parameters | Variables | Equations | Parameters; any number field takes an expression |
| Component | Part Studio / part | Part | Component |
| Edit in place, project from another component | Derived in context | Edit Part in assembly, external references | Activate the part, then Use as reference on a neighbour (tool `reference`); Update when it changes |
| Joint, As-built Joint | Mate (fastened, revolute…) | Mate | Joint (rigid, revolute, slider, cylindrical, pin_slot, planar, ball) |
| Motion Link | Gear / screw relation | Gear Mate | Coupling (gear, belt, rack, screw) |
| Motion Study | Animate | Motion Study | Motion Study, with collisions at each step |
| Exploded view (Animation) | Exploded view | Exploded View | Exploded view: kept steps, played in the window and drawn (tool `explode`) |
| Insert McMaster-Carr | Standard content | Toolbox | Library (screws, nuts, bearings, profiles, motors) |
| Inspect → Measure | Measure | Measure | Measure; Properties for mass |
| Section Analysis | Section view | Section View | Section |
| Simulation | (partner apps) | Simulation | Strength |
| Drawing | Drawing | Drawing | Drawing (views, sections, title block, parts list) |
| Timeline | Feature list | FeatureManager | History, and the timeline at the bottom |
| Configurations | Configurations | Configurations | Configurations |
| Versions, branches | Versions, branches | (PDM) | Versions and branches, compared by geometry |

## Bringing models along

- **Fusion:** run the add-in in `addons/fusion/TenonExport` inside Fusion (Shift+S, add the folder) and open the `.json` it
  writes. The timeline of every component comes in with user parameters, sketches, features and placements.
- **Onshape:** `tenon onshape URL part.json` with your API keys, then open the file. The feature list comes in the same way.
- **SolidWorks and others:** export STEP, open it, then Recognize Features turns extrusions, revolves, holes with counterbores
  and countersinks, and roundings back into history. What it cannot rebuild stays as geometry that Press Pull, Delete Face,
  Fillet, Hole and Shell still work on.
- **DXF drawings** open as sketches, ready to extrude.

Steps that cannot be rebuilt stay as exact geometry, and the import lists them.

## What works differently

- **One document, many parts.** A document holds parts and assemblies together, like an Onshape document. A part can be
  taken into a document of its own and linked back.
- **No accounts to start.** Files are on your computer. Sharing happens in the local network without any account, or through
  a server you run yourself.
- **Requirements.** Write what the part must satisfy (`holes(6.6) == 4`, `wall >= 1.5`, `mass < 120`). They are checked after
  every change and show green or red at the bottom of the window. See the topic `checking`.
- **Agents work in the same document.** An AI agent connected over MCP builds and changes the model you have open, with its
  own undo. You see every change as it happens.
- **Errors say what to try.** A fillet that is too big says which radius would work, with a button to apply it.

Not there yet: 3D milling and ramped entries, flanges along the sides of a sheet in the flat pattern (flanges on its ends are
counted), corner reliefs, and contact in strength analysis.
