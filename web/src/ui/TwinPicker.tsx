// The twin open, by name, in the top bar: a dropdown of the twins in the server's folder with a
// search box, where a click opens one, the pencil (or a double click on the name) renames it, and
// a name nothing matches becomes a new twin. Below them, apart, the examples that come with
// agrotwin: one opens as a new twin of the folder, which Save keeps as the user's own copy. The
// icon by the folder's name shows that folder in the file manager.

import {
  ActionIcon,
  Box,
  Button,
  FileButton,
  Group,
  Popover,
  Text,
  TextInput,
  Tooltip,
  UnstyledButton,
} from "@mantine/core";
import { useEffect, useRef, useState } from "react";
import {
  IconCheck,
  IconBook2,
  IconClipboard,
  IconChevronDown,
  IconExternalLink,
  IconFileUpload,
  IconFolderOpen,
  IconPencil,
  IconPlus,
  IconSearch,
} from "@tabler/icons-react";
import { twinFromText } from "../share";
import { listTwins, newTwin, openExample, openFile, openText, openTwin, renameTwin, revealTwins, status, type State } from "../store";

const EXT = ".twin.yaml";
const bare = (f: string) => (f.endsWith(EXT) ? f.slice(0, -EXT.length) : f);

interface Props {
  state: State;
  /** Runs `go` now, or after "lose the changes?" when there are some. */
  careful: (title: string, go: () => void) => void;
  /** What opens the dropdown instead of the twin's name (the tabs' plus); `toggle` opens and closes it. */
  target?: (toggle: () => void) => React.ReactNode;
  /** What the dropdown shows first (a new run of the twin open); `close` closes it. */
  top?: (close: () => void) => React.ReactNode;
  /** A twin picked that is open already: when it answers true, it took it (a copy is offered). */
  again?: (file: string) => boolean;
}

