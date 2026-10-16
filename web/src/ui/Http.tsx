// HTTP: a route you can read at a glance (`POST /rain`, `GET /ndvi`), the URL it
// has while the twin runs (`agrotwin run`) and a request to try it with.
// HTTP readings is an `http/webhook@1` node; its message is mapped by clicking the fields of an
// example. HTTP in and HTTP out are cards on the canvas (`graph.ts`, `httpCards`): HTTP out an
// entry of the twin's `endpoints:`, wired from the layer it answers with as data (an image, a
// GeoTIFF, GeoJSON or a value), HTML out one answered with a web page (`format: map`, the layer on
// a map with its value under the pointer); HTTP in a drawn shape a
// request may bring instead (`shape:` of those endpoints), wired into that shape. The engine
// reads and checks them; what it wrote back canonical is shown next to what was typed.

import { ActionIcon, Badge, Box, Button, Code, CopyButton, Group, Paper, Select, Stack, Text, Textarea, TextInput, Title, Tooltip, UnstyledButton } from "@mantine/core";
import { IconBrowser, IconCheck, IconCopy, IconExternalLink, IconPlus, IconTrash, IconX } from "@tabler/icons-react";
import { useState } from "react";
import { boundsOf } from "../shapes";
import { addParamSetting, addRequestParam, removeNode, type Loose, bboxOf, endpointAt, httpCards, isPage, node, OUT_CARDS, outFits, outName, PAGE, QUERY_WORDS, removeRequestParam, rename, setEndpoint, setParam, shapesOf, urlPath, type Endpoint, type Graph, type IrNode } from "../graph";
import { SETTINGS, wires } from "../settings";
import { read, show } from "../params";
import { answerAt, change, remove, select, setLooseCard, wire, type State } from "../store";
import { isSetting } from "../settings";
import { CommitInput } from "./fields";
import { EngineAlert } from "./Prose";
import { Info, InfoLine } from "./Info";

/** Where `agrotwin run` listens unless given `--port`. */
const RUN_PORT = 8766;

export const WEBHOOK = "http/webhook@";

export function isWebhook(op: string): boolean {
  return op.startsWith(WEBHOOK);
}

export function isLive(op: string): boolean {
  return isWebhook(op) || op.startsWith("mqtt/subscribe@");
}

/** The params HTTP in shows itself, out of the list of settings. */
export const MAPPED = new Set(["path", "value", "sensor", "time", "sensors"]);

/** The URL of `path` on the running twin. */
export function runUrl(path: string): string {
  const host = typeof location === "undefined" || !location.hostname ? "127.0.0.1" : location.hostname;
  return `http://${host}:${RUN_PORT}/${path}`;
}

/** The twin or run on show, as `GET /api/running` names it. */
function runningKey(state: State): string | undefined {
  return state.run ? `runs/${state.run}` : state.file;
}

/** The twin running first that answers `path` on the shared port instead of the one on show. */
export function clashOf(state: State, path: string): string | undefined {
  const key = runningKey(state);
  const mine = state.running.find((t) => t.file === key);
  return mine?.clashes?.find((c) => c.path === `/${path}`)?.with;
}

/** Says that another twin running answers this route, so this one does not. */
function Clash({ state, path }: { state: State; path: string }) {
  const other = clashOf(state, path);
  if (!other) return null;
  const name = other.startsWith("runs/") ? `the run ${other.slice(5)}` : other.replace(/\.twin\.ya?ml$/, "");
  return (
    <Text size="xs" c="red">
      <Code>/{path}</Code> is answered by {name}, open in another tab on the same port: this twin does not answer it. Give one of them another path.
    </Text>
  );
}

/** The path a webhook node takes messages at: its `path`, or its id. */
export function webhookPath(n: IrNode): string {
  const p = n.params?.path;
  return urlPath(typeof p === "string" && p.trim() ? p : n.id);
}

function Method({ verb }: { verb: "GET" | "POST" | "GET·POST" }) {
  return (
    <Badge variant="filled" color={verb === "GET" ? "teal" : "orange"} radius="sm" size="lg" px={8} style={{ flexShrink: 0, overflow: "visible", minWidth: 54 }}>
      {verb}
    </Badge>
  );
}

function Copy({ text, label }: { text: string; label: string }) {
  return (
    <CopyButton value={text}>
      {({ copied, copy }) => (
        <Tooltip label={copied ? "Copied" : label}>
          <ActionIcon size="sm" variant="subtle" color={copied ? "teal" : "gray"} onClick={copy} aria-label={label}>
            {copied ? <IconCheck size={14} /> : <IconCopy size={14} />}
          </ActionIcon>
        </Tooltip>
      )}
    </CopyButton>
  );
}

