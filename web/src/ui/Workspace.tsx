// The middle of the page: the node canvas over the map, split by a bar that drags.

import { ActionIcon, Box, Group, Paper, Tooltip } from "@mantine/core";
import {
  IconArrowBackUp,
  IconArrowForwardUp,
  IconFocusCentered,
  IconLayoutDistributeVertical,
  IconMinus,
  IconPlus,
} from "@tabler/icons-react";
import { useEffect, useRef, useState } from "react";
import { scenarioAt, triggerAt } from "../graph";
import { arrange, editor, history, type State } from "../store";
import { MapPane } from "./MapPane";
import { EngineAlert } from "./Prose";

const SPLIT = "agrotwin.split";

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
    editor.render({ ...state, replaced });
  });
  const inPanel = triggerAt(state.error?.where) || scenarioAt(state.error?.where);
  const banner = state.error && !state.selected && !inPanel ? state.error : undefined;
  const tool = (label: string, icon: React.ReactNode, onClick: () => void) => (
    <Tooltip label={label} position="left">
      <ActionIcon size="md" onClick={onClick} aria-label={label}>
        {icon}
      </ActionIcon>
    </Tooltip>
  );
  return (
    <Box className="canvas-pane" ref={root}>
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
      {banner && (
        <Box className="canvas-banner">
          <EngineAlert error={banner} />
        </Box>
      )}
    </Box>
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
      <MapPane state={state} />
    </Box>
  );
}
