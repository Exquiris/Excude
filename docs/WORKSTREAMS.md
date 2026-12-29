# Recovery and lesson workstreams

Status tracker · 28 December 2026

## Stream A — cold recovery walk

**Status:** Implemented on `main` in `b437c27`; synthetic regression check passed. An independent fresh-worker walk has not run.

The current handover records the task, status, worker report, changed-file status, selected verification activity, and a human-review reminder. The task record holds attempt, thread, worktree, and branch data separately. A fresh evaluator has not yet demonstrated that it can find and correctly combine this state.

Generated and legacy handovers now include the saved branch revision when available, attempt, branch, worktree presence and status, explicit unknown worker liveness, and a safe next step to inspect state and rerun unresolved verification. The synthetic regression test confirms revision lookup and the liveness caveat. The prior static walk used a hand-authored packet and did not test a running factory or an independent evaluator.

**Next:** run a fresh-worker cold walk over a factory-generated synthetic handover when an isolated synthetic worker boundary is available. Liveness remains unknown because the factory does not track worker processes.

## Stream B — lesson proposal funnel

**Status:** Implemented on `main` in `dbf0a97`; focused synthetic workflow test passed.

Reviewer responses with valid JSON and no lesson now increment `omitted` and emit a task event. Reviewer errors and timeouts increment separate counters and emit generic events without persisting raw process errors. A synthetic workflow test covers omission and a valid proposal scoped to its source task. Existing SQLite tests cover activation, retirement, duplicates, bounded context, and field validation.

Checks passed on integrated `main`:

- `cargo fmt --all -- --check`
- `cargo check --locked --offline`
- `cargo test --locked --offline` — 76 passed
- `cargo build --workspace --locked`
- `npm --prefix ui test` — 16 passed
- `python3 tests/smoke_server.py`
- `python3 tests/test_plan.py` — 7 passed
- `python3 scripts/import_plan.py examples/plan.json` — validated
- `git diff --check`

Clippy with warnings denied remains blocked by three pre-existing findings outside these changes: `clippy::too_many_arguments` in `autonomy.rs`, plus `needless_borrow` and `unnecessary_unwrap` in existing `workspace.rs` code.

**Next:** assess held-out lesson usefulness separately; funnel counters measure reviewer behavior and proposal handling, not lesson effectiveness.

### Lesson history during the objective fixture work

A read-only aggregate of the local live-mode database found 27 independent
review starts, zero stored lessons and zero funnel metrics. Its most recent
review start was 27 December, before funnel instrumentation landed on 28
December. Those records cannot distinguish historical reviewer omission from
reviewer or proposal failure. A generated lesson requires a valid structured
proposal, and reuse across tasks requires activation. The objective fixture
records the induced correction as review evidence and creates no lessons.

## Separate Magnitude experiment

The pilot is parked in local worktree `/Users/fabiorosado/github/Excude-magnitude-pilot`, branch `research/magnitude-pilot`, commit `ce39094`. It is not merged into `main`.

## Worktree status

The dashboard/document-viewer work is on `main` at `32ca214`. Both requested workstreams are now on `main`; the original lesson branch `0cc3172` and Magnitude branch `ce39094` remain separate. This tracker records progress; it does not authorize live provider use or security-sensitive changes.
