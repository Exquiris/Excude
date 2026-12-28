# Bounded autonomy implementation plan

1. Instrument lesson proposal and retrieval outcomes without storing prompts.
2. Add immutable, versioned objective contracts and transactional task membership.
3. Validate structured worker proposals against the contract and task graph.
4. Exercise automatic scheduling and simulated review in mock mode.
5. Expose objective status, proposals and controls in the local API and dashboard.
6. Add scoped communication and evidence references, then evaluate retrospective triggers.
7. Evaluate simple, parallel and blocker fixtures against the existing workflow.

The first slice is mock-only. The local API cannot authenticate a human or isolate live workers. Live autonomy requires a reviewed authority and containment boundary before activation. Existing live execution remains unchanged.

## Implementation status

The mock-only vertical slice is implemented in `crates/factory/src/autonomy.rs`.
Version 1 contracts are immutable through the API and bind the configured repository,
allowed roles, model tiers, mock provider, worker count, follow-up count, depth,
attempt count and wall-clock deadline. The scheduler checks these limits alongside
existing quota and dependency checks. Only the runtime can associate a mock
worker output with its originating task. Proposal acceptance and task creation
are transactional. New tasks can only depend on existing tasks within the same
objective, so immutable dependencies cannot form a cycle. Exact normalized
title/outcome duplicates are ignored. Semantic duplicates remain a limitation.

The mock provider emits structured proposals for three fixed scenarios. A
deterministic mock verification checks acceptance metadata, role, attempts and
completed dependencies before marking tasks complete. It does not verify code.
The objective becomes ready for a separate local acceptance decision when all
tasks complete and no proposals are rejected. Pause, resume, cancel, deadline
escalation, and accept/reject are available. Running mock work can finish after
pause; cancellation and expiry prevent it from creating follow-ups. Escalations
currently require cancellation and a new contract. Existing integration and
publication permissions are unchanged.

The local dashboard exposes the mock objective view. The API supports
`GET/POST /api/objectives`, `POST /api/objectives/{id}/action` and
`POST /api/objectives/{id}/messages`. Message replies resolve an open message
within the same objective. These messages are stored for inspection; automatic
event-driven worker resumption and targeted delivery are future work. The local
API labels operator identity unverified. The feature is unavailable for live or
manifest-required execution.

Lesson instrumentation records reviewer opportunities, generated proposals,
parse and validation failures, inserts, duplicates, activation and retrieval
counts. `GET /api/lesson-metrics` also exposes bounded retrospective signals
for repeated failures and recovery. Signals identify tasks for examination and
do not create authoritative lessons. Existing feedback and manual activation
remain in place. Independent automated lesson validation, contradiction
handling and measured usefulness remain future work.

## Verification

On macOS 26.7.3, Darwin 25.6.0 arm64, with rustc 1.101.0
(4fe83d837), `cargo fmt --all`, `cargo check`, `cargo test` (42 passed),
`npm --prefix ui test` (10 passed), and `python3 -m unittest discover -s tests`
(10 passed, 3 skipped) completed. `git diff --check` passed.

After `cargo build`, `python3 scripts/evaluate_autonomy_mock.py` ran an isolated
mock namespace with synthetic inputs. Simple used one task, parallel three,
and blocker two. Baseline used the same task counts with one, three and two
simulated operator approvals respectively. The autonomous variants required
one final acceptance each. Observed elapsed seconds were approximately
1.04/1.00, 2.04/2.02 and 2.01/1.97 for baseline/autonomous respectively.
The script includes polling and scheduler delay. These are single mock runs,
not evidence of model quality or performance improvement. No model tokens,
live cost, real independent agent review or filesystem isolation were measured.

## Remaining decisions

Live autonomy needs independently reviewed authentication, worker identity and
containment. Worktrees and local API origin checks do not establish those
boundaries. The mock scenario is scripted and does not demonstrate free-form
agent judgment. Real execution budgets need metered usage and enforcement beyond
the mock worker, attempt and time limits. Real evidence binding, stale-worker
fencing, scoped artifact access, actionable escalation recovery, reviewer
independence and held-out evaluation remain necessary before any live rollout.