export function TwinPicker({ state, careful, target, top, again }: Props) {
  const twins = state.twins;
  const [opened, setOpened] = useState(false);
  const [query, setQuery] = useState("");
  // The file being renamed, and the name typed so far.
  const [renaming, setRenaming] = useState<{ file: string; name: string } | null>(null);
  const search = useRef<HTMLInputElement>(null);

  useEffect(() => {
    void listTwins();
  }, []);
  useEffect(() => {
    if (!opened) return;
    void listTwins();
    setQuery("");
    setRenaming(null);
    // Typing goes to the search as soon as the dropdown shows.
    const t = setTimeout(() => search.current?.focus(), 30);
    return () => clearTimeout(t);
  }, [opened]);

  const current = state.twinFile && twins ? twins.current : undefined;
  const words = query.trim().toLowerCase();
  const files = (twins?.files ?? []).filter((f) => bare(f).toLowerCase().includes(words));
  const exact = (twins?.files ?? []).some((f) => bare(f).toLowerCase() === bare(words));
  const examples = (twins?.examples ?? []).filter((e) => `${bare(e.name).replace(/_/g, " ")} ${e.about}`.toLowerCase().includes(words));

  const open = (f: string) => {
    setOpened(false);
    if (again?.(f)) return;
    if (f !== current) careful(`Open ${bare(f)}?`, () => void openTwin(f));
  };
  const example = (name: string) => {
    setOpened(false);
    careful(`Open the example ${bare(name)}?`, () => void openExample(name));
  };
  const create = () => {
    const name = query.trim();
    setOpened(false);
    careful(`Start ${bare(name)}?`, () => void newTwin(name));
  };
  // Enter and the blur that follows both land here: the first one renames.
  const rename = async () => {
    if (!renaming) return;
    const { file, name } = renaming;
    setRenaming(null);
    if (name.trim() && bare(name.trim()) !== bare(file) && !(await renameTwin(name.trim(), file))) {
      setRenaming({ file, name });
    }
  };
  const renameInput = (file: string, size: "xs" | "sm") => (
    <TextInput
      size={size}
      autoFocus
      value={renaming?.name ?? ""}
      onChange={(e) => setRenaming({ file, name: e.currentTarget.value })}
      onFocus={(e) => e.currentTarget.select()}
      onKeyDown={(e) => {
        e.stopPropagation();
        if (e.key === "Enter") void rename();
        if (e.key === "Escape") setRenaming(null);
      }}
      onBlur={() => void rename()}
      rightSection={<Text size="xs" c="dimmed">{EXT}</Text>}
      rightSectionWidth={72}
      aria-label={`New name for ${bare(file)}`}
    />
  );

  // Without a folder on the server (a twin from this computer only), Open is just the file picker.
  if (!twins && !target) {
    return (
      <FileButton onChange={(f) => f && careful(`Open ${f.name}?`, () => void openFile(f))} accept=".yaml,.yml">
        {(props) => (
          <Button {...props} variant="subtle" color="gray" size="compact-sm" leftSection={<IconFolderOpen size={16} />}>
            Open
          </Button>
        )}
      </FileButton>
    );
  }

  // The name of the twin open, renamed in place.
  if (!twins) return null;
  if (!target && renaming && current && renaming.file === current && !opened) {
    return <Box w={240}>{renameInput(current, "xs")}</Box>;
  }

  // A twin someone sent as a message (Share ▸ WhatsApp, Copy as text), copied from the chat.
  const fromClipboard = async () => {
    setOpened(false);
    let text = "";
    try {
      text = twinFromText(await navigator.clipboard.readText());
    } catch (e) {
      status(`Could not read the clipboard: ${(e as Error).message}`, "bad");
      return;
    }
    if (!text) return status("The clipboard is empty: copy the whole message with the twin first.", "bad");
    careful("Open the twin in the clipboard?", () => void openText(text, "the twin from the clipboard"));
  };

  const renameCurrent = () => {
    if (!current) return;
    setOpened(false);
    setRenaming({ file: current, name: bare(current) });
  };

  return (
    <Group gap={0} wrap="nowrap" miw={0}>
      <Popover opened={opened} onChange={setOpened} position="bottom-start" width="min(360px, calc(100vw - 16px))" shadow="md" trapFocus>
        <Popover.Target>
          {target ? (
            <Box component="span" style={{ display: "inline-flex" }}>
              {target(() => setOpened((o) => !o))}
            </Box>
          ) : (
          <Button
            variant="subtle"
            color="gray"
            size="compact-sm"
            leftSection={<IconFolderOpen size={16} />}
            rightSection={<IconChevronDown size={14} />}
            onClick={() => setOpened((o) => !o)}
            onDoubleClick={renameCurrent}
            maw={260}
            miw={0}
            styles={{ inner: { minWidth: 0 }, label: { overflow: "hidden", textOverflow: "ellipsis" } }}
          >
            {current ? bare(current) : "Open"}
          </Button>
          )}
        </Popover.Target>
        <Popover.Dropdown p={6}>
          {top?.(() => setOpened(false))}
          <TextInput
            ref={search}
            size="xs"
            placeholder="Search, or name a new twin"
            leftSection={<IconSearch size={14} />}
            value={query}
            onChange={(e) => setQuery(e.currentTarget.value)}
            onKeyDown={(e) => {
              if (e.key !== "Enter") return;
              if (files.length) open(files[0]);
              else if (examples.length) example(examples[0].name);
              else if (words) create();
            }}
          />
          <Box mah={420} style={{ overflowY: "auto", overflowX: "hidden" }}>
          <Box px={6} pt={8} pb={4}>
            <Text size="xs" fw={700} tt="uppercase" c="dimmed" style={{ letterSpacing: "0.06em" }}>
              Your twins
            </Text>
            <Group gap={4} wrap="nowrap">
              <Text size="xs" c="dimmed" truncate title={twins.folder} style={{ minWidth: 0 }}>
                {twins.folder}
              </Text>
              <Tooltip label="Show this folder in the file manager" openDelay={400}>
                <ActionIcon
                  variant="subtle"
                  color="gray"
                  size="xs"
                  aria-label={`Show ${twins.folder} in the file manager`}
                  onClick={() => void revealTwins()}
                >
                  <IconExternalLink size={12} />
                </ActionIcon>
              </Tooltip>
            </Group>
          </Box>
            {files.map((f) =>
              renaming?.file === f ? (
                <Box key={f} px={4} py={2}>
                  {renameInput(f, "xs")}
                </Box>
              ) : (
                <Group key={f} gap={0} wrap="nowrap" className="twin-row">
                  <UnstyledButton onClick={() => open(f)} className="twin-row-open">
                    <Group gap={8} wrap="nowrap">
                      {f === current ? <IconCheck size={14} /> : <span style={{ width: 14, flex: "none" }} />}
                      <Text size="sm" truncate>
                        {bare(f)}
                      </Text>
                    </Group>
                  </UnstyledButton>
                  <Tooltip label="Rename" openDelay={400}>
                    <ActionIcon
                      variant="subtle"
                      color="gray"
                      size="sm"
                      className="twin-row-rename"
                      aria-label={`Rename ${bare(f)}`}
                      onClick={() => setRenaming({ file: f, name: bare(f) })}
                    >
                      <IconPencil size={14} />
                    </ActionIcon>
                  </Tooltip>
                </Group>
              ),
            )}
            {!files.length && !words && (
              <Text size="sm" c="dimmed" px={6} py={4}>
                No twins here yet: type a name to start one, or open an example.
              </Text>
            )}
            {examples.length > 0 && (
              <Box mt={6} pt={4} style={{ borderTop: "1px solid var(--mantine-color-default-border)" }}>
                <Text size="xs" fw={700} tt="uppercase" c="dimmed" px={6} pt={4} pb={2} style={{ letterSpacing: "0.06em" }}>
                  Examples
                </Text>
                <Text size="xs" c="dimmed" px={6} pb={4}>
                  Come with agrotwin and stay as they are: open one and change it freely; it joins your twins in {twins?.folder ?? "your folder"} only when you Save.
                </Text>
                {examples.map((e) => (
                  <UnstyledButton key={e.name} onClick={() => example(e.name)} className="twin-row-open" title={e.about}>
                    <Group gap={8} wrap="nowrap" align="flex-start">
                      <IconBook2 size={14} style={{ flex: "none", marginTop: 3 }} color="var(--mantine-color-dimmed)" />
                      <Box style={{ minWidth: 0, flex: 1 }}>
                        <Text size="sm" truncate>
                          {bare(e.name).replace(/_/g, " ")}
                        </Text>
                        <Text size="xs" c="dimmed" lineClamp={2}>
                          {e.about}
                        </Text>
                      </Box>
                    </Group>
                  </UnstyledButton>
                ))}
              </Box>
            )}
          </Box>
          {words && !exact && (
            <UnstyledButton onClick={create} className="twin-row-open" mt={2}>
              <Group gap={8} wrap="nowrap">
                <IconPlus size={14} />
                <Text size="sm" truncate>
                  New twin “{bare(query.trim())}”
                </Text>
              </Group>
            </UnstyledButton>
          )}
          <Box mt={6} pt={6} style={{ borderTop: "1px solid var(--mantine-color-default-border)" }}>
            <FileButton
              onChange={(f) => {
                setOpened(false);
                if (f) careful(`Open ${f.name}?`, () => void openFile(f));
              }}
              accept=".yaml,.yml"
            >
              {(props) => (
                <UnstyledButton {...props} className="twin-row-open">
                  <Group gap={8} wrap="nowrap">
                    <IconFileUpload size={14} />
                    <Text size="sm">From this computer…</Text>
                  </Group>
                </UnstyledButton>
              )}
            </FileButton>
            <UnstyledButton onClick={fromClipboard} className="twin-row-open">
              <Group gap={8} wrap="nowrap">
                <IconClipboard size={14} />
                <Text size="sm">From the clipboard (a twin someone sent)</Text>
              </Group>
            </UnstyledButton>
          </Box>
        </Popover.Dropdown>
      </Popover>
      {current && !target && (
        <Tooltip label="Rename this twin" openDelay={400}>
          <ActionIcon variant="subtle" color="gray" size="sm" onClick={renameCurrent} aria-label={`Rename ${bare(current)}`} visibleFrom="xs">
            <IconPencil size={14} />
          </ActionIcon>
        </Tooltip>
      )}
    </Group>
  );
}
