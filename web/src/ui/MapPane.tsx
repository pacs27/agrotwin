// The map pane: the map itself (`map.ts`) with floating controls for its base, the layer on show
// (legend, opacity, time), the drawing under way, and how to edit the selected polygon. 3D tilts
// the map over the ground's relief, and then the layer on show can stand as columns. The map opens
// in a tab of its own too (`?view=map`), showing what this one shows; the layer on show can be
// pinned to compare it with others (`?view=compare`).

import { ActionIcon, Box, Button, Group, Paper, SegmentedControl, Select, Slider, Switch, Text, ThemeIcon, Tooltip } from "@mantine/core";
import { IconArrowsMove, IconCircleMinus, IconCirclePlus, IconExternalLink, IconLayoutColumns, IconPencil, IconPin } from "@tabler/icons-react";
import { useEffect, useRef, useState } from "react";
import { ResultMap, type Base, type OnShow } from "../map";
import { legendHtml } from "../raster";
import { editParam } from "../edit";
import { attachMap, mapOnly, mapTabUrl, openCompare, pinShown, reshape, select, endDrawing, outputOnShow, outputsOf, setRelief as standScene, setTime, showOutput, stopDrawing, type State } from "../store";

/** What can be done to the selected polygon, one icon each. */
/** What to click while drawing each kind of shape. */
const DRAW_WORDS = {
  area: "Click the corners: from the third one it is your shape.",
  line: "Click the corners of the line: from the second one it is your line.",
  point: "Click each point.",
};

const EDIT_HINTS = [
  { icon: IconArrowsMove, color: "orange", text: "Drag a corner to move it" },
  { icon: IconCirclePlus, color: "teal", text: "Drag a small dot to add a corner" },
  { icon: IconCircleMinus, color: "red", text: "Double-click a corner to remove it" },
];

function when(t: string | undefined): string {
  return t ? t.slice(0, 16).replace("T", " ") : "";
}

