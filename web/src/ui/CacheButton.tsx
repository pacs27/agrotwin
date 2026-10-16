// The cache: how much of the disk the results kept in `~/.cache/agrotwin` take, twin by twin,
// and a way to clear them. Results are kept by what they compute, so a twin that clears its own
// only computes them again the next time it runs; another twin that shared some does the same.

import { ActionIcon, Alert, Anchor, Badge, Button, Group, Modal, Progress, Stack, Table, Text, Tooltip } from "@mantine/core";
import { IconAlertTriangle, IconDatabase, IconFolderOpen } from "@tabler/icons-react";
import { useCallback, useEffect, useState } from "react";
import { api, type CacheUsage } from "../api";
import { memoryLabel } from "../resources";
import { status } from "../store";

/** Below this share of the disk free the button warns; below `VERY_LOW` it warns again. */
const LOW = 0.1;
const VERY_LOW = 0.05;
/** How long the warning moves before it settles into a mark, and how long it stays settled. */
const MOVING_MS = 10_000;
const SETTLED_MS = 24 * 3600 * 1000;
const SEEN_KEY = "agrotwin.cacheWarningSeen";

/** 0 with room on the disk, 1 below `LOW` free, 2 below `VERY_LOW`. */
function band(u: CacheUsage): number {
  if (u.disk_free == null || !u.disk_total) return 0;
  const free = u.disk_free / u.disk_total;
  return free < VERY_LOW ? 2 : free < LOW ? 1 : 0;
}

/** Whether the warning of `level` was seen lately (this browser): then it does not move again. */
function seen(level: number): boolean {
  try {
    const kept = JSON.parse(localStorage.getItem(SEEN_KEY) ?? "null") as { band: number; at: number } | null;
    return !!kept && kept.band >= level && Date.now() - kept.at < SETTLED_MS;
  } catch {
    return false;
  }
}

function markSeen(level: number) {
  try {
    localStorage.setItem(SEEN_KEY, JSON.stringify({ band: level, at: Date.now() }));
  } catch {
    // A browser that keeps nothing shows the warning moving again next time.
  }
}

/** Bytes as people read them: `47 GB`, `512 MB`, `3 KB`. */
function size(bytes: number | null | undefined): string {
  if (!bytes) return "0 MB";
  return bytes < 2 ** 20 ? `${Math.max(1, Math.round(bytes / 1024))} KB` : memoryLabel(bytes);
}

/** A button in the top bar with the cache's size; it opens the cache, twin by twin. */
export function CacheButton({ busy, compact }: { busy: boolean; compact?: boolean }) {
  const [opened, setOpened] = useState(false);
  const [usage, setUsage] = useState<CacheUsage | null>(null);
  const load = useCallback(() => {
    api
      .cacheUsage()
      .then(setUsage)
      .catch(() => setUsage(null));
  }, []);
  // Again after every run: it is what fills the cache.
  useEffect(() => {
    if (!busy) load();
  }, [busy, load]);
  const level = usage?.enabled ? band(usage) : 0;
  // The warning moves for a few seconds, the first time the disk is this full (or fuller), then
  // settles into a mark on the button; opening the cache settles it too.
  const [moving, setMoving] = useState(false);
  useEffect(() => {
    if (level === 0 || seen(level)) {
      setMoving(false);
      return;
    }
    setMoving(true);
    const done = window.setTimeout(() => {
      markSeen(level);
      setMoving(false);
    }, MOVING_MS);
    return () => window.clearTimeout(done);
  }, [level]);
  const open = () => {
    if (level > 0) markSeen(level);
    setMoving(false);
    setOpened(true);
  };
  if (!usage?.enabled) return null;
  const low = level > 0;
  const label = low
    ? `The disk is almost full: ${size(usage.disk_free)} free. Results kept take ${size(usage.bytes)}; open to clear them`
    : `Results kept: ${size(usage.bytes)}${usage.disk_free != null ? `, ${size(usage.disk_free)} free on the disk` : ""}`;
  return (
    <>
      <Tooltip label={label}>
        {compact ? (
          <ActionIcon
            variant={moving ? "light" : "subtle"}
            color={moving ? "red" : low ? "orange" : "gray"}
            size="lg"
            className={moving ? "cache-warn" : undefined}
            onClick={open}
            aria-label={low ? "Cache: the disk is almost full" : "Cache"}
          >
            {low ? <IconAlertTriangle size={18} /> : <IconDatabase size={18} />}
          </ActionIcon>
        ) : (
          <Button
            variant={moving ? "light" : "subtle"}
            color={moving ? "red" : "gray"}
            size="compact-sm"
            className={moving ? "cache-warn" : undefined}
            leftSection={<IconDatabase size={16} />}
            rightSection={low && !moving ? <IconAlertTriangle size={14} color="var(--mantine-color-orange-6)" /> : undefined}
            onClick={open}
            aria-label={low ? `Cache, ${size(usage.bytes)}: the disk is almost full` : undefined}
          >
            {size(usage.bytes)}
          </Button>
        )}
      </Tooltip>
      <CacheDialog opened={opened} onClose={() => setOpened(false)} usage={usage} onUsage={setUsage} reload={load} />
    </>
  );
}

