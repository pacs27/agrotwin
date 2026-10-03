// The inspector: the selected node's id, op, params (a box per param `describe` lists), the spec
// the engine inferred, and the engine's error with its fix.

import type { EngineError, OpDoc, Param, Spec } from "./api";
import { portColor } from "./colors";
import { slots } from "./editor";
import { node, paramAt, rename, setParam, type Graph } from "./graph";
import { multiline, placeholder, read, show } from "./params";

export interface InspectorView {
  graph: Graph;
  specs: Record<string, Spec>;
  ops: Map<string, OpDoc>;
  selected?: string;
  error?: EngineError;
  failed?: string;
  busy: boolean;
}

export interface InspectorHooks {
  change(graph: Graph, select?: string): void;
  refuse(reason: string): void;
  run(id: string): void;
  remove(id: string): void;
  draw(id: string, param: string): void;
}

function esc(text: string): string {
  return text.replace(/[&<>"']/g, (c) => `&#${c.charCodeAt(0)};`);
}

/** `code` spans for text written with backticks, as the engine writes its messages. */
function prose(text: string): string {
  return esc(text).replace(/`([^`]+)`/g, "<code>$1</code>");
}

function clip(text: string): string {
  return text.length > 40 ? `${text.slice(0, 39)}…` : text;
}

export function errorHtml(error: EngineError): string {
  const fix = error.fix.map((f) => `<li>${prose(f)}</li>`).join("");
  const where = error.where ? ` <span class="where">at ${esc(error.where)}</span>` : "";
  return `<div class="error"><div><b>${esc(error.code)}</b>${where}</div><p>${prose(error.detail)}</p>
    <div class="fix">Fix</div><ul>${fix}</ul></div>`;
}

function specHtml(spec: Spec | undefined): string {
  if (!spec) return `<p class="muted">No spec: the engine refused this node or one it reads.</p>`;
  const rows = Object.entries(spec)
    .map(([k, v]) => `<tr><th>${esc(k)}</th><td>${esc(show(v))}</td></tr>`)
    .join("");
  return `<table class="spec">${rows}</table>`;
}

export class Inspector {
  constructor(
    private root: HTMLElement,
    private hooks: InspectorHooks,
  ) {}

  render(view: InspectorView): void {
    const n = view.selected ? node(view.graph, view.selected) : undefined;
    if (!n) return this.overview(view);
    const op = view.ops.get(n.op);
    const spec = view.specs[n.id];
    const mine = view.error && view.failed === n.id ? view.error : undefined;
    const bad = mine ? paramAt(mine.where) : undefined;
    const params: Param[] = [...(op?.params ?? [])];
    for (const name of Object.keys(n.params ?? {})) if (!params.some((p) => p.name === name)) params.push({ name });
    const inputs = slots(n, op)
      .map((name, i) => {
        const from = n.inputs?.[i];
        if (!from && name === "+") return "";
        const dot = `<i class="dot" style="background:${from ? portColor(view.specs[from]) : "transparent"}"></i>`;
        return `<li>${dot}<span>${esc(op?.inputs.max === null ? `${op.inputs.names[0]} ${i + 1}` : name)}</span>
          <b>${from ? esc(from) : '<span class="muted">not connected</span>'}</b></li>`;
      })
      .join("");
    const fields = params
      .map((p) => {
        const value = n.params?.[p.name];
        const known = op?.params.some((q) => q.name === p.name);
        const attrs = `data-param="${esc(p.name)}" placeholder="${esc(placeholder(p))}" spellcheck="false"`;
        const box = multiline(p, value)
          ? `<textarea ${attrs} rows="4">${esc(show(value))}</textarea>`
          : `<input ${attrs} value="${esc(show(value))}" />`;
        const spellings = p.spellings?.length
          ? `<div class="spellings">also read: ${p.spellings
              .slice(0, 3)
              .map((s) => `<code>${esc(clip(show(s.from)))}</code> → <code>${esc(clip(show(s.to)))}</code>`)
              .join(", ")}</div>`
          : "";
        const draw = p.name === "boundary" ? `<button class="small" data-draw="${esc(p.name)}">Draw on map</button>` : "";
        return `<label class="param${p.name === bad ? " bad" : ""}${known || !op ? "" : " unknown"}">
          <span class="name">${esc(p.name)}${p.required ? " <em>required</em>" : ""}${known || !op ? "" : " <em>not a param of this op</em>"}${draw}</span>
          ${box}<small>${prose(p.summary ?? "")}</small>${spellings}</label>`;
      })
      .join("");
    this.root.innerHTML = `
      <div class="title"><input class="node-id" value="${esc(n.id)}" spellcheck="false" title="Node id" /></div>
      <div class="op-name">${esc(n.op)}${op ? ` <span class="muted">${esc(op.origin)} · ${esc(op.kinds.join(", "))}</span>` : ""}</div>
      <p class="summary">${op ? prose(op.summary) : "Not an op this engine knows (see the error)."}</p>
      <div class="actions">
        <button class="primary" data-run ${view.busy ? "disabled" : ""}>Run on map</button>
        <button data-remove>Delete</button>
      </div>
      ${mine ? errorHtml(mine) : ""}
      ${inputs ? `<h3>Inputs</h3><ul class="inputs">${inputs}</ul>` : ""}
      ${params.length ? `<h3>Params</h3>${fields}` : ""}
      <h3>Spec <span class="muted">from the engine</span></h3>${specHtml(spec)}`;

    const id = n.id;
    this.root.querySelector<HTMLInputElement>(".node-id")!.onchange = (e) => {
      const to = (e.target as HTMLInputElement).value.trim();
      const done = rename(view.graph, id, to);
      if (typeof done === "string") {
        this.hooks.refuse(done);
        (e.target as HTMLInputElement).value = id;
      } else this.hooks.change(done, to);
    };
    for (const box of this.root.querySelectorAll<HTMLInputElement | HTMLTextAreaElement>("[data-param]")) {
      box.onchange = () => {
        const name = box.dataset.param!;
        this.hooks.change(setParam(view.graph, id, name, read(box.value, params.find((p) => p.name === name))));
      };
    }
    for (const b of this.root.querySelectorAll<HTMLButtonElement>("[data-draw]")) {
      b.onclick = (e) => {
        e.preventDefault();
        this.hooks.draw(id, b.dataset.draw!);
      };
    }
    this.root.querySelector<HTMLButtonElement>("[data-run]")!.onclick = () => this.hooks.run(id);
    this.root.querySelector<HTMLButtonElement>("[data-remove]")!.onclick = () => this.hooks.remove(id);
  }

  private overview(view: InspectorView): void {
    const loose = view.error && !view.failed ? errorHtml(view.error) : "";
    const count = view.graph.nodes.length;
    this.root.innerHTML = `<div class="title"><b>Twin</b></div>
      <p class="summary">${count} node${count === 1 ? "" : "s"}. Select a node to edit its params and see its spec;
      drag from an output (right) to an input (left) to connect; Delete removes the selection.</p>
      ${loose}
      ${view.error && view.failed ? `<p>The engine refused <b>${esc(view.failed)}</b>: select it to see the fix.</p>` : ""}`;
  }
}
