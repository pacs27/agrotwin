// Flows, in the top bar: the flows hub, a screen of its own over the editor, laid out like a
// model hub. "Explore" lists everyone's flows (HubHome: topics, tags, search, sort, the examples);
// "My twins" lays the twins of the folder beside one's copies in the cloud, to keep them in sync.
// A flow opens to its page (FlowPage: its card, its steps, its comments). Signing in with Google
// is only needed to keep, rate or comment; anyone may look and open. Every page is in the
// address (route.ts: `?hub=explore`, `?hub=mine`, `?flow=<id>`), to copy, paste and go back.

import {
  ActionIcon,
  Alert,
  Avatar,
  Badge,
  Box,
  Button,
  Card as Panel,
  Center,
  Code,
  Group,
  Loader,
  Menu,
  Modal,
  Stack,
  Text,
  TextInput,
  Title,
  Tooltip,
  UnstyledButton,
} from "@mantine/core";
import { useCallback, useEffect, useMemo, useState } from "react";
import {
  IconArrowLeft,
  IconBrandGoogleFilled,
  IconCheck,
  IconCloudDownload,
  IconCloudUpload,
  IconFolderOpen,
  IconLock,
  IconLogout,
  IconRefresh,
  IconSearch,
  IconStarFilled,
  IconWorld,
} from "@tabler/icons-react";
import { api } from "../api";
import {
  ago,
  change,
  findFlows,
  flowCard,
  flowText,
  freeName,
  localTwins,
  restore,
  signIn,
  signOut,
  syncRows,
  upload,
  useCloud,
  type Card,
  type Person,
  type SyncRow,
} from "../cloud";
import { listTwins, openExample, openTwin, status, type State } from "../store";
import { go, tweak, useRoute } from "../route";
import { summaryOf } from "../markdown";
import { FlowPage } from "./FlowPage";
import { HubHome } from "./HubHome";

interface Props {
  state: State;
  /** Asks "lose the changes?" first when the twin open has some. */
  careful: (title: string, go: () => void) => void;
}

function said(e: unknown): void {
  status(`Flows: ${e instanceof Error ? e.message : String(e)}`, "bad");
}

