# Working in Tenon

A document holds **components**. The root component always exists and is the main assembly. Every component has its
own history of **features**; features make **bodies**. An **instance** places a component inside another one, a
**joint** connects two instances. Named **parameters** belong to the document and can drive any size.

Lengths are millimetres, angles degrees. Wherever a number is expected you may pass an expression: `"width/2 + 3"`,
`"1 in"`, `"max(a, 4)"`, `"sin(30)*r"`. X points right, Y back, Z up. Planes: `XY` (seen from the top), `XZ` (seen from
the front: x right, z up, normal towards -Y), `YZ` (seen from the right).

## A part, start to finish

1. `doc_list`, then `doc_new` or `doc_open`.
2. `params_set` for the sizes that matter: `{"set": {"width": 60, "wall": 2}}`.
3. One call that does several steps. Results of earlier steps are available as `{name.path}`, inside this batch only;
   afterwards use the ids from the answer. `"component": "Lid"` next to `steps` holds for all of them:

```json
{"steps": [
  {"tool": "sketch", "as": "s", "args": {"plane": "XY", "shapes": [
    {"type": "rect", "center": [0, 0], "w": "width", "h": 40, "r": 4},
    {"type": "circle", "center": [0, 0], "d": 12}]}},
  {"tool": "feature_add", "as": "plate", "args": {"type": "extrude", "params": {"profile": "{s.id}", "distance": 8}}},
  {"tool": "feature_add", "args": {"type": "hole", "params": {"on": "{plate.id}.end", "at": [[20, 10], [-20, 10], [20, -10], [-20, -10]], "screw": "M4", "kind": "counterbore"}}},
  {"tool": "feature_add", "args": {"type": "fillet", "params": {"edges": "{plate.id}.end", "r": 1}}},
  {"tool": "render", "args": {"views": ["iso", "top"]}}
]}
```

4. Check the result. `describe` gives the model in words for a fraction of what a picture costs: size, flat faces,
   holes, rounds, thinnest wall, with references. `render` when looks matter; with `"labels": "faces"` it writes numbers
   on faces and returns their references.
5. `check`, then `export_file`.

## Things worth knowing

- When a batch stops at an error, the steps before it are done and stay. Send only the rest.
- A feature that fails is not added. The error says why and lists what you could have meant.
- Every answer to `feature_add` contains `new_faces` with references for the next step.
- `extrude` with `"op": "cut"` on a face goes into the material by itself; `"extent": "through"` goes all the way.
- A sketch is extruded as filled outlines with their holes. Pick other areas with `"regions": [[x, y], ...]`.
- Prefer `hole` to a sketched circle, and one `hole` with many positions to many holes.
- Put fillets last. Several radii are several features, the largest first.
- `feature_edit` changes a feature in the middle of the history; everything after it follows.
- `feature_types` lists all features; pass `{"types": ["extrude"]}` for the parameters of one.
- `undo` takes back only what you did.
- Standard parts: `component_add {"plugin": "screw", "args": {"size": "M5", "length": 20}}`. See `plugin_list`.
- For repeated or computed work use `script`: JavaScript that calls the same tools.
- More custom features: `catalog {"query": "clip"}`, then `catalog {"action": "install", "name": ...}`.
- Before you build, write what was asked as requirements: `require {"expr": "holes(6.6) == 4"}`; `check` fails while one
  fails. `query` measures walls, gaps and overhangs. See `checking`.
- Guide topics: `checking` (requirements, measuring, comparing versions), `assemblies` (joints, gears, motion, linked
  parts, configurations), `strength`, `teamwork` (sharing, versions, branches), `plugins`, `import`, `api`.
