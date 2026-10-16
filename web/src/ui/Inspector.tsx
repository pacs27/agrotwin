// The inspector, kept to what a step needs: its name, what it does in one line, the engine's error
// with its fix, a box per param `describe` lists (help in the ⓘ), compute, the result and a menu
// of next steps. What it reads, the op id and the inferred spec are under "Technical details".
// With nothing selected, the twin itself (`TwinPanel`).

import { Accordion, ActionIcon, Badge, Box, Button, Code, FileButton, Group, Image, Menu, Paper, Select, Stack, Switch, Table, Text, Tooltip } from "@mantine/core";
import {
  IconDownload,
  IconFileUpload,
  IconFolderOpen,
  IconInfoCircle,
  IconMapPin,
  IconPencil,
  IconPlus,
  IconPlayerPlayFilled,
  IconPlugConnected,
  IconSitemap,
  IconTrash,
  IconX,
} from "@tabler/icons-react";
import { useState } from "react";
import type { Geometry, NextStep, OpDoc, Param, Spec } from "../api";
import type { SceneEntry } from "../scene3d";
import { shapeWords } from "../shapes";
import { PALETTES, portColor, stopsOf } from "../colors";
import { shapeSlot, slots } from "../editor";
import { newest, sectorColor, specWords } from "../explain";
import { givesShapeOut, nextOps } from "../next";
import { GROUP, isCard, node, opKey, setSceneEntry, OUT_CARDS, outFits, paramAt, readReplacement, rename, scenarioAt, setNote, setParam, setReplacement, showReplacement, type IrNode } from "../graph";
import { multiline, placeholder, read, show, widgetOf } from "../params";
import { addClasses, addNext, downloadLayer, addSideAfter, answerAt, change, enterGroup, groupOutput, setGroupOutput, unwireSetting, drawField, fresh, loadField, paletteOf, remove, retitleGroup, run, select, setPalette, showDocs, showStep, SIDES, splitFlow, status, resetRunValue, viewed, type State } from "../store";
import { keyOf } from "../runs";
import { CommitArea, CommitInput, CommitProse } from "./fields";
import { ParamControl } from "./ParamControl";
import { DownloadButton } from "./DownloadButton";
import { useSuggested } from "./suggested";
import { CodeEditor, PythonView } from "./CodeEditor";
import { CardPanel, HttpIn, isLive, MAPPED } from "./Http";
import { EngineAlert, Prose } from "./Prose";
import { Info, InfoLine } from "./Info";
import { TwinPanel } from "./TwinPanel";
import { isSide } from "../sides";
import { SidePanel } from "./Sides";
import { choicesOf, isSetting, SETTINGS, settingText, takesSetting, wire, wiredFrom, wires } from "../settings";
import { ClassesPanel } from "./Classes";

function clip(text: string): string {
  return text.length > 40 ? `${text.slice(0, 39)}…` : text;
}

function Section({ title, children }: { title: string; children: React.ReactNode }) {
  return (
    <Box>
      <Text size="xs" fw={700} tt="uppercase" c="dimmed" mb={8} style={{ letterSpacing: "0.06em" }}>
        {title}
      </Text>
      {children}
    </Box>
  );
}

/** A param's name as people read it: `cloud_max` → `Cloud max`. */
export function humanize(name: string): string {
  const words = name.replace(/_/g, " ").trim();
  return words.charAt(0).toUpperCase() + words.slice(1);
}

/** What the node gave the last time it was computed, as on the map. */
function ResultCard({ id, state }: { id: string; state: State }) {
  const r = fresh(id);
  if (state.computing.has(id)) {
    return (
      <Paper withBorder p="sm" radius="md">
        <Text size="sm" c="dimmed">
          Computing…
        </Text>
      </Paper>
    );
  }
  if (!r) return null;
  if (r.why) {
    return (
      <Paper withBorder p="sm" radius="md">
        <Text size="sm" fw={600}>
          No map for this step
        </Text>
        <Text size="xs" c="dimmed">
          <Prose text={r.why} />
        </Text>
      </Paper>
    );
  }
  return (
    <Paper withBorder p={6} radius="md">
      {r.thumb && <Image src={r.thumb} h={120} fit="contain" radius="sm" className="pixelated result-image" />}
      <Group justify="space-between" px={4} pt={6}>
        <Text size="xs" c="dimmed">
          Result, on the map below
        </Text>
        <Group gap={4} wrap="nowrap">
          <Text size="xs" fw={600}>
            {r.range}
          </Text>
          <DownloadButton id={id} state={state} />
        </Group>
      </Group>
    </Paper>
  );
}

