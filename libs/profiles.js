// Structural sections, extruded along Z from the XY plane.
const LEN = { type: "length", default: 100, min: 0.1, doc: "length" };
const sq = s => [{ type: "rect", center: [0, 0], w: s, h: s }];

feature({
  name: "t_slot",
  label: "T-slot profile",
  group: "profiles",
  doc: "Aluminium T-slot profile: 2020, 3030, 4040 and doubled ones such as 2040.",
  params: { size: { type: "enum", options: ["2020", "2040", "3030", "3060", "4040", "4080"], default: "2020", doc: "outer size" }, length: LEN },
  example: { size: "2020", length: 300 },
  build(c, p) {
    const s = +p.size.slice(0, 2), n = +p.size.slice(2) / s, k = s / 20;
    const open = s === 20 ? 6 : 8, lip = 1.8 * k, wide = 11 * k, deep = 6 * k, bore = s === 20 ? 4.2 : s === 30 ? 6.8 : 6.8;
    const shapes = [{ type: "rect", center: [0, 0], w: s, h: s * n, r: 1 * k }];
    const slot = (x, y, a) => {
      const q = [[-open / 2, 0.01], [-open / 2, -lip], [-wide / 2, -lip], [-wide / 2, -lip - 1.5 * k], [-open / 2 + 0.2, -deep], [open / 2 - 0.2, -deep], [wide / 2, -lip - 1.5 * k], [wide / 2, -lip], [open / 2, -lip], [open / 2, 0.01]];
      const r = (a * Math.PI) / 180;
      return q.map(([u, v]) => [x + u * Math.cos(r) - v * Math.sin(r), y + u * Math.sin(r) + v * Math.cos(r)]);
    };
    c.extrude({ profile: c.sketch("XY", shapes), distance: p.length });
    const cuts = [], H = (s * n) / 2;
    for (let i = 0; i < n; i++) {
      const y = -H + s * (i + 0.5);
      cuts.push({ type: "polyline", closed: true, pts: slot(s / 2, y, -90) }, { type: "polyline", closed: true, pts: slot(-s / 2, y, 90) }, { type: "circle", center: [0, y], d: bore });
    }
    cuts.push({ type: "polyline", closed: true, pts: slot(0, H, 0) }, { type: "polyline", closed: true, pts: slot(0, -H, 180) });
    c.extrude({ profile: c.sketch("XY", cuts), extent: "through", op: "cut" });
    c.body(`Profile ${p.size} L${p.length}`);
  },
});

feature({
  name: "tube",
  label: "Tube",
  group: "profiles",
  doc: "Round or rectangular tube.",
  params: {
    shape: { type: "enum", options: ["round", "rect"], default: "round", doc: "section" },
    w: { type: "length", default: 20, min: 0.1, doc: "outer diameter or width" },
    h: { type: "length", doc: "height of a rectangular tube; default: square" },
    wall: { type: "length", default: 2, min: 0.05, doc: "wall thickness" },
    length: LEN,
  },
  example: { shape: "rect", w: 40, h: 20, wall: 2, length: 200 },
  build(c, p) {
    const h = p.h || p.w;
    if (2 * p.wall >= Math.min(p.w, h)) throw new Error("the wall is thicker than half of the tube");
    const s = p.shape === "round"
      ? [{ type: "circle", center: [0, 0], d: p.w }, { type: "circle", center: [0, 0], d: p.w - 2 * p.wall }]
      : [{ type: "rect", center: [0, 0], w: p.w, h, r: 1.5 * p.wall }, { type: "rect", center: [0, 0], w: p.w - 2 * p.wall, h: h - 2 * p.wall, r: 0.5 * p.wall }];
    c.extrude({ profile: c.sketch("XY", s), distance: p.length });
    c.body(p.shape === "round" ? `Tube ${p.w}x${p.wall}` : `Tube ${p.w}x${h}x${p.wall}`);
  },
});

feature({
  name: "beam",
  label: "Beam",
  group: "profiles",
  doc: "I, U, L or T section.",
  params: {
    shape: { type: "enum", options: ["I", "U", "L", "T"], default: "I", doc: "section" },
    w: { type: "length", default: 50, min: 1, doc: "flange width" },
    h: { type: "length", default: 100, min: 1, doc: "height" },
    web: { type: "length", default: 5, min: 0.1, doc: "web thickness" },
    flange: { type: "length", default: 7, min: 0.1, doc: "flange thickness" },
    length: LEN,
  },
  example: { shape: "L", w: 40, h: 40, web: 4, flange: 4, length: 200 },
  build(c, p) {
    const { w, h, web: t, flange: f } = p, x = w / 2, y = h / 2;
    const P = {
      I: [[-x, -y], [x, -y], [x, -y + f], [t / 2, -y + f], [t / 2, y - f], [x, y - f], [x, y], [-x, y], [-x, y - f], [-t / 2, y - f], [-t / 2, -y + f], [-x, -y + f]],
      U: [[0, 0], [w, 0], [w, f], [t, f], [t, h - f], [w, h - f], [w, h], [0, h]],
      L: [[0, 0], [w, 0], [w, f], [t, f], [t, h], [0, h]],
      T: [[-x, 0], [x, 0], [x, f], [t / 2, f], [t / 2, h], [-t / 2, h], [-t / 2, f], [-x, f]],
    };
    c.extrude({ profile: c.sketch("XY", [{ type: "polyline", closed: true, pts: P[p.shape] }]), distance: p.length });
    c.body(`${p.shape} beam ${w}x${h}`);
  },
});
