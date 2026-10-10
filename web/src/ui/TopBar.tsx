// The top bar: the brand and Home (everyone's flows), the twin's file (new, the twin open by name,
// its sync with the cloud and whether it is public, save, share), Run, the scenario on show, the
// colour scheme and, top right, one's agrotwin cloud account.

import {
  ActionIcon,
  Badge,
  Burger,
  Button,
  Divider,
  Group,
  Kbd,
  Modal,
  Select,
  Text,
  Tooltip,
  useComputedColorScheme,
  useMantineColorScheme,
} from "@mantine/core";
import { useEffect, useState } from "react";
import {
  IconDeviceFloppy,
  IconDownload,
  IconFilePlus,
  IconHome,
  IconLayoutSidebarRight,
  IconMoon,
  IconPlug,
  IconPlayerPlayFilled,
  IconPlayerStopFilled,
  IconSun,
} from "@tabler/icons-react";
import { go as goTo, type HubPage } from "../route";
import { onTwinPasted, openEmpty, openText, runAll, save, showScenario, stop, type State } from "../store";
import { CloudAccount, CloudSync } from "./CloudBar";
import { FlowsHub } from "./FlowsHub";
import { PluginsDialog } from "./PluginsDialog";
import { ShareMenu } from "./ShareMenu";
import { TwinPicker } from "./TwinPicker";

const mod = navigator.platform.toLowerCase().includes("mac") ? "⌘" : "Ctrl";

interface Props {
  state: State;
  palette: boolean;
  togglePalette: () => void;
  toggleInspector: () => void;
}

