// The twin itself, shown when no node is selected: its scenarios (the layers each replaces) and its
// triggers (the outputs it writes by itself), with a tick of the saved twin. The engine reads and
// checks both on every change; what it wrote back canonical is shown next to what was typed.

import type { EngineError, Ticked, TriggerDoc } from "./api";
import { ranText } from "./editor";
import {
  addScenario,
  removeScenario,
  scenarioAt,
  setTrigger,
  showReplacement,
  triggerAt,
  type Graph,
  type Trigger,
} from "./graph";
import { errorHtml, esc, prose } from "./html";
import { read, show } from "./params";

export interface TwinView {
  graph: Graph;
  /** The triggers as the engine wrote them back (empty while it refuses them). */
  canonical: Trigger[];
  doc?: TriggerDoc;
  scenario?: string;
  error?: EngineError;
  ticked?: Ticked;
  twinFile: boolean;
  busy: boolean;
}

export interface TwinHooks {
  change(graph: Graph): void;
  refuse(reason: string): void;
  scenario(name: string | undefined): void;
  tick(): void;
}

const WHEN = ["every", "on", "on_new"] as const;
type When = (typeof WHEN)[number];

function whenOf(t: Trigger): When {
  return WHEN.find((k) => t[k] !== undefined) ?? "every";
}

function options(ids: string[], selected: string | undefined, none?: string): string {
  const first = none !== undefined ? `<option value="">${esc(none)}</option>` : "";
  return (
    first +
    ids.map((id) => `<option value="${esc(id)}"${id === selected ? " selected" : ""}>${esc(id)}</option>`).join("")
  );
}

export class TwinPanel {
  constructor(private hooks: TwinHooks) {}

  html(view: TwinView): string {
    return `${this.scenariosHtml(view)}${this.triggersHtml(view)}`;
  }

  private scenariosHtml(view: TwinView): string {
    const at = scenarioAt(view.error?.where);
    const rows = Object.entries(view.graph.scenarios ?? {})
      .map(([name, rs]) => {
        const swaps = Object.entries(rs)
          .map(([id, r]) => `<code>${esc(id)} = ${esc(showReplacement(r))}</code>`)
          .join(" ");
        const on = name === view.scenario;
        return `<li class="scenario${on ? " on" : ""}">
          <div class="row"><b>${esc(name)}</b>
            <button class="small" data-show="${esc(name)}">${on ? "Showing" : "Show"}</button>
            <button class="small" data-drop="${esc(name)}">Delete</button></div>
          <div class="swaps">${swaps || '<span class="muted">nothing replaced yet: select a layer and give it a value</span>'}</div>
          ${at?.[0] === name && view.error ? errorHtml(view.error) : ""}</li>`;
      })
      .join("");
    return `<h3>Scenarios</h3>
      <p class="hint-text">The same twin with some layers replaced by a number or by another layer. Only what reads a replaced layer is computed again.</p>
      <ul class="scenarios">${rows}</ul>
      <div class="add-row"><input class="new-scenario" placeholder="name, e.g. dry" spellcheck="false" /><button data-add-scenario>Add scenario</button></div>`;
  }

  private triggersHtml(view: TwinView): string {
    const ids = view.graph.nodes.map((n) => n.id);
    const at = triggerAt(view.error?.where);
    const formats = view.doc?.formats ?? [];
    const cards = (view.graph.triggers ?? [])
      .map((t, i) => {
        const when = whenOf(t);
        const bad = (field: string) => (at?.[0] === i && at[1] === field ? " bad" : "");
        const canonical = view.canonical[i];
        const reads =
          when === "every" && canonical?.every && canonical.every !== t.every
            ? `<small>reads as <code>${esc(canonical.every)}</code></small>`
            : "";
        const next = view.ticked?.next[i];
        const fired = view.ticked?.fired.filter((f) => f.trigger === i) ?? [];
        const whenBox =
          when === "every"
            ? `<input data-t="every" value="${esc(t.every ?? "")}" placeholder="daily, monday 07:00, 1h" spellcheck="false" />`
            : `<select data-t="${when}">${options(ids, t[when])}</select>`;
        const opts = (formats.find((f) => f.format === (canonical?.format ?? t.format?.toLowerCase()))?.options ?? [])
          .map(
            (o) => `<label class="opt${bad("options")}"><span>${esc(o.name)}</span>
              <input data-opt="${esc(o.name)}" value="${esc(show(t.options?.[o.name]))}" placeholder="${esc(o.what)}" spellcheck="false" /></label>`,
          )
          .join("");
        return `<li class="trigger${at?.[0] === i ? " failed" : ""}" data-i="${i}">
          <div class="row">
            <select data-when>${WHEN.map((k) => `<option value="${k}"${k === when ? " selected" : ""}>${k === "on_new" ? "on new data in" : k}</option>`).join("")}</select>
            <span class="grow${bad(when)}">${whenBox}</span>
            <button class="small" data-remove-trigger>Delete</button>
          </div>${reads}
          <div class="row"><span class="label">write</span>
            <span class="grow${bad("layer")}"><select data-t="layer">${options(ids, t.layer, when === "on" ? "the condition" : "choose a layer")}</select></span>
            <span class="${bad("format").trim()}"><select data-t="format">${formats
              .map((f) => `<option${f.format === (canonical?.format ?? t.format?.toLowerCase()) ? " selected" : ""}>${f.format}</option>`)
              .join("")}</select></span></div>
          <div class="row${bad("uri")}"><span class="label">to</span>
            <input data-t="uri" class="grow" value="${esc(t.uri ?? "")}" placeholder="file:///path/ (a folder ends in /)" spellcheck="false" /></div>
          ${opts ? `<div class="opts">${opts}</div>` : ""}
          ${at?.[0] === i && view.error ? errorHtml(view.error) : ""}
          ${next ? `<small>next: <code>${esc(next.slice(0, 16).replace("T", " "))} UTC</code></small>` : ""}
          ${fired.map((f) => `<small class="fired">wrote <code>${esc(f.path)}</code></small>`).join("")}
        </li>`;
      })
      .join("");
    const ticked = view.ticked
      ? `<p class="hint-text">Ticked at <code>${esc(view.ticked.now.slice(0, 16).replace("T", " "))} UTC</code>: ${
          view.ticked.fired.length
            ? `${view.ticked.fired.length} fired; ${esc(this.ran(view.ticked))}`
            : "nothing was due"
        }.</p>`
      : "";
    const tick = view.twinFile
      ? `<button class="primary" data-tick ${view.busy || !(view.graph.triggers ?? []).length ? "disabled" : ""}>Save and tick now</button>`
      : `<p class="hint-text">Ticking writes what the twin file says: start the server with one (<code>agrotwin serve field.twin.yaml</code>).</p>`;
    return `<h3>Triggers</h3>
      <p class="hint-text">${view.doc ? prose(view.doc.schedule.summary) : ""}</p>
      <ul class="triggers">${cards}</ul>
      <div class="actions"><button data-add-trigger>Add trigger</button>${tick}</div>${ticked}`;
  }

