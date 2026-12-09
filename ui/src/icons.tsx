import { solidGlyphs } from "./model-glyphs";

// Tenon glyphs on a 24-unit grid: body fill, primary contour, affected feature.
const I: Record<string, [string?, string?, string?]> = {
  time_first: [, "M5 6v12m13-11-8 5 8 5z"],
  time_prev: [, "M16 6l-9 6 9 6z"],
  time_next: [, "M8 6l9 6-9 6z"],
  time_last: [, "M19 6v12M6 7l8 5-8 5z"],
  rail_library: [, "M12 6C8.5 3.5 5 4 3 5v14c3-1.6 6-1.5 9 .5 3-2 6-2.1 9-.5V5c-2-1-5.5-1.5-9 1zm0 0v13m-5-9v5m10-5v5"],
  rail_appearance: [, "M12 3a9 9 0 1 0 0 18h1.7a2.1 2.1 0 0 0 1.65-3.4c-.9-1.1-.1-2.6 1.25-2.6h1.6a2.8 2.8 0 0 0 2.8-2.8A9 9 0 0 0 12 3zM7 11h.1M10 7h.1M14 7h.1M17 10h.1"],
  minus: [, "M5 12h14"],
  ellipsis: [, "M12 5h.1m-.1 7h.1m-.1 7h.1"],
  tree: [, "M4 6h6v5H4zm10 7h6v5h-6zM7 11v4.5h7"],

  extent_one: [undefined, "M5 4v16", "M8 12h13m-4-4 4 4-4 4"],
  extent_two: [undefined, "M9 4v16", "M6 12H2m2-2-2 2 2 2m8-2h10m-3-3 3 3-3 3"],
  extent_sym: [undefined, "M12 3v3m0 3v6m0 3v3", "M9 12H2m3-3-3 3 3 3m10-3h7m-3-3 3 3-3 3"],
  extent_through: [undefined, "M7 5v14m10-14v14", "M2 12h20m-3-3 3 3-3 3"],
  extent_face: [undefined, "M20 5v14", "M3 12h13m-3-3 3 3-3 3"],

  shortcuts_rail: [undefined, "M3 6h18v12H3Z M6 9h.1m3 0h.1m3 0h.1m3 0h.1m3 0h.1M6 12h.1m3 0h.1m3 0h.1m3 0h.1m3 0h.1M8 15h8"],

  continuity: [undefined, "M2 19Q5 12 10 11 M14 10Q19 9 22 4", "M12 10.5h.1 M9 7l1.5 2m4.5 3 1.5 2"],
  skoffset: [undefined, "M3 16c5-8 11-8 18 0", "M3 9c5-8 11-8 18 0m-9 0v5m-2-2 2 2 2-2"],
  tenon_mark: ["M3 5h8v4h5v6h-5v4H3Z M21 5h-7v2h4v10h-4v2h7Z", "M3 5h8v4h5v6h-5v4H3Z", "M21 5h-7v2h4v10h-4v2h7Z"],
  move: [, "M12 3v18M3 12h18M9 6l3-3 3 3M9 18l3 3 3-3M6 9l-3 3 3 3M18 9l3 3-3 3"],
  custom: ["M9 4h6v4h4v6h-4v6H9v-6H5V8h4z", "M9 4h2a1.500 1.500 0 013 0h1v4h4v2a1.500 1.500 0 010 3v1h-4v6H9v-6H5V8h4z"],
  play: [, "M7 4l13 8-13 8z"],
  pause: [, "M8 5v14M16 5v14"],
  check: ["M3 12a9 9 0 1018 0 9 9 0 00-18 0z", "M3 12a9 9 0 1018 0 9 9 0 00-18 0z", "M8 12l3 3 5-6"],
  params: [, "M4 6h16M4 12h16M4 18h16", "M9 4v4M15 10v4M7 16v4"],
  line: [undefined, "M5 19 19 5", "M3 17h4v4H3Zm14-14h4v4h-4Z"],
  rect: [undefined, "M4 5h16v14H4Z", "M2.5 17.5h3v3h-3Zm16-14h3v3h-3Z"],
  crect: [undefined, "M3 6h18v12H3Z", "M12 9v6m-3-3h6"],
  circle: [undefined, "M21 12a9 9 0 1 1-18 0 9 9 0 1 1 18 0Z", "M12 12h8m-8 0h.1"],
  arc: [undefined, "M4 17a10 10 0 0 1 16-8", "M2 17h4m-2-2v4m14-10h4m-2-2v4"],
  rect3: [undefined, "M16.5 21.2 22.2 13 7.5 2.8 1.8 11Z", "M1 11h1.600m14.100 10.200h1.600M7.500 2.800h1.600"],
  circle2: [undefined, "M21 12a9 9 0 1 1-18 0 9 9 0 1 1 18 0Z", "M3 12h18M3 10v4m18-4v4"],
  circle3: [undefined, "M21 12a9 9 0 1 1-18 0 9 9 0 1 1 18 0Z", "M12 3h.1M4.200 16.500h.1m15.600 0h.1"],
  tarc: [undefined, "M2 18h9a8 8 0 0 0 8-8V4", "M11 18h.1"],
  arcc: [undefined, "M4 16a9 9 0 0 1 16 0", "M12 16h.1M12 16 4 16m8 0 8 0"],
  cslot: [undefined, "M7 7h10a5 5 0 0 1 0 10H7A5 5 0 0 1 7 7Z", "M12 9v6M9 12h6"],
  polygonf: [undefined, "M12 3l9 5v8l-9 5-9-5V8Z", "M16 12a4 4 0 1 1-8 0 4 4 0 1 1 8 0Z"],
  patl: [undefined, "M3 7h4v4H3Zm7 0h4v4h-4Zm7 0h4v4h-4Z", "M3 17h18m-3-2 3 2-3 2"],
  patc: [undefined, "M12 2.500a2.500 2.500 0 1 0 0 5 2.500 2.500 0 1 0 0-5ZM19 14.500a2.500 2.500 0 1 0 0 5 2.500 2.500 0 1 0 0-5ZM5 14.500a2.500 2.500 0 1 0 0 5 2.500 2.500 0 1 0 0-5Z", "M12 10v2m3 2-2-1.200M9 14l2-1.200"],
  polygon: [undefined, "M12 3l9 5v8l-9 5-9-5V8Z", "M12 12v.15"],
  slot: [undefined, "M7 7h10a5 5 0 0 1 0 10H7A5 5 0 0 1 7 7Z", "M7 12h10"],
  spline: [undefined, "M3 18c5-1 5-13 10-13 3 0 3 8 8 8", "M2 18h2m8-13h2m6 8h2"],
  spoint: [undefined, "M12 4v4m0 8v4M4 12h4m8 0h4", "M12 12h.1"],
  text: [, "M5 6V4h14v2M12 4v16M9 20h6"],
  sfillet: [undefined, "M4 21v-9m8-8h9", "M4 12a8 8 0 0 1 8-8"],
  zebra: ["M4 4h16v16H4Z", "M4 4h16v16H4Z", "M4 11l7-7m-7 14L18 4m-8 16 10-10m-3 10 3-3"],
  curvature: [undefined, "M3 19c3-10 9-14 18-14", "M7 11 4 8m8-2-1-4m6 3V2"],
  schamfer: [undefined, "M4 21v-9m8-8h9", "M4 12l8-8"],
  extend: [undefined, "M3 12h7m10-8v16", "M10 12h10m-4-4 4 4-4 4"],
  trim: [undefined, "M3 7h18m-9 0v14", "M9 11l6 6m0-6-6 6"],
  ssplit: [undefined, "M3 15 10 9m4 0 7-6", "M12 5v14"],
  srotate: [undefined, "M20 12a8 8 0 1 1-3-6.2", "M17 2v4h-4M12 12h.1"],
  sscale: [undefined, "M4 20h7v-7H4Z", "M4 13V4h16v16h-9m3-10 6-6m-4 0h4v4"],
  project: ["M3 17l5-4h13l-5 4z", "M3 17l5-4h13l-5 4z", "M9 3h7v4H9zM10 9v3M15 9v3"],
  sintersect: ["M3 17l5-4h13l-5 4z", "M3 17l5-4h13l-5 4z", "M10 3h5v12h-5zM8 15h9"],
  dimension: [undefined, "M3 6v12m18-12v12", "M3 12h18m-14-3-4 3 4 3m10-6 4 3-4 3"],
  construction: [undefined, "M6 17l2-2m2-2 2-2m2-2 2-2", "M2.5 17.5h3v3h-3Zm16-14h3v3h-3Z"],
  coincident: [, "M5 19l7-7 7 4", "M9.500 12a2.500 2.500 0 105 0 2.500 2.500 0 00-5 0z"],
  hv: [, "M5 5v14M5 19h14", "M9 5v10h10"],
  parallel: [, "M5 19L13 5M11 19l8-14"],
  perpendicular: [, "M12 4v16M4 20h16", "M12 15h5v5"],
  tangent: [undefined, "M12 15a6 6 0 1 1 0-12 6 6 0 1 1 0 12Z", "M4 15h16"],
  equal: [, "M5 9h14M5 15h14"],
  concentric: [, "M4 12a8 8 0 1016 0 8 8 0 00-16 0z", "M8.500 12a3.500 3.500 0 107 0 3.500 3.500 0 00-7 0z"],
  midpoint: ["M12 8l4 7H8z", "M3 19h18", "M12 8l4 7H8z"],
  symmetric: [, "M4 6l5 6-5 6M20 6l-5 6 5 6", "M12 3v18"],
  collinear: [, "M3 19l6-6M15 9l6-6", "M11 14l3-3"],
  fix: ["M6 11h12v9H6z", "M6 11h12v9H6zM8 11V8a4 4 0 018 0v3"],
  block: ["M11 13h9v7h-9z", "M4 4h11v6M4 4v12h5", "M11 13h9v7h-9zM13 13v-2a2.500 2.500 0 015 0v2"],
  finish: [, "M4 12l5 6L20 5"],
  eye: ["M2 12s3.500-6 10-6 10 6 10 6-3.500 6-10 6S2 12 2 12z", "M2 12s3.500-6 10-6 10 6 10 6-3.500 6-10 6S2 12 2 12zM9.500 12a2.500 2.500 0 105 0 2.500 2.500 0 00-5 0z"],
  eyeoff: [, "M2 12s3.500-6 10-6c2 0 3.700.5 5.200 1.300M22 12s-3.500 6-10 6c-2 0-3.700-.5-5.200-1.300M4 20L20 4"],
  folder: ["M3 6h6l2 2h10v11H3z", "M3 6h6l2 2h10v11H3z"],
  doc: ["M6 3h8l5 5v13H6z", "M6 3h8l5 5v13H6zM14 3v5h5"],
  ai: ["M12 3l2 5.500L19.500 11 14 13.500 12 19l-2-5.500L4.500 11 10 8.500z", "M12 3l2 5.500L19.500 11 14 13.500 12 19l-2-5.500L4.500 11 10 8.500z", "M19 17v4M17 19h4"],
  people: ["M5 20c0-4 2-6 5-6s5 2 5 6z", "M7 8a3 3 0 106 0 3 3 0 00-6 0zM5 20c0-4 2-6 5-6s5 2 5 6zM15 5.500a3 3 0 010 5M17 14.500c2 .8 3 2.700 3 5.500"],
  history: [, "M4 12a8 8 0 108-8 8 8 0 00-7 4M4 4v4h4", "M12 8v4l3 2"],
  gear: [, "M9 12a3 3 0 106 0 3 3 0 00-6 0zM12 3v3M12 18v3M3 12h3M18 12h3M5.600 5.600l2.200 2.200M16.200 16.200l2.200 2.200M5.600 18.400l2.200-2.200M16.200 7.800l2.200-2.200"],
  undo: [, "M4 9h10a6 6 0 010 12h-3M8 5L4 9l4 4"],
  redo: [, "M20 9H10a6 6 0 000 12h3M16 5l4 4-4 4"],
  home: [, "M4 11l8-7 8 7M6 10v10h12V10"],
  fit: [, "M4 9V4h5M15 4h5v5M20 15v5h-5M9 20H4v-5", "M9 9h6v6H9z"],
  grid: [, "M4 4h16v16H4zM4 9.300h16M4 14.700h16M9.300 4v16M14.700 4v16"],
  shade: ["M12 3a9 9 0 010 18z", "M3 12a9 9 0 1018 0 9 9 0 00-18 0z"],
  persp: [, "M3 7l8-2v14l-8-2zM11 5l10 3v8l-10 3"],
  plus: [, "M12 5v14M5 12h14"],
  close: [, "M6 6l12 12M18 6L6 18"],
  search: [, "M4 10.500a6.500 6.500 0 1013 0 6.500 6.500 0 00-13 0zM15.500 15.500L21 21"],
  chev: [, "M9 6l6 6-6 6"],
  warn: ["M12 3l10 18H2z", "M12 3l10 18H2zM12 10v5M12 17.500v.5"],
  anchor: [, "M12 8v13M5 13c0 5 3 8 7 8s7-3 7-8M9 6a3 3 0 106 0 3 3 0 00-6 0zM8 11h8"],
  comment: ["M4 5h16v11h-9l-4 4v-4H4z", "M4 5h16v11h-9l-4 4v-4H4z"],
  save: ["M7 14h10v6H7z", "M4 4h12l4 4v12H4zM7 14h10v6M8 4v5h7V4"],
};
const families: [string, string][] = [
  ["profile", "extent_one extent_two extent_sym extent_through extent_face sketch line rect crect rect3 circle circle2 circle3 arc arcc slot cslot polygon polygonf patl patc spline spoint text project dimension plane axis point"],
  ["form", "op_new extrude revolve sweep loft coil pipe box cylinder sphere torus thicken surface_extrude surface_revolve surface_loft patch sheet_metal flange flat"],
  ["change", "op_join op_cut op_intersect hole thread fillet chamfer shell draft offset_face delete_face split combine delete_body sfillet schamfer trim extend skoffset construction trim_surface extend_surface offset_surface stitch mirror pattern_linear pattern_circular pattern_points pattern_path"],
  ["study", "stress motion motion_anim interference continuity curvature zebra measure section"],
  ["assembly", "joint coupling component instance cam reference"],
];
const familyByName = new Map(families.flatMap(([family, ids]) => ids.split(" ").map(id => [id, family] as const)));
export function Icon({ n, size = 20 }: { n: string; size?: number }) {
  if (n === "brand" || n === "tenon_mark") return (
    <svg class="tn-icon" data-icon={n} data-depth="layered" width={size} height={size} viewBox="0 0 32 32" aria-hidden="true">
      <rect x="1" y="1" width="30" height="30" rx="7" fill="#263346" />
      <path d="M5 18l11-6 11 6-11 6z" fill="#dbe5f1" />
      <path d="M5 18l11 6v5L5 23z" fill="#a4b4c8" />
      <path d="M16 24l11-6v5l-11 6z" fill="#74849a" />
      <path d="M8 9l8-5 8 5-8 5z" fill="#ff9e59" />
      <path d="M8 9l8 5v6l-8-5z" fill="#f57b34" />
      <path d="M16 14l8-5v6l-8 5z" fill="#c6511a" />
    </svg>
  );
  if (n === "sketch" || n === "extrude" || n === "hole") return (
    <svg class="tn-icon cad-ribbon-icon" data-icon={n} data-depth="layered" width={size} height={size} viewBox="0 0 32 32" aria-hidden="true">
      {n === "sketch" ? <>
        <path d="M4.5 5.5h20v20h-20z" fill="none" stroke="var(--cad-edge)" stroke-width="1.35" />
        <path d="M8 21c7 0 12-5 12-12H8z" fill="none" stroke="var(--cad-blueTop)" stroke-width="1.6" />
        <path d="M3 4h3v3H3zm20 0h3v3h-3zM3 24h3v3H3z" fill="var(--cad-edge)" />
        <path d="M24 19h3v4h4v3h-4v4h-3v-4h-4v-3h4z" fill="var(--cad-plus)" />
      </> : n === "extrude" ? <>
        <path d="M4 8l5-4h15l-5 4z" fill="var(--cad-blueTop)" />
        <path d="M19 8l5-4v20l-5 4z" fill="var(--cad-blueSide)" />
        <path d="M4 8h15v20H4z" fill="var(--cad-blue)" />
        <path d="M27.5 24V9m-2.6 3.2 2.6-3.5 2.6 3.5" fill="none" stroke="var(--cad-edge)" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round" />
      </> : <>
        <path d="M4 11l7-6h17l-7 6z" fill="var(--cad-steelTop)" />
        <path d="M21 11l7-6v17l-7 6z" fill="var(--cad-steelSide)" />
        <path d="M4 11h17v17H4z" fill="var(--cad-steel)" />
        <circle cx="12.5" cy="19.5" r="5.6" fill="var(--cad-void)" stroke="var(--cad-edge)" stroke-width="1.1" />
        <path d="M12.5 14.8a4.7 4.7 0 0 1 4.7 4.7v1.4a4.7 4.7 0 0 1-4.7-6.1z" fill="var(--cad-blueTop)" />
      </>}
    </svg>
  );
  n = ({
    rail_material: "material_rail", rail_model: "box", rail_settings: "gear",
    ws_assembly: "component", ws_drawings: "drawing", ws_inspect: "measure", ws_manufacture: "cam", ws_motion: "motion",
    ws_render: "render", ws_sheet: "sheet_metal", ws_simulation: "stress", ws_solid: "box", ws_surface: "patch",
  } as Record<string, string>)[n] ?? n;
  const solid = Object.hasOwn(solidGlyphs, n) ? solidGlyphs[n] : null;
  const known = solid || Object.hasOwn(I, n);
  const [f, s, a] = Object.hasOwn(I, n) ? I[n] : I.custom;
  return (
    <svg class="tn-icon" data-icon={known ? n : "custom"} data-family={familyByName.get(n)} data-depth={solid ? "layered" : undefined} width={size} height={size} viewBox="0 0 24 24" fill="none" stroke-width={size < 18 ? 1.9 : 1.65} stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
      {solid ? solid.map(([d, paint, outline, dashed], i) => <path key={i} d={d}
        fill={paint ? "var(--cad-" + paint + ")" : "none"} fill-rule="evenodd"
        stroke={outline ? "var(--cad-" + outline + ")" : undefined}
        stroke-width={outline === "edge" ? .85 : outline ? 1.65 : undefined}
        stroke-dasharray={dashed ? "1.5 1.4" : undefined} />) : <>
        {f && <path d={f} fill="var(--glyph-fill, var(--ic-fill))" fill-rule="evenodd" />}
        {s && <path d={s} stroke="var(--glyph-ink, currentColor)" />}
        {a && <path d={a} stroke="var(--glyph-accent, currentColor)" />}
      </>}
    </svg>
  );
}
