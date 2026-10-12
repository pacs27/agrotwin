// A flow's card in a word processor: a ribbon of the usual groups (undo, font, paragraph, styles,
// insert) over a white page on a grey desk, and a status bar with the words it has. What is
// written is what the card shows; it is kept as the card's Markdown (cardDoc.ts), never as HTML.

import { ActionIcon, Box, Button, Group, Popover, Text, TextInput, Tooltip, UnstyledButton } from "@mantine/core";
import { EditorContent, useEditor, type Editor } from "@tiptap/react";
import StarterKit from "@tiptap/starter-kit";
import { useState, type ReactNode } from "react";
import {
  IconArrowBackUp,
  IconArrowForwardUp,
  IconBlockquote,
  IconBold,
  IconClearFormatting,
  IconCode,
  IconFileText,
  IconItalic,
  IconLink,
  IconLinkOff,
  IconList,
  IconListNumbers,
  IconSeparatorHorizontal,
  IconSourceCode,
} from "@tabler/icons-react";
import { fromEditor, toEditor, wordCount } from "../cardDoc";

const LIMIT = 20000;
const HTTPS = /^https:\/\/\S+$/i;

interface Props {
  name: string;
  initial: string;
  saving: boolean;
  onCancel: () => void;
  onSave: (doc: string) => void;
  /** What the document is, after its name, and where a save keeps it. */
  kind?: string;
  kept?: string;
}

export function WordEditor({ name, initial, saving, onCancel, onSave, kind = "Flow card", kept = "Saved in the cloud" }: Props) {
  const [changed, setChanged] = useState(false);
  const editor = useEditor({
    extensions: [
      StarterKit.configure({
        heading: { levels: [1, 2, 3] },
        strike: false,
        underline: false,
        link: {
          openOnClick: false,
          autolink: true,
          defaultProtocol: "https",
          isAllowedUri: (url) => HTTPS.test(url),
        },
      }),
    ],
    content: toEditor(initial),
    shouldRerenderOnTransaction: true,
    autofocus: "start",
    onUpdate: () => setChanged(true),
    editorProps: {
      attributes: { class: "hub-doc word-text", spellcheck: "true" },
    },
  });

  const markdown = () => (editor ? fromEditor(editor.getJSON()) : initial);
  const save = () => {
    if (editor) onSave(markdown());
  };

  if (!editor) return null;
  const chars = markdown().length;
  const words = wordCount(editor.getJSON());

  return (
    <Box
      className="word"
      onKeyDown={(e) => {
        if (!((e.metaKey || e.ctrlKey) && e.key === "s")) return;
        e.preventDefault();
        save();
      }}
    >
      <Group className="word-title" justify="space-between" wrap="nowrap" px="md">
        <Group gap={8} wrap="nowrap" style={{ minWidth: 0 }}>
          <IconFileText size={18} />
          <Text size="sm" fw={600} truncate>
            {name} — {kind}
          </Text>
          <Text size="xs" opacity={0.8}>
            {saving ? "Saving…" : changed ? "Not saved" : kept}
          </Text>
        </Group>
        <Group gap={6} wrap="nowrap">
          <Button size="compact-sm" variant="white" color="dark" onClick={onCancel}>
            Close
          </Button>
          <Button size="compact-sm" variant="white" onClick={save} loading={saving} disabled={chars > LIMIT}>
            Save
          </Button>
        </Group>
      </Group>
      <Ribbon editor={editor} />
      <Box className="word-desk" onMouseDown={(e) => e.target === e.currentTarget && editor.commands.focus("end")}>
        <Box className="word-page">
          <EditorContent editor={editor} />
        </Box>
      </Box>
      <Group className="word-status" justify="space-between" px="md" wrap="nowrap">
        <Text size="xs">
          Page 1 · {words.toLocaleString()} {words === 1 ? "word" : "words"}
        </Text>
        <Text size="xs" c={chars > LIMIT ? "red.2" : undefined}>
          {chars.toLocaleString()} / {LIMIT.toLocaleString()} characters · ⌘S saves
        </Text>
      </Group>
    </Box>
  );
}

// --- The ribbon ----------------------------------------------------------------------------

function Section({ label, children }: { label: string; children: ReactNode }) {
  return (
    <div className="word-group">
      <div className="word-group-tools">{children}</div>
      <div className="word-group-label">{label}</div>
    </div>
  );
}

function Tool({ label, icon, active, disabled, onClick }: { label: string; icon: ReactNode; active?: boolean; disabled?: boolean; onClick: () => void }) {
  return (
    <Tooltip label={label} openDelay={300}>
      <ActionIcon variant={active ? "light" : "subtle"} color={active ? "blue" : "dark"} size={30} radius="sm" onClick={onClick} disabled={disabled} aria-label={label} aria-pressed={active}>
        {icon}
      </ActionIcon>
    </Tooltip>
  );
}

