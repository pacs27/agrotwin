// The map pane: the map itself (`map.ts`) with floating controls for its base, the layer on show
// (legend, opacity, time) and the drawing under way.

import { Box, Button, Group, Paper, SegmentedControl, Slider, Text } from "@mantine/core";
import { IconPencil } from "@tabler/icons-react";
import { useEffect, useRef, useState } from "react";
import { ResultMap, type Base, type OnShow } from "../map";
import { legendHtml } from "../raster";
import { attachMap, select, stopDrawing, type State } from "../store";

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
    const m = new ResultMap(root.current!, (id) => select(id), setShown);
    map.current = m;
    attachMap(m);
    return () => {
      attachMap(undefined);
      m.remove();
    };
  }, []);

  const steps = shown?.times.length ?? 0;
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
              Click the corners; <b>Enter</b> or a double click ends it.
            </Text>
            <Button size="compact-xs" variant="default" onClick={stopDrawing}>
              Cancel
            </Button>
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
                onChange={(k) => map.current?.showTime(k)}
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
