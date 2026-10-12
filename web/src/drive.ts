// Google Drive, read with the user's own Google account: one signs in to the flows hub with Google
// (cloud.ts), asking also to read Drive, and Google's answer brings a token that this page keeps
// for the hour it lasts. With it the page lists folders and downloads files straight from Google;
// the token never leaves the browser, and nothing of it goes into a twin.

import { connect } from "./cloud";

export const SCOPE = "https://www.googleapis.com/auth/drive.readonly";
const API = "https://www.googleapis.com/drive/v3/files";
const KEPT = "agrotwin-drive";
const AGAIN = "agrotwin-drive-open";
const FOLDER = "application/vnd.google-apps.folder";

export interface DriveFile {
  id: string;
  name: string;
  mimeType: string;
  size?: string;
  modifiedTime?: string;
}

export const isFolder = (f: DriveFile) => f.mimeType === FOLDER;
export const isRaster = (f: DriveFile) => /\.tiff?$/i.test(f.name) || f.mimeType === "image/tiff";

/** The folder a Drive link names (`.../folders/<id>`), if it is one. */
export function folderOf(link: string): string | undefined {
  return /drive\.google\.com\/drive\/(?:u\/\d+\/)?folders\/([\w-]+)/.exec(link)?.[1];
}

function kept(): string | undefined {
  try {
    const k = JSON.parse(localStorage.getItem(KEPT) ?? "null") as { token: string; until: number } | null;
    return k && k.until > Date.now() ? k.token : undefined;
  } catch {
    return undefined;
  }
}

/** The token to read Drive with, when there is one: Google's, from the latest sign in that asked for
 * Drive, kept for a little less than the hour it lasts. */
export async function token(): Promise<string | undefined> {
  const c = await connect();
  if (c) {
    const { data } = await c.auth.getSession();
    const fresh = data.session?.provider_token;
    if (fresh && fresh !== kept()) {
      try {
        localStorage.setItem(KEPT, JSON.stringify({ token: fresh, until: Date.now() + 50 * 60_000 }));
      } catch {
        // Without storage the token is still used now; it is asked for again next time.
      }
      return fresh;
    }
  }
  return kept();
}

/** Whether a sign in went to Google to connect Drive and the importer should open again. */
export function reopen(): boolean {
  try {
    const again = sessionStorage.getItem(AGAIN) !== null;
    sessionStorage.removeItem(AGAIN);
    return again;
  } catch {
    return false;
  }
}

/** Goes to Google to sign in asking to read Drive, and comes back to this page. Needs the flows hub
 * (`AGROTWIN_CLOUD_URL`), whose Google sign in is the one used. */
export async function connectDrive(): Promise<void> {
  const c = await connect();
  if (!c) throw new Error("connecting Google Drive uses the flows hub's Google sign in: start the editor with a hub (`just cloud`, then `just editor`)");
  try {
    sessionStorage.setItem(AGAIN, "1");
  } catch {
    // The importer is then opened by hand on return.
  }
  const { error } = await c.auth.signInWithOAuth({
    provider: "google",
    options: { redirectTo: location.href, scopes: SCOPE, queryParams: { prompt: "consent" } },
  });
  if (error) throw new Error(error.message);
}

export function forget(): void {
  try {
    localStorage.removeItem(KEPT);
  } catch {
    // Nothing kept.
  }
}

/** Raised when Google no longer takes the token: connect again. */
export class DriveExpired extends Error {}

async function get(url: string, auth: string): Promise<Response> {
  const r = await fetch(url, { headers: { Authorization: `Bearer ${auth}` } });
  if (r.status === 401) {
    forget();
    throw new DriveExpired("the Google Drive connection expired; connect again");
  }
  if (!r.ok) {
    const why = await r.json().catch(() => null);
    throw new Error(why?.error?.message ?? `Google Drive answered ${r.status}`);
  }
  return r;
}

const FIELDS = "nextPageToken,files(id,name,mimeType,size,modifiedTime)";

/** What a folder holds (`root`: My Drive; `shared`: shared with me), or what matches `search`
 * anywhere; folders first, then by name. */
export async function list(auth: string, folder: string, search = ""): Promise<DriveFile[]> {
  const words = search.trim().replace(/['\\]/g, "\\$&");
  const where = words
    ? `name contains '${words}'`
    : folder === "shared"
      ? "sharedWithMe"
      : `'${folder.replace(/'/g, "")}' in parents`;
  const out: DriveFile[] = [];
  let page: string | undefined;
  do {
    const q = new URLSearchParams({
      q: `${where} and trashed = false`,
      fields: FIELDS,
      pageSize: "200",
      orderBy: "folder,name",
      supportsAllDrives: "true",
      includeItemsFromAllDrives: "true",
      ...(page ? { pageToken: page } : {}),
    });
    const body = (await (await get(`${API}?${q}`, auth)).json()) as { files: DriveFile[]; nextPageToken?: string };
    out.push(...body.files);
    page = body.nextPageToken;
  } while (page && out.length < 2000);
  return out;
}

/** A folder's name and the folder it is in, to walk up from a link. */
export async function about(auth: string, id: string): Promise<DriveFile & { parents?: string[] }> {
  const q = new URLSearchParams({ fields: "id,name,mimeType,parents", supportsAllDrives: "true" });
  return (await get(`${API}/${encodeURIComponent(id)}?${q}`, auth)).json();
}

/** A file's bytes, as a `File` named as in Drive. */
export async function download(auth: string, f: DriveFile): Promise<File> {
  const q = new URLSearchParams({ alt: "media", supportsAllDrives: "true" });
  const blob = await (await get(`${API}/${encodeURIComponent(f.id)}?${q}`, auth)).blob();
  return new File([blob], f.name, { type: "image/tiff" });
}
