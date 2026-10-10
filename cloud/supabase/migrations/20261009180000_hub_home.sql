-- The hub's front page: the tags flows are found by (the categories), how big the hub is, and
-- what was said lately. All run as the one asking, so they count only what they may see.

-- The tags of the flows one sees, the most used first.
create function public.flow_tags(lim int default 24)
returns table (tag text, flows int)
language sql stable security invoker set search_path = '' as $$
  select lower(t) as tag, count(*)::int as flows
  from public.flows f, unnest(f.tags) t
  where f.visibility = 'public'
  group by lower(t)
  order by count(*) desc, lower(t)
  limit least(greatest(lim, 1), 100);
$$;

-- How many public flows, people who shared one, and comments on them.
create function public.hub_stats()
returns table (flows int, people int, comments int)
language sql stable security invoker set search_path = '' as $$
  select
    (select count(*)::int from public.flows where visibility = 'public'),
    (select count(distinct owner)::int from public.flows where visibility = 'public'),
    (select count(*)::int from public.flow_comments c
       join public.flows f on f.id = c.flow_id where f.visibility = 'public');
$$;

grant execute on function public.flow_tags(int), public.hub_stats() to anon, authenticated;
