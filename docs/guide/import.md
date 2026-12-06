# Bringing models in

`import_file` chooses by the file. Nothing is lost silently: the answer lists what could not be carried over, and where the
source has a reference, says whether the result matches it.

| From | File | What arrives |
|---|---|---|
| FreeCAD | `.FCStd` | Sketches with constraints, spreadsheet values as parameters, Part Design and Part features. Every step is compared with the shape stored in the file; a step that cannot be reproduced is replaced by that shape. |
| Fusion | `.json` from the add-in | The timeline of every component with user parameters, sketches, features, placements. Steps the add-in cannot describe come as geometry. |
| Fusion 360 Gallery | `.json` | Sketch and extrude sequences |
| Onshape | `.json` | Variables, sketches with constraints, features |
| Tenon | `.tenon` | All components of another document |
| STEP, IGES, BREP | | Solids with names, colours and assembly structure |
| STL, OBJ, 3MF | | Meshes are repaired first: split points welded, slivers and doubled triangles removed, flipped triangles turned back, holes filled (`repair: false` keeps them as they are). Closed meshes become solids with merged flat faces (up to 40 000 triangles); others stay meshes |
| DXF | | A 2D drawing becomes a sketch on `plane` (XY): lines, arcs, circles, polylines with bulges, splines, points, fixed where they were drawn; units from $INSUNITS. Text, dimensions, hatches and blocks are left out and listed |

## Fusion

Fusion keeps its history in a closed file format (`.f3d`), and only Fusion itself can read it. The add-in in
`addons/fusion/TenonExport` runs inside Fusion and writes the timeline as JSON. In Fusion press Shift+S, add the folder,
run it, then import the file here.

## Onshape

Create API keys in the Onshape developer portal, then:

```
export ONSHAPE_ACCESS_KEY=...  ONSHAPE_SECRET_KEY=...
tenon onshape "https://cad.onshape.com/documents/.../w/.../e/..." part.json
tenon convert part.json part.tenon
```

The command prints how many API calls it used, because Onshape limits them per year.

## Files without history

`recognize_features` rebuilds a STEP solid from features: outlines and steps as extrusions or a revolve, holes with
counterbores and countersinks, and constant roundings. The result replaces the import only when it equals the original.
Otherwise the geometry stays, and these features work on it directly: `offset_face` (press pull), `delete_face`, `fillet`,
`hole`, `shell`, `split`.

SolidWorks, Inventor, Creo and CATIA files are closed formats: export STEP there.
