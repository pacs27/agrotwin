// Text into HTML for the cards drawn as strings (the canvas tips, the probe): escaped, with the
// engine's `code` spans kept as code. React components use `ui/Prose.tsx` instead.

export function esc(text: string): string {
  return text.replace(/[&<>"']/g, (c) => `&#${c.charCodeAt(0)};`);
}

/** `code` spans for text written with backticks, as the engine writes its messages. */
export function prose(text: string): string {
  return esc(text).replace(/`([^`]+)`/g, "<code>$1</code>");
}
