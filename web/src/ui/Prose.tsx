// The engine's words: text with `code` spans written in backticks, and its errors with their fix.

import { Alert, Code, List, Text } from "@mantine/core";
import { IconAlertTriangle } from "@tabler/icons-react";
import type { EngineError } from "../api";

/** Text with its backtick spans as code. */
export function Prose({ text }: { text: string }) {
  const parts = text.split(/`([^`]+)`/g);
  return <>{parts.map((p, i) => (i % 2 ? <Code key={i}>{p}</Code> : p))}</>;
}

/** An engine error: its code, where it is, what is wrong and how to fix it. */
export function EngineAlert({ error }: { error: EngineError }) {
  return (
    <Alert
      variant="light"
      color="red"
      radius="md"
      icon={<IconAlertTriangle size={18} />}
      title={
        <>
          {error.code}
          {error.where && (
            <Text span size="xs" c="dimmed" ff="monospace" ml={8} fw={400}>
              {error.where}
            </Text>
          )}
        </>
      }
    >
      <Text size="sm">
        <Prose text={error.detail} />
      </Text>
      {error.fix.length > 0 && (
        <>
          <Text size="xs" fw={700} tt="uppercase" c="dimmed" mt="xs" mb={2}>
            How to fix it
          </Text>
          <List size="sm" spacing={2}>
            {error.fix.map((f, i) => (
              <List.Item key={i}>
                <Prose text={f} />
              </List.Item>
            ))}
          </List>
        </>
      )}
    </Alert>
  );
}
