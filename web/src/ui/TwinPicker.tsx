// The twin open, by name, in the top bar (or the tabs' plus): a dropdown that starts with what can
// be started (a blank twin, a file from this computer, a twin pasted from a message), then a search
// over the twins of the server's folder, where a click opens one, the pencil renames it and a name
// nothing matches becomes a new twin, and the examples that come with agrotwin: one opens as a new
// twin of the folder, which Save keeps as the user's own copy. The icon by the folder's name shows
// that folder in the file manager.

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
  IconFilePlus,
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
  /** Starts a blank twin (the first tile); without it there is no such tile. */
  blank?: () => void;
  /** A twin picked that is open already: when it answers true, it took it (its tab is shown). */
  again?: (file: string) => boolean;
}

export function TwinPicker({ state, careful, target, blank, again }: Props) {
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
        <Popover.Dropdown p={8}>
          {/* What can be started, at a glance; then the twins and examples to open. */}
          <div className="picker-tiles">
            {blank && (
              <UnstyledButton className="picker-tile" onClick={() => (setOpened(false), blank())}>
                <IconFilePlus size={18} />
                <Text size="xs" fw={600}>
                  Blank twin
                </Text>
              </UnstyledButton>
            )}
            <FileButton
              onChange={(f) => {
                setOpened(false);
                if (f) careful(`Open ${f.name}?`, () => void openFile(f));
              }}
              accept=".yaml,.yml"
            >
              {(props) => (
                <UnstyledButton {...props} className="picker-tile" title="A .twin.yaml file from this computer">
                  <IconFileUpload size={18} />
                  <Text size="xs" fw={600}>
                    From a file
                  </Text>
                </UnstyledButton>
              )}
            </FileButton>
            <UnstyledButton className="picker-tile" onClick={fromClipboard} title="A twin someone sent you as a message, copied">
              <IconClipboard size={18} />
              <Text size="xs" fw={600}>
                Paste a twin
              </Text>
            </UnstyledButton>
          </div>
          <TextInput
            ref={search}
            size="xs"
            mt={8}
            placeholder="Find a twin or an example"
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
          <Box mah={380} mt={4} style={{ overflowY: "auto", overflowX: "hidden" }}>
            <Group gap={4} wrap="nowrap" px={6} pt={8} pb={2}>
              <Text size="xs" fw={700} tt="uppercase" c="dimmed" style={{ letterSpacing: "0.06em", flex: "none" }}>
                Your twins
              </Text>
              <Text size="xs" c="dimmed" truncate title={twins.folder} style={{ minWidth: 0 }}>
                · {twins.folder}
              </Text>
              <Tooltip label="Show this folder in the file manager" openDelay={400}>
                <ActionIcon variant="subtle" color="gray" size="xs" aria-label={`Show ${twins.folder} in the file manager`} onClick={() => void revealTwins()}>
                  <IconExternalLink size={12} />
                </ActionIcon>
              </Tooltip>
            </Group>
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
            {!files.length && (
              <Text size="xs" c="dimmed" px={6} py={4}>
                {words ? "No twin by that name." : "None yet: start a blank one or open an example."}
              </Text>
            )}
            {words && !exact && (
              <UnstyledButton onClick={create} className="twin-row-open">
                <Group gap={8} wrap="nowrap">
                  <IconPlus size={14} />
                  <Text size="sm" truncate>
                    New twin “{bare(query.trim())}”
                  </Text>
                </Group>
              </UnstyledButton>
            )}
            {examples.length > 0 && (
              <>
                <Text size="xs" fw={700} tt="uppercase" c="dimmed" px={6} pt={10} pb={2} style={{ letterSpacing: "0.06em" }}>
                  Examples
                </Text>
                {examples.map((e) => (
                  <UnstyledButton key={e.name} onClick={() => example(e.name)} className="twin-row-open" title={e.about}>
                    <Group gap={8} wrap="nowrap">
                      <IconBook2 size={14} style={{ flex: "none" }} color="var(--mantine-color-dimmed)" />
                      <Text size="sm" truncate style={{ flex: "none", maxWidth: "55%" }}>
                        {bare(e.name).replace(/_/g, " ")}
                      </Text>
                      <Text size="xs" c="dimmed" truncate style={{ minWidth: 0 }}>
                        {e.about}
                      </Text>
                    </Group>
                  </UnstyledButton>
                ))}
              </>
            )}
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
