// A flow's page in the hub, laid out like a model's: author / name, its topic and tags, and three
// tabs. "Flow card" is its document (what it does, what it needs, how to use it), written in
// Markdown and edited by its owner in a word processor (WordEditor: what is written is what shows); "Steps" is the
// `.twin.yaml` itself; "Community" its comments. Beside the card: its stars, one's own rating, and,
// for the owner, its tags and who sees it. "Open in the editor" makes it a twin of the folder.

import {
  ActionIcon,
  Anchor,
  Avatar,
  Badge,
  Box,
  Button,
  Center,
  CopyButton,
  Divider,
  Grid,
  Group,
  Loader,
  Paper,
  Rating,
  SegmentedControl,
  Stack,
  Tabs,
  TagsInput,
  Text,
  Textarea,
  Title,
  Tooltip,
  UnstyledButton,
} from "@mantine/core";
import { Fragment, useCallback, useEffect, useState, type ReactNode } from "react";
import {
  IconBrandGoogleFilled,
  IconCheck,
  IconCode,
  IconCopy,
  IconFileText,
  IconFolderOpen,
  IconLock,
  IconMessages,
  IconPencil,
  IconStarFilled,
  IconTrash,
  IconWorld,
} from "@tabler/icons-react";
import {
  addComment,
  ago,
  change,
  comments as listComments,
  deleteComment,
  findFlows,
  flowText,
  rate,
  remove,
  signIn,
  topicOf,
  TUTORIAL,
  type Card,
  type Comment,
  type Person,
} from "../cloud";
import { blocks, CARD_TEMPLATE, type Span } from "../markdown";
import { go, useRoute } from "../route";
import { status } from "../store";
import { TopicPill } from "./HubHome";
import { WordEditor } from "./WordEditor";

function said(e: unknown): void {
  status(`Flows: ${e instanceof Error ? e.message : String(e)}`, "bad");
}

interface PageProps {
  card: Card;
  person: Person | null;
  onBack: () => void;
  onOpen: (c: Card) => Promise<void>;
  onChanged: (c: Card) => void;
}