export function TopBar({ state, palette, togglePalette, toggleInspector }: Props) {
  // What waits for "lose the changes?" (New, or opening another twin), when there are some.
  const [pending, setPending] = useState<{ title: string; go: () => void } | null>(null);
  const [plugins, setPlugins] = useState(false);
  // The flows hub is a page of its own, in the address (`?hub=explore`, route.ts).
  const openHub = (hub: HubPage) => goTo({ hub });
  const { setColorScheme } = useMantineColorScheme();
  const scheme = useComputedColorScheme("light");
  const scenarios = Object.keys(state.graph.scenarios ?? {});
  const careful = (title: string, go: () => void) =>
    state.graph.nodes.length && state.dirty ? setPending({ title, go }) : go();
  const fresh = () => careful("Start an empty twin?", openEmpty);
  // ⌘V of a twin copied as text opens it, asking first like Open.
  useEffect(() => onTwinPasted((text) => careful("Open the pasted twin?", () => void openText(text, "the twin from the clipboard"))));
  const twins = state.twins;

  return (
    <Group h="100%" px="md" gap="sm" wrap="nowrap">
      <Burger opened={palette} onClick={togglePalette} hiddenFrom="md" size="sm" />
      <Group gap={10} wrap="nowrap" mr={4}>
        <img src="/logo.svg" alt="" width={30} height={30} />
        <Text fw={700} size="lg" style={{ letterSpacing: "-0.02em" }} visibleFrom="xs">
          <span style={{ color: "#4C9A2A" }}>agro</span>
          <span style={{ color: "#1F9E89" }}>twin</span>
        </Text>
      </Group>
      <Tooltip label="Home: everyone's flows, to find, rate and open">
        <ActionIcon variant="subtle" color="gray" size="lg" onClick={() => openHub("explore")} aria-label="Home">
          <IconHome size={18} />
        </ActionIcon>
      </Tooltip>

      <Divider orientation="vertical" my={14} visibleFrom="sm" />

      <Group gap={4} wrap="nowrap">
        <Tooltip label="Start an empty twin">
          <Button variant="subtle" color="gray" size="compact-sm" leftSection={<IconFilePlus size={16} />} onClick={fresh}>
            New
          </Button>
        </Tooltip>
        <TwinPicker state={state} careful={careful} />
        <CloudSync state={state} />
        <Tooltip
          label={
            <>
              {state.twinFile ? `Save to ${twins ? `${twins.folder}/${twins.current}` : "the twin file"}, written canonically by the engine` : "Download the twin as field.twin.yaml"}{" "}
              <Kbd size="xs">{mod}</Kbd> <Kbd size="xs">S</Kbd>
            </>
          }
        >
          <Button
            variant={state.dirty || state.copyOf ? "light" : "subtle"}
            color={state.dirty || state.copyOf ? "teal" : "gray"}
            size="compact-sm"
            leftSection={state.twinFile ? <IconDeviceFloppy size={16} /> : <IconDownload size={16} />}
            onClick={() => void save()}
          >
            {state.twinFile ? "Save" : "Download"}
          </Button>
        </Tooltip>
        <ShareMenu state={state} />
        {state.copyOf && !state.dirty && (
          <Tooltip label={`The example ${state.copyOf.replace(/\.twin\.yaml$/, "")}, not one of your twins: change it freely; Save keeps it in ${twins?.folder ?? "your folder"} as ${twins?.current ?? "a twin"}`}>
            <Badge variant="dot" color="blue" size="sm" visibleFrom="sm">
              example, not saved
            </Badge>
          </Tooltip>
        )}
        {state.dirty && state.graph.nodes.length > 0 && (
          <Badge variant="dot" color="orange" size="sm" visibleFrom="sm">
            unsaved
          </Badge>
        )}
      </Group>

      <Group gap="sm" ml="auto" wrap="nowrap">
        <Tooltip label="Compute every step; then click any box to see its result on the map">
          <Button
            leftSection={<IconPlayerPlayFilled size={14} />}
            loading={state.busy}
            disabled={!state.graph.nodes.length}
            onClick={() => void runAll()}
            radius="xl"
            px="lg"
          >
            Run
          </Button>
        </Tooltip>
        {state.busy && (
          <Tooltip label="Stop now: the server starts again and frees its memory; the twin stays as it is">
            <Button
              color="red"
              variant="light"
              leftSection={<IconPlayerStopFilled size={14} />}
              onClick={() => void stop()}
              radius="xl"
            >
              Stop
            </Button>
          </Tooltip>
        )}
        {scenarios.length > 0 && (
          <Select
            size="xs"
            w={170}
            aria-label="Scenario on show"
            leftSection={<Text size="xs" c="violet" fw={700}>⇄</Text>}
            data={[{ value: "", label: "Base twin" }, ...scenarios.map((s) => ({ value: s, label: s }))]}
            value={state.scenario ?? ""}
            onChange={(v) => showScenario(v || undefined)}
            allowDeselect={false}
            styles={state.scenario ? { input: { borderColor: "var(--mantine-color-violet-5)" } } : undefined}
          />
        )}
          <ActionIcon size="lg" onClick={() => setPlugins(true)} aria-label="Plugins">
            <IconPlug size={18} />
          </ActionIcon>
        </Tooltip>
        <Tooltip label={scheme === "dark" ? "Light mode" : "Dark mode"}>
          <ActionIcon size="lg" onClick={() => setColorScheme(scheme === "dark" ? "light" : "dark")} aria-label="Colour scheme">
            {scheme === "dark" ? <IconSun size={18} /> : <IconMoon size={18} />}
          </ActionIcon>
        </Tooltip>
        <ActionIcon size="lg" hiddenFrom="md" onClick={toggleInspector} aria-label="Inspector">
          <IconLayoutSidebarRight size={18} />
        </ActionIcon>
        <CloudAccount onHub={openHub} />
      </Group>

      <PluginsDialog opened={plugins} onClose={() => setPlugins(false)} />
      <FlowsHub state={state} careful={careful} />
      <Modal opened={!!pending} onClose={() => setPending(null)} title={pending?.title} centered size="sm">
        <Text size="sm" c="dimmed">
          The changes since the last save are lost.
        </Text>
        <Group justify="flex-end" mt="lg">
          <Button variant="default" onClick={() => setPending(null)}>
            Keep editing
          </Button>
          <Button
            color="red"
            onClick={() => {
              pending?.go();
              setPending(null);
            }}
          >
            Lose them
          </Button>
        </Group>
      </Modal>
    </Group>
  );
}