export function FlowsHub({ state, careful }: Props) {
  const { configured, person } = useCloud();
  const route = useRoute();
  const opened = !!(route.hub || route.flow);
  const tab = route.hub ?? "explore";
  const q = route.q ?? "";
  const [rows, setRows] = useState<SyncRow[]>();
  const [texts, setTexts] = useState<Record<string, string>>({});
  const [busy, setBusy] = useState(false);
  // The flow whose page is open (`?flow=<id>`): the card clicked, or fetched for a link.
  const [card, setCard] = useState<Card | null>(null);
  const shown = route.flow && card?.id === route.flow ? card : null;
  useEffect(() => {
    if (!route.flow || !configured || card?.id === route.flow) return;
    let live = true;
    flowCard(route.flow)
      .then((c) => {
        if (!live) return;
        if (c) setCard(c);
        else {
          status("Flows: no such flow, or it is private.", "bad");
          go({ hub: "explore" }, true);
        }
      })
      .catch(said);
    return () => {
      live = false;
    };
  }, [route.flow, configured, card?.id]);

  const reload = useCallback(async () => {
    if (tab !== "mine") return;
    setBusy(true);
    try {
      const [{ texts, shas }, mine] = await Promise.all([localTwins(), configured && person ? findFlows("", "mine", "name") : []]);
      setTexts(texts);
      setRows(syncRows(shas, mine));
    } catch (e) {
      said(e);
    } finally {
      setBusy(false);
    }
  }, [configured, tab, person]);

  useEffect(() => {
    if (opened && !shown) void reload();
  }, [opened, shown, reload]);
  useEffect(() => {
    if (opened) void listTwins();
  }, [opened]);
  const close = () => go({});
  const page = (hub: "explore" | "mine") => go({ hub });

  /** Opens a twin of the folder in the editor. */
  const openLocal = (file: string, name: string) => careful(`Open ${name}?`, () => void openTwin(file).then(close));

  /** Opens an example that comes with agrotwin, as a new twin of the folder. */
  const openStarter = (name: string) => careful("Open this example?", () => void openExample(name).then(close));

  /** Opens a flow of the cloud: one's own from its file when the folder has it; else its text
   * written into the folder (under a name no twin has, when it is someone else's) and opened. */
  const openFlow = async (card: Card) => {
    const files = state.twins?.files ?? Object.keys(texts);
    const own = card.owner === person?.id;
    if (own && files.includes(`${card.name}.twin.yaml`)) return openLocal(`${card.name}.twin.yaml`, card.name);
    try {
      const text = await flowText(card.id);
      const name = own ? card.name : freeName(card.name, files);
      careful(`Open ${card.name}?`, () =>
        void (async () => {
          const made = await api.writeTwin(name, text);
          await listTwins();
          await openTwin(made.name);
          status(`${card.name} is now ${made.name} in ${made.folder}: change it freely.`, "ok");
          close();
        })().catch(said),
      );
    } catch (e) {
      said(e);
    }
  };

  /** Goes back to version `n` of one's flow: in the cloud, and in the twin of the folder when it is
   * there (else its next save would send the newer text up again); the twin open is read again. */
  const restoreFlow = async (card: Card, n: number) => {
    const version = await restore(card.id, n);
    const file = `${card.name}.twin.yaml`;
    if (!(state.twins?.files ?? Object.keys(texts)).includes(file)) {
      status(`${card.name} is back at v${n} in the cloud (saved as v${version}).`, "ok");
      return;
    }
    const text = await flowText(card.id);
    const made = await api.writeTwin(card.name, text, true);
    if (made.text !== text) await upload(card.name, made.text, { ...card, version });
    await listTwins();
    status(`${card.name} is back at v${n}, in the cloud and in your folder.`, "ok");
    if (state.twins?.current === file) careful(`Read ${card.name} again?`, () => void openTwin(file).catch(said));
  };

  const mineFiltered = useMemo(() => {
    const words = q.toLowerCase().split(/\s+/).filter(Boolean);
    return rows?.filter((r) => words.every((w) => `${r.name} ${r.card?.about ?? ""}`.toLowerCase().includes(w)));
  }, [rows, q]);

  const show = (card: Card) => {
    setCard(card);
    go({ flow: card.id });
    document.querySelector(".hub-body")?.scrollTo({ top: 0 });
  };

  return (
    <Modal
      opened={opened}
      onClose={close}
      fullScreen
      withCloseButton={false}
      padding={0}
      transitionProps={{ transition: "fade", duration: 150 }}
      styles={{ body: { height: "100%", display: "flex", flexDirection: "column" } }}
    >
      <Group className="hub-bar" px="md" h={60} justify="space-between" wrap="nowrap">
        <Group gap="sm" wrap="nowrap">
          <Tooltip label="Back to the editor (Esc)">
            <Button variant="subtle" color="gray" leftSection={<IconArrowLeft size={16} />} onClick={close} px={8}>
              Editor
            </Button>
          </Tooltip>
          <UnstyledButton
            onClick={() => page("explore")}
          >
            <Group gap={8} wrap="nowrap">
              <img src="/logo.svg" alt="" width={26} height={26} />
              <Text fw={700} size="lg" visibleFrom="xs" style={{ letterSpacing: "-0.02em" }}>
                <span style={{ color: "#4C9A2A" }}>agro</span>
                <span style={{ color: "#1F9E89" }}>twin</span> <span style={{ fontWeight: 500 }}>flows</span>
              </Text>
            </Group>
          </UnstyledButton>
        </Group>
        <Group gap={4} wrap="nowrap" style={{ flex: 1 }} ml="lg">
          {(
            [
              ["explore", <IconWorld key="i" size={17} />, "Explore"],
              ["mine", <IconCloudUpload key="i" size={17} />, "My twins"],
            ] as const
          ).map(([value, icon, text]) => (
            <UnstyledButton
              key={value}
              className="hub-nav"
              data-active={(!route.flow && tab === value) || undefined}
              onClick={() => page(value)}
            >
              {icon}
              {text}
            </UnstyledButton>
          ))}
        </Group>
        {configured ? <Account person={person} /> : <span style={{ width: 120 }} />}
      </Group>

      <div className="hub-body">
        {configured === undefined ? (
          <Center h="60vh">
            <Loader />
          </Center>
        ) : route.flow && configured ? (
          shown ? (
            <FlowPage key={shown.id} card={shown} person={person} onBack={() => page("explore")} onOpen={openFlow} onChanged={setCard} onRestore={restoreFlow} />
          ) : (
            <Center h="60vh">
              <Loader />
            </Center>
          )
        ) : (
          <Box maw={1280} mx="auto" px={{ base: "md", sm: "xl" }} py="xl">
            {tab === "explore" ? (
              <HubHome
                online={!!configured}
                examples={state.twins?.examples ?? []}
                onShow={show}
                onExample={openStarter}
                notSetUp={<NotSetUp />}
              />
            ) : (
              <Stack gap="lg">
                <Group justify="space-between" align="flex-end">
                  <div>
                    <Title order={2} fz={22}>
                      My twins
                    </Title>
                    <Text c="dimmed" size="sm">
                      The twins of {state.twins?.folder ?? "your folder"}, beside your copies in the cloud.
                    </Text>
                  </div>
                  <Group gap="xs">
                    <TextInput
                      w={260}
                      leftSection={<IconSearch size={16} />}
                      placeholder="Search my twins"
                      value={q}
                      onChange={(e) => tweak({ q: e.currentTarget.value })}
                    />
                    <Tooltip label="Look again">
                      <ActionIcon variant="default" size="lg" onClick={() => void reload()} loading={busy} aria-label="Refresh">
                        <IconRefresh size={18} />
                      </ActionIcon>
                    </Tooltip>
                  </Group>
                </Group>
                {!configured && <NotSetUp />}
                <Mine
                  rows={mineFiltered}
                  texts={texts}
                  person={configured ? person : null}
                  online={!!configured}
                  busy={busy}
                  onShow={show}
                  onOpenLocal={openLocal}
                  reload={reload}
                />
              </Stack>
            )}
          </Box>
        )}
      </div>
    </Modal>
  );
}

