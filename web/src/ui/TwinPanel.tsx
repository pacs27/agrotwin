// The twin itself, shown when no node is selected: its scenarios (the layers each replaces) and its
// triggers (the outputs it writes by itself), with a tick of the saved twin. The engine reads and
// checks both on every change; what it wrote back canonical is shown next to what was typed.

import {
  Accordion,
  ActionIcon,
  Badge,
  Box,
  Button,
  Code,
  Group,
  Loader,
  Paper,
  Select,
  SimpleGrid,
  Stack,
  Text,
  TextInput,
  ThemeIcon,
  Tooltip,
  UnstyledButton,
} from "@mantine/core";
import { IconBolt, IconClockPlay, IconEye, IconEyeOff, IconPlus, IconTrash } from "@tabler/icons-react";
import { useState } from "react";
import type { Ticked } from "../api";
import { ranText } from "../editor";
import { addScenario, endpointAt, removeScenario, scenarioAt, setTrigger, showReplacement, toIr, triggerAt, type Trigger } from "../graph";
import { sectorColor } from "../explain";
import { read, show } from "../params";
import { change, fresh, select, showScenario, status, steps, tick, type State } from "../store";
import { CommitInput } from "./fields";
import { Routes } from "./Http";
import { EngineAlert, Prose } from "./Prose";

const WHEN = ["every", "on", "on_new"] as const;
type When = (typeof WHEN)[number];
const WHEN_WORDS: Record<When, string> = { every: "Every", on: "On", on_new: "On new data in" };

function whenOf(t: Trigger): When {
  return WHEN.find((k) => t[k] !== undefined) ?? "every";
}

function utc(t: string): string {
  return `${t.slice(0, 16).replace("T", " ")} UTC`;
}

function Heading({ title, hint, children }: { title: string; hint: React.ReactNode; children?: React.ReactNode }) {
  return (
    <Box>
      <Group justify="space-between" mb={4}>
        <Text size="xs" fw={700} tt="uppercase" c="dimmed" style={{ letterSpacing: "0.06em" }}>
          {title}
        </Text>
        {children}
      </Group>
      <Text size="xs" c="dimmed">
        {hint}
      </Text>
    </Box>
  );
}

function Scenarios({ state }: { state: State }) {
  const [name, setName] = useState("");
  const at = scenarioAt(state.error?.where);
  const g = state.graph;
  const addNow = () => {
    const done = addScenario(g, name.trim());
    if (typeof done === "string") return status(done, "bad");
    change(done);
    showScenario(name.trim());
    setName("");
  };
  return (
    <Stack gap="sm">
      <Heading
        title="Scenarios"
        hint="The same twin with some layers replaced by a number or by another layer. Only what reads a replaced layer is computed again."
      />
      {Object.entries(g.scenarios ?? {}).map(([s, rs]) => {
        const on = s === state.scenario;
        const swaps = Object.entries(rs);
        return (
          <Paper key={s} withBorder p="sm" className={on ? "scenario on" : "scenario"}>
            <Group justify="space-between" wrap="nowrap">
              <Text fw={600} size="sm" c={on ? "violet" : undefined}>
                {s}
              </Text>
              <Group gap={4}>
                <Tooltip label={on ? "Back to the base twin" : "Show this scenario"}>
                  <ActionIcon color={on ? "violet" : "gray"} variant={on ? "light" : "subtle"} onClick={() => showScenario(on ? undefined : s)}>
                    {on ? <IconEyeOff size={16} /> : <IconEye size={16} />}
                  </ActionIcon>
                </Tooltip>
                <Tooltip label="Delete the scenario">
                  <ActionIcon
                    onClick={() => {
                      if (on) showScenario(undefined);
                      change(removeScenario(g, s));
                    }}
                  >
                    <IconTrash size={16} />
                  </ActionIcon>
                </Tooltip>
              </Group>
            </Group>
            <Group gap={4} mt={6}>
              {swaps.length ? (
                swaps.map(([id, r]) => (
                  <Badge key={id} variant="light" color="violet" style={{ textTransform: "none" }}>
                    {id} = {showReplacement(r)}
                  </Badge>
                ))
              ) : (
                <Text size="xs" c="dimmed">
                  Nothing replaced yet: show it, select a layer and give it a value.
                </Text>
              )}
            </Group>
            {at?.[0] === s && state.error && (
              <Box mt="xs">
                <EngineAlert error={state.error} />
              </Box>
            )}
          </Paper>
        );
      })}
      <Group gap={6} wrap="nowrap">
        <TextInput
          size="xs"
          style={{ flex: 1 }}
          placeholder="New scenario, e.g. dry"
          value={name}
          onChange={(e) => setName(e.currentTarget.value)}
          onKeyDown={(e) => e.key === "Enter" && addNow()}
          spellCheck={false}
        />
        <Button size="xs" variant="light" leftSection={<IconPlus size={14} />} onClick={addNow} disabled={!name.trim()}>
          Add
        </Button>
      </Group>
    </Stack>
  );
}

