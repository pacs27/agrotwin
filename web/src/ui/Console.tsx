// The console under the map: a terminal (xterm.js) on the shell `agrotwin serve --console DIR`
// keeps in its workspace: any program runs there, and a coding assistant (`codex`, `claude`...)
// typed there edits the twin this page shows. The shell lives
// as long as the server: closing the page or the tab leaves it running, and coming back replays
// what it wrote.

import { Box, Code, Stack, Text } from "@mantine/core";
import { FitAddon } from "@xterm/addon-fit";
import { Terminal } from "@xterm/xterm";
import "@xterm/xterm/css/xterm.css";
import { useEffect, useRef, useState } from "react";
import { api, ApiError } from "../api";

function decode(b64: string): Uint8Array {
  const raw = atob(b64);
  const bytes = new Uint8Array(raw.length);
  for (let i = 0; i < raw.length; i++) bytes[i] = raw.charCodeAt(i);
  return bytes;
}

/** What is typed, sent in order: keys pressed while one request is out go in the next. */
function sender(): (data: string) => void {
  let pending = "";
  let busy = false;
  const flush = async () => {
    busy = true;
    while (pending) {
      const data = pending;
      pending = "";
      await api.consoleInput(data).catch(() => undefined);
    }
    busy = false;
  };
  return (data) => {
    pending += data;
    if (!busy) void flush();
  };
}

export function Console({ shown }: { shown: boolean }) {
  const root = useRef<HTMLDivElement>(null);
  const term = useRef<{ t: Terminal; fit: FitAddon }>();
  const [missing, setMissing] = useState<string>();

  useEffect(() => {
    const t = new Terminal({
      fontFamily: "ui-monospace, SFMono-Regular, Menlo, monospace",
      fontSize: 13,
      cursorBlink: true,
      allowProposedApi: true,
      theme: { background: "#1e1f22", foreground: "#e6e6e6" },
    });
    const fit = new FitAddon();
    t.loadAddon(fit);
    t.open(root.current!);
    term.current = { t, fit };
    const send = sender();
    t.onData(send);
    t.onResize(({ cols, rows }) => void api.consoleStart(cols, rows).catch(() => undefined));

    let events: EventSource | undefined;
    fit.fit();
    api
      .consoleStart(t.cols, t.rows)
      .then(() => {
        events = new EventSource("/api/console");
        events.onmessage = (e) => t.write(decode(e.data));
      })
      .catch((e) => setMissing(e instanceof ApiError ? e.error.detail : String(e)));
    const sized = new ResizeObserver(() => root.current?.offsetParent && fit.fit());
    sized.observe(root.current!);
    return () => {
      sized.disconnect();
      events?.close();
      t.dispose();
    };
  }, []);

  useEffect(() => {
    if (!shown || !term.current) return;
    term.current.fit.fit();
    term.current.t.focus();
  }, [shown]);

  return (
    <Box className="console-pane">
      <div className="console-term" ref={root} />
      {missing && (
        <Stack className="console-missing" gap={6} p="lg">
          <Text fw={600}>No console on this server</Text>
          <Text size="sm" c="dimmed">
            {missing}. Start the editor with a workspace folder: its console is a shell there, where a
            coding assistant (<Code>codex</Code>, <Code>claude</Code>...) can build the twin with you:
          </Text>
          <Code block>just editor</Code>
          <Text size="sm" c="dimmed">
            or <Code>agrotwin serve --web web/dist --console ~/agrotwin</Code>.
          </Text>
        </Stack>
      )}
    </Box>
  );
}
