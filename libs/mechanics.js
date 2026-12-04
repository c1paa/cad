// Bought-in parts and printed enclosures.
const BEARINGS = { "623": [3, 10, 4], "624": [4, 13, 5], "625": [5, 16, 5], "608": [8, 22, 7], "6000": [10, 26, 8], "6001": [12, 28, 8], "6002": [15, 32, 9], "6003": [17, 35, 10], "6004": [20, 42, 12], "6200": [10, 30, 9], "6201": [12, 32, 10], "6202": [15, 35, 11], "688": [8, 16, 5], "6800": [10, 19, 5], "6805": [25, 37, 7] };

feature({
  name: "ball_bearing",
  label: "Ball bearing",
  group: "mechanics",
  doc: "Deep groove ball bearing with rings, balls and shields left out. Stands on the XY plane.",
  params: { code: { type: "enum", options: Object.keys(BEARINGS), default: "608", doc: "bearing code" }, detail: { type: "enum", options: ["simple", "balls"], default: "simple", doc: "balls shows the inside" } },
  example: { code: "608" },
  build(c, p) {
    const [d, D, B] = BEARINGS[p.code], t = (D - d) / 2, rm = (D + d) / 4, ball = t * 0.6, ring = t * 0.28, e = Math.min(0.3, B / 12);
    const bev = (r0, r1) => [{ type: "polyline", closed: true, pts: [[r0 + e, 0], [r1 - e, 0], [r1, e], [r1, B - e], [r1 - e, B], [r0 + e, B], [r0, B - e], [r0, e]] }];
    if (p.detail === "balls") {
      c.revolve({ profile: c.sketch("XZ", bev(d / 2, d / 2 + ring)), axis: "Z" });
      c.revolve({ profile: c.sketch("XZ", bev(D / 2 - ring, D / 2)), axis: "Z", op: "new" });
      c.torus({ d: 2 * rm, d2: ball, at: [0, 0, B / 2], op: "cut" });
      const n = Math.floor((Math.PI * 2 * rm) / (ball * 1.25));
      for (let i = 0; i < n; i++) { const a = (2 * Math.PI * i) / n; c.sphere({ d: ball, at: [rm * Math.cos(a), rm * Math.sin(a), B / 2], op: "new" }); }
    } else {
      c.revolve({ profile: c.sketch("XZ", bev(d / 2, D / 2)), axis: "Z" });
      const g = Math.min(0.4, B / 10);
      for (const z of [0, B - g]) c.extrude({ profile: c.sketch("XY", [{ type: "circle", center: [0, 0], d: D - 2 * ring }, { type: "circle", center: [0, 0], d: d + 2 * ring }], { offset: z }), distance: g, op: "cut" });
    }
    c.body(`Bearing ${p.code}`);
  },
});

const NEMA = { "8": [20.4, 16, 15, 4, "M2"], "11": [28.2, 23, 22, 5, "M2.5"], "14": [35.2, 26, 22, 5, "M3"], "17": [42.3, 31, 22, 5, "M3"], "23": [56.4, 47.14, 38.1, 6.35, "M5"] };
feature({
  name: "stepper",
  label: "Stepper motor",
  group: "mechanics",
  doc: "NEMA stepper motor. The mounting face lies in the XY plane, the shaft points to +Z.",
  params: { nema: { type: "enum", options: Object.keys(NEMA), default: "17", doc: "frame size" }, length: { type: "length", default: 40, min: 10, doc: "body length" }, shaft: { type: "length", default: 24, min: 1, doc: "shaft length" } },
  example: { nema: "17", length: 40 },
  build(c, p) {
    const [s, hole, boss, sh, m] = NEMA[p.nema], h = hole / 2;
    c.extrude({ profile: c.sketch("XY", [{ type: "rect", center: [0, 0], w: s, h: s }]), distance: -p.length });
    c.chamfer({ edges: { parallel: "Z" }, d: s * 0.1 });
    c.cylinder({ d: boss, h: 2 });
    c.hole({ on: "XY", at: [[h, h], [-h, h], [h, -h], [-h, -h]], screw: m, fit: "tap", depth: 4.5 });
    c.cylinder({ d: sh, h: p.shaft });
    c.body(`NEMA ${p.nema} motor`);
  },
});