function TriggerCard({ t, i, state }: { t: Trigger; i: number; state: State }) {
  const g = state.graph;
  const ids = g.nodes.map((n) => n.id);
  const at = triggerAt(state.error?.where);
  const bad = (field: string) => at?.[0] === i && at[1] === field;
  const when = whenOf(t);
  const canonical = state.canonical[i];
  const formats = state.doc?.formats ?? [];
  const format = canonical?.format ?? t.format?.toLowerCase();
  const options = formats.find((f) => f.format === format)?.options ?? [];
  const next = state.ticked?.next[i];
  const fired = state.ticked?.fired.filter((f) => f.trigger === i) ?? [];
  const set = (next: Trigger) => change(setTrigger(g, i, next));
  const field = (key: keyof Trigger, value: string | null) => {
    const next: Trigger = { ...t };
    const v = (value ?? "").trim();
    if (v) (next as Record<string, unknown>)[key] = v;
    else delete next[key];
    set(next);
  };
  const layers = ids.map((id) => ({ value: id, label: id }));

  return (
    <Paper withBorder p="sm" className={at?.[0] === i ? "trigger failed" : "trigger"}>
      <Stack gap={8}>
        <Group gap={6} wrap="nowrap" align="flex-start">
          <Select
            size="xs"
            w={132}
            allowDeselect={false}
            data={WHEN.map((k) => ({ value: k, label: WHEN_WORDS[k] }))}
            value={when}
            onChange={(v) => {
              const to = v as When;
              const next: Trigger = { ...t };
              delete next[when];
              next[to] = to === "every" ? "daily" : (t.layer ?? g.nodes[0]?.id ?? "");
              set(next);
            }}
          />
          <Box style={{ flex: 1, minWidth: 0 }}>
            {when === "every" ? (
              <CommitInput
                size="xs"
                value={t.every ?? ""}
                placeholder="daily, monday 07:00, 1h"
                error={bad("every") || undefined}
                commit={(v) => field("every", v)}
              />
            ) : (
              <Select size="xs" data={layers} value={t[when] ?? null} error={bad(when) || undefined} onChange={(v) => field(when, v)} searchable />
            )}
          </Box>
          <Tooltip label="Delete the trigger">
            <ActionIcon onClick={() => change(setTrigger(g, i, undefined))} mt={2}>
              <IconTrash size={16} />
            </ActionIcon>
          </Tooltip>
        </Group>
        {when === "every" && canonical?.every && canonical.every !== t.every && (
          <Text size="xs" c="dimmed" mt={-4}>
            read as <Code>{canonical.every}</Code>
          </Text>
        )}
        <SimpleGrid cols={2} spacing={6}>
          <Select
            size="xs"
            label="Write"
            data={layers}
            value={t.layer ?? null}
            placeholder={when === "on" ? "the condition" : "choose a layer"}
            error={bad("layer") || undefined}
            onChange={(v) => field("layer", v)}
            clearable={when === "on"}
            searchable
          />
          <Select
            size="xs"
            label="As"
            data={formats.map((f) => f.format)}
            value={format ?? null}
            error={bad("format") || undefined}
            onChange={(v) => field("format", v)}
            allowDeselect={false}
          />
        </SimpleGrid>
        <CommitInput
          size="xs"
          label="To"
          value={t.uri ?? ""}
          placeholder="file:///path/ (a folder ends in /)"
          error={bad("uri") || undefined}
          commit={(v) => field("uri", v)}
        />
        {options.map((o) => (
          <CommitInput
            key={o.name}
            size="xs"
            label={o.name}
            value={show(t.options?.[o.name])}
            placeholder={o.what}
            error={bad("options") || undefined}
            commit={(text) => {
              const opts = { ...t.options };
              const value = read(text, undefined);
              if (value === undefined) delete opts[o.name];
              else opts[o.name] = value;
              const next: Trigger = { ...t, options: opts };
              if (!Object.keys(opts).length) delete next.options;
              set(next);
            }}
          />
        ))}
        {at?.[0] === i && state.error && <EngineAlert error={state.error} />}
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
      </Stack>
    </Paper>
  );
}

