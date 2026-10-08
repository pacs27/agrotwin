// Colours: a port is coloured by the variable of its layer (or its units when it has none), so
// layers that can meet look alike; a map ramp for values (`raster.ts` colours pixels with it).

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
  if (spec.kind === "param") return "setting";
  return spec.variable ? `variable ${spec.variable}` : `units ${spec.units}`;
}

/** A stable colour per key; grey when the layer has no spec (it has an error). */
export function portColor(spec: Spec | undefined): string {
  const key = portKey(spec);
  if (key === undefined) return "#8a8f98";
  if (key === "shape") return SHAPE_COLOR;
  if (key === "setting") return SETTING_COLOR;
  return `hsl(${hash(key) % 360} 65% 52%)`;
}

/** Settings and the params wired from them (dashed), on the canvas. */
export const SETTING_COLOR = "#b07cd8";

/** Shapes, on the canvas and on the map. */
export const SHAPE_COLOR = "#ffd166";

/** Viridis, five stops, for values from low to high. */
export const RAMP = ["#440154", "#3b528b", "#21918c", "#5ec962", "#fde725"];

/** Colour ramps a map can be drawn with, from low to high values. */
export const PALETTES: Record<string, { title: string; stops: string[] }> = {
  viridis: { title: "Viridis", stops: RAMP },
  vegetation: { title: "Red, yellow, green", stops: ["#a50026", "#f46d43", "#fee08b", "#a6d96a", "#1a9850"] },
  greens: { title: "Greens", stops: ["#f7fcf5", "#c7e9c0", "#74c476", "#238b45", "#00441b"] },
  water: { title: "Blues", stops: ["#f7fbff", "#c6dbef", "#6baed6", "#2171b5", "#08306b"] },
  heat: { title: "Heat", stops: ["#ffffcc", "#fed976", "#fd8d3c", "#e31a1c", "#800026"] },
  greys: { title: "Greys", stops: ["#000000", "#525252", "#969696", "#d9d9d9", "#ffffff"] },
  terrain: { title: "Terrain", stops: ["#1a6e3a", "#8fbf5a", "#f0e2a0", "#b07d48", "#f5f5f5"] },
  compass: { title: "Compass (N back to N)", stops: ["#d7301f", "#fdae61", "#1a9850", "#2c7bb6", "#7b3294", "#d7301f"] },
};

/** Variables drawn in vegetation, water or heat colours unless the user picks others. */
const VEGETATION = new Set(["rvi", "vh_vv_ratio", "ndvi", "ndre", "gndvi", "evi", "savi", "lai", "kc"]);
const WATER = new Set(["ndwi", "ndmi", "rain", "irrigation", "soil_moisture", "relative_humidity", "etc", "et0"]);
const HEAT = new Set(["surface_temperature", "air_temperature", "tmax", "tmin", "canopy_temperature", "soil_temperature", "dew_point", "depletion"]);

/** The palette a layer gets by default: by what it measures, else Viridis. */
export function defaultPalette(spec: Spec | undefined): string {
  const v = spec?.variable?.split(":").pop();
  if (!v) return "viridis";
  if (VEGETATION.has(v)) return "vegetation";
  if (WATER.has(v)) return "water";
  if (HEAT.has(v)) return "heat";
  if (v === "elevation") return "terrain";
  if (v === "slope") return "heat";
  // A direction comes back to where it started: north is the same colour at 0 and 360.
  if (v === "aspect" || v === "wind_direction") return "compass";
  // A band of a satellite (`nir_reflectance`) or a radar echo (`gamma0_vv`): dark to bright, as it looks.
  if (v.endsWith("_reflectance") || v.startsWith("gamma0_")) return "greys";
  return "viridis";
}

/** The values a palette always spans, whatever the layer holds: a direction goes round 0 to 360. */
export function spanOf(name: string | undefined): [number, number] | undefined {
  return name === "compass" ? [0, 360] : undefined;
}

/** The stops of palette `name`; Viridis for a name it does not know. */
export function stopsOf(name: string | undefined): string[] {
  return (name && PALETTES[name]?.stops) || RAMP;
}
