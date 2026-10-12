// The map in a tab of its own (`?view=map`): the whole window is the map, showing what the map of
// the editor's page shows (store.ts, `mapOnly`), with a line saying what it is doing.

import { Box, Paper, Text } from "@mantine/core";
import { useEffect } from "react";
import { useStore } from "../store";
import { MapPane } from "./MapPane";

export function MapPage() {
  const state = useStore();
  const open = state.file?.replace(/\.twin\.ya?ml$|\.ya?ml$/, "");
  useEffect(() => {
    document.title = open ? `${open} · map · agrotwin` : "map · agrotwin";
  }, [open]);
  return (
    <Box className="map-page">
      <MapPane state={state} />
      {state.status.text && (
        <Paper className="map-page-status" shadow="sm" withBorder px="sm" py={4}>
          <Text size="xs" c={state.status.kind === "bad" ? "red" : "dimmed"}>
            {state.status.text}
          </Text>
        </Paper>
      )}
    </Box>
  );
}
