// Involute gears. Flanks are splines through points of the exact involute.
const rot = ([x, y], a) => [x * Math.cos(a) - y * Math.sin(a), x * Math.sin(a) + y * Math.cos(a)];
const pol = (r, a) => [r * Math.cos(a), r * Math.sin(a)];

// outline of one gear as sketch shapes; internal gears swap addendum and dedendum
function outline(m, z, alphaDeg, opt) {
  const alpha = (alphaDeg * Math.PI) / 180, rp = (m * z) / 2, rb = rp * Math.cos(alpha);
  const ra = rp + m * opt.add, rf = Math.max(rp - m * opt.ded, m * 0.2);
  const inv = a => Math.tan(a) - a;
  const half = Math.PI / (2 * z) + (2 * (opt.shift || 0) * Math.tan(alpha)) / z - (opt.backlash || 0) / (2 * rp);
  const at = r => half + inv(alpha) - inv(Math.acos(Math.min(1, rb / r))); // half angle of the tooth at radius r
  const r0 = Math.max(rb, rf);
  if (at(ra) <= 0) throw new Error("the teeth become pointed: use more teeth or a smaller addendum");
  const N = 8, shapes = [], right = [];
  for (let i = 0; i <= N; i++) { const t = i / N, r = Math.sqrt(r0 * r0 + (ra * ra - r0 * r0) * t); right.push(pol(r, -at(r))); }
  const left = right.map(([x, y]) => [x, -y]).reverse();
  for (let k = 0; k < z; k++) {
    const a = (2 * Math.PI * k) / z, R = right.map(q => rot(q, a)), L = left.map(q => rot(q, a));
    const next = rot(right[0], a + (2 * Math.PI) / z);
    shapes.push({ type: "spline", pts: R }, { type: "arc", c: [0, 0], a: R[N], b: L[0] }, { type: "spline", pts: L });
    if (rf < r0 - 1e-6) {
      const f0 = pol(rf, a + at(r0)), f1 = pol(rf, a + (2 * Math.PI) / z - at(r0));
      shapes.push({ type: "line", a: L[N], b: f0 }, { type: "arc", c: [0, 0], a: f0, b: f1 }, { type: "line", a: f1, b: next });
    } else shapes.push({ type: "arc", c: [0, 0], a: L[N], b: next });
  }
  return { shapes, rp, ra, rf };
}
const COMMON = {
  module: { type: "length", default: 1, min: 0.1, doc: "module: pitch diameter / teeth" },
  teeth: { type: "int", default: 24, min: 6, max: 300, doc: "number of teeth" },
  width: { type: "length", default: 8, min: 0.1, doc: "face width" },
  pressure_angle: { type: "angle", default: 20, min: 10, max: 30, doc: "pressure angle" },
  backlash: { type: "length", default: 0, doc: "total play at the pitch circle; 0.1 to 0.2 for printing" },
};

feature({
  name: "spur_gear",
  label: "Spur gear",
  group: "gears",
  doc: "Involute gear centred on Z. Two gears mesh at a distance of module*(teeth1+teeth2)/2. A helix angle makes it helical.",
  params: Object.assign({}, COMMON, {
    bore: { type: "length", default: 5, min: 0, doc: "bore diameter, 0 for none" },
    hub_d: { type: "length", default: 0, doc: "hub diameter" },
    hub_h: { type: "length", default: 0, doc: "hub height above the gear" },
    helix: { type: "angle", default: 0, min: -45, max: 45, doc: "helix angle; mating gears need opposite signs" },
    shift: { type: "number", default: 0, min: -1, max: 1, doc: "profile shift coefficient" },
  }),
  example: { module: 2, teeth: 20, width: 10, bore: 6 },
  build(c, p) {
    const o = outline(p.module, p.teeth, p.pressure_angle, { add: 1 + p.shift, ded: 1.25 - p.shift, shift: p.shift, backlash: p.backlash });
    if (p.helix) {
      const twist = (p.width * Math.tan((p.helix * Math.PI) / 180)) / o.rp, n = Math.max(1, Math.ceil(Math.abs(twist) / 0.35));
      const turn = (s, a) => s.map(e => { const q = Object.assign({}, e); for (const k of ["a", "b"]) if (q[k]) q[k] = rot(q[k], a); if (q.pts) q.pts = q.pts.map(v => rot(v, a)); return q; });
      const sec = [];
      for (let i = 0; i <= n; i++) sec.push(c.sketch("XY", turn(o.shapes, (twist * i) / n), { offset: (p.width * i) / n }));
      c.loft({ sections: sec });
    } else c.extrude({ profile: c.sketch("XY", o.shapes), distance: p.width });
    if (p.hub_d > 0 && p.hub_h > 0) c.cylinder({ d: p.hub_d, h: p.hub_h + p.width / 2, at: [0, 0, p.width / 2] });
    if (p.bore > 0) c.cylinder({ d: p.bore, h: (p.width + p.hub_h) * 3, at: [0, 0, -p.width - p.hub_h], op: "cut" });
    c.body(`Gear m${p.module} z${p.teeth}`);
  },
});

