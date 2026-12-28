# Lab implementation status

## Observe execution blocker

Runwrit discovery and Observe both benefit from a qualified execution backend in Excude. Runwrit research does not implement this backend. Observe's task plan can be validated and imported while dispatch remains blocked.

The bounded artifact-return validator in `boundary.rs` now checks a returned change set against the exact execution binding, base snapshot, allowed paths, previous content hashes and new content hashes. It produces an in-memory snapshot and never writes to a checkout. The initial slice supports file additions and replacements only. Deletions, links, mode changes and safe filesystem materialization remain unsupported.

The next attended pilot needs an independently protected approval authority, an isolated repository transfer and verification adapter, a supported Codex route with an explicitly approved account, data scope, usage window and spend ceiling, and independently witnessed cancellation and cleanup. A local approval token or synthetic receipt cannot establish these controls. No live pilot or Observe worker has been started. Keep the security profile mock-only until the specific backend is qualified and reviewed.

Work currently happens in the Excude source checkout. No background implementation worker or lab job is running. The research dashboard on port 8794 contains the completed design tasks.

| Slice | Status | How to inspect |
|---|---|---|
| Manifest shape and bounds | Implemented, offline | [Manifest guide](LAB-MANIFEST-CHECK.md) |
| Lifecycle and synthetic stop evidence | Implemented, synthetic | `cargo run --locked --offline -- --demo-lab-controller` |
| Durable evidence storage and retention | Implemented, synthetic | `cargo test -p software-factory lab_evidence --locked --offline` |
| Read-only VM adapter preflight | Implemented, report-only | `cargo run --locked --offline -- --check-vm-preflight` |
| Protected approval interface and synthetic VM adapter contract | Implemented, synthetic contract only | `cargo test -p software-factory lab_authority --locked --offline` |
| Qualification and cleanup verification | Implemented, synthetic report-only | `cargo test -p software-factory lab_qualification --locked --offline` |
| Read-only lab dashboard | Implemented, report-backed synthetic | `GET /api/lab/dashboard` and the Synthetic lab status panel |
| Dashboard scheduling | Disabled | No lab dispatch route or control is connected |

Run `cargo test --workspace --locked --offline` from the factory root to check the implemented slices. The VM preflight reads the saved qualification and factory-task reports, checks the pinned kernel and base initrd, fixed result artifact, qualification checks, and recomputed manifest/evidence binding. It rebuilds the expected manifest digest from the current fixture source, launcher, config and profile, so it can validate the existing report format without an embedded manifest object. It starts no VM, runs no guest code and writes no files. This check is report consistency only and does not independently establish containment or authorize dispatch. The evidence store atomically persists exact checked manifest bytes and synthetic stop evidence under a digest-derived filename, verifies stored integrity on read, and expires or prunes records using the manifest's retention limit. It preserves malformed records for inspection. The store is not connected to dispatch or any platform adapter. The demo prints simulated state transitions and reports zero processes launched. It provides no containment or authorization evidence.

The qualification verifier binds a report to the checked manifest and run. It
requires every declared witness exactly once, checks each resource is owned by
the run, requires process-tree absence, route revocation and complete
termination evidence, and requires a successful cleanup record for every
owned resource with no unknown cleanup targets. Missing, mismatched or failed
observations produce a quarantined result with reasons. The read-only
`--check-lab-cleanup MANIFEST.json REPORT.json` command exits unsuccessfully
for quarantined reports. This evidence is synthetic and cannot authorize
dispatch or establish real resource ownership or termination. No cleanup
action is performed by the verifier.

The approval contract binds a one-use decision to principal, task, manifest,
effect and policy revision. The authority interface checks the complete binding,
validity interval and replay state before returning an opaque verified approval.
Its in-memory implementation is synthetic test infrastructure and does not
authenticate an operator or protect state outside this process. The VM adapter
contract accepts only verified approvals, checks the binding again and rejects
requests marked live. Its synthetic implementation returns an explicit
non-dispatch receipt and launches no VM or process. No approval route is
connected to the dashboard or scheduler, and this interface does not authorize
live lab execution. Production identity, protected key storage, revocation and
atomic authority persistence remain unimplemented. The security profile
remains mock-only and live lab dispatch remains disabled.

The dashboard reads `target/vm-qualification/qualification.json`,
`factory-task-report.json`, the pinned kernel and initrd, and `result.txt`.
It reuses the read-only VM preflight to bind those files to the current fixture,
profile, configuration and synthetic evidence. Missing inputs are shown as
unavailable and invalid or mismatched inputs are quarantined. Cleanup is marked
partial when the saved launcher exit checks pass because no owned-resource
cleanup report is saved. Approval remains ungranted. The endpoint cannot start
a VM, approve work, or perform cleanup, and live dispatch remains disabled.