/** The URL a route has while the twin runs, to copy or open. */
function UrlLine({ url, open }: { url: string; open?: boolean }) {
  return (
    <Group gap={4} wrap="nowrap">
      <Code style={{ flex: 1, minWidth: 0, overflow: "hidden", textOverflow: "ellipsis", whiteSpace: "nowrap" }}>{url}</Code>
      <Copy text={url} label="Copy the URL" />
      {open && (
        <Tooltip label="Open (the twin must be running)">
          <ActionIcon size="sm" variant="subtle" color="gray" component="a" href={url} target="_blank" rel="noreferrer" aria-label="Open">
            <IconExternalLink size={14} />
          </ActionIcon>
        </Tooltip>
      )}
    </Group>
  );
}

// --- HTTP readings (a webhook node) ----------------------------------------------------------

/** A JSON Pointer as the engine writes one (`soil.v`, `$.soil.v` → `/soil/v`), only to compare. */
function asPointer(text: unknown): string | undefined {
  if (typeof text !== "string" || !text.trim()) return undefined;
  const t = text.trim();
  if (t.startsWith("/")) return t;
  return `/${t.replace(/^\$\.?/, "").split(".").join("/")}`;
}

/** Every value in a message that is not an object or a list, with where it is. */
function leaves(value: unknown, at = ""): [string, unknown][] {
  if (Array.isArray(value)) return value.length ? leaves(value[0], at ? `${at}/0` : "") : [];
  if (value !== null && typeof value === "object") {
    return Object.entries(value).flatMap(([k, v]) => leaves(v, `${at}/${k}`));
  }
  return at ? [[at, value]] : [];
}

/** A message the mapping of `n` reads: the number where `value` says, the sensor and time where theirs say. */
function exampleOf(n: IrNode): string {
  const p = n.params ?? {};
  const sensors = p.sensors && typeof p.sensors === "object" ? Object.keys(p.sensors as object) : [];
  const fields: [string | undefined, unknown][] = [
    [asPointer(p.sensor), sensors[0] ?? "north"],
    [asPointer(p.value), 0.31],
    [asPointer(p.time), new Date().toISOString().slice(0, 16) + "Z"],
  ];
  if (!fields[1][0] && !fields[0][0] && !fields[2][0]) return "0.31";
  const out: Record<string, unknown> = {};
  for (const [at, v] of fields) {
    if (!at) continue;
    const keys = at.slice(1).split("/");
    let into = out;
    keys.slice(0, -1).forEach((k) => (into = (into[k] ??= {}) as Record<string, unknown>));
    into[keys.at(-1)!] = v;
  }
  return JSON.stringify(out);
}

const ROLES = [
  ["value", "Value", "The number"],
  ["sensor", "Sensor", "Which sensor sent it"],
  ["time", "Time", "When it was measured"],
] as const;

/** Where a new sensor goes until moved: the middle of the first shape drawn, rounded. */
function middle(state: State): [number, number] | undefined {
  const shape = Object.values(state.specs).find((sp) => sp.shape)?.shape;
  if (!shape) return undefined;
  const [w, s, e, n] = boundsOf(shape);
  const r = (x: number) => Math.round(x * 1e5) / 1e5;
  return [r((w + e) / 2), r((s + n) / 2)];
}

/** `n` with sensor `name` at `at` (longitude, latitude), or without it when `at` is undefined. */
function withSensor(g: Graph, n: IrNode, name: string, at: [number, number] | undefined): Graph {
  const sensors = { ...((n.params?.sensors as Record<string, unknown> | undefined) ?? {}) };
  if (at) sensors[name] = at;
  else delete sensors[name];
  g = setParam(g, n.id, "sensors", Object.keys(sensors).length ? sensors : undefined);
  // The boxes take longitude and latitude, so the twin says so unless it says otherwise.
  if (at && n.params?.crs === undefined) g = setParam(g, n.id, "crs", "EPSG:4326");
  return g;
}

