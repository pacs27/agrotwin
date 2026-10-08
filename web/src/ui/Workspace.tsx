// The middle of the page: the node canvas over the map, split by a bar that drags.

import { ActionIcon, Box, Button, Card, FileButton, Group, Paper, Stack, Tabs, Text, ThemeIcon, Title, Tooltip } from "@mantine/core";
import {
  IconArrowBackUp,
  IconArrowForwardUp,
  IconFocusCentered,
  IconLayoutDistributeVertical,
  IconMinus,
  IconPlus,
  IconFolderOpen,
  IconPencil,
  IconChartLine,
  IconMap,
  IconTerminal2,
} from "@tabler/icons-react";
import { useEffect, useRef, useState } from "react";
import { scenarioAt, triggerAt } from "../graph";
import { add, arrange, debugLines, editor, history, openFile, steps, type State } from "../store";
import { OP_DRAG } from "./drag";
import { Chart } from "./Chart";
import { Console } from "./Console";
import { MapPane } from "./MapPane";
import { EngineAlert } from "./Prose";

const SPLIT = "agrotwin.split";
const BELOW = "agrotwin.below";

function storedSplit(): number {
  try {
    const v = Number(localStorage.getItem(SPLIT));
    return v > 0.15 && v < 0.85 ? v : 0.5;
  } catch {
    return 0.5;
  }
}

function Canvas({ state }: { state: State }) {
  const root = useRef<HTMLDivElement>(null);
  useEffect(() => editor.mount(root.current!), []);
  useEffect(() => {
    const replaced = state.scenario ? state.graph.scenarios?.[state.scenario] : undefined;
    editor.render({ ...state, replaced, steps: steps(), debugLines: debugLines() });
  });
  const inPanel = triggerAt(state.error?.where) || scenarioAt(state.error?.where);
  const banner = state.error && !state.selected && !inPanel ? state.error : undefined;
  // A palette card dragged over the canvas lights it up; dropped, its node lands there.
  const [over, setOver] = useState(false);
  const carries = (e: React.DragEvent) => e.dataTransfer.types.includes(OP_DRAG);
  const onDragOver = (e: React.DragEvent) => {
    if (!carries(e)) return;
    e.preventDefault();
    e.dataTransfer.dropEffect = "copy";
    setOver(true);
  };
  const onDrop = (e: React.DragEvent) => {
    setOver(false);
    const op = e.dataTransfer.getData(OP_DRAG);
    if (!op) return;
    e.preventDefault();
    void add(op, { x: e.clientX, y: e.clientY });
  };
  const tool = (label: string, icon: React.ReactNode, onClick: () => void) => (
    <Tooltip label={label} position="left">
      <ActionIcon size="md" onClick={onClick} aria-label={label}>
        {icon}
      </ActionIcon>
    </Tooltip>
  );
  return (
    <Box
      className={over ? "canvas-pane dropping" : "canvas-pane"}
      ref={root}
      onDragOver={onDragOver}
      onDragLeave={(e) => !e.currentTarget.contains(e.relatedTarget as Node) && setOver(false)}
      onDrop={onDrop}
    >
      <Paper className="canvas-tools" shadow="sm" withBorder p={3}>
        <Group gap={2} wrap="nowrap">
          {tool("Undo (⌘Z)", <IconArrowBackUp size={17} />, () => history(true))}
          {tool("Redo (⇧⌘Z)", <IconArrowForwardUp size={17} />, () => history(false))}
          {tool("Zoom out", <IconMinus size={17} />, () => editor.zoomBy(1 / 1.25))}
          {tool("Zoom in", <IconPlus size={17} />, () => editor.zoomBy(1.25))}
          {tool("Fit to screen", <IconFocusCentered size={17} />, () => editor.fit())}
          {tool("Arrange in columns", <IconLayoutDistributeVertical size={17} />, arrange)}
        </Group>
      </Paper>
      {state.describe && !state.graph.nodes.length && !state.drawing && !over && <Welcome />}
      {over && <Box className="drop-hint">Drop to add it here</Box>}
      {banner && (
        <Box className="canvas-banner">
          <EngineAlert error={banner} />
        </Box>
      )}
    </Box>
  );
}

const STEPS: [string, string][] = [
  ["Draw your field", "on the map, by clicking its corners."],
  ["Add data about it", "satellite or weather, from the list on the left: it comes already connected to your field."],
  ["Compute", "and click each step to see its result on the map."],
];

