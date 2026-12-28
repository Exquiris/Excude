# Recovery and lesson workstreams

Status tracker · 28 December 2026

## Stream A — cold recovery walk

**Status:** Static self-walk completed on a disposable synthetic packet. An independent fresh-worker walk has not run.

The current handover records the task, status, worker report, changed-file status, selected verification activity, and a human-review reminder. The task record holds attempt, thread, worktree, and branch data separately. A fresh evaluator has not yet demonstrated that it can find and correctly combine this state.

In the synthetic walk, two files were read: `handover.md` and `task-record.json`. The walk correctly identified task 17, attempt 2, interrupted status, worktree, branch, and the passed `cargo check`. It correctly treated the started expiration test as unresolved. It could not identify an exact revision because the task record did not store one, and it could not confirm that retry was safe without checking for a surviving worker. The safest next step was to inspect current Git state and worker lifecycle before retrying. This is a gap found in the synthetic packet, not a measured failure of a fresh model-backed worker.

**Next:** compare the current artifact shape with a minimal linked variant and decide whether explicit revision/process-state references help. A model-backed evaluator needs a separately reviewed synthetic execution boundary; until then, keep work read-only.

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
