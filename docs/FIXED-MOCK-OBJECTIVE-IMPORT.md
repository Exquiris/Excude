# Fixed mock objective import

The local mock API accepts the same JSON shape as the read-only objective
preflight at `POST /api/objectives/import-plan`. This endpoint is unavailable
for live providers and manifest-required profiles. Pause global dispatch first.

The import validates the repository, bounds, roles, verification availability
and dependency graph. It creates a paused objective and all of its managed
tasks in one transaction. A repeated identical plan returns the existing IDs.
The digest identifies the serialized draft and conveys no operator authority.
An objective must be resumed separately; global dispatch must also be resumed
before scheduling. Mock workers simulate results and change no project files.

For a fresh, isolated mock board, submit the plan using the local API, then
inspect `GET /api/objectives` and `GET /api/dashboard`. Do not import into a
board that already contains equivalent standalone tasks without reviewing
those records first. The API is local and its caller identity is unverified.

This does not enable live objectives, protected operator approval, runtime
containment, host gates, or integration. The existing live preflight remains
fail-closed. Profile review rounds and gates must be evaluated separately.
