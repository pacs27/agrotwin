// The plugins: packages of ops (EPANET, AquaCrop) switched on or off. The choice is kept in
// `~/agrotwin/plugins.yaml`; the server starts again to load the ops of those that are on, and the
// page follows it.

import { Badge, Button, Collapse, Group, Modal, SegmentedControl, Stack, Switch, Text, TextInput } from "@mantine/core";
import { useEffect, useMemo, useState } from "react";
import { api, type OpDoc, type PluginDoc } from "../api";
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

  useEffect(() => {
    if (!opened) return;
    api.describe().then((d) => setOps(d.ops)).catch(() => undefined);
    api
      .plugins()
      .then((r) => {
        setPlugins(r.plugins);
        setFile(r.kept);
      })
      .catch((e) => setError(String(e?.error?.detail ?? e)));
  }, [opened]);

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

  const all = useMemo(() => entries(plugins, ops), [plugins, ops]);
  const shown = useMemo(() => search(all, query, filter), [all, query, filter]);

  return (
    <Modal opened={opened} onClose={busy ? () => undefined : onClose} title="Plugins" centered size="lg">
      <Text size="sm" c="dimmed" mb="md">
        A plugin brings its own steps to the palette. Turning one off hides them; a twin that uses one asks you to turn it
        on again. The server restarts to apply it{file ? ` (kept in ${file})` : ""}.
      </Text>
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
      {busy && (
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
