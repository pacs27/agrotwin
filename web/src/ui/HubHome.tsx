// The flows hub's front page, laid out like a model hub: on the left what to narrow the list by
// (topics, tags, tutorials) and what people said lately; on the right the flows, a compact card
// each (author / name, topic, when it changed, stars, comments), searched as one types and sorted
// by stars, date or name; under them the examples that come with agrotwin, to start from.

import {
  Avatar,
  Badge,
  Box,
  Button,
  Center,
  Group,
  Select,
  SimpleGrid,
  Skeleton,
  Stack,
  Text,
  TextInput,
  Title,
  UnstyledButton,
} from "@mantine/core";
import { useEffect, useMemo, useState, type ComponentType, type ReactNode } from "react";
import {
  IconBook2,
  IconCloudRain,
  IconDroplet,
  IconMessageCircle,
  IconMountain,
  IconPlant2,
  IconSatellite,
  IconSchool,
  IconSearch,
  IconSeeding,
  IconSparkles,
  IconStarFilled,
  IconTrees,
  IconX,
  type IconProps,
} from "@tabler/icons-react";
import { ago, findFlows, flowTags, latestComments, topicOf, type Card, type Comment, type Sort, type Topic } from "../cloud";
import { summaryOf } from "../markdown";
import { tweak, useRoute } from "../route";

export const TOPIC_ICON: Record<Topic, ComponentType<IconProps>> = {
  tutorial: IconSchool,
  satellite: IconSatellite,
  water: IconDroplet,
  weather: IconCloudRain,
  terrain: IconMountain,
  soil: IconPlant2,
  trees: IconTrees,
  crops: IconSeeding,
  other: IconSparkles,
};

/** Each topic's colour and its words, as the list's filters show them. */
export const TOPIC: Record<Topic, { color: string; label: string }> = {
  satellite: { color: "indigo", label: "Satellite" },
  water: { color: "blue", label: "Water & irrigation" },
  weather: { color: "cyan", label: "Weather" },
  trees: { color: "green", label: "Trees & orchards" },
  crops: { color: "lime", label: "Crops" },
  terrain: { color: "orange", label: "Terrain" },
  soil: { color: "yellow", label: "Soil" },
  tutorial: { color: "grape", label: "Tutorials" },
  other: { color: "gray", label: "Other" },
};

const SORTS: { value: Sort; label: string }[] = [
  { value: "top", label: "Sort: Best rated" },
  { value: "new", label: "Sort: Recently updated" },
  { value: "name", label: "Sort: Name" },
];

/** A topic as a small coloured pill: its icon and its name. */
export function TopicPill({ topic, count, active, onClick }: { topic: Topic; count?: number; active?: boolean; onClick?: () => void }) {
  const Icon = TOPIC_ICON[topic];
  const { color, label } = TOPIC[topic];
  const body = (
    <Group gap={6} wrap="nowrap">
      <Icon size={15} color={`var(--mantine-color-${color}-6)`} />
      <Text size="sm" fw={500}>
        {label}
      </Text>
      {count !== undefined && (
        <Text size="xs" c="dimmed">
          {count}
        </Text>
      )}
    </Group>
  );
  if (!onClick) return <span className="hub-pill">{body}</span>;
  return (
    <UnstyledButton className="hub-pill" data-active={active || undefined} onClick={onClick}>
      {body}
    </UnstyledButton>
  );
}

