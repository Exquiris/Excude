# Excude · Software Factory

<img src="assets/excude-mark.svg" width="96" height="96" alt="Excude logo">

A local-first, Rust-based **starter scaffold** for budget-aware agentic software development, with a browser dashboard and reusable project profiles.

**Safe by default:** mock mode performs no inference, spends no credits, and does not touch a project repository. The static dashboard preview also needs no server. Live mode is explicitly opt-in and starts with dispatch paused.

## Architecture and data flow

The dashboard sends requests to the local Rust API. Each project has its own
task state and worktrees. The scheduler checks dependencies, capacity, pause
state and quota policy before dispatching a worker. SQLite records progress
and evidence for the dashboard.

```mermaid
flowchart TD
    U["Developer"] --> UI["Dashboard"]
    UI --> API["Local Rust API"]
    CONFIG["Profiles and budgets"] --> API
    API --> OBJ["Objective and task validation"]
    OBJ --> DB[("Project SQLite")]
    DB --> S["Scheduler"]
    QUOTA["Codex quota probe"] --> POLICY["Budget policy"]
    POLICY --> S
    API --> REG["Project registry"]
    REG --> S
    S -->|"Eligible task"| GIT["Git worktree"]
    GIT --> BUILD["Codex builder"]
    BUILD --> GATES["Configured host gates"]
    GATES --> CODE["Correctness review"]
    CODE --> SEC["Security review"]
    SEC -->|"Pass"| SAVE["Preserve reviewed branch"]
    SAVE --> DB
    GATES -->|"Failure"| RETRY["Bounded retry or escalation"]
    CODE -->|"Changes / blocked"| RETRY
    SEC -->|"Changes / blocked"| RETRY
    RETRY --> DB
    DB -->|"Completed dependencies"| S
    DB -->|"All objective tasks complete"| INTEGRATE["Staged integration checks"]
    INTEGRATE --> HUMAN["Operator decision"]
    HUMAN -->|"Accept"| MAIN["Project Git branch"]
    BUILD -.->|"Events and notes"| DB
    CODE -.->|"Findings and proposals"| DB
    SEC -.->|"Findings"| DB
    DB -->|"Progress and statistics"| API
    API --> UI
```

### Collaborative objectives

The correctness reviewer can propose child tasks within the approved role,
depth and follow-up limits. Excude validates their dependencies and joins
accepted children to the final integration task. The scheduler dispatches
ready tasks, including independent tasks in parallel. Agents can share
advisory notes through the objective board.

```mermaid
flowchart LR
    A["Approved plan"] --> B["Ready tasks"]
    B --> C["Build and verify"]
    C --> D["Correctness review"]
    D --> E["Security review"]
    E --> F["Complete task"]
    F --> B
    D -.->|"Proposed children"| V["Validate limits and dependencies"]
    V --> B
    D -->|"Changes"| R["Correction attempt"]
    E -->|"Changes"| R
    R --> C
    D -->|"Blocked or exhausted"| H["Escalate"]
    E -->|"Blocked or exhausted"| H
```

The dashboard shows recorded CLI calls, elapsed agent time by stage, current
stages, findings and notes. Combined agent time can exceed wall time when
workers overlap. Security reviews are model-based and supplement configured
host gates. Worktrees do not provide hostile-code containment.

Open **Objectives → Draft a collaborative objective** to prepare an editable
plan. Import stores the objective paused without changing factory dispatch;
resume that objective and factory when ready. The final task needs an
unconditional configured host gate. See [Live objective execution](docs/LIVE-OBJECTIVE-EXECUTION.md) for
limits and recovery details.

## Try the UI right now (no setup)

Open `ui/index.html` directly in a modern browser. The self-contained preview runs entirely in the tab, with fictional tasks, quota sliders and working task controls. Preview data is in memory and resets on reload. It is not connected to Codex or SQLite.

## Run the Rust factory on your Mac

Hardware needs depend on the projects and checks you run. The scheduler is lightweight, while concurrent workers, builds and browser tests can consume more resources. Start with one or two workers and adjust after monitoring memory and CPU usage. There is no fixed unified-memory requirement.

Requirements:
- A recent stable Rust toolchain (Cargo, rustc): https://rustup.rs/
- macOS command line tools (`xcode-select --install` if needed), Git
- Codex CLI only for live mode: https://developers.openai.com/codex/cli/
- Python 3 for plan import and the optional Codex bridge; no Node dependency for the dashboard itself