export function FlowPage({ card, person, onBack, onOpen, onChanged }: PageProps) {
  const own = person?.id === card.owner;
  // The tab is in the address (`&tab=steps`), the card's left out.
  const tab = useRoute().tab ?? "card";
  const setTab = (t: string | null) => go({ flow: card.id, tab: t && t !== "card" ? t : undefined });
  const [notes, setNotes] = useState<Comment[]>();
  const [draft, setDraft] = useState<string | null>(null);
  const [saving, setSaving] = useState(false);

  const load = useCallback(() => void listComments(card.id).then(setNotes).catch(said), [card.id]);
  useEffect(load, [load]);

  const fresh = async () => {
    const [again] = (await findFlows(card.name, "all", "new")).filter((c) => c.id === card.id);
    if (again) onChanged(again);
  };

  const save = async (doc: string) => {
    setSaving(true);
    try {
      await change(card.id, { about: doc.trim() });
      await fresh();
      setDraft(null);
    } catch (e) {
      said(e);
    } finally {
      setSaving(false);
    }
  };

  return (
    <Box>
      <Box className="hub-head">
        <Box maw={1280} mx="auto" px={{ base: "md", sm: "xl" }} pt="lg">
          <Group gap={8} wrap="nowrap" mb={10}>
            <Avatar src={card.owner_avatar} size={26} radius="md" color="teal">
              {card.owner_name.slice(0, 1)}
            </Avatar>
            <Title order={1} className="hub-repo" fz={{ base: 18, sm: 22 }} fw={400} style={{ minWidth: 0 }}>
              <Anchor component="button" c="dimmed" onClick={onBack} className="hub-owner-link">
                Flows
              </Anchor>
              <span className="hub-slash">/</span>
              <span className="hub-owner">{card.owner_name}</span>
              <span className="hub-slash">/</span>
              <b>{card.name}</b>
            </Title>
            <CopyButton value={card.name}>
              {({ copied, copy }) => (
                <Tooltip label={copied ? "Copied" : "Copy the name"}>
                  <ActionIcon variant="subtle" color="gray" size="sm" onClick={copy}>
                    {copied ? <IconCheck size={14} /> : <IconCopy size={14} />}
                  </ActionIcon>
                </Tooltip>
              )}
            </CopyButton>
            <Badge variant="outline" color="gray" radius="sm" size="sm" leftSection={card.visibility === "public" ? <IconWorld size={11} /> : <IconLock size={11} />}>
              {card.visibility}
            </Badge>
            <Tooltip label={card.ratings ? `${card.stars.toFixed(1)} stars from ${card.ratings}` : "Not rated yet"}>
              <span className="hub-like">
                <IconStarFilled size={13} color={card.ratings ? "var(--mantine-color-yellow-6)" : "var(--mantine-color-gray-4)"} />
                <span>{card.ratings ? card.stars.toFixed(1) : "–"}</span>
                <span className="hub-like-n">{card.ratings}</span>
              </span>
            </Tooltip>
          </Group>
          <Group gap={6} mb="md">
            <TopicPill topic={topicOf(card)} />
            {card.tags
              .filter((t) => t !== TUTORIAL || topicOf(card) !== "tutorial")
              .map((t) => (
                <span key={t} className="hub-pill hub-tag">
                  <Text size="xs" fw={500}>
                    {t}
                  </Text>
                </span>
              ))}
          </Group>
          <Tabs value={tab} onChange={setTab} className="hub-tabs">
            <Group justify="space-between" align="flex-end" wrap="nowrap">
              <Tabs.List style={{ borderBottom: 0 }}>
                <Tabs.Tab value="card" leftSection={<IconFileText size={16} />}>
                  Flow card
                </Tabs.Tab>
                <Tabs.Tab value="steps" leftSection={<IconCode size={16} />}>
                  Steps
                </Tabs.Tab>
                <Tabs.Tab value="community" leftSection={<IconMessages size={16} />} rightSection={notes?.length ? <Badge size="xs" variant="light" color="gray" circle>{notes.length}</Badge> : null}>
                  Community
                </Tabs.Tab>
              </Tabs.List>
              <Tooltip label={own ? "Opens your twin of the folder" : "A copy goes into your folder: change it freely, the original stays"}>
                <Button mb={6} leftSection={<IconFolderOpen size={17} />} onClick={() => void onOpen(card)}>
                  Open in the editor
                </Button>
              </Tooltip>
            </Group>
          </Tabs>
        </Box>
      </Box>

      <Box maw={1280} mx="auto" px={{ base: "md", sm: "xl" }} py="xl">
        {tab === "card" && draft !== null && (
          <WordEditor name={card.name} initial={draft} saving={saving} onCancel={() => setDraft(null)} onSave={(doc) => void save(doc)} />
        )}
        {tab === "card" && draft === null && (
          <Grid gutter={40}>
            <Grid.Col span={{ base: 12, md: 8 }}>
              <CardDoc card={card} own={own} onEdit={setDraft} />
            </Grid.Col>
            <Grid.Col span={{ base: 12, md: 4 }}>
              <Side card={card} own={own} person={person} fresh={fresh} onGone={onBack} onCommunity={() => setTab("community")} />
            </Grid.Col>
          </Grid>
        )}
        {tab === "steps" && <Steps card={card} />}
        {tab === "community" && <Community card={card} person={person} own={own} notes={notes} reload={load} fresh={fresh} />}
      </Box>
    </Box>
  );
}

// --- The card ------------------------------------------------------------------------------

function Inline({ spans }: { spans: Span[] }) {
  return (
    <>
      {spans.map((s, i) =>
        s.kind === "text" ? (
          <Fragment key={i}>{s.text}</Fragment>
        ) : s.kind === "code" ? (
          <code key={i}>{s.text}</code>
        ) : s.kind === "link" ? (
          <a key={i} href={s.href} target="_blank" rel="noopener noreferrer nofollow">
            <Inline spans={s.spans} />
          </a>
        ) : s.kind === "bold" ? (
          <strong key={i}>
            <Inline spans={s.spans} />
          </strong>
        ) : (
          <em key={i}>
            <Inline spans={s.spans} />
          </em>
        ),
      )}
    </>
  );
}

