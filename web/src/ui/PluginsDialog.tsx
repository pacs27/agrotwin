// `~/agrotwin/plugins.yaml`; the server starts again to load the ops of those that are on, and the
// page follows it.

import { Badge, Button, Group, Modal, Stack, Switch, Text } from "@mantine/core";
import { useEffect, useState } from "react";
import { api, type PluginDoc } from "../api";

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

  useEffect(() => {
    if (!opened) return;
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

  return (
    <Modal opened={opened} onClose={busy ? () => undefined : onClose} title="Plugins" centered size="lg">
      <Text size="sm" c="dimmed" mb="md">
        A plugin brings its own steps to the palette. Turning one off hides them; a twin that uses one asks you to turn it
        on again. The server restarts to apply it{file ? ` (kept in ${file})` : ""}.
      </Text>
      <Stack gap="sm">
        {plugins.map((p) => (
          <Group key={p.name} justify="space-between" wrap="nowrap" align="flex-start">
            <div>
              <Group gap={8}>
                <Text fw={600}>{p.name}</Text>
                <Badge size="xs" variant="light" color="gray">
                  {p.version}
                </Badge>
              </Group>
              <Text size="sm" c="dimmed">
                {p.description}
              </Text>
              <Text size="xs" c="dimmed">
                steps: {p.namespaces.map((n) => `${n}/…`).join(", ")}
              </Text>
            </div>
            <Switch
              checked={p.installed}
              disabled={busy !== null}
              onChange={(e) => void toggle(p, e.currentTarget.checked)}
              aria-label={`${p.name} on or off`}
            />
          </Group>
        ))}
        {plugins.length === 0 && !error && (
          <Text size="sm" c="dimmed">
            This build has no plugins.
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