/** The steps that can come after this node, added already connected to it. */
function NextSteps({ n, state }: { n: IrNode; state: State }) {
  const doc = state.describe;
  const suggested = useSuggested(n.id, state.graph)
    .map((s) => ({ step: s, op: doc?.ops.find((o) => o.op === s.op) }))
    .filter((s): s is { step: NextStep; op: OpDoc } => !!s.op);
  if (!doc || !state.specs[n.id]) return null;
  const shape = givesShapeOut(state.ops.get(opKey(n)), state.specs[n.id]);
  const order = (o: OpDoc) => doc.sectors.findIndex((x) => x.key === o.sector);
  const ops = nextOps(newest(doc.ops), shape).sort((a, b) => order(a) - order(b));
  const outs = shape ? [] : [...OUTPUTS, ...OUT_CARDS.filter((c) => outFits(c.format, state.specs[n.id])).map((c) => ({ key: c.format, title: c.title, what: `Answers at a URL while the twin runs with ${c.what}.`, add: (id: string) => () => answerAt(id, c.format) }))];
  if (!ops.length && !outs.length) return null;
  const sectors = doc.sectors.filter((s) => ops.some((o) => o.sector === s.key));
  const pick = (s: { step: NextStep; op: OpDoc }) => (s.op.op === "core/reclassify@2" ? void addClasses(s.step.from) : addNext(s.step.from, s.op));
  const label = (o: OpDoc) => (o.family && !o.title.includes(o.family) ? `${o.title} · ${o.family}` : o.title);
  return (
    <Stack gap={6}>
      {suggested.length > 0 && (
        <Group gap={6}>
          {suggested.slice(0, 3).map((s) => (
            <Tooltip key={s.op.op} label={s.step.why} withArrow openDelay={300}>
              <Button size="compact-sm" variant="light" leftSection={<Box className="op-dot" style={{ background: sectorColor(s.op.sector) }} />} onClick={() => pick(s)}>
                {label(s.op)}
              </Button>
            </Tooltip>
          ))}
        </Group>
      )}
    <Menu position="bottom-start" width="target" shadow="md" withinPortal>
      <Menu.Target>
        <Button variant="default" fullWidth leftSection={<IconPlus size={15} />} justify="flex-start">
          {shape ? "Use this shape in a next step" : "Add a next step"}
        </Button>
      </Menu.Target>
      <Menu.Dropdown mah={420} style={{ overflowY: "auto" }}>
        {suggested.length > 0 && <Menu.Label>Suggested</Menu.Label>}
        {suggested.map((s) => (
          <Menu.Item key={`next:${s.op.op}`} leftSection={<Box className="op-dot" style={{ background: sectorColor(s.op.sector) }} />} onClick={() => pick(s)}>
            <Text size="sm">{label(s.op)}</Text>
            <Text size="xs" c="dimmed" lineClamp={1}>
              {s.step.from === n.id ? s.step.why : `Reads ${s.step.from}. ${s.step.why}`}
            </Text>
          </Menu.Item>
        ))}
        {sectors.map((s) => (
          <Box key={s.key}>
            <Menu.Label>{s.title}</Menu.Label>
            {ops
              .filter((o) => o.sector === s.key)
              .map((o) => (
                <Menu.Item
                  key={o.op}
                  leftSection={<Box className="op-dot" style={{ background: sectorColor(o.sector) }} />}
                  onClick={() => (o.op === "core/reclassify@2" ? void addClasses(n.id) : addNext(n.id, o))}
                >
                  <Text size="sm">{label(o)}</Text>
                  <Text size="xs" c="dimmed" lineClamp={1}>
                    {plain(o.help || o.summary)}
                  </Text>
                </Menu.Item>
              ))}
          </Box>
        ))}
        {outs.length > 0 && <Menu.Label>Outputs</Menu.Label>}
        {outs.map((o) => (
          <Menu.Item key={o.key} leftSection={<Box className="op-dot" style={{ background: o.key === "debug" ? "#5a9e4b" : "#b5813a" }} />} onClick={o.add(n.id)}>
            <Text size="sm">{o.title}</Text>
            <Text size="xs" c="dimmed" lineClamp={1}>
              {o.what}
            </Text>
          </Menu.Item>
        ))}
      </Menu.Dropdown>
    </Menu>
    </Stack>
  );
}

/** The outputs a step's result can go to, after the steps in the next-step menu. */
const OUTPUTS = [
  { key: "file", title: SIDES["side:file"].title, what: SIDES["side:file"].what, add: (id: string) => () => addSideAfter(id, "side:file") },
  { key: "debug", title: SIDES["side:debug"].title, what: SIDES["side:debug"].what, add: (id: string) => () => addSideAfter(id, "side:debug") },
  { key: "notify", title: SIDES["side:notify"].title, what: SIDES["side:notify"].what, add: (id: string) => () => addSideAfter(id, "side:notify") },
];

