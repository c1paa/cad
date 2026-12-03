# References: how to name faces, edges and points

## Names

Faces are named after what made them, so names survive changes of size.

| Reference | Meaning |
|---|---|
| `f2.end`, `f2.start` | caps of an extrusion, revolve, sweep or loft (feature id `f2`) |
| `f2.e1` | the side made by sketch curve `e1` |
| `f1.top`, `bottom`, `left`, `right`, `front`, `back`, `side` | faces of a box or cylinder |
| `f3.wall`, `head`, `seat`, `cone`, `tip`, `bottom` | faces of a hole; `f3.h2.wall` for the second of several |
| `f4.r(f2.end\|f2.e1)` | the rounding that replaced an edge |
| `f6.i3(f2.e1)` | copy number 3 made by pattern `f6` |
| `f2.end\|f2.e1` | the edge between two faces |
| `f2.e1&f2.e2&f2.end` | the corner where faces meet |
| `f2.e1#2` | one of several pieces with the same name, counted by position |
| `f1.e3`, `f1.e3.a` | a curve and a point of sketch `f1` |

Feature names work in place of ids (`Plate.end`) and are stored as ids. A reference may carry a position that rescues
it when names change: `{"ref": "f2.e1|f2.end", "at": [30, 0, 8]}`. A face given where edges are wanted means all edges
around it. Planes: `XY`, `XZ`, `YZ`, a datum, a flat face, or `{"origin": [..], "normal": "Z", "x": [..]}`. Axes: `X`,
`-Z`, a datum axis, a sketch line, a straight or round edge, a cylindrical face, or `{"origin": [..], "dir": [..]}`.

## Selectors

A selector describes geometry instead of naming it and is evaluated on every rebuild. It works in `find_geometry` and
directly in features.

```json
{"edges": {"parallel": "Z", "convex": true}}                 all outer vertical edges
{"edges": {"of": "f2.end", "type": "circle", "radius": 3}}   rims of 6 mm holes on one face
{"edges": {"between": ["f2.end", "f5.start"]}}
{"faces": {"normal": "Z", "max": "Z"}}                       the topmost flat face
{"faces": {"type": "cylinder", "hole": true, "radius": {"gt": 2, "lt": 5}}}
{"faces": {"nearest": [10, 0, 5]}}
```

Common keys: `body`, `feature`, `type`, `radius`, `parallel`, `max`/`min` (direction), `nearest` with `count`,
`inside` `[[min],[max]]`, `limit`, `not`. Faces: `normal`, `area`, `hole`. Edges: `of`, `between`, `convex`, `concave`,
`length`, `perpendicular`, `smooth`. Numbers match exactly; `{"gt": a, "lt": b}` is a range.

Use a name when you mean one particular face, a selector when you mean a kind of face.