/** A flow in the list: author / name, then its topic, when it changed, its stars and comments. */
export function FlowItem({ card, onShow }: { card: Card; onShow: (c: Card) => void }) {
  const topic = topicOf(card);
  const Icon = TOPIC_ICON[topic];
  const summary = summaryOf(card.about);
  return (
    <UnstyledButton className="hub-item" onClick={() => onShow(card)}>
      <Group gap={10} wrap="nowrap" align="flex-start">
        <Avatar src={card.owner_avatar} size={30} radius="md" color="teal" mt={2}>
          {card.owner_name.slice(0, 1)}
        </Avatar>
        <Stack gap={3} style={{ minWidth: 0, flex: 1 }}>
          <Text className="hub-repo" truncate>
            <span className="hub-owner">{card.owner_name}</span>
            <span className="hub-slash">/</span>
            {card.name}
          </Text>
          {summary && (
            <Text size="xs" c="dimmed" lineClamp={1}>
              {summary}
            </Text>
          )}
          <Group gap={8} wrap="nowrap" className="hub-meta">
            <Group gap={4} wrap="nowrap">
              <Icon size={13} color={`var(--mantine-color-${TOPIC[topic].color}-6)`} />
              <span>{TOPIC[topic].label}</span>
            </Group>
            <span>•</span>
            <span>Updated {ago(card.updated_at)}</span>
            {card.ratings > 0 && (
              <>
                <span>•</span>
                <Group gap={3} wrap="nowrap">
                  <IconStarFilled size={12} color="var(--mantine-color-yellow-6)" />
                  <span>
                    {card.stars.toFixed(1)} ({card.ratings})
                  </span>
                </Group>
              </>
            )}
            {card.comments > 0 && (
              <>
                <span>•</span>
                <Group gap={3} wrap="nowrap">
                  <IconMessageCircle size={12} />
                  <span>{card.comments}</span>
                </Group>
              </>
            )}
            {card.visibility === "private" && (
              <Badge size="xs" variant="outline" color="gray" radius="sm">
                private
              </Badge>
            )}
          </Group>
        </Stack>
      </Group>
    </UnstyledButton>
  );
}

/** An example that comes with agrotwin, in the same list. */
function ExampleItem({ name, about, onOpen }: { name: string; about: string; onOpen: () => void }) {
  const title = name.replace(/\.twin\.ya?ml$/, "");
  const topic = topicOf({ name: title.replace(/_/g, " "), tags: [], about });
  const Icon = TOPIC_ICON[topic];
  return (
    <UnstyledButton className="hub-item" onClick={onOpen}>
      <Group gap={10} wrap="nowrap" align="flex-start">
        <Avatar src="/logo.svg" size={30} radius="md" mt={2} />
        <Stack gap={3} style={{ minWidth: 0, flex: 1 }}>
          <Text className="hub-repo" truncate>
            <span className="hub-owner">agrotwin</span>
            <span className="hub-slash">/</span>
            {title}
          </Text>
          <Text size="xs" c="dimmed" lineClamp={1}>
            {about}
          </Text>
          <Group gap={4} wrap="nowrap" className="hub-meta">
            <Icon size={13} color={`var(--mantine-color-${TOPIC[topic].color}-6)`} />
            <span>{TOPIC[topic].label}</span>
            <span>•</span>
            <span>comes with agrotwin</span>
          </Group>
        </Stack>
      </Group>
    </UnstyledButton>
  );
}

function SideTitle({ children }: { children: ReactNode }) {
  return (
    <Text size="xs" fw={700} c="dimmed" tt="uppercase" mb={8} style={{ letterSpacing: "0.06em" }}>
      {children}
    </Text>
  );
}

type Said = Comment & { flow: { name: string } };

interface HomeProps {
  /** Whether there is a hub: without it only the examples show. */
  online: boolean;
  examples: { name: string; about: string }[];
  onShow: (c: Card) => void;
  onExample: (name: string) => void;
  notSetUp: ReactNode;
}

