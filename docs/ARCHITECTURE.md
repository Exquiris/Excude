# Architecture

## Rust workspace
The starter is one Rust executable crate with intentionally separated modules:
- config: project/profile and model routing, typed TOML validation.
- db: SQLite WAL persistence; tasks, immutable dependencies, event history, manual dispatch setting, attempt counts, thread IDs and worktrees.
- quota: Codex app-server read-only usage probe, quota normalization, conservative policy. No inference is started by the probe.
- workspace: Git project validation, task branch/worktree creation, manual integration verification.
- provider: mock and Codex CLI adapter, streaming JSONL, local gate commands.
- main: bounded scheduler, local Axum HTTP service, task lifecycle and API.
- ui: static dashboard, real local API or self-contained offline preview.

The single crate avoids premature abstraction. Extract scheduler, task graph, provider and workspace crates when there are real interface boundaries. The current planner role produces a human-reviewed JSON plan; the importer validates and queues dependencies. This is not autonomous open-ended planning or an AI executive that invents more work indefinitely.

## Lifecycle
queued -> running -> review -> completed (operator accepts)
running -> queued (genuine execution/gate failure, next tier if available)
running -> failed (escalation ladder exhausted)
running -> interrupted (timeout/rate limit/process restart)
running -> blocked (infrastructure/configuration issue)
queued/review/blocked/failed/interrupted -> cancelled (operator)
review/blocked/failed/interrupted -> queued (explicit retry; fresh ladder)

Dependency creation only references preexisting task IDs; plan importer topologically orders symbolic keys before creating them. Dependencies are satisfied only by completed tasks, not mere worker success. In live mode explicit operator approval commits and merges reviewed changes, runs integration checks, and removes the task worktree after verification. Failed integration retains the worktree for recovery.

The counter delivery fixture adds an objective-specific path under the existing
mock scheduler. Spec approval creates the graph transactionally. A durable
integration intent ties the child review to its parent, candidate and policy.
The factory advances the private ref with compare-and-swap and records the
completed child in SQLite. If the service restarts between those operations,
it replays the checked intent before downstream work becomes eligible.
[Fixture workflow and recovery](../examples/trusted-objective/README.md)

## Budget and model policy
The strictest reported quota governs dispatch. 4 simultaneous workers maximum, 2 in conservation, 1 high-priority only close to reserve, 0 at checkpoint/reserve threshold. Unknown/stale quota or explicit backend-denied ordinary usage blocks dispatch. The scheduler persists its quota wait reason and reset estimate separately from manual pause and leaves tasks queued without claiming attempts. The monitor checks at the configured interval (60 seconds by default) or the next reported reset, whichever comes first. Dispatch resumes only after a fresh eligible snapshot and while manual pause is off. A reset estimate is not authorization; missing or stale reset information falls back to the monitor interval. The dashboard also identifies tasks deferred by priority or model restrictions. Individual interrupted tasks intentionally require operator recovery.
Luna x2 -> Sol x2 -> Astra x1; planning/architecture/integration/performance start on Sol. Conservation waits for higher-tier tasks rather than silently downgrading them. Role assignment/model identifiers are configurable. Escalation is triggered by explicit worker/gate failure, not by subjective quality guesses. A completed Codex turn is not proof that implementation succeeded: review and actual validation are required.
Quota snapshots are coarse and not reservations. Workers already running can cross limits before the next poll; account-side usage/credit controls remain necessary. Do not assume the "allow_paid_overage" flag can enforce a billing cap outside the orchestrator. It blocks dispatch when telemetry reports available credits in the default configuration; it never buys or redeems credits.
Fresh tasks use new bounded Codex turns, retaining files, thread IDs, previous result, attempt and logs. The starter does not automatically resume the prior thread. Retry after inspecting retained changes and any surviving worker processes. Hard process termination is not guaranteed to kill grandchildren. Maintain conventional incremental project checkpoints.

## Interfaces and future expansion
Provider plugin trait, SDK/app-server persistent event transport, worker leases/heartbeats, process groups, dedicated per-project store, task graph amendment, planner agent structured output/import automation, immutable artifact manifests, isolated GPU benchmarking workers, validation outputs and memory/indexed docs are logical next steps. Current profiling, Blender, audio and Playwright capabilities are profile contracts plus optional configured shell gates; no external image/audio generators or game engine are bundled. The role worker uses tools installed locally under Codex’s normal permissions.

## Security engineering profile

Optional profile settings assign workflow guidance, read-only roles,
mandatory verification roles and approval-only roles. Workflow files are
loaded as text from operator-configured paths. Approval-only tasks are never
dispatched and require completed prerequisites and a recorded decision.
The local API does not authenticate human identity. The security profile
remains mock-only. See [operations](SECURITY-DISCOVERY-OPERATIONS.md) and
[verification](SECURITY-FACTORY-VERIFICATION.md) for the current limits.

Phase 2 adds a [manifest and backend contract](SECURITY-PHASE-2-CONTRACT.md).
Security profiles cannot run host gates or live sessions. Legacy live integration
uses a staged verification action followed by a separate integration action.
The local API cannot authenticate human identity.
