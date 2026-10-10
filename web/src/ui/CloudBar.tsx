// The cloud in the top bar: beside the twin open, a switch that keeps it in the cloud (on: it goes
// up now and again after every save; off: its copy in the cloud is taken away) and, once there, a
// switch that makes it public (each asking first); on the right, one's agrotwin cloud account.
//
// The twin's file in the folder is what goes up: turning the switch on saves first when there are
// changes, and an example open (not in the folder yet) is saved as one's own twin first.

import { Avatar, Button, Group, Loader, Menu, Modal, Switch, Text, Tooltip, UnstyledButton } from "@mantine/core";
import { useCallback, useEffect, useRef, useState } from "react";
import { IconBrandGoogleFilled, IconCheck, IconCloud, IconLock, IconLogout, IconUser, IconWorld } from "@tabler/icons-react";
import { api } from "../api";
import { change, findFlows, flowName, remove, sha256, signIn, signOut, upload, useCloud, type Card } from "../cloud";
import { save, status, type State } from "../store";

function said(e: unknown): void {
  status(`Cloud: ${e instanceof Error ? e.message : String(e)}`, "bad");
}

/** Where the twin open stands with its copy in the cloud. */
type Standing = { kind: "loading" } | { kind: "none" } | { kind: "same"; card: Card } | { kind: "changed"; card: Card };

// The switches' words sit beside them like the bar's buttons, not like a form's.
const SWITCH = { label: { fontSize: "var(--mantine-font-size-sm)", paddingInlineStart: 6, cursor: "pointer" }, body: { alignItems: "center" } };

const cardOf = (s: Standing) => (s.kind === "same" || s.kind === "changed" ? s.card : undefined);

export function CloudSync({ state }: { state: State }) {
  const { configured, person } = useCloud();
  // An example open is already named as the copy its first Save writes in the folder.
  const file = state.twinFile ? state.twins?.current : undefined;
  const copy = !!state.copyOf;
  const [standing, setStanding] = useState<Standing>({ kind: "loading" });
  const [busy, setBusy] = useState(false);
  // The change that waits for "are you sure?": taking the twin out of the cloud, or flipping who sees it.
  const [asking, setAsking] = useState<"out" | "visibility" | null>(null);
  const working = useRef(false);

  const look = useCallback(async (): Promise<Standing | undefined> => {
    if (!configured || !person || !file) return;
    if (copy) {
      setStanding({ kind: "none" });
      return { kind: "none" };
    }
    try {
      const name = flowName(file);
      const [{ texts }, mine] = await Promise.all([api.twinTexts(), findFlows(name, "mine", "name")]);
      const card = mine.find((c) => c.name === name);
      const text = texts[file];
      const next: Standing = !card
        ? { kind: "none" }
        : { kind: text !== undefined && (await sha256(text)) === card.sha256 ? "same" : "changed", card };
      setStanding(next);
      return next;
    } catch (e) {
      said(e);
    }
  }, [configured, person, file, copy]);

  /** Sends the twin's file up: a new flow (private) without `card`, else its new text. */
  const push = useCallback(
    async (card: Card | undefined, quiet: boolean) => {
      if (!file || working.current) return;
      working.current = true;
      setBusy(true);
      try {
        // An example is written into the folder first, as one's own twin.
        if ((state.dirty || copy) && !(await save())) return;
        const { texts } = await api.twinTexts();
        await upload(flowName(file), texts[file], card);
        if (!quiet)
          status(
            `${copy ? `Saved in your folder as ${file}; ` : ""}${flowName(file)} is in the cloud, private: it goes up again after every save.`,
            "ok",
          );
        await look();
      } catch (e) {
        said(e);
      } finally {
        working.current = false;
        setBusy(false);
      }
    },
    [file, copy, state.dirty, look],
  );

  // Looked at again on opening another twin and on signing in.
  useEffect(() => {
    setStanding({ kind: "loading" });
    void look();
  }, [look]);
  // After each save, a twin kept in the cloud goes up again by itself.
  useEffect(() => {
    if (state.dirty) return;
    void look().then((s) => {
      if (s?.kind === "changed") void push(s.card, true);
    });
  }, [state.dirty, look, push]);

  if (!configured) return null;
  if (!person)
    return (
      <Tooltip label="Sign in to agrotwin cloud to keep this twin in the cloud and share it">
        <Switch size="sm" checked={false} onChange={() => void signIn().catch(said)} label="Cloud" thumbIcon={<IconCloud size={10} />} styles={SWITCH} />
      </Tooltip>
    );
  if (!file)
    return (
      <Tooltip label="Only a twin of your folder goes to the cloud: Save it first">
        <Switch size="sm" checked={false} disabled label="Cloud" styles={SWITCH} />
      </Tooltip>
    );

  const card = cardOf(standing);
  const on = !!card;
  const behind = standing.kind === "changed" || (on && state.dirty);

  const flip = async (c: Card) => {
    setAsking(null);
    const visibility = c.visibility === "public" ? "private" : "public";
    setBusy(true);
    try {
      await change(c.id, { visibility });
      status(visibility === "public" ? `${c.name} is public: anyone finds it in Flows.` : `${c.name} is private: only you see it.`, "ok");
      setStanding((s) => (s.kind === "same" || s.kind === "changed" ? { ...s, card: { ...s.card, visibility } } : s));
    } catch (e) {
      said(e);
    } finally {
      setBusy(false);
    }
  };

  const takeAway = async (c: Card) => {
    setAsking(null);
    setBusy(true);
    try {
      await remove(c.id);
      status(`${c.name} is no longer in the cloud; the twin stays in your folder.`, "ok");
      setStanding({ kind: "none" });
    } catch (e) {
      said(e);
    } finally {
      setBusy(false);
    }
  };

  const label =
    standing.kind === "loading"
      ? "Looking at the cloud..."
      : !on
        ? copy
          ? `Off: an example. Turn on to save it in your folder as ${file} and keep it in the cloud (private)`
          : "Off: this twin is only in your folder. Turn on to keep it in the cloud (private)"
        : busy
          ? "Sending..."
          : behind
            ? "On: the changes go up when you save"
            : "On: in sync with the cloud";

  return (
    <Group gap="xs" wrap="nowrap" ml={4}>
      <Tooltip label={label}>
        <Switch
          size="sm"
          color="teal"
          label={
            <Group gap={4} wrap="nowrap">
              Cloud
              {busy || standing.kind === "loading" ? (
                <Loader size={10} />
              ) : on && !behind ? (
                <IconCheck size={12} color="var(--mantine-color-teal-6)" />
              ) : on ? (
                <span style={{ width: 7, height: 7, borderRadius: 7, background: "var(--mantine-color-orange-5)" }} />
              ) : null}
            </Group>
          }
          checked={on}
          disabled={busy || standing.kind === "loading"}
          onChange={(e) => (e.currentTarget.checked ? void push(undefined, false) : setAsking("out"))}
          thumbIcon={<IconCloud size={10} color={on ? "var(--mantine-color-teal-6)" : "var(--mantine-color-gray-5)"} />}
          styles={SWITCH}
        />
      </Tooltip>
      {card && (
        <Tooltip label={card.visibility === "public" ? "Public: anyone finds it in Flows" : "Private: only you see it. Turn on to share it in Flows"}>
          <Switch
            size="sm"
            color="teal"
            label="Public"
            checked={card.visibility === "public"}
            disabled={busy}
            onChange={() => setAsking("visibility")}
            thumbIcon={card.visibility === "public" ? <IconWorld size={10} color="var(--mantine-color-teal-6)" /> : <IconLock size={10} color="var(--mantine-color-gray-5)" />}
            styles={SWITCH}
            visibleFrom="sm"
          />
        </Tooltip>
      )}
      <Modal
        opened={asking === "out"}
        onClose={() => setAsking(null)}
        title={`Take ${card?.name ?? "this twin"} out of the cloud?`}
        centered
        size="sm"
      >
        <Text size="sm" c="dimmed">
          The twin stays in your folder. Its copy in the cloud goes away, with its ratings and comments
          {card?.visibility === "public" ? ", and nobody finds it in Flows any more" : ""}.
        </Text>
        <Group justify="flex-end" mt="lg">
          <Button variant="default" onClick={() => setAsking(null)}>
            Keep it
          </Button>
          <Button color="red" onClick={() => card && void takeAway(card)}>
            Take it out
          </Button>
        </Group>
      </Modal>
      <Modal
        opened={asking === "visibility"}
        onClose={() => setAsking(null)}
        title={card?.visibility === "public" ? `Make ${card.name} private?` : `Make ${card?.name ?? "this twin"} public?`}
        centered
        size="sm"
      >
        {card?.visibility === "public" ? (
          <Text size="sm" c="dimmed">
            Only you will see it. It leaves Flows; its ratings and comments are kept and come back if you make it public again.
          </Text>
        ) : (
          <Text size="sm" c="dimmed">
            Anyone will find it in Flows, open it, rate it and comment on it, and from now on every save goes up for them to see. It
            carries only the twin's text: no keys, no results, no files of your folder.
          </Text>
        )}
        <Group justify="flex-end" mt="lg">
          <Button variant="default" onClick={() => setAsking(null)}>
            Cancel
          </Button>
          <Button
            color={card?.visibility === "public" ? "gray" : "teal"}
            leftSection={card?.visibility === "public" ? <IconLock size={16} /> : <IconWorld size={16} />}
            onClick={() => card && void flip(card)}
          >
            {card?.visibility === "public" ? "Make it private" : "Make it public"}
          </Button>
        </Group>
      </Modal>
    </Group>
  );
}

