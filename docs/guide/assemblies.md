# Components and assemblies

`component_add` creates a component and places it. Build it by passing `"component": "Name"` to `sketch` and
`feature_add`. Its coordinates are its own; `at` and `rot` (degrees about x, then y, then z) place the instance.
`instance_add` places more copies, with `places` many at once. Components can contain instances themselves.

## Joints

`joint_add` moves side `b` to side `a`. A side is `{"on": instance, "ref": reference}`; without `on` it means the assembly
itself. The reference gives a point and an axis:

- flat face: its middle and outward normal
- round edge: its centre, axis away from the material
- cylindrical face: the middle of its axis
- vertex, `[x, y, z]` (expressions too), `origin`, datum: as expected

The axes are put **against each other**, as when two faces touch. `"flip": true` makes them point the same way: use it for
a screw whose origin lies under the head (`"ref": "origin"`), for shafts in bearings, for pivots.

| Type | Moves |
|---|---|
| `rigid` | nothing |
| `revolute` | `rot` |
| `slider` | `z` |
| `cylindrical` | `rot`, `z` |
| `pin_slot` | `rot`, `x` |
| `planar` | `rot`, `x`, `y` |
| `ball` | `rx`, `ry`, `rot` |

`offset` adds a gap along the axis, `angle` a fixed turn, `limits` such as `{"rot": [0, 90]}` bound the motion. Fix at least
one instance with `instance_edit {"fixed": true}`. Move a mechanism with `joint_edit {"rot": 45}`: in a closed chain the
other joints follow. The position may be an expression: with `"rot": "15 + turn"` on one shaft and `"rot": "turn/4"` on another,
the parameter `turn` drives a gearbox. `examples/planetary_gearbox.js` in the repository does that.

A screw in a hole:

```json
{"a": {"on": "Plate", "ref": {"edges": {"feature": "Screws", "type": "circle", "max": "Z", "nearest": [20, 10, 8]}}},
 "b": {"on": "Screw M4", "ref": "origin"}, "flip": true}
```

`find_geometry` and `measure` with `"instance": "i3"` give coordinates in the assembly. `check` reports parts that overlap (a screw in a hole for its thread is listed under `threads`),
`bom` lists parts with masses, `render {"explode": 1}` pulls them apart.
