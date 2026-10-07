// Classes and rates: the panel of a `core/reclassify@2` step. The map it reads cut into a few
// classes (of the same area, of equal steps, or one per zone), each with its rate, its hectares
// and its share of the field, and the product the whole field takes. It writes the step's
// `table` and `units`; the engine does the rest.

import { ActionIcon, Autocomplete, Box, Button, Group, NumberInput, Paper, SegmentedControl, Stack, Text, Tooltip } from "@mantine/core";
import { IconArrowsUpDown, IconPlayerPlayFilled } from "@tabler/icons-react";
import { useMemo, useState } from "react";
import { counts, cuts, flip, moveCut, pixelHectares, readTable, sortedValues, tableOf, totalUnits, wholeValues, type Row, type Split } from "../classes";
import { stopsOf } from "../colors";
import { setParam, type IrNode } from "../graph";
import { colourOf, hex, scaleOf } from "../raster";
import { change, fresh, paletteOf, run, type State } from "../store";

const UNITS = ["kg/ha", "L/ha", "m3/ha", "t/ha", "g/ha", "mL/ha", "{seed}/ha"];

const fmt = (v: number, digits = 2) => v.toLocaleString(undefined, { maximumFractionDigits: digits });

/** The split a table looks like: one class per whole value, else the same area. */
function guess(rows: Row[], whole: number[] | undefined): Split {
  return whole && rows.length === whole.length ? "each" : "area";
}