/** Help text without its `code` marks, for one-line hints. */
function plain(text: string): string {
  return text.replace(/`/g, "");
}

/** The inputs still waiting for a connection; connected ones are on the canvas already. */
function MissingInputs({ n, op }: { n: IrNode; op: OpDoc | undefined }) {
  const rows = slots(n, op)
    .map((name, i) => ({ name, i, from: n.inputs?.[i] }))
    .filter(({ name, from }) => !from && name !== "+");
  if (!rows.length) return null;
  return (
    <Paper withBorder p="xs" radius="md">
      <Text size="sm">
        Connect {rows.map((r) => (op?.inputs.max === null ? `${op.inputs.names[0]} ${r.i + 1}` : r.name)).join(" and ")} on
        the canvas.
      </Text>
    </Paper>
  );
}

function Inputs({ n, op, specs }: { n: IrNode; op: OpDoc | undefined; specs: Record<string, Spec> }) {
  const rows = slots(n, op)
    .map((name, i) => ({ name, i, from: n.inputs?.[i] }))
    .filter(({ name, from }) => from || name !== "+");
  if (!rows.length) return null;
  return (
    <Section title="Reads">
      <Stack gap={6}>
        {rows.map(({ name, i, from }) => (
          <Group key={i} gap={8} wrap="nowrap" className="input-row">
            <span
              className={`port-dot${shapeSlot(op, i) ? " square" : ""}`}
              style={{ background: from ? portColor(specs[from]) : "transparent" }}
            />
            <Text size="sm" c="dimmed">
              {op?.inputs.max === null ? `${op.inputs.names[0]} ${i + 1}` : name}
            </Text>
            {from ? (
              <Badge variant="default" ml="auto" style={{ cursor: "pointer", textTransform: "none" }} onClick={() => select(from)}>
                {from}
              </Badge>
            ) : (
              <Text size="xs" c="dimmed" fs="italic" ml="auto">
                not connected
              </Text>
            )}
          </Group>
        ))}
      </Stack>
    </Section>
  );
}

/** The geometry a param holds, in words (`a polygon of 4 corners`), or nothing. */
function geometryWords(value: unknown): string | undefined {
  const v = value as { type?: string; geometry?: Geometry; coordinates?: unknown } | undefined;
  const g = v?.type === "Feature" ? v.geometry : (v as Geometry | undefined);
  const types = ["Polygon", "MultiPolygon", "LineString", "MultiLineString", "Point", "MultiPoint"];
  if (!g || !types.includes(g.type) || !Array.isArray(g.coordinates)) return undefined;
  try {
    return shapeWords(g);
  } catch {
    return undefined;
  }
}

function ParamField({ n, p: given, op, bad, state }: { n: IrNode; p: Param; op: OpDoc | undefined; bad: boolean; state: State }) {
  const value = n.params?.[given.name];
  // A choice setting takes the words of the params it is wired into.
  const words = isSetting(n.op) && SETTINGS[n.op] === "choice" && given.name === "value" ? choicesOf(state.graph, state.ops, n.id) : [];
  const p: Param = words.length ? { ...given, schema: { type: "string", enum: words.map((w) => w.value) } } : given;
  const from = wiredFrom(value);
  const settings = !isSetting(n.op) ? state.graph.nodes.filter((m) => takesSetting(p, SETTINGS[m.op])) : [];
  const known = !op || op.params.some((q) => q.name === p.name);
  const commit = (text: string) => change(setParam(state.graph, n.id, p.name, read(text, p)));
  const shape = p.name === "boundary" || p.name === "geometry";
  const date = p.schema?.format === "date-time" || p.schema?.format === "date";
  const [raw, setRaw] = useState(false);
  const label = (
    <Group gap={6} wrap="nowrap" component="span">
      <span>{humanize(p.name)}</span>
      {state.run && keyOf(state.graph, state.runSet, n.id, p.name) && (
        <Tooltip label={`${keyOf(state.graph, state.runSet, n.id, p.name)! in state.runSet ? `The run ${state.run} has its own ${humanize(p.name).toLowerCase()} (click: back to the twin's)` : `The run ${state.run} still takes the twin's ${humanize(p.name).toLowerCase()}`}: a change here is the run's, the twin keeps its own`}>
          <Badge
            size="xs"
            variant="light"
            color="grape"
            style={{ cursor: keyOf(state.graph, state.runSet, n.id, p.name)! in state.runSet ? "pointer" : undefined }}
            onClick={() => resetRunValue(keyOf(state.graph, state.runSet, n.id, p.name)!)}
            rightSection={keyOf(state.graph, state.runSet, n.id, p.name)! in state.runSet ? "×" : undefined}
          >
            {keyOf(state.graph, state.runSet, n.id, p.name)! in state.runSet ? `run ${state.run}` : `run ${state.run} · twin's`}
          </Badge>
        </Tooltip>
      )}
      {p.required && value === undefined && (
        <Badge size="xs" variant="light" color="orange">
          needed
        </Badge>
      )}
      {!known && (
        <Badge size="xs" variant="light" color="red">
          not a setting of this step
        </Badge>
      )}
      {p.summary || p.spellings?.length ? (
        <Tooltip
          multiline
          maw={300}
          label={
            <>
              {p.summary && <Prose text={p.summary} />}
              {p.spellings?.length ? (
                <Text size="xs" mt={p.summary ? 6 : 0} opacity={0.8}>
                  Also written as:{" "}
                  {p.spellings.slice(0, 4).map((s, i) => (
                    <span key={i}>
                      {i > 0 && ", "}
                      {clip(show(s.from))} → {clip(show(s.to))}
                    </span>
                  ))}
                </Text>
              ) : null}
            </>
          }
        >
          <IconInfoCircle size={13} opacity={0.5} />
        </Tooltip>
      ) : null}
      {settings.length > 0 && !from && (
        <Menu position="bottom-start" withinPortal>
          <Menu.Target>
            <Tooltip label="Take the value from a setting">
              <ActionIcon size="xs" variant="subtle" color="grape" aria-label="Wire from a setting">
                <IconPlugConnected size={13} />
              </ActionIcon>
            </Tooltip>
          </Menu.Target>
          <Menu.Dropdown>
            <Menu.Label>Wire from a setting</Menu.Label>
            {settings.map((m) => (
              <Menu.Item key={m.id} onClick={() => change(wire(state.graph, n.id, p.name, m.id))}>
                {m.id} · {settingText(m.params?.value)}
              </Menu.Item>
            ))}
          </Menu.Dropdown>
        </Menu>
      )}
    </Group>
  );
  if (from) {
    const setting = node(state.graph, from);
    return (
      <Box>
        <Text size="sm" fw={500} mb={4}>
          {label}
        </Text>
        <Paper withBorder p="xs" radius="md" className={bad ? "field-bad" : "field-wired"}>
          <Group justify="space-between" wrap="nowrap" gap={6}>
            <Text size="sm">
              From <b>{from}</b>
              {setting ? `: ${settingText(setting.params?.value)}` : " (not in the twin)"}
            </Text>
            <Group gap={4} wrap="nowrap">
              {setting && (
                <Button size="compact-xs" variant="subtle" onClick={() => select(from)}>
                  Open
                </Button>
              )}
              <Button size="compact-xs" variant="light" color="gray" onClick={() => unwireSetting(n.id, p.name)}>
                Write in box
              </Button>
            </Group>
          </Group>
        </Paper>
      </Box>
    );
  }
  const common = {
    label,
    placeholder: placeholder(p),
    error: bad || undefined,
    value: show(value),
    commit,
    inputWrapperOrder: ["label", "input", "description", "error"] as ("label" | "input" | "description" | "error")[],
  };
  if (shape) {
    const words = geometryWords(value);
    return (
      <Box>
        <Text size="sm" fw={500} mb={4}>
          {label}
        </Text>
        <Paper withBorder p="xs" radius="md" className={bad ? "field-bad" : undefined}>
          <Text size="sm" c={words ? undefined : "dimmed"}>
            {words ? `${words[0].toUpperCase()}${words.slice(1)}, on the map.` : "Not drawn yet."}
          </Text>
          <Group gap={6} mt={8}>
            <Button size="compact-xs" variant="light" leftSection={<IconPencil size={13} />} onClick={() => void drawField(n.id, p.name)}>
              {words ? "Redraw" : "Draw on map"}
            </Button>
            <FileButton onChange={(f) => f && void loadField(n.id, p.name, f)} accept=".geojson,.json,application/geo+json,application/json">
              {(props) => (
                <Button {...props} size="compact-xs" variant="default" leftSection={<IconFileUpload size={13} />}>
                  Load a file
                </Button>
              )}
            </FileButton>
            <Button size="compact-xs" variant="subtle" color="gray" onClick={() => setRaw(!raw)}>
              {raw ? "Hide GeoJSON" : "GeoJSON"}
            </Button>
          </Group>
        </Paper>
        {raw && <CommitArea {...common} label={undefined} description={undefined} mt={6} minRows={3} />}
      </Box>
    );
  }
  if (date) {
    return <CommitInput {...common} type="date" value={show(value).slice(0, 10)} />;
  }
  if (p.schema?.contentMediaType === "text/x-python") {
    const inputs = (n.inputs ?? []).filter(Boolean).map((id) => ({ id, shape: state.specs[id]?.kind === "shape" }));
    return (
      <CodeEditor
        label={label}
        error={bad}
        message={bad && state.error ? <EngineAlert error={state.error} /> : undefined}
        inputs={inputs}
        value={typeof value === "string" ? value : ""}
        commit={(text) => change(setParam(state.graph, n.id, p.name, text))}
      />
    );
  }
  const widget = widgetOf(p);
  if (widget.kind !== "text") {
    return (
      <ParamControl
        p={p}
        widget={widget}
        value={value}
        label={label}
        error={common.error}
        variables={state.describe?.variables ?? []}
        units={state.describe?.units?.choices}
        fromUnits={widget.kind === "units" && widget.from ? state.specs[n.inputs?.[op?.inputs.names.indexOf(widget.from) ?? -1] ?? ""]?.units : undefined}
        commit={(v) => change(setParam(state.graph, n.id, p.name, v))}
      />
    );
  }
  return multiline(p, value) ? <CommitArea {...common} /> : <CommitInput {...common} />;
}