export function HubHome({ online, examples, onShow, onExample, notSetUp }: HomeProps) {
  // The search and the filters are in the address (`&q=olive&topic=water&sort=new`).
  const route = useRoute();
  const q = route.q ?? "";
  const tag = route.tag ?? null;
  const topic = route.topic && route.topic in TOPIC ? (route.topic as Topic) : null;
  const sort: Sort = SORTS.some((s) => s.value === route.sort) ? (route.sort as Sort) : "top";
  const setQ = (v: string) => tweak({ q: v || undefined });
  const setTag = (v: string | null) => tweak({ tag: v ?? undefined });
  const setTopic = (v: Topic | null) => tweak({ topic: v ?? undefined });
  const setSort = (v: Sort) => tweak({ sort: v === "top" ? undefined : v });
  const [found, setFound] = useState<Card[]>();
  const [tags, setTags] = useState<{ tag: string; flows: number }[]>([]);
  const [said, setSaid] = useState<Said[]>();
  const [more, setMore] = useState(false);

  useEffect(() => {
    if (!online) return;
    void flowTags().then(setTags).catch(() => setTags([]));
    void latestComments(5).then(setSaid).catch(() => setSaid([]));
  }, [online]);

  // The list, as one types: every word in the name, card, tags or author.
  useEffect(() => {
    if (!online) return;
    const words = [q.trim(), tag ?? ""].join(" ").trim();
    const timer = setTimeout(() => void findFlows(words, "all", sort).then(setFound).catch(() => setFound([])), q ? 220 : 0);
    return () => clearTimeout(timer);
  }, [online, q, tag, sort]);

  const topics = useMemo(() => {
    const n = new Map<Topic, number>();
    for (const c of found ?? []) n.set(topicOf(c), (n.get(topicOf(c)) ?? 0) + 1);
    return (Object.keys(TOPIC) as Topic[]).filter((t) => n.get(t) || t === topic).map((t) => ({ topic: t, count: n.get(t) ?? 0 }));
  }, [found, topic]);
  const shown = found?.filter((c) => !topic || topicOf(c) === topic);

  const lessons = examples.filter((e) => !q.trim() || `${e.name} ${e.about}`.toLowerCase().includes(q.trim().toLowerCase()));
  const narrowed = !!(q.trim() || tag || topic);

  return (
    <Box className="hub-home">
      <aside className="hub-side">
        {online && (
          <>
            <Box mb="lg">
              <SideTitle>Topics</SideTitle>
              <Group gap={6}>
                {found === undefined
                  ? [0, 1, 2, 3].map((i) => <Skeleton key={i} h={28} w={90} radius="md" />)
                  : topics.map((t) => (
                      <TopicPill key={t.topic} topic={t.topic} count={t.count} active={topic === t.topic} onClick={() => setTopic(topic === t.topic ? null : t.topic)} />
                    ))}
              </Group>
            </Box>
            {tags.length > 0 && (
              <Box mb="lg">
                <SideTitle>Tags</SideTitle>
                <Group gap={6}>
                  {tags.map((t) => (
                    <UnstyledButton key={t.tag} className="hub-pill hub-tag" data-active={tag === t.tag || undefined} onClick={() => setTag(tag === t.tag ? null : t.tag)}>
                      <Text size="xs" fw={500}>
                        {t.tag}
                      </Text>
                      <Text size="xs" c="dimmed">
                        {t.flows}
                      </Text>
                    </UnstyledButton>
                  ))}
                </Group>
              </Box>
            )}
            <Box mb="lg">
              <SideTitle>Recent activity</SideTitle>
              {said === undefined ? (
                <Skeleton h={80} />
              ) : !said.length ? (
                <Text size="xs" c="dimmed">
                  Nobody has commented yet.
                </Text>
              ) : (
                <Stack gap={10}>
                  {said.map((c) => (
                    <UnstyledButton
                      key={c.id}
                      onClick={() => {
                        const card = found?.find((x) => x.id === c.flow_id);
                        if (card) onShow(card);
                        else void findFlows(c.flow.name, "all", "new").then((all) => all.find((x) => x.id === c.flow_id) && onShow(all.find((x) => x.id === c.flow_id)!));
                      }}
                    >
                      <Group gap={8} wrap="nowrap" align="flex-start">
                        <Avatar src={c.profile?.avatar_url} size={22} radius="xl" color="blue">
                          {c.profile?.name.slice(0, 1)}
                        </Avatar>
                        <div style={{ minWidth: 0 }}>
                          <Text size="xs" truncate>
                            <b>{c.profile?.name || "Someone"}</b> on <span className="hub-mono">{c.flow.name}</span>
                          </Text>
                          <Text size="xs" c="dimmed" lineClamp={2}>
                            {c.body} · {ago(c.created_at)}
                          </Text>
                        </div>
                      </Group>
                    </UnstyledButton>
                  ))}
                </Stack>
              )}
            </Box>
          </>
        )}
        <Box>
          <SideTitle>Learn</SideTitle>
          <Stack gap={4}>
            <UnstyledButton className="hub-link" onClick={() => setTopic(topic === "tutorial" ? null : "tutorial")} disabled={!online}>
              <IconSchool size={15} /> Tutorials people shared
            </UnstyledButton>
            <UnstyledButton className="hub-link" onClick={() => document.getElementById("hub-examples")?.scrollIntoView({ behavior: "smooth" })}>
              <IconBook2 size={15} /> {examples.length} examples to start from
            </UnstyledButton>
          </Stack>
        </Box>
      </aside>

      <main className="hub-main">
        <Group justify="space-between" mb="md" gap="sm">
          <Group gap={10} align="baseline">
            <Title order={2} fz={22}>
              Flows
            </Title>
            {found && (
              <Text c="dimmed" fw={500}>
                {shown?.length}
              </Text>
            )}
          </Group>
          <Group gap="xs" wrap="nowrap">
            <TextInput
              w={{ base: 200, sm: 300 }}
              size="sm"
              leftSection={<IconSearch size={15} />}
              rightSection={
                q ? (
                  <UnstyledButton onClick={() => setQ("")} aria-label="Clear the search">
                    <IconX size={15} />
                  </UnstyledButton>
                ) : undefined
              }
              placeholder="Filter by name, tag or person"
              value={q}
              onChange={(e) => setQ(e.currentTarget.value)}
              disabled={!online}
              data-autofocus
            />
            <Select w={200} size="sm" data={SORTS} value={sort} onChange={(v) => v && setSort(v as Sort)} allowDeselect={false} aria-label="Order" disabled={!online} />
          </Group>
        </Group>

        {narrowed && (
          <Group gap={6} mb="md">
            {topic && <Filter label={TOPIC[topic].label} onClear={() => setTopic(null)} />}
            {tag && <Filter label={`#${tag}`} onClear={() => setTag(null)} />}
            {q.trim() && <Filter label={`“${q.trim()}”`} onClear={() => setQ("")} />}
          </Group>
        )}

        {!online ? (
          notSetUp
        ) : shown === undefined ? (
          <SimpleGrid cols={{ base: 1, lg: 2 }} spacing="sm">
            {[0, 1, 2, 3, 4, 5].map((i) => (
              <Skeleton key={i} h={78} radius="md" />
            ))}
          </SimpleGrid>
        ) : shown.length ? (
          <SimpleGrid cols={{ base: 1, lg: 2 }} spacing="sm">
            {shown.map((c) => (
              <FlowItem key={c.id} card={c} onShow={onShow} />
            ))}
          </SimpleGrid>
        ) : (
          <Center h={160}>
            <Stack align="center" gap={4}>
              <Text fw={600}>{narrowed ? "Nothing like that yet" : "No flows shared yet"}</Text>
              <Text size="sm" c="dimmed">
                {narrowed ? "Try other words, or share a twin of yours that does it." : "Share the first from My twins."}
              </Text>
            </Stack>
          </Center>
        )}

        {lessons.length > 0 && (
          <Box mt={40} id="hub-examples">
            <Group gap={10} align="baseline" mb={4}>
              <Title order={3} fz={18}>
                Examples
              </Title>
              <Text c="dimmed" fw={500}>
                {lessons.length}
              </Text>
            </Group>
            <Text size="sm" c="dimmed" mb="md">
              They come with agrotwin and run without the hub: open one and every step is a node you can click.
            </Text>
            <SimpleGrid cols={{ base: 1, lg: 2 }} spacing="sm">
              {(more ? lessons : lessons.slice(0, 10)).map((e) => (
                <ExampleItem key={e.name} name={e.name} about={e.about} onOpen={() => onExample(e.name)} />
              ))}
            </SimpleGrid>
            {lessons.length > 10 && (
              <Button variant="default" size="xs" mt="md" onClick={() => setMore(!more)}>
                {more ? "Fewer" : `All ${lessons.length} examples`}
              </Button>
            )}
          </Box>
        )}
      </main>
    </Box>
  );
}

function Filter({ label, onClear }: { label: string; onClear: () => void }) {
  return (
    <Badge
      variant="light"
      color="gray"
      size="lg"
      radius="sm"
      tt="none"
      fw={500}
      rightSection={
        <UnstyledButton onClick={onClear} aria-label={`Remove ${label}`} style={{ display: "flex" }}>
          <IconX size={12} />
        </UnstyledButton>
      }
    >
      {label}
    </Badge>
  );
}
