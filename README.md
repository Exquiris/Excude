# Excude · Software Factory

<img src="assets/excude-mark.svg" width="96" height="96" alt="Excude logo">

A local-first, Rust-based **starter scaffold** for budget-aware agentic software development, with a browser dashboard and reusable project profiles.

**Safe by default:** mock mode performs no inference, spends no credits, and does not touch a project repository. The static dashboard preview also needs no server. Live mode is explicitly opt-in and starts with dispatch paused.

## Try the UI right now (no setup)

Open `ui/index.html` directly in a modern browser. The self-contained preview runs entirely in the tab, with fictional tasks, quota sliders and working task controls. Preview data is in memory and resets on reload. It is not connected to Codex or SQLite.

## Run the Rust factory on your Mac

Hardware needs depend on the projects and checks you run. The scheduler is lightweight, while concurrent workers, builds and browser tests can consume more resources. Start with one or two workers and adjust after monitoring memory and CPU usage. There is no fixed unified-memory requirement.

Requirements:
- A recent stable Rust toolchain (Cargo, rustc): https://rustup.rs/
- macOS command line tools (`xcode-select --install` if needed), Git
- Codex CLI only for live mode: https://developers.openai.com/codex/cli/
- Python 3 only for plan import; no Node dependency for the dashboard itself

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
3. Copy `config/factory.toml` to `config/local.toml`. Set `provider.mode = "codex"`, adjust `project.repo` and replace the sample Luna/Sol/Astra model identifiers with the exact IDs accessible to your account. Lower `budget.max_concurrent_agents` to 2 initially. Confirm purchased-credit and allowance behavior in account settings; the factory's readout is a conservative dispatch guard, not a hard payment cap.
4. Start the separate live database in paused state:

```bash
cargo run -p software-factory -- --config config/local.toml --live
```

5. Inspect usage. If the app-server quota probe fails or provides no usable windows, the factory stops dispatching. Do not bypass that check. Check your Codex version/login, or use mock mode.
6. Queue a small task (e.g. propose an architecture ADR) with explicit acceptance criteria. Resume dispatch. Review the result and actual local files before doing anything else.

Worker processes use the local Codex CLI's `workspace-write` mode and no approval prompts. No `danger-full-access` flags are used. Codex still runs code inside your development environment, so only use repos, MCP servers and local config you trust. Live mode is not a hardened multi-tenant service. Keep the dashboard on loopback; don't port forward it or expose it to untrusted users. Do not run it on your machine with sensitive work data without considering isolation/sandbox boundaries.

## Queue a goal or a plan

Use the **New task** button for one task. Provide role, priority, objective, acceptance and optional dependency IDs.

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

## Approval and integration (live)

Each task has an isolated worktree under `.factory/codex/worktrees/task-ID`, on `factory/task-ID`. Inspect the documents, changed files and patch in the dashboard. **Approve and merge** asks for confirmation, then commits the task changes, merges the branch into the checked-out project `main`, runs the configured gates on that checkout, and removes the task worktree after verification. The branch remains available in Git. Only explicit operator approval triggers this flow.

The project checkout must be on `main` with no tracked changes. Excude checks worktree ownership and preflights merge conflicts. If a merge or verification fails, it retains the worktree and reports the error. A failed post-merge check can leave the merge on `main`; inspect the activity and fix the failure before retrying. Excude never pushes or publishes. Dispatch can remain paused during approval.

For manual recovery, inspect the task branch, worktree and project status before taking further action. A repeated approval can continue after a successful merge or cleanup.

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

See [Contributing](CONTRIBUTING.md) for development checks, [Security](SECURITY.md) for reporting and deployment precautions, and [LICENSE](LICENSE) for the MIT license.
