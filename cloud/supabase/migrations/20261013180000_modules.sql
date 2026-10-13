-- Plugins in WebAssembly that flows run (a twin's `modules:`), kept by the SHA-256 of their bytes.
-- A module runs sandboxed in the editor's engine (no files, network or clock), and the editor
-- checks its bytes against the hash again, so a module is what its hash says, whoever sent it.
--
-- The database works out the hash itself, so no row can claim a hash its bytes do not have. A
-- module is never changed or taken back (twins name it by hash); anyone reads one by its hash, so
-- the module of a private flow can be read by whoever knows the hash, never found by browsing.

create table public.modules (
  sha256 text primary key,
  name text not null check (name ~ '^[a-z0-9_]{1,64}$'),
  wasm bytea not null check (octet_length(wasm) between 8 and 16777216),
  owner uuid default auth.uid() references public.profiles (id) on delete set null,
  created_at timestamptz not null default now()
);

create function public.module_stamp() returns trigger
language plpgsql set search_path = '' as $$
begin
  new.sha256 := encode(sha256(new.wasm), 'hex');
  new.owner := (select auth.uid());
  new.created_at := now();
  -- `\0asm`, the start of every WebAssembly module.
  if substring(new.wasm from 1 for 4) <> '\x0061736d'::bytea then
    raise exception 'not a WebAssembly module' using errcode = '22023';
  end if;
  return new;
end $$;

create trigger module_stamp before insert on public.modules
  for each row execute function public.module_stamp();

alter table public.modules enable row level security;
revoke all on public.modules from anon, authenticated;
grant select on public.modules to anon, authenticated;
grant insert (name, wasm) on public.modules to authenticated;

create policy "modules are read by hash" on public.modules for select using (true);
create policy "one signed in uploads modules" on public.modules for insert to authenticated
  with check ((select auth.uid()) is not null);
