# Contributing

Use a recent stable Rust toolchain, Python 3, and Node.js 24 for the full test suite. The dashboard itself does not require Node.js to run.

Run the checks from the repository root

```bash
cargo fmt --all -- --check
cargo clippy --workspace --locked --all-targets -- -D warnings
cargo test --workspace --locked
cargo build --workspace --locked
python3 tests/smoke_server.py
python3 tests/test_plan.py
python3 scripts/import_plan.py examples/plan.json
npm ci --prefix ui
npm --prefix ui test
```

Keep tests in mock mode unless an operator explicitly authorizes live execution. Use temporary repositories for integration tests. Do not commit local configuration, factory databases, credentials, or project worktrees.

For changes to scheduling, approvals, or quota handling, include tests for failure and recovery paths. Describe the behavior change and test results in your pull request.
