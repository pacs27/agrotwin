// The Docs tab under the canvas: the selected step's documentation page, read as a document, and
// written in the word processor. A page is Markdown, one per op (`~/agrotwin/docs/<ns>/<name>.md`,
// else the one built in); a step with none yet offers to start one from what the engine says of it.

import { Badge, Box, Button, Center, Code, Group, Loader, Modal, Stack, Text, ThemeIcon, Tooltip, UnstyledButton } from "@mantine/core";
import { IconBook2, IconFilePlus, IconPencil } from "@tabler/icons-react";
import { useEffect, useRef, useState } from "react";
import { api, ApiError, type OpDoc, type OpPage } from "../api";
import { node, opKey } from "../graph";
import { blocks, type Span } from "../markdown";
import { opTemplate } from "../opdoc";
import { status, type State } from "../store";
import { Prose as Doc } from "./FlowPage";
import { Prose } from "./Prose";
import { ExampleSketch } from "./ExampleSketch";
import { WordEditor } from "./WordEditor";

function said(e: unknown): void {
  status(`Docs: ${e instanceof ApiError ? `${e.error.detail} (${e.error.fix[0] ?? ""})` : String(e)}`, "bad");
}

export function OpDocs({ state }: { state: State }) {
  const n = state.selected ? node(state.graph, state.selected) : undefined;
  const op = n ? state.ops.get(opKey(n)) : undefined;
  const [page, setPage] = useState<OpPage | null>(null);
  const [draft, setDraft] = useState<string | null>(null);
  const [saving, setSaving] = useState(false);
  const scroll = useRef<HTMLDivElement>(null);

  useEffect(() => {
    setPage(null);
    setDraft(null);
    if (!op) return;
    let live = true;
    api
      .opdoc(op.op)
      .then((p) => live && setPage(p))
      .catch(said);
    return () => {
      live = false;
    };
  }, [op?.op]);

  if (!n) return <Empty>Select a step to read what it does, and to write its documentation.</Empty>;
  if (!op) return <Empty>{n.op} is not an op this engine knows, so it has no documentation.</Empty>;
  if (!page) {
    return (
      <Center className="docs-pane">
        <Loader size="sm" />
      </Center>
    );
  }

  const save = async (text: string) => {
    setSaving(true);
    try {
      setPage(await api.putOpdoc(op.op, text));
      setDraft(null);
    } catch (e) {
      said(e);
    } finally {
      setSaving(false);
    }
  };

  const editor = (
    <Modal
      opened={draft !== null}
      onClose={() => setDraft(null)}
      withCloseButton={false}
      size={960}
      padding={0}
      radius="md"
      centered
      classNames={{ content: "docs-modal" }}
    >
      {draft !== null && (
        <WordEditor
          name={op.title || page.op}
          kind="Documentation"
          kept={`Saved in ~/agrotwin/docs/${page.op}.md`}
          initial={draft}
          saving={saving}
          onCancel={() => setDraft(null)}
          onSave={(doc) => void save(doc)}
        />
      )}
    </Modal>
  );

  if (page.text === null) {
    return (
      <>
        <NoPage op={op} page={page} onWrite={() => setDraft(opTemplate(op))} />
        {editor}
      </>
    );
  }

  const sections = blocks(page.text).flatMap((b) => (b.kind === "heading" && b.level === 2 ? [plain(b.spans)] : []));
  const jump = (i: number) => scroll.current?.querySelectorAll("h2")[i]?.scrollIntoView({ behavior: "smooth", block: "start" });

  return (
    <Box className="docs-pane docs-page">
      <Stack className="docs-side" gap={10}>
        <Box>
          <Group gap={6} wrap="nowrap">
            <IconBook2 size={15} />
            <Text size="sm" fw={600} lineClamp={2}>
              {op.title || page.op}
            </Text>
          </Group>
          <Group gap={6} mt={4} wrap="nowrap">
            <Code className="docs-op">{page.op}</Code>
            <Badge size="xs" variant="light" color={page.own ? "teal" : "gray"}>
              {page.own ? "yours" : "built in"}
            </Badge>
          </Group>
        </Box>
        {sections.length > 0 && (
          <Stack gap={0} className="docs-toc">
            {sections.map((title, i) => (
              <UnstyledButton key={i} onClick={() => jump(i)}>
                {title}
              </UnstyledButton>
            ))}
          </Stack>
        )}
        {page.kept && (
          <Tooltip label={page.own ? "Edit your page" : "Your copy is kept in ~/agrotwin/docs and shown instead"} openDelay={400}>
            <Button size="compact-sm" variant="light" leftSection={<IconPencil size={14} />} onClick={() => setDraft(page.text)}>
              Edit
            </Button>
          </Tooltip>
        )}
      </Stack>
      <Box className="docs-scroll" ref={scroll}>
        <Examples page={page} />
        <Doc doc={page.text} />
      </Box>
      {editor}
    </Box>
  );
}

function plain(spans: Span[]): string {
  return spans.map((x) => ("spans" in x ? plain(x.spans) : x.text)).join("");
}

function NoPage({ op, page, onWrite }: { op: OpDoc; page: OpPage; onWrite: () => void }) {
  return (
    <Center className="docs-pane">
      <Stack align="center" gap="xs" maw={420} p="md">
        <ThemeIcon size={44} radius="xl" variant="light">
          <IconBook2 size={24} />
        </ThemeIcon>
        <Text fw={600}>{op.title || page.op}</Text>
        <Text size="sm" c="dimmed" ta="center">
          <Prose text={op.help || op.summary} />
        </Text>
        <Text size="sm" c="dimmed" ta="center">
          No documentation yet. Start one from what the engine knows of this step: what it does, its inputs, settings and
          output, an example, its limits and references.
        </Text>
        <Examples page={page} />
        <Button leftSection={<IconFilePlus size={16} />} onClick={onWrite} disabled={!page.kept}>
          Write its documentation
        </Button>
        {!page.kept && (
          <Text size="xs" c="dimmed" ta="center">
            <Prose text="This server keeps no documentation: start it with `agrotwin app` or `just editor`." />
          </Text>
        )}
      </Stack>
    </Center>
  );
}

function Examples({ page }: { page: OpPage }) {
  if (!page.examples?.length) return null;
  return (
    <Box className="docs-examples">
      {page.examples.map((ex) => (
        <ExampleSketch key={ex.name} example={ex} op={page.op} />
      ))}
    </Box>
  );
}

function Empty({ children }: { children: React.ReactNode }) {
  return (
    <Center className="docs-pane">
      <Text size="sm" c="dimmed" ta="center" maw={360}>
        {children}
      </Text>
    </Center>
  );
}
