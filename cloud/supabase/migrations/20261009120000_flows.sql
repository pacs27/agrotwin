-- The flows hub: twins and flows people keep in the cloud, private or public, that others find,
-- comment on and rate. A flow here is only text (the `.twin.yaml` the engine writes): opening one
-- runs nothing, and the editor's engine checks it like any file (docs/SHARING.md).
--
-- Who sees what is said by row level security, not by the editor: anyone (signed in or not) reads
-- the public flows, their comments and ratings; only the owner reads and changes a private one.

-- People: a row per account, made when they first sign in with Google.
create table public.profiles (
  id uuid primary key references auth.users (id) on delete cascade,
  name text not null default '' check (char_length(name) <= 120),
  avatar_url text check (avatar_url is null or avatar_url ~ '^https://'),
  created_at timestamptz not null default now()
);

create function public.new_profile() returns trigger
language plpgsql security definer set search_path = '' as $$
begin
  insert into public.profiles (id, name, avatar_url)
  values (
    new.id,
    left(coalesce(new.raw_user_meta_data ->> 'full_name', new.raw_user_meta_data ->> 'name',
                  split_part(new.email, '@', 1), ''), 120),
    case when coalesce(new.raw_user_meta_data ->> 'avatar_url', new.raw_user_meta_data ->> 'picture') ~ '^https://'
         then coalesce(new.raw_user_meta_data ->> 'avatar_url', new.raw_user_meta_data ->> 'picture') end
  );
  return new;
end $$;

create trigger new_profile after insert on auth.users
  for each row execute function public.new_profile();

create type public.visibility as enum ('private', 'public');

-- A flow: its name is the file's name without `.twin.yaml`, one per owner, so a twin of the
-- folder and its copy in the cloud are found by name.
create table public.flows (
  id uuid primary key default gen_random_uuid(),
  owner uuid not null default auth.uid() references public.profiles (id) on delete cascade,
  name text not null check (char_length(name) between 1 and 120 and name !~ '[/\\]'),
  about text not null default '' check (char_length(about) <= 2000),
  tags text[] not null default '{}' check (cardinality(tags) <= 12),
  visibility public.visibility not null default 'private',
  yaml text not null check (octet_length(yaml) between 1 and 1048576),
  sha256 text not null default '',
  search text not null default '',
  created_at timestamptz not null default now(),
  updated_at timestamptz not null default now(),
  unique (owner, name)
);

create index flows_public on public.flows (updated_at desc) where visibility = 'public';

-- What the database works out itself: the text's hash (to tell a changed copy), the words it is
-- searched by, and when it changed. The owner and the creation time never change.
create function public.flow_stamp() returns trigger
language plpgsql set search_path = '' as $$
begin
  new.sha256 := encode(sha256(convert_to(new.yaml, 'UTF8')), 'hex');
  new.search := lower(new.name || ' ' || new.about || ' ' || array_to_string(new.tags, ' '));
  if tg_op = 'UPDATE' then
    new.owner := old.owner;
    new.created_at := old.created_at;
    if new.yaml is distinct from old.yaml or new.about is distinct from old.about
       or new.name is distinct from old.name or new.tags is distinct from old.tags then
      new.updated_at := now();
    else
      new.updated_at := old.updated_at;
    end if;
  else
    new.created_at := now();
    new.updated_at := now();
  end if;
  return new;
end $$;

create trigger flow_stamp before insert or update on public.flows
  for each row execute function public.flow_stamp();

create table public.flow_comments (
  id bigint generated always as identity primary key,
  flow_id uuid not null references public.flows (id) on delete cascade,
  author uuid not null default auth.uid() references public.profiles (id) on delete cascade,
  body text not null check (char_length(btrim(body)) between 1 and 2000),
  created_at timestamptz not null default now()
);

create index flow_comments_flow on public.flow_comments (flow_id, created_at);

-- One rating per person and flow, 1 to 5 stars; nobody rates their own.
create table public.flow_ratings (
  flow_id uuid not null references public.flows (id) on delete cascade,
  rater uuid not null default auth.uid() references public.profiles (id) on delete cascade,
  stars smallint not null check (stars between 1 and 5),
  updated_at timestamptz not null default now(),
  primary key (flow_id, rater)
);

-- --- Who may do what ---------------------------------------------------------------------

alter table public.profiles enable row level security;
alter table public.flows enable row level security;
alter table public.flow_comments enable row level security;
alter table public.flow_ratings enable row level security;

revoke all on public.profiles, public.flows, public.flow_comments, public.flow_ratings from anon, authenticated;
grant select on public.profiles, public.flows, public.flow_comments, public.flow_ratings to anon, authenticated;
grant update (name) on public.profiles to authenticated;
grant insert (name, about, tags, visibility, yaml), update (name, about, tags, visibility, yaml), delete
  on public.flows to authenticated;
grant insert (flow_id, body), delete on public.flow_comments to authenticated;
grant insert (flow_id, stars), update (stars), delete on public.flow_ratings to authenticated;

