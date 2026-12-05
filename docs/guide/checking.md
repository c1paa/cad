# Checking what you built

A part that builds without errors is not yet the part that was asked for. Check it with numbers.

## Requirements first

Before you build, write down what was asked as requirements. They live in the document, are checked again
after every change, and people see them in the window as ✓ and ✗:

```json
{"expr": "size_max <= 80 && size_z <= 20", "text": "fits in 80 x 40 x 20"}
```

Names you can use, besides the document's parameters:

- `size_x`, `size_y`, `size_z`, `size_max`, `size_mid`, `size_min`: overall size in mm;
- `volume` (mm³), `area` (mm²), `mass` (g, every part needs a material), `bodies`;
- `holes` for all round holes, `holes(6.6)` for those of one diameter, `holes(5, 7)` for a range;
- `wall`: the thinnest wall in mm; `gap`: the smallest gap between parts that do not touch;
- `overhang`: the area in mm² that needs support when printed with Z up;
- `errors` (features with errors), `dof` (freedom left in sketches);
- `safety`: safety factor of a saved strength study (`study` names it when there are several).

Join conditions with `&&` or `and`. A parameter of the document with the same name as a measure (say `wall`) wins
over the measure, and `require` says so. Every answer gives the values that were measured, so a failing requirement says
how far off the model is. `require` without arguments lists them; `remove` takes an id; `check` fails while one fails.

## Numbers instead of pictures

`query` answers with numbers:

```json
{"what": "wall", "below": 1.5}
```

- `wall`: the thinnest wall, where it is and on which face; `at: [x, y, z]` measures one point; `below` lists the faces
  thinner than that.
- `clearance`: the smallest gaps between parts, up to `below` mm.
- `overhang`: faces that need support in 3D printing, looking down more than `angle` degrees (45) from `up`.

## What changed

`version {"action": "compare", "name": "v1"}` compares a saved version with the document now (or with another
version in `with`): features added, removed and changed with old and new values, parameters, and the geometry,
volume added and removed and the size. Save a version before a risky change and compare after it.

## Fixing failures

A fillet, chamfer or shell that does not fit says which size does: "the largest that works is about 2.9 mm:
try r = 2.9". A sketch that is not fully defined gets the missing constraints from
`sketch_edit {"sketch": "Base", "define": true}`, without anything moving.
