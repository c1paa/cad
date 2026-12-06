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
cuts pieces off (`trim`, `chamfer`), repeats curves (`pattern`: `{"kind": "linear", "entities": [...], "count": 3, "dx": 10, "dy": 0}` or
`{"kind": "circular", "entities": [...], "count": 6, "angle": 360, "center": "o"}`; the copies follow the originals), drags points, and removes ids. If the result cannot be solved, nothing changes and the answer
names the constraints that fight.

A sketch on a face uses model coordinates: for a horizontal face x and y are the x and y of the model.

Regions: by default an extrusion fills outer outlines and leaves holes open. `"regions": "all"` takes everything,
`[[5, 5]]` takes the area around a point.

**Drawing in the window.** After the first point of a shape, type its size: the boxes next to the pointer take numbers, `Tab`
goes to the next one, `Enter` finishes, and what was typed becomes a dimension. A polygon follows the mouse round its centre;
its number of sides is a box too (`↑` `↓` change it). Rectangle, circle, arc, slot and polygon have other forms behind the
arrow under their button (by centre, by three points, around a circle); the toolbar keeps the one used last. Right click on a
tool sets its key, hides it or keeps it on the toolbar. `N` looks straight at the sketch or at the selected plane or face.
The dimension tool carries the dimension on the pointer until it is put down; labels can be dragged afterwards.
