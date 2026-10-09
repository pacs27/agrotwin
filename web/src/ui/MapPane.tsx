// The map pane: the map itself (`map.ts`) with floating controls for its base, the layer on show
// (legend, opacity, time), the drawing under way, and how to edit the selected polygon.

import { Box, Button, Group, Paper, SegmentedControl, Slider, Text, ThemeIcon } from "@mantine/core";
import { IconArrowsMove, IconCircleMinus, IconCirclePlus, IconPencil } from "@tabler/icons-react";
import { useEffect, useRef, useState } from "react";
import { ResultMap, type Base, type OnShow } from "../map";
import { legendHtml } from "../raster";
import { editParam } from "../edit";
import { attachMap, reshape, select, endDrawing, setTime, stopDrawing, type State } from "../store";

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

  useEffect(() => {
    const m = new ResultMap(root.current!, (id) => select(id), setShown, reshape);
    map.current = m;
    attachMap(m);
    return () => {
      attachMap(undefined);
      m.remove();
    };
  }, []);

  const steps = shown?.times.length ?? 0;
  const editing = !state.drawing && editParam(state.graph.nodes.find((n) => n.id === state.selected));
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

      {shown && (
        <Paper className="map-legend" shadow="md" withBorder p="sm">
          <div className="legend" dangerouslySetInnerHTML={{ __html: legendHtml(shown.layer, shown.scale, shown.units) }} />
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
        </Paper>
      )}
    </Box>
  );
}
