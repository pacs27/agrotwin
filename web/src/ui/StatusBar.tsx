// The status line: what the editor or the engine last said, and which engine it is.

import { Box, Group, Loader, Text, Tooltip } from "@mantine/core";
import type { State } from "../store";
import { Prose } from "./Prose";

const COLOURS = { "": "gray", ok: "teal", bad: "red", busy: "blue" } as const;

export function StatusBar({ state }: { state: State }) {
  const { text, kind } = state.status;
  const colour = COLOURS[kind];
  const doc = state.describe;
  return (
    <Group h="100%" px="md" gap="xs" wrap="nowrap" className="status">
      {kind === "busy" ? (
        <Loader size={10} color={colour} />
      ) : (
        <Box w={8} h={8} style={{ borderRadius: 8, flex: "none", background: `var(--mantine-color-${colour}-6)` }} />
      )}
      <Tooltip label={<Prose text={text} />} multiline maw={520} openDelay={600}>
        <Text size="xs" c={kind === "bad" ? "red" : "dimmed"} truncate="end" style={{ flex: 1, minWidth: 0 }}>
          <Prose text={text} />
        </Text>
      </Tooltip>
      {doc && (
        <Text size="xs" c="dimmed" visibleFrom="sm" style={{ whiteSpace: "nowrap" }}>
          engine {doc.engine} · catalog {doc.catalog}
        </Text>
      )}
    </Group>
  );
}
