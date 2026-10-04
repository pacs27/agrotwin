// The inspector: the selected node's name, what it does in plain words, its params (a box per
// param `describe` lists) and the engine's error with its fix; the op id and the spec the engine
// inferred are under "Technical details".

import type { OpDoc, Param, Report, Spec } from "./api";
import { portColor } from "./colors";
import { ranText, shapeSlot, slots } from "./editor";
import {
  node,
  paramAt,
  readReplacement,
  rename,
  scenarioAt,
  setParam,
  setReplacement,
  showReplacement,
  type Graph,
} from "./graph";
import { sectorColor, specWords } from "./explain";
import { errorHtml, esc, prose } from "./html";
import { TwinPanel, type TwinHooks, type TwinView } from "./twin-panel";
import { multiline, placeholder, read, show } from "./params";

export interface InspectorView extends TwinView {
  specs: Record<string, Spec>;
  ops: Map<string, OpDoc>;
  selected?: string;
  failed?: string;
  report?: Report;
}

export interface InspectorHooks extends TwinHooks {
  change(graph: Graph, select?: string): void;
  run(id: string): void;
  remove(id: string): void;
  draw(id: string, param: string): void;
  /** Reads a GeoJSON file into a node's `param`. */
  load(id: string, param: string): void;
}

function clip(text: string): string {
  return text.length > 40 ? `${text.slice(0, 39)}…` : text;
}

function specHtml(spec: Spec | undefined): string {
  if (!spec) return `<p class="muted">No spec: the engine refused this node or one it reads.</p>`;
  const rows = Object.entries(spec)
    .map(([k, v]) => `<tr><th>${esc(k)}</th><td>${esc(show(v))}</td></tr>`)
    .join("");
  return `<table class="spec">${rows}</table>`;
}

export class Inspector {
  private twin: TwinPanel;

  constructor(
    private root: HTMLElement,
    private hooks: InspectorHooks,
  ) {
    this.twin = new TwinPanel(hooks);
  }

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
        const dot = `<i class="dot${shapeSlot(op, i) ? " square" : ""}" style="background:${from ? portColor(view.specs[from]) : "transparent"}"></i>`;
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
        const draw =
          p.name === "boundary" || p.name === "geometry"
            ? `<button class="small" data-draw="${esc(p.name)}">Draw on map</button><button class="small" data-load="${esc(p.name)}">Load file</button>`
            : "";
        return `<label class="param${p.name === bad ? " bad" : ""}${known || !op ? "" : " unknown"}">
          <span class="name">${esc(p.name)}${p.required ? " <em>required</em>" : ""}${known || !op ? "" : " <em>not a param of this op</em>"}${draw}</span>
          ${box}<small>${prose(p.summary ?? "")}</small>${spellings}</label>`;
      })
      .join("");
    const ran = ranText(view.report?.[n.id]);
    const name = view.scenario;
    const swapError = scenarioAt(view.error?.where);
    const swapMine = name && swapError?.[0] === name && swapError[1] === n.id ? view.error : undefined;
    const swap = name
      ? `<div class="swap-box${swapMine ? " bad" : ""}"><label><span class="name">In scenario <b>${esc(name)}</b>, replace with</span>
          <input data-swap value="${esc(showReplacement(view.graph.scenarios?.[name]?.[n.id]))}"
            placeholder="a number${spec?.units && spec.units !== "1" ? ` in ${esc(spec.units)}` : ""}, or another layer's id" spellcheck="false" /></label>
          ${swapMine ? errorHtml(swapMine) : ""}</div>`
      : "";
    this.root.innerHTML = `
      <div class="title"><input class="node-id" value="${esc(n.id)}" spellcheck="false" title="Node id" /></div>
      <div class="op-name"><i class="dot" style="background:${sectorColor(op?.sector)}"></i>${esc(op?.title ?? n.op)}</div>
      <p class="summary">${op ? prose(op.help || op.summary) : "Not an op this engine knows (see the error)."}</p>
      ${spec ? `<p class="gives">Gives: ${esc(specWords(spec)!)}</p>` : ""}
      <div class="actions">
        <button class="primary" data-run ${view.busy ? "disabled" : ""}>${spec?.kind === "shape" ? "Show on map" : `Run on map${name ? ` (${esc(name)})` : ""}`}</button>
        <button data-remove>Delete</button>
      </div>
      ${ran ? `<p class="ran-line">Last run: ${esc(ran)}</p>` : ""}
      ${mine ? errorHtml(mine) : ""}${swap}
      ${inputs ? `<h3>Inputs</h3><ul class="inputs">${inputs}</ul>` : ""}
      ${params.length ? `<h3>Params</h3>${fields}` : ""}
      <details class="tech"><summary>Technical details</summary>
        <p><code>${esc(n.op)}</code>${op ? ` <span class="muted">${esc(op.origin)} · ${esc(op.kinds.join(", "))}</span>` : ""}</p>
        ${op ? `<p>${prose(op.summary)}</p>` : ""}
        <h3>Spec <span class="muted">from the engine</span></h3>${specHtml(spec)}</details>`;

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
    for (const b of this.root.querySelectorAll<HTMLButtonElement>("[data-load]")) {
      b.onclick = (e) => {
        e.preventDefault();
        this.hooks.load(id, b.dataset.load!);
      };
    }
    const swapBox = this.root.querySelector<HTMLInputElement>("[data-swap]");
    if (swapBox && name) {
      swapBox.onchange = () => this.hooks.change(setReplacement(view.graph, name, id, readReplacement(swapBox.value)));
    }
    this.root.querySelector<HTMLButtonElement>("[data-run]")!.onclick = () => this.hooks.run(id);
    this.root.querySelector<HTMLButtonElement>("[data-remove]")!.onclick = () => this.hooks.remove(id);
  }

  private overview(view: InspectorView): void {
    const shown = view.error && (scenarioAt(view.error.where) || /^\/triggers\//.test(view.error.where ?? ""));
    const loose = view.error && !view.failed && !shown ? errorHtml(view.error) : "";
    const count = view.graph.nodes.length;
    this.root.innerHTML = `<div class="title"><b>Twin</b></div>
      <p class="summary">${count} node${count === 1 ? "" : "s"}. Rest the cursor on a node to see what it does, click it to
      edit it; drag the dot on its right onto another node to connect them; Delete removes the selection.</p>
      ${loose}
      ${view.error && view.failed ? `<p>The engine refused <b>${esc(view.failed)}</b>: select it to see the fix.</p>` : ""}
      ${this.twin.html(view)}`;
    this.twin.bind(this.root, view);
  }
}
