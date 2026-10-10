// The palette: every op of the engine by sector, in one flat list per sector, searchable. Each op is a card
// that drags onto the canvas (it lands where it is dropped) or is added by a click; the cursor
// over one says what it is for.

import { Accordion, ActionIcon, Badge, Box, CloseButton, Group, ScrollArea, Skeleton, Stack, Text, TextInput, UnstyledButton } from "@mantine/core";
import {
  IconArrowBarRight,
  IconArrowBarToRight,
  IconBrowser,
  IconBraces,
  IconMap2,
  IconPhoto,
  IconTable,
  IconVectorTriangle,
  IconBell,
  IconBrain,
  IconBug,
  IconClock,
  IconFileExport,
  IconFileImport,
  IconPlayerPlay,
  IconPlugConnected,
  IconPlus,
  IconSearch,
  IconStar,
  IconStarFilled,
} from "@tabler/icons-react";
import { useMemo, useRef, useState } from "react";
import { opTip, sectorColor } from "../explain";
import type { OpDoc } from "../api";
import { hidden, opName, sections, starred, topTags } from "../palette";
import { OUT_CARDS } from "../graph";
import { add, addModel, HTTP_IN, importRaster, outCard, SIDES, toggleFavourite, type State } from "../store";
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

function Ops({ ops, state }: { ops: OpDoc[]; state: State }) {
  const sectors = state.describe?.sectors ?? [];
  return (
    <>
      {ops.map((o) => {
        const fav = state.favourites.includes(opName(o.op));
        return (
          <Box key={o.op} className={fav ? "op-row starred" : "op-row"}>
            <UnstyledButton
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
              <OpIcon op={o} />
              <Text size="sm" truncate style={{ flex: 1 }}>
                {o.title}
              </Text>
              <IconPlus size={14} className="op-add" />
            </UnstyledButton>
            <ActionIcon
              className="op-star"
              size="sm"
              variant="subtle"
              color={fav ? "yellow" : "gray"}
              onClick={() => void toggleFavourite(o.op)}
              aria-label={fav ? `Remove ${o.title} from favourites` : `Add ${o.title} to favourites`}
              title={fav ? "Remove from favourites" : "Add to favourites: listed first, always"}
            >
              {fav ? <IconStarFilled size={13} /> : <IconStar size={13} />}
            </ActionIcon>
          </Box>
        );
      })}
    </>
  );
}

/** Chips under the search box: the tags most steps share; a click searches for one. */
function Tags({ tags, query, setQuery }: { tags: string[]; query: string; setQuery: (q: string) => void }) {
  if (!tags.length) return null;
  const q = query.trim().toLowerCase();
  return (
    <Group gap={4} px="sm" pb={6} className="palette-tags">
      {tags.map((t) => (
        <Badge
          key={t}
          size="sm"
          radius="sm"
          variant={q === t.toLowerCase() ? "filled" : "light"}
          color="gray"
          style={{ cursor: "pointer", textTransform: "none" }}
          onClick={() => setQuery(q === t.toLowerCase() ? "" : t)}
        >
          {t}
        </Badge>
      ))}
    </Group>
  );
}

