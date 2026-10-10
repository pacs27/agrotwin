// A Python node's code: an editor that colours Python, completes the node's inputs and what numpy,
// scipy.ndimage and math offer (`code.ts`), and a list of them to insert with a click. Ruff checks
// it as it is typed and formats it (`pylint.ts`, `ruff.ts`); a button opens the same editor big,
// with the list beside it. The code is sent when it is done (Ctrl/Cmd+Enter, leaving the editor or
// closing the big one), as the engine checks it again.

import { autocompletion, closeBrackets, closeBracketsKeymap, completionKeymap, type Completion, type CompletionContext } from "@codemirror/autocomplete";
import { defaultKeymap, history, historyKeymap, indentWithTab } from "@codemirror/commands";
import { python } from "@codemirror/lang-python";
import { bracketMatching, HighlightStyle, indentUnit, syntaxHighlighting } from "@codemirror/language";
import { Compartment, EditorState } from "@codemirror/state";
import { forceLinting, linter, lintGutter, lintKeymap } from "@codemirror/lint";
import { EditorView, keymap, lineNumbers, placeholder as hint, tooltips } from "@codemirror/view";
import { tags as t } from "@lezer/highlight";
import { ActionIcon, Box, Button, Code, Group, Kbd, Modal, Popover, ScrollArea, Text, TextInput, Tooltip, UnstyledButton, useComputedColorScheme } from "@mantine/core";
import { IconArrowsMaximize, IconBraces, IconSearch, IconSparkles } from "@tabler/icons-react";
import { useEffect, useMemo, useRef, useState } from "react";
import { Info, InfoLine } from "./Info";
import { completions, GRID, inputNames, LIBRARIES, starter, type Name } from "../code";
import { syntaxErrors } from "../pylint";
import { format, lint, ruff } from "../ruff";

type Input = { id: string; shape: boolean };

// One style for both schemes: the colours are Mantine's, so they follow light and dark.
const colours = HighlightStyle.define([
  { tag: [t.keyword, t.controlKeyword, t.definitionKeyword, t.moduleKeyword], color: "var(--mantine-color-violet-6)", fontWeight: "600" },
  { tag: [t.string, t.special(t.string)], color: "var(--mantine-color-green-7)" },
  { tag: [t.number, t.bool, t.null], color: "var(--mantine-color-orange-7)" },
  { tag: t.comment, color: "var(--mantine-color-dimmed)", fontStyle: "italic" },
  { tag: [t.function(t.variableName), t.function(t.propertyName)], color: "var(--mantine-color-blue-6)" },
  { tag: t.propertyName, color: "var(--mantine-color-cyan-7)" },
  { tag: [t.operator, t.punctuation], color: "var(--mantine-color-gray-6)" },
]);

function theme(dark: boolean) {
  return EditorView.theme(
    {
      "&": { fontSize: "12.5px", background: "var(--mantine-color-default)", borderRadius: "var(--mantine-radius-sm)", border: "1px solid var(--mantine-color-default-border)" },
      "&.cm-focused": { outline: "none", borderColor: "var(--mantine-primary-color-filled)" },
      ".cm-content": { fontFamily: "var(--mantine-font-family-monospace)", padding: "8px 0", caretColor: "var(--mantine-color-text)" },
      ".cm-scroller": { fontFamily: "var(--mantine-font-family-monospace)", lineHeight: "1.55" },
      ".cm-gutters": { background: "transparent", border: "0", color: "var(--mantine-color-dimmed)" },
      ".cm-activeLine": { background: "transparent" },
      ".cm-selectionBackground, &.cm-focused .cm-selectionBackground": { background: "color-mix(in srgb, var(--mantine-primary-color-filled) 22%, transparent) !important" },
      ".cm-placeholder": { color: "var(--mantine-color-dimmed)" },
      ".cm-tooltip": { border: "1px solid var(--mantine-color-default-border)", background: "var(--mantine-color-body)", borderRadius: "6px" },
      ".cm-tooltip-autocomplete > ul > li[aria-selected]": { background: "var(--mantine-primary-color-filled)", color: "white" },
      ".cm-tooltip-autocomplete > ul": { maxWidth: "420px", fontFamily: "var(--mantine-font-family-monospace)" },
      ".cm-completionDetail": { opacity: 0.7, fontStyle: "normal", marginLeft: "8px", fontFamily: "var(--mantine-font-family)" },
      ".cm-diagnostic": { fontFamily: "var(--mantine-font-family)", fontSize: "12px", padding: "4px 8px" },
      ".cm-diagnosticSource": { opacity: 0.7, fontFamily: "var(--mantine-font-family-monospace)" },
      ".cm-diagnosticAction": { background: "var(--mantine-primary-color-filled)", borderRadius: "4px" },
      ".cm-lint-marker": { width: "0.8em", height: "0.8em" },
    },
    { dark },
  );
}

function complete(names: Name[]) {
  const options: Completion[] = names.map((n) => ({
    label: n.label,
    apply: n.insert ?? n.label,
    detail: n.info,
    type: n.insert ? "function" : "variable",
  }));
  return (ctx: CompletionContext) => {
    const word = ctx.matchBefore(/[\w.]+/);
    if (!word || (word.from === word.to && !ctx.explicit)) return null;
    return { from: word.from, options, validFor: /^[\w.]*$/ };
  };
}