feature({
  name: "ring_gear",
  label: "Internal gear",
  group: "gears",
  doc: "Ring with inner teeth for planetary gears. With a sun and planets: teeth_ring = teeth_sun + 2 * teeth_planet.",
  params: Object.assign({}, COMMON, { rim: { type: "length", default: 4, min: 0.5, doc: "wall outside of the tooth roots" } }),
  example: { module: 1, teeth: 60, width: 8 },
  build(c, p) {
    const o = outline(p.module, p.teeth, p.pressure_angle, { add: 1.25, ded: 1, backlash: -p.backlash });
    c.extrude({ profile: c.sketch("XY", [{ type: "circle", center: [0, 0], d: 2 * (o.ra + p.rim) }].concat(o.shapes)), distance: p.width });
    c.body(`Ring gear m${p.module} z${p.teeth}`);
  },
});

feature({
  name: "rack",
  label: "Gear rack",
  group: "gears",
  doc: "Straight rack along X. The pitch line lies on y = 0, teeth point to +Y.",
  params: Object.assign({}, COMMON, { height: { type: "length", default: 6, min: 0.5, doc: "body below the teeth" } }),
  example: { module: 1, teeth: 20, width: 8 },
  build(c, p) {
    const m = p.module, t = Math.tan((p.pressure_angle * Math.PI) / 180), P = Math.PI * m, a = m, b = 1.25 * m, pts = [];
    for (let i = 0; i < p.teeth; i++) {
      const x = P * i + P / 2, w = P / 4 - p.backlash / 2;
      pts.push([x - w - b * t, -b], [x - w + a * t, a], [x + w - a * t, a], [x + w + b * t, -b]);
    }
    const L = P * p.teeth;
    c.extrude({ profile: c.sketch("XY", [{ type: "polyline", closed: true, pts: [[0, -b]].concat(pts, [[L, -b], [L, -b - p.height], [0, -b - p.height]]) }]), distance: p.width });
    c.body(`Rack m${m} z${p.teeth}`);
  },
});

feature({
  name: "belt_pulley",
  label: "GT2 pulley",
  group: "gears",
  doc: "Pulley for GT2 belts (2 mm pitch) with optional flanges.",
  params: {
    teeth: { type: "int", default: 20, min: 12, max: 200, doc: "number of teeth" },
    belt: { type: "length", default: 6, min: 2, doc: "belt width" },
    bore: { type: "length", default: 5, min: 0, doc: "bore" },
    flange: { type: "length", default: 1, min: 0, doc: "flange thickness, 0 for none" },
  },
  example: { teeth: 20, belt: 6, bore: 5 },
  build(c, p) {
    const rp = (p.teeth * 2) / (2 * Math.PI), ro = rp - 0.254, w = p.belt + 1, f = p.flange;
    c.cylinder({ d: 2 * ro, h: w + 2 * f });
    const g = c.sketch("XY", [{ type: "circle", center: [ro - 0.2, 0], d: 1.11 }], { offset: f });
    const tooth = c.extrude({ profile: g, distance: w, op: "cut" });
    c.pattern_circular({ features: [tooth], axis: "Z", count: p.teeth });
    if (f > 0) for (const z of [0, f + w]) c.cylinder({ d: 2 * ro + 3, h: f, at: [0, 0, z] });
    if (p.bore > 0) c.cylinder({ d: p.bore, h: 3 * w, at: [0, 0, -w], op: "cut" });
    c.body(`GT2 pulley ${p.teeth}T`);
  },
});
