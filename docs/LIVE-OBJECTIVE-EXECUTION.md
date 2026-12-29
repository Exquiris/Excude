# Live objective execution — prerequisite and current boundary

## Delivered

The existing mock objective lifecycle now treats rejected and duplicate
proposals as nonblocking unless a separate runtime blocker remains open.
Mock objectives can be paused or escalated, amended with a reason and expected
contract revision, and resumed without discarding completed tasks. Historical
contracts and rejected proposals remain inspectable. A selected rejected
proposal can be reconsidered under the amended contract. An amendment is
available only when no workers are running. Local API identity remains
unverified and this mechanism remains mock-only.

The dashboard reports running workers and pending stops. Pause stops new
dispatch. Cancellation and deadline expiry prevent further scheduling and
discard returning mock results. They do not terminate an active process.
There is no live process termination guarantee.

## Read-only preflight

Run from the factory root with a configuration pointing at the intended Git
repository and profile.

```sh
cargo build
cargo run -- --config config/factory.toml --check-objective-plan /absolute/path/plan.json
```

The command validates the repository, roles, budgets, verification requirements
and dependency graph. It reads the committed tree pinned at Git HEAD, with
regular file bytes and executable modes preserved. It reports the tree and
snapshot digest alongside the task order, model tiers, gates and draft digest.
The snapshot excludes changes in the index and working directory and excludes
untracked files. Unsupported paths, symlinks, submodules, missing blobs and
oversized trees produce a source snapshot error. Git capture needs Git with
`--no-lazy-fetch` support.

Plan preflight starts no VM, worker, gate or approval. A valid draft still
exits nonzero because live execution remains blocked. The digest identifies
the draft input. It grants no authority.

Example plan shape, with the repository replaced by the exact configured
absolute repository path.

```json
{
  "version": 1,
  "title": "Synthetic objective",
  "repository": "/absolute/path/to/disposable-repo",
  "max_workers": 2,
  "max_attempts": 2,
  "timeout_secs": 600,
  "tasks": [
    {"key":"build","title":"Build","role":"native",
     "objective":"Update the fixture","acceptance":"Fixture is updated"},
    {"key":"verify","title":"Verify","role":"qa",
     "objective":"Check the fixture","acceptance":"Checks pass","depends_on":["build"]}
  ]
}
```

The profile determines allowed roles and gates. A plan cannot supply shell
commands or authorize permissions. The check does not grant authority or queue
tasks.

## Verify source transfer to the VM

With the existing signed launcher and pinned Debian inputs in
`target/vm-qualification/`, add `--verify-vm-input` to the plan check.

```sh
cargo run -- --config config/factory.toml --check-objective-plan /absolute/path/plan.json --verify-vm-input
```

This explicitly boots the networkless Apple Virtualization guest with the
captured committed source in a temporary RAM-backed directory. The guest
checks file bytes and executable modes. Excude verifies the result against the
source commit and digest and requires a confirmed launcher stop. A successful
transfer exits zero and reports `execution_ready: false`. Only the verifier
runs in the guest. Provider sessions, protected approvals, project commands
and returned changes are outside this input check.
[VM prerequisites](VM-QUALIFICATION.md#reproduction)

## Verify the Codex guest executor

The `--verify-vm-executor` plan flag runs the actual Codex 0.180.0 executor
inside the networkless guest. It checks that the executor runs a fixed command
over stdio, returns the expected bytes, and reports the exit of a cancelled
process. A second guest is used to check that the host Codex App Server opens
an ephemeral thread attached solely to that environment and shuts it down.
The App Server uses a disposable Codex home with local execution, apps,
hooks and plugins disabled. It starts no inference turn.

Use the same VM prerequisites as the source-transfer check. Put the
[official ARM64 Linux executor archive](https://github.com/openai/codex/releases/tag/rust-v0.180.0)
`codex-exec-server-aarch64-unknown-linux-musl.tar.gz` in
`target/vm-qualification/`. Excude verifies the pinned archive SHA-256 before
loading it. The host check also requires Codex CLI 0.180.0.

```sh
cargo run -- --config config/factory.toml --check-objective-plan /absolute/path/plan.json --verify-vm-executor
```

The check proves the pinned executor and host connection for the diagnostic.
Authenticated model turns, a project build image, protected approvals, and
return and verification of model-produced changes remain separate prerequisites.

## Stage a returned candidate for review

An operator can stage a local returned change set in a new private bare
repository. The plan must declare an explicit `write_paths` allowlist. The
return file supplies its version, draft digest, base revision and snapshot
digest. Each change supplies `path`, `previous_sha256` (null for an addition),
`content` (UTF-8), and `sha256`. The command validates the previous and
returned bytes and rejects changes outside the allowlist.

```sh
cargo run -- --config config/factory.toml --stage-objective-candidate /absolute/path/plan.json /absolute/path/return.json /absolute/path/new-review-directory
```

The command shows the plan scope and candidate digest and opens a native
macOS device-owner approval prompt for that exact staging operation. On
approval it reconstitutes the committed Git base, verifies the private
candidate tree, and publishes its `base` and `review` refs together. The
checkout and its refs are outside this operation. Inspect the diff with
`git --git-dir /absolute/path/new-review-directory/review.git diff base review`.
The receipt distinguishes committed content verification from project tests.
Native approval for this operation grants no authority to start inference or
integrate into the source repository.

## Security boundary

The current loopback API checks Host and Origin. A local process can forge
both. It exposes task actions and budget controls without authenticating a
human. Codex is launched with workspace-write or read-only and approval policy
never. No backend conformance evidence establishes that its worker cannot
reach or modify the control plane. A separate Git worktree and reviewer copy
do not establish containment. Host gates execute configured programs outside
the worker boundary. Current legacy integration has separate staged
verification and integration actions.

The live preflight therefore always blocks. Existing legacy live execution is
unchanged. Security profiles remain mock-only. No live worker-generated
proposals or automatic integration are enabled.

## Smallest next increment

Use an independently reviewed runtime boundary that denies worker access to
factory state and control endpoints, authenticates each execution and binds
events to a task and immutable full-tree snapshot. Establish operator
authorization and revocation outside worker control. Enforce budgets,
timeouts and process-tree termination at that boundary. Bind verification and
review to the resulting artifact digest and policy revision. Review host gate
authority and assemble dependent task outputs in a disposable objective
workspace without modifying the source checkout. Reject missing capabilities
and stale evidence. A CLI alone running under the same unrestricted account
cannot supply these guarantees.

After review and explicit live authorization, test a disposable repository
with a two-task dependency graph and a deterministic acceptance suite. Force
one review correction, measure invocations, tokens where available, elapsed
time and interventions, and verify the resulting tree and evidence. Test
attempted control API access, stale evidence, unauthorized task creation and
cancellation before accepting the objective. Require a final human decision
for integration. This experiment has not been run.

## Verification

Run `cargo build` and `python3 scripts/test_objective_preflight.py` to exercise
the preflight with a disposable synthetic Git repository. The test verifies
committed content and modes, exclusion of working-directory edits, blocked
execution, and rejection of unsupported symlinks, dependency cycles and roles. Rust tests cover nonblocking rejection and amendment recovery.
Lesson instrumentation remains unchanged.