/** The params a setting is wired into, each a link to its node. */
function SettingUses({ id, state }: { id: string; state: State }) {
  const used = wires(state.graph).filter((w) => w.from === id);
  return (
    <Paper withBorder p="xs" radius="md">
      <Text size="sm" fw={500} mb={4}>
        Wired into
      </Text>
      {used.length ? (
        <Group gap={6}>
          {used.map((w) => (
            <Button key={`${w.to}.${w.param}`} size="compact-xs" variant="light" color="grape" onClick={() => select(w.to)}>
              {w.to}.{w.param}
            </Button>
          ))}
        </Group>
      ) : (
        <Text size="sm" c="dimmed">
          Nothing yet. Drag from its diamond onto a node, or use the plug next to a param, to wire the value in.
        </Text>
      )}
    </Paper>
  );
}

/** A palette as a strip of its colours. */
function Swatch({ name }: { name: string }) {
  return <Box className="palette-swatch" style={{ background: `linear-gradient(90deg,${stopsOf(name).join(",")})` }} />;
}

/** The colours the node's map is drawn with; only how it looks, so the engine never sees it. */
function PaletteField({ id }: { id: string }) {
  const value = paletteOf(id);
  return (
    <Select
      label="Colours"
      data={Object.entries(PALETTES).map(([key, p]) => ({ value: key, label: p.title }))}
      value={value}
      allowDeselect={false}
      leftSection={<Swatch name={value} />}
      leftSectionWidth={64}
      renderOption={({ option }) => (
        <Group gap={10} wrap="nowrap">
          <Swatch name={option.value} />
          <Text size="sm">{option.label}</Text>
        </Group>
      )}
      onChange={(p) => p && setPalette(id, p)}
    />
  );
}