From the repository root:

```bash
cargo fmt --all
cargo check --workspace
cargo test --workspace
cargo run -p software-factory
```

Open **http://127.0.0.1:8787**. A demo task graph is seeded into the mock database on its first run. Queue tasks, inspect logs, approve a review, move the mock quota slider to experiment with conservation and pause/resume. Mock mode persists to `.factory/mock/factory.db`.

The first build downloads Rust dependencies. The repository includes Cargo.lock for reproducible builds. Run `cargo fmt --all` before check/test to apply your local formatter.

## Connect a local project repository

1. Create a separate project Git repository, with an initial commit. Use a dedicated factory checkout and review changes locally.

```bash
mkdir -p workspace/project
cd workspace/project
git init
printf '# Project\n' > README.md
git add README.md
git commit -m "Initialize project"
cd ../..
```

2. Ensure your installed Codex CLI works and is signed in via its normal supported login flow. Check model availability in your account and the CLI's model picker, and check that usage is available. **No account or API secrets belong in this repo.** This scaffold uses normal Codex CLI authentication, not an API key or undocumented billing endpoint.
3. Copy `config/factory.toml` to `config/local.toml`. Set `provider.mode = "codex"` and replace the sample Luna/Sol/Astra model identifiers with the exact IDs accessible to your account. Lower `budget.max_concurrent_agents` to 2 initially. For the traditional single-project startup, set `project.repo` to an existing initialized Git repository. For an empty multi-project factory, the template repo path is ignored when starting with `--factory-only`; register each real project from the factory dashboard using its own config. Confirm purchased-credit and allowance behavior in account settings; the factory's readout is a conservative dispatch guard, not a hard payment cap.
4. Start the separate live database in paused state:

```bash
cargo run -p software-factory -- --config config/local.toml --live
```

To start with no project registered, use:

```bash
cargo run -p software-factory -- --config config/local.toml --live --factory-only
```

With the installed CLI, the equivalent live overview command is:

```bash
excude overview start --config config/local.toml --live
```

The CLI defaults to `config/factory.toml`, which is intentionally mock mode.
`--live` does not change a config from mock to Codex: copy the template to
`config/local.toml`, set `provider.mode = "codex"`, then pass both that config
and `--live`. The overview starts paused and does not dispatch until the
operator resumes it. The factory config remains TOML; `~/.excude/config.yaml`
only points the CLI to the selected factory checkout and TOML file. Use
`excude config init` and `excude config set` to manage that global selection.

Open `http://127.0.0.1:8787/` and enter each project root. Excude looks for
`.excude/factory.toml`, then `config/factory.toml`; if neither exists, it
materializes a config from the factory defaults under `.factory/`. Each live
project root must be an initialized Git repository with an initial commit,
and its profile must include the required verification gates.

5. Inspect usage. If the app-server quota probe fails or provides no usable windows, the factory stops dispatching. Do not bypass that check. Check your Codex version/login, or use mock mode.
6. Queue a small task (e.g. propose an architecture ADR) with explicit acceptance criteria. Resume dispatch. Review the result and actual local files before doing anything else.

Worker processes use the local Codex CLI's `workspace-write` mode and no approval prompts. No `danger-full-access` flags are used. Codex still runs code inside your development environment, so only use repos, MCP servers and local config you trust. Live mode is not a hardened multi-tenant service. Keep the dashboard on loopback; don't port forward it or expose it to untrusted users. Do not run it on your machine with sensitive work data without considering isolation/sandbox boundaries.

### Allowance and dispatch thresholds

Live allowance comes from the Codex quota probe. Excude cannot set the account's remaining allowance. The mock quota slider only simulates it.

When quota prevents dispatch, queued tasks wait without consuming attempts or execution time. The dashboard shows the wait reason and the expected reset when known. The scheduler resumes on a fresh eligible quota snapshot; manual pause still takes precedence. Wait information and mock quota settings survive restarts. Live startup remains paused for operator review.

Open **Usage & capacity → Dispatch budget** to adjust worker concurrency, conservation, priority-only, checkpoint, pause and reserve thresholds. Saving applies the policy to new dispatches immediately and persists it in the mode-specific factory database. **Restore configured defaults** removes the override and uses the `[budget]` values from the loaded configuration. These settings do not change your Codex account allowance or paid-overage safeguards. Lowering the conservation threshold permits more expensive models for longer and can consume allowance faster. Pause must be at or below checkpoint, checkpoint at or below priority-only, and priority-only at or below conservation.

