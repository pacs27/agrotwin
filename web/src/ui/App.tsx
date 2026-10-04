// The page: a top bar, the palette on the left, the canvas over the map in the middle, the
// inspector on the right and a status line at the bottom.

import { AppShell, ScrollArea } from "@mantine/core";
import { useDisclosure } from "@mantine/hooks";
import { useStore } from "../store";
import { Inspector } from "./Inspector";
import { Palette } from "./Palette";
import { StatusBar } from "./StatusBar";
import { TopBar } from "./TopBar";
import { Workspace } from "./Workspace";

export function App() {
  const state = useStore();
  const [palette, togglePalette] = useDisclosure(false);
  const [inspector, toggleInspector] = useDisclosure(false);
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
        <ScrollArea h="100%" type="hover" scrollbarSize={8}>
          <Inspector state={state} />
        </ScrollArea>
      </AppShell.Aside>
      <AppShell.Footer>
        <StatusBar state={state} />
      </AppShell.Footer>
    </AppShell>
  );
}
