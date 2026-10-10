-- A flow's `about` is its card: a short document in Markdown (what it does, what it needs, how to
-- use it), read by the editor as text, never as HTML. Room for a page or two.
alter table public.flows drop constraint flows_about_check;
alter table public.flows add constraint flows_about_check check (char_length(about) <= 20000);
