// The palette: every op of the engine by sector, group and family, searchable. Each op is a card
// that drags onto the canvas (it lands where it is dropped) or is added by a click; the cursor
// over one says what it is for.

import { Accordion, Box, CloseButton, Group, ScrollArea, Skeleton, Stack, Text, TextInput, UnstyledButton } from "@mantine/core";
import {
  IconArrowBarRight,
  IconArrowBarToRight,
  IconBell,
  IconBug,
  IconClock,
  IconFileExport,
  IconFileImport,
  IconGripVertical,
  IconPlayerPlay,
  IconPlugConnected,
  IconPlus,
  IconSearch,
} from "@tabler/icons-react";
import { useMemo, useRef, useState } from "react";
import { opTip, sectorColor } from "../explain";
import type { OpDoc } from "../api";
import { sections, type Family } from "../palette";
import { add, HTTP_IN, HTTP_OUT, importRaster, SIDES, type State } from "../store";
import { OP_DRAG } from "./drag";
import { Tip } from "../tip";
import { opIcon } from "./opIcons";

const tip = new Tip();

function OpIcon({ op }: { op: OpDoc }) {
  const Icon = opIcon(op);
  const color = sectorColor(op.sector);
  return (
    <Box className="op-icon" style={{ color, background: `color-mix(in srgb, ${color} 16%, transparent)` }}>
      <Icon size={15} stroke={1.8} />
    </Box>
  );
}

function Ops({ family, state }: { family: Family; state: State }) {
  const sectors = state.describe?.sectors ?? [];
  return (
    <>
      {family.family && (
        <Text size="xs" c="dimmed" fw={600} pl={10} mt={6} mb={2}>
          {family.family}
        </Text>
      )}
      {family.ops.map((o) => (
        <UnstyledButton
          key={o.op}
          className="op"
          draggable
          onDragStart={(e) => {
            tip.hide();
            e.dataTransfer.setData(OP_DRAG, o.op);
            e.dataTransfer.effectAllowed = "copy";
            e.dataTransfer.setDragImage(e.currentTarget, 16, 14);
          }}
          onClick={() => {
            tip.hide();
            void add(o.op);
          }}
          onPointerMove={(e) => tip.show(o.op, () => opTip(o, sectors.find((s) => s.key === o.sector)), e)}
          onPointerLeave={() => tip.hide()}
          aria-label={`Add ${o.title}`}
        >
          <IconGripVertical size={13} className="op-grip" />
          <OpIcon op={o} />
          <Text size="sm" truncate style={{ flex: 1 }}>
            {o.title}
          </Text>
          <IconPlus size={14} className="op-add" />
        </UnstyledButton>
      ))}
    </>
  );
}

/** The first card of the raster sector: a GeoTIFF from the computer, as a new layer. */
function ImportRaster() {
  const file = useRef<HTMLInputElement>(null);
  const color = sectorColor("raster");
  return (
    <>
      <UnstyledButton className="op" onClick={() => file.current?.click()} aria-label="Import a raster" title="A GeoTIFF from your computer (a drone flight, a soil map, a DEM) as a new layer.">
        <Box className="op-grip" w={13} />
        <Box className="op-icon" style={{ color, background: `color-mix(in srgb, ${color} 16%, transparent)` }}>
          <IconFileImport size={15} stroke={1.8} />
        </Box>
        <Text size="sm" truncate style={{ flex: 1 }}>
          Import raster (GeoTIFF)
        </Text>
        <IconPlus size={14} className="op-add" />
      </UnstyledButton>
      <input
        ref={file}
        type="file"
        accept=".tif,.tiff,image/tiff"
        hidden
        onChange={(e) => {
          const chosen = e.currentTarget.files?.[0];
          e.currentTarget.value = "";
          if (chosen) void importRaster(chosen);
        }}
      />
    </>
  );
}

/**
 * Where a flow starts and what it does with its layers, as in Node-RED: not ops of the engine but
 * nodes that stand for the twin's endpoints, triggers, debug and inject entries (`sides.ts`).
 */
const INPUTS = [
  { id: HTTP_IN, title: "HTTP in", tip: "A request brings the plot (?bbox= or a POSTed GeoJSON). Wire it to a Shape.", Icon: IconArrowBarRight, color: "#f08c00" },
  { id: "side:inject", title: SIDES["side:inject"].title, tip: SIDES["side:inject"].what, Icon: IconPlayerPlay, color: "#4c8fd6" },
  { id: "side:schedule", title: SIDES["side:schedule"].title, tip: SIDES["side:schedule"].what, Icon: IconClock, color: "#4c8fd6" },
];
const OUTPUTS = [
  { id: "side:debug", title: SIDES["side:debug"].title, tip: SIDES["side:debug"].what, Icon: IconBug, color: "#5a9e4b" },
  {
    id: HTTP_OUT,
    title: "HTTP out",
    tip: "A URL that answers with a step while the twin runs: an image, a map page, a GeoTIFF, GeoJSON or a value. Wire a step into it.",
    Icon: IconArrowBarToRight,
    color: "#0ca678",
  },
  { id: "side:file", title: SIDES["side:file"].title, tip: SIDES["side:file"].what, Icon: IconFileExport, color: "#b5813a" },
  { id: "side:notify", title: SIDES["side:notify"].title, tip: SIDES["side:notify"].what, Icon: IconBell, color: "#b5813a" },
  { id: "side:modbus", title: SIDES["side:modbus"].title, tip: SIDES["side:modbus"].what, Icon: IconPlugConnected, color: "#b5813a" },
];
type Pseudo = (typeof INPUTS)[number];