/** The names to insert, by kind, searchable. */
function Available({ inputs, onPick, height = 340 }: { inputs: Input[]; onPick: (n: Name) => void; height?: number | string }) {
  const [q, setQ] = useState("");
  const groups = [{ title: "Inputs", names: inputNames(inputs) }, { title: "Grid", names: GRID }, ...LIBRARIES];
  const words = q.trim().toLowerCase();
  const shown = groups
    .map((g) => ({ ...g, names: g.names.filter((n) => !words || `${n.label} ${n.info}`.toLowerCase().includes(words)) }))
    .filter((g) => g.names.length);
  return (
    <Box w={330}>
      <TextInput size="xs" placeholder="Search: mean, filter, mask…" leftSection={<IconSearch size={13} />} value={q} onChange={(e) => setQ(e.currentTarget.value)} mb={6} data-autofocus />
      <ScrollArea.Autosize mah={height} type="auto">
        {shown.map((g) => (
          <Box key={g.title} mb={6}>
            <Text size="xs" fw={600} c="dimmed" px={6} mb={2}>
              {g.title}
            </Text>
            {g.names.map((n) => (
              <UnstyledButton key={n.label} className="code-name" onClick={() => onPick(n)}>
                <code>{n.label}</code>
                <Text size="xs" c="dimmed" truncate>
                  {n.info}
                </Text>
              </UnstyledButton>
            ))}
          </Box>
        ))}
        {!shown.length && (
          <Text size="xs" c="dimmed" ta="center" py="sm">
            Nothing matches.
          </Text>
        )}
      </ScrollArea.Autosize>
    </Box>
  );
}

