// The page: a top bar, the palette on the left, the canvas over the map in the middle, a sidebar
// on the right with the selected node (Info) and what the debug nodes said (Debug), and a
// status line at the bottom.

import { AppShell, Badge, ScrollArea, Tabs } from "@mantine/core";
import { useEffect, useState } from "react";
import { useDisclosure } from "@mantine/hooks";
import { useStore } from "../store";
import { Inspector } from "./Inspector";
import { DebugTab } from "./Sides";
import { Palette } from "./Palette";
import { PickParam } from "./PickParam";
import { DropMenu } from "./DropMenu";
import { StatusBar } from "./StatusBar";
import { TopBar } from "./TopBar";
import { Workspace } from "./Workspace";

export function App() {
  const state = useStore();
  const [palette, togglePalette] = useDisclosure(false);
  const [inspector, toggleInspector] = useDisclosure(false);
  const [tab, setTab] = useState<string | null>("info");
  // The browser tab says what is open: `ndvi · agrotwin`.
  const open = state.file?.replace(/\.twin\.ya?ml$|\.ya?ml$/, "");
  useEffect(() => {
    document.title = open ? `${open}${state.dirty ? " •" : ""} · agrotwin` : "agrotwin editor";
  }, [open, state.dirty]);
  return (
    <AppShell
      header={{ height: 56 }}
      footer={{ height: 32 }}
      navbar={{ width: 264, breakpoint: "md", collapsed: { mobile: !palette } }}
      aside={{ width: 380, breakpoint: "md", collapsed: { mobile: !inspector } }}
      padding={0}
    >
      <AppShell.Header>
        <TopBar state={state} palette={palette} togglePalette={togglePalette.toggle} toggleInspector={toggleInspector.toggle} />
      </AppShell.Header>
      <AppShell.Navbar>
        <Palette state={state} />
      </AppShell.Navbar>
      <AppShell.Main className="main">
        <Workspace state={state} />
      </AppShell.Main>
      <AppShell.Aside>
        <Tabs value={tab} onChange={setTab} className="sidebar-tabs" keepMounted={false}>
          <Tabs.List grow>
            <Tabs.Tab value="info">Info</Tabs.Tab>
            <Tabs.Tab value="debug" rightSection={state.debugLog.length ? <Badge size="xs" variant="light" color="green">{state.debugLog.length}</Badge> : undefined}>
              Debug
            </Tabs.Tab>
          </Tabs.List>
          <Tabs.Panel value="info" className="sidebar-panel">
            <ScrollArea h="100%" type="hover" scrollbarSize={8}>
              <Inspector state={state} />
            </ScrollArea>
          </Tabs.Panel>
          <Tabs.Panel value="debug" className="sidebar-panel">
            <ScrollArea h="100%" type="hover" scrollbarSize={8}>
              <DebugTab state={state} />
            </ScrollArea>
          </Tabs.Panel>
        </Tabs>
      </AppShell.Aside>
      <AppShell.Footer>
        <StatusBar state={state} />
      </AppShell.Footer>
      <PickParam state={state} />
      <DropMenu state={state} />
    </AppShell>
  );
}
