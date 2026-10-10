// What changed between two texts of a twin, line by line: the lines both keep, the ones taken out
// and the ones put in, as the history of a flow shows them. The engine writes a twin in one way
// only, so the lines that differ are the ones whose meaning does.

export type Line =
  | { kind: "same"; text: string; a: number; b: number }
  | { kind: "del"; text: string; a: number }
  | { kind: "add"; text: string; b: number }
  /** `lines` unchanged lines left out between the changes. */
  | { kind: "skip"; lines: number };

/** The lines of `before` and `after` (numbered from 1 in each), taken out or put in where they
 * differ: the longest run of lines both share is kept. */
export function diffLines(before: string, after: string): Line[] {
  const a = before.split("\n");
  const b = after.split("\n");
  // The lines both start and end with are kept as they are; the table is only for the middle.
  let start = 0;
  while (start < a.length && start < b.length && a[start] === b[start]) start++;
  let end = 0;
  while (end < a.length - start && end < b.length - start && a[a.length - 1 - end] === b[b.length - 1 - end]) end++;
  const x = a.slice(start, a.length - end);
  const y = b.slice(start, b.length - end);

  // keep[i][j]: how many lines x[i..] and y[j..] share at most.
  const keep = Array.from({ length: x.length + 1 }, () => new Uint32Array(y.length + 1));
  for (let i = x.length - 1; i >= 0; i--)
    for (let j = y.length - 1; j >= 0; j--)
      keep[i][j] = x[i] === y[j] ? keep[i + 1][j + 1] + 1 : Math.max(keep[i + 1][j], keep[i][j + 1]);

  const out: Line[] = [];
  for (let k = 0; k < start; k++) out.push({ kind: "same", text: a[k], a: k + 1, b: k + 1 });
  let i = 0;
  let j = 0;
  while (i < x.length || j < y.length) {
    if (i < x.length && j < y.length && x[i] === y[j]) {
      out.push({ kind: "same", text: x[i], a: start + i + 1, b: start + j + 1 });
      i++;
      j++;
    } else if (i < x.length && (j === y.length || keep[i + 1][j] >= keep[i][j + 1])) {
      out.push({ kind: "del", text: x[i], a: start + i + 1 });
      i++;
    } else {
      out.push({ kind: "add", text: y[j], b: start + j + 1 });
      j++;
    }
  }
  for (let k = 0; k < end; k++)
    out.push({ kind: "same", text: a[a.length - end + k], a: a.length - end + k + 1, b: b.length - end + k + 1 });
  return out;
}

/** The changes with `context` unchanged lines around each; longer unchanged runs become a `skip`. */
export function around(lines: Line[], context = 3): Line[] {
  const near = lines.map(() => false);
  lines.forEach((l, k) => {
    if (l.kind === "same") return;
    for (let d = Math.max(0, k - context); d <= Math.min(lines.length - 1, k + context); d++) near[d] = true;
  });
  const out: Line[] = [];
  let skipped = 0;
  lines.forEach((l, k) => {
    if (near[k]) {
      if (skipped) out.push({ kind: "skip", lines: skipped });
      skipped = 0;
      out.push(l);
    } else skipped++;
  });
  if (skipped) out.push({ kind: "skip", lines: skipped });
  return out;
}

/** How many lines were put in and taken out. */
export function counts(lines: Line[]): { added: number; removed: number } {
  let added = 0;
  let removed = 0;
  for (const l of lines) {
    if (l.kind === "add") added++;
    else if (l.kind === "del") removed++;
  }
  return { added, removed };
}
