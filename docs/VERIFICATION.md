# Verification

The following checks passed locally on macOS on 2026-12-25.

- Rust formatting, workspace check and Clippy with warnings denied.
- Rust unit tests, 14 passed. Git commit signing was disabled for the test invocation because the local GPG executable was unavailable.
- Workspace build and isolated mock-service smoke test.
- Python plan tests, 4 passed, and example plan validation.
- Dashboard logic tests, 3 passed under Node.js.

Run the commands in [Contributing](../CONTRIBUTING.md) to verify your checkout. CI runs the same checks on Linux.

These checks do not establish live Codex account entitlement, billing limits, browser visual correctness or production readiness. Live worker execution requires explicit operator setup and authorization.
