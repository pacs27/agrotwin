-- Modules (`supabase test db`): the database writes each one's hash, anyone reads one, only one
-- signed in uploads, and nobody changes or deletes one. In a transaction rolled back at the end.
begin;
create extension if not exists pgtap with schema extensions;
select plan(8);

insert into auth.users (id, email, raw_user_meta_data) values
  ('00000000-0000-0000-0000-0000000000d1', 'eva@test.invalid', '{"full_name": "Eva Testa"}');

set local role authenticated;
select set_config('request.jwt.claims', '{"sub": "00000000-0000-0000-0000-0000000000d1", "role": "authenticated"}', true);

insert into public.modules (name, wasm) values ('tiny', '\x0061736d01000000'::bytea);
select results_eq($$ select sha256, owner from public.modules where name = 'tiny' $$,
  $$ values (encode(sha256('\x0061736d01000000'::bytea), 'hex'), '00000000-0000-0000-0000-0000000000d1'::uuid) $$,
  'the hash and the owner are the database''s');
select throws_ok($$ insert into public.modules (sha256, name, wasm) values ('x', 'tiny', '\x0061736d01000001'::bytea) $$,
  '42501', null, 'nobody writes a hash of their own');
select throws_ok($$ insert into public.modules (name, wasm) values ('bad', '\x7f454c4602010100'::bytea) $$,
  '22023', null, 'bytes that are not a module are refused');
select throws_ok($$ insert into public.modules (name, wasm) values ('tiny', '\x0061736d01000000'::bytea) $$,
  '23505', null, 'the same module twice is one row');
select throws_ok($$ update public.modules set name = 'other' $$, '42501', null, 'a module is never changed');
select throws_ok($$ delete from public.modules $$, '42501', null, 'nor deleted');

-- Someone not signed in.
reset role;
set local role anon;
select set_config('request.jwt.claims', '{"role": "anon"}', true);
select is((select name from public.modules where sha256 = encode(sha256('\x0061736d01000000'::bytea), 'hex')),
  'tiny', 'anyone reads a module by its hash');
select throws_ok($$ insert into public.modules (name, wasm) values ('anon', '\x0061736d01000002'::bytea) $$,
  '42501', null, 'only one signed in uploads');

select * from finish();
rollback;