feature({
  name: "enclosure",
  label: "Enclosure",
  group: "mechanics",
  doc: "Printed box with a screwed lid. Makes two bodies: the box and the lid placed above it.",
  params: {
    inner: { type: "any", default: [80, 50, 30], doc: "[x, y, z] of the room inside" },
    wall: { type: "length", default: 2, min: 0.8, doc: "wall thickness" },
    corner: { type: "length", default: 4, min: 0.5, doc: "outer corner radius" },
    screw: { type: "enum", options: ["M2", "M2.5", "M3", "M4"], default: "M3", doc: "lid screws, cut straight into the plastic" },
    gap: { type: "length", default: 0.2, min: 0, doc: "play of the lid lip" },
    lift: { type: "length", default: 10, doc: "distance between box and lid" },
  },
  example: { inner: [100, 60, 35], wall: 2 },
  build(c, p) {
    const [x, y, z] = p.inner, w = p.wall, X = x + 2 * w, Y = y + 2 * w, Z = z + w;
    const tap = { M2: 1.6, "M2.5": 2.05, M3: 2.5, M4: 3.3 }[p.screw], d = { M2: 2.4, "M2.5": 2.9, M3: 3.4, M4: 4.5 }[p.screw];
    const post = tap + 4, px = x / 2 - post / 2 + 0.5, py = y / 2 - post / 2 + 0.5, at = [[px, py], [-px, py], [px, -py], [-px, -py]];
    c.extrude({ profile: c.sketch("XY", [{ type: "rect", center: [0, 0], w: X, h: Y, r: p.corner }]), distance: Z });
    c.extrude({ profile: c.sketch("XY", [{ type: "rect", center: [0, 0], w: x, h: y, r: Math.max(0.3, p.corner - w) }], { offset: w }), distance: z, op: "cut" });
    c.extrude({ profile: c.sketch("XY", at.map(q => ({ type: "circle", center: q, d: post })), { offset: w / 2 }), distance: Z - w / 2 - 2 * w });
    c.hole({ on: { origin: [0, 0, Z - 1.5 * w], normal: "Z", x: [1, 0, 0] }, at, d: tap, depth: Math.min(12, z * 0.6) });
    const zl = Z + p.lift, g = p.gap;
    c.extrude({ profile: c.sketch("XY", [{ type: "rect", center: [0, 0], w: X, h: Y, r: p.corner }], { offset: zl }), distance: w, op: "new" });
    const lid = c.find({ faces: { max: "Z" } })[0].body;
    const lip = [{ type: "rect", center: [0, 0], w: x - 2 * g, h: y - 2 * g, r: Math.max(0.3, p.corner - w) }];
    c.extrude({ profile: c.sketch("XY", lip, { offset: zl - 1.5 * w }), distance: 1.5 * w, targets: [lid], op: "join" });
    c.hole({ on: { origin: [0, 0, zl + w], normal: "Z", x: [1, 0, 0] }, at, d, targets: [lid] });
    c.body("Box"); c.body("Lid");
  },
});

feature({
  name: "vent_grid",
  label: "Vent grid",
  group: "mechanics",
  op: "cut",
  doc: "Cuts a honeycomb or slot grid through a wall. Put it on a flat face.",
  params: {
    on: { type: "face", required: true, doc: "flat face" },
    at: { type: "any", default: [0, 0], doc: "[x, y] offset of the middle from the middle of the face" },
    w: { type: "length", default: 30, min: 1, doc: "width of the field" },
    h: { type: "length", default: 20, min: 1, doc: "height of the field" },
    cell: { type: "length", default: 4, min: 0.5, doc: "size of one opening" },
    web: { type: "length", default: 1.2, min: 0.2, doc: "material between openings" },
    style: { type: "enum", options: ["honeycomb", "slots"], default: "honeycomb", doc: "pattern" },
    depth: { type: "length", default: 5, min: 0.1, doc: "how deep to cut; more than the wall thickness" },
  },
  example: { on: "f1.top", w: 40, h: 20 },
  build(c, p) {
    const f = c.host.plane(p.on);
    const mid = c.host.point(p.on);
    const s = [];
    if (p.style === "slots") {
      const n = Math.floor((p.w + p.web) / (p.cell + p.web)), w0 = -((n - 1) * (p.cell + p.web)) / 2;
      for (let i = 0; i < n; i++) { const x = w0 + i * (p.cell + p.web), k = p.h / 2 - p.cell / 2; s.push({ type: "slot", a: [x, -k], b: [x, k], w: p.cell }); }
    } else {
      const dx = p.cell + p.web, dy = (dx * Math.sqrt(3)) / 2, nx = Math.floor(p.w / dx / 2), ny = Math.floor(p.h / dy / 2);
      for (let j = -ny; j <= ny; j++) for (let i = -nx; i <= nx; i++) {
        const x = i * dx + (j & 1 ? dx / 2 : 0), y = j * dy;
        if (Math.abs(x) + p.cell / 2 <= p.w / 2 && Math.abs(y) + p.cell / 2 <= p.h / 2) s.push({ type: "polygon", center: [x, y], n: 6, af: p.cell, angle: 30 });
      }
    }
    if (!s.length) throw new Error("the field is smaller than one opening");
    const o = [0, 1, 2].map(i => mid[i] + f.x[i] * p.at[0] + f.y[i] * p.at[1]);
    c.extrude({ profile: c.sketch({ origin: o, normal: f.normal, x: f.x }, s), distance: -p.depth });
  },
});

