# Trusted worker boundary — implementation and qualification

27 December 2026. This is a historical security-boundary assessment. Its
statement that all live objective dispatch is blocked predates the fixed-plan
development workflow now described in [Live objective execution](LIVE-OBJECTIVE-EXECUTION.md).
That newer path uses the existing trusted-project Codex worker. It does not
qualify worker containment, protected approval identity, or the stronger
backend described by this assessment.

## Implemented

- `backend.rs` defines required security capabilities and fail-closed default
  operations for input transfer, artifact collection, deadlines and termination
  confirmation. Neither existing backend advertises security capabilities.
- `boundary.rs` correlates synthetic evidence to objective, task, runtime
  execution, manifest, revision, artifact and policy. A runtime-local ledger
  checks issued evidence, rejects changes and consumes receipts once. Synthetic
  evidence cannot authorize live work. The synthetic path persists binding
  metadata alongside evidence. This ledger is not a credential, signature or
  protection against a process able to modify factory memory or state.
- Objective plan preflight now reads a pinned committed Git tree and validates
  names, bytes, and executable modes against the bounded snapshot format. The
  optional networkless VM input check transfers those files and confirms the
  guest checked them and the launcher stopped. This covers source input and
  excludes uncommitted files, high-privilege operations, returned changes and
  worker qualification. [Objective source transfer](LIVE-OBJECTIVE-EXECUTION.md#verify-source-transfer-to-the-vm)
- The preflight backend does not advertise the security capabilities listed in
  `backend.rs`. The fixed-plan development workflow separately uses configured
  host gates through the same live Codex path as legacy tasks; those gates can
  execute repository-controlled code with host privileges.

## Authority assessment

The HTTP API is loopback-only with Host/Origin checks. A local process can
forge those headers. The database and CLI run as the same user as legacy
workers. The CLI and a local token alone cannot establish a protected human
approval or prevent direct database access. Runtime execution IDs in this
change are correlation identifiers only. There is no authenticated worker
channel or protected operator identity. No new operator credential is issued
or stored. Live worker isolation and operator authorization remain unsupported.

Existing host gates start configured programs with the worktree as the current
directory. A test or build can execute repository-controlled code with host
privileges. A reviewer checkout also does not contain that code. Future
objective verification must run inside the qualified boundary and return
artifact-bound evidence. Integration must remain a separately authorized
effect. Existing legacy gate execution is unsuitable for untrusted projects.

## Candidate assessment

| Candidate | Evidence and limits |
|---|---|
| macOS sandbox-exec | System launcher present. Synthetic positive control failed in this execution environment. No containment result. Not selected for production. |
| Nono v0.84.0 | Prior [native R1-N1 report](../../agent-security-control-plane/docs/discovery/12-r1-n1-native-conformance.md) observed direct-wrap file allow/deny only. The [pinned release](https://github.com/nolabs-ai/nono/releases/tag/v0.84.0) and [advisory](https://github.com/nolabs-ai/nono/security/advisories/GHSA-wjv5-93q3-xm73) require mode-specific review. No binary was on PATH for this run. Network, protected authority, Codex, artifact transfer and process termination remain unverified. |
| OpenShell | [Architecture documentation v0.1.14](https://docs.nvidia.com/openshell/v0.1.14/about/architecture) describes a supervisor and mediated networking. The [native macOS request](https://github.com/ai-openshell/openshell/issues/3956) is closed as not planned. No executable on PATH; no runtime test. A Linux guest needs separate qualification. |
| VM | [Apple Virtualization](https://developer.apple.com/documentation/virtualization) documents macOS and Linux guests. A disposable guest without host mounts is a candidate for stronger separation. Image provenance, credential brokerage, network policy, teardown and artifact import still require implementation and tests. |

Source documentation was reviewed on 27 December 2026. Vendor claims do not
establish factory conformance. The prior Nono experiment's authorization is not
reused for another candidate invocation. No installation or live inference ran.

## Native probe

`python3 -B scripts/probe_macos_boundary.py` uses the installed
`/usr/bin/sandbox-exec` with disposable synthetic files and a loopback
listener. Host macOS 26.7.3 build 25G342, Darwin 25.6.0 arm64.
The corrected positive control failed with exit -6 before workspace writing.
An earlier profile also failed at exec with exit 71. Negative checks were
therefore not established. No network, credential, cross-worker or process
termination guarantee can be inferred. The probe stops on positive-control
failure. The cause of the abort is unconfirmed. The profile was not broadened
to obtain a pass.

The process-group check in the probe is a limited benign descendant test.
It cannot establish containment of descendants that leave the group. No
surviving-process guarantee is advertised.

## Verification and remaining work

Rust tests exercise forged, stale, replayed and simulated evidence rejection,
snapshot identity and path validation, missing capabilities, and denial of
host gates for objective tasks. These are in-process checks. They do not
authenticate a human or enforce OS isolation. The existing local database
remains writable to its account.

The smallest viable next step is a separately reviewed disposable VM or
qualified upstream runtime with an independently protected controller.
Keep operator approval outside the guest, expose only a scoped session
channel, and deny host mounts and arbitrary network access. Test two concurrent
workers, credential and control sentinels, stale sessions, scoped artifact
imports, deadline and process-tree termination. Review the verification
boundary before allowing any repository test or build. Qualification must
record exact image, runtime, provider, OS and policy versions.

The [two-task fixture](../examples/trusted-objective/README.md) provides the
proposed first objective after qualification. It has not been run live.
Measure review correction, acceptance, invocation counts, elapsed time,
available token telemetry, evidence validity and operator interventions.
Final acceptance and integration remain separate.