## Queue a goal or a plan

On a live trusted-project profile, choose **+ New task → Objective** to submit a feature as
one job. Excude drafts a specification using read-only Codex access. Approve
it or request a revision in the task inspector. Approval queues the build in
the same task worktree. Excude runs the profile's checks and independent
review before handing back the changes. Use the existing staged verification
and explicit integration controls after review. If dispatch is paused, resume
it or dispatch the feature individually.

Choose **+ New task → Task** to queue one task. Provide role, priority, instructions, acceptance criteria and optional dependency IDs.

For more complex objectives:
1. Write a project brief with goals, constraints and acceptance criteria. The game brief template is available as a domain-specific example.
2. Finalize the product brief and creative direction before implementation.
3. Use the selected profile’s planner guidance where available. Ask the planner to emit the JSON structure in `examples/plan.json`.
4. Review the task graph, validate it, then import it while dispatch is paused.

```bash
python3 scripts/import_plan.py examples/plan.json
# After reviewing, and with the factory manually paused:
python3 scripts/import_plan.py examples/plan.json --queue
```

The example plan is intentionally small; it is not a complete project specification. Import is sequential with explicit approval, not an atomic transaction; on partial failure inspect printed IDs before continuing. If a task fails or is cancelled, dependencies remain waiting until manually resolved. The starter does not amend plans automatically.

## Manual dispatch

Select a queued task and choose **Dispatch this task** to start that task alone. The action works while dispatch is paused and preserves the pause setting. Dependencies must be completed, and quota, priority, model-routing and worker-capacity limits still apply. If the task needs rework after a failed attempt, request rework before dispatching it again.

## Control Excude from Codex

The repository includes a local stdio MCP bridge in `scripts/excude_mcp.py` and a project configuration in `.codex/config.toml`. Open this repository as a trusted Codex project and start a new session. The bridge connects to the dashboard at `127.0.0.1:8787`. It does not start the factory itself. Use `codex mcp list` to check whether the server is registered.

The bridge retains its task and dispatch tools and adds `list_registered_projects`, `draft_objective`, `inspect_objective_draft`, `submit_objective` and `objective_progress`. Objective calls resolve a project explicitly and send the project ID in `X-Excude-Project`; an ambiguous project name is rejected. Drafting does not submit or dispatch. Submission requires `approved: true`, revalidates the plan against the selected profile, stores it paused and is idempotent for an identical plan digest. It does not resume factory dispatch or approve integration. Resuming dispatch can start queued workers and consume allowance. The bridge deliberately has no merge, policy-change, shell-execution or approval tool.

The existing supported planner path prepares single-task feature briefs; it does not generate multi-task objective plans. Until that integration exists, `draft_objective` and the CLI clearly label a deterministic static template fallback. It builds two broadly scoped independent implementation tasks and a final verification task from the prompt. Review and refine that graph before approving it. The selected profile must supply allowed roles and every mandatory verification gate; invalid drafts expose blockers and cannot be submitted.

### Create a collaborative objective from Codex or a terminal

Start the multi-project overview from the factory checkout. This command does not start live workers:

```sh
cargo run -p software-factory -- --factory-only
```

Register the bridge with Codex CLI in another trusted Codex project (use the absolute path to this checkout):

```sh
codex mcp add excude -- python3 /path/to/software-factory/scripts/excude_mcp.py
codex mcp list
```

For the checkout's project-scoped MCP configuration, open it as a trusted Codex project and start a new session. The bridge connects to the running overview at `127.0.0.1:8787`.

Install the bundled `excude` skill for Codex CLI and Desktop using the native command:

```sh
excude skill install --user
```

Alternatively, install it for only the current Codex project at `.agents/skills/excude` with `excude skill install --project`. Start a new Codex session and invoke `$excude Build the standalone Arx session API with versioned events and cancellation.` The skill lists registered projects, drafts and shows the specification and graph, then asks for approval before calling `submit_objective`. Approval of the spec submits the objective paused; it does not start agents.

Install the named native CLI from the factory checkout:

```sh
cargo install --path crates/factory --bin excude --locked
```

The CLI uses the existing Rust orchestration code and the running loopback overview API:

```sh
excude config init --factory-root "$PWD" --factory-config config/local.toml
excude config show
excude overview start --live
excude projects list
excude objective create "Build the standalone Arx session API with versioned events and cancellation." --project Arx
```

