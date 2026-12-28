# Self-managing agent teams

Research and design proposal · 27 December 2026 · Status proposed, no runtime changes

## Recommendation

Retain Rust as the authority for execution and approvals. Test a hybrid in which workers propose bounded follow-up tasks and challenge evidence through task threads. The operator or deterministic validation accepts proposals before scheduling. Keep one worker for small objectives. Do not introduce free-form agent spawning, a market or a new orchestration engine now. The benefit remains unmeasured.

## Current architecture assessment

The following are code observations from the working tree on 27 December 2026, based on HEAD 3592d51 plus uncommitted changes. Host observations were macOS 26.7.3, Darwin 25.6.0 arm64 and rustc 1.101.0 (4fe83d837). The tree contained pre-existing changes. No live provider runs or production state inspection were performed for this study.

| Area | Observed implementation | Implication |
|---|---|---|
| Creation | `scripts/import_plan.py`, `db.rs::add` and `main.rs::add_task` validate/import tasks. Plans are human reviewed per ARCHITECTURE.md. | Reuse task creation for approved proposals. Dependencies reference existing tasks. |
| Assignment | `main.rs::eligible_model`, `dispatch_once`, `db.rs::claim_with_mode` apply dependency, quota, status and capacity rules. | Scheduler controls claims. No worker-owned task market is established. |
| Execution | `provider.rs` runs bounded stages and Codex or mock workers. `workspace.rs` manages Git worktrees and disposable reviewer checkouts. | Reuse isolation and stage contracts. Worktrees alone do not provide a security sandbox. |
| Review | Provider review returns pass, changes or blocked. Host gates and operator acceptance participate in lifecycle. Security profiles have additional mock-only restrictions. | Preserve independent evidence and approval. A worker success message is insufficient. |
| State and communication | SQLite WAL stores tasks, dependency IDs, messages, events, evidence and artifacts. Provider injects up to 12 recent task messages within its prompt budget. | Existing task messages are a starting point for scoped requests. No general direct agent mailbox or event wakeup contract was established in inspected paths. |
| Recovery | Interrupted tasks require operator recovery. Retries retain work and prior findings; dispatch respects quota decisions. | Do not resume possibly orphaned processes automatically. |
| Learning | `lessons.rs` stores proposals, status, confidence, evidence, usage and feedback. `provider.rs` asks reviewers for an optional lesson; proposals remain task-scoped until activated. Retrieval ranks lexical overlap and role, at most four entries and 4,000 characters. | Mechanism exists. Optional extraction and manual activation may limit reuse. This is a hypothesis, not a measured cause. |

### Lesson funnel observation

A read-only aggregate query of the local Codex factory database returned zero lessons, zero lesson uses and zero feedback rows. Task counts were eight completed, one blocked and five queued. No lesson bodies, credentials or task content were exported. This snapshot does not establish whether these tasks ran before the lesson feature existed or used a reviewer capable of producing proposals. No causal conclusion is possible from the counts.

The optional reviewer prompt is the only automatic proposal path identified in the inspected code. It requires a parseable verdict and valid nonempty fields. The database deduplicates proposals, and proposed lessons only reach the same task. Cross-task reuse requires activation. Thus zero proposals can arise from missing reviewer invocation, omission, parsing or validation failures, or older executions. Measure reviewer invocations, valid and rejected proposals, activations, retrievals and feedback by run version. Compare against sanitized event counts before changing the mechanism. Avoid logging raw prompts to diagnose it.

Potential bottlenecks include human approval of follow-up work, bounded worker slots and stale task context. SQLite and the scheduler are central dependencies. Their observed existence does not establish failure rates. Inspect sanitized execution summaries and compare lesson creation, activation, retrieval and outcomes before attributing low usefulness to prompts. No claim is made that actual lessons are absent.

## Research and limits

Primary sources checked on 27 December 2026. Versions below identify the documents, not installed dependencies.