/** A card's Markdown laid out as a document (as React elements: nothing in it is HTML). */
export function Prose({ doc }: { doc: string }) {
  return (
    <div className="hub-doc">
      {blocks(doc).map((b, i) => {
        switch (b.kind) {
          case "heading": {
            const H = `h${b.level}` as "h1" | "h2" | "h3";
            return (
              <H key={i}>
                <Inline spans={b.spans} />
              </H>
            );
          }
          case "paragraph":
            return (
              <p key={i}>
                <Inline spans={b.spans} />
              </p>
            );
          case "quote":
            return (
              <blockquote key={i}>
                <Inline spans={b.spans} />
              </blockquote>
            );
          case "list": {
            const L = b.ordered ? "ol" : "ul";
            return (
              <L key={i}>
                {b.items.map((item, j) => (
                  <li key={j}>
                    <Inline spans={item} />
                  </li>
                ))}
              </L>
            );
          }
          case "code":
            return (
              <pre key={i}>
                <code>{b.text}</code>
              </pre>
            );
          case "rule":
            return <hr key={i} />;
        }
      })}
    </div>
  );
}

/** The card, read as a document; its owner opens it in the word processor. */
function CardDoc({ card, own, onEdit }: { card: Card; own: boolean; onEdit: (doc: string) => void }) {
  if (!card.about.trim())
    return (
      <Paper withBorder radius="md" p={48} className="hub-empty-card">
        <Stack align="center" gap="xs">
          <IconFileText size={36} color="var(--mantine-color-gray-5)" />
          <Text fw={600}>This flow has no card yet</Text>
          <Text size="sm" c="dimmed" ta="center" maw={420}>
            {own
              ? "A card tells people what the flow does, what it needs and how to use it: flows with one are found and trusted more."
              : `${card.owner_name} has not described it yet. Open it to see its steps, or ask in Community.`}
          </Text>
          {own && (
            <Button mt="xs" leftSection={<IconPencil size={16} />} onClick={() => onEdit(CARD_TEMPLATE)}>
              Write its card
            </Button>
          )}
        </Stack>
      </Paper>
    );

  return (
    <Box pos="relative">
      {own && (
        <Button size="xs" variant="default" leftSection={<IconPencil size={14} />} onClick={() => onEdit(card.about)} className="hub-edit-card">
          Edit card
        </Button>
      )}
      <Prose doc={card.about} />
    </Box>
  );
}

// --- Beside the card -----------------------------------------------------------------------

