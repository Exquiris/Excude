---
name: excude
description: Draft, review, submit, revise, and inspect bounded collaborative objectives in a registered Excude project.
---

# Excude objectives

Use the local Excude MCP server when available. Keep project selection explicit
and keep dispatch paused unless the user directly authorizes starting work.

## Create an objective

1. Call `list_registered_projects`. Match the user's project by registered ID
   or name. If a name matches more than one entry, ask which project; never
   guess. Refuse unavailable or archived projects.
2. Read relevant project context through the registered project's authorized
   repository scope. Do not inspect unrelated projects or credentials.
3. Call `draft_objective` with the selected project and the complete prompt.
   The current factory returns a clearly labelled `static_template_fallback`;
   it does not claim to have used a model planner. Review its role, gates,
   task graph, bounds, blockers, and scope against the user request. Do not
   represent unvalidated model output as an approved plan.
4. Call `inspect_objective_draft` and show the user the objective, intended
   outcome, scope, exclusions, acceptance criteria, dependencies, roles,
   verification expectations, limits, risks, human decisions, and estimated
   scope. Point out that the fallback divides work into two broad independent
   tasks and may need manual refinement for a specific feature.
5. Ask for explicit approval of the displayed specification. A request to
   create or draft is not approval to submit.
6. After approval, call `submit_objective` with the selected project, the
   reviewed plan, and `approved: true`. Submission revalidates against the
   project's current profile and stores the objective paused. It does not
   dispatch workers or approve integration.
7. Report the project name and ID, objective ID, paused status, and how to
   inspect progress using `objective_progress` with both IDs. Final integration
   still requires Excude's existing review and operator approval.

## Inspect or revise

- For status, call `objective_progress` with an explicit project and objective
  ID.
- For a revision, draft again with the clarified prompt, show the changed
  specification and blockers, then obtain approval before submitting. The
  factory deduplicates identical plan submissions by digest; on a retry, report
  the existing objective ID returned by the factory.
- Never resume unrelated objectives. Only resume dispatch when the user
  explicitly authorizes starting queued work, and explain that live Codex
  dispatch may consume account allowance.

## CLI fallback

From a terminal in the Excude checkout, start the overview if it is not
already running:

```sh
excude overview start --config config/factory.toml
```

Then create and review a draft interactively before submitting it paused:

```sh
excude objective create "Build feature X in project Arx" --project Arx
excude objective create --prompt-file ./objective.md --project Arx --dry-run --json
```

The first command asks for the exact word `submit` after displaying its draft.
Use `--dry-run` to only emit a draft. Use `--submit` only after you have
reviewed that exact plan. The CLI uses the running loopback factory API and
resolves a registered project ID or unique name before sending project-scoped
requests.

For a deliberately decomposed multi-task graph, save the version 1 plan as
JSON and run `excude objective submit --project Arx --plan-file ./plan.json`.
The factory validates the graph against the selected project's profile and
stores it paused. Independent ready tasks can run in parallel within the
configured limits; final integration still needs operator approval.
