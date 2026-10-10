-- A flow's history: every text it was saved with, numbered 1, 2, 3... per flow, each with who
-- saved it, when, an optional message and the version it came from. A version is never changed
-- or taken away (only with its flow): going back to an old one saves its text again as a new one.
--
-- Versions are made by the database, not by the editor: any change of a flow's text (an insert,
-- an `update ... set yaml`, `save_flow`) adds one, and saving the same text again adds none. The
-- engine writes a twin in one way only (one language), so two versions differ only where the twin
-- does. Each is a few kB (Postgres compresses the text), so a long history costs little.

-- The flows there are now are their version 1 (the triggers below number the rest).
alter table public.flows add column version int not null default 1;

create table public.flow_versions (
  flow_id uuid not null references public.flows (id) on delete cascade,
  n int not null check (n >= 1),
  parent int check (parent is null or parent < n),
  yaml text not null,
  sha256 text not null,
  message text not null default '' check (char_length(message) <= 500),
  author uuid references public.profiles (id) on delete set null,
  created_at timestamptz not null default now(),
  primary key (flow_id, n)
);

-- The flow's text changed: the next number, saved by the database (after the row is written).
create function public.flow_bump() returns trigger
language plpgsql set search_path = '' as $$
begin
  if tg_op = 'INSERT' then
    new.version := 1;
  elsif new.yaml is distinct from old.yaml then
    new.version := old.version + 1;
  else
    new.version := old.version;
  end if;
  return new;
end $$;

create trigger flow_bump before insert or update on public.flows
  for each row execute function public.flow_bump();

-- Writes the version the flow now is. Runs as the database (people never insert versions
-- themselves); the message is the one `save_flow` left for this transaction, if any.
create function public.flow_keep() returns trigger
language plpgsql security definer set search_path = '' as $$
begin
  if tg_op = 'INSERT' or new.version <> old.version then
    insert into public.flow_versions (flow_id, n, parent, yaml, sha256, message, author)
    values (
      new.id, new.version, case when tg_op = 'UPDATE' then old.version end, new.yaml, new.sha256,
      left(coalesce(nullif(current_setting('agrotwin.message', true), ''), ''), 500),
      coalesce(auth.uid(), new.owner)
    );
    perform set_config('agrotwin.message', '', true);
  end if;
  return null;
end $$;

create trigger flow_keep after insert or update on public.flows
  for each row execute function public.flow_keep();

-- The flows there are now start their history with what they are.
insert into public.flow_versions (flow_id, n, yaml, sha256, author, created_at)
select id, 1, yaml, sha256, owner, updated_at from public.flows;

alter table public.flow_versions enable row level security;
revoke all on public.flow_versions from anon, authenticated;
grant select on public.flow_versions to anon, authenticated;

-- The versions of a flow one can see (the subquery reads flows under their own policy).
create policy "versions of flows one sees" on public.flow_versions for select
  using (exists (select 1 from public.flows f where f.id = flow_id));

-- --- Saving and going back ---------------------------------------------------------------

-- Saves one's flow's new text with a message, if it is still the version one started from
-- (`base`; null saves over whatever is there). When someone saved since (another computer, another
-- tab), nothing is written and it fails with code AT409, naming the version there is now: the
-- editor then shows both and lets one choose. Returns the version the flow is now (the same when
-- the text did not change).
create function public.save_flow(flow uuid, yaml text, message text default '', base int default null)
returns int language plpgsql security invoker set search_path = '' as $$
declare
  now_at int;
begin
  select f.version into now_at from public.flows f where f.id = flow for update;
  if now_at is null then
    raise exception 'no flow % of yours', flow using errcode = '42501';
  end if;
  if base is not null and base <> now_at then
    raise exception 'this flow was saved again since version % (it is at version % now)', base, now_at
      using errcode = 'AT409', detail = now_at::text;
  end if;
  perform set_config('agrotwin.message', coalesce(message, ''), true);
  update public.flows f set yaml = save_flow.yaml where f.id = flow returning f.version into now_at;
  perform set_config('agrotwin.message', '', true);
  if now_at is null then
    raise exception 'no flow % of yours', flow using errcode = '42501';
  end if;
  return now_at;
end $$;

-- Goes back to version `n`: its text is saved again, as a new version that says so.
create function public.restore_flow(flow uuid, n int)
returns int language plpgsql security invoker set search_path = '' as $$
declare
  old_text text;
begin
  select v.yaml into old_text from public.flow_versions v where v.flow_id = flow and v.n = restore_flow.n;
  if old_text is null then
    raise exception 'flow % has no version %', flow, n using errcode = 'P0002';
  end if;
  return public.save_flow(flow, old_text, format('Back to version %s', n));
end $$;

grant execute on function public.save_flow(uuid, text, text, int), public.restore_flow(uuid, int) to authenticated;
revoke execute on function public.save_flow(uuid, text, text, int), public.restore_flow(uuid, int) from anon, public;

-- --- The card says which version it is ----------------------------------------------------

create or replace view public.flow_cards with (security_invoker = true) as
select
  f.id, f.owner, f.name, f.about, f.tags, f.visibility, f.sha256, f.created_at, f.updated_at,
  p.name as owner_name, p.avatar_url as owner_avatar,
  coalesce(r.stars, 0)::real as stars,
  coalesce(r.ratings, 0)::int as ratings,
  coalesce(c.comments, 0)::int as comments,
  mine.stars as my_stars,
  f.version
from public.flows f
join public.profiles p on p.id = f.owner
left join lateral (
  select avg(stars)::real as stars, count(*) as ratings from public.flow_ratings where flow_id = f.id
) r on true
left join lateral (
  select count(*) as comments from public.flow_comments where flow_id = f.id
) c on true
left join public.flow_ratings mine on mine.flow_id = f.id and mine.rater = (select auth.uid());
