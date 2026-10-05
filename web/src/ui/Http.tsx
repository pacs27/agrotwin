// HTTP, as in Node-RED: a route you can read at a glance (`POST /rain`, `GET /ndvi`), the URL it
// has while the twin runs (`agrotwin run`) and a request to try it with.
// HTTP readings is an `http/webhook@1` node; its message is mapped by clicking the fields of an
// example. HTTP in and HTTP out are cards on the canvas (`graph.ts`, `httpCards`): HTTP out an
// entry of the twin's `endpoints:`, wired from the layer it answers with; HTTP in a drawn shape a
// request may bring instead (`shape:` of those endpoints), wired into that shape. The engine
// reads and checks them; what it wrote back canonical is shown next to what was typed.

import { ActionIcon, Badge, Box, Button, Code, CopyButton, Group, Paper, Select, Stack, Text, Textarea, TextInput, Title, Tooltip, UnstyledButton } from "@mantine/core";
import { IconCheck, IconCopy, IconExternalLink, IconPlus, IconTrash, IconX } from "@tabler/icons-react";
import { useState } from "react";
import { boundsOf } from "../shapes";
import { bboxOf, endpointAt, httpCards, node, setEndpoint, setParam, shapesOf, urlPath, type Endpoint, type Graph, type IrNode } from "../graph";
import { read, show } from "../params";
import { answerAt, change, remove, select, setLooseCard, type State } from "../store";
import { CommitInput } from "./fields";
import { EngineAlert } from "./Prose";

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
      <Text size="sm" fw={500}>
        Where each sensor is
      </Text>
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
      <Text size="xs" c="dimmed">
        A new sensor starts in the middle of your field; write where it really is. Without sensors the readings are one value with no place.
      </Text>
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
            <UrlLine url={url} />
            <Group gap={4} wrap="nowrap">
              <Text size="xs" c="dimmed" style={{ flex: 1 }}>
                Try it while the twin runs (<Code>agrotwin run</Code>):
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
  const url = runUrl(path) + (bbox ? `?bbox=${bbox}` : "");
  return { e, mine, bad, format, path, set, url };
}

/** The route of an HTTP in: its path, its URL and what a request to it may say. */
function InRoute({ i, state }: { i: number; state: State }) {
  const { e, mine, bad, path, set, url } = useEndpoint(i, state);
  const query = state.describe?.endpoints?.query ?? [];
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
      <UrlLine url={url} open />
      <Box>
        <Text size="xs" fw={700} tt="uppercase" c="dimmed" mb={4} style={{ letterSpacing: "0.06em" }}>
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
      {mine && state.error && <EngineAlert error={state.error} />}
    </Stack>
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
  return (
    <Stack gap={10}>
      <Select
        label="Answer as"
        allowDeselect={false}
        data={(doc?.formats ?? []).map((f) => ({ value: f.format, label: FORMAT_WORDS[f.format] ?? f.format }))}
        value={format}
        error={bad("format", "layer")}
        onChange={(v) => {
          if (!v) return;
          const next: Endpoint = { ...e, format: v };
          delete next.options;
          set(next);
        }}
      />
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
        Try it (the twin must be running):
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
      <Text size="xs" fw={700} tt="uppercase" c="dimmed" style={{ letterSpacing: "0.06em" }}>
        HTTP
      </Text>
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
      <Button variant="default" fullWidth justify="flex-start" leftSection={<IconPlus size={15} />} onClick={() => answerAt(n.id)}>
        {mine.length ? "Answer at another URL" : "Answer at a URL (HTTP in → HTTP out)"}
      </Button>
      {!mine.length && (
        <Text size="xs" c="dimmed">
          Adds an HTTP in (the route) and an HTTP out (the answer) around this step: while the twin runs, a request gives
          it as it is then — an image, a GeoTIFF, GeoJSON or a value.
        </Text>
      )}
    </Stack>
  );
}

// --- the twin's routes ---------------------------------------------------------------------

