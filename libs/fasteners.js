// Metric fasteners. Threads are shown as plain cylinders: light, and right for assemblies.
// d, pitch, cap head (ISO 4762): head d, head h, hex socket; hex head (ISO 4017): across flats, height;
// nut (ISO 4032): height; washer (ISO 7089): inner d, outer d, thickness; countersunk (ISO 10642): head d
const M = {
  M2: [2, 0.4, 3.8, 2, 1.5, 4, 1.4, 1.6, 2.2, 5, 0.3, 4.4],
  "M2.5": [2.5, 0.45, 4.5, 2.5, 2, 5, 1.7, 2, 2.7, 6, 0.5, 5.5],
  M3: [3, 0.5, 5.5, 3, 2.5, 5.5, 2, 2.4, 3.2, 7, 0.5, 6.72],
  M4: [4, 0.7, 7, 4, 3, 7, 2.8, 3.2, 4.3, 9, 0.8, 8.96],
  M5: [5, 0.8, 8.5, 5, 4, 8, 3.5, 4.7, 5.3, 10, 1, 11.2],
  M6: [6, 1, 10, 6, 5, 10, 4, 5.2, 6.4, 12, 1.6, 13.44],
  M8: [8, 1.25, 13, 8, 6, 13, 5.3, 6.8, 8.4, 16, 1.6, 17.92],
  M10: [10, 1.5, 16, 10, 8, 16, 6.4, 8.4, 10.5, 20, 2, 22.4],
  M12: [12, 1.75, 18, 12, 10, 18, 7.5, 10.8, 13, 24, 2.5, 26.88],
  M16: [16, 2, 24, 16, 14, 24, 10, 14.8, 17, 30, 3, 33.6],
  M20: [20, 2.5, 30, 20, 17, 30, 12.5, 18, 21, 37, 3, 40.32],
};
const SIZE = { type: "enum", options: Object.keys(M), default: "M5", doc: "metric size" };

feature({
  name: "screw",
  label: "Screw",
  group: "fasteners",
  doc: "Metric screw along -Z; the seat of the head lies in the XY plane, so it drops straight into a hole.",
  params: {
    size: SIZE,
    length: { type: "length", default: 16, min: 1, doc: "length under the head (whole length for countersunk)" },
    head: { type: "enum", options: ["cap", "hex", "countersunk", "set"], default: "cap", doc: "ISO 4762, ISO 4017, ISO 10642 or a headless set screw" },
    thread: { type: "enum", options: ["plain", "modelled"], default: "plain", doc: "modelled cuts a real helix: slow, only for printing" },
  },
  example: { size: "M5", length: 20, head: "cap" },
  build(c, p) {
    const [d, pitch, hd, hh, hex, af, kh, , , , , cd] = M[p.size];
    const r = d / 2, L = p.length, ch = Math.min(pitch, L / 4);
    const top = p.head === "countersunk" ? 0 : p.head === "cap" ? hh : p.head === "hex" ? kh : 0;
    // the body of revolution: x is the radius, y the height
    const pts = [[0, -L], [r - ch, -L], [r, -L + ch]];
    if (p.head === "countersunk") { const h = (cd - d) / 2; pts.push([r, -h], [cd / 2, 0]); }
    else if (p.head === "cap") pts.push([r, 0], [hd / 2, 0], [hd / 2, hh - hh * 0.08], [hd / 2 - hh * 0.08, hh]);
    else pts.push([r, 0]);
    pts.push([0, p.head === "cap" ? hh : 0]);
    c.revolve({ profile: c.sketch("XZ", [{ type: "polyline", pts, closed: true }]), axis: "Z" });
    if (p.head === "hex") c.extrude({ profile: c.sketch("XY", [{ type: "polygon", center: [0, 0], n: 6, af }]), distance: kh });
    else {
      const key = p.head === "countersunk" ? hex * 0.8 : p.head === "set" ? d / 2 : hex;
      const deep = p.head === "cap" ? hh * 0.55 : Math.min(L / 2, d * 0.5);
      c.extrude({ profile: c.sketch("XY", [{ type: "polygon", center: [0, 0], n: 6, af: key }], { offset: top }), distance: deep, op: "cut" });
    }
    if (p.thread === "modelled") {
      const turns = Math.max(1, (L - 2 * pitch) / pitch);
      c.coil({ at: [0, 0, -L - pitch * 0.5], diameter: d + pitch * 0.12, pitch, turns: turns + 1, section: "triangle_in", size: pitch * 0.82, op: "cut" });
    }
    c.body(`${p.size}x${L} ${p.head} screw`);
  },
});

feature({
  name: "nut",
  label: "Hex nut",
  group: "fasteners",
  doc: "ISO 4032 hex nut standing on the XY plane.",
  params: { size: SIZE, thread: { type: "enum", options: ["plain", "modelled"], default: "plain", doc: "modelled cuts a real helix" } },
  example: { size: "M5" },
  build(c, p) {
    const [d, pitch, , , , af, , h] = M[p.size];
    const minor = d - 1.0825 * pitch;
    c.extrude({ profile: c.sketch("XY", [{ type: "polygon", center: [0, 0], n: 6, af }]), distance: h });
    // rounded corners of the hexagon, top and bottom
    const R = af / Math.sqrt(3), q = (R - af / 2) * Math.tan(Math.PI / 6);
    c.revolve({ profile: c.sketch("XZ", [{ type: "polyline", closed: true, pts: [[0, 0], [af / 2, 0], [R + 0.01, q], [R + 0.01, h - q], [af / 2, h], [0, h]] }]), axis: "Z", op: "intersect" });
    c.cylinder({ d: minor, h: h * 3, at: [0, 0, -h], op: "cut" });
    if (p.thread === "modelled") c.coil({ at: [0, 0, -pitch], diameter: minor - pitch * 0.1, pitch, turns: h / pitch + 2, section: "triangle_out", size: pitch * 0.8, op: "cut" });
    c.body(`${p.size} nut`);
  },
});

feature({
  name: "washer",
  label: "Washer",
  group: "fasteners",
  doc: "ISO 7089 plain washer standing on the XY plane.",
  params: { size: SIZE },
  example: { size: "M5" },
  build(c, p) {
    const m = M[p.size];
    c.extrude({ profile: c.sketch("XY", [{ type: "circle", center: [0, 0], d: m[9] }, { type: "circle", center: [0, 0], d: m[8] }]), distance: m[10] });
    c.body(`${p.size} washer`);
  },
});

feature({
  name: "standoff",
  label: "Standoff",
  group: "fasteners",
  doc: "Hexagonal spacer with a through hole for a thread.",
  params: { size: SIZE, length: { type: "length", default: 15, min: 1, doc: "length" }, af: { type: "length", doc: "across flats; default follows the size" } },
  example: { size: "M3", length: 12 },
  build(c, p) {
    const m = M[p.size], af = p.af || m[5];
    c.extrude({ profile: c.sketch("XY", [{ type: "polygon", center: [0, 0], n: 6, af }, { type: "circle", center: [0, 0], d: m[0] - m[1] }]), distance: p.length });
    c.body(`${p.size}x${p.length} standoff`);
  },
});
