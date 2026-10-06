// What a panel is and how to use it, behind one ⓘ button in its head, so the panel itself shows
// only what can be set or read.

import { ActionIcon, Popover, Stack, Text, Tooltip } from "@mantine/core";
import { IconInfoCircle } from "@tabler/icons-react";

export function Info({ children, label = "How it works" }: { children: React.ReactNode; label?: string }) {
  return (
    <Popover position="bottom-end" width={300} shadow="md" withinPortal>
      <Popover.Target>
        <Tooltip label={label}>
          <ActionIcon variant="subtle" color="gray" aria-label={label}>
            <IconInfoCircle size={16} />
          </ActionIcon>
        </Tooltip>
      </Popover.Target>
      <Popover.Dropdown p="sm">
        <Stack gap={6} className="info-text">
          {children}
        </Stack>
      </Popover.Dropdown>
    </Popover>
  );
}

/** One paragraph of an `Info`. */
export function InfoLine({ children }: { children: React.ReactNode }) {
  return <Text size="sm">{children}</Text>;
}