/** One's agrotwin cloud account, top right: sign in, or the avatar with one's twins and sign out. */
export function CloudAccount({ onHub }: { onHub: (start: "explore" | "mine") => void }) {
  const { configured, person } = useCloud();
  if (!configured) return null;
  if (!person)
    return (
      <Tooltip label="Optional: keep your twins in agrotwin cloud, share them, rate and comment">
        <Button variant="default" size="compact-sm" radius="xl" leftSection={<IconBrandGoogleFilled size={14} />} onClick={() => void signIn().catch(said)}>
          Sign in
        </Button>
      </Tooltip>
    );
  return (
    <Menu position="bottom-end" shadow="md" width={220}>
      <Menu.Target>
        <UnstyledButton aria-label="agrotwin cloud account">
          <Avatar src={person.avatar} alt={person.name} radius="xl" size={30}>
            {person.name.slice(0, 1).toUpperCase()}
          </Avatar>
        </UnstyledButton>
      </Menu.Target>
      <Menu.Dropdown>
        <Menu.Label>
          <Text size="xs" c="dimmed">
            agrotwin cloud
          </Text>
          <Text size="sm" fw={600} c="var(--mantine-color-text)" truncate>
            {person.name}
          </Text>
        </Menu.Label>
        <Menu.Divider />
        <Menu.Item leftSection={<IconUser size={16} />} onClick={() => onHub("mine")}>
          My twins
        </Menu.Item>
        <Menu.Item leftSection={<IconWorld size={16} />} onClick={() => onHub("explore")}>
          Explore flows
        </Menu.Item>
        <Menu.Divider />
        <Menu.Item leftSection={<IconLogout size={16} />} onClick={() => void signOut().catch(said)}>
          Sign out
        </Menu.Item>
      </Menu.Dropdown>
    </Menu>
  );
}