function ran(t: Ticked): string {
  const all = Object.values(t.report).reduce((a, b) => ({ computed: a.computed + b.computed, cached: a.cached + b.cached }), {
    computed: 0,
    cached: 0,
  });
  return ranText(all) || "nothing computed";
}

function Triggers({ state }: { state: State }) {
  const g = state.graph;
  const triggers = g.triggers ?? [];
  const addOne = () => {
    const layer = g.nodes.at(-1)?.id;
    const fresh: Trigger = { every: "daily", layer, format: "geojson", uri: `file:///tmp/agrotwin/${layer ?? "out"}/` };
    change(setTrigger(g, triggers.length, fresh));
  };
  return (
    <Stack gap="sm">
      <Heading title="Triggers" hint={state.doc ? <Prose text={state.doc.schedule.summary} /> : "Outputs the twin writes by itself."} />
      {triggers.map((t, i) => (
        <TriggerCard key={i} t={t} i={i} state={state} />
      ))}
      <Group gap={6}>
        <Button size="xs" variant="light" leftSection={<IconPlus size={14} />} onClick={addOne}>
          Add trigger
        </Button>
        {state.twinFile && (
          <Button
            size="xs"
            leftSection={<IconClockPlay size={14} />}
            disabled={state.busy || !triggers.length}
            loading={state.busy}
            onClick={() => void tick()}
          >
            Save and tick now
          </Button>
        )}
      </Group>
      {!state.twinFile && (
        <Text size="xs" c="dimmed">
          Ticking writes what the twin file says: start the server with one (<Code>agrotwin serve field.twin.yaml</Code>).
        </Text>
      )}
      {state.ticked && (
        <Text size="xs" c="dimmed">
          <IconBolt size={12} style={{ verticalAlign: "-2px" }} /> Ticked at <Code>{utc(state.ticked.now)}</Code>:{" "}
          {state.ticked.fired.length ? `${state.ticked.fired.length} fired; ${ran(state.ticked)}` : "nothing was due"}.
        </Text>
      )}
    </Stack>
  );
}