/** What a node can stand as in 3D, by what its features are (the engine checks it again). */
function sceneChoices(spec: Spec | undefined): { value: SceneEntry["as"]; label: string }[] {
  if (!spec || spec.kind === "reduce" || spec.kind === "setting") return [];
  const type = (spec.shape as Geometry | undefined)?.type ?? "";
  if (spec.kind === "shape") {
    if (type.endsWith("Point")) return [{ value: "tree", label: "Trees" }, { value: "dripper", label: "Drippers" }, { value: "pump", label: "Pumps" }];
    if (type.endsWith("LineString")) return [{ value: "tube", label: "Pipes" }];
    const laid = (spec.shape as { machine?: unknown } | undefined)?.machine ? [{ value: "machine" as const, label: "The machine (moving)" }] : [];
    return [
      ...laid,
      { value: "block", label: "Buildings (standing)" },
      { value: "water", label: "Water (a pond, a tank)" },
      { value: "pivot", label: "Centre pivots (turning)" },
      { value: "tube", label: "Pipes along its edges" },
    ];
  }
  return [
    { value: "tree", label: "Trees (one per point or pixel)" },
    { value: "dripper", label: "Drippers (one per point or pixel)" },
  ];
}

/** How the node stands on the ground in the map's 3D, and the layer its things are coloured by. */
function SceneField({ id, state }: { id: string; state: State }) {
  const choices = sceneChoices(state.specs[id]);
  if (!choices.length) return null;
  const entry = state.graph.scene?.find((e) => e.node === id);
  const layers = Object.entries(state.specs)
    // `<node>~crs<j>`: a reprojection the engine put in, not a node of the twin.
    .filter(([k, s]) => k !== id && !k.includes("~") && s.kind !== "shape" && s.kind !== "reduce" && s.kind !== "setting")
    .map(([k]) => k);
  return (
    <Group gap="xs" grow align="flex-end">
      <Select
        label="In 3D"
        placeholder="Not in 3D"
        data={choices}
        value={entry?.as ?? null}
        clearable
        onChange={(v) => {
          change(setSceneEntry(state.graph, id, v ? { ...(entry ?? {}), node: id, as: v as SceneEntry["as"] } : undefined));
          if (v && !state.relief) status("Switch the map to 3D (top left) to see it standing on the ground.", "ok");
        }}
      />
      {entry && (
        <Select
          label="Coloured by"
          placeholder="its own values"
          data={layers}
          value={entry.colour ?? null}
          clearable
          searchable
          onChange={(v) => {
            const { colour: _, ...rest } = entry;
            change(setSceneEntry(state.graph, id, v ? { ...rest, colour: v } : rest));
          }}
        />
      )}
    </Group>
  );
}

/** Params that say where the grid sits; the engine picks them from the field. */
const PLACEMENT = new Set(["crs", "bbox", "resolution"]);

