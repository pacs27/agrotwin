// The settings of a side node (`sides.ts`): a debug, an inject, an output or a schedule. Each edits
// its entry in the twin's blocks; what it is wired to is drawn on the canvas, not chosen here.

import { Button, Code, Group, Paper, Select, Stack, Text, ActionIcon, Tooltip } from "@mantine/core";
import { IconClockPlay, IconDownload, IconPlayerPlay, IconPlus, IconRefresh, IconTrash } from "@tabler/icons-react";
import type { DebugLine } from "../api";
import type { Trigger } from "../graph";
import { read, show } from "../params";
import { entryOf, isLiveOp, outputWord, setDebug, setInject, sideNodes, type Debug, type Inject, type Notify, type Side } from "../sides";
import { change, clearDebug, download, editLoose, editOutput, refreshDebug, respellSchedule, select, sendInject, tick, type State } from "../store";
import { CommitArea, CommitInput } from "./fields";
import { CardHead } from "./Http";
import { EngineAlert } from "./Prose";
import { InfoLine } from "./Info";

/** The entry and field an error is about (`/debug/0/point` → `[0, "point"]`). */
function blockAt(where: string | null | undefined, key: string): [number, string | undefined] | undefined {
  const m = new RegExp(`^/${key}/(\\d+)(?:/([^/]+))?`).exec(where ?? "");
  return m ? [Number(m[1]), m[2]] : undefined;
}

function Wired({ what, id }: { what: string; id: string | undefined }) {
  return (
    <Text size="sm" c="dimmed">
      {what}{" "}
      {id ? (
        <Code style={{ cursor: "pointer" }} onClick={() => select(id)}>
          {id}
        </Code>
      ) : (
        "nothing yet: wire it on the canvas"
      )}
    </Text>
  );
}

function utc(t: string): string {
  return `${t.slice(0, 16).replace("T", " ")} UTC`;
}

/** The lines a debug node said, newest first. */
export function DebugLog({ lines, empty }: { lines: (DebugLine & { at: string })[]; empty: string }) {
  if (!lines.length) {
    return (
      <Text size="xs" c="dimmed">
        {empty}
      </Text>
    );
  }
  return (
    <Stack gap={4}>
      {lines.map((l, i) => (
        <Paper key={i} withBorder p={6} className="debug-line">
          <Text size="xs" c="dimmed">
            {l.at} · {l.node}
            {l.as !== "summary" ? ` · ${l.as}` : ""}
          </Text>
          <Text size="xs" ff="monospace" c={l.error ? "red" : undefined} style={{ whiteSpace: "pre-wrap" }}>
            {l.error ? `${l.error.detail} (${[l.error.fix].flat().join("; ")})` : l.text}
          </Text>
        </Paper>
      ))}
    </Stack>
  );
}

function DebugPanel({ side, state }: { side: Side; state: State }) {
  const g = state.graph;
  const d = side.index !== undefined ? (entryOf(g, side.id) as Debug) : undefined;
  const at = blockAt(state.error?.where, "debug");
  const bad = at?.[0] === side.index;
  const set = (next: Debug) => change(setDebug(g, side.index!, next));
  const point = Array.isArray(d?.point) ? (d!.point as number[]).join(", ") : show(d?.point);
  return (
    <Stack gap="sm">
      <Wired what="Shows" id={side.wired} />
      {d && (
        <>
          <Select
            size="xs"
            label="As"
            allowDeselect={false}
            data={[
              { value: "summary", label: "Summary: one line" },
              { value: "stats", label: "Statistics: percentiles, mean, histogram" },
              { value: "zones", label: "Zones: the value of each zone" },
              { value: "point", label: "Point: the value at a place" },
            ]}
            value={(d.as ?? "summary").toLowerCase()}
            onChange={(v) => {
              const next: Debug = { ...d, as: v ?? "summary" };
              if (v !== "point") delete next.point;
              set(next);
            }}
          />
          {(d.as ?? "").toLowerCase() === "point" && (
            <CommitInput
              size="xs"
              label="At (longitude, latitude)"
              placeholder="-4.342, 37.656"
              value={point}
              error={(bad && at?.[1] === "point") || undefined}
              commit={(v) => set({ ...d, point: v.trim() || undefined })}
            />
          )}
          {bad && state.error && <EngineAlert error={state.error} />}
          <Group justify="space-between">
            <Text size="xs" fw={700} tt="uppercase" c="dimmed">
              What it said
            </Text>
            <Button size="compact-xs" variant="light" leftSection={<IconRefresh size={12} />} onClick={() => void refreshDebug()}>
              Ask now
            </Button>
          </Group>
          <DebugLog lines={state.debugLog.filter((l) => l.id === side.id)} empty="Nothing yet: it speaks after a Run, an inject or a tick, or when asked." />
        </>
      )}
    </Stack>
  );
}

