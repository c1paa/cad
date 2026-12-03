// A 4:1 planetary gearbox for a NEMA 17 motor, built and assembled by one script.
//   tenon run examples/planetary_gearbox.js
// The parameter "turn" is the angle of the motor: change it and every gear follows.
tenon.doc_new({ name: "Planetary gearbox" });
tenon.params_set({ set: { turn: 0, play: 0.1, gear_w: 8, height: 18 } });
const SUN = 12, PLANET = 12, RING = SUN + 2 * PLANET, N = 3, dist = (SUN + PLANET) / 2, SIDE = 42.3, HOLES = [[15.5, 15.5], [-15.5, 15.5], [15.5, -15.5], [-15.5, -15.5]];

const part = (name, color, material, extra) => tenon.component_add(Object.assign({ name, color, material }, extra));
const sketch = (component, shapes, more) => tenon.sketch(Object.assign({ component, shapes }, more)).id;
const add = (component, type, params) => tenon.feature_add({ component, type, params }).id;
const round = (d, x = 0, y = 0) => ({ type: "circle", center: [x, y], d });
const square = { type: "rect", center: [0, 0], w: SIDE, h: SIDE, r: 4 };

const motor = part("Motor", "#3a3f47", "steel", { plugin: "stepper", args: { nema: "17", length: 40, shaft: 12 } }).instance;
tenon.instance_edit({ instance: motor, fixed: true });

const housing = part("Housing", "#8fa7bf", "aluminium").instance;
const box = add("Housing", "extrude", { profile: sketch("Housing", [square, round(22.6)]), distance: "height" });
add("Housing", "extrude", { profile: sketch("Housing", [round(39)], { offset: 3 }), distance: "height", op: "cut" });
add("Housing", "custom", { plugin: "ring_gear", args: { module: 1, teeth: RING, width: "gear_w", rim: 1, backlash: "play" }, at: [0, 0, 4], op: "join" });
add("Housing", "hole", { on: box + ".start", at: HOLES, screw: "M3" });

const sun = part("Sun", "#d9a441", "brass", { plugin: "spur_gear", args: { module: 1, teeth: SUN, width: "gear_w", bore: 5, backlash: "play" } }).instance;

const carrier = part("Carrier", "#c8643c", "steel").instance;
const pins = Array.from({ length: N }, (_, k) => { const a = (2 * Math.PI * k) / N; return [dist * Math.cos(a), dist * Math.sin(a)]; });
add("Carrier", "extrude", { profile: sketch("Carrier", [round(33)], { offset: "gear_w + 1" }), distance: 3 });
add("Carrier", "extrude", { profile: sketch("Carrier", pins.map(p => round(4, p[0], p[1])), { offset: "gear_w + 1" }), distance: "-gear_w - 1" });
const shaft = add("Carrier", "extrude", { profile: sketch("Carrier", [round(8)], { offset: "gear_w + 4" }), distance: 24 });
add("Carrier", "chamfer", { edges: shaft + ".end", d: 0.6 });

const planet = part("Planet", "#e0c060", "brass", { plugin: "spur_gear", args: { module: 1, teeth: PLANET, width: "gear_w", bore: 4.1, backlash: "play" } });
const planets = [planet.instance].concat(tenon.instance_add({ component: "Planet", places: pins.slice(1).map(p => ({ at: [p[0], p[1], 0] })) }).instances.map(i => i.id ?? i));

const lid = part("Lid", "#8fa7bf", "aluminium").instance;
const plate = add("Lid", "extrude", { profile: sketch("Lid", [square, round(12)]), distance: 6 });
add("Lid", "extrude", { profile: sketch("Lid", [round(16)], { plane: plate + ".end" }), distance: 5, op: "cut" });
const seats = add("Lid", "hole", { on: plate + ".end", at: HOLES, screw: "M3", kind: "counterbore" });
const bearing = part("Bearing", "#b8bec6", "steel", { plugin: "ball_bearing", args: { code: "688", detail: "balls" } }).instance;
const screw = part("Screw", "#24272c", "steel", { plugin: "screw", args: { size: "M3", length: 25 } });
const screws = [screw.instance].concat(tenon.instance_add({ component: "Screw", places: HOLES.slice(1).map(p => ({ at: [p[0], p[1], 0] })) }).instances.map(i => i.id ?? i));

const join = (type, a, aref, b, more) => tenon.joint_add(Object.assign({ type, a: { on: a, ref: aref }, b: { on: b, ref: "origin" }, flip: true }, more));
join("rigid", motor, "origin", housing);
join("revolute", motor, [0, 0, 4], sun, { name: "Motor shaft", rot: "15 + turn" });
join("revolute", housing, [0, 0, 4], carrier, { name: "Output", rot: `turn*${SUN}/${SUN + RING}` });
planets.forEach((p, k) => join("revolute", carrier, [pins[k][0], pins[k][1], 0], p, { name: "Planet " + (k + 1), rot: `-turn*${SUN}/${SUN + RING}*${RING / PLANET}` }));
join("rigid", housing, [0, 0, "height"], lid);
join("rigid", lid, [0, 0, 1], bearing);
screws.forEach((s, k) => join("rigid", lid, `${seats}.h${k + 1}.seat`, s));
return tenon.check({});
