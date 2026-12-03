# Sketches

`sketch` takes shapes and returns entity ids (`e1`, `e2`...), the freedom that is left (`dof`) and the closed regions.

| Shape | Fields |
|---|---|
| `rect` | `center` or `corner`, `w`, `h`, optional `r` (corner radius), `angle` |
| `circle` | `center`, `d` or `r` |
| `polygon` | `center`, `n`, `d` (through the corners) or `af` (across flats), `angle` |
| `slot` | `a`, `b`, `w`, or `center`, `length`, `angle`, `w` |
| `polyline` | `pts`, `closed` |
| `line` `arc` `ellipse` `spline` `point` `text` | `a`,`b` / `a`,`mid`,`b` or `c`,`a`,`b` / `center`,`rx`,`ry` / `pts` / `p` / `text`,`at`,`size`,`align` (`left`, `center`, `right` of `at`) |
| `ref` | `ref`: an edge or vertex of the model, projected into the sketch |

`rect`, `circle`, `polygon` and `slot` bring their constraints and dimensions along, so they are fully defined and follow
parameters. `"dims": false` leaves them free. `"construction": true` makes helper geometry that bounds no region.

**Coordinates can be expressions.** A polyline such as `[[0,0],["width",0],["width","h/2"],[0,"h"]]` needs no constraints
at all: expressions are driven, numbers are free.

**Constraints**: `{"type": "tangent", "of": ["e1", "e2"]}`. Types: `coincident`, `horizontal`, `vertical`, `parallel`,
`perpendicular`, `collinear`, `tangent`, `equal`, `concentric`, `midpoint`, `symmetric` (two things and an axis), `fix`;
with `value`: `distance`, `distance_x`, `distance_y`, `angle`, `radius`, `diameter`. Points are `e1.a`, `e1.b` (ends),
`e1.c` (centre), `o` is the origin, `x` and `y` are the axes.

`sketch_edit` adds shapes and constraints, changes values (`"set": {"c4": {"value": 25}}`), rounds corners (`fillet`),
cuts pieces off (`trim`), drags points, and removes ids. If the result cannot be solved, nothing changes and the answer
names the constraints that fight.

A sketch on a face uses model coordinates: for a horizontal face x and y are the x and y of the model.

Regions: by default an extrusion fills outer outlines and leaves holes open. `"regions": "all"` takes everything,
`[[5, 5]]` takes the area around a point.
