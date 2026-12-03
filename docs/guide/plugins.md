# Custom features

A plugin is a JavaScript file that calls `feature({...})`. It behaves like a built-in feature: it has parameters, appears
in the library, is recomputed with the model, and its source travels inside the documents that use it.

```js
feature({
  name: "spacer",                       // lower case, digits, _
  label: "Spacer ring",
  doc: "Ring with a chamfer on both ends.",
  params: {
    od:     { type: "length", default: 20, min: 1, doc: "outer diameter" },
    id:     { type: "length", default: 8, doc: "inner diameter" },
    height: { type: "length", default: 10, doc: "height" },
    style:  { type: "enum", options: ["plain", "soft"], default: "plain", doc: "edges" },
  },
  example: { od: 16, id: 5 },           // built once when the plugin is saved
  build(c, p) {
    if (p.id >= p.od) throw new Error("the hole is wider than the ring");
    const s = c.sketch("XY", [{ type: "circle", center: [0, 0], d: p.od }, { type: "circle", center: [0, 0], d: p.id }]);
    const ring = c.extrude({ profile: s, distance: p.height });
    if (p.style === "soft") c.fillet({ edges: [ring + ".start", ring + ".end"], r: 0.5 });
    c.body("Spacer " + p.od);
  },
});
```

Save it with `plugin_save {"source": "..."}`, or put the file into the plugin folder (`plugin_list` shows where). Use it as
`component_add {"plugin": "spacer", "args": {...}}` or `feature_add {"type": "custom", "params": {"plugin": "spacer", "args": {...}}}`.
A custom feature takes `plane`, `at` and `angle` to stand somewhere else, and `op` to be joined to the model or cut from it.

## `c`: building

- `c.sketch(plane, shapes, extra)`: the shapes of the sketch tool, placed exactly as given. Returns an id.
- Every feature type is a method with the same parameters: `c.extrude({...})`, `c.hole({...})`, `c.pattern_circular({...})`,
  `c.combine({...})`. Each returns an id, and faces are named after it: `id + ".end"`.
- `c.find({edges: {...}})`: the selectors of `find_geometry`, on what the plugin has built so far.
- `c.body(name)`: names the bodies in order. `c.warn(text)`: shown next to the feature.
- `c.host`: the model the feature is applied to, read only: `find`, `point(ref)`, `plane(ref)`, `axis(ref)`, `bounds()`.

Parameter types: `length`, `angle`, `number`, `int` (all take expressions; `min` and `max` are checked), `bool`, `text`,
`enum` with `options`, `face`, `edge` (a reference into the host model), `any`.

`op: "cut"` next to `name` makes a tool that is cut from the model, such as `vent_grid` in the standard library.

Scripts run in a sandbox without files and network, for at most a minute. The standard library in `libs/` is written in
the same way: `plugin_list {"name": "spur_gear", "source": true}` shows a complete example.

## Catalogues

`catalog {"query": "standoff"}` searches the Tenon catalogue (the `catalog/` folder of the repository), the servers where
you are signed in and any catalogue you add with `catalog {"action": "sources", "add": "https://... or /a/folder"}`.
`catalog {"action": "install", "name": "hex_standoff"}` checks the file against the checksum in the index, builds its
example and puts it into your library. `catalog {"action": "publish", "name": "my_part"}` sends a file of your library to
the catalogue of a Tenon server; only its author can replace it later.
