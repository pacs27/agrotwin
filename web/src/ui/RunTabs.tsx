// The tabs over the canvas, as the files open in an editor: one per twin or run opened (kept in this
// browser) and one per twin or run running (`GET /api/running`). Every tab open runs, saved: its
// endpoints answer on the port the twins share, its inputs are read and its triggers fire; the
// cross closes the tab and stops it. A twin opened again is a copy: a new run of it, named in a
// dialog (`<twin>_copy` first; no two runs or twins share a name). A click shows that twin (and
// that run) on the canvas and the map; the dot says whether it runs, orange when something of it
// does not (a path another twin answers). Closing a tab asks first: it stops what the tab runs. A right click has the rest (triggers, rename, copy,
// a new run, delete); a double click renames. The plus opens a blank twin, a file, a pasted twin,
// the twins of the folder (one open already shows its tab) and the examples.

import { ActionIcon, Box, Button, Group, Menu, Modal, Text, TextInput, Tooltip, UnstyledButton } from "@mantine/core";
import { IconBell, IconBellOff, IconCopyPlus, IconMapPlus, IconPencil, IconPlus, IconPoint, IconTrash, IconWorld, IconX } from "@tabler/icons-react";
import { useEffect, useRef, useState } from "react";
import { api, ApiError, type RunningTwin } from "../api";
import { deleteRun, dropDraft, editRun, hasChanges, hasDraft, newBlank, newRun, onDisk, openCopy, openEmpty, openTwin, renameRun, renameTwin, reopen, setRunningTwins, showRun, status, type State } from "../store";
import { TwinPicker } from "./TwinPicker";

const bare = (f: string) => f.replace(/\.twin\.ya?ml$/, "");
const OPEN = "agrotwin.tabs";

/** A tab: the twin file it shows and the run (if one). */
interface Tab {
  twin: string;
  run?: string;
}

const keyOf = (t: Tab) => (t.run ? `runs/${t.run}` : t.twin);
const titleOf = (t: Tab) => (t.run ? `${bare(t.twin)} · ${t.run}` : bare(t.twin));

function remembered(): Tab[] {
  try {
    const v = JSON.parse(localStorage.getItem(OPEN) ?? "[]");
    return Array.isArray(v) ? v.filter((t) => typeof t?.twin === "string") : [];
  } catch {
    return [];
  }
}

function remember(tabs: Tab[]): void {
  try {
    localStorage.setItem(OPEN, JSON.stringify(tabs));
  } catch {
    // Only a convenience.
  }
}

