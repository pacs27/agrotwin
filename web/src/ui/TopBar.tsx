// The top bar: the brand and Home (everyone's flows), the twin's file (new, the twin open by name,
// its sync with the cloud and whether it is public, save, share), Run, the scenario on show, the
// colour scheme and, top right, one's agrotwin cloud account. On a narrow screen the buttons are
// icons and the occasional ones (Home, New, Plugins, colour scheme, the scenario) go in a ⋮ menu.

import {
  ActionIcon,
  Badge,
  Burger,
  Button,
  Divider,
  Group,
  Kbd,
  Menu,
  Modal,
  Select,
  Text,
  Tooltip,
  useComputedColorScheme,
  useMantineColorScheme,
} from "@mantine/core";
import { useMediaQuery } from "@mantine/hooks";
import { useEffect, useState } from "react";
import {
  IconBrandGoogleFilled,
  IconDeviceFloppy,
  IconDotsVertical,
  IconDownload,
  IconFilePlus,
  IconHome,
  IconHelp,
  IconLayoutSidebarRight,
  IconMoon,
  IconPlug,
  IconCpu,
  IconPlayerPlayFilled,
  IconPlayerStopFilled,
  IconSettings,
  IconSun,
} from "@tabler/icons-react";
import { signIn, useCloud } from "../cloud";
import { go as goTo, type HubPage } from "../route";
import { newBlank, onTwinPasted, openEmpty, openText, runAll, save, showScenario, status, stop, type State } from "../store";
import { CacheButton } from "./CacheButton";
import { CloudAccount, CloudSync } from "./CloudBar";
import { FlowsHub } from "./FlowsHub";
import { PluginsDialog } from "./PluginsDialog";
import { ResourcesDialog } from "./ResourcesDialog";
import { ShareMenu } from "./ShareMenu";
import { RunningButton } from "./RunningButton";
import { TutorialPage } from "./TutorialPage";
import { TwinPicker } from "./TwinPicker";

const TUTORIAL_SEEN = "agrotwin.tutorialSeen";