`config init` creates `~/.excude/config.yaml` as a pointer to the existing factory checkout and local TOML file. If `config/local.toml` exists under the selected factory root, it is picked automatically; otherwise it uses `config/factory.toml`. With this global config present, the CLI uses that checkout from any working directory. `config set factory-config config/local.toml` switches the selected local config; `config set factory-root PATH` changes the checkout. `--config PATH` on a command explicitly bypasses the global selection for that command. The global YAML file stores paths only; provider, project, profile and budget settings remain in the selected local TOML config.

`overview start` runs the factory-only multi-project overview in the foreground. `--live` is required to use live Codex mode, and the selected TOML must already have `provider.mode = "codex"`; dispatch still starts paused. Register projects through the dashboard, then `projects list` to get their IDs and profiles. If the local API cannot be reached, `projects list` reads the SQLite registry read-only and reports `factory_unreachable` (the profile and repository are unavailable offline). This fallback does not initialize a registry; start the overview once if no registry exists yet. Task and objective operations still require the running API. Objective creation resolves the selected project explicitly, displays the static fallback specification and asks for the exact word `submit`. Use a numeric project ID if a name is ambiguous. To draft a detailed prompt from a file without submission:

When starting with a non-default config, pass the same `--config PATH` to `projects list`, `task create`, and both objective commands so they connect to that config's API port.

```sh
excude objective create --prompt-file ./arx-objective.md --project Arx --dry-run --json
```

After reviewing that output, repeat the same prompt and options with `--submit` to create it paused. Other objective bounds are `--title`, `--max-workers`, `--max-followups` and `--max-depth`. Follow-up limits default to zero. Bounds and roles are checked against the selected project's profile.

```sh
excude objective create --prompt-file ./arx-objective.md --project Arx --submit --json
```

Excude already supports a fixed multi-task objective graph with dependencies and parallel ready tasks. To submit a deliberately decomposed graph, put the version 1 plan shape from [Live objective execution](docs/LIVE-OBJECTIVE-EXECUTION.md) in a file and use:

```sh
excude objective submit --project Arx --plan-file ./arx-plan.json
```

The factory validates the selected project repository, roles, dependency graph, attempt/worker/follow-up bounds, mandatory verification and the final convergence task before storing it paused. `objective create` currently uses a broad static fallback because the existing planner does not yet generate multi-task plans from prose.

Create an ordinary task with required role and acceptance criteria. The command asks for confirmation because an unpaused factory can dispatch it as soon as it is submitted:

```sh
excude task create --project Arx --title "Document session cancellation" --role native --objective "Document the API cancellation behavior." --acceptance "The docs match the implemented API and configured checks pass." --priority 1
```

Use `--dry-run` to inspect the exact task request or `--submit` to confirm in a non-interactive terminal. Dependencies can be listed as comma-separated task IDs with `--depends-on 12,13`.

Install the bundled skill from the factory checkout with `excude skill install --user`, or install it for the current project with `excude skill install --project`. An existing different skill file is preserved unless `--force` is supplied. Start a new Codex session after installation.

Review the created objective in **Objectives** or ask `$excude check objective 19 in Arx`; the MCP status call is `objective_progress` with the project and objective ID. The objective remains paused until separately resumed. Final task review and integration still use the existing human approval path.

If the command loses its connection while submitting, rerun the same command with the identical prompt and options. The factory keys fixed-plan imports by a canonical plan digest and returns the existing objective ID on a retry. If prompt or limits changed, inspect the Objectives list first instead of treating it as the same request. A failed or unavailable factory produces an error; restart or reconnect to the existing overview and retry.

If using another trusted Codex project, register the bridge with `codex mcp add excude -- python3 /absolute/path/to/software-factory/scripts/excude_mcp.py`. Replace the path with your checkout. This adds a Codex configuration entry for that CLI installation. For a different local port, append `--port PORT` to the Python arguments and keep the dashboard on loopback.

This is a local Codex integration. Connecting the hosted ChatGPT app directly would require a separately secured remote integration. Do not expose the unauthenticated dashboard to the internet.

## Verify a stopped task on the host

The task inspector offers **Run host verification** for stopped tasks with a worktree. After confirmation, Excude runs the trusted profile's applicable gates in a disposable checkout using host privileges. Browser gates can install dependencies and launch the project's browser tests. Results record the gates that passed or the failure, elapsed time and a source fingerprint. Editing the task makes prior evidence stale. Verification does not approve, merge or dispatch the task.