export function CodeEditor({ value, commit, inputs, label, error, message }: { value: string; commit: (text: string) => void; inputs: Input[]; label: React.ReactNode; error?: boolean; message?: React.ReactNode }) {
  const host = useRef<HTMLDivElement>(null);
  const view = useRef<EditorView>();
  const sent = useRef(value);
  const send = useRef(commit);
  send.current = commit;
  const ids = useRef<string[]>([]);
  ids.current = inputs.map((i) => i.id);
  const dark = useComputedColorScheme("light") === "dark";
  const look = useMemo(() => new Compartment(), []);
  const words = useMemo(() => new Compartment(), []);
  const [open, setOpen] = useState(false);
  const [big, setBig] = useState(false);
  const [ready, setReady] = useState<Awaited<ReturnType<typeof ruff>> | undefined>(undefined);
  const checker = useRef(ready);
  checker.current = ready;
  const key = inputs.map((i) => `${i.id}:${i.shape}`).join(",");

  const done = () => {
    const text = view.current?.state.doc.toString() ?? "";
    if (text !== sent.current) {
      sent.current = text;
      send.current(text);
    }
  };

  /** The code as Ruff formats it, in place; nothing when it cannot be read. */
  const tidy = () => {
    const v = view.current;
    const r = checker.current;
    if (!v || !r) return false;
    const text = v.state.doc.toString();
    const out = format(r, text, ids.current);
    if (out !== undefined && out !== text) v.dispatch({ changes: { from: 0, to: v.state.doc.length, insert: out } });
    return true;
  };

  useEffect(() => {
    const v = new EditorView({
      parent: host.current!,
      state: EditorState.create({
        doc: value,
        extensions: [
          lineNumbers(),
          lintGutter(),
          EditorView.lineWrapping,
          history(),
          bracketMatching(),
          closeBrackets(),
          indentUnit.of("    "),
          EditorState.tabSize.of(4),
          python(),
          syntaxHighlighting(colours),
          // Completions and lint messages float over the page, not clipped by the side panel.
          tooltips({ parent: document.body }),
          words.of(autocompletion({ override: [complete(completions(inputs))], icons: false })),
          linter((v) => (checker.current ? lint(checker.current, v.state.doc.toString(), ids.current) : syntaxErrors(v.state)), { delay: 300 }),
          look.of(theme(dark)),
          hint(starter(inputs)),
          keymap.of([
            { key: "Mod-Enter", run: () => (done(), true) },
            { key: "Shift-Alt-f", run: () => tidy() },
            ...closeBracketsKeymap,
            ...completionKeymap,
            ...lintKeymap,
            ...historyKeymap,
            indentWithTab,
            ...defaultKeymap,
          ]),
          EditorView.domEventHandlers({ blur: () => done() }),
        ],
      }),
    });
    view.current = v;
    let gone = false;
    void ruff().then((r) => {
      if (gone) return;
      setReady(r);
      checker.current = r;
      forceLinting(v);
    });
    return () => {
      gone = true;
      v.destroy();
    };
    // The editor is made once; what changes later is reconfigured below.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  useEffect(() => view.current?.dispatch({ effects: look.reconfigure(theme(dark)) }), [dark, look]);
  useEffect(() => {
    view.current?.dispatch({ effects: words.reconfigure(autocompletion({ override: [complete(completions(inputs))], icons: false })) });
    if (view.current) forceLinting(view.current);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [key, words]);
  // The graph's code shows again when it changes from elsewhere (undo, another load).
  useEffect(() => {
    const v = view.current;
    if (!v || value === v.state.doc.toString()) return;
    sent.current = value;
    v.dispatch({ changes: { from: 0, to: v.state.doc.length, insert: value } });
  }, [value]);

  // One editor: the big one is the same view, moved into the window and back.
  const bigHost = (el: HTMLDivElement | null) => {
    const v = view.current;
    if (!v || !el || v.dom.parentElement === el) return;
    el.appendChild(v.dom);
    v.requestMeasure();
    v.focus();
  };
  const close = () => {
    const v = view.current;
    if (v && host.current) {
      host.current.appendChild(v.dom);
      v.requestMeasure();
    }
    setBig(false);
    done();
  };

  const insert = (n: Name) => {
    const v = view.current;
    if (!v) return;
    const text = n.insert ?? n.label;
    const { from, to } = v.state.selection.main;
    v.dispatch({ changes: { from, to, insert: text }, selection: { anchor: from + text.length } });
    setOpen(false);
    v.focus();
  };

  const formatButton = (size: "compact-xs" | "compact-sm") => (
    <Tooltip label={ready ? "Format the code (Shift+Alt+F)" : ready === null ? "Ruff did not load" : "Loading Ruff…"}>
      <Button size={size} variant="subtle" leftSection={<IconSparkles size={13} />} disabled={!ready} onClick={() => tidy()}>
        Format
      </Button>
    </Tooltip>
  );
  const help = (
    <Info label="How to write it">
      <InfoLine>Each input is named by the id of the node it comes from; a shape has <Code>.mask</Code> and <Code>.geojson</Code>. <Code>np</Code>, <Code>ndimage</Code> and <Code>math</Code> are ready, with no import.</InfoLine>
      <InfoLine>Return the result. Ctrl+Space completes a name, Ctrl+Enter applies the code, Shift+Alt+F formats it.</InfoLine>
      <InfoLine>Ruff checks the code as you type: a red line will not run, a yellow one is worth a look; hover it for why, and some offer a fix.</InfoLine>
    </Info>
  );

  return (
    <Box>
      <Group justify="space-between" mb={4} wrap="nowrap">
        <Text size="sm" fw={500} component="div">
          {label}
        </Text>
        <Group gap={2} wrap="nowrap">
          {help}
          {formatButton("compact-xs")}
          <Popover opened={open} onChange={setOpen} position="bottom-end" shadow="md" withinPortal trapFocus>
            <Popover.Target>
              <Button size="compact-xs" variant="subtle" leftSection={<IconBraces size={13} />} onClick={() => setOpen((o) => !o)}>
                Functions
              </Button>
            </Popover.Target>
            <Popover.Dropdown p={8}>
              <Available inputs={inputs} onPick={insert} />
            </Popover.Dropdown>
          </Popover>
          <Tooltip label="Open a big editor">
            <ActionIcon size="sm" variant="subtle" onClick={() => setBig(true)} aria-label="Open a big editor">
              <IconArrowsMaximize size={14} />
            </ActionIcon>
          </Tooltip>
        </Group>
      </Group>
      <div ref={host} className={`code-editor${error ? " bad" : ""}`} />
      <Modal
        opened={big}
        onClose={close}
        size="90vw"
        centered
        trapFocus={false}
        padding="md"
        title={
          <Group gap={10} wrap="nowrap">
            <Text fw={600} component="div">
              {label}
            </Text>
            {help}
            {formatButton("compact-sm")}
            <Text size="xs" c="dimmed">
              <Kbd size="xs">Ctrl</Kbd>+<Kbd size="xs">Enter</Kbd> applies, <Kbd size="xs">Esc</Kbd> closes and applies
            </Text>
          </Group>
        }
      >
        {/* The engine's error for the code, which the inspector shows behind the window. */}
        {message && <Box mb="sm">{message}</Box>}
        <Group align="stretch" wrap="nowrap" gap="md" h="76vh">
          <div ref={bigHost} className={`code-editor big${error ? " bad" : ""}`} style={{ flex: 1, minWidth: 0 }} />
          <Available inputs={inputs} onPick={insert} height="calc(76vh - 40px)" />
        </Group>
      </Modal>
    </Box>
  );
}

/** Python to read, coloured as in the editor: a function's code, which lives in a file. */
export function PythonView({ code }: { code: string }) {
  const host = useRef<HTMLDivElement>(null);
  const dark = useComputedColorScheme("light") === "dark";
  useEffect(() => {
    const v = new EditorView({
      parent: host.current!,
      state: EditorState.create({
        doc: code,
        extensions: [lineNumbers(), EditorView.lineWrapping, python(), syntaxHighlighting(colours), theme(dark), EditorState.readOnly.of(true), EditorView.editable.of(false)],
      }),
    });
    return () => v.destroy();
  }, [code, dark]);
  return <div ref={host} className="code-editor read" />;
}
