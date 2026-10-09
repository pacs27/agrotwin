// Sending a twin to someone: as a file through the system's share sheet, or as a chat message
// (WhatsApp) that carries the twin's YAML between fences, which Open ▸ From the clipboard reads back.
// A shared twin is only data: opening it runs nothing, and the engine checks it like any other.

/** Above this many characters a message is too long for a chat link: the file goes instead. */
export const MAX_MESSAGE = 3500;

const FENCE = "```";

/** The file name a twin is sent as. */
export function shareName(file: string | undefined): string {
  const base = (file ?? "field").split("/").pop()!.replace(/\.twin\.ya?ml$|\.ya?ml$/, "") || "field";
  return `${base}.twin.yaml`;
}

/** The chat message: one line saying what it is and how to open it, then the twin between fences. */
export function shareMessage(name: string, yaml: string): string {
  return `agrotwin twin “${name}”. Copy this message and open it in agrotwin with Open ▸ From the clipboard, or save the text as ${name}.\n\n${FENCE}\n${yaml.trimEnd()}\n${FENCE}`;
}

/** The twin in a message or a clipboard: what is between the first fences, or the whole text. */
export function twinFromText(text: string): string {
  const start = text.indexOf(FENCE);
  if (start < 0) return text.trim();
  const body = text.slice(text.indexOf("\n", start) + 1);
  const end = body.indexOf(FENCE);
  return (end < 0 ? body : body.slice(0, end)).trim();
}

/** Whether a clipboard holds a twin (Share ▸ Copy as text, a chat message), not other text. */
export function isTwinText(text: string): boolean {
  return /^ir:\s*agrotwin\//m.test(twinFromText(text));
}

/** The link that opens WhatsApp (the app, or WhatsApp Web) with `text` written, to pick who gets it. */
export function whatsappLink(text: string): string {
  return `https://wa.me/?text=${encodeURIComponent(text)}`;
}