function InjectPanel({ side, state }: { side: Side; state: State }) {
  const g = state.graph;
  const saved = side.index !== undefined ? (entryOf(g, side.id) as Inject) : undefined;
  const l = state.sideLoose.find((x) => x.id === side.id);
  const target = g.nodes.find((n) => n.id === side.wired);
  const mqtt = target?.op.startsWith("mqtt/");
  const at = blockAt(state.error?.where, "inject");
  const bad = at?.[0] === side.index;
  const message = saved ? saved.message : l?.message;
  const topic = saved ? saved.topic : l?.topic;
  const set = (patch: Partial<Inject>) => {
    if (saved) {
      const next: Inject = { ...saved, ...patch };
      if (!next.topic) delete next.topic;
      change(setInject(g, side.index!, next));
    } else if (l) editLoose({ ...l, ...("message" in patch ? { message: patch.message } : {}), ...("topic" in patch ? { topic: patch.topic } : {}) });
  };
  return (
    <Stack gap="sm">
      <Wired what="Sends to" id={side.wired} />
      <CommitArea
        label="Message"
        value={message === undefined ? "" : JSON.stringify(message, null, 1)}
        error={(bad && at?.[1] === "message") || undefined}
        commit={(v) => {
          try {
            set({ message: v.trim() ? JSON.parse(v) : undefined });
          } catch {
            set({ message: v.trim() });
          }
        }}
      />
      {mqtt && (
        <CommitInput size="xs" label="Topic" placeholder="farm/soil/north" value={topic ?? ""} commit={(v) => set({ topic: v.trim() || undefined })} />
      )}
      {bad && state.error && <EngineAlert error={state.error} />}
      <Button size="xs" leftSection={<IconPlayerPlay size={14} />} disabled={!saved || !!state.error} onClick={() => void sendInject(side.id)}>
        Send it now
      </Button>
    </Stack>
  );
}

function SchedulePanel({ side, state }: { side: Side; state: State }) {
  const canonical = state.canonical.find((_, i) => state.graph.triggers?.[i]?.every === side.every)?.every;
  return (
    <Stack gap="sm">
      <CommitInput label="When" placeholder="daily, monday 07:00, 1h" value={side.every ?? ""} commit={(v) => respellSchedule(side.id, v)} />
      {canonical && canonical !== side.every && (
        <Text size="xs" c="dimmed" mt={-6}>
          read as <Code>{canonical}</Code>
        </Text>
      )}
      <Text size="sm" c="dimmed">
        Fires {side.fires?.length ? side.fires.map((f) => <Code key={f} style={{ cursor: "pointer", marginRight: 4 }} onClick={() => select(f)}>{f}</Code>) : "nothing yet: wire its dot into the bottom dot of an output"}
      </Text>
    </Stack>
  );
}

/** A notification's destinations, each with its message; `{zones}`, `{values}`, `{step}` are filled in when it fires. */
function NotifyList({ list, set }: { list: Notify[]; set: (next: Notify[]) => void }) {
  return (
    <Stack gap={6}>
      {list.map((n, i) => (
        <Paper key={i} withBorder p={6}>
          <Group gap={4} wrap="nowrap" align="flex-end">
            <CommitInput
              size="xs"
              style={{ flex: 1 }}
              label={i === 0 ? "Send to" : undefined}
              placeholder="me@example.com, mqtt://broker/topic, telegram:123"
              value={n.to}
              commit={(v) => set(list.map((x, j) => (j === i ? { ...x, to: v.trim() } : x)))}
            />
            <Tooltip label="Remove">
              <ActionIcon variant="subtle" color="gray" onClick={() => set(list.filter((_, j) => j !== i))}>
                <IconTrash size={14} />
              </ActionIcon>
            </Tooltip>
          </Group>
          <CommitInput
            size="xs"
            mt={4}
            placeholder="Message: {layer} at {step}: {values}"
            value={n.message ?? ""}
            commit={(v) => set(list.map((x, j) => (j === i ? { ...x, message: v.trim() || undefined } : x)))}
          />
        </Paper>
      ))}
      <Button size="compact-xs" variant="subtle" leftSection={<IconPlus size={12} />} onClick={() => set([...list, { to: "" }])} w="fit-content">
        Add a destination
      </Button>
    </Stack>
  );
}

function notifyList(t: Trigger): Notify[] {
  const raw = t.notify === undefined ? [] : Array.isArray(t.notify) ? t.notify : [t.notify];
  return raw.map((n) => (typeof n === "string" ? { to: n } : (n as Notify)));
}

/** The formats as a farmer reads them. */
const FORMAT_WORDS: Record<string, string> = {
  shp: "Shapefile (most monitors)",
  kml: "KML (drones, Google Earth)",
  isoxml: "ISOXML (ISOBUS terminals)",
  cog: "GeoTIFF",
  geojson: "GeoJSON",
  modbus: "Modbus register",
};