  private ran(t: Ticked): string {
    const all = Object.values(t.report).reduce((a, b) => ({ computed: a.computed + b.computed, cached: a.cached + b.cached }), {
      computed: 0,
      cached: 0,
    });
    return ranText(all) || "nothing computed";
  }

  /** Wires the controls `html` drew under `root`. */
  bind(root: HTMLElement, view: TwinView): void {
    const g = view.graph;
    const name = root.querySelector<HTMLInputElement>(".new-scenario");
    const addScenarioNow = () => {
      const done = addScenario(g, name!.value.trim());
      if (typeof done === "string") return this.hooks.refuse(done);
      this.hooks.change(done);
      this.hooks.scenario(name!.value.trim());
    };
    root.querySelector<HTMLButtonElement>("[data-add-scenario]")?.addEventListener("click", addScenarioNow);
    name?.addEventListener("keydown", (e) => e.key === "Enter" && addScenarioNow());
    for (const b of root.querySelectorAll<HTMLButtonElement>("[data-show]")) {
      b.onclick = () => this.hooks.scenario(b.dataset.show === view.scenario ? undefined : b.dataset.show);
    }
    for (const b of root.querySelectorAll<HTMLButtonElement>("[data-drop]")) {
      b.onclick = () => {
        if (b.dataset.drop === view.scenario) this.hooks.scenario(undefined);
        this.hooks.change(removeScenario(g, b.dataset.drop!));
      };
    }
    root.querySelector<HTMLButtonElement>("[data-add-trigger]")?.addEventListener("click", () => {
      const layer = g.nodes.at(-1)?.id;
      const fresh: Trigger = { every: "daily", layer, format: "geojson", uri: `file:///tmp/agrotwin/${layer ?? "out"}/` };
      this.hooks.change(setTrigger(g, (g.triggers ?? []).length, fresh));
    });
    root.querySelector<HTMLButtonElement>("[data-tick]")?.addEventListener("click", () => this.hooks.tick());
    for (const card of root.querySelectorAll<HTMLElement>("li.trigger")) {
      const i = Number(card.dataset.i);
      const t = g.triggers![i];
      const set = (next: Trigger) => this.hooks.change(setTrigger(g, i, next));
      card.querySelector<HTMLButtonElement>("[data-remove-trigger]")!.onclick = () =>
        this.hooks.change(setTrigger(g, i, undefined));
      card.querySelector<HTMLSelectElement>("[data-when]")!.onchange = (e) => {
        const to = (e.target as HTMLSelectElement).value as When;
        const next: Trigger = { ...t };
        const was = whenOf(t);
        delete next[was];
        next[to] = to === "every" ? "daily" : (t.layer ?? g.nodes[0]?.id ?? "");
        set(next);
      };
      for (const box of card.querySelectorAll<HTMLInputElement | HTMLSelectElement>("[data-t]")) {
        box.onchange = () => {
          const key = box.dataset.t as keyof Trigger;
          const next: Trigger = { ...t };
          const value = box.value.trim();
          if (value) (next as Record<string, unknown>)[key] = value;
          else delete next[key];
          set(next);
        };
      }
      for (const box of card.querySelectorAll<HTMLInputElement>("[data-opt]")) {
        box.onchange = () => {
          const opts = { ...t.options };
          const value = read(box.value, undefined);
          if (value === undefined) delete opts[box.dataset.opt!];
          else opts[box.dataset.opt!] = value;
          const next: Trigger = { ...t, options: opts };
          if (!Object.keys(opts).length) delete next.options;
          set(next);
        };
      }
    }
  }
}
