-- Who sees and changes what in the flows hub (`supabase test db`). The test's own people and
-- flows, in a transaction rolled back at the end: whatever else the hub holds is left alone and
-- does not change the answers.
begin;
create extension if not exists pgtap with schema extensions;
select plan(28);

insert into auth.users (id, email, raw_user_meta_data) values
  ('00000000-0000-0000-0000-00000000000a', 'ana@test.invalid', '{"full_name": "Ana Testa", "avatar_url": "https://example.org/a.png"}'),
  ('00000000-0000-0000-0000-00000000000b', 'bea@test.invalid', '{"name": "Bea Testa", "picture": "javascript:alert(1)"}');

select is((select name from public.profiles where id = '00000000-0000-0000-0000-00000000000a'), 'Ana Testa',
  'a profile is made at the first sign in, named as Google says');
select is((select avatar_url from public.profiles where id = '00000000-0000-0000-0000-00000000000b'), null,
  'only an https picture is kept');

insert into public.flows (id, owner, name, about, yaml) values
  ('00000000-0000-0000-0000-0000000000f1', '00000000-0000-0000-0000-00000000000a', 'secret plot', 'mine only',
   E'ir: agrotwin/1\nnodes: []\n');

-- Ana, signed in.
set local role authenticated;
select set_config('request.jwt.claims', '{"sub": "00000000-0000-0000-0000-00000000000a", "role": "authenticated"}', true);

insert into public.flows (name, about, tags, visibility, yaml) values
  ('ndvi zqx', 'NDVI of a zqx plot', '{zqx-satellite}', 'public', E'ir: agrotwin/1\nnodes: []\n');

select is((select count(*)::int from public.flows where owner = '00000000-0000-0000-0000-00000000000a'), 2,
  'the owner sees both her flows');
select is((select owner from public.flows where name = 'ndvi zqx'), '00000000-0000-0000-0000-00000000000a'::uuid,
  'a flow is owned by who adds it');
select is(length((select sha256 from public.flows where name = 'ndvi zqx')), 64, 'the text is hashed');
select throws_ok($$ insert into public.flows (name, yaml) values ('ndvi zqx', 'x') $$, '23505', null,
  'one flow per name and owner');
select throws_ok($$ insert into public.flows (name, yaml) values ('../up', 'x') $$, '23514', null,
  'a name is not a path');
select lives_ok($$ update public.flows set about = repeat('A card. ', 1500) where name = 'ndvi zqx' $$,
  'a card holds a page or two');
update public.flows set about = 'NDVI of a zqx plot' where name = 'ndvi zqx';
select throws_ok($$ insert into public.flows (owner, name, yaml) values ('00000000-0000-0000-0000-00000000000b', 'x', 'x') $$,
  '42501', null, 'nobody adds a flow for someone else');
select throws_ok($$ insert into public.flow_ratings (flow_id, stars) select id, 5 from public.flows where name = 'ndvi zqx' $$,
  '42501', null, 'nobody rates their own flow');
select is((select count(*)::int from public.find_flows('', 'mine')), 2, 'find: mine');

-- Bea, signed in.
select set_config('request.jwt.claims', '{"sub": "00000000-0000-0000-0000-00000000000b", "role": "authenticated"}', true);

select results_eq($$ select name from public.flows where owner = '00000000-0000-0000-0000-00000000000a' $$,
  $$ values ('ndvi zqx') $$, 'others see only public flows');
select is((select count(*)::int from public.find_flows('', 'mine')), 0, 'find: mine is hers only');
select results_eq($$ select name from public.find_flows('zqx testa') $$, $$ values ('ndvi zqx') $$,
  'find: every word, in the about or the author''s name');
select is((select count(*)::int from public.find_flows('zqx nothing like this')), 0, 'find: no match');

select public.rate_flow(id, 4) from public.flows where name = 'ndvi zqx';
insert into public.flow_comments (flow_id, body) select id, 'Works on my vines' from public.flows where name = 'ndvi zqx';
select public.rate_flow(id, 5) from public.flows where name = 'ndvi zqx';
select results_eq($$ select stars, ratings, comments, my_stars from public.flow_cards where name = 'ndvi zqx' $$,
  $$ values (5::real, 1, 1, 5::smallint) $$, 'a card counts stars, ratings, comments and one''s own');
select public.rate_flow(id, 0) from public.flows where name = 'ndvi zqx';
select is((select ratings from public.flow_cards where name = 'ndvi zqx'), 0, 'a rating is taken back with 0');
select public.rate_flow(id, 5) from public.flows where name = 'ndvi zqx';

update public.flows set about = 'hacked' where owner = '00000000-0000-0000-0000-00000000000a';
select is((select about from public.flows where name = 'ndvi zqx'), 'NDVI of a zqx plot', 'others cannot change a flow');
delete from public.flows where owner = '00000000-0000-0000-0000-00000000000a';
select is((select count(*)::int from public.flows where owner = '00000000-0000-0000-0000-00000000000a'), 1,
  'others cannot delete a flow');
select throws_ok($$ insert into public.flow_comments (flow_id, body) values ('00000000-0000-0000-0000-0000000000f1', 'x') $$,
  '42501', null, 'no comment on a flow one cannot see');
select throws_ok($$ insert into public.flow_comments (flow_id, body) select id, '   ' from public.flows where name = 'ndvi zqx' $$,
  '23514', null, 'a comment says something');

-- Not signed in.
reset role;
set local role anon;
select set_config('request.jwt.claims', '{"role": "anon"}', true);

select results_eq($$ select name from public.find_flows('zqx') $$, $$ values ('ndvi zqx') $$, 'anyone reads the public flows');
select is((select count(*)::int from public.flow_comments c join public.flows f on f.id = c.flow_id where f.name = 'ndvi zqx'), 1,
  'anyone reads their comments');
select results_eq($$ select flows from public.flow_tags(100) where tag = 'zqx-satellite' $$, $$ values (1) $$,
  'the tags of public flows');
select is((select flows from public.hub_stats()),
  (select count(*)::int from public.flows where visibility = 'public'),
  'the hub counts the public flows only');
select throws_ok($$ insert into public.flows (name, yaml) values ('x', 'x') $$, '42501', null,
  'signing in is needed to add a flow');
select throws_ok($$ insert into public.flow_comments (flow_id, body) select id, 'x' from public.flows where name = 'ndvi zqx' $$,
  '42501', null, 'signing in is needed to comment');

-- Ana makes her flow private: Bea's comment and rating stay, unseen by others.
reset role;
set local role authenticated;
select set_config('request.jwt.claims', '{"sub": "00000000-0000-0000-0000-00000000000a", "role": "authenticated"}', true);
update public.flows set visibility = 'private' where name = 'ndvi zqx';
reset role;
set local role anon;
select set_config('request.jwt.claims', '{"role": "anon"}', true);
select is((select count(*)::int from public.flow_comments c join public.flows f on f.id = c.flow_id where f.name = 'ndvi zqx'), 0,
  'the comments of a private flow are hidden');

select * from finish();
rollback;
