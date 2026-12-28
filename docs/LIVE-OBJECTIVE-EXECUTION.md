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

The command reads configuration, the draft and Git HEAD. It validates the
repository path, role allowlist, approval-only roles, bounded worker/attempt/
time values, verification requirements and the dependency DAG. It reports
ordered tasks, initial model tiers, configured unconditional gates and a
SHA-256 draft digest. It does not start the server, a worker, a gate, or an
approval. A valid draft exits nonzero because execution remains blocked.
Malformed plans also exit nonzero. The digest is a correspondence check
and does not authenticate an operator. Git HEAD does not cover uncommitted or
untracked files. This is not an immutable execution snapshot.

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
a stable draft digest, blocked execution, dependency-cycle rejection and
role rejection. Rust tests cover nonblocking rejection and amendment recovery.
Lesson instrumentation remains unchanged.
