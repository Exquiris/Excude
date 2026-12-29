# Counter objective fixture

The native mock profile can deliver this fixed fixture without an initialized
project repository. Open **Objectives → Submit a fixture objective** in the
running dashboard. The draft records the operator request and describes the
counter behavior, file scope, and verification plan. **Add clarification**
records a new spec version. The built-in requirements stay fixed.

**Approve specification** creates the validated graph in one transaction.
If global dispatch is paused, use **Resume dispatch**. The run has one worker
slot, two attempts per child, and a ten-minute deadline starting at spec
approval. The fixture starts with a counter implementation that accepts all
integers. Its first candidate rejects zero. The independent fixture check
records that finding, and the next attempt corrects it. Only after the
corrected commit reaches the objective branch can the dependent task add
zero regression coverage.

The handoff includes the private bare Git repository, branch, candidate,
policy, checked criteria and finding history. Accept or reject the exact
candidate from the objective view. The fixture baseline stays on its own
`main` ref. Accepting records a local operator decision for the objective
branch.

## Recovery

If an integration operation fails, the objective displays the reason and
holds dependents. After addressing the cause, use **Resume after recovery**
if the deadline and recovery budget allow it. A prepared integration carries
the reviewed commit, expected parent and policy. Recovery reruns the checks
and replays the ref update only if the branch is still at the expected parent
or already points to the same verified commit. After a service restart,
interrupted fixture attempts are requeued. Global pause still applies.

## Verification

Run `cargo build --locked` and `python3 tests/test_delivery.py`. The smoke
test submits the objective through the dashboard API in an isolated mock
service. It exports the two files from the exact delivered commit and
independently runs the three Python acceptance tests. Runtime checks compare
Git content and ancestry and use deterministic fixture reviews. They do not
execute project code. The fixture deliberately induces a correction, so its
finding is useful as regression evidence and is not a durable lesson.

`plan.template.json` can also be used with the read-only objective plan
preflight in a separately configured disposable repository. The preflight
still rejects live objective execution. The fixture provides no live worker
qualification, protected operator identity, or target-branch integration.
