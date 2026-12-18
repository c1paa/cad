/** UI-only: the model stores dimensional parameters, not a second mode flag. */
export type ChamferMode = "equal" | "two" | "angle";
const filled = (v: unknown) => v != null && v !== "";
export const modeOf = (v: { angle?: unknown; d2?: unknown }): ChamferMode => filled(v.angle) ? "angle" : filled(v.d2) ? "two" : "equal";
export const modeFields = (m: ChamferMode, v: { angle?: unknown; d?: unknown; d2?: unknown }) => ({
  d2: m === "two" ? (v.d2 ?? v.d) : null, angle: m === "angle" ? (v.angle ?? 45) : null,
});
export const modeReady = (m: ChamferMode, v: { angle?: unknown; d2?: unknown }) => m === "equal" || filled(m === "two" ? v.d2 : v.angle);
