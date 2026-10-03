// Text into HTML: escaped, the engine's `code` spans kept as code, and its errors with their fix.

import type { EngineError } from "./api";

export function esc(text: string): string {
  return text.replace(/[&<>"']/g, (c) => `&#${c.charCodeAt(0)};`);
}

/** `code` spans for text written with backticks, as the engine writes its messages. */
export function prose(text: string): string {
  return esc(text).replace(/`([^`]+)`/g, "<code>$1</code>");
}

export function errorHtml(error: EngineError): string {
  const fix = error.fix.map((f) => `<li>${prose(f)}</li>`).join("");
  const where = error.where ? ` <span class="where">at ${esc(error.where)}</span>` : "";
  return `<div class="error"><div><b>${esc(error.code)}</b>${where}</div><p>${prose(error.detail)}</p>
    <div class="fix">Fix</div><ul>${fix}</ul></div>`;
}