/** True until the tutorial button has been clicked once (per browser). */
function useTutorialNew(): [boolean, () => void] {
  const [fresh, setFresh] = useState(() => {
    try {
      return !localStorage.getItem(TUTORIAL_SEEN);
    } catch {
      return false;
    }
  });
  const seen = () => {
    setFresh(false);
    try {
      localStorage.setItem(TUTORIAL_SEEN, "1");
    } catch {
      /* storage blocked: the hint just shows again next time */
    }
  };
  return [fresh, seen];
}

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
  const [tutorialNew, tutorialSeen] = useTutorialNew();
  const [resources, setResources] = useState(false);
  // The flows hub is a page of its own, in the address (`?hub=explore`, route.ts).
  const openHub = (hub: HubPage) => goTo({ hub });
  const { setColorScheme } = useMantineColorScheme();
  const scheme = useComputedColorScheme("light");
  const scenarios = Object.keys(state.graph.scenarios ?? {});
  const careful = (title: string, go: () => void) =>
    state.graph.nodes.length && state.dirty ? setPending({ title, go }) : go();
  // With a folder, a blank twin opens in a tab of its own and the one left keeps its changes.
  const fresh = () => (state.twins ? void newBlank() : careful("Start an empty twin?", openEmpty));
  // ⌘V of a twin copied as text opens it, asking first like Open.
  useEffect(() => onTwinPasted((text) => careful("Open the pasted twin?", () => void openText(text, "the twin from the clipboard"))));
  const twins = state.twins;
  // Below md the side panels are drawers (the burger and the inspector button); below xs it is a phone.
  const narrow = useMediaQuery("(max-width: 62em)") ?? false;
  const phone = useMediaQuery("(max-width: 36em)") ?? false;
  const dark = scheme === "dark";
  // On a phone the wide "Sign in" button waits in the ⋮ menu; the avatar, once in, stays in the bar.
  const { configured, person } = useCloud();
  const signInLater = phone && configured && !person;
  const flipScheme = () => setColorScheme(dark ? "light" : "dark");
  const scenario = scenarios.length > 0 && (
    <Select
      size="xs"
      w={phone ? undefined : 170}
      aria-label="Scenario on show"
      leftSection={<Text size="xs" c="violet" fw={700}>⇄</Text>}
      data={[{ value: "", label: "Base twin" }, ...scenarios.map((s) => ({ value: s, label: s }))]}
      value={state.scenario ?? ""}
      onChange={(v) => showScenario(v || undefined)}
      allowDeselect={false}
      styles={state.scenario ? { input: { borderColor: "var(--mantine-color-violet-5)" } } : undefined}
    />
  );

  return (
    <Group h="100%" px={phone ? 8 : "md"} gap={phone ? 6 : "sm"} wrap="nowrap">
      <Burger opened={palette} onClick={togglePalette} hiddenFrom="md" size="sm" />
      <Group gap={10} wrap="nowrap" mr={4} visibleFrom="xs" style={{ flexShrink: 0 }}>
        <img src="/logo.svg" alt="" width={30} height={30} />
        <Text fw={700} size="lg" style={{ letterSpacing: "-0.02em" }} visibleFrom="md">
          <span style={{ color: "#4C9A2A" }}>agro</span>
          <span style={{ color: "#1F9E89" }}>twin</span>
        </Text>
      </Group>
      {!narrow && (
        <>
          <Tooltip label="Home: everyone's flows, to find, rate and open">
            <ActionIcon variant="subtle" color="gray" size="lg" onClick={() => openHub("explore")} aria-label="Home">
              <IconHome size={18} />
            </ActionIcon>
          </Tooltip>
          <Divider orientation="vertical" my={14} />
        </>
      )}

      <Group gap={4} wrap="nowrap" miw={0} style={{ flexShrink: 1 }}>
        {!narrow && (
          <Tooltip label={state.twins ? "A blank twin in a new tab" : "Start an empty twin"}>
            <Button variant="subtle" color="gray" size="compact-sm" leftSection={<IconFilePlus size={16} />} onClick={fresh}>
              New
            </Button>
          </Tooltip>
        )}
        {/* With a folder of twins, the twins open are the tabs over the canvas (RunTabs). */}
        {!state.twins && <TwinPicker state={state} careful={careful} />}
        {!phone && <CloudSync state={state} />}
        <Tooltip
          label={
            <>
              {state.twinFile ? `Save to ${twins ? `${twins.folder}/${twins.current}` : "the twin file"}, written canonically by the engine` : "Download the twin as field.twin.yaml"}{" "}
              <Kbd size="xs">{mod}</Kbd> <Kbd size="xs">S</Kbd>
            </>
          }
        >
          {narrow ? (
            <ActionIcon
              variant={state.dirty || state.copyOf ? "light" : "subtle"}
              color={state.dirty || state.copyOf ? "teal" : "gray"}
              size="lg"
              onClick={() => void save()}
              aria-label={state.twinFile ? "Save" : "Download"}
              style={{ flexShrink: 0 }}
            >
              {state.twinFile ? <IconDeviceFloppy size={18} /> : <IconDownload size={18} />}
            </ActionIcon>
          ) : (
            <Button
              variant={state.dirty || state.copyOf ? "light" : "subtle"}
              color={state.dirty || state.copyOf ? "teal" : "gray"}
              size="compact-sm"
              leftSection={state.twinFile ? <IconDeviceFloppy size={16} /> : <IconDownload size={16} />}
              onClick={() => void save()}
            >
              {state.twinFile ? "Save" : "Download"}
            </Button>
          )}
        </Tooltip>
        <ShareMenu state={state} compact={narrow} />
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

      <Group gap={phone ? 6 : "sm"} ml="auto" wrap="nowrap" style={{ flexShrink: 0 }}>
        {!phone && <RunningButton state={state} />}
        {!phone && <CacheButton busy={state.busy} compact={narrow} />}
        <Tooltip label="Compute every step; then click any box to see its result on the map">
          {phone ? (
            <ActionIcon
              variant="filled"
              size="lg"
              radius="xl"
              loading={state.busy}
              disabled={!state.graph.nodes.length}
              onClick={() => void runAll()}
              aria-label="Run"
            >
              <IconPlayerPlayFilled size={14} />
            </ActionIcon>
          ) : (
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
          )}
        </Tooltip>
        {state.busy && (
          <Tooltip label="Stop now: the server starts again and frees its memory; the twin stays as it is">
            {phone ? (
              <ActionIcon color="red" variant="light" size="lg" radius="xl" onClick={() => void stop()} aria-label="Stop">
                <IconPlayerStopFilled size={14} />
              </ActionIcon>
            ) : (
              <Button
                color="red"
                variant="light"
                leftSection={<IconPlayerStopFilled size={14} />}
                onClick={() => void stop()}
                radius="xl"
              >
                Stop
              </Button>
            )}
          </Tooltip>
        )}
        {!phone && scenario}
        {!narrow && (
          <Tooltip label="Tutorial: your first twin, step by step" opened={tutorialNew ? true : undefined} position="bottom">
            <ActionIcon
              size="lg"
              variant={tutorialNew ? "filled" : "subtle"}
              color={tutorialNew ? "blue" : "gray"}
              className={tutorialNew ? "tutorial-new" : undefined}
              onClick={() => {
                tutorialSeen();
                goTo({ page: "tutorial" });
              }}
              aria-label="Tutorial"
            >
              <IconHelp size={18} />
            </ActionIcon>
          </Tooltip>
        )}
        {!narrow && (
          <Menu position="bottom-end" width={260}>
            <Menu.Target>
              <ActionIcon size="lg" aria-label="Settings">
                <IconSettings size={18} />
              </ActionIcon>
            </Menu.Target>
            <Menu.Dropdown>
              <Menu.Item leftSection={<IconPlug size={16} />} onClick={() => setPlugins(true)}>
                Plugins
                <Text size="xs" c="dimmed">
                  Turn the steps of EPANET, AquaCrop... on or off
                </Text>
              </Menu.Item>
              <Menu.Item leftSection={<IconCpu size={16} />} onClick={() => setResources(true)}>
                Resources
                <Text size="xs" c="dimmed">
                  Cores and memory a run may use
                </Text>
              </Menu.Item>
              <Menu.Divider />
              <Menu.Item leftSection={dark ? <IconSun size={16} /> : <IconMoon size={16} />} onClick={flipScheme}>
                {dark ? "Light mode" : "Dark mode"}
              </Menu.Item>
            </Menu.Dropdown>
          </Menu>
        )}
        {narrow && (
          <ActionIcon size="lg" onClick={toggleInspector} aria-label="Inspector">
            <IconLayoutSidebarRight size={18} />
          </ActionIcon>
        )}
        {!signInLater && <CloudAccount onHub={openHub} />}
        {narrow && (
          <Menu position="bottom-end" shadow="md" width={240} keepMounted>
            <Menu.Target>
              <ActionIcon variant="subtle" color="gray" size="lg" aria-label="More">
                <IconDotsVertical size={18} />
              </ActionIcon>
            </Menu.Target>
            <Menu.Dropdown>
              {signInLater && (
                <>
                  <Menu.Item leftSection={<IconBrandGoogleFilled size={16} />} onClick={() => void signIn().catch((e) => status(`${(e as Error).message}`, "bad"))}>
                    Sign in to agrotwin cloud
                  </Menu.Item>
                  <Menu.Divider />
                </>
              )}
              <Menu.Item leftSection={<IconHome size={16} />} onClick={() => openHub("explore")}>
                Home: everyone's flows
              </Menu.Item>
              <Menu.Item leftSection={<IconFilePlus size={16} />} onClick={fresh}>
                New twin
              </Menu.Item>
              {phone && (
                <>
                  <Menu.Divider />
                  <Group px="sm" py={6}>
                    <CloudSync state={state} />
                  </Group>
                  {scenario && <div style={{ padding: "4px 12px 8px" }}>{scenario}</div>}
                </>
              )}
              <Menu.Divider />
              <Menu.Item leftSection={<IconHelp size={16} />} onClick={() => goTo({ page: "tutorial" })}>
                Tutorial
              </Menu.Item>
              <Menu.Item leftSection={<IconPlug size={16} />} onClick={() => setPlugins(true)}>
                Plugins
              </Menu.Item>
              <Menu.Item leftSection={<IconCpu size={16} />} onClick={() => setResources(true)}>
                Resources
              </Menu.Item>
              <Menu.Item leftSection={dark ? <IconSun size={16} /> : <IconMoon size={16} />} onClick={flipScheme}>
                {dark ? "Light mode" : "Dark mode"}
              </Menu.Item>
            </Menu.Dropdown>
          </Menu>
        )}
      </Group>

      <TutorialPage />
      <PluginsDialog opened={plugins} onClose={() => setPlugins(false)} />
      <ResourcesDialog opened={resources} onClose={() => setResources(false)} />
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
