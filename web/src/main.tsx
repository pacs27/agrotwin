// The editor page: React + Mantine over the store (`store.ts`), which holds the graph and talks to
// the engine.

import "@fontsource-variable/inter";
import "@mantine/core/styles.css";
import "maplibre-gl/dist/maplibre-gl.css";
import "./style.css";

import { createTheme, MantineProvider } from "@mantine/core";
import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import { followBuild } from "./fresh";
import { comparing, mapOnly, start, state, status } from "./store";
import { App } from "./ui/App";
import { ComparePage } from "./ui/ComparePage";
import { MapPage } from "./ui/MapPage";

const theme = createTheme({
  primaryColor: "teal",
  primaryShade: { light: 7, dark: 5 },
  // Neutral greys for the dark scheme, a little cooler and deeper than Mantine's.
  colors: {
    dark: ["#d4d7dd", "#aeb3bc", "#868c97", "#5f6570", "#3d424b", "#2c3038", "#22252c", "#1a1d22", "#14161a", "#0e0f12"],
  },
  defaultRadius: "md",
  radius: { xs: "4px", sm: "6px", md: "10px", lg: "14px", xl: "20px" },
  shadows: {
    xs: "0 1px 2px rgb(16 24 40 / 0.05)",
    sm: "0 1px 3px rgb(16 24 40 / 0.06), 0 4px 12px rgb(16 24 40 / 0.05)",
    md: "0 2px 6px rgb(16 24 40 / 0.06), 0 12px 28px rgb(16 24 40 / 0.08)",
  },
  fontFamily: "'Inter Variable', Inter, system-ui, -apple-system, 'Segoe UI', Roboto, sans-serif",
  fontFamilyMonospace: "ui-monospace, SFMono-Regular, Menlo, monospace",
  headings: { fontWeight: "650" },
  fontSmoothing: true,
  components: {
    Button: { defaultProps: { radius: "xl" } },
    Badge: { defaultProps: { radius: "xl" } },
    Paper: { defaultProps: { radius: "lg" } },
    Menu: { defaultProps: { radius: "lg", shadow: "md" } },
    Popover: { defaultProps: { radius: "lg", shadow: "md" } },
    Modal: { defaultProps: { radius: "lg", overlayProps: { backgroundOpacity: 0.35, blur: 4 } } },
    Tabs: { defaultProps: { variant: "pills", radius: "xl" } },
    Tooltip: { defaultProps: { openDelay: 300, withArrow: true } },
    ActionIcon: { defaultProps: { variant: "subtle", color: "gray" } },
    TextInput: { defaultProps: { radius: "md" } },
    Select: { defaultProps: { radius: "md" } },
  },
});

createRoot(document.getElementById("root")!).render(
  <StrictMode>
    <MantineProvider theme={theme} defaultColorScheme="auto">
      {comparing ? <ComparePage /> : mapOnly ? <MapPage /> : <App />}
    </MantineProvider>
  </StrictMode>,
);

// The comparison page reads pinned layers only: it opens no twin.
if (!comparing) void start();
followBuild(
  () => state.dirty && state.graph.nodes.length > 0,
  () => status("The editor was updated: it reloads once you save (or reload the page).", "bad"),
);
