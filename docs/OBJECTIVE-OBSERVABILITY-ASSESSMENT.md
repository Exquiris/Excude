# Objective observability assessment

## Existing functionality

The live feature path drafts a specification, waits for approval, and runs a
builder, configured gates and independent review. Task records, events,
verification reports, artifacts and lessons are persisted. The workflow view
already displays task dependencies and recorded stages. The synthetic delivery
fixture and model-generated follow-up proposals remain mock-only. Fixed
multi-task plans now run through the existing live Codex worker.

## Changes in this working copy

The Feature objectives view exposes approved or proposed specifications,
accepted task counts, recorded stages, operator decisions, verification
reports and task-scoped lessons. Its timeline projects a bounded set of
persisted lifecycle events and excludes raw tool output. Independent review
now records its outcome without copying the findings into the timeline.
The existing task inspector remains the place to act on decisions and inspect
documents and changes. A feature currently represents one task, so its
accepted count is out of one.

## Qualification and limitations

The local project-specific concurrency ceiling is enforced at dispatch and
manual dispatch. The objective projection reports the last unmatched persisted
stage start and includes recorded dispatch, quota and pause events. Acceptance
criteria are visible in the objective panel.

Rust formatting, check and all 86 Rust tests passed. UI tests passed (19/19).
Test Git signing was disabled for the test process only because the local GPG
keybox was unavailable. These checks exercise mock/project registry paths and
regression behaviour, not live qualification. A disposable live server startup
was attempted and failed with "Operation not permitted" while binding its
loopback socket. No live worker ran.

Live fixed-plan objectives import while dispatch is paused, run through the
configured Codex worker, host verification gates and an independent review,
preserve accepted task branches for dependency handoff, and stage final
integration for an operator decision. This is the existing development-mode
worker boundary; it does not establish hostile-code containment or protected
approval identity. Quota policy and the separate hardened-backend preflight
were not relaxed. The disposable Git test exercises dependency handoff and
staged integration, but no actual live inference acceptance run has been
performed.

## Remaining work

Live objective use still needs a real operator run against disposable
repositories to verify provider dispatch, correction/retry, quota interruption,
and final review behaviour. The host used for this change denies loopback
binding, so the local dashboard could not be started for a browser or provider
smoke run. Project separation and worktrees do not provide worker containment.
Arx remains separate.

## Single-instance project registry

The working copy adds a factory overview at `/factory` and `/` in
projectless mode. Registration takes a project root and checks
`.excude/factory.toml`, then `config/factory.toml`. If neither exists, the
factory materializes a config from its default profile and provider settings
under its own `.factory` state directory. Projects receive stable numeric IDs
and separate SQLite databases and workspaces. Registration and restoration
leave dispatch paused until the operator resumes the project.
The original configuration remains project 1 and uses its existing state.

The factory shares a worker ceiling initialized from the default configuration's
`budget.max_concurrent_agents`. Each project also has its own ceiling, which
can be adjusted in the overview. Scheduling rotates across projects with
priority weights from 1 to 4. Global pause stops new dispatch. Project pause
affects only that project. Archiving requires no running tasks and retains
the repository and stored evidence. The default project cannot be archived
because its database holds the registry.

All projects in one instance must use the same provider mode and Codex
executable. Live projects share the default provider quota snapshot and
still require `--live` and the existing profile checks. Per-project profiles,
repositories, task state, artifacts and lessons remain separate. The existing
single-project API defaults to project 1. The dashboard selects other
projects with `?project=ID` and the `X-Excude-Project` request header.

## Verification status

The in-process registry test covers registration, separate task state,
independent pause, project ceilings and shared capacity using mock workers.
It does not establish cross-process restart or live multi-project correctness.
The requested two-project live acceptance and restart qualification have not
been demonstrated. The host used for these changes denies loopback binding,
so server-based smoke tests and live qualification could not run.