const STYLES: { label: string; level: 0 | 1 | 2 | 3; className: string }[] = [
  { label: "Normal", level: 0, className: "word-style-normal" },
  { label: "Title", level: 1, className: "word-style-title" },
  { label: "Heading 1", level: 2, className: "word-style-h1" },
  { label: "Heading 2", level: 3, className: "word-style-h2" },
];

function Ribbon({ editor }: { editor: Editor }) {
  const run = () => editor.chain().focus();
  return (
    <div className="word-ribbon">
      <div className="word-tabs">
        <span data-active>Home</span>
      </div>
      <div className="word-groups">
        <Section label="Undo">
          <Tool label="Undo (⌘Z)" icon={<IconArrowBackUp size={18} />} disabled={!editor.can().undo()} onClick={() => run().undo().run()} />
          <Tool label="Redo (⇧⌘Z)" icon={<IconArrowForwardUp size={18} />} disabled={!editor.can().redo()} onClick={() => run().redo().run()} />
        </Section>
        <Section label="Font">
          <Tool label="Bold (⌘B)" icon={<IconBold size={18} />} active={editor.isActive("bold")} onClick={() => run().toggleBold().run()} />
          <Tool label="Italic (⌘I)" icon={<IconItalic size={18} />} active={editor.isActive("italic")} onClick={() => run().toggleItalic().run()} />
          <Tool label="Code (⌘E)" icon={<IconCode size={18} />} active={editor.isActive("code")} onClick={() => run().toggleCode().run()} />
          <LinkTool editor={editor} />
          <Tool label="Clear formatting" icon={<IconClearFormatting size={18} />} onClick={() => run().unsetAllMarks().clearNodes().run()} />
        </Section>
        <Section label="Paragraph">
          <Tool label="Bullets" icon={<IconList size={18} />} active={editor.isActive("bulletList")} onClick={() => run().toggleBulletList().run()} />
          <Tool label="Numbering" icon={<IconListNumbers size={18} />} active={editor.isActive("orderedList")} onClick={() => run().toggleOrderedList().run()} />
          <Tool label="Quote" icon={<IconBlockquote size={18} />} active={editor.isActive("blockquote")} onClick={() => run().toggleBlockquote().run()} />
        </Section>
        <Section label="Styles">
          {STYLES.map((s) => {
            const active = s.level ? editor.isActive("heading", { level: s.level }) : editor.isActive("paragraph");
            return (
              <UnstyledButton
                key={s.label}
                className={`word-style ${s.className}`}
                data-active={active || undefined}
                onClick={() => (s.level ? run().setHeading({ level: s.level }).run() : run().setParagraph().run())}
              >
                <span className="word-style-sample">AaBbCc</span>
                <span className="word-style-name">{s.label}</span>
              </UnstyledButton>
            );
          })}
        </Section>
        <Section label="Insert">
          <Tool label="Code block" icon={<IconSourceCode size={18} />} active={editor.isActive("codeBlock")} onClick={() => run().toggleCodeBlock().run()} />
          <Tool label="Horizontal line" icon={<IconSeparatorHorizontal size={18} />} onClick={() => run().setHorizontalRule().run()} />
        </Section>
      </div>
    </div>
  );
}

/** A link on the selected words: a web address (https only), or none. */
function LinkTool({ editor }: { editor: Editor }) {
  const [opened, setOpened] = useState(false);
  const [href, setHref] = useState("");
  const active = editor.isActive("link");
  const ok = HTTPS.test(href.trim());
  const apply = () => {
    if (!ok) return;
    const chain = editor.chain().focus().extendMarkRange("link");
    if (editor.state.selection.empty && !active) chain.insertContent({ type: "text", text: href.trim(), marks: [{ type: "link", attrs: { href: href.trim() } }] }).run();
    else chain.setLink({ href: href.trim() }).run();
    setOpened(false);
  };
  return (
    <Popover
      opened={opened}
      onChange={setOpened}
      position="bottom"
      withArrow
      shadow="md"
      trapFocus
      onOpen={() => setHref(String(editor.getAttributes("link").href ?? "https://"))}
    >
      <Popover.Target>
        <span>
          <Tool label="Link" icon={<IconLink size={18} />} active={active} onClick={() => setOpened((o) => !o)} />
        </span>
      </Popover.Target>
      <Popover.Dropdown>
        <Group gap={6} align="flex-end" wrap="nowrap">
          <TextInput
            size="xs"
            label="Web address"
            w={280}
            value={href}
            onChange={(e) => setHref(e.currentTarget.value)}
            onKeyDown={(e) => e.key === "Enter" && apply()}
            error={href && !ok ? "Only https:// addresses" : undefined}
          />
          <Button size="xs" onClick={apply} disabled={!ok}>
            Apply
          </Button>
          {active && (
            <Tooltip label="Remove the link">
              <ActionIcon
                variant="default"
                size={30}
                onClick={() => {
                  editor.chain().focus().extendMarkRange("link").unsetLink().run();
                  setOpened(false);
                }}
              >
                <IconLinkOff size={16} />
              </ActionIcon>
            </Tooltip>
          )}
        </Group>
      </Popover.Dropdown>
    </Popover>
  );
}
