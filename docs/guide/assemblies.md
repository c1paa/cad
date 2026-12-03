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

## Couplings: gears, belts, racks, screws

A coupling makes one joint follow another. Give the joints by name:

```json
{"type": "gear", "a": "Motor shaft", "b": "Wheel shaft", "teeth": [12, 48]}
{"type": "belt", "a": "Pulley 1", "b": "Pulley 2", "d": [20, 60]}
{"type": "rack", "a": "Pinion", "b": "Rack guide", "d": 30}
{"type": "screw", "a": "Spindle", "b": "Nut slide", "lead": 2}
```

Gears turn the other way, belts the same way; `reverse` changes that, `ratio` sets it directly. A rack moves its slider
by the pitch circumference per turn, a screw by its `lead`. Nothing jumps when a coupling is made: the follower keeps
where it is. Couplings work inside closed loops and in chains (motor, gear, belt, rack). Move the driving joint; moving
the follower is refused.

## Motion studies

`motion {"joint": "Crank"}` turns the joint once round in 24 steps (a slider needs `to`), lets couplings and closed
loops follow and answers in a few lines: how far each part travels, which parts run into each other and at which
values, and which joints come apart. Nothing in the model changes. `from`, `to`, `steps` set the range; `param` drives a
parameter instead (joints follow, shapes are not rebuilt). `"action": "save", "name": "Lift"` keeps the study: the app and
the web view can then play it, and `motion {"name": "Lift"}` runs it again after changes.

## Parts in documents of their own

`component_link {"action": "extract", "component": "Arm"}` moves a component into a document of its own next to the
assembly and links it back. Open it, work on it alone, with its own versions and branches: the assembly follows every
change. `component_link {"action": "embed", "component": "Arm"}` brings the features back into the assembly for small
changes in place. `component_link {"file": "bolt.tenon"}` inserts a part of another document as a link.

## Configurations and shared variables

`configure {"action": "save", "name": "Long", "params": {"length": 120}, "suppress": ["Slot"]}` keeps a named set of
parameter values and switched-off features, so one document describes a family of parts. `configure {"action": "use",
"name": "Long"}` makes it active. A linked part chooses its own: `component_link {"action": "config", "component": "Arm",
"config": "Long"}`. `variables {"file": "sizes.tenon"}` uses the parameters of another document: change them there and
every document that uses them follows.
