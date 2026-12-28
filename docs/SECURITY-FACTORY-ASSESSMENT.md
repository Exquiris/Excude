# Factory assessment and implementation plan

This is the phase 1 assessment. See the [phase 2 contract](SECURITY-PHASE-2-CONTRACT.md) and [verification report](SECURITY-FACTORY-VERIFICATION.md) for current behavior.

Inspection, 2026-12-27. Sources are the current working trees, including existing uncommitted changes in main.rs, provider.rs, workspace.rs and CHANGELOG.md. Engineering Guard is clean. The Runwrit pack has no Git metadata. No live dispatch or external execution was authorized.

## Observed design

- Rust owns scheduling in main.rs; db.rs stores SQLite tasks, dependencies, attempts, events and review state. Import_plan.py orders symbolic dependencies and queues over HTTP while paused. Only completed dependencies satisfy the scheduler. Manual dispatch also checks dependencies and quota.
- Config loads TOML profiles and role routes. Attempts follow the bounded Luna/Sol/Astra ladder. Infrastructure failures block; timeouts interrupt. Quota is a snapshot and cannot reserve provider allowance. Restart marks running tasks interrupted; surviving grandchildren may require manual cleanup.
- Live work uses Git worktrees and explicit review/integration. Integration can modify the main checkout before integrated verification fails. Existing user changes must remain untouched. The worktree is not a host security boundary.
- Provider executes mock turns or Codex, configured gates and optional independent review turns. A second model turn is not independent human security approval. Gate programs run on the host and can execute repository code. No verified OS containment or general running-task cancellation exists.
- Events, messages, verification reports and artifacts exist. Raw content may be sensitive; redaction and retention are incomplete. A failed gate is evidence only within its scope. No durable per-action authorization ledger exists.
- Guard independently maintains research, align, implement, testing, verify and security skills. Research, verify and security are read-only; align requires human decisions. Skills contain commands and must be reviewed before use. Factory preparation and review overlap with Guard guidance. Do not execute skill scripts or install hooks. Use a reviewed workflow mapping and preserve Guard ownership.
- Runwrit is documentation only. Owner Q01–Q38 establish direction, technical ADRs remain proposed. Discovery requires synthetic fixtures and separate authorization for installs, live inference and experiments.

## Planned changes

1. Add optional profile workflow mappings and approval-only roles. Reject dispatch for approval roles; require completed prerequisites and a recorded human decision to complete them.
2. Extend plan validation and produce a versioned discovery graph with explicit dependencies, scope, evidence and approvals. Retain compatibility with existing plans.
3. Exercise scheduler and importer with synthetic tests. Review host gate commands before running any; use isolated temporary fixtures and offline dependencies. Report unavailable checks.
4. Document limitations and operator steps. Keep production work outside the discovery graph and leave live dispatch paused.

Residual risks include local HTTP clients impersonating the operator, no OS identity binding for approvals, no verified sandbox, lack of active process-tree cancellation and non-atomic integration. These require independent review before live security work.