function NotSetUp() {
  return (
    <Alert color="gray" variant="light" radius="lg" icon={<IconWorld size={20} />} title="The flows hub is off here">
      <Text size="sm">
        Everyone's flows, ratings and comments come from the hub. Turn it on in a terminal with <Code>agrotwin cloud enable</Code>{" "}
        (<Code>just cloud enable</Code> in a checkout) and reload this page. The examples below work without it.
      </Text>
    </Alert>
  );
}

function Account({ person }: { person: Person | null }) {
  if (!person)
    return (
      <Tooltip label="Optional: to keep your twins in the cloud, rate and comment">
        <Button variant="default" leftSection={<IconBrandGoogleFilled size={16} />} onClick={() => void signIn().catch(said)}>
          Sign in with Google
        </Button>
      </Tooltip>
    );
  return (
    <Menu position="bottom-end" shadow="md">
      <Menu.Target>
        <UnstyledButton aria-label="Account">
          <Group gap={8} wrap="nowrap">
            <Avatar src={person.avatar} alt={person.name} radius="xl" size={32}>
              {person.name.slice(0, 1).toUpperCase()}
            </Avatar>
            <Text size="sm" visibleFrom="md" maw={140} truncate>
              {person.name}
            </Text>
          </Group>
        </UnstyledButton>
      </Menu.Target>
      <Menu.Dropdown>
        <Menu.Label>{person.name}</Menu.Label>
        <Menu.Item leftSection={<IconLogout size={16} />} onClick={() => void signOut().catch(said)}>
          Sign out
        </Menu.Item>
      </Menu.Dropdown>
    </Menu>
  );
}