function PseudoOps({ items }: { items: Pseudo[] }) {
  return (
    <Box mb={4}>
      {items.map(({ id, title, tip: help, Icon, color }) => (
        <UnstyledButton
          key={id}
          className="op"
          draggable
          title={help}
          onDragStart={(e) => {
            e.dataTransfer.setData(OP_DRAG, id);
            e.dataTransfer.effectAllowed = "copy";
            e.dataTransfer.setDragImage(e.currentTarget, 16, 14);
          }}
          onClick={() => void add(id)}
          aria-label={`Add ${title}`}
        >
          <IconGripVertical size={13} className="op-grip" />
          <Box className="op-icon" style={{ color, background: `color-mix(in srgb, ${color} 16%, transparent)` }}>
            <Icon size={15} stroke={1.8} />
          </Box>
          <Text size="sm" truncate style={{ flex: 1 }}>
            {title}
          </Text>
          <IconPlus size={14} className="op-add" />
        </UnstyledButton>
      ))}
    </Box>
  );
}

/** The pseudo-ops of a section that match `query` (all of them when there is none). */
function matching(items: Pseudo[], query: string): Pseudo[] {
  const q = query.trim().toLowerCase();
  return q ? items.filter((i) => `${i.title} ${i.tip}`.toLowerCase().includes(q)) : items;
}

function PseudoSection({ value, title, hint, color, items }: { value: string; title: string; hint: string; color: string; items: Pseudo[] }) {
  if (!items.length) return null;
  return (
    <Accordion.Item value={value}>
      <Accordion.Control title={hint}>
        <Group gap={8} wrap="nowrap">
          <Box className="sector-dot" style={{ background: color }} />
          <Text size="xs" fw={700} tt="uppercase" c="dimmed" style={{ letterSpacing: "0.06em" }}>
            {title}
          </Text>
        </Group>
      </Accordion.Control>
      <Accordion.Panel>
        <PseudoOps items={items} />
      </Accordion.Panel>
    </Accordion.Item>
  );
}

export function Palette({ state }: { state: State }) {
  const [query, setQuery] = useState("");
  const doc = state.describe;
  const list = useMemo(() => (doc ? sections(doc, query) : []), [doc, query]);
  const [open, setOpen] = useState<string[] | undefined>(undefined);
  // Everything open until the user folds a sector; a search opens what it finds.
  const value = query ? ["inputs", "outputs", ...list.map((s) => s.sector.key)] : (open ?? ["inputs", "outputs", ...list.map((s) => s.sector.key)]);

  return (
    <Stack gap={0} h="100%">
      <Box p="sm" pb={6}>
        <TextInput
          placeholder="Search: rain, formula, zones…"
          leftSection={<IconSearch size={15} />}
          rightSection={query && <CloseButton size="sm" onClick={() => setQuery("")} aria-label="Clear search" />}
          value={query}
          onChange={(e) => setQuery(e.currentTarget.value)}
          spellCheck={false}
        />
        <Text size="xs" c="dimmed" mt={6}>
          Drag a step onto the canvas, or click it to add it.
        </Text>
      </Box>
      <ScrollArea style={{ flex: 1 }} type="hover" scrollbarSize={8} px="xs" pb="md">
        {!doc && (
          <Stack gap={8} p="xs">
            {Array.from({ length: 8 }, (_, i) => (
              <Skeleton key={i} h={22} w={`${60 + ((i * 17) % 35)}%`} />
            ))}
          </Stack>
        )}
        {doc && !list.length && !matching([...INPUTS, ...OUTPUTS], query).length && (
          <Text size="sm" c="dimmed" ta="center" mt="lg">
            Nothing matches “{query}”.
          </Text>
        )}
        <Accordion multiple value={value} onChange={setOpen} variant="default" chevronPosition="right" className="palette">
          {doc && (
            <PseudoSection value="inputs" title="Inputs" hint="Where a flow starts: a request, a test message, a time of day" color="#4c8fd6" items={matching(INPUTS, query)} />
          )}
          {list.map(({ sector, groups }) => (
            <Accordion.Item key={sector.key} value={sector.key}>
              <Accordion.Control title={sector.summary}>
                <Group gap={8} wrap="nowrap">
                  <Box className="sector-dot" style={{ background: sectorColor(sector.key) }} />
                  <Text size="xs" fw={700} tt="uppercase" c="dimmed" style={{ letterSpacing: "0.06em" }}>
                    {sector.title}
                  </Text>
                </Group>
              </Accordion.Control>
              <Accordion.Panel>
                {sector.key === "raster" && <ImportRaster />}
                {groups.map(({ group, families }) => (
                  <Box key={group?.key ?? ""} mb={4}>
                    {group && (
                      <Text size="xs" fw={700} pl={10} mt={6} title={group.summary}>
                        {group.title}
                      </Text>
                    )}
                    {families.map((f) => (
                      <Ops key={f.family ?? ""} family={f} state={state} />
                    ))}
                  </Box>
                ))}
              </Accordion.Panel>
            </Accordion.Item>
          ))}
          {doc && (
            <PseudoSection value="outputs" title="Outputs" hint="What the twin does with a step: show it, answer a URL, write a file, send a message" color="#5a9e4b" items={matching(OUTPUTS, query)} />
          )}
        </Accordion>
      </ScrollArea>
    </Stack>
  );
}