export function RunTabs({ state }: { state: State }) {
  const [live, setLive] = useState<RunningTwin[] | null>(null);
  const [opened, setOpened] = useState<Tab[]>(remembered);
  const [busy, setBusy] = useState(false);
  const [menuFor, setMenuFor] = useState<string | null>(null);
  const [renaming, setRenaming] = useState<{ key: string; name: string } | null>(null);
  // What waits for "lose the changes?" before another twin opens.
  const [pending, setPending] = useState<{ title: string; go: () => void } | null>(null);
  // The tab whose close waits for "stop it?".
  const [closing, setClosing] = useState<Tab | null>(null);
  // The twin (and the run whose values it starts from) a copy is being named for.
  const [copying, setCopying] = useState<Tab | null>(null);
  // The twin a new run is being named for.
  const [runFor, setRunFor] = useState<string | null>(null);
  const careful = (title: string, go: () => void) => (state.graph.nodes.length && state.dirty ? setPending({ title, go }) : go());

  // The tabs asked to run already: each is asked once, not again at every refresh when it fails.
  const asked = useRef(new Set<string>());
  const known = (twins: RunningTwin[]) => {
    setLive(twins);
    setRunningTwins(twins);
  };
  const refresh = () =>
    api.running().then(
      (r) => known(r.twins),
      () => setLive(null),
    );
  // Twins are started and stopped from other places too (another window, a terminal).
  useEffect(() => {
    void refresh();
    const timer = setInterval(() => void refresh(), 5000);
    return () => clearInterval(timer);
  }, [state.file, state.run]);

  const current: Tab | undefined = state.twinFile && state.file ? { twin: state.file, run: state.run } : undefined;
  // What is on show is a tab until it is closed.
  useEffect(() => {
    if (!current || opened.some((t) => keyOf(t) === keyOf(current))) return;
    const next = [...opened, current];
    setOpened(next);
    remember(next);
  }, [current?.twin, current?.run]);

  const files = new Set(state.twins?.files ?? []);
  const runs = new Set((state.runs ?? []).map((r) => r.name));
  /** Whether tab `t` is saved, so it can run: a twin file of the folder, or a run of one. */
  const saved = (t: Tab) => onDisk(t.twin) && (!t.run || runs.has(t.run));
  // Every tab open runs: one saved and not running yet is started.
  useEffect(() => {
    if (live === null) return;
    const waiting = opened.filter((t) => saved(t) && !live.some((l) => l.file === keyOf(t)) && !asked.current.has(keyOf(t)));
    for (const t of waiting) {
      asked.current.add(keyOf(t));
      api.setRunning(keyOf(t), true).then(
        (r) => known(r.twins),
        (e) => status(`${titleOf(t)} does not run: ${e instanceof ApiError ? e.error.detail : String(e)}`, "bad"),
      );
    }
  }, [live, opened, state.twins?.files, state.runs, state.dirty]);

  if (live === null || !state.twins) return null;
  const liveOf = (t: Tab) => live.find((l) => l.file === keyOf(t));
  // The tabs opened, then those running that were not; a tab of a twin or run gone is dropped.
  const tabs: Tab[] = [...opened];
  for (const l of live) {
    const t: Tab | undefined = l.run ? (l.twin ? { twin: l.twin, run: l.run } : undefined) : { twin: l.file };
    if (t && !tabs.some((o) => keyOf(o) === keyOf(t))) tabs.push(t);
  }
  // A new twin not saved yet keeps its tab while it has changes waiting for it.
  const shown = tabs.filter(
    (t) => (current && keyOf(t) === keyOf(current)) || liveOf(t) || (!t.run && hasDraft(t.twin)) || (files.has(t.twin) && (!t.run || state.runs === undefined || runs.has(t.run))),
  );
  const set = (next: Tab[]) => {
    setOpened(next);
    remember(next);
  };

  /** Shows tab `t` at once (what is unsaved of the twin open is lost). */
  const goNow = (t: Tab) => {
    if (t.twin === state.file) return showRun(t.run);
    // The run to show once the twin is open, as a link would ask for it.
    const url = new URL(location.href);
    if (t.run) url.searchParams.set("run", t.run);
    else url.searchParams.delete("run");
    window.history.replaceState(null, "", url);
    void reopen(t.twin);
  };

  const go = (t: Tab) => {
    if (current && keyOf(t) === keyOf(current)) return;
    // The changes of the twin left are kept for its tab (`openTwin`): nothing to ask.
    goNow(t);
  };

  const stopRunning = async (t: Tab) => {
    setBusy(true);
    try {
      known((await api.setRunning(keyOf(t), false)).twins);
      return true;
    } catch (e) {
      status(e instanceof ApiError ? e.error.detail : String(e), "bad");
      return false;
    } finally {
      setBusy(false);
    }
  };

  /** Closes a tab, stopping what it runs; the one on show gives way to its neighbour. */
  const close = async (t: Tab) => {
    const mine = !!current && keyOf(t) === keyOf(current);
    const drop = async () => {
      // Out of the tabs first, so it is not started again while it stops.
      const at = shown.findIndex((o) => keyOf(o) === keyOf(t));
      set(opened.filter((o) => keyOf(o) !== keyOf(t)));
      asked.current.delete(keyOf(t));
      // The changes kept for its twin go with the last tab of it.
      if (!shown.some((o) => o.twin === t.twin && keyOf(o) !== keyOf(t))) dropDraft(t.twin);
      if (liveOf(t) && !(await stopRunning(t))) return;
      if (!mine) return;
      const next = shown[at + 1] ?? shown[at - 1];
      if (next) goNow(next);
      else openEmpty();
    };
    await drop();
  };
  const closingMine = !!closing && !!current && keyOf(closing) === keyOf(current);
  const closingLast = !!closing && !shown.some((o) => o.twin === closing.twin && keyOf(o) !== keyOf(closing));
  const closingLoses = (closingMine && state.dirty && state.graph.nodes.length > 0) || (!closingMine && closingLast && hasChanges(closing.twin));

  const rename = async () => {
    if (!renaming) return;
    const { key, name } = renaming;
    setRenaming(null);
    const t = shown.find((o) => keyOf(o) === key);
    if (!t || !name.trim() || name.trim() === (t.run ?? bare(t.twin))) return;
    if (t.run) {
      const to = await renameRun(t.run, name.trim());
      if (to) set(opened.map((o) => (keyOf(o) === key ? { ...o, run: to } : o)));
    } else {
      const to = await renameTwin(name.trim(), t.twin);
      if (to) set(opened.map((o) => (o.twin === t.twin ? { ...o, twin: to } : o)));
    }
  };

  return (
    <Box className="run-tabs" role="tablist" aria-label="Twins and runs open">
      {shown.map((t) => {
        const key = keyOf(t);
        const active = !!current && key === keyOf(current);
        const l = liveOf(t);
        const colour = !l ? "gray" : !l.running ? "red" : l.error ? "orange" : "teal";
        const tip = !l
          ? saved(t)
            ? "Starting…"
            : "Not saved: it runs once Save writes it"
          : l.running
            ? `Running on :${l.port}${l.tunnel?.url ? `, public at ${l.tunnel.url}` : ""}${l.error ? `. ${l.error}` : ""}`
            : `Not running: ${l.error ?? "stopped"}`;
        const entry = t.run ? state.runs?.find((r) => r.name === t.run) : undefined;
        return (
          <Menu key={key} opened={menuFor === key} onChange={(o) => !o && setMenuFor(null)} position="bottom-start" withinPortal>
            <Menu.Target>
              <UnstyledButton
                role="tab"
                aria-selected={active}
                className={`run-tab${active ? " active" : ""}`}
                onClick={() => go(t)}
                onDoubleClick={() => setRenaming({ key, name: t.run ?? bare(t.twin) })}
                onContextMenu={(e) => {
                  e.preventDefault();
                  setMenuFor(key);
                }}
              >
                <Group gap={6} wrap="nowrap">
                  <Tooltip label={tip} openDelay={400}>
                    {l?.tunnel?.url ? (
                      <IconWorld size={13} color={`var(--mantine-color-${colour}-6)`} />
                    ) : (
                      <IconPoint size={13} fill={l?.running ? `var(--mantine-color-${colour}-6)` : "none"} color={`var(--mantine-color-${colour}-6)`} />
                    )}
                  </Tooltip>
                  {renaming?.key === key ? (
                    <TextInput
                      size="xs"
                      w={140}
                      autoFocus
                      value={renaming.name}
                      onClick={(e) => e.stopPropagation()}
                      onFocus={(e) => e.currentTarget.select()}
                      onChange={(e) => setRenaming({ key, name: e.currentTarget.value })}
                      onKeyDown={(e) => {
                        e.stopPropagation();
                        if (e.key === "Enter") void rename();
                        if (e.key === "Escape") setRenaming(null);
                      }}
                      onBlur={() => void rename()}
                      aria-label={`New name for ${titleOf(t)}`}
                    />
                  ) : (
                    <Text size="xs" truncate="end" maw={220}>
                      {bare(t.twin)}
                      {t.run && (
                        <Text span size="xs" c="grape" fw={600}>
                          {" · "}
                          {t.run}
                        </Text>
                      )}
                    </Text>
                  )}
                  {active && state.dirty && state.graph.nodes.length > 0 && (
                    <Tooltip label="Not saved: Save writes it" openDelay={400}>
                      <Box className="run-tab-dirty" aria-label="Not saved" />
                    </Tooltip>
                  )}
                  <ActionIcon
                    component="span"
                    size={16}
                    variant="subtle"
                    color="gray"
                    className={`run-tab-close${active && state.dirty && state.graph.nodes.length > 0 ? " dirty" : ""}`}
                    aria-label={`Close ${titleOf(t)}`}
                    onClick={(e: React.MouseEvent) => {
                      e.stopPropagation();
                      if (!busy) setClosing(t);
                    }}
                  >
                    <IconX size={12} />
                  </ActionIcon>
                </Group>
              </UnstyledButton>
            </Menu.Target>
            <Menu.Dropdown>
              <Menu.Label>{titleOf(t)}</Menu.Label>
              {t.run && (
                <Menu.Item
                  leftSection={entry?.triggers === false ? <IconBell size={14} /> : <IconBellOff size={14} />}
                  onClick={() => void editRun(t.run!, { triggers: entry?.triggers === false })}
                >
                  {entry?.triggers === false ? "Triggers on" : "Triggers off"}
                </Menu.Item>
              )}
              <Menu.Item leftSection={<IconPencil size={14} />} onClick={() => setRenaming({ key, name: t.run ?? bare(t.twin) })}>
                Rename
              </Menu.Item>
              <Menu.Item leftSection={<IconCopyPlus size={14} />} onClick={() => setCopying({ twin: t.twin })}>
                Duplicate (a new twin)
              </Menu.Item>
              {saved(t) && (
                <Menu.Item leftSection={<IconMapPlus size={14} />} onClick={() => setRunFor(t.twin)}>
                  New run (another field)
                </Menu.Item>
              )}
              {t.run && (
                <>
                  <Menu.Divider />
                  <Menu.Item
                    leftSection={<IconTrash size={14} />}
                    color="red"
                    onClick={() => {
                      set(opened.filter((o) => keyOf(o) !== key));
                      void deleteRun(t.run!);
                    }}
                  >
                    Delete the run, readings and all
                  </Menu.Item>
                </>
              )}
            </Menu.Dropdown>
          </Menu>
        );
      })}
      <TwinPicker
        state={state}
        careful={careful}
        target={(toggle) => (
          <Tooltip label="New tab: a blank twin, one of yours or an example" openDelay={400}>
            <ActionIcon variant="subtle" color="gray" size="md" m={4} onClick={toggle} aria-label="New tab">
              <IconPlus size={15} />
            </ActionIcon>
          </Tooltip>
        )}
        blank={() => void newBlank()}
        again={(f) => {
          const t = shown.find((o) => o.twin === f && !o.run);
          if (!t) return false;
          go(t);
          return true;
        }}
      />
      {runFor && <NewRun twin={runFor} state={state} close={() => setRunFor(null)} />}
      {copying && <CopyModal tab={copying} state={state} close={() => setCopying(null)} />}
      <Modal opened={!!closing} onClose={() => setClosing(null)} title={closing ? `Close ${titleOf(closing)}?` : undefined} centered size="sm">
        <Text size="sm" c="dimmed">
          {closing && liveOf(closing)
            ? "It stops running: its URLs no longer answer, its readings are not taken and its triggers do not fire until it is opened again."
            : "Its tab closes; the file stays in the folder."}
          {closingLoses && " The changes since the last save are lost."}
        </Text>
        <Group justify="flex-end" mt="lg">
          <Button variant="default" onClick={() => setClosing(null)}>
            Keep it open
          </Button>
          <Button
            color="red"
            data-autofocus
            onClick={() => {
              const t = closing;
              setClosing(null);
              if (t) void close(t);
            }}
          >
            {closingLoses ? "Close and lose them" : "Close"}
          </Button>
        </Group>
      </Modal>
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
    </Box>
  );
}