- Zhang et al., [Self-Managing Agent Teams Achieve Collective Intelligence, arXiv v1](https://arxiv.org/abs/2612.34628v1), 21 December 2026. Authors report 8.9 points over 32-agent teams at 43% lower cost on ProgramBench and aggregate gains on other benchmarks. Their design lets members reorganize the team and curate shared context. These are author-reported results from a preprint. This factory has different isolation, quotas and approval constraints. No replication was run.
- Zhang et al., [RSIBench, arXiv v1](https://arxiv.org/abs/2612.41450v1), 24 December 2026. The authors revise the Pi harness using trajectories and assess held-out tasks across four domains. The abstract reports +8.33 percentage points for Claude Opus 5 and +0.55 for GPT-5.5 overall, with uneven transfer. This supports testing held-out performance, not autonomous production promotion.
- Lesser and Erman, [Hearsay-II retrospective, IJCAI 1977](https://ijcai.org/proceedings/1977/191). Shared working memory supported cooperating knowledge sources in speech understanding. The authors also describe limits of unreliable hypothesis scores. Use structured evidence rather than treating shared text as truth.
- Hewitt, Bishop and Steiger, [ACTOR formalism, IJCAI 1973](https://ijcai.org/proceedings/1973/31). Message-oriented modular computation offers a conceptual basis for isolated state and explicit messages. It does not establish LLM cost or security benefits.
- Smith, [Contract Net Protocol, IEEE 1980](https://www.reidgsmith.com/The_Contract_Net_Protocol_Dec_1980.pdf). Announcements, bids and awards distribute task allocation. Bidding adds messages and requires eligibility and expiry rules. For a small local worker pool, deterministic capability matching is simpler.

## Alternatives

Qualitative design estimates, not benchmark results. Token costs depend on message volume and model choice.

| Approach | Complexity | Reliability and security | Coordination, scale and visibility |
|---|---|---|---|
| Single agent | Low | Few trust crossings, limited independent challenge | Low overhead, sequential work, simple trace |
| Existing hierarchy | Low to medium | Clear authority, planner bottleneck | Bounded overhead, good trace, limited adaptation |
| Shared blackboard | Medium | Stale or poisoned entries require validation | Selective reads can scale, broad reads inflate tokens, durable trace |
| Actors and messages | Medium to high | Explicit isolation, delivery and ordering need handling | Targeted traffic, more lifecycle machinery |
| Contract net or task market | High | Bids are untrusted, awards need deterministic checks | Useful with heterogeneous scarce skills, bidding costs tokens |
| Fully decentralized team | High | Conflicting decisions and privilege risks | Potential parallelism, difficult global cost control and tracing |
| Hybrid task board | Medium | Existing authority plus bounded proposals and review | Targeted messages, durable trace, incremental adoption |

## Target design

Workers may identify missing work, request help, challenge decisions and suggest team composition. They cannot grant permissions, alter budgets or start workers. A task proposal contains a parent, objective, acceptance criteria, required capabilities, dependencies, expected benefit and evidence references. The control plane validates scope, allowed roles, quotas, graph acyclicity and limits before any award. Initially require human approval for new work. Any future automatic acceptance needs a separately reviewed policy.

Use fixed permissions for roles and dynamic selection among eligible workers. A reviewer is independent of the builder. Capability declarations are operator-controlled. For a small task, execute once and apply required gates. For disagreement, request one independent review with evidence, then escalate unresolved material issues to the operator. Cap rounds and total work.

### Proposed records and protocol

These are design schemas, not implemented interfaces.

| Record | Fields |
|---|---|
| Task proposal | id, parent_id, author_run_id, objective, acceptance, requested_role, dependencies, evidence_refs, status, created_at |
| Assignment | task_id, run_id, attempt, owner, lease_expiry, revision, allowed_scope, budget_ref |
| Task message | id, task_id, author_run_id, kind, reply_to, body, evidence_refs, created_at |
| Decision | id, task_id, proposal_id, actor_type, decision, reason, evidence_refs, policy_version |
| Artifact reference | id, task_id, revision, digest, media_type, access_scope |
| Lesson | id, scope, source_runs, evidence_refs, hypothesis, advice, confidence, status, reviewer, revision, expiry |

Message kinds include help_request, blocker, challenge, review_request and response. Treat text as untrusted data. Authenticate the sender at the runtime boundary, enforce task membership and size limits, deduplicate by request ID, and persist the decision and event atomically. Reference artifacts by scoped IDs and verified digests. Do not follow arbitrary paths or URLs from messages.

### Lifecycle and concurrency

Proposal -> validated -> awaiting approval -> accepted or rejected. Accepted work becomes queued. The scheduler claims eligible tasks atomically, then moves them through running, review and completed. Blocked, interrupted, failed and cancelled remain explicit outcomes. A completion claim needs acceptance evidence and required approval. Any future lease must fence stale owners and reconcile surviving processes before reassignment.

Reject cycles and duplicate proposals using normalized keys and operator review for semantic overlap. Keep dependencies immutable after dispatch. Assign separate worktrees, declare file ownership, and serialize integration with revision checks. Detect overlapping changes before integration. Use bounded task threads and summaries with links to originals. Prefer resumption on relevant durable events when supported; otherwise inject messages at the next stage. Do not keep model sessions polling. Persist cursors and idempotency keys before adding wakeups. Expire unanswered requests and cap discussion rounds.

### Learning and controlled improvement

At objective completion and after repeated failure or retry, generate a retrospective candidate from sanitized events, gate results and reviewed artifacts. Record expected versus observed outcomes and separate suspected causes from verified ones. Retain task context temporarily, project knowledge within its project, and factory lessons only after independent validation. Proposed lessons remain scoped to the source task. Active lessons require human approval, evidence, scope, confidence and a correction or retirement path. Record retrieval and feedback separately from causal benefit. Never promote stored text into policy or system instructions.

A maintainer can propose one change to prompts, workflow or routing based on recurring evidence. Freeze evaluation criteria and baseline before testing in an isolated copy. Compare on held-out tasks, record regressions and submit the patch to independent review and human approval. The maintainer cannot change security policies, its permissions, evaluation criteria or production state. Keep rollback and version provenance.

## Security and failure modes

| Risk | Required control and validation |
|---|---|
| Prompt injection or poisoned lessons | Mark content as untrusted, bound context, require provenance and independent activation. Test hostile text in messages and lessons. |
| Unauthorized delegation or privilege escalation | Runtime validates role, scope, quotas and approval. Negative tests reject forged identity, expanded scope and unauthorized dispatch. |
| Cross-worktree contamination | Separate execution boundaries and scoped artifact access. Test attempted cross-task reads and writes on the exact backend and OS before claiming enforcement. |
| Fabricated completion | Bind gate evidence to revision and require review. Test forged reports and stale evidence. |
| Resource exhaustion and loops | Bound tasks, messages, attempts, tokens and elapsed time. Test duplicate requests, cycles and repeated challenges. Fail closed on missing quota or policy. |
| Unsafe artifacts | Validate type, size, digest and access before use. Do not execute untrusted content. Redact secrets before persistence. |

These are proposed controls. Existing worktrees and prompt instructions do not prove isolation. Security profile live restrictions and human approval requirements remain unchanged.

## Evaluation plan

Compare (A) single agent, (B) current orchestrated workflow, (C) self-managing team with bounded proposals and (D) hybrid with targeted review. For C, permit proposals only within the same deterministic control plane. Use synthetic fixtures at small, medium and large dependency complexity, including independent and overlapping file changes. Freeze model versions, harness, prompts, budgets, OS/kernel and acceptance tests. Randomize run order and repeat each task and mode with matched budgets. Record failed and interrupted runs. Separate mock protocol tests from authorized live trials.

Measure acceptance pass rate and independent artifact correctness, interventions, wall time, input/output tokens and estimated cost, invocations, coordination messages and tokens, recovery rate, duplicate work, policy violations and lesson usefulness. Report per-task distributions and uncertainty, including cost per accepted objective. Label unavailable telemetry unknown. Never infer quota from token totals. Test malformed proposals, cycles, stale claims, failed workers, forged evidence, poisoned lessons and exhausted budgets. Assess lessons with blinded reviewers and held-out reuse tasks.

### Smallest useful experiment

Use a synthetic two-file change with one missing test. Compare current workflow against a manually reviewed follow-up proposal routed through existing task creation. Use mock fixtures first to check dependencies, rejection and traceability. A separately authorized live trial can measure whether targeted help improves accepted results at matched cost. No new scheduler or automatic delegation is needed. Pre-register success criteria with the operator before live runs. Stop if any unauthorized action occurs.

## Incremental roadmap

1. Measure existing task and lesson funnel from approved, sanitized exports. No live dispatch changes.
2. Specify proposal records and add mock conformance tests for scope, dependencies and approval. Review security implications.
3. Pilot operator-approved follow-ups using the existing task API and isolated synthetic worktrees. Verify positive and negative cases.
4. Add bounded task threads and event-driven wakeups only if the pilot shows value. Test replay and deduplication.
5. Evaluate retrospective triggers and held-out lesson usefulness. Require independent activation.
6. Consider capability bidding or automatic awards only if measured bottlenecks justify a reviewed ADR.

## Proposed architectural decisions

### ADR 1 — Keep execution authority in Rust

Status proposed. Workers propose work. Rust validates scope, permissions and lifecycle. This preserves existing quota and approval controls. Revisit only with evidence of a concrete limitation.

### ADR 2 — Start with a shared task board

Status proposed. Extend existing SQLite records and task messages before introducing an actor runtime or bidding service. Trade-off is central storage availability. Revisit when measured contention or distribution requires it.

### ADR 3 — Separate lesson proposals from authority

Status proposed. Keep provenance and independent activation, and evaluate on held-out work. This adds review effort and limits poisoning. Retire or correct lessons when evidence changes.

## Open decisions

- What acceptance improvement or cost reduction justifies extra coordination?
- Which follow-up categories, if any, may eventually be automatically approved?
- Who validates factory-wide lessons and how long should evidence be retained?
- Which isolated backend and platform can demonstrate cross-task enforcement?
- What live trial budget and model configuration does the operator authorize?

No implementation, live calls, policy changes or promotion are authorized by this proposal.

## Protocol examples and acceptance checks

For the pilot, an operator records a follow-up proposal with parent task ID, proposed role, acceptance test and a reference to the failing test evidence. The operator validates and submits it through existing task creation. The worker has no dispatch credential. A duplicate proposal returns the prior decision. A rejected proposal cannot become queued. A future runtime API must derive sender identity from the session, never from a supplied author field.

A help request carries task ID, request ID, kind, concise question and evidence references. A response links to the request. Reject requests outside the sender's task scope. Record acknowledgement and expiry. Only the control plane can schedule a reviewer. Keep message content advisory even when it includes instructions.

For the pilot, require all negative authorization tests and all acceptance checks to pass before interpreting performance. Compare the two modes on the same fixture and budget, with at least five repeats per mode if live runs are authorized. Report individual runs and medians, including failures. This is an exploratory sample, not statistical proof. Expand to multiple fixtures before a rollout decision. Record model and CLI versions from the actual trial environment when it runs.