/** Every route of the twin, in and out, each one selecting its node. */
export function Routes({ state }: { state: State }) {
  const g = state.graph;
  const ins = g.nodes.filter((n) => isWebhook(n.op));
  const outs = (g.endpoints ?? []).map((e, i) => [e, i] as const);
  const at = endpointAt(state.error?.where);
  if (!ins.length && !outs.length) {
    return (
      <Text size="xs" c="dimmed">
        None yet. Drag <b>HTTP out</b> from the palette and wire a step into it to serve that step; <b>HTTP readings</b>
        (Sources → Live readings) takes readings.
      </Text>
    );
  }
  const row = (key: string, verb: "GET" | "POST" | "GET·POST", path: string, node: string, what: string, bad = false) => (
    <UnstyledButton key={key} className="step-row" onClick={() => select(node)}>
      <Group gap={8} wrap="nowrap">
        <Method verb={verb} />
        <Box style={{ flex: 1, minWidth: 0 }}>
          <Text size="sm" ff="monospace" truncate c={bad ? "red" : undefined}>
            /{path}
          </Text>
          <Text size="xs" c="dimmed" truncate>
            {what}
          </Text>
        </Box>
      </Group>
    </UnstyledButton>
  );
  return (
    <Stack gap={4}>
      {ins.map((n) => row(`in:${n.id}`, "POST", webhookPath(n), n.id, `readings into ${n.id}`))}
      {outs.map(([e, i]) =>
        row(
          `out:${i}`,
          e.shape ? "GET·POST" : "GET",
          state.served[i]?.path ?? urlPath(e.path),
          `http:in:${i}`,
          `${e.layer} as ${FORMAT_WORDS[state.served[i]?.format ?? e.format] ?? e.format}${e.shape ? `, for the plot the request brings` : ""}`,
          at?.[0] === i,
        ),
      )}
      <Text size="xs" c="dimmed" mt={4}>
        Served at <Code>{runUrl("")}</Code> by <Code>agrotwin run field.twin.yaml</Code>.
      </Text>
    </Stack>
  );
}

// --- an HTTP card selected on the canvas ------------------------------------------------------

function CardHead({ id, title, verb }: { id: string; title: string; verb?: "GET" | "POST" | "GET·POST" }) {
  return (
    <Group justify="space-between" wrap="nowrap" gap={6}>
      <Group gap={8} wrap="nowrap">
        {verb && <Method verb={verb} />}
        <Title order={4}>{title}</Title>
      </Group>
      <Group gap={2} wrap="nowrap">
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
        <CardHead id={id} title={card.kind === "in" ? "HTTP in" : "HTTP out"} verb={card.kind === "in" ? (e.shape ? "GET·POST" : "GET") : undefined} />
        <Text size="sm">
          {card.kind === "in" ? (
            <>
              A request to this route runs the flow and is answered by its{" "}
              <UnstyledButton onClick={() => select(other)} style={{ textDecoration: "underline" }}>
                HTTP out
              </UnstyledButton>
              , with <b>{e.layer}</b>.
            </>
          ) : (
            <>
              Answers the request of its{" "}
              <UnstyledButton onClick={() => select(other)} style={{ textDecoration: "underline" }}>
                HTTP in
              </UnstyledButton>{" "}
              (<Code>/{urlPath(e.path)}</Code>) with <b>{e.layer}</b>, as it is then.
            </>
          )}
        </Text>
        {card.kind === "in" ? <InRoute i={i} state={state} /> : <OutFormat i={i} state={state} />}
      </Stack>
    );
  }
  const loose = state.loose.find((c) => c.id === id)!;
  return (
    <Stack gap="md" p="md">
      <CardHead id={id} title={card.kind === "in" ? "HTTP in" : "HTTP out"} verb={card.kind === "in" ? "GET" : undefined} />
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
      <Text size="sm">
        {card.kind === "in"
          ? loose.wired
            ? `It goes into ${loose.wired}. Now wire what the flow gives into an HTTP out: it answers this request.`
            : "Wire its dot into where the flow starts. Into a Shape, a request may also bring the plot (?bbox= or a POSTed GeoJSON)."
          : loose.wired
            ? `${loose.wired} goes into it. Now an HTTP in before it in the flow: its route is where this answers.`
            : "Wire a step's dot into it: it answers the request of the HTTP in before it with that step — an image, a GeoTIFF, GeoJSON or a value."}
      </Text>
      <Text size="xs" c="dimmed">
        Not saved until it has its pair.
      </Text>
    </Stack>
  );
}
