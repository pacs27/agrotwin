// The engine's words: text with `code` spans written in backticks, and its errors with their fix.

import { Alert, Button, Code, List, Text } from "@mantine/core";
import { IconAlertTriangle, IconDownload } from "@tabler/icons-react";
import type { EngineError } from "../api";
import { installModule } from "../store";

/** Text with its backtick spans as code. */
export function Prose({ text }: { text: string }) {
  const parts = text.split(/`([^`]+)`/g);
  return <>{parts.map((p, i) => (i % 2 ? <Code key={i}>{p}</Code> : p))}</>;
}

/** An engine error: its code, where it is, what is wrong and how to fix it; a plugin in WebAssembly
 * the twin needs (`/modules/<name>`) is offered to be installed. */
export function EngineAlert({ error }: { error: EngineError }) {
  const module = /^\/modules\/([a-z0-9_]+)$/.exec(error.where ?? "")?.[1];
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
      {module && (
        <Button
          mt="sm"
          size="xs"
          variant="light"
          leftSection={<IconDownload size={14} />}
          onClick={() => void installModule(module)}
        >
          Install {module} from the flows hub
        </Button>
      )}
    </Alert>
  );
}
