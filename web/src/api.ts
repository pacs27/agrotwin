// The routes of `agrotwin serve` (bindings/python/python/agrotwin/serve.py), typed.

import type { Graph } from "./graph";

export interface EngineError {
  code: string;
  where: string | null;
  detail: string;
  fix: string[];
}

export class ApiError extends Error {
  constructor(
    readonly status: number,
    readonly error: EngineError,
  ) {
    super(`${error.code}: ${error.detail}`);
  }
}

export interface Param {
  name: string;
  summary?: string;
  required?: boolean;
  default?: unknown;
  schema?: { type?: string; examples?: unknown[]; enum?: unknown[]; [k: string]: unknown };
  spellings?: { from: unknown; to: unknown }[];
}

export interface OpDoc {
  op: string;
  origin: string;
  summary: string;
  kinds: string[];
  inputs: { min: number; max: number | null; names: string[] };
  params: Param[];
}

export interface Variable {
  alias: string;
  id: string;
  units: string;
}

export interface Describe {
  format: string;
  engine: string;
  catalog: string;
  ops: OpDoc[];
  variables: Variable[];
}

export interface Spec {
  kind: string;
  units: string;
  variable?: string;
  freq?: string;
  crs?: string;
  resolution?: string;
  bbox?: number[];
  [key: string]: unknown;
}

export type Report = Record<string, { computed: number; cached: number }>;

async function call<T>(method: string, path: string, body?: unknown): Promise<T> {
  let res: Response;
  try {
    res = await fetch(path, {
      method,
      headers: body === undefined ? undefined : { "Content-Type": "application/json" },
      body: body === undefined ? undefined : JSON.stringify(body),
    });
  } catch (e) {
    throw new ApiError(0, {
      code: "Unreachable",
      where: null,
      detail: `the server did not answer (${e})`,
      fix: ["start it with `agrotwin serve --web web/dist`"],
    });
  }
  const answer = await res.json().catch(() => null);
  if (!res.ok) {
    const error = answer?.error ?? {
      code: `Http${res.status}`,
      where: null,
      detail: res.statusText,
      fix: ["see the server's output"],
    };
    throw new ApiError(res.status, error);
  }
  return answer as T;
}

export const api = {
  describe: () => call<Describe>("GET", "/api/describe"),
  add: (graph: Graph) => call<{ specs: Record<string, Spec> }>("POST", "/api/add", { graph }),
  output: (graph: Graph, layer: string, format: string, series: boolean) =>
    call<{ files: string[]; report: Report }>("POST", "/api/output", { graph, layer, format, series }),
  load: (text: string) => call<Graph>("POST", "/api/load", { text }),
  dump: (graph: Graph) => call<{ text: string }>("POST", "/api/dump", { graph }),
  twin: () => call<Graph>("GET", "/api/twin"),
  saveTwin: (graph: Graph) => call<{ text: string }>("PUT", "/api/twin", { graph }),
};

/** The instant of a file of a series (`kc-20260901T000000Z.geojson`), as ISO 8601. */
export function timeOf(file: string): string | undefined {
  const m = /-(\d{4})(\d{2})(\d{2})T(\d{2})(\d{2})(\d{2})Z\.\w+$/.exec(file);
  return m ? `${m[1]}-${m[2]}-${m[3]}T${m[4]}:${m[5]}:${m[6]}Z` : undefined;
}
