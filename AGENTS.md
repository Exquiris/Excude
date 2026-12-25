# Software factory development rules
- This is the factory, not the game repository. Keep project-specific code outside the factory and use profiles to express domain constraints.
- Rust is the authoritative orchestration runtime. The dashboard is an unprivileged local client; model output must not become executable host commands.
- Keep mock and live state isolated. Never enable live Codex, paid overages, publishing, or automatic merges without explicit operator authorization.
- Treat unavailable, stale or invalid quota telemetry conservatively. Do not infer available account allowance from raw token counts. Preserve progress across interruptions.
- Prefer deterministic scheduling and validation. Keep worker tasks bounded, store dependency and attempt state, and use isolated Git worktrees.
- Keep credential handling in the installed Codex CLI; never read or log auth tokens. Do not scrape private endpoints or bypass Codex sandboxing.
- Run cargo fmt, cargo check, cargo test and UI smoke tests after changes. If a tool is missing, report the exact check not run. Keep README and safety limits accurate.
