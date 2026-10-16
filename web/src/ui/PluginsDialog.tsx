// The plugins: packages of ops (EPANET, AquaCrop) switched on or off. The choice is kept in
// `~/agrotwin/plugins.yaml`; the server starts again to load the ops of those that are on, and the
// page follows it. Under each plugin, what it needs besides itself (a program, Python packages,
// an account) and whether this computer has it, with an Install for what can be installed;
// "Install everything" turns every plugin on and installs what they all need.

import { Alert, Anchor, Badge, Button, Collapse, FileButton, Group, Loader, Modal, SegmentedControl, Stack, Switch, Text, TextInput } from "@mantine/core";
import { IconAlertTriangle, IconCheck, IconDownload } from "@tabler/icons-react";
import { useEffect, useMemo, useState } from "react";
import { api, ApiError, type OpDoc, type PluginDoc, type PluginNeed } from "../api";
import { installPlugin } from "../store";
import { entries, matching, search, type Filter } from "../pluginLibrary";

async function whenBack(): Promise<boolean> {
  for (let i = 0; i < 120; i++) {
    await new Promise((r) => setTimeout(r, 500));
    try {
      await api.describe();
      return true;
    } catch {
      // still starting
    }
  }
  return false;
}

export function PluginsDialog({ opened, onClose }: { opened: boolean; onClose: () => void }) {
  const [plugins, setPlugins] = useState<PluginDoc[]>([]);
  const [file, setFile] = useState("");
  const [busy, setBusy] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [ops, setOps] = useState<OpDoc[]>([]);
  const [query, setQuery] = useState("");
  const [filter, setFilter] = useState<Filter>("all");
  const [open, setOpen] = useState<string | null>(null);
  const [hash, setHash] = useState("");
  const [note, setNote] = useState<string | null>(null);
  const [needs, setNeeds] = useState<Record<string, PluginNeed[]>>({});

  const load = () => {
    api.describe().then((d) => setOps(d.ops)).catch(() => undefined);
    api
      .plugins()
      .then((r) => {
        setPlugins(r.plugins);
        setFile(r.kept);
        setNeeds(r.needs ?? {});
      })
      .catch((e) => setError(String(e?.error?.detail ?? e)));
  };

  useEffect(() => {
    if (opened) load();
  }, [opened]);

  // A plugin in WebAssembly runs sandboxed (it reads nothing but its inputs), so installing one
  // needs no trust in who made it; its steps are in the palette at once, with no restart.
  const install = async (what: File | string) => {
    setBusy("install");
    setError(null);
    setNote(null);
    try {
      const got = await installPlugin(what);
      setNote(`Installed ${got.name}: ${got.ops?.length ?? 0} steps, in the palette for every twin.`);
      setHash("");
      load();
    } catch (e) {
      setError(e instanceof ApiError ? `${e.error.detail} (${e.error.fix[0] ?? ""})` : String(e));
    }
    setBusy(null);
  };

  const toggle = async (p: PluginDoc, on: boolean) => {
    setBusy(p.name);
    setError(null);
    try {
      await api.putPlugin(p.name, on);
    } catch (e) {
      setError(String((e as { error?: { detail?: string; fix?: string[] } })?.error?.detail ?? e));
      setBusy(null);
      return;
    }
    // The server starts again with the ops of the plugins that are on; the page loads them.
    if (await whenBack()) location.reload();
    else setError("The server did not come back: start it again from the terminal.");
    setBusy(null);
  };

  /** Installs what plugin `name` needs (turning it on), or with `null` everything. */
  const setUp = async (name: string | null) => {
    setBusy(name ?? "everything");
    setError(null);
    setNote(null);
    try {
      const r = await api.installPlugins(name);
      setNeeds((n) => ({ ...n, ...r.needs }));
      const failed = Object.values(r.needs).flat().filter((n) => n.error);
      if (failed.length) setError(failed.map((n) => `${n.error} (${n.fix})`).join("; "));
      else setNote(name ? `${name} is ready.` : "Every plugin is on, with what it needs installed.");
      if (r.restarting) {
        // A plugin turned on: the server starts again with its steps, and the page with it.
        if (await whenBack()) location.reload();
        else setError("The server did not come back: start it again from the terminal.");
      }
    } catch (e) {
      setError(e instanceof ApiError ? `${e.error.detail} (${e.error.fix[0] ?? ""})` : String(e));
    }
    setBusy(null);
  };

  const all = useMemo(() => entries(plugins, ops), [plugins, ops]);
  // What "Install everything" would do: plugins off, and programs or packages not installed.
  const offCount = plugins.filter((p) => !p.installed).length;
  const toInstall = Object.values(needs)
    .flat()
    .filter((n) => !n.ok && n.installable).length;
  const shown = useMemo(() => search(all, query, filter), [all, query, filter]);

  return (
    <Modal opened={opened} onClose={busy ? () => undefined : onClose} title="Plugins" centered size="lg">
      <Text size="sm" c="dimmed" mb="md">
        A plugin brings its own steps to the palette. Turning one off hides them; a twin that uses one asks you to turn it
        on again. The server restarts to apply it{file ? ` (kept in ${file})` : ""}.
      </Text>
      {(offCount > 0 || toInstall > 0) && (
        <Alert variant="light" color="blue" mb="md" icon={<IconDownload size={18} />}>
          <Group justify="space-between" wrap="nowrap" gap="md">
            <Text size="sm">
              {[offCount ? `${offCount} plugin${offCount > 1 ? "s" : ""} off` : "", toInstall ? `${toInstall} program${toInstall > 1 ? "s" : ""} to download` : ""]
                .filter(Boolean)
                .join(", ")}
              . One click turns them all on and installs what they need.
            </Text>
            <Button leftSection={<IconDownload size={16} />} loading={busy === "everything"} disabled={busy !== null} onClick={() => void setUp(null)}>
              Install everything
            </Button>
          </Group>
        </Alert>
      )}
      <Group mb="md" wrap="nowrap">
        <TextInput
          style={{ flex: 1 }}
          placeholder="Search plugins and their steps"
          value={query}
          onChange={(e) => setQuery(e.currentTarget.value)}
          data-autofocus
        />
        <SegmentedControl
          value={filter}
          onChange={(v) => setFilter(v as Filter)}
          data={[
            { value: "all", label: "All" },
            { value: "on", label: "On" },
            { value: "off", label: "Off" },
          ]}
        />
      </Group>
      <Group mb="md" wrap="nowrap" align="flex-end">
        <TextInput
          style={{ flex: 1 }}
          label="Install a plugin"
          description="A .wasm file, or the sha256:… of one in the flows hub."
          placeholder="sha256:…"
          value={hash}
          onChange={(e) => setHash(e.currentTarget.value)}
        />
        <Button variant="default" disabled={busy !== null || hash.trim() === ""} onClick={() => void install(hash)}>
          Install
        </Button>
        <FileButton onChange={(f) => f && void install(f)} accept=".wasm,application/wasm">
          {(props) => (
            <Button variant="default" disabled={busy !== null} {...props}>
              Choose .wasm
            </Button>
          )}
        </FileButton>
      </Group>
      <Stack gap="md" mah="55vh" style={{ overflowY: "auto" }}>
        {shown.map(({ plugin: p, ops: own }) => {
          const hits = matching({ plugin: p, ops: own }, query);
          const expanded = open === p.name || (query.trim() !== "" && hits.length > 0 && p.installed);
          return (
            <div key={p.name}>
              <Group justify="space-between" wrap="nowrap" align="flex-start">
                <div style={{ cursor: "pointer" }} onClick={() => setOpen(open === p.name ? null : p.name)}>
                  <Group gap={8}>
                    <Text fw={600}>{p.name}</Text>
                    <Badge size="xs" variant="light" color="gray">
                      {p.version}
                    </Badge>
                    {p.installed && (
                      <Badge size="xs" variant="light">
                        {own.length} steps
                      </Badge>
                    )}
                  </Group>
                  <Text size="sm" c="dimmed">
                    {p.description}
                  </Text>
                  <Text size="xs" c="dimmed">
                    {p.namespaces.map((n) => `${n}/…`).join(", ")}
                  </Text>
                  <Needs
                    list={needs[p.name] ?? []}
                    busy={busy}
                    installing={busy === p.name || busy === "everything"}
                    install={() => void setUp(p.name)}
                  />
                </div>
                <Switch
                  checked={p.installed}
                  disabled={busy !== null}
                  onChange={(e) => void toggle(p, e.currentTarget.checked)}
                  aria-label={`${p.name} on or off`}
                />
              </Group>
              <Collapse in={expanded}>
                <Stack gap={2} mt="xs" ml="md">
                  {hits.map((o) => (
                    <Text key={o.op} size="xs">
                      <b>{o.title}</b> <span style={{ opacity: 0.6 }}>{o.op}</span>
                      <br />
                      <span style={{ opacity: 0.7 }}>{o.summary}</span>
                    </Text>
                  ))}
                  {!p.installed && (
                    <Text size="xs" c="dimmed">
                      Turn it on to see its steps.
                    </Text>
                  )}
                </Stack>
              </Collapse>
            </div>
          );
        })}
        {shown.length === 0 && !error && (
          <Text size="sm" c="dimmed">
            {plugins.length === 0 ? "This build has no plugins." : "No plugin matches."}
          </Text>
        )}
      </Stack>
      {busy === "install" && (
        <Text size="sm" mt="md">
          Installing…
        </Text>
      )}
      {note && (
        <Text size="sm" c="green" mt="md">
          {note}
        </Text>
      )}
      {busy === "everything" && (
        <Text size="sm" mt="md">
          Installing everything… a download can take a few minutes.
        </Text>
      )}
      {busy && busy !== "install" && busy !== "everything" && !needs[busy]?.some((n) => !n.ok) && (
        <Text size="sm" mt="md">
          Restarting the server…
        </Text>
      )}
      {error && (
        <Text size="sm" c="red" mt="md">
          {error}
        </Text>
      )}
      <Group justify="flex-end" mt="lg">
        <Button variant="default" onClick={onClose} disabled={busy !== null}>
          Close
        </Button>
      </Group>
    </Modal>
  );
}