create policy "profiles are public" on public.profiles for select using (true);
create policy "one's own profile" on public.profiles for update to authenticated
  using (id = (select auth.uid())) with check (id = (select auth.uid()));

create policy "public flows and one's own" on public.flows for select
  using (visibility = 'public' or owner = (select auth.uid()));
create policy "one adds one's own" on public.flows for insert to authenticated
  with check (owner = (select auth.uid()));
create policy "one changes one's own" on public.flows for update to authenticated
  using (owner = (select auth.uid())) with check (owner = (select auth.uid()));
create policy "one deletes one's own" on public.flows for delete to authenticated
  using (owner = (select auth.uid()));

-- Comments and ratings of a flow one can see (the subquery reads flows under their own policy).
create policy "comments of flows one sees" on public.flow_comments for select
  using (exists (select 1 from public.flows f where f.id = flow_id));
create policy "one comments on flows one sees" on public.flow_comments for insert to authenticated
  with check (author = (select auth.uid()) and exists (select 1 from public.flows f where f.id = flow_id));
create policy "one's comments, or any on one's flow" on public.flow_comments for delete to authenticated
  using (author = (select auth.uid())
         or exists (select 1 from public.flows f where f.id = flow_id and f.owner = (select auth.uid())));

create policy "ratings of flows one sees" on public.flow_ratings for select
  using (exists (select 1 from public.flows f where f.id = flow_id));
create policy "one rates others' flows one sees" on public.flow_ratings for insert to authenticated
  with check (rater = (select auth.uid())
              and exists (select 1 from public.flows f where f.id = flow_id and f.owner <> (select auth.uid())));
create policy "one changes one's rating" on public.flow_ratings for update to authenticated
  using (rater = (select auth.uid())) with check (rater = (select auth.uid()));
create policy "one takes back one's rating" on public.flow_ratings for delete to authenticated
  using (rater = (select auth.uid()));

create function public.rating_stamp() returns trigger
language plpgsql set search_path = '' as $$
begin
  new.rater := coalesce(old.rater, new.rater);
  new.updated_at := now();
  return new;
end $$;

create trigger rating_stamp before insert or update on public.flow_ratings
  for each row execute function public.rating_stamp();

-- Rates a flow 1 to 5 stars, or takes one's rating back with 0 (as the one asking, so the
-- policies above still say whether they may).
create function public.rate_flow(flow uuid, stars int)
returns void language plpgsql security invoker set search_path = '' as $$
begin
  if stars = 0 then
    delete from public.flow_ratings r where r.flow_id = flow and r.rater = (select auth.uid());
  else
    insert into public.flow_ratings (flow_id, stars) values (flow, stars)
    on conflict (flow_id, rater) do update set stars = excluded.stars;
  end if;
end $$;

grant execute on function public.rate_flow(uuid, int) to authenticated;
revoke execute on function public.rate_flow(uuid, int) from anon, public;

-- --- Finding flows -----------------------------------------------------------------------

-- A flow as a card: who made it, its stars and comments, and one's own rating; not its text.
-- Run as the one asking (security_invoker), so it shows only the flows they may see.
create view public.flow_cards with (security_invoker = true) as
select
  f.id, f.owner, f.name, f.about, f.tags, f.visibility, f.sha256, f.created_at, f.updated_at,
  p.name as owner_name, p.avatar_url as owner_avatar,
  coalesce(r.stars, 0)::real as stars,
  coalesce(r.ratings, 0)::int as ratings,
  coalesce(c.comments, 0)::int as comments,
  mine.stars as my_stars
from public.flows f
join public.profiles p on p.id = f.owner
left join lateral (
  select avg(stars)::real as stars, count(*) as ratings from public.flow_ratings where flow_id = f.id
) r on true
left join lateral (
  select count(*) as comments from public.flow_comments where flow_id = f.id
) c on true
left join public.flow_ratings mine on mine.flow_id = f.id and mine.rater = (select auth.uid());

grant select on public.flow_cards to anon, authenticated;

-- The flows that match `q` (every word, in the name, about, tags or the author's name), of
-- `scope` `mine` or `all`, best rated first (`top`), newest first (`new`) or by name (`name`).
create function public.find_flows(q text default '', scope text default 'all', sort text default 'top',
                                  lim int default 60)
returns setof public.flow_cards
language sql stable security invoker set search_path = '' as $$
  select c.* from public.flow_cards c
  join public.flows f on f.id = c.id
  where (scope <> 'mine' or c.owner = (select auth.uid()))
    and (scope <> 'others' or c.owner is distinct from (select auth.uid()))
    and not exists (
      select 1 from regexp_split_to_table(lower(btrim(coalesce(q, ''))), '\s+') w
      where w <> '' and position(w in f.search || ' ' || lower(c.owner_name)) = 0
    )
  order by
    case when sort = 'top' then c.stars * c.ratings / (c.ratings + 2.0) end desc nulls last,
    case when sort = 'name' then lower(c.name) end asc,
    c.updated_at desc
  limit least(greatest(lim, 1), 200);
$$;

grant execute on function public.find_flows(text, text, text, int) to anon, authenticated;
