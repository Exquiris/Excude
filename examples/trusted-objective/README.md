# Synthetic objective fixture

Copy the files into a disposable Git repository for a future qualified backend.
Replace the repository path in the plan and review the configured roles and
gates before running the read-only preflight. The initial implementation
intentionally accepts negative numbers. The test describes the desired behavior.

For a controlled correction exercise, have the reviewer check a deliberately
incomplete candidate and return a change request. The control plane must
re-run verification on the corrected artifact and obtain a fresh review.
The fixed-plan preflight does not execute this workflow or authorize it.
Keep final acceptance separate from integration. No provider or gate is
invoked by this fixture.
