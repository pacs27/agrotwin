// Resources: how much of this computer a run may use, cores and memory, for every twin. The
// engine keeps it in `~/agrotwin/resources.yaml` and reads it again from the next run on.

import { Alert, Button, Group, Modal, Slider, Stack, Text } from "@mantine/core";
import { useEffect, useState } from "react";
import { api, type Resources } from "../api";
import { gigabytes, memoryLabel, memoryWord } from "../resources";

export function ResourcesDialog({ opened, onClose }: { opened: boolean; onClose: () => void }) {
  const [now, setNow] = useState<Resources | null>(null);
  const [threads, setThreads] = useState(1);
  const [gb, setGb] = useState(1);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const show = (r: Resources) => {
    setNow(r);
    setThreads(r.threads);
    setGb(gigabytes(r.memory));
  };

  useEffect(() => {
    if (!opened) return;
    setError(null);
    api
      .resources()
      .then(show)
      .catch((e) => setError((e as Error).message));
  }, [opened]);

  const save = async (t: number | null, m: string | null) => {
    setBusy(true);
    setError(null);
    try {
      show(await api.putResources(t, m));
      onClose();
    } catch (e) {
      setError((e as Error).message);
    } finally {
      setBusy(false);
    }
  };

  const ram = now ? gigabytes(now.ram) : 1;
  const cores = now?.cores ?? 1;
  return (
    <Modal opened={opened} onClose={onClose} title="Resources" centered size="md">
      <Stack gap="lg">
        <Text size="sm" c="dimmed">
          How much of this computer a run may use, for every twin, from the next run on. Heavy steps (aligning drone
          photographs, large rasters) work within it, so the computer stays usable meanwhile.
        </Text>
        {now && (
          <>
            <Stack gap={4}>
              <Group justify="space-between">
                <Text size="sm" fw={500}>
                  Cores
                </Text>
                <Text size="sm">
                  {threads} of {cores}
                </Text>
              </Group>
              <Slider
                min={1}
                max={cores}
                step={1}
                value={threads}
                onChange={setThreads}
                marks={[{ value: now.defaults.threads, label: "default" }]}
                label={(v) => `${v} cores`}
                aria-label="Cores"
              />
            </Stack>
            <Stack gap={4} mt="md">
              <Group justify="space-between">
                <Text size="sm" fw={500}>
                  Memory
                </Text>
                <Text size="sm">
                  {gb} GB of {memoryLabel(now.ram)}
                </Text>
              </Group>
              <Slider
                min={1}
                max={ram}
                step={1}
                value={gb}
                onChange={setGb}
                marks={[{ value: gigabytes(now.defaults.memory), label: "default" }]}
                label={(v) => `${v} GB`}
                aria-label="Memory"
              />
            </Stack>
            <Text size="xs" c="dimmed" mt="md">
              Now {now.threads} cores and {memoryLabel(now.memory)}
              {now.set.threads === null && now.set.memory === null ? " (the defaults: half of each)" : ""}.
              {now.kept ? ` Kept in ${now.kept}.` : ""}
            </Text>
          </>
        )}
        {error && (
          <Alert color="red" variant="light">
            {error}
          </Alert>
        )}
        <Group justify="space-between">
          <Button variant="subtle" disabled={busy || !now} onClick={() => void save(null, null)}>
            Use defaults
          </Button>
          <Group gap="xs">
            <Button variant="default" onClick={onClose}>
              Cancel
            </Button>
            <Button loading={busy} disabled={!now} onClick={() => void save(threads, memoryWord(gb))}>
              Save
            </Button>
          </Group>
        </Group>
      </Stack>
    </Modal>
  );
}
