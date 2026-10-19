// Where the twins running answer, in the top bar. Every twin and run open in a tab runs (`RunTabs`),
// all on one port; the button says which, and its dropdown lists each twin with its addresses to
// copy, the paths it cannot answer because another twin running first has them, and a switch that
// opens a public address to it through a tunnel program of this computer (cloudflared, ngrok):
// behind one, it answers on a port of its own and every request carries its token, shown in its
// addresses.

import { ActionIcon, Badge, Button, CopyButton, Divider, Group, Loader, Popover, SegmentedControl, Stack, Text, Tooltip } from "@mantine/core";
import { IconCheck, IconCopy, IconPoint, IconWorld } from "@tabler/icons-react";
import { useEffect, useState } from "react";
import { api, ApiError, type RunningTwin, type TunnelKind } from "../api";
import { openTwin, setRunningTwins, showRun, status, type State } from "../store";

const bare = (f: string) => f.replace(/\.twin\.yaml$/, "");
/** What a running entry is called: its twin, or a run as `<twin> · <run>`. */
const named = (t: RunningTwin) => (t.run ? `${bare(t.twin ?? "")} · ${t.run}` : bare(t.file));

/** `url`, an address of the running twin `t`, at `base` (its public one, else its own) and with
 * its token when it has one. */
const at = (t: RunningTwin, url: string, base?: string) => {
  const moved = base && t.url && url.startsWith(t.url) ? base + url.slice(t.url.length) : url;
  return t.token ? `${moved}${moved.includes("?") ? "&" : "?"}token=${t.token}` : moved;
};

const TUNNELS = [
  { value: "off", label: "Off" },
  { value: "cloudflare", label: "Cloudflare" },
  { value: "ngrok", label: "ngrok" },
];

function Address({ url, what }: { url: string; what: string }) {
  return (
    <Group gap={4} wrap="nowrap">
      <Text size="xs" c="dimmed" w={70} style={{ flexShrink: 0 }}>
        {what}
      </Text>
      <Text size="xs" ff="monospace" truncate="end" style={{ flex: 1 }}>
        {url}
      </Text>
      <CopyButton value={url}>
        {({ copied, copy }) => (
          <ActionIcon size="xs" variant="subtle" color={copied ? "teal" : "gray"} onClick={copy} aria-label={`Copy ${url}`}>
            {copied ? <IconCheck size={12} /> : <IconCopy size={12} />}
          </ActionIcon>
        )}
      </CopyButton>
    </Group>
  );
}

