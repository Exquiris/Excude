# Security discovery operations

## Scope and status

The security profile is mock-only. The factory's existing Codex adapter,
worktrees and local HTTP API do not provide a verified security boundary.
The Runwrit pack is currently documentation without Git metadata. No live
agent, runtime experiment, installation, paid inference or production task was
started. A mock result is not evidence that a discovery task was performed.

## Profile and workflow sources

[Security profile](../profiles/security/profile.toml) assigns roles and
model tiers, read-only roles, mandatory verification roles and approval-only
roles. Existing game, web and native profiles retain their defaults. Model
identifiers remain in the operator configuration. Tier routing is a resource
preference and does not authorize security decisions.

The profile reads only the configured SKILL.md files as text and supplies
the selected guidance to the worker prompt. It never runs skill scripts.
The independently maintained Engineering Guard checkout inspected was
commit `d5b36b8d9636c9252cab4a15dd7bdc2a0d10f236`. The paths point to the
sibling checkout. Review changed files before use. These source hashes are
recorded for review. Phase 2 pins the loaded revision and file digests for the
running process and binds them to the execution manifest.

| Skill | SHA-256 |
|---|---|
| research | ffc865eb621f665cfac8e7ccb96c797642058950489118041fcb355058f53c02 |
| align | a816d535f9312128ed5d267f1c651d34479959519f91a38f63a3058a6838b44e |
| implement | 0c305785cebd87915f397683938ec78f6b72a325c72b5079a1e48d1314826b31 |
| testing | 28cbcfd5e10391c65538bc1519378ced8ec68c2721a88e11609e0626541df1d4 |
| verify | 8731df2b776d150442f5a03af9a225e14c986d57c9b20d42f2ab13f5a1fb4460 |
| security | 9575a4c85247c58343106dfe8f65f4499225b40f40a6eb4db82c59c381d9c037 |
| stride | f5f2c4336d785b47f8ee96916e719f8096644c4482e30e453baaeba43313006c |

## Mock walkthrough

From the factory root, validate the plan first.

```sh
python3 scripts/import_plan.py ../agent-security-control-plane/discovery-plan.v1.json
cargo run --locked -- --config config/runwrit-discovery.toml
```

The new namespace starts paused in `.factory/mock/runwrit-discovery`.
Use the local dashboard to confirm mock mode and paused dispatch. In a second
terminal, queue the plan only after reviewing it.

```sh
python3 scripts/import_plan.py ../agent-security-control-plane/discovery-plan.v1.json --queue
```

The importer checks dependencies, input paths, workflow and starting tier
against the active profile. Type YES only to queue the plan. A partial import
reports created IDs and must be reconciled before retry. The scope checkpoint
must receive a recorded decision before dependent tasks can run. Approve
simulated results and the final checkpoint only for the mock walkthrough.
Pause dispatch when finished and stop the server. The API also accepts
`POST /api/tasks/{id}/action` with `{"action":"approve","feedback":"..."}`
for a queued approval role whose prerequisites are complete.

## Before any live use

The profile deliberately sets `mock_only = true`. Do not remove that flag
to work around a failure. An independent human review must establish the
execution boundary, trusted verification commands, authenticated approvals,
source revision handling, isolated Git project and supported Codex behavior.
Any live inference, spend, installation or security experiment needs separate
owner authorization. The required verification roles need unconditional,
operator-reviewed gates. Merely configuring a gate does not establish that it
covers the relevant security property.

## Remaining limits

Approval decisions use a local HTTP API and are not bound to a verified human
identity or document digest. Local processes can impersonate an operator.
The existing runtime can execute configured gates with host permissions.
Read-only roles request the Codex read-only mode, whose enforcement was
not tested. A separate verification task does not prove independence.
Cancellation of running workers and descendant termination remain unsupported.
Recovery marks running tasks interrupted and requires inspection for surviving
processes. Existing logs may contain sensitive text and lack comprehensive
redaction or retention controls. Integration can modify main before its
verification completes. No live security readiness is claimed.

## Phase 2

Read the [manifest and backend contract](SECURITY-PHASE-2-CONTRACT.md),
[decisions](decisions-phase-2.md) and
[verification report](SECURITY-FACTORY-VERIFICATION.md).
The profile now assigns Guard Security and STRIDE together to security review.
STRIDE is a whole-repository review. Its persistent register needs an
operator-approved destination before any live use.

The mock importer requires the complete graph to match the configured source.
Changes to declared inputs revoke workflow decisions. Start a fresh isolated
namespace after review. Do not edit the database to revive approvals.
Security verification never invokes host gates. Local approvals are unverified
workflow actions. Live execution remains disabled.
