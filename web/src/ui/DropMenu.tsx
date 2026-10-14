// The steps offered where a wire was dropped on no node: those the engine suggests first, then
// every step that can read it, to search by name. The one picked is added there, already wired.

import { Box, Popover, ScrollArea, Stack, Text, TextInput, UnstyledButton } from "@mantine/core";
import { IconSearch } from "@tabler/icons-react";
import { useState } from "react";
import type { OpDoc } from "../api";
import { newest, sectorColor } from "../explain";
import { node, opKey } from "../graph";
import { givesShapeOut, nextOps } from "../next";
import { addAtDrop, addClasses, closeDropMenu, type State } from "../store";
import { useSuggested } from "./suggested";

/** The most steps listed at once; searching narrows them. */
const MOST = 40;

type Row = { op: OpDoc; from?: string; why: string };

function label(o: OpDoc): string {
  return o.family && !o.title.includes(o.family) ? `${o.title} · ${o.family}` : o.title;
}

/** Whether `o` is what `query` looks for: by title, op, family or tags. */
function matches(o: OpDoc, query: string): boolean {
  const words = [o.title, o.op, o.family ?? "", ...(o.tags ?? [])].join(" ").toLowerCase();
  return query
    .toLowerCase()
    .split(/\s+/)
    .filter(Boolean)
    .every((w) => words.includes(w));
}

export function DropMenu({ state }: { state: State }) {
  const drop = state.dropMenu;
  // A new menu for each drop, so the search starts empty.
  return drop ? <Menu key={`${drop.from}@${drop.client.x},${drop.client.y}`} state={state} /> : null;
}

function Menu({ state }: { state: State }) {
  const drop = state.dropMenu!;
  const [query, setQuery] = useState("");
  const doc = state.describe;
  const base = node(state.graph, drop.from.split(".")[0]);
  const suggested = useSuggested(drop.from, state.graph);
  if (!doc) return null;
  const shape = givesShapeOut(base ? state.ops.get(opKey(base)) : undefined, state.specs[drop.from]);
  const order = (o: OpDoc) => doc.sectors.findIndex((x) => x.key === o.sector);
  const fitting = nextOps(newest(doc.ops), shape).sort((a, b) => order(a) - order(b));
  const top: Row[] = suggested.flatMap((s) => {
    const op = doc.ops.find((o) => o.op === s.op);
    return op ? [{ op, from: s.from, why: s.why }] : [];
  });
  const rest: Row[] = fitting
    .filter((o) => !top.some((t) => t.op.op === o.op) && (query ? true : !o.search_only))
    .map((o) => ({ op: o, why: (o.help || o.summary).replace(/`/g, "") }));
  const rows = (query ? [...top, ...rest].filter((r) => matches(r.op, query)) : [...top, ...rest]).slice(0, MOST);
  const pick = (r: Row) => {
    if (r.op.op === "core/reclassify@2") {
      closeDropMenu();
      void addClasses(r.from ?? drop.from);
    } else addAtDrop(r.op, r.from);
  };
  return (
    <Popover opened onClose={closeDropMenu} position="bottom-start" offset={4} width={340} shadow="md" withinPortal trapFocus closeOnEscape>
      <Popover.Target>
        <div style={{ position: "fixed", left: drop.client.x, top: drop.client.y, width: 1, height: 1 }} />
      </Popover.Target>
      <Popover.Dropdown p={6}>
        <Stack gap={6}>
          <TextInput
            size="xs"
            autoFocus
            leftSection={<IconSearch size={13} />}
            placeholder={`A step that reads ${drop.from}…`}
            value={query}
            onChange={(e) => setQuery(e.currentTarget.value)}
            onKeyDown={(e) => {
              if (e.key === "Enter" && rows[0]) pick(rows[0]);
            }}
          />
          <ScrollArea.Autosize mah={360} type="hover" scrollbarSize={6}>
            <Stack gap={0}>
              {!query && top.length > 0 && (
                <Text size="xs" c="dimmed" px={6} pt={2}>
                  Suggested
                </Text>
              )}
              {rows.map((r, i) => (
                <Box key={r.op.op}>
                  {!query && i === top.length && top.length > 0 && (
                    <Text size="xs" c="dimmed" px={6} pt={6}>
                      Every step that reads it
                    </Text>
                  )}
                  <UnstyledButton className="drop-row" w="100%" px={6} py={4} onClick={() => pick(r)}>
                    <Box style={{ display: "flex", gap: 8, alignItems: "center" }}>
                      <Box className="op-dot" style={{ background: sectorColor(r.op.sector), flex: "none" }} />
                      <Box style={{ minWidth: 0 }}>
                        <Text size="sm" truncate>
                          {label(r.op)}
                        </Text>
                        <Text size="xs" c="dimmed" lineClamp={1}>
                          {r.from && r.from !== drop.from ? `Reads ${r.from}. ${r.why}` : r.why}
                        </Text>
                      </Box>
                    </Box>
                  </UnstyledButton>
                </Box>
              ))}
              {rows.length === 0 && (
                <Text size="sm" c="dimmed" p={6}>
                  No step that reads {drop.from} is called that.
                </Text>
              )}
            </Stack>
          </ScrollArea.Autosize>
        </Stack>
      </Popover.Dropdown>
    </Popover>
  );
}
