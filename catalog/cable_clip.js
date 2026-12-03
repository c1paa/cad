// A clip that holds a cable or tube against a flat surface, fixed with one screw.
feature({
  name: "cable_clip",
  label: "Cable clip",
  doc: "Saddle clip for a cable or tube, with a screw hole in its foot.",
  group: "fixings",
  params: {
    d:     { type: "length", default: 6, min: 1, doc: "cable diameter" },
    wall:  { type: "length", default: 1.6, min: 0.4, doc: "wall thickness" },
    width: { type: "length", default: 8, min: 2, doc: "width along the cable" },
    screw: { type: "length", default: 3.4, min: 1, doc: "screw hole diameter" },
  },
  example: { d: 8 },
  build(c, p) {
    const r = p.d / 2, R = r + p.wall, foot = p.screw * 2 + p.wall * 2;
    const s = c.sketch("XZ", [
      { type: "circle", center: [0, r], d: 2 * R },
      { type: "rect", center: [R + foot / 2 - p.wall, p.wall / 2], w: foot, h: p.wall },
    ]);
    c.extrude({ profile: s, distance: p.width, extent: "symmetric" });
    // the cable, the opening it goes in through, and nothing below the surface
    for (const sh of [{ type: "circle", center: [0, r], d: p.d }, { type: "rect", center: [0, r / 2], w: p.d, h: r }, { type: "rect", center: [0, -R / 2], w: 2 * R + 2, h: R }])
      c.extrude({ profile: c.sketch("XZ", [sh]), distance: p.width + 2, extent: "symmetric", op: "cut" });
    c.hole({ on: { faces: { normal: "Z", max: "X" } }, at: [[R + foot / 2 - p.wall, 0]], d: p.screw });
    c.body("Clip " + p.d);
  },
});