/** The params shown first: what the step needs, what is set, and what the engine refused. */
function splitParams(params: Param[], n: IrNode, op: OpDoc | undefined, bad: string | undefined): [Param[], Param[]] {
  // A field connected as a shape stands for `boundary`.
  const fed = op?.inputs.shapes?.some((name) => {
    const i = op.inputs.names.indexOf(name);
    return i >= 0 && n.inputs?.[i];
  });
  const shown = params.filter((p) => !(fed && p.name === "boundary" && n.params?.boundary === undefined));
  // With no shape connected, the one drawn by hand (`boundary`) is what the step needs.
  const own = (p: Param) => p.name === "geometry" || (p.name === "boundary" && !fed && !!op?.inputs.shapes?.length);
  const first = (p: Param) => p.required || p.name === bad || n.params?.[p.name] !== undefined || own(p);
  // Where the grid sits is chosen for you; it folds away unless set. A few other optional settings
  // stay in sight (Smooth's radius); only a long list folds away.
  const rest = shown.filter((p) => !first(p) && !PLACEMENT.has(p.name));
  const folded = shown.filter((p) => !first(p) && (PLACEMENT.has(p.name) || rest.length > 3));
  return [shown.filter((p) => !folded.includes(p)), folded];
}

function SpecTable({ spec }: { spec: Spec | undefined }) {
  if (!spec) {
    return (
      <Text size="sm" c="dimmed">
        No spec: the engine refused this node or one it reads.
      </Text>
    );
  }
  return (
    <Table withRowBorders fz="xs" verticalSpacing={4} horizontalSpacing={6}>
      <Table.Tbody>
        {Object.entries(spec).map(([k, v]) => (
          <Table.Tr key={k}>
            <Table.Th w={84} c="dimmed" fw={500}>
              {k}
            </Table.Th>
            <Table.Td ff="monospace" style={{ wordBreak: "break-all" }}>
              {clip(show(v)).length < 200 ? show(v) : `${show(v).slice(0, 200)}…`}
            </Table.Td>
          </Table.Tr>
        ))}
      </Table.Tbody>
    </Table>
  );
}

/**
 * Inside an open group: whether this step is one of the group's results. A group of one result is
 * read by its name; of several, each as `<group>.<step>`, a port each on its box.
 */
function GroupOutputSwitch({ id, state }: { id: string; state: State }) {
  const out = groupOutput(id);
  if (!out.inGroup) return null;
  const group = state.inside.at(-1)?.id ?? "";
  const sw = (
    <Switch
      mt={10}
      size="sm"
      checked={out.on}
      disabled={!!out.fixed}
      onChange={(e) => setGroupOutput(id, e.currentTarget.checked)}
      label="Group output"
      description={out.on ? `Outside, read it as ${group}.${id} (or ${group} when it is the only one).` : "Give this step's result outside the group too."}
    />
  );
  return out.fixed ? (
    <Tooltip label={out.fixed} multiline maw={260}>
      <div>{sw}</div>
    </Tooltip>
  ) : (
    sw
  );
}

