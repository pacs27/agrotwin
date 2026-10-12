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

/** Plain prose (a node's note): sent when the box is left or on ⌘/Ctrl+Enter; Escape takes it back. */
export function CommitProse({ value, commit, ...props }: Commit & Omit<TextareaProps, "value" | "onChange">) {
  const { draft, setDraft, done } = useDraft(value, commit);
  return (
    <Textarea
      autosize
      minRows={1}
      maxRows={8}
      {...props}
      value={draft}
      onChange={(e) => setDraft(e.currentTarget.value)}
      onBlur={done}
      onKeyDown={(e) => {
        if (e.key === "Enter" && (e.metaKey || e.ctrlKey)) done();
        if (e.key === "Escape") setDraft(value);
      }}
    />
  );
}
