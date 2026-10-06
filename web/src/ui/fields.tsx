// Text boxes that send their value when it is done (Enter or leaving the box), as the engine is
// asked again on every change; the value the graph holds shows again when it changes.

import { Textarea, TextInput, type TextareaProps, type TextInputProps } from "@mantine/core";
import { useEffect, useState } from "react";

function useDraft(value: string, commit: (text: string) => void) {
  const [draft, setDraft] = useState(value);
  useEffect(() => setDraft(value), [value]);
  const done = () => {
    if (draft !== value) commit(draft);
  };
  return { draft, setDraft, done };
}

type Commit = { value: string; commit: (text: string) => void };

export function CommitInput({ value, commit, ...props }: Commit & Omit<TextInputProps, "value" | "onChange">) {
  const { draft, setDraft, done } = useDraft(value, commit);
  return (
    <TextInput
      spellCheck={false}
      {...props}
      value={draft}
      onChange={(e) => setDraft(e.currentTarget.value)}
      onBlur={done}
      onKeyDown={(e) => {
        if (e.key === "Enter") done();
        if (e.key === "Escape") setDraft(value);
      }}
    />
  );
}

export function CommitArea({ value, commit, ...props }: Commit & Omit<TextareaProps, "value" | "onChange">) {
  const { draft, setDraft, done } = useDraft(value, commit);
  return (
    <Textarea
      spellCheck={false}
      autosize
      minRows={3}
      maxRows={10}
      {...props}
      value={draft}
      onChange={(e) => setDraft(e.currentTarget.value)}
      onBlur={done}
      styles={{ input: { fontFamily: "var(--mantine-font-family-monospace)", fontSize: 12 } }}
    />
  );
}

/** A box for a node's code: Tab indents by four spaces instead of leaving the box, and
 * Ctrl/Cmd+Enter sends it. */
export function CodeArea({ value, commit, ...props }: Commit & Omit<TextareaProps, "value" | "onChange">) {
  const { draft, setDraft, done } = useDraft(value, commit);
  return (
    <Textarea
      spellCheck={false}
      autosize
      minRows={8}
      maxRows={30}
      {...props}
      value={draft}
      onChange={(e) => setDraft(e.currentTarget.value)}
      onBlur={done}
      onKeyDown={(e) => {
        if (e.key === "Enter" && (e.metaKey || e.ctrlKey)) return done();
        if (e.key !== "Tab" || e.shiftKey) return;
        e.preventDefault();
        const box = e.currentTarget;
        const [start, end] = [box.selectionStart, box.selectionEnd];
        setDraft(`${draft.slice(0, start)}    ${draft.slice(end)}`);
        requestAnimationFrame(() => box.setSelectionRange(start + 4, start + 4));
      }}
      styles={{ input: { fontFamily: "var(--mantine-font-family-monospace)", fontSize: 12, tabSize: 4 } }}
    />
  );
}
