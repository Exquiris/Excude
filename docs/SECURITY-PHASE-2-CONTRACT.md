# Security readiness phase 2

## Scope

Forge orchestrates tasks. Runwrit and a separately verified runtime will
eventually provide the execution boundary. The security profile remains
mock-only. Its manifest requirement also rejects live startup even if the
mock-only setting is removed. Legacy game, web and native profiles retain
their existing defaults.

## Execution manifest v1

The manifest is a JSON object defined by `manifest::Manifest`. SHA-256 is
computed over bytes for files and over the Rust serialized JSON for
structured values. Map order is stable and queued tasks are sorted by ID.
The fields are

- `version` identifies the schema.
- `project_revision` is the Git HEAD when the project has its own .git entry.
  A documentation pack without Git uses a declared-input snapshot digest.
  Neither identifier proves the entire working tree is clean.
- `graph_digest` covers the source graph bytes. `queued_graph_digest` covers
  task IDs, titles, roles, objectives, acceptance, priority and dependencies.
  The queued graph must also match the source graph.
- `profile_digest` and `config_digest` cover the configured files.
- `guard_revision` is Guard Git HEAD, or a selected-skill snapshot digest
  for a synthetic non-Git fixture. `skills` maps names to file digests.
- `documents` maps all declared project input paths to digests. This is
  deliberately conservative. A change invalidates all decisions for the run.
- `verification_policy_version` identifies the policy and
  `verification_policy_digest` binds the profile, configuration, selected
  skills, Guard revision and configured gates.

The manifest digest and task ID bind workflow decisions. Execution evidence
also binds the project revision. A changed or unavailable mandatory input
invalidates existing decisions. Restoring the original bytes does not restore
an invalidated decision. Start a new isolated namespace and import the reviewed
graph again to recover. Profile, configuration and Guard changes require a
restart and review.

The local `input-snapshots` directory stores content-addressed graph,
declared document, skill and manifest bytes. Files are created read-only and
checked by digest when reused. Configuration and profile contents are not
copied there. Use synthetic, reviewed inputs only. Snapshot storage is local
and is not encrypted or protected from the account owner. There is no automatic
snapshot garbage collection. Review references and delete the disposable
namespace when it is no longer needed.

Hashes establish correspondence and detect changes. They do not establish
safety, authorship or human approval. The synthetic backend consumes identity
metadata only. A future runtime must consume a verified immutable project
snapshot and the matching manifest, rather than reopen mutable source paths.
Git HEAD alone is insufficient for a live working tree. Snapshot provenance,
full-tree coverage and race-resistant handoff remain design requirements.

## Backend contract v1

`backend::ExecutionBackend` defines capability discovery, preflight, session
creation, execution, status, cancellation, exit status and evidence retrieval.
Sessions carry task, manifest and revision identity. Ordered events have
sequence and kind. Unsupported required capabilities fail preflight.

The synthetic backend advertises structured events, cancellation and evidence.
It never executes project code. Its verification evidence is marked simulated
and its independent review is explicitly missing. The legacy Codex adapter
advertises no verified capabilities through this contract. Existing legacy
execution remains available for non-security profiles under its existing
operator controls. It cannot satisfy the security contract.

The evidence record contains version, task ID, manifest digest, revision,
kind, source, status, simulation flag and bounded detail. The database rejects
mismatched task, manifest or revision. Worker reports, deterministic checks,
independent review and workflow acceptance remain separate. Evidence retention
is configured by `evidence_retention_days` from 1 to 365 days, default 7.
Pruning occurs on evidence insertion and retrieval. Missing evidence is reported explicitly.
Redaction is best-effort and bounded metadata is preferred. Raw prompts and
raw command output are not part of the synthetic evidence contract. Legacy
artifacts and logs may still contain sensitive text and require separate review.

## Approval authority

The API binds loopback and checks Host and Origin for browser requests.
A local process can send its own HTTP requests and headers. The API does not
authenticate a person, prevent local impersonation or establish independent
review. Its decisions are recorded as `local_api_unverified` and may unblock
synthetic workflow tasks only. Neither a CLI invocation, a local token nor
a second model turn proves human identity.

Proposed protected design for owner alignment

1. Runwrit owns the independently protected approval channel and policy ceiling.
2. A trusted operator UI displays the exact task, manifest, evidence and
   requested effect. Authenticate the operator through an independently managed
   identity and require explicit acceptance.
3. Issue a short-lived, single-use decision bound to principal, task, manifest,
   effect and policy revision. Record issuer and revocation state outside
   worker control.
4. Forge validates the decision through the runtime's authenticated interface.
   Reject stale, replayed, mismatched or unavailable decisions. An approval
   cannot widen the runtime ceiling.
5. The runtime returns verifiable decision and execution evidence. Preserve
   the distinction between authenticated approval and independent review.

This is a proposal. Identity provider, trust bootstrap, key management,
revocation and evidence authentication require owner alignment and independent
review before implementation.

## Staged integration

Legacy Codex tasks now have two explicit actions. Verify staged integration
creates a disposable prospective merge, runs configured gates there and
records the identity of the main head, task head, staged tree and source
fingerprint, task identity and configured gate policy. A failure leaves main unchanged. Integrate verified tree
recreates the stage and requires the same identity before applying the merge.
Changes require another verification. The task branch can be committed during
staging. The main checkout is modified only on the separate integration action.

This remains a local workflow control. External Git writers can race the final
check and merge, and the post-merge tree comparison can detect a mismatch
after main changes. Host gates remain unsuitable for untrusted projects.
An atomic integration design and protected approval require review before
security use.

## Replacing the synthetic backend

Implement the contract in a separate adapter to a verified Runwrit session
interface. First agree the protocol version, capability names, authenticated
transport, immutable snapshot format, cancellation and exit semantics.
Preflight must reject missing containment, mandatory verification, evidence
or approval capabilities. Require explicit platform and backend conformance
tests before advertising a guarantee. Bind every event and decision to the
session, task and manifest. Treat incomplete or uncertain effects as unknown.
Never fall back to Codex or host gates when a required capability is absent.

The current code deliberately rejects live execution for manifest-required
profiles. Enabling a future adapter is a separate reviewed change. No runtime
selection or installation is authorized by this document.