/** Each sensor and where it is, in longitude and latitude; a name and its place per line. */
function Sensors({ n, state, bad, suggest }: { n: IrNode; state: State; bad: string | undefined; suggest: string | undefined }) {
  const sensors = (n.params?.sensors as Record<string, unknown> | undefined) ?? {};
  const [name, setName] = useState("");
  const names = Object.keys(sensors);
  const add = (who: string) => {
    const at = middle(state) ?? [0, 0];
    change(withSensor(state.graph, n, who, at));
    setName("");
  };
  return (
    <Stack gap={4}>
      <Group justify="space-between" wrap="nowrap">
        <Text size="sm" fw={500}>
          Where each sensor is
        </Text>
        <Info label="About sensors">
          <InfoLine>A new sensor starts in the middle of your field; write where it really is.</InfoLine>
          <InfoLine>Without sensors the readings are one value with no place.</InfoLine>
        </Info>
      </Group>
      {names.map((who) => (
        <Group key={who} gap={6} wrap="nowrap">
          <Code style={{ flexShrink: 0 }}>{who}</Code>
          <CommitInput
            size="xs"
            style={{ flex: 1 }}
            value={Array.isArray(sensors[who]) ? (sensors[who] as number[]).join(", ") : show(sensors[who])}
            placeholder="longitude, latitude"
            error={bad === "sensors" || bad === "crs" || undefined}
            commit={(t) => {
              const xy = t.split(/[ ,;]+/).filter(Boolean).map(Number);
              if (xy.length === 2 && xy.every(Number.isFinite)) change(withSensor(state.graph, n, who, xy as [number, number]));
              else change(setParam(state.graph, n.id, "sensors", { ...sensors, [who]: t }));
            }}
          />
          <ActionIcon variant="subtle" color="gray" onClick={() => change(withSensor(state.graph, n, who, undefined))} aria-label="Remove">
            <IconTrash size={14} />
          </ActionIcon>
        </Group>
      ))}
      {suggest && !names.includes(suggest) && (
        <Button size="compact-xs" variant="light" leftSection={<IconPlus size={13} />} onClick={() => add(suggest)} style={{ alignSelf: "flex-start" }}>
          Add sensor {suggest}
        </Button>
      )}
      <Group gap={6} wrap="nowrap">
        <TextInput
          size="xs"
          style={{ flex: 1 }}
          placeholder="Another sensor's name"
          value={name}
          onChange={(e) => setName(e.currentTarget.value)}
          onKeyDown={(e) => e.key === "Enter" && name.trim() && add(name.trim())}
          spellCheck={false}
        />
        <Button size="xs" variant="default" disabled={!name.trim()} onClick={() => add(name.trim())}>
          Add
        </Button>
      </Group>
    </Stack>
  );
}

