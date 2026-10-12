// Plain words for someone who is not a GIS specialist: what an op is for, what a node does here,
// what it reads and what it gives. The words for ops come from the engine (`title`, `help`,
// `sectors` in `describe`); this file only says canonical values back in words.

import type { OpDoc, Sector, Spec } from "./api";
import { SHAPE_COLOR } from "./colors";
import { esc, prose } from "./html";
import type { IrNode } from "./graph";
import { show } from "./params";
import { shapeWords } from "./shapes";

/** A colour per sector, so a node and its palette group look alike. */
const SECTOR_COLORS: Record<string, string> = {
  sources: "#4fa3e0",
  vector: SHAPE_COLOR,
  raster: "#a585e0",
  functions: "#e0a14f",
  models: "#d6609a",
  epanet: "#3fb5a8",
  plugins: "#8a9bb3",
};

export function sectorColor(sector: string | undefined): string {
  return SECTOR_COLORS[sector ?? ""] ?? "#8a8f98";
}

const UNIT_WORDS: Record<string, [string, string]> = {
  Y: ["year", "years"],
  M: ["month", "months"],
  W: ["week", "weeks"],
  D: ["day", "days"],
  TH: ["hour", "hours"],
  TM: ["minute", "minutes"],
  TS: ["second", "seconds"],
};

/** `P1D` → `every day`, `PT12M` → `every 12 minutes`; anything else as written. */
export function freqWords(freq: string | undefined): string | undefined {
  if (!freq) return undefined;
  const m = /^P(T?)(\d+)([YMWDHS])$/.exec(freq);
  const words = m && UNIT_WORDS[`${m[1]}${m[3]}`];
  if (!m || !words) return freq;
  return m[2] === "1" ? `every ${words[0]}` : `every ${m[2]} ${words[1]}`;
}

/** UCUM units as a farmer writes them: `1` has no units, `Cel` is °C, `/d` is per day. */
export function unitsWords(units: string | undefined): string | undefined {
  if (units === undefined) return undefined;
  if (units === "1") return "no units";
  return units
    .replace(/\bCel\b/g, "°C")
    .replace(/\/d$/, " per day")
    .replace(/\/h$/, " per hour");
}

/** What a layer is: `mm, every day`. */
export function specWords(spec: Spec | undefined): string | undefined {
  if (!spec) return undefined;
  if (spec.kind === "shape") return "a shape: where, with no values";
  return [unitsWords(spec.units), freqWords(spec.freq)].filter(Boolean).join(", ");
}

/** What this node does beyond its op: its formula, its number, or the params it sets. */
function here(n: IrNode, op: OpDoc | undefined, spec: Spec | undefined): string | undefined {
  const p = n.params ?? {};
  if (spec?.shape) return `${esc(shapeWords(spec.shape))}, drawn on the map`;
  if (n.op.startsWith("core/expr@") && p.expr !== undefined) return `<code>${esc(String(p.expr))}</code>`;
  if (n.op.startsWith("core/const@") && p.value !== undefined) {
    return `${esc(show(p.value))}${p.units && p.units !== "1" ? ` ${esc(unitsWords(String(p.units))!)}` : ""}`;
  }
  // Where a layer is (its grid, its field) is on the map; the rest are choices worth reading.
  const skip = new Set(["crs", "bbox", "resolution", "boundary", "geometry", "points", "units", "freq", "start", "end"]);
  const set = Object.entries(p)
    .filter(([k]) => !skip.has(k))
    .map(([k, v]) => `${esc(k)} <code>${esc(show(v))}</code>`);
  if (set.length) return set.join(", ");
  return op ? undefined : `<code>${esc(n.op)}</code>`;
}

export interface NodeTip {
  node: IrNode;
  op: OpDoc | undefined;
  spec: Spec | undefined;
  failed: boolean;
}

/** The card shown over a node: what it is, what it does here, what it reads and gives. */
export function nodeTip({ node: n, op, spec, failed }: NodeTip): string {
  const rows: [string, string | undefined][] = [
    ["Here", here(n, op, spec)],
    ["Reads", n.inputs?.filter(Boolean).map((i) => esc(i)).join(", ") || undefined],
    ["Gives", spec ? esc(specWords(spec)!) : undefined],
  ];
  const dl = rows
    .filter(([, v]) => v)
    .map(([k, v]) => `<dt>${k}</dt><dd>${v}</dd>`)
    .join("");
  const help = op ? prose(op.help || op.summary) : "Not an op this engine knows.";
  return `<div class="tip-head"><i style="background:${sectorColor(op?.sector)}"></i><b>${esc(n.id)}</b>
      <span>${esc(op?.title ?? n.op)}</span></div>
    ${n.note ? `<p class="tip-note">${esc(n.note)}</p>` : ""}<p>${help}</p>${dl ? `<dl>${dl}</dl>` : ""}
    ${failed ? `<p class="tip-bad">The engine refused it: click it to see how to fix it.</p>` : ""}
    <small>Click to edit it · drag the dot on its right onto another node to connect.</small>`;
}

/** The card shown over an op of the palette. */
export function opTip(op: OpDoc, sector: Sector | undefined): string {
  return `<div class="tip-head"><i style="background:${sectorColor(op.sector)}"></i><b>${esc(op.title)}</b>
      <span>${esc(sector?.title ?? op.sector)}</span></div>
    <p>${prose(op.help || op.summary)}</p>${op.qgis ? `<p class="tip-qgis">In QGIS: ${esc(op.qgis)}</p>` : ""}${
      op.tags?.length ? `<p class="tip-qgis">Also: ${esc(op.tags.join(", "))}</p>` : ""
    }<small>Drag it onto the canvas, or click to add it. The star keeps it in Favourites.</small>`;
}

/** The ops a palette lists: the newest version of each, in the engine's order, but none the engine says another replaced or hides. */
export function newest(ops: OpDoc[]): OpDoc[] {
  const version = (o: OpDoc) => Number(o.op.split("@")[1] ?? 0);
  const best = new Map<string, OpDoc>();
  for (const o of ops) {
    const name = o.op.split("@")[0];
    const was = best.get(name);
    if (!was || version(o) > version(was)) best.set(name, o);
  }
  return ops.filter((o) => best.get(o.op.split("@")[0]) === o && !o.replaced_by && !o.hidden);
}
