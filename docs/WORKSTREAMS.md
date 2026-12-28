# Recovery and lesson workstreams

Status tracker · 28 December 2026

## Stream A — cold recovery walk

**Status:** Static handover inventory complete. The cold walk has not run.

The current handover records the task, status, worker report, changed-file status, selected verification activity, and a human-review reminder. The task record holds attempt, thread, worktree, and branch data separately. A fresh evaluator has not yet demonstrated that it can find and correctly combine this state.

**Next:** prepare a disposable interrupted-task fixture and baseline file manifest. Compare the current artifacts with a minimal linked variant. A model-backed evaluator needs a separately reviewed synthetic execution boundary; until then, keep work read-only.

## Stream B — lesson proposal funnel

**Status:** Source trace and focused synthetic assertions complete.

Commit `0cc3172` on local branch `workstream/lessons-funnel` covers a reviewer omission and a valid task-scoped proposal. The test confirms existing counters for reviewer invocation, proposal opportunity, generated lesson, and insertion. Related SQLite tests cover scoping, activation, retirement, duplicates, bounded context, and field validation.

Checks passed in that worktree:

- `cargo fmt --all -- --check`
- `cargo test -p software-factory --locked --offline lessons::tests` — 2 passed
- `cargo test -p software-factory --locked --offline provider::tests::preparation_build_review_produces_handover_documents` — 1 passed
- `git diff --check`

**Next:** keep runtime behavior unchanged. Add malformed/invalid proposal assertions only if that diagnostic is needed. Held-out lesson usefulness remains unmeasured.

## Separate Magnitude experiment

The pilot is parked in local worktree `/Users/fabiorosado/github/Excude-magnitude-pilot`, branch `research/magnitude-pilot`, commit `ce39094`. It is not merged into `main`.

## Worktree status

The dashboard/document-viewer work is on `main` at `32ca214`. The lesson and Magnitude branches are separate. This tracker records progress; it does not authorize live provider use or security-sensitive changes.