function Stars({ card }: { card: Card }) {
  if (!card.ratings)
    return (
      <Text size="xs" c="dimmed">
        No ratings yet
      </Text>
    );
  return (
    <Group gap={4} wrap="nowrap">
      <IconStarFilled size={14} color="var(--mantine-color-yellow-5)" />
      <Text size="xs" fw={600}>
        {card.stars.toFixed(1)}
      </Text>
      <Text size="xs" c="dimmed">
        ({card.ratings})
      </Text>
    </Group>
  );
}

function Shown({ visibility }: { visibility: Card["visibility"] }) {
  return visibility === "public" ? (
    <Badge size="xs" variant="light" color="teal" leftSection={<IconWorld size={10} />}>
      public
    </Badge>
  ) : (
    <Badge size="xs" variant="light" color="gray" leftSection={<IconLock size={10} />}>
      private
    </Badge>
  );
}

const SYNC: Record<SyncRow["state"], { label: string; color: string; help: string }> = {
  here: { label: "Only on this computer", color: "gray", help: "Not in the cloud yet" },
  cloud: { label: "Only in the cloud", color: "blue", help: "Not in your folder: Get brings it" },
  same: { label: "In sync", color: "teal", help: "The same here and in the cloud" },
  changed: { label: "Changed", color: "orange", help: "This computer and the cloud differ: keep one of them" },
};

interface MineProps {
  rows?: SyncRow[];
  texts: Record<string, string>;
  person: Person | null;
  /** Whether there is a hub to sync with. */
  online: boolean;
  busy: boolean;
  onShow: (c: Card) => void;
  onOpenLocal: (file: string, name: string) => void;
  reload: () => Promise<void>;
}