feature({
  name: "knob",
  label: "Knob",
  group: "mechanics",
  doc: "Grip knob with a D-shaped or round bore.",
  params: { d: { type: "length", default: 25, min: 5, doc: "diameter" }, h: { type: "length", default: 15, min: 3, doc: "height" }, bore: { type: "length", default: 6, min: 0, doc: "shaft diameter" }, flat: { type: "length", default: 0.5, min: 0, doc: "depth of the flat on the shaft, 0 for a round one" }, grips: { type: "int", default: 12, min: 0, max: 60, doc: "number of grooves" } },
  example: { d: 30, h: 16, bore: 6 },
  build(c, p) {
    const body = c.cylinder({ d: p.d, h: p.h });
    c.fillet({ edges: { of: body + ".top" }, r: Math.min(p.h, p.d) * 0.1 });
    if (p.grips > 0) {
      const g = (Math.PI * p.d) / p.grips * 0.55;
      const groove = c.extrude({ profile: c.sketch("XY", [{ type: "circle", center: [p.d / 2 + g * 0.25, 0], d: g }]), extent: "through", op: "cut" });
      c.pattern_circular({ features: [groove], axis: "Z", count: p.grips });
    }
    if (p.bore > 0) {
      const r = p.bore / 2, q = r - p.flat, y = Math.sqrt(Math.max(0, r * r - q * q));
      const s = p.flat > 0 ? [{ type: "arc", c: [0, 0], a: [q, y], b: [q, -y] }, { type: "line", a: [q, -y], b: [q, y] }] : [{ type: "circle", center: [0, 0], d: p.bore }];
      c.extrude({ profile: c.sketch("XY", s), distance: p.h * 0.75, op: "cut" });
    }
    c.body("Knob");
  },
});

// linear ball bearings: shaft d, outer D, length
const LM = { LM6UU: [6, 12, 19], LM8UU: [8, 15, 24], LM10UU: [10, 19, 29], LM12UU: [12, 21, 30], LM16UU: [16, 28, 37], LM20UU: [20, 32, 42] };
feature({
  name: "linear_bearing",
  label: "Linear bearing",
  group: "mechanics",
  doc: "LM..UU linear ball bearing along Z, standing on the XY plane, with the two grooves for retaining rings.",
  params: { code: { type: "enum", options: Object.keys(LM), default: "LM8UU", doc: "bearing code" } },
  example: { code: "LM8UU" },
  build(c, p) {
    const [d, D, L] = LM[p.code], gw = 1.1, gd = Math.max(0.4, D * 0.04), g = L * 0.13;
    const pts = [[d / 2, 0], [D / 2, 0], [D / 2, g], [D / 2 - gd, g], [D / 2 - gd, g + gw], [D / 2, g + gw], [D / 2, L - g - gw], [D / 2 - gd, L - g - gw], [D / 2 - gd, L - g], [D / 2, L - g], [D / 2, L], [d / 2, L]];
    c.revolve({ profile: c.sketch("XZ", [{ type: "polyline", closed: true, pts }]), axis: "Z" });
    c.body(p.code);
  },
});

feature({
  name: "shaft_collar",
  label: "Shaft collar",
  group: "mechanics",
  doc: "Set screw collar for a round shaft, standing on the XY plane, with a tapped hole across it.",
  params: { bore: { type: "length", default: 8, min: 2, doc: "shaft diameter" }, width: { type: "length", doc: "default half the bore plus 4" } },
  example: { bore: 8 },
  build(c, p) {
    const d = p.bore, D = Math.max(d * 2, d + 8), w = p.width || d / 2 + 4, screw = d <= 6 ? 3 : d <= 12 ? 4 : 5;
    c.extrude({ profile: c.sketch("XY", [{ type: "circle", center: [0, 0], d: D }, { type: "circle", center: [0, 0], d }]), distance: w });
    c.extrude({ profile: c.sketch("YZ", [{ type: "circle", center: [0, w / 2], d: screw * 0.8 }]), distance: D, op: "cut" });
    c.body(`Collar ${d}`);
  },
});
