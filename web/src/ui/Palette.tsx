// The palette: every op of the engine by sector, group and family, searchable; a click adds it,
// the cursor over one says what it is for.

import { Accordion, Box, CloseButton, Group, ScrollArea, Skeleton, Stack, Text, TextInput, UnstyledButton } from "@mantine/core";
import { IconSearch } from "@tabler/icons-react";
import { useMemo, useState } from "react";
import { opTip, sectorColor } from "../explain";
import { sections, type Family } from "../palette";
import { add, type State } from "../store";
import { Tip } from "../tip";

const tip = new Tip();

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
          onClick={() => {
            tip.hide();
            void add(o.op);
          }}
          onPointerMove={(e) => tip.show(o.op, () => opTip(o, sectors.find((s) => s.key === o.sector)), e)}
          onPointerLeave={() => tip.hide()}
        >
          <Box className="op-dot" style={{ background: sectorColor(o.sector) }} />
          <Text size="sm" truncate>
            {o.title}
          </Text>
        </UnstyledButton>
      ))}
    </>
  );
}

export function Palette({ state }: { state: State }) {
  const [query, setQuery] = useState("");
  const doc = state.describe;
  const list = useMemo(() => (doc ? sections(doc, query) : []), [doc, query]);
  const [open, setOpen] = useState<string[] | undefined>(undefined);
  // Everything open until the user folds a sector; a search opens what it finds.
  const value = query ? list.map((s) => s.sector.key) : (open ?? list.map((s) => s.sector.key));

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