function Mine({ rows, texts, person, online, busy, onShow, onOpenLocal, reload }: MineProps) {
  const [working, setWorking] = useState<string>();

  const act = async (what: string, go: () => Promise<unknown>) => {
    setWorking(what);
    try {
      await go();
    } catch (e) {
      said(e);
    } finally {
      setWorking(undefined);
      await reload();
    }
  };
  const put = (row: SyncRow) => upload(row.name, texts[row.file!], row.card);
  const get = async (row: SyncRow) => {
    const text = await flowText(row.card!.id);
    const made = await api.writeTwin(row.name, text, row.state === "changed");
    // The folder keeps the twin as the engine writes it: the cloud gets that too, so both are the same.
    if (made.text !== text) await upload(row.name, made.text, row.card);
    await listTwins();
  };
  const syncAll = () =>
    act("all", async () => {
      const todo = rows?.filter((r) => r.state === "here" || r.state === "cloud") ?? [];
      const failed: string[] = [];
      for (const row of todo) {
        try {
          await (row.state === "here" ? put(row) : get(row));
        } catch (e) {
          failed.push(`${row.name} (${e instanceof Error ? e.message : String(e)})`);
        }
      }
      const changed = rows?.filter((r) => r.state === "changed").length ?? 0;
      const done = todo.length - failed.length;
      const parts = [`Synced ${done} twin${done === 1 ? "" : "s"}`];
      if (changed) parts.push(`${changed} changed on both sides: choose for each`);
      if (failed.length) parts.push(`not synced: ${failed.join(", ")}`);
      status(`${parts.join("; ")}.`, failed.length ? "bad" : "ok");
    });

  if (!rows) return <Center h="50vh">{busy && <Loader />}</Center>;
  const pending = rows.filter((r) => r.state === "here" || r.state === "cloud").length;

  return (
    <Stack gap="sm">
      {!online ? null : !person ? (
        <Alert color="blue" variant="light" icon={<IconCloudUpload size={18} />}>
          These are the twins of your folder. Sign in with Google to keep them in the cloud (private
          unless you make them public) and have them on any computer.
        </Alert>
      ) : (
        <Group justify="space-between">
          <Text size="sm" c="dimmed">
            New twins go up private: make one public on its page, or with the lock.
          </Text>
          <Button
            leftSection={<IconRefresh size={16} />}
            onClick={() => void syncAll()}
            loading={working === "all"}
            disabled={!pending}
          >
            Sync all{pending ? ` (${pending})` : ""}
          </Button>
        </Group>
      )}
      {!rows.length && (
        <Center h="30vh">
          <Text c="dimmed">No twins here or in the cloud yet.</Text>
        </Center>
      )}
      <div style={{ maxHeight: "58vh", overflowY: "auto" }}>
        <Stack gap={6}>
          {rows.map((row) => {
            const sync = SYNC[row.state];
            const card = row.card;
            const busyRow = working === row.name || working === "all";
            return (
              <Panel key={row.name} withBorder radius="md" padding="xs" px="md">
                <Group justify="space-between" wrap="nowrap">
                  <UnstyledButton
                    onClick={() => (card ? onShow(card) : row.file && onOpenLocal(row.file, row.name))}
                    style={{ minWidth: 0, flex: 1, display: "block" }}
                  >
                    <Group gap="sm" wrap="nowrap">
                      <Text fw={600} truncate>
                        {row.name}
                      </Text>
                      <Tooltip label={sync.help}>
                        <Badge size="sm" variant="dot" color={sync.color}>
                          {sync.label}
                        </Badge>
                      </Tooltip>
                      {card && <Shown visibility={card.visibility} />}
                      {card && <Stars card={card} />}
                    </Group>
                    {card && (
                      <Text size="xs" c="dimmed" truncate>
                        {summaryOf(card.about) || "No card yet"} · changed {ago(card.updated_at)}
                      </Text>
                    )}
                  </UnstyledButton>
                  <Group gap={6} wrap="nowrap" style={{ flexShrink: 0 }}>
                    {person && card && (
                      <Tooltip label={card.visibility === "public" ? "Public: anyone finds it. Make it private" : "Private: only you. Make it public"}>
                        <ActionIcon
                          variant="subtle"
                          color={card.visibility === "public" ? "teal" : "gray"}
                          onClick={() =>
                            void act(row.name, () => change(card.id, { visibility: card.visibility === "public" ? "private" : "public" }))
                          }
                          aria-label="Public or private"
                        >
                          {card.visibility === "public" ? <IconWorld size={18} /> : <IconLock size={18} />}
                        </ActionIcon>
                      </Tooltip>
                    )}
                    {row.file && (
                      <Tooltip label="Open it in the editor">
                        <ActionIcon variant="subtle" color="gray" onClick={() => onOpenLocal(row.file!, row.name)} aria-label="Open">
                          <IconFolderOpen size={18} />
                        </ActionIcon>
                      </Tooltip>
                    )}
                    {row.state === "same" && (
                      <IconCheck size={18} color="var(--mantine-color-teal-6)" aria-label="In sync" />
                    )}
                    {person && (row.state === "here" || row.state === "changed") && (
                      <Tooltip label={row.state === "changed" ? "Keep this computer's: the cloud gets it" : "Keep it in the cloud (private)"}>
                        <Button
                          size="compact-sm"
                          variant="light"
                          leftSection={<IconCloudUpload size={16} />}
                          loading={busyRow}
                          onClick={() => void act(row.name, () => put(row))}
                        >
                          Upload
                        </Button>
                      </Tooltip>
                    )}
                    {person && (row.state === "cloud" || row.state === "changed") && (
                      <Tooltip label={row.state === "changed" ? "Keep the cloud's: it writes over the file here" : "Bring it to your folder"}>
                        <Button
                          size="compact-sm"
                          variant="light"
                          color={row.state === "changed" ? "orange" : "blue"}
                          leftSection={<IconCloudDownload size={16} />}
                          loading={busyRow}
                          onClick={() => void act(row.name, () => get(row))}
                        >
                          Get
                        </Button>
                      </Tooltip>
                    )}
                  </Group>
                </Group>
              </Panel>
            );
          })}
        </Stack>
      </div>
    </Stack>
  );
}