/** A new run of a twin: the same steps over another field, opened as a tab of its own. */
function NewRun({ twin, state, close }: { twin: string; state: State; close: () => void }) {
  const [name, setName] = useState("");
  const [busy, setBusy] = useState(false);
  const taken = new Set([...(state.runs ?? []).map((r) => r.name), ...(state.twins?.files ?? []).map((f) => runName(bare(f)))]);
  const wanted = runName(name);
  const why = !wanted ? undefined : !VALID.test(wanted) ? "Letters, digits, `_` and `-` only." : taken.has(wanted) ? `${wanted} is taken by a run or a twin.` : undefined;
  const make = async () => {
    if (!name.trim() || why) return;
    setBusy(true);
    // A run is of the twin on show: that twin first.
    if (twin !== state.file) await openTwin(twin);
    if (await newRun(name.trim())) close();
    setBusy(false);
  };
  return (
    <Modal opened onClose={close} title={`New run of ${bare(twin)}`} centered size="sm">
      <Text size="sm" c="dimmed" mb="sm">
        The same steps over another field: draw its plot and change its settings; the twin stays as it is.
      </Text>
      <TextInput
        label="Name"
        placeholder="A field's name (north_block)"
        value={name}
        autoFocus
        onChange={(e) => setName(e.currentTarget.value)}
        onKeyDown={(e) => e.key === "Enter" && void make()}
        error={why}
      />
      <Group justify="flex-end" mt="lg">
        <Button variant="default" onClick={close}>
          Cancel
        </Button>
        <Button loading={busy} disabled={!name.trim() || !!why} onClick={() => void make()}>
          Create
        </Button>
      </Group>
    </Modal>
  );
}

