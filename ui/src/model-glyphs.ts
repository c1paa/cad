/** Solid CAD pictograms. Closed faces carry the shape; a short arrow or a cut shows the action. */
export type Paint = "steel" | "steelTop" | "steelSide" | "blue" | "blueTop" | "blueSide" | "amber" | "amberTop" | "amberSide" | "void";
type Layer = readonly [d: string, fill: Paint | null, stroke?: "edge" | "blue" | "amber", dashed?: boolean];
const P = (d: string, fill: Paint, outlined = true): Layer => [d, fill, outlined ? "edge" : undefined];
const L = (d: string, stroke: "edge" | "blue" | "amber" = "edge", dashed = false): Layer => [d, null, stroke, dashed];
const face = (d: string, a: Paint): Layer => P(d, a, false);
type Family = "steel" | "blue" | "amber";
const shades: Record<Family, readonly [Paint, Paint, Paint]> = {
  steel: ["steelTop", "steel", "steelSide"],
  blue: ["blueTop", "blue", "blueSide"],
  amber: ["amberTop", "amber", "amberSide"],
};
function block(x: number, y: number, w: number, h: number, tone: Family, z = Math.max(1.5, w * .3)): Layer[] {
  const [top, front, side] = shades[tone], m = x + w / 2, r = x + w;
  return [
    face("M"+x+" "+y+" "+m+" "+(y-z)+" "+r+" "+y+" "+m+" "+(y+z)+"Z", top),
    face("M"+x+" "+y+" "+m+" "+(y+z)+"v"+h+"L"+x+" "+(y+h)+"Z", front),
    face("M"+m+" "+(y+z)+" "+r+" "+y+"v"+h+"L"+m+" "+(y+z+h)+"Z", side),
    L("M"+x+" "+y+" "+m+" "+(y-z)+" "+r+" "+y+"v"+h+"L"+m+" "+(y+z+h)+" "+x+" "+(y+h)+"Z M"+x+" "+y+" "+m+" "+(y+z)+" "+r+" "+y+"M"+m+" "+(y+z)+"v"+h),
  ];
}
const plate = (y: number, tone: Family): Layer[] => {
  const [top, front, side] = shades[tone];
  return [
    face("M3 "+y+" 12 "+(y-3.5)+" 21 "+y+" 12 "+(y+3.5)+"Z", top),
    face("M3 "+y+" 12 "+(y+3.5)+" 21 "+y+"v2.5l-9 3.5-9-3.5Z", front),
    face("M12 "+(y+3.5)+" 21 "+y+"v2.5l-9 3.5Z", side),
    L("M3 "+y+" 12 "+(y-3.5)+" 21 "+y+"v2.5l-9 3.5-9-3.5Z M3 "+y+"l9 3.5 9-3.5"),
  ];
};
const ring = (d: string, color: Paint): Layer => P(d, color);
const fillArrowUp = (color: Paint): Layer => P("M12 2l4.6 5H14v5h-4V7H7.4Z", color);
const fillArrowDown = (color: Paint): Layer => P("M10 2h4v5h2.6L12 12 7.4 7H10Z", color);
const panel = (d: string, tone: Family): Layer => P(d, shades[tone][0]);
const flow = (d: string, tone: "blue" | "amber" = "blue"): Layer => L(d, tone);

