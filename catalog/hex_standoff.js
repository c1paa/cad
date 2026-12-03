// Hexagonal standoff with a threaded hole at each end, for spacing boards and panels.
feature({
  name: "hex_standoff",
  label: "Hex standoff",
  doc: "Hexagonal spacer with a tapped hole at both ends.",
  group: "fasteners",
  params: {
    length: { type: "length", default: 20, min: 2, doc: "length" },
    width:  { type: "length", default: 5.5, min: 2, doc: "width across flats" },
    hole:   { type: "length", default: 2.5, min: 0.5, doc: "core hole diameter, 2.5 for M3" },
    depth:  { type: "length", default: 6, min: 0.5, doc: "depth of each hole" },
  },
  example: { length: 12 },
  build(c, p) {
    if (p.hole >= p.width * 0.9) throw new Error("the hole is as wide as the standoff");
    const s = c.sketch("XY", [{ type: "polygon", center: [0, 0], sides: 6, d: p.width / Math.cos(Math.PI / 6), inscribed: false }]);
    const body = c.extrude({ profile: s, distance: p.length });
    const d = Math.min(p.depth, p.length / 2);
    c.hole({ on: body + ".end", at: [[0, 0]], d: p.hole, depth: d });
    c.hole({ on: body + ".start", at: [[0, 0]], d: p.hole, depth: d });
    c.body("Standoff " + p.length);
  },
});
