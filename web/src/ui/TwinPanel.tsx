// The twin itself, shown when no node is selected: how the editor works, what the engine refused,
// and the twin's scenarios (the layers each replaces). What the twin does with its layers (URLs,
// outputs, debug, inject) is on the canvas, as nodes (`sides.ts`).

import { ActionIcon, Badge, Box, Button, Group, Paper, Stack, Text, TextInput, ThemeIcon, Tooltip } from "@mantine/core";
import { IconEye, IconEyeOff, IconPlus, IconTrash } from "@tabler/icons-react";
import { useState } from "react";
import { addScenario, removeScenario, scenarioAt, showReplacement } from "../graph";
import { change, showScenario, status, type State } from "../store";
import { EngineAlert } from "./Prose";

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

export function TwinPanel({ state }: { state: State }) {
  const loose = state.error && !state.failed && !scenarioAt(state.error.where) ? state.error : undefined;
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
      <Scenarios state={state} />
    </Stack>
  );
}

const HOW: [string, string][] = [
  ["Each box is a step:", "data about your field, or something done with data. Lines carry data from one box to the next."],
  ["Inputs start a flow", "(HTTP in, Inject, Schedule, live readings); outputs say what the twin does with a step: Debug shows it, HTTP out answers a URL, Write file, Notify and Modbus act when they fire."],
  ["Run", "computes the steps; each box shows its result. Click one to see it on the map; the Debug tab lists what the debug nodes said."],
];
