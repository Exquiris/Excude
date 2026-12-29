# Changelog

### Factory visibility
- Show active objectives, recorded task stages and pending decisions in the factory overview.
- Keep project registration and recent factory activity beside the project list, with a quick link to add a project.
- Show failed and interrupted work items in project cards and omit stage progress when no stage is recorded.
- Add an optional cross-project floor and a lifecycle timeline in the existing task inspector.
- Retain existing project controls, activity logs, evidence, quota and review views.


Notable changes to Excude are recorded here.

## 0.0.2 — 2026-12-29

### Added
- Add the project-pinned objective workflow and the named `excude` executable for overview startup, project listing, task creation, objective drafting or plan submission, and skill installation.
- Add MCP tools for registered projects, objective drafting, draft inspection, paused submission and progress. Prompt drafts use a validated, clearly labelled static template until a supported multi-task planner is available; identical fixed-plan retries reuse the original objective.
- Add a global `~/.excude/config.yaml` pointer and `excude config init/show/set` commands so the CLI can use an existing factory checkout and local TOML config from any working directory.

## Unreleased

### Added
- Show objective wall time, recorded approval waits, review calls, additional attempts and reported Codex token usage in the objective workspace.
- Add collaborative objective planning with bounded child-task proposals, dependency validation and shared agent notes.
- Run separate correctness and security reviews for feature and objective builds, tracking findings across correction attempts.
- Show recorded agent calls, elapsed time, active stages and findings in the dashboard.
- Support a shared factory instance with separate project state and scheduling limits.
- Document the runtime and collaborative data flows in the README.
- Add objective intake for trusted live profiles with versioned specification review before implementation, and a fixed mock delivery fixture with verified candidate handoff and recovery.
- Bind objective preflight to committed repository bytes, verify those bytes in the disposable VM, and stage scoped returned candidates in a private review repository after operator approval.
- Add a visible status tracker for the recovery and lesson workstreams.
- Record the first synthetic recovery walk and its missing revision/process-state fields.
- Add revision, worktree state, attempt and explicit worker-liveness uncertainty to task handovers, with a safe recovery next step.
- Track omitted lesson proposals, reviewer failures and timeouts in the lesson funnel; keep accepted proposals scoped to their source task.

### Fixed
- Stage tracked and untracked task changes in disposable checkouts before host gates, without changing the task worktree index.
- Render Markdown line references with a source-line marker on the corresponding rendered block.
- Dismiss dashboard dialogs by clicking the backdrop. Clicking inside or dragging out of a dialog keeps it open.
- Open task source and Markdown line references in the document viewer, with numbered lines and expandable file diffs. Completed tasks can read their saved Git branch after worktree cleanup.
- Package rename from `software-factory` to `excude`.

## 0.0.1 — 2026-12-28

### Fixed
- Route staged merge conflicts to agent rework with the latest `main` changes in the task worktree. Keep the dashboard available and reject unresolved conflict markers before integration.
- Run integrated and on-demand verification in disposable checkouts, with browser evidence outside tracked files, so verification cannot dirty `main` and block later approvals.

- Add bounded, mock-only objective contracts, task proposals, scheduling controls, message views and fixed-plan import with transactional validation.
- Add security execution manifests, read-only objective preflight, synthetic evidence binding and bounded artifact-return validation. Live objective execution remains blocked pending a reviewed authority and containment boundary.
- Add synthetic lab lifecycle, protected approval interface checks, evidence retention, qualification verification and a read-only lab dashboard. These checks do not authorize live dispatch.
- Document the disposable VM qualification fixture, its host-specific results and remaining limits.
- Separate staged verification from explicit integration. Verify the prospective merge in a disposable checkout and recheck the verified tree before merging into local `main`.
- **Ask agent to resolve conflicts** in the task inspector after staged verification detects a conflict.
- **Dispatch budget tab** in Usage & capacity lets operators update worker limits and quota thresholds, with persistent overrides and a reset to configured defaults.
- **Continue review loop** resumes eligible blocked reviews with their existing findings and attempt count.
- Human-decision blockers now offer a decision form that records the operator's choice and queues continuation.
- Live Workflow activity feed with selected-task and all-task views, command details and recent activity on running nodes.
- Codex command and tool start events where the provider reports them.
- Live Workflow view with task dependencies, recorded agent stages, host checks and separate attempts.
- Workflow stage events and a task workflow endpoint for live inspection.
- Workflow task selection opens the inspector, with waiting and blocking reasons and reduced-motion support.
- Human-decision handling for research and implementation briefs before building.
- Task handovers and review documents with numbered runs, a Markdown viewer, linked project documents and structured diff inspection.
- Rework feedback in the dashboard and task context.
- Lessons view with structured outcomes, evidence, review proposals, editing, retirement and feedback.
- Bounded, task-relevant lesson context for Codex stages, with usage tracking and a read-only MCP tool.
- Local Codex MCP bridge for task inspection and explicitly confirmed factory controls.
- On-demand host verification in a disposable checkout, with persistent results and source fingerprints.
- Activity entries can open a command details dialog when command metadata is available.
- Persistent task message boards for human notes, decisions and answers.
- Worker handoffs and planner questions in task threads, with recent messages included in subsequent Codex stages.

### Changed
- Preserve completed mock objective work across contract amendments and expose pause, cancellation and escalation state.
- Retain quota waits across restarts without consuming task attempts, and display reset estimates when available.
- Expand security discovery profiles, validation and synthetic verification fixtures while keeping security execution mock-only.
- Queued tasks show why dispatch is unavailable, including the required model and conservation threshold.
- Game reviews can run up to three attempts. Blocked review findings can continue within the remaining budget without resetting attempts.
- Human-decision blockers require a recorded decision before rework can be queued. Subsequent planning receives that decision.
- Added spacing and bounded scrolling to dashboard panels, sortable task queues, and compact expandable activity and message views.
- Browser smoke gates can run on the host for gameplay and QA tasks, with results supplied to independent review.
- Activity details redact sensitive command arguments while exposing available command context.
- Review prompts prioritize current host gate results over stale checkpoint failures and request rework for actionable coverage gaps.
- Independent review uses refreshed worktree metadata after preparation.
- Reviewers receive current-attempt host gate results, including browser smoke results when configured.
- Message cards show formatted Markdown and review findings, with compact previews and a collapsible composer.
- Task queue has a scrollable height limit and can be sorted by ID, priority or status.
- The message board lives in the Activity panel’s Messages tab, with expandable messages.
- Independent reviewers can run tests in a disposable checkout. Source changes in that checkout invalidate the review.
- Document history now separates numbered runs and marks the latest available round.
- Activity entries identify tools when metadata is available and summarize recognized commands without logging their arguments.