/** The machine options in the words of the cab, with an example. */
const OPTION_WORDS: Record<string, [string, string]> = {
  cell: ["Working width", "24m"],
  heading: ["Driving direction", "north, east, 35"],
  units: ["Rate units", "kg/ha, L/ha"],
  calibration: ["Calibration", "95%"],
  row_spacing: ["Row spacing", "0.52m"],
  property: ["Rate field", "RATE"],
};

function OutputPanel({ side, state }: { side: Side; state: State }) {
  const g = state.graph;
  const i = side.index;
  const t: Trigger = i !== undefined ? g.triggers![i] : (state.sideLoose.find((l) => l.id === side.id)?.trigger ?? {});
  const at = blockAt(state.error?.where, "triggers");
  const bad = (field: string) => at !== undefined && at[0] === i && at[1] === field;
  const canonical = i !== undefined ? state.canonical[i] : undefined;
  const formats = state.doc?.formats ?? [];
  const format = canonical?.format ?? t.format?.toLowerCase();
  const options = formats.find((f) => f.format === format)?.options ?? [];
  const next = i !== undefined ? state.ticked?.next[i] : undefined;
  const fired = i !== undefined ? (state.ticked?.fired.filter((f) => f.trigger === i) ?? []) : [];
  const edit = (f: (t: Trigger) => Trigger) => editOutput(side.id, f);
  const field = (key: keyof Trigger, value: string | null) =>
    edit((t) => {
      const next: Trigger = { ...t };
      const v = (value ?? "").trim();
      if (v) (next as Record<string, unknown>)[key] = v;
      else delete next[key];
      return next;
    });
  const writes = !!t.uri || t.format !== undefined;
  const notify = notifyList(t);
  const firedBy = side.when ? (t.on_new ? `new readings of ${side.when}` : `${side.when} (while it is 1)`) : undefined;
  return (
    <Stack gap="sm">
      <Wired what="Writes" id={side.wired} />
      <Text size="sm" c="dimmed">
        Fires on {[firedBy, t.every && `schedule ${t.every}`].filter(Boolean).join(", and at each ") || (writes ? "nothing: download it below, or wire a condition, a live input or a schedule into its bottom dot to write it by itself" : "nothing yet: wire a condition, a live input or a schedule into its bottom dot")}
      </Text>
      {writes && (
        <>
          <Select
            size="xs"
            label="As"
            data={formats.map((f) => ({ value: f.format, label: FORMAT_WORDS[f.format] ?? f.format }))}
            value={format ?? null}
            error={bad("format") || undefined}
            onChange={(v) => field("format", v)}
            allowDeselect={false}
          />
          <CommitInput
            size="xs"
            label="To"
            value={t.uri ?? ""}
            placeholder={format === "modbus" ? "modbus://192.168.1.20:502" : "file:///path/ (a folder ends in /)"}
            error={bad("uri") || undefined}
            commit={(v) => field("uri", v)}
          />
          {options.map((o) => (
            <CommitInput
              key={o.name}
              size="xs"
              label={OPTION_WORDS[o.name]?.[0] ?? o.name}
              title={o.what}
              value={show(t.options?.[o.name])}
              placeholder={OPTION_WORDS[o.name]?.[1] ?? o.what}
              error={bad("options") || undefined}
              commit={(text) =>
                edit((t) => {
                  const opts = { ...t.options };
                  const value = read(text, undefined);
                  if (value === undefined) delete opts[o.name];
                  else opts[o.name] = value;
                  const next: Trigger = { ...t, options: opts };
                  if (!Object.keys(opts).length) delete next.options;
                  return next;
                })
              }
            />
          ))}
          {format && format !== "modbus" && side.wired && (
            <Button
              variant="light"
              leftSection={<IconDownload size={15} />}
              disabled={state.busy}
              onClick={() => void download(side.wired!, format, (t.options as Record<string, unknown>) ?? {})}
            >
              Download {side.wired}
              {state.scenario ? ` (${state.scenario})` : ""}
            </Button>
          )}
        </>
      )}
      {(notify.length > 0 || !writes) && (
        <NotifyList
          list={notify}
          set={(list) =>
            edit((t) => {
              const next: Trigger = { ...t, notify: list };
              if (!list.length) delete next.notify;
              return next;
            })
          }
        />
      )}
      {at?.[0] === i && i !== undefined && state.error && <EngineAlert error={state.error} />}
      {side.loose && (
        <Text size="xs" c="dimmed">
          Not saved yet.
        </Text>
      )}
      {(next || fired.length > 0) && (
        <Stack gap={2}>
          {next && (
            <Text size="xs" c="dimmed">
              Next: <Code>{utc(next)}</Code>
            </Text>
          )}
          {fired.map((f) =>
            f.path ? (
              <Text key={f.path} size="xs" c="teal">
                Wrote <Code>{f.path}</Code>
              </Text>
            ) : null,
          )}
          {fired.flatMap((f) =>
            (f.messages ?? []).map((m) => (
              <Text key={m.to} size="xs" c="teal" title={m.text}>
                Message for <Code>{m.to}</Code> (sent by <Code>agrotwin run</Code>)
              </Text>
            )),
          )}
        </Stack>
      )}
      {state.twinFile && i !== undefined && (
        <Button size="xs" variant="light" leftSection={<IconClockPlay size={14} />} disabled={state.busy} onClick={() => void tick()}>
          Save and tick now
        </Button>
      )}
    </Stack>
  );
}