export function ClassesPanel({ n, state }: { n: IrNode; state: State }) {
  const input = n.inputs?.[0];
  const raster = input ? fresh(input)?.raster : undefined;
  const sorted = useMemo(() => (raster ? sortedValues(raster.steps) : new Float64Array()), [raster]);
  const whole = useMemo(() => wholeValues(sorted, 7), [sorted]);
  const rows = readTable(n.params?.table);
  const units = typeof n.params?.units === "string" ? n.params.units : "";
  const [split, setSplit] = useState<Split>(() => guess(rows, whole));
  const [unitText, setUnitText] = useState(units);

  // Every change shows on the map at once: the input is computed already, so this is quick.
  const apply = (param: string, value: unknown) => {
    change(setParam(state.graph, n.id, param, value));
    void run(n.id);
  };
  const write = (next: Row[]) => apply("table", next);
  const recut = (count: number, how: Split) => {
    const values = rows.map((r) => r[2]);
    write(tableOf(cuts(sorted, count, how), values));
  };
  const commitUnits = (t: string) => {
    const u = t.trim();
    if (u !== units) apply("units", u || undefined);
  };

  if (!input) return null;
  if (!raster) {
    return (
      <Paper withBorder p="sm" radius="md">
        <Text size="sm" mb={8}>
          Compute <b>{input}</b> to cut it into classes and see the hectares of each.
        </Text>
        <Button size="xs" variant="light" leftSection={<IconPlayerPlayFilled size={12} />} onClick={() => void run(input)}>
          Compute {input}
        </Button>
      </Paper>
    );
  }

  const tally = counts(sorted, rows);
  const pixelHa = pixelHectares(state.specs[input]?.resolution);
  const all = tally.reduce((a, b) => a + b, 0) || 1;
  const values = rows.map((r) => r[2] ?? Number.NaN);
  const scale = scaleOf([Float32Array.from(values)], stopsOf(paletteOf(n.id)));
  const outUnits = totalUnits(units);
  const total = pixelHa ? rows.reduce((sum, r, k) => sum + (r[2] ?? 0) * tally[k] * pixelHa, 0) : undefined;
  const hectares = pixelHa ? all * pixelHa : undefined;
  const span = sorted.length ? `${fmt(sorted[0])} to ${fmt(sorted[sorted.length - 1])}` : "no values";
  const count = rows.length;

  return (
    <Stack gap={10}>
      <Text size="xs" c="dimmed">
        {input} goes from {span}. Each class gets a rate; the map and the file for the machine follow.
      </Text>
      <Group gap={8} grow align="flex-end">
        <Box>
          <Text size="xs" fw={500} mb={4}>
            Classes
          </Text>
          <SegmentedControl
            size="xs"
            fullWidth
            data={["2", "3", "4", "5", "6", "7"]}
            value={String(count)}
            disabled={split === "each"}
            onChange={(v) => recut(Number(v), split)}
          />
        </Box>
      </Group>
      <Box>
        <Text size="xs" fw={500} mb={4}>
          Split by
        </Text>
        <SegmentedControl
          size="xs"
          fullWidth
          data={[
            { value: "area", label: "Same area" },
            { value: "steps", label: "Equal steps" },
            ...(whole ? [{ value: "each", label: "One per zone" }] : []),
          ]}
          value={split}
          onChange={(v) => {
            const how = v as Split;
            setSplit(how);
            recut(how === "each" ? (whole?.length ?? count) : count, how);
          }}
        />
      </Box>
      <Autocomplete
        size="xs"
        label="Rate units"
        placeholder="none: the classes are 1, 2, 3…"
        data={UNITS}
        value={unitText}
        onChange={setUnitText}
        onOptionSubmit={(u) => {
          setUnitText(u);
          commitUnits(u);
        }}
        onBlur={() => commitUnits(unitText)}
      />
      <Box>
        <Group gap={6} wrap="nowrap" mb={2}>
          <Box w={14} />
          <Text size="xs" c="dimmed" w={92}>
            {input}
          </Text>
          <Text size="xs" c="dimmed" flex={1}>
            Rate{units ? ` (${units})` : ""}
          </Text>
          <Text size="xs" c="dimmed" w={78} ta="right">
            Area
          </Text>
        </Group>
        <Stack gap={4}>
          {rows.map((r, k) => {
            const colour = colourOf(scale, r[2] ?? Number.NaN);
            const share = tally[k] / all;
            return (
              <Group key={`${k}:${r[0]}:${r[1]}`} gap={6} wrap="nowrap">
                <Box w={14} h={14} style={{ borderRadius: 3, background: colour ? hex(colour) : "transparent", border: "1px solid var(--mantine-color-default-border)" }} />
                <Box w={92}>
                  {k < count - 1 && split !== "each" ? (
                    <NumberInput
                      size="xs"
                      hideControls
                      leftSection={<Text size="10px" c="dimmed">{k === 0 ? "<" : `${fmt(r[0] ?? 0)}–`}</Text>}
                      leftSectionWidth={k === 0 ? 18 : 40}
                      defaultValue={r[1] ?? ""}
                      title="Where this class ends and the next starts"
                      onBlur={(e) => {
                        const to = Number(e.currentTarget.value);
                        const lo = rows[k][0] ?? -Infinity;
                        const hi = rows[k + 1][1] ?? Infinity;
                        if (Number.isFinite(to) && to > lo && to < hi && to !== r[1]) write(moveCut(rows, k, to));
                      }}
                    />
                  ) : (
                    <Text size="xs">{split === "each" && whole ? `zone ${whole[k]}` : `≥ ${fmt(r[0] ?? 0)}`}</Text>
                  )}
                </Box>
                <NumberInput
                  size="xs"
                  flex={1}
                  hideControls
                  defaultValue={r[2] ?? ""}
                  placeholder="rate"
                  onBlur={(e) => {
                    const t = e.currentTarget.value.trim();
                    const v = t === "" ? null : Number(t);
                    if (v !== r[2] && (v === null || Number.isFinite(v))) write(rows.map((x, i) => (i === k ? [x[0], x[1], v] : x)));
                  }}
                />
                <Text size="xs" w={78} ta="right" title={`${tally[k]} pixels`}>
                  {pixelHa ? `${fmt(tally[k] * pixelHa, 1)} ha · ` : ""}
                  {fmt(share * 100, 0)}%
                </Text>
              </Group>
            );
          })}
        </Stack>
      </Box>
      <Group justify="space-between" wrap="nowrap">
        <Tooltip label="Reverse the rates: more where there was less" withArrow>
          <ActionIcon variant="default" aria-label="Reverse the rates" onClick={() => write(flip(rows))}>
            <IconArrowsUpDown size={15} />
          </ActionIcon>
        </Tooltip>
        {total !== undefined && hectares && outUnits ? (
          <Text size="sm" ta="right">
            <b>
              {fmt(total, 0)} {outUnits}
            </b>{" "}
            over {fmt(hectares, 1)} ha · {fmt(total / hectares, 1)} {units} on average
          </Text>
        ) : (
          <Text size="xs" c="dimmed" ta="right">
            {units ? "" : "Give the rate units to see the product the field takes."}
          </Text>
        )}
      </Group>
    </Stack>
  );
}
