// The first card of the raster sector: GeoTIFFs as new layers, from the computer (files or a whole
// folder), from a link someone shared (Google Drive, Dropbox, OneDrive, a bucket, any address) or
// from the user's own Google Drive, browsed with their Google account.

import { Anchor, Box, Breadcrumbs, Button, Checkbox, Group, Loader, Modal, ScrollArea, Stack, Tabs, Text, TextInput, UnstyledButton } from "@mantine/core";
import { IconBrandGoogleDrive, IconCloudDownload, IconDeviceDesktop, IconFile, IconFileImport, IconFolder, IconLink, IconPlus, IconSearch } from "@tabler/icons-react";
import { useCallback, useEffect, useRef, useState } from "react";
import { useCloud } from "../cloud";
import { about, connectDrive, download, DriveExpired, folderOf, isFolder, isRaster, list, reopen, token, type DriveFile } from "../drive";
import { sectorColor } from "../explain";
import { importLink, importRasters, status } from "../store";

type Source = "computer" | "link" | "drive";

export function ImportRaster() {
  const [opened, setOpened] = useState(false);
  const [tab, setTab] = useState<Source>("computer");
  const [folder, setFolder] = useState<string | undefined>();
  const color = sectorColor("raster");
  // Back from Google after connecting Drive: open where the user was.
  useEffect(() => {
    if (reopen()) {
      setTab("drive");
      setOpened(true);
    }
  }, []);
  return (
    <>
      <UnstyledButton className="op" onClick={() => setOpened(true)} aria-label="Import a raster" title="GeoTIFFs (a drone flight, a soil map, a DEM) as new layers: from your computer, a folder, a shared link or Google Drive.">
        <Box className="op-icon" style={{ color, background: `color-mix(in srgb, ${color} 16%, transparent)` }}>
          <IconFileImport size={15} stroke={1.8} />
        </Box>
        <Text size="sm" truncate style={{ flex: 1 }}>
          Import raster (GeoTIFF)
        </Text>
        <IconPlus size={14} className="op-add" />
      </UnstyledButton>
      <Modal opened={opened} onClose={() => setOpened(false)} title="Import raster" centered size="lg">
        <Tabs value={tab} onChange={(v) => setTab((v as Source) ?? "computer")} keepMounted={false}>
          <Tabs.List mb="md">
            <Tabs.Tab value="computer" leftSection={<IconDeviceDesktop size={15} />}>
              Computer
            </Tabs.Tab>
            <Tabs.Tab value="link" leftSection={<IconLink size={15} />}>
              Link
            </Tabs.Tab>
            <Tabs.Tab value="drive" leftSection={<IconBrandGoogleDrive size={15} />}>
              Google Drive
            </Tabs.Tab>
          </Tabs.List>
          <Tabs.Panel value="computer">
            <FromComputer done={() => setOpened(false)} />
          </Tabs.Panel>
          <Tabs.Panel value="link">
            <FromLink
              done={() => setOpened(false)}
              driveFolder={(id) => {
                setFolder(id);
                setTab("drive");
              }}
            />
          </Tabs.Panel>
          <Tabs.Panel value="drive">
            <FromDrive start={folder} done={() => setOpened(false)} />
          </Tabs.Panel>
        </Tabs>
      </Modal>
    </>
  );
}

function FromComputer({ done }: { done: () => void }) {
  const files = useRef<HTMLInputElement>(null);
  const dir = useRef<HTMLInputElement | null>(null);
  const take = (list: FileList | null) => {
    const chosen = [...(list ?? [])];
    if (!chosen.length) return;
    done();
    void importRasters(chosen);
  };
  return (
    <Stack gap="sm">
      <Text size="sm" c="dimmed">
        Each GeoTIFF becomes a layer (one per band for a multi-band file). A folder brings every <code>.tif</code> in it and its subfolders.
      </Text>
      <Group>
        <Button leftSection={<IconFile size={16} />} onClick={() => files.current?.click()}>
          Files…
        </Button>
        <Button variant="light" leftSection={<IconFolder size={16} />} onClick={() => dir.current?.click()}>
          Folder…
        </Button>
      </Group>
      <input
        ref={files}
        type="file"
        accept=".tif,.tiff,image/tiff"
        multiple
        hidden
        onChange={(e) => {
          take(e.currentTarget.files);
          e.currentTarget.value = "";
        }}
      />
      <input
        ref={(el) => {
          dir.current = el;
          el?.setAttribute("webkitdirectory", "");
        }}
        type="file"
        hidden
        onChange={(e) => {
          take(e.currentTarget.files);
          e.currentTarget.value = "";
        }}
      />
    </Stack>
  );
}

