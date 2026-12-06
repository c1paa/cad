// Kept exploded views played in the window.

/** How far each part has moved after t steps of a kept exploded view; a fraction plays a step part way. */
export function explodeOffsets(steps: { parts: string[]; move: number[] }[], t: number) {
  const o: Record<string, number[]> = {};
  steps.forEach((s, i) => { const k = Math.min(1, Math.max(0, t - i)); if (k > 0) for (const p of s.parts) { const q = (o[p] ??= [0, 0, 0]); for (let j = 0; j < 3; j++) q[j] += s.move[j] * k; } });
  return o;
}