/** What an empty canvas says: how to start, in three steps. */
function Welcome() {
  return (
    <Box className="welcome">
      <Card withBorder shadow="md" radius="lg" p="xl" maw={460}>
        <Title order={3} mb={4}>
          Build a map of your field
        </Title>
        <Text c="dimmed" size="sm" mb="lg">
          Each box is one step: data, or something done with data. Its result shows inside it.
        </Text>
        <Stack gap="sm" mb="xl">
          {STEPS.map(([title, rest], i) => (
            <Group key={i} gap="sm" wrap="nowrap" align="flex-start">
              <ThemeIcon radius="xl" size={26} variant="light">
                <Text size="sm" fw={700}>
                  {i + 1}
                </Text>
              </ThemeIcon>
              <Text size="sm" pt={3}>
                <b>{title}</b> {rest}
              </Text>
            </Group>
          ))}
        </Stack>
        <Group gap="sm">
          <Button leftSection={<IconPencil size={16} />} onClick={() => void add("core/shape@1")}>
            Draw my field
          </Button>
          <FileButton onChange={(f) => f && void openFile(f)} accept=".yaml,.yml">
            {(props) => (
              <Button {...props} variant="default" leftSection={<IconFolderOpen size={16} />}>
                Open a twin file
              </Button>
            )}
          </FileButton>
        </Group>
      </Card>
    </Box>
  );
}

/** Under the canvas: the map, a step's values through time, or the console where an assistant can
 * build the twin. The map and the shell stay mounted once opened, so they keep their view and screen. */
function Below({ state }: { state: State }) {
  const [tab, setTab] = useState<string>(() => {
    try {
      const t = localStorage.getItem(BELOW);
      return t === "console" || t === "chart" ? t : "map";
    } catch {
      return "map";
    }
  });
  const [opened, setOpened] = useState(tab === "console");
  const pick = (t: string | null) => {
    if (!t) return;
    setTab(t);
    if (t === "console") setOpened(true);
    try {
      localStorage.setItem(BELOW, t);
    } catch {
      // Only a convenience.
    }
  };
  return (
    <Tabs value={tab} onChange={pick} className="below" keepMounted>
      <Tabs.List className="below-tabs">
        <Tabs.Tab value="map" leftSection={<IconMap size={14} />}>
          Map
        </Tabs.Tab>
        <Tabs.Tab value="chart" leftSection={<IconChartLine size={14} />}>
          Chart
        </Tabs.Tab>
        <Tabs.Tab value="console" leftSection={<IconTerminal2 size={14} />}>
          Console
        </Tabs.Tab>
      </Tabs.List>
      <Tabs.Panel value="map" className="below-panel">
        <MapPane state={state} />
      </Tabs.Panel>
      <Tabs.Panel value="chart" className="below-panel">
        {tab === "chart" && <Chart state={state} />}
      </Tabs.Panel>
      <Tabs.Panel value="console" className="below-panel">
        {opened && <Console shown={tab === "console"} />}
      </Tabs.Panel>
    </Tabs>
  );
}

export function Workspace({ state }: { state: State }) {
  const [split, setSplit] = useState(storedSplit);
  const box = useRef<HTMLDivElement>(null);
  const drag = (e: React.PointerEvent) => {
    const el = e.currentTarget as HTMLElement;
    el.setPointerCapture(e.pointerId);
    const r = box.current!.getBoundingClientRect();
    let last = split;
    const move = (m: PointerEvent) => {
      last = Math.min(0.85, Math.max(0.15, (m.clientY - r.top) / r.height));
      setSplit(last);
    };
    const up = () => {
      el.removeEventListener("pointermove", move);
      el.removeEventListener("pointerup", up);
      try {
        localStorage.setItem(SPLIT, String(last));
      } catch {
        // Only a convenience.
      }
    };
    el.addEventListener("pointermove", move);
    el.addEventListener("pointerup", up);
  };
  return (
    <Box ref={box} className="workspace" style={{ gridTemplateRows: `${split}fr 7px ${1 - split}fr` }}>
      <Canvas state={state} />
      <div className="splitter" onPointerDown={drag} role="separator" aria-orientation="horizontal" title="Drag to resize" />
      <Below state={state} />
    </Box>
  );
}