/** The Debug tab: what every debug node said, newest first. */
export function DebugTab({ state }: { state: State }) {
  const debugs = (state.graph.debug as unknown[] | undefined)?.length ?? 0;
  return (
    <Stack gap="sm" p="md">
      <Group justify="space-between">
        <Text size="sm" c="dimmed">
          {debugs ? `${debugs} debug node${debugs === 1 ? "" : "s"}` : "No debug nodes"}
        </Text>
        <Group gap={4}>
          <Button size="compact-xs" variant="light" leftSection={<IconRefresh size={12} />} disabled={!debugs} onClick={() => void refreshDebug()}>
            Ask now
          </Button>
          <Button size="compact-xs" variant="subtle" color="gray" disabled={!state.debugLog.length} onClick={clearDebug}>
            Clear
          </Button>
        </Group>
      </Group>
      <DebugLog
        lines={state.debugLog}
        empty={debugs ? "Nothing yet: the debug nodes speak after a Run, an inject (▶) or a tick, or when asked." : "Add a Debug from the Outputs of the palette and wire a step into it: it shows what the step holds here."}
      />
    </Stack>
  );
}

/** What a side node does, for its ⓘ. */
function SideInfo({ side, state }: { side: Side; state: State }) {
  const spellings = state.doc?.schedule.spellings ?? [];
  switch (side.kind) {
    case "debug":
      return <InfoLine>Shows what the step wired into it holds, here and in the Debug tab. It speaks after a Run, an inject or a tick, or when asked.</InfoLine>;
    case "inject":
      return (
        <>
          <InfoLine>Sends a message to a live input as if the sensor had sent it: the JSON the sensor would send, a number, a mapping or a list of readings.</InfoLine>
          <InfoLine>It is kept with the readings of {side.wired ?? "its input"} next to the twin file; the debug nodes then say what changed.</InfoLine>
        </>
      );
    case "schedule":
      return (
        <>
          <InfoLine>Fires the outputs its dot is wired into, at the times it says.</InfoLine>
          {spellings.length > 0 && (
            <InfoLine>
              Also read:{" "}
              {spellings.slice(0, 6).map((s) => (
                <span key={s.from}>
                  <Code>{s.from}</Code>{" "}
                </span>
              ))}
            </InfoLine>
          )}
        </>
      );
    case "output":
      return (
        <>
          <InfoLine>Writes or sends the step wired into it when something fires it: a condition, a live input or a schedule wired into its bottom dot.</InfoLine>
          <InfoLine>It is saved when it has a layer, something that fires it and somewhere to write or send. Messages are sent by <Code>agrotwin run</Code>.</InfoLine>
        </>
      );
  }
}

const TITLES: Record<Side["kind"], string> = { debug: "Debug", inject: "Inject", schedule: "Schedule", output: "Output" };

/** The panel of side node `id`. */
export function SidePanel({ id, state }: { id: string; state: State }) {
  const side = sideNodes(state.graph, state.sideLoose).find((s) => s.id === id);
  if (!side) return null;
  const t = side.kind === "output" ? (side.index !== undefined ? state.graph.triggers?.[side.index] : state.sideLoose.find((l) => l.id === id)?.trigger) : undefined;
  const title = side.kind === "output" ? outputWord(t).replace(/^./, (c) => c.toUpperCase()) : TITLES[side.kind];
  return (
    <Stack gap="md" p="md">
      <CardHead id={id} title={title} info={<SideInfo side={side} state={state} />} />
      {side.kind === "debug" && <DebugPanel side={side} state={state} />}
      {side.kind === "inject" && <InjectPanel side={side} state={state} />}
      {side.kind === "schedule" && <SchedulePanel side={side} state={state} />}
      {side.kind === "output" && <OutputPanel side={side} state={state} />}
      {side.kind === "inject" && side.wired && !isLiveOp(state.graph.nodes.find((n) => n.id === side.wired)?.op) && (
        <Text size="xs" c="red">
          {side.wired} is not a live input.
        </Text>
      )}
    </Stack>
  );
}