Install the project's browser dependencies and browser runtime as required by its gate configuration. Host execution can still fail due to missing dependencies, OS permissions or browser crashes. Inspect the recorded failure and the project gate before retrying. The runner does not currently retain screenshots or Playwright traces from its disposable checkout.

## Task message board

Select a task to read its message board and post a note, decision or answer. Successful worker stages publish handoffs automatically. A planner that requests a human decision posts a question and leaves the task blocked. Answer it on the board, then use the existing retry control after inspecting the task.

Messages are stored per task in SQLite. Each new Codex stage receives up to 12 recent messages within a 12,000-character context budget. Messages posted during a running turn reach the next stage or retry. The board does not interrupt turns or initiate retries automatically. Agent handoffs are summaries from the stage output, and may be truncated to 4,000 characters. Avoid posting credentials or sensitive data.

When a task is blocked for a human decision, use **Provide decision** in the inspector. Record the specific choice or requested changes and queue continuation. Excude passes the decision to subsequent stages. Queuing may start work immediately when dispatch is enabled. This action does not merge the task or approve its eventual implementation.

## Lessons

Open **Lessons** beside **New task** to search findings, inspect their evidence, edit them, or retire them. Each entry records the expected and actual outcomes, the suspected or confirmed cause, and advice for next time. Operators can add lessons and record helpful or unhelpful feedback.

An independent reviewer may propose a structured lesson with its verdict. Proposals are available to later stages of the same task. Activate a proposal to share it across tasks in this factory database. Retired lessons are excluded. The factory records which stages received each lesson and uses role, task text, recency and feedback to rank candidates. At most four lessons and 4,000 characters are added to a stage prompt. The context is advisory and current task requirements take precedence.

Feedback records an operator judgment. Usage alone does not establish that a lesson caused a successful outcome. Reviewers may omit proposals when evidence is insufficient. Lessons do not change code, project guidance, permissions or dispatch settings.

## Live workflow

Open **Workflow** in the header to see task dependencies and status. Select a task to inspect recorded research, brief, builder, host checks and review stages. The attempt selector separates rework runs, and **Open inspector** returns to the task controls and documents.

The graph updates with the dashboard. Running indicators respect reduced-motion preferences. Stage history is available for runs recorded after this feature was installed, with older host gate events shown when available. The view displays factory stages and does not infer individual Codex subagents from tool calls.

The live activity feed shows recent events for the selected task or all tasks. Command and tool starts appear when Codex reports them, and command details can be expanded. The feed updates automatically and does not stream private reasoning or command output.

## Approval and integration (live)

Each task has an isolated worktree under `.factory/codex/worktrees/task-ID`, on `factory/task-ID`. Inspect the documents, changed files and patch in the dashboard. **Run staged verification** checks a disposable merge and leaves the task in review with `main` unchanged. After a successful staged check and human review, **Integrate verified tree** rechecks the same tree, merges it into `main` and removes the task worktree. Re-running staged verification repeats the configured gates. The branch remains available in Git. Only explicit operator action triggers integration.

The project checkout must be on `main` with no tracked changes. Excude checks worktree ownership and preflights merge conflicts. If a merge or verification fails, it retains the worktree and reports the error. A failed post-merge check can leave the merge on `main`; inspect the activity and fix the failure before retrying. Excude never pushes or publishes. Dispatch can remain paused during approval.

For manual recovery, inspect the task branch, worktree and project status before taking further action. A repeated approval can continue after a successful merge or cleanup.

## Host gate evidence

Configured gates run on the host before independent review. The reviewer receives the names of gates that actually passed for the current attempt. A gate can specify `when_exists` to run only when a project-relative file exists. Skipped gates do not count as evidence.

The game profile runs browser smoke dependency installation, build and smoke checks for gameplay tasks when the smoke script exists. These commands execute project code with the host user's privileges. Review the profile and project before enabling live execution. Browser availability and network access remain host prerequisites.

## Independent review tests

The reviewer runs in a disposable Git checkout with workspace-write permissions. It can run tests and write temporary output in `.excude-review-tmp`. Excude copies tracked and untracked task files and available ignored `node_modules` directories into the checkout. Dependency copies are limited to 1 GiB.

The reviewer is instructed to leave source files unchanged. Excude checks the copied source against the task worktree afterward and rejects reviews with source changes or new non-ignored files. The original worktree remains the source of truth. The disposable checkout is removed after review. Tests may still need locally available dependencies and tools, and sandbox network restrictions can prevent installation.

