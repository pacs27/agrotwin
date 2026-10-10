-- A flow's history (`supabase test db`): every new text is a version, the same text is none, a save
-- from an old version is refused, going back saves the old text again, and only those who see a
-- flow see its versions. In a transaction rolled back at the end.
begin;
create extension if not exists pgtap with schema extensions;
select plan(18);

insert into auth.users (id, email, raw_user_meta_data) values
  ('00000000-0000-0000-0000-0000000000c1', 'cia@test.invalid', '{"full_name": "Cia Testa"}'),
  ('00000000-0000-0000-0000-0000000000c2', 'dan@test.invalid', '{"full_name": "Dan Testa"}');

insert into public.flows (id, owner, name, visibility, yaml) values
  ('00000000-0000-0000-0000-0000000000e1', '00000000-0000-0000-0000-0000000000c1', 'kept zqv', 'private', E'ir: agrotwin/1\nnodes: []\n');

-- Cia, signed in.
set local role authenticated;
select set_config('request.jwt.claims', '{"sub": "00000000-0000-0000-0000-0000000000c1", "role": "authenticated"}', true);

select results_eq($$ select n, parent, author from public.flow_versions where flow_id = '00000000-0000-0000-0000-0000000000e1' $$,
  $$ values (1, null::int, '00000000-0000-0000-0000-0000000000c1'::uuid) $$, 'a new flow is version 1, by its owner');
select is((select version from public.flow_cards where id = '00000000-0000-0000-0000-0000000000e1'), 1, 'its card says version 1');

update public.flows set yaml = E'ir: agrotwin/1\nnodes: [a]\n' where id = '00000000-0000-0000-0000-0000000000e1';
select is((select version from public.flows where id = '00000000-0000-0000-0000-0000000000e1'), 2,
  'changing the text in place is a version too');
update public.flows set about = 'only the card' where id = '00000000-0000-0000-0000-0000000000e1';
select is((select count(*)::int from public.flow_versions where flow_id = '00000000-0000-0000-0000-0000000000e1'), 2,
  'changing the card is not a version');

select is(public.save_flow('00000000-0000-0000-0000-0000000000e1', E'ir: agrotwin/1\nnodes: [a, b]\n', 'adds b', 2), 3,
  'save_flow from the version there is saves the next');
select results_eq($$ select parent, message, length(sha256) from public.flow_versions
                     where flow_id = '00000000-0000-0000-0000-0000000000e1' and n = 3 $$,
  $$ values (2, 'adds b', 64) $$, 'a version keeps where it came from, its message and its hash');
select is(public.save_flow('00000000-0000-0000-0000-0000000000e1', E'ir: agrotwin/1\nnodes: [a, b]\n', 'again', 3), 3,
  'the same text again is no new version');
select throws_ok($$ select public.save_flow('00000000-0000-0000-0000-0000000000e1', 'x', 'from an old one', 2) $$,
  'AT409', null, 'a save from an old version is refused');
select is((select version from public.flows where id = '00000000-0000-0000-0000-0000000000e1'), 3, 'and writes nothing');
select is(public.save_flow('00000000-0000-0000-0000-0000000000e1', E'ir: agrotwin/1\nnodes: [c]\n'), 4,
  'without a base it saves over whatever is there');
select is((select message from public.flow_versions where flow_id = '00000000-0000-0000-0000-0000000000e1' and n = 4), '',
  'a message is not carried to the next save');

select is(public.restore_flow('00000000-0000-0000-0000-0000000000e1', 1), 5, 'going back is a new version');
select results_eq($$ select f.yaml = v.yaml, v.message from public.flows f
                     join public.flow_versions v on v.flow_id = f.id and v.n = 5
                     where f.id = '00000000-0000-0000-0000-0000000000e1' $$,
  $$ values (true, 'Back to version 1') $$, 'with the old text, and says so');
select is((select yaml from public.flow_versions where flow_id = '00000000-0000-0000-0000-0000000000e1' and n = 1),
  E'ir: agrotwin/1\nnodes: []\n', 'the old versions stay as they were');

select throws_ok($$ insert into public.flow_versions (flow_id, n, yaml, sha256) values ('00000000-0000-0000-0000-0000000000e1', 9, 'x', 'x') $$,
  '42501', null, 'nobody writes a version by hand');
select throws_ok($$ update public.flow_versions set message = 'rewritten' where flow_id = '00000000-0000-0000-0000-0000000000e1' $$,
  '42501', null, 'nor rewrites one');

-- Dan, signed in: Cia's flow is private.
select set_config('request.jwt.claims', '{"sub": "00000000-0000-0000-0000-0000000000c2", "role": "authenticated"}', true);
select is((select count(*)::int from public.flow_versions where flow_id = '00000000-0000-0000-0000-0000000000e1'), 0,
  'the versions of a private flow are hidden');
select throws_ok($$ select public.save_flow('00000000-0000-0000-0000-0000000000e1', 'x') $$, '42501', null,
  'nobody saves someone else''s flow');

select * from finish();
rollback;
