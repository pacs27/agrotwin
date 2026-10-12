// A step's documentation page: Markdown (markdown.ts reads it), one per op whatever its version.
// A new page starts from what the engine already says of the op (its sentence, inputs, settings
// and outputs) laid out in the sections every page has, so writing one is filling it in.

import type { OpDoc } from "./api";

function value(v: unknown): string {
  return typeof v === "string" ? v : JSON.stringify(v);
}

/** The page a step's documentation starts from. */
export function opTemplate(op: OpDoc): string {
  const name = op.op.split("@")[0];
  const lines: string[] = [`# ${op.title || name}`, "", `\`${name}\` · ${op.sector}${op.family ? ` · ${op.family}` : ""}`, ""];
  lines.push(op.help || op.summary || "What this step does, in one sentence.", "");
  lines.push("## What it does", "", "How it works, step by step, and the method or formula behind it.", "");
  lines.push("## When to use it", "", "- The question it answers.", "- When another step fits better.", "");
  lines.push("## Inputs", "");
  if (op.inputs.names.length) for (const i of op.inputs.names) lines.push(`- **${i}**: what it takes${op.inputs.shapes?.includes(i) ? " (a shape)" : ""}.`);
  else if (op.inputs.max === 0) lines.push("- None: it is a source.");
  else lines.push(`- ${op.inputs.min}${op.inputs.max === null ? " or more" : op.inputs.max !== op.inputs.min ? ` to ${op.inputs.max}` : ""} layers.`);
  lines.push("");
  if (op.params.length) {
    lines.push("## Settings", "");
    for (const p of op.params) {
      const extra = [p.required ? "needed" : undefined, p.default !== undefined ? `default \`${value(p.default)}\`` : undefined].filter(Boolean).join(", ");
      lines.push(`- **${p.name}**${extra ? ` (${extra})` : ""}: ${p.summary || "what it sets."}`);
    }
    lines.push("");
  }
  lines.push("## Output", "");
  if (op.outputs?.length) for (const o of op.outputs) lines.push(`- **${o.name}**${o.units && o.units !== "1" ? ` (\`${o.units}\`)` : ""}: ${o.help || o.title}`);
  else lines.push("What comes out: a layer, a table or a shape, its units and how to read it.");
  lines.push("", "## Example", "", "```yaml", "- id: step", `  op: ${op.op}`, "```", "");
  lines.push("## Limits", "", "- Where it is not valid: crops, places, scales or seasons.", "");
  lines.push("## References", "", "- [Source or paper](https://example.org)", "");
  return lines.join("\n");
}