/** A run name in the engine's one spelling (`agrotwin/runs.py` `name_of`): lower case, spaces as `_`. */
export function runName(text: string): string {
  return text.trim().toLowerCase().replace(/\s+/g, "_");
}

const VALID = /^[a-z0-9][a-z0-9_-]{0,63}$/;

/** Opens a twin again, as a copy: a new twin of the folder with its steps and values, under a
 * name no twin or run has (`<twin> copy` first), unsaved until Save writes it. */
function CopyModal({ tab, state, close }: { tab: Tab; state: State; close: () => void }) {
  const norm = (n: string) => n.trim().toLowerCase();
  const taken = new Set([...(state.twins?.files ?? []).map((f) => norm(bare(f))), ...(state.runs ?? []).map((r) => r.name)]);
  const [name, setName] = useState(() => {
    for (let i = 1; ; i++) {
      const n = `${bare(tab.twin)} copy${i > 1 ? ` ${i}` : ""}`;
      if (!taken.has(norm(n)) && !taken.has(runName(n))) return n;
    }
  });
  const [busy, setBusy] = useState(false);
  const wanted = name.trim();
  const why = !wanted
    ? "Give the copy a name."
    : /[\\/:]/.test(wanted) || wanted.startsWith(".")
      ? "A name without `/`, `\\`, `:` or a leading dot."
      : taken.has(norm(wanted)) || taken.has(runName(wanted))
        ? `There is a twin or a run called ${wanted} already.`
        : undefined;
  const make = async () => {
    if (why) return;
    setBusy(true);
    const ok = await openCopy(tab.twin, wanted);
    setBusy(false);
    if (ok) close();
  };
  return (
    <Modal opened onClose={close} title={`Duplicate ${bare(tab.twin)}`} centered size="sm">
      <Text size="sm" c="dimmed" mb="sm">
        A new twin with the same steps and values{tab.twin === state.file && state.dirty ? ", your unsaved changes included" : ""}. It opens unsaved: Save writes it as a file of its own, and {bare(tab.twin)} stays as it is.
      </Text>
      <TextInput
        label="Name"
        value={name}
        autoFocus
        onFocus={(e) => e.currentTarget.select()}
        onChange={(e) => setName(e.currentTarget.value)}
        onKeyDown={(e) => e.key === "Enter" && void make()}
        error={wanted ? why : undefined}
        rightSection={<Text size="xs" c="dimmed">.twin.yaml</Text>}
        rightSectionWidth={80}
      />
      <Group justify="flex-end" mt="lg">
        <Button variant="default" onClick={close}>
          Cancel
        </Button>
        <Button loading={busy} disabled={!!why} onClick={() => void make()}>
          Duplicate
        </Button>
      </Group>
    </Modal>
  );
}