function FromLink({ done, driveFolder }: { done: () => void; driveFolder: (id: string) => void }) {
  const [links, setLinks] = useState("");
  const go = async () => {
    const all = links
      .split(/\s+/)
      .map((l) => l.trim())
      .filter(Boolean);
    const folder = all.map(folderOf).find(Boolean);
    if (folder) return driveFolder(folder);
    if (!all.length) return;
    done();
    let ok = 0;
    for (const l of all) if (await importLink(l)) ok++;
    if (all.length > 1) status(`Imported ${ok} of ${all.length} links.`, ok === all.length ? "ok" : "bad");
  };
  return (
    <Stack gap="sm">
      <Text size="sm" c="dimmed">
        Paste the share link of a GeoTIFF, one per line: Google Drive, Dropbox, OneDrive or SharePoint (shared with “anyone with the link”), <code>s3://</code>,{" "}
        <code>gs://</code> or any <code>https://</code> address. This computer downloads it. A Google Drive folder opens in the Google Drive tab.
      </Text>
      <TextInput
        placeholder="https://drive.google.com/file/d/…/view"
        value={links}
        onChange={(e) => setLinks(e.currentTarget.value)}
        onKeyDown={(e) => e.key === "Enter" && void go()}
        data-autofocus
      />
      <Group justify="flex-end">
        <Button leftSection={<IconCloudDownload size={16} />} disabled={!links.trim()} onClick={() => void go()}>
          Download
        </Button>
      </Group>
    </Stack>
  );
}

interface Place {
  id: string;
  name: string;
}

const ROOTS: Place[] = [
  { id: "root", name: "My Drive" },
  { id: "shared", name: "Shared with me" },
];

