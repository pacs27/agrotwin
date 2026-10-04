// The inspector: the selected node's name, what it does in plain words, its inputs, a box per param
// `describe` lists and the engine's error with its fix; the op id and the spec the engine inferred
// are under "Technical details". With nothing selected, the twin itself (`TwinPanel`).

import {
  Accordion,
  ActionIcon,
  Badge,
  Box,
  Button,
  Code,
  FileButton,
  Group,
  Paper,
  Stack,
  Table,
  Text,
  Tooltip,
} from "@mantine/core";
import {
  IconFileUpload,
  IconMapPin,
  IconPencil,
  IconPlayerPlayFilled,
  IconTrash,
  IconX,
} from "@tabler/icons-react";
import type { OpDoc, Param, Spec } from "../api";
import { portColor } from "../colors";
import { ranText, shapeSlot, slots } from "../editor";
import { sectorColor, specWords } from "../explain";
import { node, paramAt, readReplacement, rename, scenarioAt, setParam, setReplacement, showReplacement, type IrNode } from "../graph";
import { multiline, placeholder, read, show } from "../params";
import { change, drawField, loadField, remove, run, select, status, type State } from "../store";
import { CommitArea, CommitInput } from "./fields";
import { EngineAlert, Prose } from "./Prose";
import { TwinPanel } from "./TwinPanel";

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

function Inputs({ n, op, specs }: { n: IrNode; op: OpDoc | undefined; specs: Record<string, Spec> }) {
  const rows = slots(n, op)
    .map((name, i) => ({ name, i, from: n.inputs?.[i] }))
    .filter(({ name, from }) => from || name !== "+");
  if (!rows.length) return null;
  return (
    <Section title="Inputs">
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

function ParamField({ n, p, op, bad, state }: { n: IrNode; p: Param; op: OpDoc | undefined; bad: boolean; state: State }) {
  const value = n.params?.[p.name];
  const known = !op || op.params.some((q) => q.name === p.name);
  const commit = (text: string) => change(setParam(state.graph, n.id, p.name, read(text, p)));
  const shape = p.name === "boundary" || p.name === "geometry";
  const label = (
    <Group gap={6} wrap="nowrap" component="span">
      <span>{p.name}</span>
      {p.required && (
        <Badge size="xs" variant="light" color="gray">
          required
        </Badge>
      )}
      {!known && (
        <Badge size="xs" variant="light" color="red">
          not a param of this op
        </Badge>
      )}
    </Group>
  );
  const description = (
    <>
      {p.summary && <Prose text={p.summary} />}
      {p.spellings?.length ? (
        <Text span size="xs" c="dimmed" display="block" mt={2}>
          also read:{" "}
          {p.spellings.slice(0, 3).map((s, i) => (
            <span key={i}>
              {i > 0 && ", "}
              <Code>{clip(show(s.from))}</Code> → <Code>{clip(show(s.to))}</Code>
            </span>
          ))}
        </Text>
      ) : null}
    </>
  );
  const common = {
    label,
    description,
    placeholder: placeholder(p),
    error: bad || undefined,
    value: show(value),
    commit,
    inputWrapperOrder: ["label", "input", "description", "error"] as ("label" | "input" | "description" | "error")[],
  };
  return (
    <Box>
      {multiline(p, value) || shape ? <CommitArea {...common} minRows={shape ? 2 : 3} /> : <CommitInput {...common} />}
      {shape && (
        <Group gap={6} mt={6}>
          <Button size="compact-xs" variant="light" leftSection={<IconPencil size={13} />} onClick={() => void drawField(n.id, p.name)}>
            Draw on map
          </Button>
          <FileButton onChange={(f) => f && void loadField(n.id, p.name, f)} accept=".geojson,.json,application/geo+json,application/json">
            {(props) => (
              <Button {...props} size="compact-xs" variant="default" leftSection={<IconFileUpload size={13} />}>
                Load GeoJSON
              </Button>
            )}
          </FileButton>
        </Group>
      )}
    </Box>
  );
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

function NodePanel({ n, state }: { n: IrNode; state: State }) {
  const op = state.ops.get(n.op);
  const spec = state.specs[n.id];
  const mine = state.error && state.failed === n.id ? state.error : undefined;
  const bad = mine ? paramAt(mine.where) : undefined;
  const params: Param[] = [...(op?.params ?? [])];
  for (const name of Object.keys(n.params ?? {})) if (!params.some((p) => p.name === name)) params.push({ name });
  const ran = ranText(state.report?.[n.id]);
  const name = state.scenario;
  const swapError = scenarioAt(state.error?.where);
  const swapMine = name && swapError?.[0] === name && swapError[1] === n.id ? state.error : undefined;
  const isShape = spec?.kind === "shape";
  const gives = specWords(spec);

  return (
    <Stack gap="lg" p="md">
      <Box>
        <Group justify="space-between" wrap="nowrap" mb={2}>
          <Group gap={8} wrap="nowrap">
            <Box className="sector-dot" style={{ background: sectorColor(op?.sector) }} />
            <Text size="xs" fw={700} c="dimmed" tt="uppercase" style={{ letterSpacing: "0.06em" }}>
              {op?.title ?? n.op}
            </Text>
          </Group>
          <Tooltip label="Close (Esc)">
            <ActionIcon size="sm" onClick={() => select(undefined)} aria-label="Close">
              <IconX size={15} />
            </ActionIcon>
          </Tooltip>
        </Group>
        <CommitInput
          variant="unstyled"
          size="lg"
          className="node-id"
          aria-label="Node id"
          value={n.id}
          commit={(to) => {
            const done = rename(state.graph, n.id, to.trim());
            if (typeof done === "string") status(done, "bad");
            else change(done, to.trim());
          }}
        />
        <Text size="sm" c="dimmed" mt={2}>
          {op ? <Prose text={op.help || op.summary} /> : "Not an op this engine knows (see the error)."}
        </Text>
        {gives && (
          <Group gap={6} mt="sm">
            <Text size="xs" c="dimmed">
              Gives
            </Text>
            <Badge variant="light" color={isShape ? "yellow" : "teal"} style={{ textTransform: "none" }}>
              {gives}
            </Badge>
          </Group>
        )}
      </Box>

      <Group gap="xs">
        <Button
          flex={1}
          leftSection={isShape ? <IconMapPin size={16} /> : <IconPlayerPlayFilled size={14} />}
          loading={state.busy}
          onClick={() => void run(n.id)}
        >
          {isShape ? "Show on map" : `Run on map${name ? ` (${name})` : ""}`}
        </Button>
        <Tooltip label="Delete the node (⌫)">
          <ActionIcon size={36} variant="default" color="red" onClick={() => remove(n.id)} aria-label="Delete">
            <IconTrash size={16} />
          </ActionIcon>
        </Tooltip>
      </Group>

      {ran && (
        <Text size="xs" c="teal" mt={-8}>
          Last run: {ran}
        </Text>
      )}
      {mine && <EngineAlert error={mine} />}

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

      <Inputs n={n} op={op} specs={state.specs} />

      {params.length > 0 && (
        <Section title="Settings">
          <Stack gap="md">
            {params.map((p) => (
              <ParamField key={`${n.id}:${p.name}`} n={n} p={p} op={op} bad={p.name === bad} state={state} />
            ))}
          </Stack>
        </Section>
      )}

      <Accordion variant="contained" radius="md">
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

export function Inspector({ state }: { state: State }) {
  const n = state.selected ? node(state.graph, state.selected) : undefined;
  return n ? <NodePanel key={n.id} n={n} state={state} /> : <TwinPanel state={state} />;
}
