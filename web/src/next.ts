// What can come after a node: the ops with an input its output fits (a shape where a shape goes,
// values where values go), and the input it goes into. The inspector offers them as next steps,
// added already connected, so a twin is built by clicking, without dragging links.

import type { OpDoc, Param, Spec } from "./api";
import { fitsSlot } from "./editor";
import { addNode, connect, type Graph } from "./graph";
import { givesShape, isShape } from "./shapes";

/** Whether a node of `op` with `spec` gives a shape rather than values. */
export function givesShapeOut(op: OpDoc | undefined, spec: Spec | undefined): boolean {
  return isShape(spec) || givesShape(op);
}

/** The first input of `op` that takes a shape (`shape`) or values, if any. */
export function slotOf(op: OpDoc, shape: boolean): number | undefined {
  const count = op.inputs.max === null ? 1 : op.inputs.max;
  for (let i = 0; i < count; i++) if (fitsSlot(op, i, shape)) return i;
  return undefined;
}

/**
 * The ops (of `ops`, in their order) whose first input reads an output that is a shape or values:
 * a new node's inputs fill in order, so only its first can be connected on its own.
 */
export function nextOps(ops: OpDoc[], shape: boolean): OpDoc[] {
  return ops.filter((o) => slotOf(o, shape) === 0);
}

const DAY_MS = 86_400_000;

/** Whether a param's schema takes a date: `format: date-time`, alone or as one of its `anyOf`. */
function isDate(schema: Param["schema"]): boolean {
  const anyOf = Array.isArray(schema?.anyOf) ? (schema.anyOf as { format?: unknown }[]) : [];
  return schema?.format === "date-time" || anyOf.some((s) => s?.format === "date-time");
}

/**
 * The values a new node starts with, so it works as soon as it is added: a source's period is the
 * last 30 days (the dates show in the inspector, to change). Only what the op needs and has no
 * default for.
 */
export function starting(op: OpDoc, today: Date): Record<string, unknown> {
  const day = (d: Date) => d.toISOString().slice(0, 10);
  const out: Record<string, unknown> = {};
  for (const p of op.params) {
    if (!p.required || p.default !== undefined || !isDate(p.schema)) continue;
    if (p.name === "start") out.start = day(new Date(today.getTime() - 30 * DAY_MS));
    if (p.name === "end") out.end = day(today);
  }
  return out;
}

/** A node of `op` added after `from`, reading it; the graph and the new id, or why not. */
export function addAfter(graph: Graph, from: string, op: OpDoc, shape: boolean, params: Record<string, unknown> = {}): [Graph, string] | string {
  if (slotOf(op, shape) !== 0) return `${op.title} cannot read ${from}`;
  const [g, id] = addNode(graph, op.op, params);
  const done = connect(g, from, id, 0);
  return typeof done === "string" ? done : [done, id];
}
