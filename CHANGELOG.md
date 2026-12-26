# Changelog

Notable changes to Excude are recorded here.

## Unreleased

### Added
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