function Side({
  card,
  own,
  person,
  fresh,
  onGone,
  onCommunity,
}: {
  card: Card;
  own: boolean;
  person: Person | null;
  fresh: () => Promise<void>;
  onGone: () => void;
  onCommunity: () => void;
}) {
  const [tags, setTags] = useState(card.tags);
  const [sure, setSure] = useState(false);
  useEffect(() => setTags(card.tags), [card.tags]);

  return (
    <Stack gap="lg">
      <Box>
        <Text size="sm" fw={600} mb={6}>
          Rating
        </Text>
        <Group gap="sm" align="center">
          <Text fz={30} fw={700} lh={1}>
            {card.ratings ? card.stars.toFixed(1) : "–"}
          </Text>
          <Stack gap={0}>
            <Rating value={card.stars} fractions={4} readOnly size="sm" />
            <Text size="xs" c="dimmed">
              {card.ratings ? `${card.ratings} rating${card.ratings === 1 ? "" : "s"}` : "no ratings yet"}
            </Text>
          </Stack>
        </Group>
        {own ? (
          <Text size="xs" c="dimmed" mt="sm">
            Your own flow: others rate it once it is public.
          </Text>
        ) : (
          <Group gap="sm" mt="sm">
            <Text size="sm" c="dimmed">
              Yours
            </Text>
            {person ? (
              <Rating value={card.my_stars ?? 0} onChange={(v) => void rate(card.id, v === card.my_stars ? 0 : v).then(fresh).catch(said)} />
            ) : (
              <Button size="compact-xs" variant="default" leftSection={<IconBrandGoogleFilled size={12} />} onClick={() => void signIn().catch(said)}>
                Sign in to rate
              </Button>
            )}
          </Group>
        )}
      </Box>
      <Divider />
      <Box>
        <Text size="sm" fw={600} mb={6}>
          About this flow
        </Text>
        <Stack gap={6}>
          <Fact label="Author">
            <Group gap={6} wrap="nowrap">
              <Avatar src={card.owner_avatar} size={18} radius="xl" color="teal">
                {card.owner_name.slice(0, 1)}
              </Avatar>
              {card.owner_name}
            </Group>
          </Fact>
          <Fact label="Shared">{new Date(card.created_at).toLocaleDateString()}</Fact>
          <Fact label="Updated">{ago(card.updated_at)}</Fact>
          <Fact label="Comments">
            <Anchor component="button" size="sm" onClick={onCommunity}>
              {card.comments}
            </Anchor>
          </Fact>
        </Stack>
      </Box>
      {own && (
        <>
          <Divider />
          <TagsInput
            label="Tags"
            description={`What people find it by; “${TUTORIAL}” lists it among the tutorials`}
            data={[TUTORIAL, "satellite", "irrigation", "soil", "weather", "terrain", "olive", "vine", "cereal"]}
            value={tags}
            maxTags={12}
            clearable
            onChange={setTags}
            onBlur={() =>
              tags.join("|") !== card.tags.join("|") &&
              void change(card.id, { tags: tags.map((x) => x.trim().toLowerCase()).filter(Boolean) }).then(fresh).catch(said)
            }
          />
          <Divider />
          <Box>
            <Text size="sm" fw={600} mb={6}>
              Who sees it
            </Text>
            <SegmentedControl
              fullWidth
              size="xs"
              value={card.visibility}
              onChange={(v) => void change(card.id, { visibility: v as Card["visibility"] }).then(fresh).catch(said)}
              data={[
                { value: "private", label: "Only me" },
                { value: "public", label: "Everyone" },
              ]}
            />
            <Text size="xs" c="dimmed" mt={6}>
              {card.visibility === "public" ? "Anyone finds it, opens it, rates it and comments on it." : "Only you see it. Make it public to share it."}
            </Text>
          </Box>
          {sure ? (
            <Group gap="xs">
              <Text size="sm">Delete it from the cloud? Your file here stays.</Text>
              <Button size="xs" variant="default" onClick={() => setSure(false)}>
                Keep it
              </Button>
              <Button size="xs" color="red" onClick={() => void remove(card.id).then(onGone).catch(said)}>
                Delete
              </Button>
            </Group>
          ) : (
            <Button size="xs" variant="subtle" color="red" leftSection={<IconTrash size={14} />} onClick={() => setSure(true)} w="fit-content" px={4}>
              Delete from the cloud
            </Button>
          )}
        </>
      )}
    </Stack>
  );
}

function Fact({ label, children }: { label: string; children: ReactNode }) {
  return (
    <Group justify="space-between" wrap="nowrap" gap="sm">
      <Text size="sm" c="dimmed">
        {label}
      </Text>
      <Text size="sm" component="div" truncate>
        {children}
      </Text>
    </Group>
  );
}

// --- Steps ---------------------------------------------------------------------------------