/** Every step of the twin, inputs first, with what it gave: a click shows it on the map. */
function Steps({ state }: { state: State }) {
  const all = steps();
  const ids = toIr(state.graph).nodes.map((n) => n.id);
  if (!ids.length) return null;
  return (
    <Stack gap={6}>
      <Heading title="Steps" hint="From the data to the result. Click one to see it on the map." />
      {ids.map((id, i) => {
        const n = state.graph.nodes.find((m) => m.id === id)!;
        const op = state.ops.get(n.op);
        const step = all[id];
        const r = fresh(id);
        return (
          <UnstyledButton key={id} className="step-row" onClick={() => select(id)}>
            <Group gap="sm" wrap="nowrap">
              <Text size="xs" c="dimmed" w={14} ta="right">
                {i + 1}
              </Text>
              <Box className="step-thumb">
                {step?.kind === "image" && <img src={step.href} alt="" className={step.stale ? "stale" : undefined} />}
                {step?.kind === "computing" && <Loader size={12} />}
                {step?.kind === "shape" && <Box className="sector-dot" style={{ background: sectorColor(op?.sector) }} />}
              </Box>
              <Box style={{ flex: 1, minWidth: 0 }}>
                <Text size="sm" fw={600} truncate>
                  {id}
                </Text>
                <Text size="xs" c="dimmed" truncate>
                  {op?.title ?? n.op}
                  {r?.range ? ` · ${r.range}` : ""}
                  {step?.kind === "error" ? ` · ${step.text}` : ""}
                </Text>
              </Box>
            </Group>
          </UnstyledButton>
        );
      })}
    </Stack>
  );
}

export function TwinPanel({ state }: { state: State }) {
  const shown = state.error && (scenarioAt(state.error.where) || triggerAt(state.error.where));
  const route = endpointAt(state.error?.where);
  const loose = state.error && !state.failed && !shown && !endpointAt(state.error.where) ? state.error : undefined;
  const advanced = Object.keys(state.graph.scenarios ?? {}).length + (state.graph.triggers?.length ?? 0);
  return (
    <Stack gap="lg" p="md">
      <Box>
        <Text fw={700} size="lg">
          How it works
        </Text>
        <Stack gap={6} mt={8}>
          {HOW.map(([b, rest], i) => (
            <Group key={i} gap={8} wrap="nowrap" align="flex-start">
              <ThemeIcon size={20} radius="xl" variant="light">
                <Text size="xs" fw={700}>
                  {i + 1}
                </Text>
              </ThemeIcon>
              <Text size="sm" c="dimmed">
                <Text span fw={600} c="var(--mantine-color-text)">
                  {b}
                </Text>{" "}
                {rest}
              </Text>
            </Group>
          ))}
        </Stack>
      </Box>
      {loose && <EngineAlert error={loose} />}
      {state.error && state.failed && (
        <Text size="sm" c="red">
          The engine refused <b>{state.failed}</b>: click it to see how to fix it.
        </Text>
      )}
      <Steps state={state} />
      {route && state.error && (
        <Text size="sm" c="red">
          The engine refused a URL of <b>{state.graph.endpoints?.[route[0]]?.layer}</b>: click it below to see how to fix it.
        </Text>
      )}
      <Stack gap={6}>
        <Heading title="HTTP" hint="What the running twin takes (POST) and answers (GET), as URLs of yours." />
        <Routes state={state} />
      </Stack>
      <Accordion variant="contained" radius="md" defaultValue={advanced || shown ? "advanced" : null}>
        <Accordion.Item value="advanced">
          <Accordion.Control>
            <Text size="sm" fw={600}>
              Scenarios and automatic outputs
            </Text>
            <Text size="xs" c="dimmed">
              What if…, and files the twin writes by itself
            </Text>
          </Accordion.Control>
          <Accordion.Panel>
            <Stack gap="xl">
              <Scenarios state={state} />
              <Triggers state={state} />
            </Stack>
          </Accordion.Panel>
        </Accordion.Item>
      </Accordion>
    </Stack>
  );
}

const HOW: [string, string][] = [
  ["Each box is a step:", "data about your field, or something done with data."],
  ["Lines carry data", "from one box to the next. Click a box and pick “Add a next step” to add one already connected."],
  ["Run", "computes them all; each box then shows its result. Click a box to see it on the map."],
];
