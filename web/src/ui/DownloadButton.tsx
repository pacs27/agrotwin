// A button that downloads a step's layer as a file (a grid as a GeoTIFF; zones, points and shapes
// as GeoJSON) or the map as it is drawn now as a JPEG.

import { ActionIcon, Menu, Tooltip } from "@mantine/core";
import { IconDownload, IconFileTypeJpg, IconMap2 } from "@tabler/icons-react";
import { downloadAs, downloadLayer, snapshotMap, type State } from "../store";

export function DownloadButton({ id, state }: { id: string; state: State }) {
  const how = downloadAs(id);
  if (!how) return null;
  return (
    <Menu position="top-end" shadow="md">
      <Menu.Target>
        <Tooltip label="Download">
          <ActionIcon size="sm" variant="subtle" aria-label={`Download ${id}`} disabled={state.computing.has(id)}>
            <IconDownload size={15} />
          </ActionIcon>
        </Tooltip>
      </Menu.Target>
      <Menu.Dropdown>
        <Menu.Item leftSection={<IconMap2 size={15} />} onClick={() => void downloadLayer(id)}>
          {how.format === "cog" ? "GeoTIFF (.tif)" : "GeoJSON (.geojson)"}
        </Menu.Item>
        <Menu.Item leftSection={<IconFileTypeJpg size={15} />} onClick={() => void snapshotMap(id)}>
          Map as it looks (.jpg)
        </Menu.Item>
      </Menu.Dropdown>
    </Menu>
  );
}
