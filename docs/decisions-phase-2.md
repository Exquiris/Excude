# Security readiness decisions

## F-001 — Manifest correlation

Status proposed for owner review. Use versioned SHA-256 manifests and
content-addressed local snapshots. Bind decisions to the complete declared
input set and task ID. This invalidates more approvals than per-task dependency
tracking but keeps the first implementation conservative. Hashes cannot
establish safe content or identity. Review full-tree snapshot and retention
requirements before live use.

## F-002 — Execution boundary

Status proposed for owner review. Keep Forge responsible for scheduling and
use a capability-based backend contract. The synthetic adapter proves
orchestration behavior only. A Forge-owned sandbox would duplicate Runwrit
and expand the trusted computing base. The legacy Codex adapter has no verified
containment capability. Keep security execution mock-only until an independent
runtime passes conformance.

## F-003 — Approval authority

Status proposed for owner review. Record local API decisions as unverified
workflow decisions. Local tokens and model review cannot establish human
identity. Prefer a protected Runwrit approval channel with authenticated
principals and single-use, revision-bound decisions. A separate approval
service would add another trust root and operational burden. See the
[contract](SECURITY-PHASE-2-CONTRACT.md) for the proposed protocol.

## F-004 — Integration

Status proposed for owner review. Verify the prospective merge in a disposable
checkout and require a separate integration request for the same tree.
Verifying after merging exposes main to failed checks. A fully atomic protected
integration service would address concurrent writers but requires a separate
trust and ownership decision.

## F-005 — Evidence

Status proposed for owner review. Store bounded, attributed, revision-bound
records with explicit missing states and configurable retention. Keep
simulated evidence distinguishable. A signed external witness may be needed
for stronger audit assurance. Local SQLite and content hashes provide no
independent tamper resistance.