/** The first card of the raster sector: a GeoTIFF from the computer, as a new layer. */
function ImportRaster() {
  const file = useRef<HTMLInputElement>(null);
  const color = sectorColor("raster");
  return (
    <>
      <UnstyledButton className="op" onClick={() => file.current?.click()} aria-label="Import a raster" title="A GeoTIFF from your computer (a drone flight, a soil map, a DEM) as a new layer.">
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

/** The first card of Models: paste a model's HuggingFace link and it is added, kept for every twin. */
function AddModel() {
  const [open, setOpen] = useState(false);
  const [ref, setRef] = useState("");
  const [busy, setBusy] = useState(false);
  const color = sectorColor("models");
  const submit = async () => {
    if (!ref.trim() || busy) return;
    setBusy(true);
    const done = await addModel(ref.trim());
    setBusy(false);
    if (done) {
      setRef("");
      setOpen(false);
    }
  };
  if (!open)
    return (
      <UnstyledButton
        className="op"
        onClick={() => setOpen(true)}
        aria-label="Add a model"
        title="A model shared on HuggingFace (ONNX weights and a card): paste its link. It is kept for every twin, and a twin that uses it pins its version."
      >
        <Box className="op-icon" style={{ color, background: `color-mix(in srgb, ${color} 16%, transparent)` }}>
          <IconBrain size={15} stroke={1.8} />
        </Box>
        <Text size="sm" truncate style={{ flex: 1 }}>
          Add a model (HuggingFace link)
        </Text>
        <IconPlus size={14} className="op-add" />
      </UnstyledButton>
    );
  return (
    <Group gap={4} wrap="nowrap" px={4} py={4}>
      <TextInput
        size="xs"
        style={{ flex: 1 }}
        placeholder="huggingface.co/owner/model"
        aria-label="Link of the model"
        value={ref}
        autoFocus
        disabled={busy}
        spellCheck={false}
        onChange={(e) => setRef(e.currentTarget.value)}
        onKeyDown={(e) => {
          if (e.key === "Enter") void submit();
          else if (e.key === "Escape") setOpen(false);
        }}
      />
      <ActionIcon size="md" variant="light" loading={busy} onClick={() => void submit()} aria-label="Add the model" disabled={!ref.trim()}>
        <IconPlus size={14} />
      </ActionIcon>
    </Group>
  );
}

/**
 * Where a flow starts and what it does with its layers: not ops of the engine but
 * nodes that stand for the twin's endpoints, triggers, debug and inject entries (`sides.ts`).
 */
/** The icon of each out card, by format. */
const OUT_ICONS: Record<string, typeof IconArrowBarToRight> = {
  png: IconPhoto,
  cog: IconMap2,
  geojson: IconVectorTriangle,
  json: IconBraces,
  csv: IconTable,
  map: IconBrowser,
};

const INPUTS = [
  { id: HTTP_IN, title: "HTTP in", tip: "A request brings the plot (?bbox= or a POSTed GeoJSON). Wire it to a Shape.", Icon: IconArrowBarRight, color: "#f08c00" },
  { id: "side:inject", title: SIDES["side:inject"].title, tip: SIDES["side:inject"].what, Icon: IconPlayerPlay, color: "#4c8fd6" },
  { id: "side:schedule", title: SIDES["side:schedule"].title, tip: SIDES["side:schedule"].what, Icon: IconClock, color: "#4c8fd6" },
];
const OUTPUTS = [
  { id: "side:debug", title: SIDES["side:debug"].title, tip: SIDES["side:debug"].what, Icon: IconBug, color: "#5a9e4b" },
  // One out card per format: each answers the request of an HTTP in before it in one way.
  ...OUT_CARDS.map((c) => ({
    id: outCard(c.format),
    title: c.title,
    tip: `Answers the request of an HTTP in before it while the twin runs with ${c.what}. Wire a step into it.`,
    Icon: OUT_ICONS[c.format] ?? IconArrowBarToRight,
    color: "#0ca678",
  })),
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
  const list = useMemo(() => {
    if (!doc) return [];
    const found = sections(doc, query, state.favourites);
    // Models is always there, even empty, so a model can be added; a search that names it keeps it.
    const models = doc.sectors.find((s) => s.key === "models");
    const named = !query.trim() || `${models?.title} ${models?.summary} huggingface`.toLowerCase().includes(query.trim().toLowerCase());
    if (!models || found.some((s) => s.sector.key === "models") || !named) return found;
    const order = (k: string) => doc.sectors.findIndex((s) => s.key === k);
    return [...found, { sector: models, groups: [] }].sort((a, b) => order(a.sector.key) - order(b.sector.key));
  }, [doc, query, state.favourites]);
  const favourites = useMemo(() => (doc ? starred(doc, state.favourites) : []), [doc, state.favourites]);
  const tags = useMemo(() => (doc ? topTags(doc, 10) : []), [doc]);
  const more = doc ? hidden(doc) : 0;
  const [open, setOpen] = useState<string[] | undefined>(undefined);
  // Everything open until the user folds a sector; a search opens what it finds.
  const value = query
    ? ["inputs", "outputs", ...list.map((s) => s.sector.key)]
    : (open ?? ["favourites", "inputs", "outputs", ...list.map((s) => s.sector.key)]);

  return (
    <Stack gap={0} h="100%">
      <Box p="sm" pb={4}>
        <TextInput
          placeholder="Search"
          leftSection={<IconSearch size={15} />}
          rightSection={query && <CloseButton size="sm" onClick={() => setQuery("")} aria-label="Clear search" />}
          value={query}
          onChange={(e) => setQuery(e.currentTarget.value)}
          spellCheck={false}
        />
      </Box>
      {doc && <Tags tags={tags} query={query} setQuery={setQuery} />}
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
          {doc && !query && favourites.length > 0 && (
            <Accordion.Item value="favourites">
              <Accordion.Control title="The steps you starred: always here, first">
                <Group gap={8} wrap="nowrap">
                  <IconStarFilled size={11} color="var(--mantine-color-yellow-6)" />
                  <Text size="xs" fw={700} tt="uppercase" c="dimmed" style={{ letterSpacing: "0.06em" }}>
                    Favourites
                  </Text>
                </Group>
              </Accordion.Control>
              <Accordion.Panel>
                <Ops ops={favourites} state={state} />
              </Accordion.Panel>
            </Accordion.Item>
          )}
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
                {sector.key === "models" && <AddModel />}
                <Ops ops={groups.flatMap((g) => g.families.flatMap((f) => f.ops))} state={state} />
              </Accordion.Panel>
            </Accordion.Item>
          ))}
          {doc && (
            <PseudoSection value="outputs" title="Outputs" hint="What the twin does with a step: show it, answer a URL, write a file, send a message" color="#5a9e4b" items={matching(OUTPUTS, query)} />
          )}
        </Accordion>
        {doc && !query && more > 0 && (
          <Text size="xs" c="dimmed" ta="center" mt="sm" px="sm">
            {more} more specialist steps are listed when you search (streams, curvature, landforms…). Star one to keep it here.
          </Text>
        )}
      </ScrollArea>
    </Stack>
  );
}
