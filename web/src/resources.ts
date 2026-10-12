// What a run may use of this computer: memory as the dialog shows and sends it.

const GB = 2 ** 30;

/** Whole gigabytes of `bytes`, at least 1. */
export function gigabytes(bytes: number): number {
  return Math.max(1, Math.round(bytes / GB));
}

/** `bytes` as people read it: `9 GB`, or `512 MB` under a gigabyte. */
export function memoryLabel(bytes: number): string {
  return bytes >= GB ? `${Math.round((bytes / GB) * 10) / 10} GB` : `${Math.round(bytes / 2 ** 20)} MB`;
}

/** What the engine reads for `gb` gigabytes. */
export function memoryWord(gb: number): string {
  return `${gb}GB`;
}
