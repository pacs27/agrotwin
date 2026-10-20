// The tutorial, a page of its own over the editor (`?page=tutorial&tab=<chapter>`): the chapters
// of `docs/guide`, published with the editor under `/tutorial/`, with a list of them beside the
// one on show. Only `images/tutorial-*.webp` is shown as a picture (tutorial.ts).

import { Box, Button, Center, Group, Loader, Modal, NavLink, Select, Stack, Text, Tooltip } from "@mantine/core";
import { useMediaQuery } from "@mantine/hooks";
import { IconArrowLeft, IconArrowRight } from "@tabler/icons-react";
import { Fragment, useEffect, useRef, useState } from "react";
import { go, useRoute } from "../route";
import { chapterOf, links, parts, type Chapter } from "../tutorial";
import { Prose } from "./FlowPage";

export function TutorialPage() {
  const route = useRoute();
  const opened = route.page === "tutorial";
  const narrow = useMediaQuery("(max-width: 62em)");
  const [chapters, setChapters] = useState<Chapter[] | null>(null);
  const [texts, setTexts] = useState<Record<string, string>>({});
  const [error, setError] = useState<string | null>(null);
  const top = useRef<HTMLDivElement>(null);
  const close = () => go({});

  const slug = chapters?.find((c) => c.slug === route.tab)?.slug ?? chapters?.[0]?.slug;
  const at = chapters?.findIndex((c) => c.slug === slug) ?? -1;
  const open = (to: string) => go({ page: "tutorial", tab: to });

  const get = (path: string) => fetch(`/tutorial/${path}`).then((r) => (r.ok ? r : Promise.reject(new Error(`the tutorial is not here (${path}: ${r.status})`))));
  useEffect(() => {
    if (!opened || chapters) return;
    get("index.json")
      .then((r) => r.json() as Promise<Chapter[]>)
      .then(setChapters)
      .catch((e) => setError((e as Error).message));
  }, [opened, chapters]);
  useEffect(() => {
    if (!opened || !slug || texts[slug] !== undefined) return;
    get(`${slug}.md`)
      .then((r) => r.text())
      .then((t) => setTexts((all) => ({ ...all, [slug]: t })))
      .catch((e) => setError((e as Error).message));
  }, [opened, slug, texts]);
  useEffect(() => {
    top.current?.scrollIntoView({ block: "start" });
  }, [slug]);

  const doc = slug ? texts[slug] : undefined;
  // A click on a link to another chapter opens it here; the rest are web addresses.
  const onClick = (e: React.MouseEvent) => {
    const a = (e.target as HTMLElement).closest("a");
    const to = a ? chapterOf(a.getAttribute("href") ?? "") : null;
    if (to) {
      e.preventDefault();
      open(to);
    }
  };

  return (
    <Modal
      opened={opened}
      onClose={close}
      fullScreen
      withCloseButton={false}
      padding={0}
      transitionProps={{ transition: "fade", duration: 150 }}
      styles={{ body: { height: "100%", display: "flex", flexDirection: "column" } }}
    >
      <Group className="hub-bar" px="md" h={60} wrap="nowrap" gap="sm">
        <Tooltip label="Back to the editor (Esc)">
          <Button variant="subtle" color="gray" leftSection={<IconArrowLeft size={16} />} onClick={close} px={8}>
            Editor
          </Button>
        </Tooltip>
        <Group gap={8} wrap="nowrap">
          <img src="/logo.svg" alt="" width={26} height={26} />
          <Text fw={700} size="lg" style={{ letterSpacing: "-0.02em" }}>
            <span style={{ color: "#4C9A2A" }}>agro</span>
            <span style={{ color: "#1F9E89" }}>twin</span> <span style={{ fontWeight: 500 }}>tutorial</span>
          </Text>
        </Group>
      </Group>
      <div className="hub-body">
        <Box maw={1180} mx="auto" px={{ base: "md", sm: "xl" }} py="xl">
          {error && (
            <Text c="red" size="sm">
              {error}
            </Text>
          )}
          {!error && !chapters && (
            <Center py="xl">
              <Loader size="sm" />
            </Center>
          )}
          {chapters && (
            <div className="tutorial-layout">
              {narrow ? (
                <Select
                  aria-label="Chapter"
                  data={chapters.map((c, i) => ({ value: c.slug, label: `${i + 1}. ${c.title}` }))}
                  value={slug}
                  onChange={(v) => v && open(v)}
                  allowDeselect={false}
                  mb="md"
                />
              ) : (
                <Stack gap={2} className="tutorial-nav">
                  <Text size="xs" fw={700} tt="uppercase" c="dimmed" mb={6} style={{ letterSpacing: "0.06em" }}>
                    Chapters
                  </Text>
                  {chapters.map((c, i) => (
                    <NavLink key={c.slug} active={c.slug === slug} label={`${i + 1}. ${c.title}`} onClick={() => open(c.slug)} />
                  ))}
                </Stack>
              )}
              <div className="tutorial" onClick={onClick}>
                <div ref={top} />
                {doc === undefined ? (
                  <Center py="xl">
                    <Loader size="sm" />
                  </Center>
                ) : (
                  parts(doc).map((p, i) => (
                    <Fragment key={i}>{"text" in p ? <Prose doc={links(p.text, chapters)} /> : <img src={`/tutorial/${p.src}`} alt={p.alt} loading="lazy" />}</Fragment>
                  ))
                )}
                {doc !== undefined && (
                  <Group justify="space-between" mt="xl" pt="md" className="tutorial-pager">
                    {at > 0 ? (
                      <Button variant="default" leftSection={<IconArrowLeft size={16} />} onClick={() => open(chapters[at - 1].slug)}>
                        {chapters[at - 1].title}
                      </Button>
                    ) : (
                      <span />
                    )}
                    {at >= 0 && at < chapters.length - 1 && (
                      <Button rightSection={<IconArrowRight size={16} />} onClick={() => open(chapters[at + 1].slug)}>
                        {chapters[at + 1].title}
                      </Button>
                    )}
                  </Group>
                )}
              </div>
            </div>
          )}
        </Box>
      </div>
    </Modal>
  );
}
