// The middle of the page: the node canvas over the map, split by a bar that drags.

import { ActionIcon, Box, Button, Card, FileButton, Group, Paper, Stack, Tabs, Text, TextInput, ThemeIcon, Title, Tooltip } from "@mantine/core";
import {
  IconBook2,
  IconArrowBackUp,
  IconArrowForwardUp,
  IconArrowLeft,
  IconBoxMultiple,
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
import { add, arrange, debugLines, editor, groupPicked, history, leaveGroup, openFile, retitleGroup, select, shown, steps, type State } from "../store";
import { OP_DRAG } from "./drag";
import { Chart } from "./Chart";
import { Console } from "./Console";
import { Flow } from "./Flow";
import { MapPane } from "./MapPane";
import { OpDocs } from "./OpDocs";
import { RunTabs } from "./RunTabs";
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
  useEffect(() => {
    const replaced = state.scenario ? state.graph.scenarios?.[state.scenario] : undefined;
    editor.render({ ...state, ...shown(), replaced, steps: steps(), debugLines: debugLines() });
  });
  const inPanel = triggerAt(state.error?.where) || scenarioAt(state.error?.where);
  // Inside a group, only an error of what it shows.
  const hidden = state.inside.length > 0 && !!state.failed && !shown().graph.nodes.some((n) => n.id === state.failed);
  const banner = state.error && !state.selected && !inPanel && !hidden ? state.error : undefined;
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
      onDragOver={onDragOver}
      onDragLeave={(e) => !e.currentTarget.contains(e.relatedTarget as Node) && setOver(false)}
      onDrop={onDrop}
    >
      <Flow editor={editor} />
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
      {state.inside.length > 0 && <Inside state={state} />}
      {state.picked.length > 0 && <Picked state={state} />}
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

/** Inside a group: where the canvas is (the twin, then each group open) and the way back. */
function Inside({ state }: { state: State }) {
  const [naming, setNaming] = useState(false);
  const top = state.inside.at(-1);
  return (
    <Paper className="canvas-inside" shadow="sm" withBorder px="xs" py={4}>
      <Group gap="xs" wrap="nowrap">
        <Tooltip label="Close this group: its nodes go back in it (Esc). Faded: what it reads from outside. Save writes the twin with every group closed.">
          <Button size="compact-sm" variant="light" leftSection={<IconArrowLeft size={15} />} disabled={state.busy} onClick={() => void leaveGroup()}>
            Back
          </Button>
        </Tooltip>
        <Text size="sm" c="dimmed" className="crumbs" style={{ whiteSpace: "nowrap" }}>
          Twin
          {state.inside.map((l, i) => (
            <span key={l.id}>
              {" › "}
              {i === state.inside.length - 1 && naming ? null : (
                <Tooltip label="Double-click to rename this group" openDelay={400}>
                  <b className="crumb-name" onDoubleClick={() => setNaming(i === state.inside.length - 1)}>
                    {l.title}
                  </b>
                </Tooltip>
              )}
            </span>
          ))}
        </Text>
        {naming && top && <GroupName id={top.id} title={top.title} done={() => setNaming(false)} />}
      </Group>
    </Paper>
  );
}

/** The open group's name, typed in place: Enter or leaving the box renames it, Esc does not. */
function GroupName({ id, title, done }: { id: string; title: string; done: () => void }) {
  const [draft, setDraft] = useState(title);
  const kept = useRef(false);
  const end = () => {
    if (!kept.current && draft.trim() !== title) retitleGroup(id, draft);
    done();
  };
  return (
    <TextInput
      size="xs"
      w={180}
      autoFocus
      spellCheck={false}
      aria-label="Group name"
      value={draft}
      onFocus={(e) => e.currentTarget.select()}
      onChange={(e) => setDraft(e.currentTarget.value)}
      onBlur={end}
      onKeyDown={(e) => {
        if (e.key === "Escape") kept.current = true;
        if (e.key === "Enter" || e.key === "Escape") e.currentTarget.blur();
      }}
    />
  );
}

/** The nodes picked with Shift+click, and what to do with them. */
function Picked({ state }: { state: State }) {
  const mod = navigator.platform.startsWith("Mac") ? "⌘" : "Ctrl+";
  const n = state.picked.length;
  return (
    <Paper className="canvas-picked" shadow="sm" withBorder px="xs" py={4}>
      <Group gap="xs" wrap="nowrap">
        <Text size="sm">
          {n} node{n === 1 ? "" : "s"} picked
        </Text>
        <Tooltip label={`Put them in one node made of them; double-click it to open it (${mod}G)`}>
          <Button size="compact-sm" leftSection={<IconBoxMultiple size={15} />} disabled={state.busy} onClick={() => void groupPicked()}>
            Group
          </Button>
        </Tooltip>
        <Button size="compact-sm" variant="subtle" color="gray" onClick={() => select(undefined)}>
          Clear
        </Button>
      </Group>
    </Paper>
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
      return t === "console" || t === "chart" || t === "docs" ? t : "map";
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
  // A step's ⓘ opens its documentation here.
  const asked = state.docsAsked;
  useEffect(() => {
    if (asked) pick("docs");
  }, [asked]);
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
        <Tabs.Tab value="docs" leftSection={<IconBook2 size={14} />}>
          Docs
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
      <Tabs.Panel value="docs" className="below-panel">
        {tab === "docs" && <OpDocs state={state} />}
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
    <Box className="workspace-column">
      <RunTabs state={state} />
      <Box ref={box} className="workspace" style={{ gridTemplateRows: `${split}fr 7px ${1 - split}fr` }}>
        <Canvas state={state} />
        <div className="splitter" onPointerDown={drag} role="separator" aria-orientation="horizontal" title="Drag to resize" />
        <Below state={state} />
      </Box>
    </Box>
  );
}
