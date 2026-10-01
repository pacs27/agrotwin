---
description: Run the project checks (format, lint, tests, conformance) and report what failed
---

Run `just check` from the repository root and report the result.

- If `just` or the `justfile` does not exist yet (plan step B1 not reached), say so and run only what exists for the current plan step, as listed in `docs/EXECUTION_PLAN.md`.
- On failure, show the first failing command and its output, name the file and line, and propose a fix. Do not change code unless asked.
- Never mark a step as done in `docs/EXECUTION_PLAN.md` unless its check passed in this run.