/** The flow's text, as the engine will read it: every node a step. */
function Steps({ card }: { card: Card }) {
  const [text, setText] = useState<string>();
  useEffect(() => void flowText(card.id).then(setText).catch(said), [card.id]);
  if (text === undefined)
    return (
      <Center h={200}>
        <Loader size="sm" />
      </Center>
    );
  const rows = text.split("\n");
  const steps = rows.filter((l) => /^\s*-?\s*op:\s/.test(l)).length;
  return (
    <Paper withBorder radius="md" style={{ overflow: "hidden" }}>
      <Group justify="space-between" px="md" py={8} className="hub-toolbar">
        <Group gap="sm">
          <IconFileText size={16} />
          <Text size="sm" ff="monospace" fw={600}>
            {card.name}.twin.yaml
          </Text>
          <Text size="xs" c="dimmed">
            {steps} step{steps === 1 ? "" : "s"} · {rows.length} lines · {(new Blob([text]).size / 1024).toFixed(1)} kB
          </Text>
        </Group>
        <CopyButton value={text}>
          {({ copied, copy }) => (
            <Button size="compact-xs" variant="default" leftSection={copied ? <IconCheck size={12} /> : <IconCopy size={12} />} onClick={copy}>
              {copied ? "Copied" : "Copy"}
            </Button>
          )}
        </CopyButton>
      </Group>
      <div className="hub-code">
        {rows.map((l, i) => (
          <div key={i}>
            <span className="hub-ln">{i + 1}</span>
            <span>{l || " "}</span>
          </div>
        ))}
      </div>
    </Paper>
  );
}

// --- Community -----------------------------------------------------------------------------

function Community({
  card,
  person,
  own,
  notes,
  reload,
  fresh,
}: {
  card: Card;
  person: Person | null;
  own: boolean;
  notes?: Comment[];
  reload: () => void;
  fresh: () => Promise<void>;
}) {
  const [text, setText] = useState("");
  const [sending, setSending] = useState(false);

  const send = async () => {
    if (!text.trim()) return;
    setSending(true);
    try {
      await addComment(card.id, text);
      setText("");
      reload();
      await fresh();
    } catch (e) {
      said(e);
    } finally {
      setSending(false);
    }
  };

  return (
    <Stack gap="md" maw={860}>
      {notes === undefined ? (
        <Loader size="sm" />
      ) : notes.length === 0 ? (
        <Text c="dimmed">No comments yet. Tried it? Tell {own ? "people" : card.owner_name} how it went.</Text>
      ) : (
        notes.map((n) => (
          <Paper key={n.id} withBorder radius="md" style={{ overflow: "hidden" }}>
            <Group justify="space-between" px="md" py={6} className="hub-toolbar" wrap="nowrap">
              <Group gap={8} wrap="nowrap">
                <Avatar src={n.profile?.avatar_url} size={22} radius="xl" color="blue">
                  {n.profile?.name.slice(0, 1)}
                </Avatar>
                <Text size="sm" fw={600}>
                  {n.profile?.name || "Someone"}
                </Text>
                {n.author === card.owner && (
                  <Badge size="xs" variant="outline" color="teal" radius="sm">
                    author
                  </Badge>
                )}
                <Text size="xs" c="dimmed">
                  {ago(n.created_at)}
                </Text>
              </Group>
              {person && (n.author === person.id || own) && (
                <Tooltip label="Delete this comment">
                  <ActionIcon variant="subtle" color="gray" size="sm" onClick={() => void deleteComment(n.id).then(reload).then(fresh).catch(said)} aria-label="Delete comment">
                    <IconTrash size={14} />
                  </ActionIcon>
                </Tooltip>
              )}
            </Group>
            <Text size="sm" px="md" py="sm" style={{ whiteSpace: "pre-wrap" }}>
              {n.body}
            </Text>
          </Paper>
        ))
      )}
      {person ? (
        <Paper withBorder radius="md" p="sm">
          <Textarea
            variant="unstyled"
            autosize
            minRows={3}
            maxLength={2000}
            placeholder="How did it go? Ask, suggest, say what you changed…"
            value={text}
            onChange={(e) => setText(e.currentTarget.value)}
            onKeyDown={(e) => {
              if (e.key === "Enter" && (e.metaKey || e.ctrlKey)) void send();
            }}
          />
          <Group justify="flex-end">
            <Button size="xs" onClick={() => void send()} loading={sending} disabled={!text.trim()}>
              Comment
            </Button>
          </Group>
        </Paper>
      ) : (
        <UnstyledButton onClick={() => void signIn().catch(said)}>
          <Group gap={6}>
            <IconBrandGoogleFilled size={14} />
            <Text size="sm" c="blue">
              Sign in to comment
            </Text>
          </Group>
        </UnstyledButton>
      )}
    </Stack>
  );
}