function NodePanel({ n, state }: { n: IrNode; state: State }) {
  const op = state.ops.get(opKey(n));
  const spec = state.specs[n.id];
  const mine = state.error && state.failed === n.id ? state.error : undefined;
  const bad = mine ? paramAt(mine.where) : undefined;
  const params: Param[] = [...(op?.params ?? [])];
  for (const name of Object.keys(n.params ?? {})) if (!params.some((p) => p.name === name)) params.push({ name });
  // HTTP readings shows its route and its message itself.
  const live = isLive(n.op);
  // Classes and rates edits its table and units itself.
  const classes = n.op === "core/reclassify@2";
  const shown = live ? params.filter((p) => !MAPPED.has(p.name)) : classes ? params.filter((p) => p.name !== "table" && p.name !== "units") : params;
  const [main, more] = splitParams(shown, n, op, bad);
  const name = state.scenario;
  const swapError = scenarioAt(state.error?.where);
  const swapMine = name && swapError?.[0] === name && swapError[1] === n.id ? state.error : undefined;
  const isShape = spec?.kind === "shape";
  const gives = specWords(spec);

  const subtitle = [op?.title ?? n.op, gives && gives !== "no units" && !isShape ? gives : undefined].filter(Boolean).join(" · ");

  return (
    <Stack gap="md" p="md">
      <Box>
        <Group justify="space-between" wrap="nowrap" gap={6}>
          <CommitInput
            variant="unstyled"
            size="lg"
            className="node-id"
            aria-label="Node id"
            flex={1}
            value={n.id}
            commit={(to) => {
              const done = rename(state.graph, n.id, to.trim());
              if (typeof done === "string") status(done, "bad");
              else change(done, to.trim());
            }}
          />
          {op && (
            <Tooltip
              multiline
              maw={280}
              label={
                <>
                  <Prose text={op.help || op.summary} />
                  <Text size="xs" mt={6} opacity={0.8}>
                    Click for its documentation
                  </Text>
                </>
              }
            >
              <ActionIcon variant="subtle" color="gray" onClick={showDocs} aria-label="Documentation">
                <IconInfoCircle size={16} />
              </ActionIcon>
            </Tooltip>
          )}
          <Tooltip label="Delete (⌫)">
            <ActionIcon variant="subtle" color="gray" onClick={() => remove(n.id)} aria-label="Delete">
              <IconTrash size={16} />
            </ActionIcon>
          </Tooltip>
          <Tooltip label="Close (Esc)">
            <ActionIcon variant="subtle" color="gray" onClick={() => select(undefined)} aria-label="Close">
              <IconX size={16} />
            </ActionIcon>
          </Tooltip>
        </Group>
        <Group gap={8} wrap="nowrap">
          <Box className="sector-dot" style={{ background: sectorColor(op?.sector) }} />
          {n.op === GROUP ? (
            // A group's name is its own: typed here, it is the title on its box.
            <Tooltip label="The group's name: type to rename it (Enter)" openDelay={400}>
              <CommitInput
                variant="unstyled"
                size="xs"
                className="group-name"
                aria-label="Group name"
                placeholder={op?.title ?? "Name this group"}
                flex={1}
                leftSection={<IconPencil size={12} />}
                leftSectionWidth={18}
                value={(n.steps?.title as string | undefined) ?? ""}
                commit={(to) => retitleGroup(n.id, to)}
              />
            </Tooltip>
          ) : (
            <Text size="xs" c="dimmed">
              {subtitle}
            </Text>
          )}
        </Group>
        <GroupOutputSwitch id={n.id} state={state} />
        {!op && (
          <Text size="sm" c="dimmed" mt={8}>
            Not an op this engine knows (see the error).
          </Text>
        )}
      </Box>

      <CommitProse
        className="inspector-note"
        aria-label="Note"
        placeholder="Add a note: what this node is for, where its data come from…"
        variant="filled"
        size="xs"
        value={n.note ?? ""}
        commit={(text) => change(setNote(state.graph, n.id, text))}
      />

      {mine && <EngineAlert error={mine} />}

      <MissingInputs n={n} op={op} />

      {live && <HttpIn n={n} state={state} bad={bad} />}

      {(main.length + more.length > 0 || (spec && !isShape)) && (
        <Stack gap="sm">
          {classes && <ClassesPanel n={n} state={state} />}
          {main.map((p) => (
            <ParamField key={`${n.id}:${p.name}`} n={n} p={p} op={op} bad={p.name === bad} state={state} />
          ))}
          {more.length > 0 && (
            <Accordion variant="default" className="more">
              <Accordion.Item value="more">
                <Accordion.Control>
                  <Text size="sm" c="dimmed">
                    More settings ({more.length})
                  </Text>
                </Accordion.Control>
                <Accordion.Panel>
                  <Stack gap="sm">
                    {more.map((p) => (
                      <ParamField key={`${n.id}:${p.name}`} n={n} p={p} op={op} bad={false} state={state} />
                    ))}
                  </Stack>
                </Accordion.Panel>
              </Accordion.Item>
            </Accordion>
          )}
          {spec && !isShape && <PaletteField id={n.id} />}
        </Stack>
      )}

      {name && (
        <Paper className="swap" p="sm" radius="md">
          <CommitInput
            label={
              <>
                In scenario <b className="swap-name">{name}</b>, replace with
              </>
            }
            placeholder={`a number${spec?.units && spec.units !== "1" ? ` in ${spec.units}` : ""}, or another layer's id`}
            value={showReplacement(state.graph.scenarios?.[name]?.[n.id])}
            error={!!swapMine || undefined}
            commit={(t) => change(setReplacement(state.graph, name, n.id, readReplacement(t)))}
          />
          {swapMine && (
            <Box mt="xs">
              <EngineAlert error={swapMine} />
            </Box>
          )}
        </Paper>
      )}

      {isSetting(n.op) ? (
        <SettingUses id={n.id} state={state} />
      ) : (
      <>
      <Button
        fullWidth
        variant={fresh(n.id) && !isShape ? "light" : "filled"}
        leftSection={isShape ? <IconMapPin size={16} /> : <IconPlayerPlayFilled size={14} />}
        loading={state.busy}
        onClick={() => void run(n.id)}
      >
        {isShape ? "Show on map" : fresh(n.id) ? `Compute again${name ? ` (${name})` : ""}` : `Compute this step${name ? ` (${name})` : ""}`}
      </Button>

      <ResultCard id={n.id} state={state} />
      {isShape && state.specs[n.id]?.shape && (
        <Button fullWidth variant="default" leftSection={<IconDownload size={16} />} onClick={() => void downloadLayer(n.id)}>
          Download as GeoJSON
        </Button>
      )}
      <SceneField id={n.id} state={state} />
      </>
      )}

      {n.op === GROUP && (
        <Tooltip label="See the nodes inside this group, run and change them; Back (Esc) closes it again" withArrow>
          <Button leftSection={<IconFolderOpen size={16} />} disabled={state.busy} onClick={() => void enterGroup(n.id)}>
            Open group
          </Button>
        </Tooltip>
      )}

      {op?.steps && (
        <Tooltip label={n.op === GROUP ? "Put this group's nodes back in the twin, without the group" : "Put this flow's steps in the twin as nodes, to see and change each one"} withArrow>
          <Button variant="light" leftSection={<IconSitemap size={16} />} disabled={state.busy} onClick={() => void splitFlow(n.id)}>
            Split into steps
          </Button>
        </Tooltip>
      )}

      {op?.steps && <FlowSteps n={n} steps={op.steps} state={state} />}

      {op?.function && <FunctionCode fn={op.function} />}

      <NextSteps n={n} state={state} />

      <Accordion variant="default" className="more">
        <Accordion.Item value="tech">
          <Accordion.Control>
            <Text size="sm" c="dimmed">
              Technical details
            </Text>
          </Accordion.Control>
          <Accordion.Panel>
            <Stack gap="sm">
              <Group gap={6}>
                <Code>{n.op}</Code>
                {op && (
                  <Text size="xs" c="dimmed">
                    {op.origin} · {op.kinds.join(", ")}
                  </Text>
                )}
              </Group>
              {op && (
                <Text size="sm">
                  <Prose text={op.summary} />
                </Text>
              )}
              <Inputs n={n} op={op} specs={state.specs} />
              <Text size="xs" fw={700} tt="uppercase" c="dimmed">
                Spec, from the engine
              </Text>
              <SpecTable spec={spec} />
            </Stack>
          </Accordion.Panel>
        </Accordion.Item>
      </Accordion>
    </Stack>
  );
}