export function MapPane({ state }: { state: State }) {
  const root = useRef<HTMLDivElement>(null);
  const map = useRef<ResultMap>();
  const [shown, setShown] = useState<OnShow>();
  const [base, setBase] = useState<Base>("satellite");
  const [opacity, setOpacity] = useState(85);
  const [relief, setRelief] = useState(false);
  const [columns, setColumns] = useState(false);

  useEffect(() => {
    const m = new ResultMap(root.current!, (id) => select(id), setShown, mapOnly ? undefined : reshape);
    map.current = m;
    attachMap(m);
    return () => {
      attachMap(undefined);
      m.remove();
    };
  }, []);

  const steps = shown?.times.length ?? 0;
  const editing = !mapOnly && !state.drawing && editParam(state.graph.nodes.find((n) => n.id === state.selected));
  // A node of several outputs (a satellite's bands, a weather service's variables) shows one.
  const outputs = state.selected && !mapOnly ? outputsOf(state.selected) : [];
  return (
    <Box className="map-pane" ref={root}>
      <Paper className="map-base" shadow="sm" withBorder p={3}>
        <SegmentedControl
          size="xs"
          value={base}
          onChange={(b) => {
            setBase(b as Base);
            map.current?.setBase(b as Base);
          }}
          data={[
            { value: "satellite", label: "Satellite" },
            { value: "streets", label: "Streets" },
          ]}
        />
        <SegmentedControl
          size="xs"
          ml={4}
          value={relief ? "3d" : "2d"}
          onChange={(v) => {
            const on = v === "3d";
            setRelief(on);
            if (!on) setColumns(false);
            void standScene(on);
          }}
          data={[
            { value: "2d", label: "2D" },
            { value: "3d", label: "3D" },
          ]}
        />
        {!mapOnly && (
          <Tooltip label="Open the map in a new tab: it shows what this map shows">
            <ActionIcon ml={4} size="md" aria-label="Open the map in a new tab" onClick={() => window.open(mapTabUrl(), "_blank")}>
              <IconExternalLink size={16} />
            </ActionIcon>
          </Tooltip>
        )}
        {!mapOnly && (
          <Tooltip label="Compare two layers of this twin, or pinned from any twin or flow, side by side or with a curtain">
            <ActionIcon size="md" aria-label="Compare layers" onClick={openCompare}>
              <IconLayoutColumns size={16} />
            </ActionIcon>
          </Tooltip>
        )}
      </Paper>

      {state.drawing && (
        <Paper className="map-drawing" shadow="md" withBorder px="md" py={8}>
          <Group gap="sm" wrap="nowrap">
            <IconPencil size={16} color="var(--mantine-color-pink-6)" />
            <Text size="sm">
              {DRAW_WORDS[state.drawingKind]} <b>Enter</b> or a double click ends it.
            </Text>
            <Button size="compact-xs" onClick={endDrawing}>
              Done
            </Button>
            <Button size="compact-xs" variant="default" onClick={stopDrawing}>
              Cancel
            </Button>
          </Group>
        </Paper>
      )}

      {editing && (
        <Paper className="map-drawing" shadow="md" withBorder px="md" py={6}>
          <Group gap="md" wrap="nowrap">
            {EDIT_HINTS.map(({ icon: Icon, color, text }) => (
              <Group key={text} gap={6} wrap="nowrap">
                <ThemeIcon size="md" radius="xl" variant="light" color={color}>
                  <Icon size={16} />
                </ThemeIcon>
                <Text size="xs" style={{ whiteSpace: "nowrap" }}>
                  {text}
                </Text>
              </Group>
            ))}
          </Group>
        </Paper>
      )}

      {(shown || outputs.length > 0) && (
        <Paper className="map-legend" shadow="md" withBorder p="sm">
          {outputs.length > 0 && state.selected && (
            <Select
              size="xs"
              mb={shown ? "sm" : 0}
              label="Output on the map"
              allowDeselect={false}
              value={outputOnShow(state.selected) ?? null}
              data={outputs.map((o) => ({ value: o.name, label: o.title || o.name }))}
              onChange={(v) => v && state.selected && void showOutput(state.selected, v)}
              comboboxProps={{ withinPortal: false }}
            />
          )}
          {shown && (
            <>
              <Group gap={4} wrap="nowrap" align="flex-start">
                <div className="legend" style={{ flex: 1 }} dangerouslySetInnerHTML={{ __html: legendHtml(shown.layer, shown.scale, shown.units) }} />
                {!mapOnly && (
                  <Tooltip label="Pin this layer to compare it with another, of this twin or any other">
                    <ActionIcon size="sm" aria-label="Pin to compare" onClick={pinShown}>
                      <IconPin size={15} />
                    </ActionIcon>
                  </Tooltip>
                )}
              </Group>
              {steps > 1 && (
                <Box mt="sm">
                  <Group justify="space-between" mb={4}>
                    <Text size="xs" fw={600}>
                      {when(shown.times[shown.time])}
                    </Text>
                    <Text size="xs" c="dimmed">
                      {shown.time + 1} / {steps}
                    </Text>
                  </Group>
                  <Slider
                    size="sm"
                    min={0}
                    max={steps - 1}
                    value={shown.time}
                    onChange={(k) => {
                      map.current?.showTime(k);
                      setTime(shown.times[k]);
                    }}
                    label={(k) => when(shown.times[k])}
                  />
                </Box>
              )}
              {steps === 1 && shown.times[0] && (
                <Text size="xs" c="dimmed" mt={6}>
                  {when(shown.times[0])}
                </Text>
              )}
              {relief && map.current?.hasColumns() && (
                <Switch
                  size="xs"
                  mt="sm"
                  label="Values as heights"
                  checked={columns}
                  onChange={(e) => {
                    setColumns(e.currentTarget.checked);
                    map.current?.setColumns(e.currentTarget.checked);
                  }}
                />
              )}
              <Group gap="sm" mt="sm" wrap="nowrap">
                <Text size="xs" c="dimmed" w={52}>
                  Opacity
                </Text>
                <Slider
                  size="xs"
                  style={{ flex: 1 }}
                  value={opacity}
                  onChange={(v) => {
                    setOpacity(v);
                    map.current?.setOpacity(v / 100);
                  }}
                  label={(v) => `${v} %`}
                  color="gray"
                />
              </Group>
            </>
          )}
        </Paper>
      )}
    </Box>
  );
}