/** An example message: paste one, and click each field to say what it is. */
function MessageMap({ n, state, bad }: { n: IrNode; state: State; bad: string | undefined }) {
  const [text, setText] = useState(() => exampleOf(n));
  let parsed: unknown;
  let broken = false;
  try {
    parsed = JSON.parse(text);
  } catch {
    broken = !!text.trim();
  }
  const fields = leaves(parsed);
  const role = (at: string) => ROLES.find(([k]) => asPointer(n.params?.[k]) === at)?.[0];
  const assign = (at: string, to: (typeof ROLES)[number][0] | undefined) => {
    let g: Graph = state.graph;
    for (const [k] of ROLES) {
      if (asPointer(n.params?.[k]) === at && k !== to) g = setParam(g, n.id, k, undefined);
    }
    if (to) g = setParam(g, n.id, to, at);
    // The sensor in the example is the first one, placed in the middle of the field until moved.
    const who = fields.find(([f]) => f === at)?.[1];
    const listed = n.params?.sensors as Record<string, unknown> | undefined;
    if (to === "sensor" && (typeof who === "string" || typeof who === "number") && !listed?.[String(who)]) {
      const fresh = node(g, n.id)!;
      g = withSensor(g, fresh, String(who), middle(state) ?? [0, 0]);
    }
    change(g);
  };
  const sensorAt = asPointer(n.params?.sensor);
  const named = fields.find(([f]) => f === sensorAt)?.[1];
  const lost = ROLES.filter(([k]) => n.params?.[k] !== undefined && !fields.some(([at]) => asPointer(n.params?.[k]) === at));
  return (
    <Stack gap={6}>
      <Text size="sm" fw={500}>
        What a message looks like
      </Text>
      <Textarea
        size="xs"
        autosize
        minRows={2}
        maxRows={8}
        value={text}
        onChange={(e) => setText(e.currentTarget.value)}
        error={broken ? "Not JSON yet" : undefined}
        spellCheck={false}
        styles={{ input: { fontFamily: "var(--mantine-font-family-monospace)", fontSize: 12 } }}
      />
      {fields.length > 0 ? (
        <Stack gap={4}>
          <Text size="xs" c="dimmed">
            Click what each field is:
          </Text>
          {fields.map(([at, v]) => {
            const is = role(at);
            return (
              <Group key={at} gap={6} wrap="nowrap" className="msg-field">
                <Code style={{ flexShrink: 0 }}>{at.slice(1).replace(/\//g, ".")}</Code>
                <Text size="xs" c="dimmed" truncate style={{ flex: 1, minWidth: 0 }}>
                  {show(v)}
                </Text>
                {ROLES.map(([k, label, hint]) => (
                  <Tooltip key={k} label={hint}>
                    <Badge
                      component="button"
                      variant={is === k ? "filled" : "outline"}
                      color={bad === k && is === k ? "red" : is === k ? "blue" : "gray"}
                      size="sm"
                      style={{ cursor: "pointer", textTransform: "none" }}
                      onClick={() => assign(at, is === k ? undefined : k)}
                    >
                      {label}
                    </Badge>
                  </Tooltip>
                ))}
              </Group>
            );
          })}
        </Stack>
      ) : (
        !broken && (
          <Text size="xs" c="dimmed">
            The message is the number itself. Paste a JSON object to pick its fields.
          </Text>
        )
      )}
      {lost.map(([k, label]) => (
        <Group key={k} gap={6}>
          <Text size="xs" c="dimmed">
            {label} is read at <Code>{show(n.params?.[k])}</Code>, not in this example.
          </Text>
          <Button size="compact-xs" variant="subtle" color="gray" onClick={() => change(setParam(state.graph, n.id, k, undefined))}>
            Forget it
          </Button>
        </Group>
      ))}
      {(sensorAt || n.params?.sensors !== undefined || !isWebhook(n.op)) && (
        <Sensors n={n} state={state} bad={bad} suggest={named === undefined || named === null ? undefined : String(named)} />
      )}
      {!n.params?.time && (
        <Text size="xs" c="dimmed">
          With no time field, each reading takes the time it arrives.
        </Text>
      )}
    </Stack>
  );
}

/** The route of an HTTP readings node, its URL and a request to try it; then its message, mapped. */
export function HttpIn({ n, state, bad }: { n: IrNode; state: State; bad: string | undefined }) {
  if (!isLive(n.op)) return null;
  const webhook = isWebhook(n.op);
  const path = webhookPath(n);
  const url = runUrl(path);
  const body = exampleOf(n);
  const curl = `curl -X POST ${url} -H 'content-type: application/json' -d '${body}'`;
  return (
    <Stack gap="sm">
      {webhook && (
        <Paper withBorder p="sm" radius="md" className={bad === "path" ? "field-bad" : undefined}>
          <Group gap={6} wrap="nowrap">
            <Method verb="POST" />
            <CommitInput
              size="xs"
              style={{ flex: 1 }}
              leftSection={<Text size="sm">/</Text>}
              leftSectionWidth={18}
              value={typeof n.params?.path === "string" ? n.params.path.replace(/^\/+/, "") : ""}
              placeholder={n.id}
              error={bad === "path" || undefined}
              aria-label="Path"
              commit={(t) => change(setParam(state.graph, n.id, "path", t.trim() ? t.trim() : undefined))}
            />
          </Group>
          <Stack gap={4} mt={8}>
            <Clash state={state} path={path} />
            <UrlLine url={url} />
            <Group gap={4} wrap="nowrap">
              <Text size="xs" c="dimmed" style={{ flex: 1 }}>
                Try it (every twin open runs):
              </Text>
              <Copy text={curl} label="Copy a curl command that posts the example" />
            </Group>
          </Stack>
        </Paper>
      )}
      <MessageMap key={n.id} n={n} state={state} bad={bad} />
    </Stack>
  );
}

// --- HTTP out ------------------------------------------------------------------------------

/** The format a new URL of a layer answers in: points as GeoJSON, a map as an image, else JSON. */
const FORMAT_WORDS: Record<string, string> = {
  png: "PNG image",
  cog: "GeoTIFF (COG)",
  geojson: "GeoJSON",
  json: "JSON",
  csv: "CSV table",
  map: "Web page",
};

/** What endpoint `i` is, how to set it, and its engine error if the error is about it. */
function useEndpoint(i: number, state: State) {
  const e = state.graph.endpoints![i];
  const at = endpointAt(state.error?.where);
  const mine = at?.[0] === i;
  const bad = (...fields: string[]) => (mine && fields.includes(at?.[1] ?? "")) || undefined;
  const served = state.served[i];
  const format = served?.format ?? e.format.trim().toLowerCase();
  const path = served?.path ?? urlPath(e.path);
  const set = (next: Endpoint) => change(setEndpoint(state.graph, i, next));
  const bbox = e.shape ? bboxOf(node(state.graph, e.shape)?.params?.geometry) : undefined;
  const query = [
    ...(bbox ? [`bbox=${bbox}`] : []),
    ...(e.params ?? []).map((p) => `${p}=${encodeURIComponent(String(node(state.graph, p)?.params?.value ?? ""))}`),
  ];
  const url = runUrl(path) + (query.length ? `?${query.join("&")}` : "");
  return { e, mine, bad, format, path, set, url };
}

/** What a request to the route of endpoint `e` may bring: the plot, and the query words. */
function Brings({ e, state }: { e: Endpoint; state: State }) {
  const query = state.describe?.endpoints?.query ?? [];
  return (
    <Box>
      <Text size="sm" fw={600} mb={4}>
        What a request may bring
      </Text>
      <Stack gap={4}>
        {e.shape && (
          <Text size="xs">
            <Code>bbox</Code> or a POSTed GeoJSON: the plot, in place of <b>{e.shape}</b> as drawn
          </Text>
        )}
        {query
          .filter((q) => q.name !== "bbox")
          .map((q) => (
            <Text key={q.name} size="xs">
              <Code>{q.name}</Code> <Text span c="dimmed" size="xs">{q.what.replace(/`/g, "")}</Text>
            </Text>
          ))}
      </Stack>
    </Box>
  );
}

/** The route of an HTTP in: its path, its URL and what a request to it may say. */
function InRoute({ i, state }: { i: number; state: State }) {
  const { e, mine, bad, path, set, url } = useEndpoint(i, state);
  const curl = `curl -X POST ${runUrl(path)} -d @plot.geojson`;
  return (
    <Stack gap={10}>
      <Group gap={6} wrap="nowrap">
        <Method verb={e.shape ? "GET·POST" : "GET"} />
        <CommitInput
          size="sm"
          style={{ flex: 1 }}
          leftSection={<Text size="sm">/</Text>}
          leftSectionWidth={18}
          value={e.path.replace(/^\/+/, "")}
          error={bad("path")}
          aria-label="Path"
          commit={(t) => set({ ...e, path: t.trim() })}
        />
      </Group>
      <Clash state={state} path={path} />
      <UrlLine url={url} open />
      {e.shape && (
        <Group gap={4} wrap="nowrap">
          <Code style={{ flex: 1, minWidth: 0, overflow: "hidden", textOverflow: "ellipsis", whiteSpace: "nowrap" }}>{curl}</Code>
          <Copy text={curl} label="Copy a request that posts a plot" />
        </Group>
      )}
      {!e.shape && shapesOf(state.graph, e.layer).length > 0 && (
        <Text size="xs" c="dimmed">
          Wire the HTTP in into {shapesOf(state.graph, e.layer).join(" or ")} and a request may bring the plot.
        </Text>
      )}
      <RequestParams
        names={e.params ?? []}
        state={state}
        add={(op, value) => change(addRequestParam(state.graph, i, op, value)[0])}
        remove={(name) => change(removeRequestParam(state.graph, i, name))}
        renamed={() => undefined}
      />
      {mine && state.error && <EngineAlert error={state.error} />}
    </Stack>
  );
}

/** The kinds of value a request param holds, the setting each is, and the value a new one starts with. */
const PARAM_KINDS: { op: string; label: string; value: () => unknown }[] = [
  { op: "core/number@1", label: "Number", value: () => 0 },
  { op: "core/date@1", label: "Date", value: () => new Date().toISOString().slice(0, 10) },
  { op: "core/choice@1", label: "Word", value: () => "none" },
];

/**
 * The settings a request may set (`params:` of its endpoint), each a port of the HTTP in that wires
 * into a param or an input of any step; `?<name>=<value>` sets it, its value here is what it is
 * without. A request that sets one to a value it cannot be (a word for a number) is refused (400).
 */
function RequestParams({
  names,
  state,
  add,
  remove: drop,
  renamed,
}: {
  names: string[];
  state: State;
  add: (op: string, value: unknown) => void;
  remove: (name: string) => void;
  /** Said after a setting is renamed (a loose HTTP in keeps its list itself). */
  renamed: (from: string, to: string) => void;
}) {
  const uses = wires(state.graph);
  const inputs = (name: string) => state.graph.nodes.filter((n) => n.inputs?.includes(name)).map((n) => n.id);
  const [bad, setBad] = useState<Record<string, string>>({});
  const renameTo = (from: string, to: string) => {
    const t = to.trim();
    if (t === from) return;
    const done = QUERY_WORDS.includes(t) ? `\`${t}\` is a word a request already says` : rename(state.graph, from, t);
    if (typeof done === "string") return setBad({ ...bad, [from]: done });
    setBad({});
    renamed(from, t);
    change(done);
  };
  return (
    <Box>
      <Text size="sm" fw={600} mb={4}>
        Request params
      </Text>
      <Text size="xs" c="dimmed" mb={6}>
        Each is a port of the HTTP in: wire it into a param of any step, and <Code>?name=value</Code> sets it for that request.
      </Text>
      <Stack gap={6}>
        {names.map((name) => {
          const n = node(state.graph, name);
          const kind = SETTINGS[n?.op ?? ""];
          const into = [...uses.filter((w) => w.from === name).map((w) => `${w.to}.${w.param}`), ...inputs(name)];
          return (
            <Paper key={name} withBorder p={6} radius="sm">
              <Group gap={6} wrap="nowrap" align="flex-start">
                <CommitInput
                  size="xs"
                  style={{ flex: 1 }}
                  leftSection={<Text size="xs">?</Text>}
                  leftSectionWidth={16}
                  value={name}
                  error={bad[name]}
                  aria-label="Name"
                  commit={(t) => renameTo(name, t)}
                />
                <CommitInput
                  size="xs"
                  style={{ flex: 1 }}
                  value={String(n?.params?.value ?? "")}
                  placeholder={kind === "date" ? "2026-04-01" : kind === "number" ? "0" : "word"}
                  aria-label={`Value of ${name} without the request`}
                  commit={(t) => change(setParam(state.graph, name, "value", kind === "number" && t.trim() !== "" && Number.isFinite(Number(t)) ? Number(t) : t.trim()))}
                />
                <Tooltip label="Remove">
                  <ActionIcon variant="subtle" color="gray" size="md" onClick={() => drop(name)} aria-label={`Remove ${name}`}>
                    <IconTrash size={14} />
                  </ActionIcon>
                </Tooltip>
              </Group>
              <Text size="xs" c="dimmed" mt={2}>
                {kind ?? "setting"} · {into.length ? `into ${into.join(", ")}` : `wire its port into a step${kind === "number" ? " (an input or a param)" : "'s param"}`}
                {kind === "number" ? " · not a number: 400" : kind === "date" ? " · not a date: 400" : ""}
              </Text>
            </Paper>
          );
        })}
        <Group gap={4}>
          {PARAM_KINDS.map((k) => (
            <Button
              key={k.op}
              size="compact-xs"
              variant="light"
              leftSection={<IconPlus size={12} />}
              onClick={() => add(k.op, k.value())}
            >
              {k.label}
            </Button>
          ))}
        </Group>
      </Stack>
    </Box>
  );
}

/** How an HTTP out answers: the format, and its options. */
function OutFormat({ i, state }: { i: number; state: State }) {
  const { e, mine, bad, format, set, url } = useEndpoint(i, state);
  const doc = state.describe?.endpoints;
  const option = (name: string, value: unknown) => {
    const options = { ...e.options };
    if (value === undefined) delete options[name];
    else options[name] = value;
    const next: Endpoint = { ...e, options };
    if (!Object.keys(options).length) delete next.options;
    set(next);
  };
  const options = doc?.formats.find((f) => f.format === format)?.options ?? [];
  const page = isPage(format);
  return (
    <Stack gap={10}>
      <Text size="sm" c={bad("format", "layer") ? "red" : "dimmed"}>
        Answers with {OUT_CARDS.find((c) => c.format === format)?.what ?? FORMAT_WORDS[format] ?? format}.
      </Text>
      {options.length > 0 && (
        <Group gap={6} grow>
          {options.map((o) =>
            o.name === "palette" ? (
              <Select
                key={o.name}
                size="xs"
                label="Colours"
                data={(doc?.palettes ?? []).map((p) => p.name)}
                value={typeof e.options?.palette === "string" ? e.options.palette : null}
                placeholder="viridis"
                error={bad("options")}
                clearable
                onChange={(v) => option("palette", v ?? undefined)}
              />
            ) : (
              <CommitInput
                key={o.name}
                size="xs"
                label={o.name}
                placeholder={o.what}
                value={show(e.options?.[o.name])}
                error={bad("options")}
                commit={(t) => option(o.name, read(t, undefined))}
              />
            ),
          )}
        </Group>
      )}
      <Text size="xs" c="dimmed">
        {page ? "Open it (the twin must be running):" : "Try it (the twin must be running):"}
      </Text>
      <UrlLine url={url} open />
      {mine && state.error && <EngineAlert error={state.error} />}
    </Stack>
  );
}

/** The URLs that answer with this layer while the twin runs, and a button to add one. */
export function HttpOut({ n, state }: { n: IrNode; state: State }) {
  const spec = state.specs[n.id];
  if (!spec || spec.kind === "shape") return null;
  const mine = (state.graph.endpoints ?? []).map((e, i) => [e, i] as const).filter(([e]) => e.layer === n.id);
  return (
    <Stack gap={6}>
      {mine.map(([e, i]) => (
        <UnstyledButton key={i} className="step-row" onClick={() => select(`http:in:${i}`)}>
          <Group gap={8} wrap="nowrap">
            <Method verb={e.shape ? "GET·POST" : "GET"} />
            <Text size="sm" ff="monospace" truncate style={{ flex: 1 }}>
              /{urlPath(e.path)}
            </Text>
            <Text size="xs" c="dimmed">
              {FORMAT_WORDS[e.format] ?? e.format}
            </Text>
          </Group>
        </UnstyledButton>
      ))}
      <Button
        variant="default"
        fullWidth
        justify="flex-start"
        leftSection={<IconPlus size={15} />}
        onClick={() => answerAt(n.id)}
        title="Adds an HTTP in (the route) and an HTTP out (the answer) around this step: while the twin runs, a request gives it as it is then — an image, a GeoTIFF, GeoJSON or a value."
      >
        {mine.length ? "Answer at another URL" : "Answer at a URL"}
      </Button>
      {outFits(PAGE, spec) && (
        <Button
          variant="default"
          fullWidth
          justify="flex-start"
          leftSection={<IconBrowser size={15} />}
          onClick={() => answerAt(n.id, PAGE)}
          title="Adds an HTTP in (the route) and an HTML out (the page) around this step: while the twin runs, the route is a web page with the step on a map and its value under the pointer."
        >
          Show on a web page
        </Button>
      )}
    </Stack>
  );
}

// --- the twin's routes ---------------------------------------------------------------------

export function CardHead({ id, title, verb, info }: { id: string; title: string; verb?: "GET" | "POST" | "GET·POST"; info?: React.ReactNode }) {
  return (
    <Group justify="space-between" wrap="nowrap" gap={6}>
      <Group gap={8} wrap="nowrap">
        {verb && <Method verb={verb} />}
        <Title order={4}>{title}</Title>
      </Group>
      <Group gap={2} wrap="nowrap">
        {info && <Info>{info}</Info>}
        <Tooltip label="Delete (⌫)">
          <ActionIcon variant="subtle" color="gray" onClick={() => remove(id)} aria-label="Delete">
            <IconTrash size={16} />
          </ActionIcon>
        </Tooltip>
        <Tooltip label="Close (Esc)">
          <ActionIcon variant="subtle" color="gray" onClick={() => select(undefined)} aria-label="Close">
            <IconX size={16} />
          </ActionIcon>
        </Tooltip>
      </Group>
    </Group>
  );
}

/** What an HTTP card on the canvas is, and its settings. */
export function CardPanel({ id, state }: { id: string; state: State }) {
  const card = httpCards(state.graph, state.loose).find((c) => c.id === id);
  if (!card) return null;
  const i = card.endpoint;
  if (i !== undefined) {
    const e = state.graph.endpoints![i];
    const other = card.kind === "in" ? `http:out:${i}` : `http:in:${i}`;
    return (
      <Stack gap="md" p="md">
        <CardHead
          id={id}
          title={card.kind === "in" ? "HTTP in" : outName(e.format)}
          verb={card.kind === "in" ? (e.shape ? "GET·POST" : "GET") : undefined}
          info={
            <>
              <InfoLine>
                {card.kind === "in" ? (
                  <>
                    A request to this route runs the flow and is answered by its{" "}
                    <UnstyledButton onClick={() => select(other)} style={{ textDecoration: "underline" }}>
                      {outName(e.format)}
                    </UnstyledButton>
                    , with <b>{e.layer}</b>{isPage(e.format) ? " on a web page" : ""}.
                  </>
                ) : (
                  <>
                    Answers the request of its{" "}
                    <UnstyledButton onClick={() => select(other)} style={{ textDecoration: "underline" }}>
                      HTTP in
                    </UnstyledButton>{" "}
                    (<Code>/{urlPath(e.path)}</Code>) with <b>{e.layer}</b>, as it is then
                    {isPage(e.format)
                      ? ": a web page with it on a map, its value under the pointer, and with a plot the HTTP in lets a request bring, a button to draw another."
                      : `: ${OUT_CARDS.find((c) => c.format === e.format)?.what ?? e.format}.`}
                  </>
                )}
              </InfoLine>
              {card.kind === "in" && <Brings e={e} state={state} />}
            </>
          }
        />
        {card.kind === "in" ? (
          <InRoute i={i} state={state} />
        ) : (
          <>
            <Clash state={state} path={state.served[i]?.path ?? urlPath(e.path)} />
            <OutWires id={id} state={state} />
            <OutFormat i={i} state={state} />
          </>
        )}
      </Stack>
    );
  }
  const loose = state.loose.find((c) => c.id === id)!;
  return (
    <Stack gap="md" p="md">
      <CardHead
        id={id}
        title={card.kind === "in" ? "HTTP in" : outName(loose.format)}
        verb={card.kind === "in" ? "GET" : undefined}
        info={
          <InfoLine>
            {card.kind === "in"
              ? "A request to its route runs the flow and is answered by the HTTP out after it. Into a Shape, a request may also bring the plot (?bbox= or a POSTed GeoJSON)."
              : `Answers the request of the HTTP in before it in the flow with ${OUT_CARDS.find((c) => c.format === loose.format)?.what ?? "the step wired into it"}.`}
          </InfoLine>
        }
      />
      {card.kind === "in" && (
        <CommitInput
          size="sm"
          label="Route"
          leftSection={<Text size="sm">/</Text>}
          leftSectionWidth={18}
          placeholder="ndvi"
          value={loose.path ?? ""}
          commit={(t) => setLooseCard({ ...loose, path: t.trim() || undefined })}
        />
      )}
      {card.kind === "in" && <LooseParams loose={loose} state={state} />}
      {card.kind === "out" && <OutWires id={id} state={state} />}
      <Text size="sm" c="dimmed">
        {card.kind === "in"
          ? "Next: wire its dot into the request port of an out card (Image, GeoTIFF, GeoJSON, JSON, CSV or HTML out); into a Shape, a request may also bring the plot."
          : !loose.request
            ? "Wire an HTTP in into its request port (the top dot)."
            : "Wire the step to answer with into its lower dot."}{" "}
        Saved once it has its pair.
      </Text>
    </Stack>
  );
}

/** The settings a request to a loose HTTP in may set: nodes of the twin already, its list the card's. */
function LooseParams({ loose, state }: { loose: Loose; state: State }) {
  const names = loose.params ?? [];
  return (
    <RequestParams
      names={names}
      state={state}
      add={(op, value) => {
        const [graph, id] = addParamSetting(state.graph, op, value);
        setLooseCard({ ...loose, params: [...names, id] });
        change(graph);
      }}
      remove={(name) => {
        setLooseCard({ ...loose, params: names.filter((p) => p !== name) });
        change(removeNode(state.graph, name));
      }}
      renamed={(from, to) => setLooseCard({ ...loose, params: names.map((p) => (p === from ? to : p)) })}
    />
  );
}

/**
 * What an HTTP out is wired to, picked from a list instead of drawing the wire: the HTTP in whose
 * requests it answers, and the step it answers with. Picking one is the same as dropping the wire.
 */
function OutWires({ id, state }: { id: string; state: State }) {
  const cards = httpCards(state.graph, state.loose);
  const card = cards.find((c) => c.id === id);
  if (!card) return null;
  const format = card.format ?? "json";
  const ins = cards
    .filter((c) => c.kind === "in")
    .map((c) => {
      const route = c.endpoint !== undefined ? state.graph.endpoints?.[c.endpoint]?.path : state.loose.find((l) => l.id === c.id)?.path;
      const theirs = c.endpoint !== undefined && c.id !== card.request;
      return { value: c.id, label: `HTTP in · ${route ? `/${urlPath(route)}` : "no route yet"}${theirs ? " (has its answer)" : ""}`, disabled: theirs };
    });
  const steps = state.graph.nodes
    .filter((n) => !isSetting(n.op) && state.specs[n.id] && state.specs[n.id].kind !== "shape" && outFits(format, state.specs[n.id]))
    .map((n) => ({ value: n.id, label: n.id }));
  return (
    <Stack gap={8}>
      <Select
        size="sm"
        label="Request"
        description="The HTTP in it answers"
        placeholder={ins.length ? "Pick an HTTP in" : "Add an HTTP in first"}
        data={ins}
        value={card.request ?? null}
        onChange={(v) => v && v !== card.request && wire(v, id)}
        allowDeselect={false}
      />
      <Select
        size="sm"
        label="Answers with"
        description="The step it sends back"
        placeholder="Pick a step"
        data={steps}
        value={card.wired ?? null}
        onChange={(v) => v && v !== card.wired && wire(v, id)}
        searchable
        allowDeselect={false}
      />
    </Stack>
  );
}
