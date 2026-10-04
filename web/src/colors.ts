// Colours: a port is coloured by the variable of its layer (or its units when it has none), so
// layers that can meet look alike; a map ramp for values.

import type { Spec } from "./api";

function hash(text: string): number {
  let h = 2166136261;
  for (let i = 0; i < text.length; i++) h = Math.imul(h ^ text.charCodeAt(i), 16777619);
  return h >>> 0;
}

/** What a port's colour stands for. */
export function portKey(spec: Spec | undefined): string | undefined {
  if (!spec) return undefined;
  if (spec.kind === "shape") return "shape";
  return spec.variable ? `variable ${spec.variable}` : `units ${spec.units}`;
}

/** A stable colour per key; grey when the layer has no spec (it has an error). */
export function portColor(spec: Spec | undefined): string {
  const key = portKey(spec);
  if (key === undefined) return "#8a8f98";
  if (key === "shape") return SHAPE_COLOR;
  return `hsl(${hash(key) % 360} 65% 52%)`;
}

/** Shapes, on the canvas and on the map. */
export const SHAPE_COLOR = "#ffd166";

/** Viridis, five stops, for values from low to high. */
export const RAMP = ["#440154", "#3b528b", "#21918c", "#5ec962", "#fde725"];

/** MapLibre stops of the ramp between `min` and `max`. */
export function rampStops(min: number, max: number): (number | string)[] {
  const span = max > min ? max - min : 1;
  return RAMP.flatMap((c, i) => [min + (span * i) / (RAMP.length - 1), c]);
}
