// The palette: every op of the engine by sector, group and family, searchable. Each op is a card
// that drags onto the canvas (it lands where it is dropped) or is added by a click; the cursor
// over one says what it is for.

import { Accordion, Box, CloseButton, Group, ScrollArea, Skeleton, Stack, Text, TextInput, UnstyledButton } from "@mantine/core";
import { IconArrowBarToRight, IconArrowBarRight, IconFileImport, IconGripVertical, IconPlus, IconSearch } from "@tabler/icons-react";
import { useMemo, useRef, useState } from "react";
import { opTip, sectorColor } from "../explain";
import type { OpDoc } from "../api";
import { sections, type Family } from "../palette";
import { add, HTTP_IN, HTTP_OUT, importRaster, type State } from "../store";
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

/** HTTP in and HTTP out: where a flow starts from a request and where it answers. Not ops: cards. */
const HTTP_CARDS = [
  {
    id: HTTP_IN,
    title: "HTTP in",
    tip: "A request brings the plot (?bbox= or a POSTed GeoJSON). Wire it to a Shape.",
    Icon: IconArrowBarRight,
    color: "#f08c00",
  },
  {
    id: HTTP_OUT,
    title: "HTTP out",
    tip: "A URL that answers with a step while the twin runs: an image, a GeoTIFF, GeoJSON or a value. Wire a step into it.",
    Icon: IconArrowBarToRight,
    color: "#0ca678",
  },
];

function HttpCards() {
  return (
    <Box mb={4}>
      {HTTP_CARDS.map(({ id, title, tip: help, Icon, color }) => (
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

export function Palette({ state }: { state: State }) {
  const [query, setQuery] = useState("");
  const doc = state.describe;
  const list = useMemo(() => (doc ? sections(doc, query) : []), [doc, query]);
  const [open, setOpen] = useState<string[] | undefined>(undefined);
  // Everything open until the user folds a sector; a search opens what it finds.
  const value = query ? ["http", ...list.map((s) => s.sector.key)] : (open ?? ["http", ...list.map((s) => s.sector.key)]);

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
        {doc && !list.length && (
          <Text size="sm" c="dimmed" ta="center" mt="lg">
            Nothing matches “{query}”.
          </Text>
        )}
        <Accordion multiple value={value} onChange={setOpen} variant="default" chevronPosition="right" className="palette">
          {doc && (!query || "http in out request url answer".includes(query.trim().toLowerCase())) && (
            <Accordion.Item value="http">
              <Accordion.Control title="Where a flow starts from a request, and where it answers">
                <Group gap={8} wrap="nowrap">
                  <Box className="sector-dot" style={{ background: "#f08c00" }} />
                  <Text size="xs" fw={700} tt="uppercase" c="dimmed" style={{ letterSpacing: "0.06em" }}>
                    HTTP
                  </Text>
                </Group>
              </Accordion.Control>
              <Accordion.Panel>
                <HttpCards />
              </Accordion.Panel>
            </Accordion.Item>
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
        </Accordion>
      </ScrollArea>
    </Stack>
  );
}
