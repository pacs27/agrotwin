// The status line: what the editor or the engine last said, and which engine it is.

import { Box, Group, Loader, Select, Text, Tooltip } from "@mantine/core";
import { withCrs } from "../graph";
import { change, type State } from "../store";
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
      {doc?.crs && <CrsPicker state={state} />}
      {doc && (
        <Text size="xs" c="dimmed" visibleFrom="sm" style={{ whiteSpace: "nowrap" }}>
          engine {doc.engine} · catalog {doc.catalog}
        </Text>
      )}
    </Group>
  );
}

/** The CRS the twin computes in: every source given a field reads in it, and layers in others
 * are reprojected to it where they meet. A code not listed (written in the file) is shown too. */
function CrsPicker({ state }: { state: State }) {
  const doc = state.describe!.crs!;
  const value = state.graph.crs ?? doc.default;
  const data = doc.choices.some((c) => c.value === value)
    ? doc.choices
    : [...doc.choices, { value, label: value }];
  return (
    <Tooltip label={doc.summary} multiline maw={360} openDelay={600}>
      <Select
        size="xs"
        w={190}
        aria-label="CRS of the twin"
        leftSection={<Text size="10px" c="dimmed">CRS</Text>}
        leftSectionWidth={34}
        data={data}
        value={value}
        allowDeselect={false}
        searchable
        comboboxProps={{ position: "top-end", width: 300 }}
        onChange={(v) => v && v !== value && change(withCrs(state.graph, v))}
      />
    </Tooltip>
  );
}