function CacheDialog({
  opened,
  onClose,
  usage,
  onUsage,
  reload,
}: {
  opened: boolean;
  onClose: () => void;
  usage: CacheUsage;
  onUsage: (u: CacheUsage) => void;
  reload: () => void;
}) {
  const [working, setWorking] = useState<string | null>(null);
  const [sure, setSure] = useState(false);
  const [error, setError] = useState<string | null>(null);
  useEffect(() => {
    if (opened) {
      reload();
      setSure(false);
      setError(null);
    }
  }, [opened, reload]);

  const clear = async (what: { twin: string } | { untracked: true } | { all: true }, key: string) => {
    setWorking(key);
    setError(null);
    try {
      const { cleared, usage: now } = await api.clearCache(what);
      onUsage(now);
      status(`Cleared ${size(cleared.bytes)} of kept results`, "ok");
    } catch (e) {
      setError((e as Error).message);
    } finally {
      setWorking(null);
      setSure(false);
    }
  };

  const reveal = (folder?: string) =>
    void api.revealCache(folder).catch((e) => setError((e as Error).message));

  const twins = usage.twins ?? [];
  const total = usage.bytes ?? 0;
  const other = Object.entries(usage.other ?? {}).filter(([, b]) => b > 0);
  const used = usage.disk_total && usage.disk_free != null ? usage.disk_total - usage.disk_free : null;
  return (
    <Modal opened={opened} onClose={onClose} title="Kept results (cache)" centered size="lg">
      <Stack gap="md">
        <Text size="sm" c="dimmed">
          Each step's result is kept in{" "}
          <Anchor component="button" size="sm" onClick={() => reveal()} title="Open the folder">
            {usage.folder}
          </Anchor>
          , so a twin opened again shows it at once and a run only computes
          what changed. Clearing frees the disk; a result cleared is computed again the next time a twin needs it.
        </Text>
        {used != null && usage.disk_total ? (
          <Stack gap={4}>
            <Group justify="space-between">
              <Text size="sm">Disk</Text>
              <Text size="sm" c={usage.disk_free! / usage.disk_total < LOW ? "red" : undefined}>
                {size(usage.disk_free)} free of {size(usage.disk_total)}, {size(total)} of it kept results
              </Text>
            </Group>
            <Progress.Root size="md">
              <Progress.Section value={((used - total) / usage.disk_total) * 100} color="gray" />
              <Progress.Section value={(total / usage.disk_total) * 100} color="teal" />
            </Progress.Root>
          </Stack>
        ) : null}
        {error && (
          <Alert color="red" variant="light">
            {error}
          </Alert>
        )}
        <Table verticalSpacing={6} highlightOnHover>
          <Table.Thead>
            <Table.Tr>
              <Table.Th>Twin</Table.Th>
              <Table.Th ta="right" style={{ whiteSpace: "nowrap" }}>Kept</Table.Th>
              <Table.Th ta="right" style={{ whiteSpace: "nowrap" }}>Clearing frees</Table.Th>
              <Table.Th />
            </Table.Tr>
          </Table.Thead>
          <Table.Tbody>
            {twins.map((t) => (
              <Table.Tr key={t.name}>
                <Table.Td>
                  <Group gap={6} wrap="nowrap">
                    <Text size="sm" truncate maw={240}>
                      {t.name}
                    </Text>
                    {t.name === usage.twin && (
                      <Badge size="xs" variant="light">
                        open
                      </Badge>
                    )}
                  </Group>
                </Table.Td>
                <Table.Td ta="right" style={{ whiteSpace: "nowrap" }}>
                  <Text size="sm">{size(t.bytes)}</Text>
                </Table.Td>
                <Table.Td ta="right" style={{ whiteSpace: "nowrap" }}>
                  <Text size="sm" c="dimmed">
                    {size(t.own_bytes)}
                  </Text>
                </Table.Td>
                <Table.Td ta="right" style={{ whiteSpace: "nowrap" }}>
                  <Button
                    size="compact-xs"
                    variant="light"
                    color="red"
                    loading={working === t.name}
                    disabled={working !== null}
                    onClick={() => void clear({ twin: t.name }, t.name)}
                  >
                    Clear
                  </Button>
                </Table.Td>
              </Table.Tr>
            ))}
            {(usage.untracked_bytes ?? 0) > 0 && (
              <Table.Tr>
                <Table.Td>
                  <Text size="sm">Not linked to a twin</Text>
                  <Text size="xs" c="dimmed">
                    Kept before results were counted by twin, or by runs with no twin
                  </Text>
                </Table.Td>
                <Table.Td ta="right" style={{ whiteSpace: "nowrap" }}>
                  <Text size="sm">{size(usage.untracked_bytes)}</Text>
                </Table.Td>
                <Table.Td ta="right" style={{ whiteSpace: "nowrap" }}>
                  <Text size="sm" c="dimmed">
                    {size(usage.untracked_bytes)}
                  </Text>
                </Table.Td>
                <Table.Td ta="right" style={{ whiteSpace: "nowrap" }}>
                  <Button
                    size="compact-xs"
                    variant="light"
                    color="red"
                    loading={working === "untracked"}
                    disabled={working !== null}
                    onClick={() => void clear({ untracked: true }, "untracked")}
                  >
                    Clear
                  </Button>
                </Table.Td>
              </Table.Tr>
            )}
            {other.map(([name, bytes]) => (
              <Table.Tr key={name}>
                <Table.Td>
                  <Anchor component="button" size="sm" onClick={() => reveal(name)} title={`Open ${usage.folder}/${name}`}>
                    <Group gap={4} wrap="nowrap">
                      <IconFolderOpen size={14} />
                      {name === "state" ? "State of triggers" : name === "drone" ? "Drone alignments" : name === "sigpac" ? "SIGPAC answers" : name}
                    </Group>
                  </Anchor>
                  <Text size="xs" c="dimmed">
                    Kept apart, not cleared here; open the folder to look or remove by hand
                  </Text>
                </Table.Td>
                <Table.Td ta="right" style={{ whiteSpace: "nowrap" }}>
                  <Text size="sm" c="dimmed">
                    {size(bytes)}
                  </Text>
                </Table.Td>
                <Table.Td />
                <Table.Td />
              </Table.Tr>
            ))}
          </Table.Tbody>
        </Table>
        {twins.length === 0 && (usage.untracked_bytes ?? 0) === 0 && (
          <Text size="sm" c="dimmed">
            No results kept yet.
          </Text>
        )}
        <Group justify="space-between">
          <Text size="xs" c="dimmed">
            A result two twins share counts in both; clearing one removes it for both.
          </Text>
          {sure ? (
            <Group gap="xs">
              <Button variant="default" size="xs" onClick={() => setSure(false)}>
                Keep
              </Button>
              <Button color="red" size="xs" loading={working === "all"} onClick={() => void clear({ all: true }, "all")}>
                Clear {size(total)}
              </Button>
            </Group>
          ) : (
            <Button variant="subtle" color="red" size="xs" disabled={!total || working !== null} onClick={() => setSure(true)}>
              Clear everything
            </Button>
          )}
        </Group>
      </Stack>
    </Modal>
  );
}
