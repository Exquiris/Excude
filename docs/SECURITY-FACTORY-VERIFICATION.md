# Security factory verification

## Historical phase 1 results

These results describe the earlier phase and are superseded for current code by the phase 2 results below.

Date 2026-12-27. Results apply to the current working tree and synthetic
copies. No live Codex inference, provider quota probe, candidate runtime
execution or production security experiment was performed.

## Environment

macOS 26.7.3 build 25G342, Darwin 25.6.0 arm64.
rustc 1.101.0 (4fe83d837), cargo 1.101.0 (6b5fa4792),
Clippy 0.1.101, rustfmt 1.12.0, Python 3.15.3, Node 26.15.1,
Git 2.98.0. Cargo used the checked-in lockfile and an offline copy of the
existing registry cache. JavaScript tests used the existing installed
dependencies copied into the fixture.

## Results

| Check | Result | Scope |
|---|---|---|
| `cargo fmt --all -- --check` | Pass | Formatting |
| `cargo check --workspace --locked --offline` | Pass | Compilation |
| `cargo clippy --workspace --all-targets --locked --offline -- -D warnings` | Pass | Lint |
| `cargo test --workspace --locked --offline` | 31 passed | Includes synthetic Git worktrees, mocked Codex, restart and checkpoint tests |
| `cargo build --locked --offline` | Pass | Local binary |
| `python3 -B -m unittest discover -s tests -p test_plan.py -v` | 7 passed | Legacy and versioned graph validation |
| `node --test ui/tests/*.test.cjs` | 8 passed | DOM preview, checkpoint and rendering |
| `node tests/ui-smoke.cjs` | Pass | Offline preview |
| `FACTORY_MOCK_BINARY=<built binary> python3 -B -m unittest discover -s tests -p test_discovery_mock.py -v` | 1 passed | Real local mock service, importer, premature dispatch denial, premature approval denial, simulated review and final pause |

The Rust and offline tests ran in a temporary copy using macOS sandbox-exec,
a clean environment, denied network and denied home access except the Rust
toolchain. The mock service test used a separate sandbox profile permitting
localhost networking. Git used a temporary home and disabled global/system
configuration. No claim is made that this test harness proves containment.
The first fixture lacked embedded UI assets and initially failed to compile.
An early checkpoint test also failed because its parent had not been claimed.
Both were corrected and the final checks above passed.

For reproduction, use a disposable copy of the factory source, the Runwrit
pack and a synthetic Guard fixture or reviewed Guard checkout. Preserve the
sibling directory layout for graph tests. Use a clean home, disable network
except loopback for the mock service test, and review build scripts and
commands before running them. Run the commands in the table from the factory
root. The mock test starts and terminates its own temporary server and never
uses an existing factory database.

## Coverage and unresolved decisions

- The graph has no production tasks. The mock test simulates human approval.
  It supplies no real discovery or containment evidence.
- Running-task cancellation, process-tree cleanup, identity-bound approvals,
  approval invalidation on changed documents, and verified host isolation remain
  unresolved. Queued cancellation and restart state are supported. Existing
  live cancellation is limited to non-running states.
- No live model routing, usage accounting, account entitlement, live worktree
  execution or security backend conformance was verified.
- Mandatory verification configuration is checked for live execution.
  A configured gate still requires independent review of its semantics.
- The owner must approve a synthetic lab and experiment scope, review the
  security profile and execution boundary, and decide scoped technical ADRs
  after discovery. Licence and redistribution clearance remain open.

## Owner decisions

1. Review the profile, Guard revision and source hashes, and approve the
   synthetic lab scope, resource limit and permitted activities.
2. Decide how to establish authenticated approval, isolated execution,
   revision-bound evidence and independently reviewed verification gates.
3. Separately authorize any tool installation, live inference or security
   experiment. Confirm the target Mac and disposable VM availability.
4. After discovery, accept or reject each technical ADR and decide whether
   to integrate, contribute upstream, build a narrow bundle or stop.

No performance baseline or before/after benchmark delta was measured.
The mock test duration is not a model or containment benchmark.

## Phase 2 verification

Date 2026-12-27. Same macOS 26.7.3 arm64 and tool versions recorded above.
The locked dependency set now includes [sha2 0.10.9](https://crates.io/crates/sha2/0.10.9). Tests ran in a disposable
copy with a clean home and offline Cargo. The mock service was restricted to
loopback. No live inference, security runtime, or production execution ran.

| Check | Result |
|---|---|
| `cargo fmt --all -- --check` | Pass |
| `cargo check --workspace --locked --offline` | Pass |
| `cargo clippy --workspace --all-targets --locked --offline -- -D warnings` | Pass |
| `cargo test --workspace --locked --offline` | 37 passed |
| `cargo build --locked --offline` | Pass |
| `python3 -B -m unittest discover -s tests -p test_plan.py -v` | 7 passed |
| `node --test ui/tests/*.test.cjs` | 8 passed |
| `node tests/ui-smoke.cjs` | Pass |
| `FACTORY_MOCK_BINARY=<built binary> python3 -B -m unittest discover -s tests -p test_discovery_mock.py -v` | 3 passed |

The mock service tests cover a full discovery workflow, changed skill,
document, graph and policy inputs, revocation after restoring original bytes,
and cancellation. Rust tests cover mismatched evidence, missing verification,
unsupported capabilities, interrupted state recovery, staged gate failure
and a successful staged merge in synthetic repositories. Existing profile
and provider tests remain passing.

The failed staged gate test confirms that main remains unchanged. The
integration action requires a matching staged identity and a separate request.
No live Codex integration was exercised. UI tests use DOM fixtures.

The initial phase 2 compilation and lint checks exposed implementation
errors, and a repeat-approval regression was fixed. The UI expectation was
updated for the two-step integration flow. Final checks passed.

## Phase 2 limits and owner decisions

- Security remains mock-only. No containment, authenticated human identity,
  independent review, live cancellation or real security guarantees were tested.
- Manifest snapshots cover declared inputs. They do not establish full-tree
  immutability or prevent concurrent filesystem writers. Snapshot storage is
  local, unencrypted and requires manual cleanup.
- Redaction is best effort. Legacy artifacts, process output and host gates
  require further review. Evidence retention does not yet prune snapshots.
- Legacy integration can race external Git writers. The local API is
  unauthenticated. A verified human decision cannot be inferred from it.
- Review [F-001 through F-005](decisions-phase-2.md). Align on the protected
  approval authority, full-tree snapshot handoff, runtime capability contract,
  independent verification and atomic integration before enabling live work.
- No performance baseline or benchmark delta was measured. Synthetic test
  durations do not establish runtime performance.