export const solidGlyphs: Readonly<Record<string, Layer[]>> = {
  box: block(3, 8, 18, 8, "steel", 4),
  bodies: block(3, 8, 18, 7.5, "steel", 4),
  component: [...block(3, 8, 13, 7, "steel", 3.5), flow("M19 11v9m-4.5-4.5h9","amber")],
  instance: [...block(2, 8, 12, 8, "steel", 3), flow("M16 7l5 3v8l-5 3m.5-8h5m-2-2 2 2-2 2")],
  sketch: [panel("M3 4h13v13H3Z","steel"), L("M5 7h8m-8 3h4"), P("M10 20l1-4L19 6l3 2-8 10Z","amberTop")],
  extrude: [...block(3, 12, 18, 6, "blue", 3.2), fillArrowUp("blueTop")],
  revolve: [face("M13 5q7 1 7 5v8q-2 3-7 3Z","steel"), L("M13 4v17m0-16q7 1 7 5v8q-2 3-7 3"), P("M19 11l3 2.5-3 3v-1.6c-3 3.6-15 3.9-16-1q-.8-3.5 6-4.7v1.7q-4 1-3.7 2.4c.5 2 9.5 2 13-.9Z","blueTop")],
  sweep: [
    P("M3 19c0-6 4-9 10-10 2.7-.5 3.3-2.3 2.8-4.7l4.8 1.2c.2 4.7-2 7.3-6.2 8-4 .7-5.7 2.4-5.8 5.5l-2.8 2.5Z","blue"),
    face("M3.3 17.4c.8-4.6 4.3-7.3 9.7-8.4 2.7-.5 3.3-2.3 2.8-4.7l2.4.6c.4 3.2-.8 5.2-4.2 5.9-4.9 1-7.6 3.5-8 7.4Z","blueTop"),
    P("M3 19l2.8 2.5 2.8-2.5-2.8-2.1Z","blueSide"),
  ],
  loft: [P("M8 5h8l5 13-9 3-9-3Z","steel"), face("M12 6h4l5 12-9 3Z","steelSide"), L("M12 6v15"), P("M8 4h8l1 2-5 2-5-2Z","blueTop"), P("M3 17l9 3 9-3v2l-9 3-9-3Z","steelTop")],
  coil: [flow("M5 6c0-4 14-4 14 0S5 9 5 13s14 3 14 6-14 3-14 0m14-13c0 3-14 3-14 6","blue")],
  thread: [P("M7 6h10v13c0 2.7-10 2.7-10 0Z","steel"), P("M7 6c0-2.7 10-2.7 10 0s-10 2.7-10 0Z","steelTop"), flow("M5 9.5l14-2M5 12.5l14-2M5 15.5l14-2M5 18.5l14-2","blue")],
  pipe: [P("M3 4h9a8 8 0 0 1 8 8v9h-6v-8a3 3 0 0 0-3-3H3Z","blue"), L("M3 6h8c4 0 7 3 7 8v5"), P("M14 20h6v2h-6Z","blueTop")],
  hole: [
    face("M2 14l5-4h14l-4 4h-3.5c0-2.8-7-2.8-7 0Z","steelTop"),
    face("M2 14h4.5c0 2.9 7 2.9 7 0H17v6H2Z","steel"),
    face("M17 14l4-4v6l-4 4Z","steelSide"),
    face("M7 14c0-3.3 7-3.3 7 0s-7 3.3-7 0Z","void"),
    L("M2 14l5-4h14v6l-4 4H2Z M17 14l4-4m-4 4v6 M7 14c0-3.3 7-3.3 7 0s-7 3.3-7 0Z"),
    P("M9 1.5h3v2.7h2.1l-3.6 3.5-3.6-3.5H9Z","amberTop")
  ],
  // Identical stock and viewpoint. Only the treated edge changes: a roll or a bevel.
  fillet: [
    face("M2.5 7.5h8.5c4.15 0 7.5 3.35 7.5 7.5v7H2.5Z","steel"),
    face("M2.5 7.5 7.5 3.5H16l-5 4Z","steelTop"),
    face("M18.5 15l5-4v7l-5 4Z","steelSide"),
    face("M11 7.5l5-4c4.15 0 7.5 3.35 7.5 7.5l-5 4c0-4.15-3.35-7.5-7.5-7.5Z","amberTop"),
    L("M2.5 7.5 7.5 3.5H16c4.15 0 7.5 3.35 7.5 7.5v7l-5 4H2.5V7.5H11c4.15 0 7.5 3.35 7.5 7.5v7M11 7.5l5-4m2.5 11.5 5-4"),
  ],
  chamfer: [
    face("M2.5 7.5H11l7.5 7.5v7H2.5Z","steel"),
    face("M2.5 7.5 7.5 3.5H16l-5 4Z","steelTop"),
    face("M18.5 15l5-4v7l-5 4Z","steelSide"),
    face("M11 7.5l5-4 7.5 7.5-5 4Z","amberTop"),
    L("M2.5 7.5 7.5 3.5H16l7.5 7.5v7l-5 4H2.5V7.5H11l7.5 7.5v7M11 7.5l5-4m2.5 11.5 5-4"),
  ],
  shell: [P("M3 8l9-4 9 4v11l-9 3-9-3Z","steel"), face("M12 12l9-4v11l-9 3Z","steelSide"), P("M3 8l9-4 9 4-9 4Z M7 8l5 2.1L17 8l-5-2.1Z","steelTop"), face("M7 8l5-2.1L17 8l-5 2.1Z","void"), L("M12 12v10")],
  offset_face: [...plate(16,"steel"), ...plate(8,"amber"), flow("M21 5v9m-2-2 2 2 2-2","amber")],
  draft: [P("M4 20l3-14 8-2 5 14-8 3Z","steel"), P("M7 6l8-2 5 14-8 3Z","amber"), L("M7 6 12 21")],
  thicken: [P("M3 12Q12 6 21 12v6q-9-6-18 0Z","steel"), P("M3 12Q12 6 21 12v2Q12 8 3 14Z","amberTop"), flow("M12 2v5m-2-2 2 2 2-2","amber")],
  split: [...block(2, 9, 8, 7,"steel",2.5), ...block(14, 9, 8, 7,"steel",2.5), P("M11 3h2v18h-2Z","amberTop",false)],
  mirror: [P("M3 19l6-12v12Z","blueTop"), P("M15 7l6 12h-6Z","amberTop"), L("M12 3v18","edge",true)],
  pattern_linear: [...block(2, 9, 6, 6,"blue",2), ...block(9, 9, 6, 6,"steel",2), ...block(16, 9, 6, 6,"steel",2), flow("M4 20h15m-2-2 2 2-2 2")],
  pattern_circular: [
    L("M12 4a8 8 0 1 1-.1 0","edge",true),
    ...block(9.5,5,5,3.8,"blue",1.3), ...block(17,11,5,3.8,"steel",1.3),
    ...block(13,19,5,3.8,"steel",1.3), ...block(6,19,5,3.8,"steel",1.3), ...block(2,11,5,3.8,"steel",1.3)
  ],
  pattern_points: [
    ...block(3,4,5,3.8,"blue",1.3), ...block(16,4,5,3.8,"steel",1.3), ...block(3,16,5,3.8,"steel",1.3), ...block(16,16,5,3.8,"steel",1.3),
    P("M11 11.5a1.5 1.5 0 1 0 3 0 1.5 1.5 0 1 0-3 0Z","amberTop")
  ],
  pattern_path: [
    L("M3 20Q5 6 21 5","edge",true),
    ...block(2,15,5,3.8,"blue",1.3), ...block(7,7,5,3.8,"steel",1.3), ...block(15,3,5,3.8,"steel",1.3)
  ],
  plane: [P("M4 9l16-5v11L4 20Z","amberTop"), L("M4 9l16-5v11L4 20Z")],
  axis: [flow("M4 20 20 4m-6 0h6v6"), L("M8 13l3 3m3-9 3 3")],
  point: [flow("M12 2v6m0 8v6M2 12h6m8 0h6"), P("M9 12a3 3 0 1 0 6 0 3 3 0 1 0-6 0Z","amberTop")],
  surface_extrude: [P("M3 14l10-7 6 4-10 7Z","blueTop"), P("M9 18l10-7v4L9 22Z","blueSide"), flow("M15 8V2m-2 2 2-2 2 2")],
  surface_revolve: [P("M7 4h10q-5 8 0 16H7q5-8 0-16Z","blue"), P("M7 4q5-3 10 0-5 3-10 0Z","blueTop"), flow("M5 13q7 4 14-.2m-2-1 2 1-1 2","amber")],
  surface_loft: [P("M3 18 8 5h8l5 13-9-2Z","blue"), L("M8 5q4-3 8 0m-4 2v9"), P("M3 18l9-2 9 2-9 3Z","blueTop")],
  patch: [P("M3 8l10-4 8 5-3 10H7Z","blueTop"), P("M7 9l6-2 5 3-2 5h-6Z","blue"), L("M7 9l6-2 5 3")],
  trim_surface: [P("M3 5h17l-9 14H3Z","steel"), flow("M20 5l-9 14m9-10v2m0 3v2m0 3h-5","amber")],
  extend_surface: [P("M3 7q5-2 10 0v11q-5-2-10 0Z","steel"), P("M13 7q4-2 8 0v11q-4-2-8 0Z","blueTop"), L("M13 7v11")],
  offset_surface: [P("M3 16q9-6 18 0v2q-9-5-18 0Z","steel"), P("M3 7q9-6 18 0v2q-9-5-18 0Z","amberTop"), flow("M12 13v-5m-2 2 2-2 2 2","amber")],
  stitch: [P("M3 4h6v16H3Z","blue"), P("M15 4h6v16h-6Z","steel"), flow("M9 6l6 3m-6 1 6 3m-6 1 6 3","amber")],
  flat: [P("M3 6h18v12H3Z","steelTop"), L("M8 6v12m8-12v12","amber",true)],
  sheet_metal: [P("M3 6l7-2 4 9 7 3-7 4-7-3Z","steel"), P("M3 6l7-2 4 9-7 4Z","blueTop")],
  flange: [P("M3 16h10a3 3 0 0 0 3-3V4h5v9a8 8 0 0 1-8 8H3Z","steel"), P("M16 4h5v9a8 8 0 0 1-8 8v-5a3 3 0 0 0 3-3Z","amberTop")],
  joint: [P("M2 8h6v8H2Zm14 0h6v8h-6Z","steel"), L("M8 12h2m4 0h2"), P("M10 12a2 2 0 1 0 4 0 2 2 0 1 0-4 0Z","amberTop")],
  coupling: [ring("M2 8a4.5 4.5 0 1 0 9 0 4.5 4.5 0 1 0-9 0Z","steel"), ring("M13 16a4.5 4.5 0 1 0 9 0 4.5 4.5 0 1 0-9 0Z","blue"), flow("M9 7l7 6m-9-2 7 6","amber")],
  section: [P("M3 7l7-4v18l-7-4Z","steel"), P("M13 3l8 4v10l-8 4Z","amber"), L("M15 8l2-2m-2 6 5-4m-5 8 5-4")],
  interference: [P("M3 6h10v13H3Z","steel"), P("M11 3h10v13H11Z","blue"), P("M11 6h2v10h-2Z","amberTop",false)],
  stress: [P("M3 17q9 5 18 0v3H3Z","steel"), fillArrowDown("amberTop")],
  motion: [flow("M3 13a9 9 0 0 1 15-6m3 4a9 9 0 0 1-15 7"), flow("M16 7h3V4m-10 14H6v3"), P("M10 8l6 4-6 4Z","amberTop")],
  motion_anim: [P("M3 6h18v14H3Z","steelSide"), P("M9 9l7 4-7 4Z","blueTop")],
  render: [P("M3 8h4l2-3h6l2 3h4v11H3Z","steel"), P("M9 13a3 3 0 1 0 6 0 3 3 0 1 0-6 0Z","blueTop")],
  cam: [P("M8 3h8v7l-4 4-4-4Z","steelTop"), flow("M12 15v4m-4 0h8M3 22h18","amber")],
  drawing: [P("M4 3h16v18H4Z","steelTop"), P("M7 7h10v7H7Z","blue"), L("M9 17h8")],
  bom: [P("M3 5h18v14H3Z","steel"), P("M3 5h18v4H3Z","blueTop"), L("M3 13h18m-12-4v10")],
  op_join: [P("M2 7h9v-3h11v13H13v3H2Z","steel"), P("M11 4h11v13H11Z","amber"), L("M4 12h5m-2.5-2.5v5")],
  op_cut: [P("M2 6h10v6h6v8H2Z","steel"), L("M15 6h7v10h-2","amber",true), P("M12 6h5v3h-5Z","amberTop",false)],
  op_intersect: [L("M3 4h12v11H3Z M9 9h12v11H9Z"), P("M9 9h6v6H9Z","amberTop")],
  op_new: [...block(1.5,9,8,7,"steel",2.4), ...block(13,9,9,7,"blue",2.6)],
  cylinder: [P("M5 7h14v11c0 4-14 4-14 0Z","steel"), P("M5 7c0-4 14-4 14 0s-14 4-14 0Z","steelTop"), L("M15 11v6")],
  sphere: [P("M3 12a9 9 0 1 0 18 0 9 9 0 1 0-18 0Z","blue"), P("M5 10c1-5 8-7 11-2 1 2-7 4-11 2Z","blueTop",false)],
  torus: [P("M2 12a10 6 0 1 0 20 0 10 6 0 1 0-20 0Z M7.5 12a4.5 2 0 1 0 9 0 4.5 2 0 1 0-9 0Z","blue"),
    flow("M4 10q8-6 16 0")],
  reference: [P("M3 8l9-4 9 4v8l-9 4-9-4Z","steelSide"), L("M3 8l9 4 9-4m-9 4v8"), flow("M5 19l6-6m-5 0h5v5")],
  recognize: [...block(2,8,12,7,"steel",2.5), P("M18 10l1.5 4 3.5 1-3.5 1-1.5 4-1.5-4-3.5-1 3.5-1Z","amberTop")],
  combine: [P("M2 7h10v12H2Z","steel"), P("M11 4h11v12H11Z","amberTop"), L("M7 10v6m-3-3h6")],
  delete_body: [...block(2,8,14,7,"steel",3), flow("M16 14l6 6m0-6-6 6","amber")],
  delete_face: [...block(3,8,17,7,"steel",4), P("M3 8l8.5-4L20 8l-8.5 4Z","amber"), L("M9 7l5 2m0-2-5 2")],
  scale: [P("M3 12h8v8H3Z","steel"), L("M3 8V3h18v17h-6","blue",true), flow("M12 12l6-6m-4 0h4v4")],
  measure: [P("M3 15 15 3l6 6L9 21Z","steelTop"), flow("M6 12l2 2m1-5 2 2m1-5 2 2")],
  turntable: [P("M3 15c0-4 18-4 18 0v3c0 4-18 4-18 0Z","steel"), P("M3 15c0-4 18-4 18 0s-18 4-18 0Z","blue"), flow("M12 2v8m-2-2 2 2 2-2","amber")],
  explode: [P("M9 9h6v6H9Z","steelTop"), flow("M7 7 3 3m0 3V3h3m11 4 4-4m-3 0h3v3M7 17l-4 4m0-3v3h3m11-4 4 4m-3 0h3v-3")],
  library: [P("M3 4h4v16H3Z","steelTop"), P("M9 4h4v16H9Z","blueTop"), P("M15 5l4-1 3 15-4 1Z","steel"), L("M3 16h4m2 0h4")],
  import: [P("M3 14v6h18v-6h-3v3H6v-3Z","steel"), fillArrowDown("amberTop")],
  export: [P("M3 14v6h18v-6h-3v3H6v-3Z","steel"), fillArrowUp("blueTop")],
  material_rail: [P("M12 3 21 8v8l-9 5-9-5V8Z","steel"), face("M3 8l9-5 9 5-9 5Z","amberTop"), face("M12 13l9-5v8l-9 5Z","steelSide"), L("M3 8l9 5 9-5m-9 5v8")],
  properties: [P("M4 3h16v18H4Z","steelSide"), P("M7 6h10v4H7Z","blueTop"), L("M7 13h10m-10 4h6")],
  requirements: [P("M4 3h16v18H4Z","steelSide"), flow("M7 8l1 1 3-3m-4 9 1 1 3-3","amber"), L("M13 8h4m-4 7h4")],
  film: [P("M3 6h18v12H3Z","steelSide"), L("M7 6v12m10-12v12M3 10h4m-4 4h4m10-4h4m-4 4h4"), P("M10 9l5 3-5 3Z","blueTop")],
};
