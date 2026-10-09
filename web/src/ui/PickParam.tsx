// Which param a setting goes into, when it is dropped on a node with several it fits (a date on a
// weather node: its start or its end).

import { Button, Modal, Stack, Text } from "@mantine/core";
import { node, opKey } from "../graph";
import { wiredFrom } from "../settings";
import { cancelPick, wireSetting, type State } from "../store";

function humanize(name: string): string {
  const words = name.replace(/_/g, " ").trim();
  return words.charAt(0).toUpperCase() + words.slice(1);
}

export function PickParam({ state }: { state: State }) {
  const pick = state.pick;
  const target = pick && node(state.graph, pick.to);
  const op = target && state.ops.get(opKey(target));
  return (
    <Modal opened={!!pick} onClose={cancelPick} title={pick ? `Wire ${pick.from} into ${pick.to}` : ""} size="sm" centered>
      <Stack gap={8}>
        <Text size="sm" c="dimmed">
          Which param of {pick?.to} takes the value of {pick?.from}?
        </Text>
        {pick?.params.map((name) => {
          const now = wiredFrom(target?.params?.[name]);
          const summary = op?.params.find((p) => p.name === name)?.summary;
          return (
            <Button key={name} variant="default" justify="space-between" onClick={() => wireSetting(pick.to, name, pick.from)}
              rightSection={<Text size="xs" c="dimmed">{now ? `now from ${now}` : target?.params?.[name] !== undefined ? "now in its box" : ""}</Text>}
              title={summary}>
              {humanize(name)}
            </Button>
          );
        })}
      </Stack>
    </Modal>
  );
}
