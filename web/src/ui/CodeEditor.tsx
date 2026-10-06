// A Python node's code: an editor that colours Python, completes the node's inputs and what numpy,
// scipy.ndimage and math offer (`code.ts`), and a list of them to insert with a click. The code
// is sent when it is done (Ctrl/Cmd+Enter or leaving the editor), as the engine checks it again.

import { autocompletion, closeBrackets, closeBracketsKeymap, completionKeymap, type Completion, type CompletionContext } from "@codemirror/autocomplete";
import { defaultKeymap, history, historyKeymap, indentWithTab } from "@codemirror/commands";
import { python } from "@codemirror/lang-python";
import { bracketMatching, HighlightStyle, indentUnit, syntaxHighlighting } from "@codemirror/language";
import { Compartment, EditorState } from "@codemirror/state";
import { EditorView, keymap, lineNumbers, placeholder as hint, tooltips } from "@codemirror/view";
import { tags as t } from "@lezer/highlight";
import { Box, Button, Code, Group, Popover, ScrollArea, Text, TextInput, UnstyledButton, useComputedColorScheme } from "@mantine/core";
import { IconBraces, IconSearch } from "@tabler/icons-react";
import { useEffect, useMemo, useRef, useState } from "react";
import { Info, InfoLine } from "./Info";
import { completions, GRID, inputNames, LIBRARIES, starter, type Name } from "../code";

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
function Available({ inputs, onPick }: { inputs: Input[]; onPick: (n: Name) => void }) {
  const [q, setQ] = useState("");
  const groups = [{ title: "Inputs", names: inputNames(inputs) }, { title: "Grid", names: GRID }, ...LIBRARIES];
  const words = q.trim().toLowerCase();
  const shown = groups
    .map((g) => ({ ...g, names: g.names.filter((n) => !words || `${n.label} ${n.info}`.toLowerCase().includes(words)) }))
    .filter((g) => g.names.length);
  return (
    <Box w={330}>
      <TextInput size="xs" placeholder="Search: mean, filter, mask…" leftSection={<IconSearch size={13} />} value={q} onChange={(e) => setQ(e.currentTarget.value)} mb={6} data-autofocus />
      <ScrollArea.Autosize mah={340} type="auto">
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

export function CodeEditor({ value, commit, inputs, label, error }: { value: string; commit: (text: string) => void; inputs: Input[]; label: React.ReactNode; error?: boolean }) {
  const host = useRef<HTMLDivElement>(null);
  const view = useRef<EditorView>();
  const sent = useRef(value);
  const send = useRef(commit);
  send.current = commit;
  const dark = useComputedColorScheme("light") === "dark";
  const look = useMemo(() => new Compartment(), []);
  const words = useMemo(() => new Compartment(), []);
  const [open, setOpen] = useState(false);
  const key = inputs.map((i) => `${i.id}:${i.shape}`).join(",");

  const done = () => {
    const text = view.current?.state.doc.toString() ?? "";
    if (text !== sent.current) {
      sent.current = text;
      send.current(text);
    }
  };

  useEffect(() => {
    const v = new EditorView({
      parent: host.current!,
      state: EditorState.create({
        doc: value,
        extensions: [
          lineNumbers(),
          EditorView.lineWrapping,
          history(),
          bracketMatching(),
          closeBrackets(),
          indentUnit.of("    "),
          EditorState.tabSize.of(4),
          python(),
          syntaxHighlighting(colours),
          // Completions float over the page, not clipped by the side panel.
          tooltips({ parent: document.body }),
          words.of(autocompletion({ override: [complete(completions(inputs))], icons: false })),
          look.of(theme(dark)),
          hint(starter(inputs)),
          keymap.of([{ key: "Mod-Enter", run: () => (done(), true) }, ...closeBracketsKeymap, ...completionKeymap, ...historyKeymap, indentWithTab, ...defaultKeymap]),
          EditorView.domEventHandlers({ blur: () => done() }),
        ],
      }),
    });
    view.current = v;
    return () => v.destroy();
    // The editor is made once; what changes later is reconfigured below.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  useEffect(() => view.current?.dispatch({ effects: look.reconfigure(theme(dark)) }), [dark, look]);
  useEffect(() => {
    view.current?.dispatch({ effects: words.reconfigure(autocompletion({ override: [complete(completions(inputs))], icons: false })) });
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [key, words]);
  // The graph's code shows again when it changes from elsewhere (undo, another load).
  useEffect(() => {
    const v = view.current;
    if (!v || value === v.state.doc.toString()) return;
    sent.current = value;
    v.dispatch({ changes: { from: 0, to: v.state.doc.length, insert: value } });
  }, [value]);

  const insert = (n: Name) => {
    const v = view.current;
    if (!v) return;
    const text = n.insert ?? n.label;
    const { from, to } = v.state.selection.main;
    v.dispatch({ changes: { from, to, insert: text }, selection: { anchor: from + text.length } });
    setOpen(false);
    v.focus();
  };

  return (
    <Box>
      <Group justify="space-between" mb={4} wrap="nowrap">
        <Text size="sm" fw={500} component="div">
          {label}
        </Text>
        <Group gap={2} wrap="nowrap">
          <Info label="How to write it">
            <InfoLine>Each input is named by the id of the node it comes from; a shape has <Code>.mask</Code> and <Code>.geojson</Code>. <Code>np</Code>, <Code>ndimage</Code> and <Code>math</Code> are ready, with no import.</InfoLine>
            <InfoLine>Return the result. Ctrl+Space completes a name, Ctrl+Enter applies the code.</InfoLine>
          </Info>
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
        </Group>
      </Group>
      <div ref={host} className={`code-editor${error ? " bad" : ""}`} />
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