export function RunningButton({ state }: { state: State }) {
  const [opened, setOpened] = useState(false);
  const [busy, setBusy] = useState(false);
  // The tab on show: the button says how that one runs, not another.
  const current = state.twinFile ? state.file : undefined;
  // What the tabs asked last (`RunTabs` refreshes it).
  const twins = state.running;
  const setTwins = setRunningTwins;

  const refresh = () =>
    api.running().then(
      (r) => setTwins(r.twins),
      () => undefined, // a server without a folder of twins: nothing runs
    );
  useEffect(() => {
    if (opened) void refresh();
  }, [opened]);
  // A tunnel takes a few seconds to say its address.
  const opening = twins?.some((t) => t.tunnel?.starting) ?? false;
  useEffect(() => {
    if (!opening) return;
    const timer = setInterval(() => void refresh(), 1500);
    return () => clearInterval(timer);
  }, [opening]);

  const publish = async (file: string, kind: TunnelKind | null) => {
    setBusy(true);
    try {
      setTwins((await api.setTunnel(file, kind)).twins);
      status(kind ? `Opening a public address to ${bare(file)}: every request now carries its token.` : `${bare(file)} answers this computer only.`, "ok");
    } catch (e) {
      status(e instanceof ApiError ? `${e.error.detail}` : String(e), "bad");
    } finally {
      setBusy(false);
    }
  };

  if (twins.length === 0) return null;
  const key = current && state.run ? `runs/${state.run}` : current;
  const mine = twins.find((t) => t.file === key);

  return (
    <Popover opened={opened} onChange={setOpened} position="bottom-end" width={440} shadow="md" withArrow>
      <Popover.Target>
        <Tooltip label="Every twin open runs: its endpoints answer on this port, its inputs are read and its triggers fire. Closing its tab stops it." openDelay={400} disabled={opened}>
          <Button
            variant="light"
            color={!mine ? "gray" : !mine.running ? "red" : mine.error ? "orange" : "teal"}
            size="compact-sm"
            leftSection={mine?.tunnel?.url ? <IconWorld size={16} /> : <IconPoint size={16} fill="currentColor" />}
            onClick={() => setOpened((o) => !o)}
          >
            {mine?.running ? `:${mine.port}` : "Not running"}
          </Button>
        </Tooltip>
      </Popover.Target>
      <Popover.Dropdown>
        <Stack gap="xs">
          <Text size="sm" fw={600}>
            Twins running{twins.some((t) => t.shared) ? ` at ${twins.find((t) => t.shared)!.url}` : ""}
          </Text>
          {twins.length === 0 && (
            <Text size="xs" c="dimmed">
              None.
            </Text>
          )}
          {twins.map((t, i) => (
            <Stack key={t.file} gap={4}>
              {i > 0 && <Divider />}
              <Group gap="xs" wrap="nowrap">
                <Badge variant="dot" color={!t.running ? "red" : t.error ? "orange" : "teal"} size="sm">
                  {t.running ? `:${t.port}` : "stopped"}
                </Badge>
                <Text
                  size="sm"
                  fw={t.file === current ? 600 : 400}
                  truncate="end"
                  style={{ flex: 1, cursor: t.file === current ? undefined : "pointer" }}
                  onClick={() => {
                    if (t.run) {
                      setOpened(false);
                      if (t.twin === current) return showRun(t.run);
                      if (state.dirty || !t.twin) return;
                      // Opened with the run asked for in the address: the twin's runs are read, then it shows.
                      const url = new URL(location.href);
                      url.searchParams.set("run", t.run);
                      window.history.replaceState(null, "", url);
                      return void openTwin(t.twin);
                    }
                    if (t.file === current || state.dirty) return;
                    setOpened(false);
                    void openTwin(t.file);
                  }}
                >
                  {named(t)}
                </Text>
                {t.triggers ? (
                  <Text size="xs" c="dimmed">
                    {t.triggers} trigger{t.triggers > 1 ? "s" : ""}
                  </Text>
                ) : null}
              </Group>
              {t.error && (
                <Text size="xs" c={t.running ? "orange" : "red"}>
                  {t.error}
                </Text>
              )}
              {t.url && !t.shared && <Address url={at(t, t.url)} what="service" />}
              {t.endpoints?.map((e) => <Address key={e.url} url={at(t, e.url)} what={e.format} />)}
              {t.inputs?.filter((s) => s.url).map((s) => <Address key={s.url} url={at(t, s.url!)} what="webhook" />)}
              {t.inputs?.filter((s) => s.topic).map((s) => <Address key={s.id} url={s.topic!} what="MQTT" />)}
              {t.running && (
                <Group gap="xs" wrap="nowrap" mt={2}>
                  <Tooltip label="Reach this twin from the internet through a tunnel program of this computer: cloudflared (no account, a new address each time) or ngrok (your account). Every request then carries the twin's token.">
                    <Group gap={4} wrap="nowrap" w={70} style={{ flexShrink: 0 }}>
                      <IconWorld size={14} />
                      <Text size="xs" c="dimmed">
                        public
                      </Text>
                    </Group>
                  </Tooltip>
                  <SegmentedControl
                    size="xs"
                    data={TUNNELS}
                    value={t.tunnel?.kind ?? "off"}
                    disabled={busy}
                    onChange={(v) => void publish(t.file, v === "off" ? null : (v as TunnelKind))}
                  />
                  {t.tunnel?.starting && <Loader size="xs" />}
                </Group>
              )}
              {t.tunnel?.error && (
                <Text size="xs" c="red">
                  {t.tunnel.error}
                </Text>
              )}
              {t.tunnel?.url && (
                <>
                  <Address url={at(t, t.url!, t.tunnel.url)} what="public" />
                  {t.endpoints?.map((e) => <Address key={`p${e.url}`} url={at(t, e.url, t.tunnel!.url)} what={`public ${e.format}`} />)}
                  {t.inputs?.filter((s) => s.url).map((s) => <Address key={`p${s.url}`} url={at(t, s.url!, t.tunnel!.url)} what="public hook" />)}
                </>
              )}
            </Stack>
          ))}
          <Text size="xs" c="dimmed">
            Every tab open runs what is saved, all on one port; closing a tab stops it. Without the editor: <Text span ff="monospace" size="xs">agrotwin run {state.twins?.folder ?? "~/agrotwin"}</Text>
          </Text>
        </Stack>
      </Popover.Dropdown>
    </Popover>
  );
}