The game profile permits up to three builder/reviewer attempts. Actionable `changes` verdicts are queued automatically while both the review budget and model ladder permit another attempt. A previously blocked task can use **Continue review loop** after a profile update if an attempt remains. This preserves the attempt count and findings. Human decisions and infrastructure blockers still require operator attention. Model escalation can consume more allowance, and normal quota checks still apply.

## Quality gates / profiles

Profiles define roles, contracts and quality gates for a project. The included native, web and game profiles show how to configure different workloads. Gate programs and arguments are defined in the trusted local profile. Browser installation needs registry access. Enabling local gate programs executes their repository scripts with your user's privileges; review them first, and use an isolated build environment for untrusted changes.

Optional external tools and benchmark hardware must be installed and authorized separately.

## Source map

```
crates/factory/src/
  config.rs      Typed configuration and model ladder
  db.rs          Task persistence, state transitions and event log
  quota.rs       Codex read-only JSON-RPC probe and quota policy
  workspace.rs   Git worktree management and integration guard
  provider.rs    Mock / Codex worker and gate runner
  main.rs        Scheduler, local HTTP API, service lifecycle
config/         Default mock + live settings
profiles/       Reusable project domain contracts
ui/             Responsive dashboard and offline preview
scripts/        Plan importer (validate before queue)
docs/           Architecture and acceptance/verification notes
examples/       Example brief and bounded plan
tests/          UI and plan-import smoke tests
```

## Verification and limitations

Excude is a local-first scaffold. Rust checks, mock-service integration tests, plan validation and dashboard logic tests are available in CI. See [Verification](docs/VERIFICATION.md) for the latest local results.

Live execution requires a compatible Codex CLI, account access and locally configured model IDs. Review project gate scripts before enabling live mode. Process-tree termination, autonomous planning, external asset generation and GPU profiling remain limited or unimplemented. Keep concurrency conservative and inspect integration failures before retrying.

## Contributing and security

See the [Changelog](CHANGELOG.md) for recent changes, [Contributing](CONTRIBUTING.md) for development checks, [Security](SECURITY.md) for reporting and deployment precautions, and [LICENSE](LICENSE) for the MIT license.

## Objective delivery (mock only)

In the dashboard, open **Objectives → Submit a fixture objective**. Review or clarify the specification, then approve its current revision. With dispatch resumed, Excude validates the two-task plan, corrects a deliberately incomplete candidate, and incorporates each verified commit into a disposable objective branch before releasing dependent work. The handoff links each acceptance criterion to evidence on the combined revision. Accept or reject that revision from **Objectives**.

This is a fixed counter fixture for the default mock profile. It uses synthetic workers and Git content checks inside `.factory/mock/objective-fixtures/` or the equivalent directory for the configured namespace. Your configured project repository is outside the fixture. See [fixture operation and recovery](examples/trusted-objective/README.md).

The [implementation plan and verification](docs/BOUNDED-AUTONOMY-PLAN.md) describe objective contracts, synthetic follow-ups and the dashboard. Run `cargo build` followed by `python3 scripts/evaluate_autonomy_mock.py` for an isolated comparison. Synthetic fixture objectives and generated follow-up proposals remain mock-only.

Live fixed-plan objectives use the existing development-mode Codex worker.
Import an operator-approved dependency graph from the Objectives view, resume
dispatch, inspect real task verification and independent review, then make a
separate final integration decision. This has the same trusted-project limits
as existing live Codex tasks; the project registry and worktrees are not a
worker security boundary. The separate [objective preflight](docs/LIVE-OBJECTIVE-EXECUTION.md)
remains diagnostic and does not qualify a hardened execution backend. Arx is
not required by this factory workflow.

The [trusted worker boundary report](docs/TRUSTED-WORKER-BOUNDARY.md) records
the implemented protocol checks, failed native probe and remaining live blockers.


[Disposable VM qualification](docs/VM-QUALIFICATION.md) documents the synthetic-only Apple Virtualization lab and its limits.


### Objective statistics

The Objectives workspace shows elapsed wall time since creation, recorded time
waiting for specification or final acceptance, correctness and security review
calls, additional task attempts, and available Codex token totals. Combined
agent time sums individual invocations and can exceed wall time when workers
run in parallel. Cached input and reasoning output are subsets of their
respective totals. Token totals include only completed turns that reported
usage. Older or interrupted runs may have missing telemetry. Approval waits
are calculated from recorded lifecycle events at one-second resolution.