/** What a plugin needs besides itself: each thing ready, to install (with a button) or to set up. */
function Needs({ list, busy, installing, install }: { list: PluginNeed[]; busy: string | null; installing: boolean; install: () => void }) {
  if (list.length === 0) return null;
  const missing = list.some((n) => !n.ok && n.installable);
  return (
    <Stack gap={4} mt={6} onClick={(e) => e.stopPropagation()}>
      {list.map((n) => (
        <Group key={n.id} gap={6} wrap="nowrap" align="flex-start">
          {n.ok ? (
            <IconCheck size={14} color="var(--mantine-color-teal-6)" style={{ flexShrink: 0, marginTop: 2 }} />
          ) : (
            <IconAlertTriangle size={14} color="var(--mantine-color-orange-6)" style={{ flexShrink: 0, marginTop: 2 }} />
          )}
          <div>
            <Text size="xs">
              {n.what}: <span style={{ opacity: 0.7 }}>{n.detail}</span>
            </Text>
            {!n.ok && n.how && (
              <Text size="xs" c="dimmed">
                {n.how}{" "}
                {n.link && (
                  <Anchor href={n.link} target="_blank" rel="noreferrer" size="xs">
                    Open
                  </Anchor>
                )}
              </Text>
            )}
          </div>
        </Group>
      ))}
      {missing && (
        <Group gap={6}>
          <Button size="compact-xs" variant="light" leftSection={installing ? <Loader size={10} /> : <IconDownload size={12} />} disabled={busy !== null} onClick={install}>
            {installing ? "Installing…" : "Install"}
          </Button>
        </Group>
      )}
    </Stack>
  );
}