function FromDrive({ start, done }: { start?: string; done: () => void }) {
  const { configured } = useCloud();
  const [auth, setAuth] = useState<string | null | undefined>(undefined);
  const [path, setPath] = useState<Place[]>([ROOTS[0]]);
  const [search, setSearch] = useState("");
  const [files, setFiles] = useState<DriveFile[] | undefined>();
  const [picked, setPicked] = useState<Set<string>>(new Set());
  const [error, setError] = useState("");

  useEffect(() => {
    void token().then((t) => setAuth(t ?? null));
  }, []);

  const failed = useCallback((e: unknown) => {
    if (e instanceof DriveExpired) setAuth(null);
    setError(String(e instanceof Error ? e.message : e));
  }, []);

  // A folder from a link: walk up to say where it is.
  useEffect(() => {
    if (!auth || !start) return;
    void (async () => {
      const trail: Place[] = [];
      let at: string | undefined = start;
      for (let i = 0; at && i < 12; i++) {
        const f = await about(auth, at);
        trail.unshift({ id: f.id, name: f.name });
        at = f.parents?.[0];
      }
      setPath(trail);
    })().catch(failed);
  }, [auth, start, failed]);

  const here = path[path.length - 1];
  useEffect(() => {
    if (!auth) return;
    setFiles(undefined);
    setError("");
    setPicked(new Set());
    const t = setTimeout(() => void list(auth, here.id, search).then(setFiles, failed), search ? 300 : 0);
    return () => clearTimeout(t);
  }, [auth, here.id, search, failed]);

  if (configured === false)
    return (
      <Text size="sm" c="dimmed">
        Google Drive is read with your Google account through the flows hub’s sign in, and this editor names no hub. Start it with one (<code>just cloud</code>, then{" "}
        <code>just editor</code>), or share the file and paste its link in the Link tab.
      </Text>
    );
  if (auth === undefined) return <Loader size="sm" />;
  if (!auth)
    return (
      <Stack gap="sm">
        <Text size="sm" c="dimmed">
          Sign in with Google to browse your Drive and pick files or a folder. The page reads Drive (read only) with your account; nothing is stored outside this browser and
          the files are downloaded to this computer.
        </Text>
        {error && (
          <Text size="sm" c="red">
            {error}
          </Text>
        )}
        <Group>
          <Button leftSection={<IconBrandGoogleDrive size={16} />} onClick={() => void connectDrive().catch(failed)}>
            Connect Google Drive
          </Button>
        </Group>
      </Stack>
    );

  const rasters = (files ?? []).filter((f) => !isFolder(f) && isRaster(f));
  const shown = (files ?? []).filter((f) => isFolder(f) || isRaster(f));
  const bring = async (chosen: DriveFile[]) => {
    if (!chosen.length) return;
    done();
    const got: File[] = [];
    for (const [i, f] of chosen.entries()) {
      status(`Downloading ${f.name} from Google Drive (${i + 1} of ${chosen.length})…`, "busy");
      try {
        got.push(await download(auth, f));
      } catch (e) {
        status(`${f.name}: ${e instanceof Error ? e.message : String(e)}`, "bad");
        return;
      }
    }
    await importRasters(got);
  };

  return (
    <Stack gap="sm">
      <Group gap="xs" wrap="nowrap">
        {ROOTS.map((r) => (
          <Button key={r.id} size="compact-sm" variant={path[0].id === r.id && !search ? "light" : "subtle"} onClick={() => (setSearch(""), setPath([r]))}>
            {r.name}
          </Button>
        ))}
        <TextInput
          size="xs"
          style={{ flex: 1 }}
          leftSection={<IconSearch size={14} />}
          placeholder="Search Drive"
          value={search}
          onChange={(e) => setSearch(e.currentTarget.value)}
        />
      </Group>
      {!search && (
        <Breadcrumbs separatorMargin={4}>
          {path.map((p, i) => (
            <Anchor key={p.id} size="sm" onClick={() => setPath(path.slice(0, i + 1))} c={i === path.length - 1 ? "dimmed" : undefined}>
              {p.name}
            </Anchor>
          ))}
        </Breadcrumbs>
      )}
      {error && (
        <Text size="sm" c="red">
          {error}
        </Text>
      )}
      <ScrollArea h={300} type="auto">
        {files === undefined ? (
          <Loader size="sm" m="sm" />
        ) : !shown.length ? (
          <Text size="sm" c="dimmed" m="sm">
            No folders or GeoTIFFs here.
          </Text>
        ) : (
          <Stack gap={2}>
            {shown.map((f) =>
              isFolder(f) ? (
                <UnstyledButton key={f.id} className="drive-row" onClick={() => (setSearch(""), setPath([...(search ? [ROOTS[0]] : path), { id: f.id, name: f.name }]))}>
                  <Group gap="xs" wrap="nowrap">
                    <IconFolder size={16} />
                    <Text size="sm" truncate>
                      {f.name}
                    </Text>
                  </Group>
                </UnstyledButton>
              ) : (
                <Checkbox
                  key={f.id}
                  className="drive-row"
                  checked={picked.has(f.id)}
                  onChange={() => {
                    const next = new Set(picked);
                    if (next.has(f.id)) next.delete(f.id);
                    else next.add(f.id);
                    setPicked(next);
                  }}
                  label={
                    <Group gap="xs" wrap="nowrap">
                      <Text size="sm" truncate>
                        {f.name}
                      </Text>
                      {f.size && (
                        <Text size="xs" c="dimmed">
                          {(Number(f.size) / 2 ** 20).toFixed(1)} MB
                        </Text>
                      )}
                    </Group>
                  }
                />
              ),
            )}
          </Stack>
        )}
      </ScrollArea>
      <Group justify="flex-end">
        {!search && rasters.length > 0 && (
          <Button variant="light" onClick={() => void bring(rasters)}>
            Import the folder ({rasters.length})
          </Button>
        )}
        <Button disabled={!picked.size} onClick={() => void bring(rasters.filter((f) => picked.has(f.id)))}>
          Import {picked.size || ""} selected
        </Button>
      </Group>
    </Stack>
  );
}