/** A function's code, read only: it lives in a file on this computer, never in the twin. */
function FunctionCode({ fn }: { fn: NonNullable<OpDoc["function"]> }) {
  return (
    <Accordion variant="default" className="more">
      <Accordion.Item value="code">
        <Accordion.Control>
          <Text size="sm" c="dimmed">
            Code of this function
          </Text>
        </Accordion.Control>
        <Accordion.Panel>
          <Stack gap={6}>
            <Group justify="space-between" wrap="nowrap">
              <Code style={{ minWidth: 0, overflow: "hidden", textOverflow: "ellipsis", whiteSpace: "nowrap" }}>{fn.file}</Code>
              <Info label="About this code">
                <InfoLine>Your own Python, in this file. Edit it in your editor; the twin only names it, so sharing the twin never shares or runs this code.</InfoLine>
                <InfoLine>
                  SHA-256 <Code>{fn.sha256.slice(0, 16)}</Code>
                </InfoLine>
              </Info>
            </Group>
            <PythonView code={fn.code} />
          </Stack>
        </Accordion.Panel>
      </Accordion.Item>
    </Accordion>
  );
}

/** The steps inside a flow node, each one drawn on the map when clicked. */
function FlowSteps({ n, steps, state }: { n: IrNode; steps: NonNullable<OpDoc["steps"]>; state: State }) {
  const [open, setOpen] = useState<string>();
  const idOf = (s: (typeof steps)[number]) => (s.result ? n.id : `${n.id}__${s.id}`);
  return (
    <Accordion variant="default" className="more">
      <Accordion.Item value="inside">
        <Accordion.Control>
          <Text size="sm" c="dimmed">
            Inside this {n.op === GROUP ? "group" : "flow"} ({steps.length} steps)
          </Text>
        </Accordion.Control>
        <Accordion.Panel>
          <Stack gap={6}>
            {steps.map((s) => {
              const id = idOf(s);
              const isShape = state.specs[id]?.kind === "shape";
              return (
                <Group key={s.id} justify="space-between" wrap="nowrap" className="flow-step">
                  <Box miw={0}>
                    <Text size="sm" truncate>
                      {s.id}
                    </Text>
                    <Text size="xs" c="dimmed" truncate>
                      {s.title}
                      {s.result ? " · the result" : ""}
                    </Text>
                  </Box>
                  {!isShape && (
                    <Button
                      size="compact-xs"
                      variant={open === id ? "filled" : "light"}
                      loading={state.computing.has(id)}
                      disabled={state.busy && !state.computing.has(id)}
                      onClick={() => {
                        setOpen(id);
                        void showStep(id);
                      }}
                    >
                      Show
                    </Button>
                  )}
                </Group>
              );
            })}
            {open && <ResultCard id={open} state={state} />}
          </Stack>
        </Accordion.Panel>
      </Accordion.Item>
    </Accordion>
  );
}

export function Inspector({ state }: { state: State }) {
  if (isSide(state.selected)) return <SidePanel key={state.selected} id={state.selected!} state={state} />;
  if (isCard(state.selected)) return <CardPanel key={state.selected} id={state.selected} state={state} />;
  // With a run on show, its values are what the node holds.
  const n = state.selected ? node(viewed(), state.selected) : undefined;
  return n ? <NodePanel key={n.id} n={n} state={state} /> : <TwinPanel state={state} />;
}
