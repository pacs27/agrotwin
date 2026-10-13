# The flows hub

Twins and flows kept in the cloud, private or public, that people find, rate and comment on, from
the editor's **Flows** button. It is a Supabase project (Postgres, auth and the REST API) that runs
in Docker; nothing in agrotwin needs it, and twins always run locally (invariant 11).

- **Explore**, a screen of its own laid out like a model hub: everyone's public flows as a list
  (author / name, topic, when it changed, stars, comments), searched as one types (every word of
  the name, card, tags or author), narrowed by topic or tag, sorted by stars, date or name, beside
  the latest comments; under them the examples that come with agrotwin. A flow opens to its page,
  with three tabs: its **card** (a document in Markdown its owner writes in place, with a toolbar;
  laid out as text, never as HTML), its **steps** (the `.twin.yaml`) and its **community**
  (comments); beside the card its stars and, for the owner, its tags and who sees it. **Open in the
  editor** writes a copy into the folder of twins (under a name no twin there has) and opens it.
- **History**, a fourth tab of a flow's page: every text it was saved with (v1, v2...), who saved
  it and when, each against the one before, line by line. Its owner goes back to an old one, which
  is saved again as the newest (in the cloud and in the folder): nothing is ever lost.
- **My twins**: the twins of the folder beside one's flows in the cloud, matched by name, each
  *only on this computer*, *only in the cloud*, *in sync* or *changed*: **Upload**, **Get**, or
  **Sync all** for the first two. New flows go up private; the lock makes one public.
- **Signing in is optional**, with Google: without it the public flows are read and opened; with
  it one keeps one's own, rates (1 to 5, not one's own) and comments.

A flow from the cloud is only text: opening it runs nothing, and the engine reads it like any
`.twin.yaml` (`docs/SHARING.md`). Who may see or change what is said by the database (row level
security in `supabase/migrations/`), tested in `supabase/tests/`: anyone reads public
flows with their comments and ratings; only the owner reads, changes or deletes a private one; a
comment or rating goes only on a flow one can see.

Versions are kept by the database, not by the editor (`flow_versions`): every change of a flow's
text is the next version, saving the same text again is none, and nobody writes or rewrites one by
hand. `save_flow(flow, yaml, message, base)` saves only over the version one started from, else it
fails with `AT409` and writes nothing (two computers saving the same flow); `restore_flow(flow, n)`
saves version `n`'s text again. A version is the twin's text, a few kB compressed, so a long
history costs little; results never go to the cloud.

A flow that runs plugins in WebAssembly (its `modules:`, `plugins/README.md`) takes them along:
uploading it puts each module not there yet in `modules`, which the database keys by the SHA-256 it
works out from the bytes itself. A module is never changed or deleted, anyone reads one by its hash
(so the module of a private flow is read by whoever knows its hash, never found by browsing), and
the editor checks the bytes against the hash again before it installs one.

## On or off

The installed app talks to the project's hosted hub out of the box: sign in with Google and share
flows, nothing to set up. The wheel carries the hub's address and publishable key as
`agrotwin/hub.env`, copied from `cloud/hub.remote` when it is built (`bindings/python/wheel.py`;
the release workflow writes that file from the repository variables `AGROTWIN_CLOUD_URL` and
`AGROTWIN_CLOUD_KEY`). One command turns it off or on again, for the editor and the app alike
(`~/agrotwin/cloud.yaml`, read on each page load):

```
agrotwin cloud disable   # just cloud disable, in a checkout
agrotwin cloud enable    # just cloud enable
agrotwin cloud           # which hub, or off
```

Off wins over everything; on, `AGROTWIN_CLOUD_URL` and `AGROTWIN_CLOUD_KEY` (the public anon key,
never the service key) name another hub than the built-in one, and **Flows** says how to turn it
on when there is none.

## Run it locally

Needs Docker and the Supabase CLI (`brew install supabase/tap/supabase`).

```
just cloud local  # starts it (ports 54421-54429), writes cloud/hub.local
just editor       # the editor, with the hub (reads cloud/hub.local)
just cloud-test   # the database's tests
just cloud-stop   # stops it; the data stays for the next start
```
 Studio (the database's own UI) is at http://127.0.0.1:54423.

## Sign in with Google

1. In Google Cloud Console, *APIs & Services ▸ Credentials ▸ Create credentials ▸ OAuth client ID*,
   type *Web application*, with the authorized redirect URI
   `http://127.0.0.1:54421/auth/v1/callback` (the hub's address + `/auth/v1/callback`).
2. Put its id and secret in `cloud/supabase/.env` (not in git):

   ```
   SUPABASE_AUTH_EXTERNAL_GOOGLE_CLIENT_ID=<client id>.apps.googleusercontent.com
   SUPABASE_AUTH_EXTERNAL_GOOGLE_SECRET=<client secret>
   ```

3. `just cloud-stop && just cloud local`. Google sends people back to the editor (`site_url` and
   `additional_redirect_urls` in `supabase/config.toml`: http://127.0.0.1:8765 and the Vite dev
   server).

## On a server

The same project goes to a hosted Supabase (`supabase link`, `supabase db push`, or the
migrations run in order in its SQL editor), or to a self-hosted one: then `AGROTWIN_CLOUD_URL` is
its address, the Google redirect URI is that address + `/auth/v1/callback`, and `site_url` is where
the editor is served. On a hosted project:

1. *Authentication ▸ URL Configuration*: site URL `http://127.0.0.1:8765`, redirect URLs
   `http://127.0.0.1:*/**` and `http://localhost:*/**` (the editor runs on the user's computer).
2. *Authentication ▸ Sign In / Providers ▸ Google*: on, with the Google client's id and secret;
   the Google client's redirect URI is `https://<project>.supabase.co/auth/v1/callback`.
3. `just cloud-remote https://<project>.supabase.co <publishable key>` writes `cloud/hub.remote`
   (not in git), which `just editor` reads before `cloud/hub.local`; `rm cloud/hub.remote` goes
   back to the local hub.

While the Google client's consent screen is in testing, only its test users can sign in
(*Google Auth Platform ▸ Audience*); publishing it opens sign in to any Google account.
