use crate::{
    artifacts,
    config::{Config, Profile},
    db::{Db, Task},
};
use anyhow::{Context, Result};
use serde_json::Value;
use std::{path::Path, process::Stdio};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    process::Command,
    time::{timeout, Duration},
};
pub enum Outcome {
    Review(String),
    Retry(String),
    Interrupted(String),
    Infrastructure(String),
    Blocked(String),
}

fn quota_error(s: &str) -> bool {
    let s = s.to_lowercase();
    [
        "usage limit",
        "rate limit reached",
        "rate_limit_reached",
        "quota exceeded",
        "usage_limit_reached",
        "insufficient_quota",
        "you've hit your usage limit",
    ]
    .iter()
    .any(|term| s.contains(term))
}
fn prompt(task: &Task, profile: &Profile, contract: &str) -> String {
    format!("You are the {} worker in a local software factory. Profile: {}.\n\n{}\n\nTASK #{}: {}\nObjective:\n{}\n\nAcceptance criteria:\n{}\n\nThis is a bounded implementation task. Inspect the existing worktree and any partial changes from previous attempts. Do not overwrite unrelated work. Save incremental progress and leave your changes for human review. Run relevant tests; report actual evidence and blockers. Do not merge, push, deploy, purchase credits, modify global config or perform release actions. If the task requires a major design decision, stop and explain it.\nPrevious attempt summary (if any): {}",
        task.role,profile.name,contract,task.id,task.title,task.objective,task.acceptance,task.summary.as_deref().unwrap_or("none"))
}
pub struct Execution<'a> {
    pub cfg: &'a Config,
    pub profile: &'a Profile,
    pub contract: &'a str,
    pub db: &'a Db,
    pub task: &'a Task,
    pub model: &'a str,
    pub worktree: Option<&'a Path>,
    pub state_dir: &'a Path,
    pub documents: Option<&'a Path>,
}

pub async fn execute(context: Execution<'_>) -> Outcome {
    let Execution {
        cfg,
        profile,
        contract,
        db,
        task,
        model,
        worktree,
        state_dir,
        documents,
    } = context;
    if cfg.provider.mode == "mock" {
        tokio::time::sleep(Duration::from_millis(cfg.mock.task_duration_ms)).await;
        return Outcome::Review("Simulated result only: no Codex request or file changes. Approve to unblock dependent demo tasks.".into());
    }
    let Some(worktree) = worktree else {
        return Outcome::Infrastructure("Missing live worktree".into());
    };
    let mut builder_prompt = prompt(task, profile, contract);
    if profile.preparation_roles.contains(&task.role) {
        if let Some(dir) = documents {
            match prepare_brief(cfg, db, task, model, worktree, state_dir, dir).await {
                Ok(brief) => {
                    builder_prompt.push_str(
                        "\n\nPrepared implementation brief (check against the original task):\n",
                    );
                    builder_prompt.push_str(&brief);
                }
                Err(outcome) => return outcome,
            }
        }
    }
    builder_prompt.push_str("\nIn your final report use Markdown headings for Implemented, Decisions, Verification, and Remaining risks. Distinguish observed results from assumptions.");
    let run = timeout(
        Duration::from_secs(cfg.provider.timeout_secs),
        run_codex(cfg, db, task, model, worktree, &builder_prompt, false),
    )
    .await;
    match run {
        Err(_) => Outcome::Interrupted(
            "Worker timed out; partial work retained. Inspect worktree before retrying.".into(),
        ),
        Ok(Err(e)) => {
            Outcome::Infrastructure(format!("Codex execution infrastructure error: {e:#}"))
        }
        Ok(Ok(outcome)) => match outcome {
            Outcome::Review(summary) => {
                if let Some(dir) = documents {
                    if let Err(error) = artifacts::write(dir, "builder.md", &summary) {
                        return Outcome::Blocked(format!(
                            "Saving implementation report failed: {error:#}"
                        ));
                    }
                }
                match run_gates(cfg, profile, db, task, worktree).await {
                    Ok(()) => {
                        if profile.review_rounds == 0 {
                            Outcome::Review(format!(
                                "{summary}\nConfigured gates passed; human review still required."
                            ))
                        } else {
                            let review = independent_review(
                                cfg, profile, contract, db, task, model, worktree,
                            )
                            .await;
                            if let Some(dir) = documents {
                                let message = match &review {
                                    Outcome::Review(s)
                                    | Outcome::Retry(s)
                                    | Outcome::Blocked(s)
                                    | Outcome::Interrupted(s)
                                    | Outcome::Infrastructure(s) => s,
                                };
                                if let Err(error) = artifacts::write(dir, "review.md", message) {
                                    return Outcome::Blocked(format!(
                                        "Saving review failed: {error:#}"
                                    ));
                                }
                            }
                            match review {
                                Outcome::Review(review) => {
                                    Outcome::Review(format!("{summary}\n{review}"))
                                }
                                other => other,
                            }
                        }
                    }
                    Err(e) if e.to_string().contains("gate execution timed out") => {
                        Outcome::Interrupted(format!(
                            "Gate timed out; inspect worker descendants before retry: {e:#}"
                        ))
                    }
                    Err(e) if e.to_string().contains("gate infrastructure") => {
                        Outcome::Blocked(format!("Gate infrastructure unavailable: {e:#}"))
                    }
                    Err(e) => Outcome::Retry(format!("Gate failed: {e:#}")),
                }
            }
            other => other,
        },
    }
}
async fn preparation_step(
    cfg: &Config,
    db: &Db,
    task: &Task,
    model: &str,
    worktree: &Path,
    prompt: &str,
) -> Result<String, Outcome> {
    match timeout(
        Duration::from_secs(cfg.provider.timeout_secs),
        run_codex(cfg, db, task, model, worktree, prompt, true),
    )
    .await
    {
        Ok(Ok(Outcome::Review(text))) if !text.trim().is_empty() => Ok(text),
        Ok(Ok(other)) => Err(other),
        Ok(Err(error)) => Err(Outcome::Blocked(format!("Preparation failed: {error:#}"))),
        Err(_) => Err(Outcome::Interrupted(
            "Preparation timed out; inspect worker processes before retrying.".into(),
        )),
    }
}

async fn prepare_brief(
    cfg: &Config,
    db: &Db,
    task: &Task,
    model: &str,
    worktree: &Path,
    state: &Path,
    dir: &Path,
) -> Result<String, Outcome> {
    if task.attempts > 0 {
        if let Ok(Some((research, brief))) = artifacts::previous_brief(state, task.id) {
            if artifacts::write(dir, "research.md", &research).is_err()
                || artifacts::write(dir, "brief.md", &brief).is_err()
            {
                return Err(Outcome::Blocked(
                    "Could not save reused preparation documents.".into(),
                ));
            }
            return Ok(brief);
        }
    }
    let _ = db.event(
        Some(task.id),
        "Researching repository for implementation brief",
    );
    let research_prompt = format!(
        "Research task #{}: {}.\nObjective: {}\nAcceptance: {}\nPrior feedback: {}\nRead applicable instructions and trace relevant code, tests and constraints. Do not edit files. Return concise Markdown with observed evidence and file references, inferences, unknowns, viable alternatives when meaningful, recommended approach and risks. Avoid inventing requirements.",
        task.id, task.title, task.objective, task.acceptance,
        task.summary.as_deref().unwrap_or("None")
    );
    let research = preparation_step(cfg, db, task, model, worktree, &research_prompt).await?;
    if let Err(error) = artifacts::write(dir, "research.md", &research) {
        return Err(Outcome::Blocked(format!(
            "Saving research failed: {error:#}"
        )));
    }
    let _ = db.event(Some(task.id), "Preparing implementation brief");
    let brief_prompt = format!(
        "Prepare an implementation brief for task #{}: {}.\nObjective: {}\nAcceptance: {}\nRepository research follows.\n{}\nReturn concise Markdown instructions for a coding worker. Preserve the original scope and decisions. Include investigation, focused implementation, meaningful verification, and material uncertainties. Do not edit files or invent acceptance criteria. If a material product, architecture, security, or compatibility decision remains unresolved, start the first line with NEEDS_HUMAN and explain the decision. Otherwise start with a Markdown heading.",
        task.id, task.title, task.objective, task.acceptance, research
    );
    let brief = preparation_step(cfg, db, task, model, worktree, &brief_prompt).await?;
    if let Err(error) = artifacts::write(dir, "brief.md", &brief) {
        return Err(Outcome::Blocked(format!("Saving brief failed: {error:#}")));
    }
    if brief.trim_start().starts_with("NEEDS_HUMAN") {
        return Err(Outcome::Blocked(format!(
            "Implementation brief needs a human decision.\n{brief}"
        )));
    }
    Ok(brief)
}
async fn independent_review(
    cfg: &Config,
    profile: &Profile,
    contract: &str,
    db: &Db,
    task: &Task,
    model: &str,
    worktree: &Path,
) -> Outcome {
    let _ = db.event(Some(task.id), "Starting independent read-only review");
    let prompt = format!(
        "Independently review task #{}: {}.\nObjective: {}\nAcceptance: {}\nProject contract: {}\nInspect the actual worktree diff, including untracked files, and relevant tests. Do not modify files. Identify concrete defects or missing acceptance criteria. Return only a JSON object with verdict (pass, changes, or blocked) and findings (an array of concise strings).",
        task.id, task.title, task.objective, task.acceptance, contract
    );
    let review = timeout(
        Duration::from_secs(cfg.provider.timeout_secs),
        run_codex(cfg, db, task, model, worktree, &prompt, true),
    )
    .await;
    match review {
        Ok(Ok(Outcome::Review(message))) => {
            review_decision(&message, task.attempts + 1, profile.review_rounds)
        }
        Ok(Ok(other)) => other,
        Ok(Err(error)) => Outcome::Blocked(format!("Independent review failed: {error:#}")),
        Err(_) => Outcome::Interrupted(
            "Independent review timed out; inspect worker processes before retrying.".into(),
        ),
    }
}
fn review_decision(message: &str, attempts: usize, rounds: usize) -> Outcome {
    #[derive(serde::Deserialize)]
    struct Verdict {
        verdict: String,
        findings: Vec<String>,
    }
    let Ok(verdict) = serde_json::from_str::<Verdict>(message) else {
        return Outcome::Blocked(format!(
            "Independent review returned an invalid verdict: {message}"
        ));
    };
    let findings = verdict.findings.join("\n");
    match verdict.verdict.as_str() {
        "pass" => Outcome::Review(format!("Independent review passed. {findings}")),
        "changes" if attempts < rounds => {
            Outcome::Retry(format!("Independent review requested changes:\n{findings}"))
        }
        "changes" | "blocked" => Outcome::Blocked(format!(
            "Independent review needs human attention ({})\n{findings}",
            verdict.verdict
        )),
        _ => Outcome::Blocked(format!("Unknown review verdict: {}", verdict.verdict)),
    }
}

async fn run_codex(
    cfg: &Config,
    db: &Db,
    task: &Task,
    model: &str,
    worktree: &Path,
    text: &str,
    read_only: bool,
) -> Result<Outcome> {
    let reasoning = format!("model_reasoning_effort={:?}", cfg.provider.reasoning_effort);
    let mut child = Command::new(&cfg.provider.codex_binary)
        .arg("exec")
        .args([
            "--json",
            "--color",
            "never",
            "-s",
            if read_only {
                "read-only"
            } else {
                "workspace-write"
            },
            "-c",
            "approval_policy=\"never\"",
            "-c",
            &reasoning,
            "-m",
            model,
            "-C",
        ])
        .arg(worktree)
        .arg("-")
        .current_dir(worktree)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .context("cannot launch Codex CLI")?;
    let mut input = child.stdin.take().context("missing stdin")?;
    input.write_all(text.as_bytes()).await?;
    input.shutdown().await?;
    drop(input);
    let mut lines = BufReader::new(child.stdout.take().context("missing stdout")?).lines();
    let mut errors = BufReader::new(child.stderr.take().context("missing stderr")?).lines();
    let mut stdout_done = false;
    let mut stderr_done = false;
    let mut completed = false;
    let mut failed = false;
    let mut limited = false;
    let mut last_message = String::new();
    let mut tail = String::new();
    while !stdout_done || !stderr_done {
        tokio::select! {
            line=lines.next_line(),if !stdout_done=>{
                match line?{
                    None=>stdout_done=true,
                    Some(line)=>{
                        if let Ok(v)=serde_json::from_str::<Value>(&line) {
                            let kind=v.get("type").and_then(Value::as_str).unwrap_or("");
                            match kind {
                                "thread.started"=>{if !read_only { if let Some(thread)=v.get("thread_id").and_then(Value::as_str){db.thread(task.id,thread)?;} }},
                                "turn.completed"=>{completed=true;db.event(Some(task.id),&format!("Completed turn usage: {}",v.get("usage").unwrap_or(&Value::Null)))?;},
                                "turn.failed"|"error"=>{failed=true;limited|=quota_error(&line);tail=line.chars().take(2000).collect();db.event(Some(task.id),&tail)?;},
                                "item.completed"=>{
                                    if let Some(item)=v.get("item") {
                                        let typ=item.get("type").and_then(Value::as_str).unwrap_or("item");
                                        if typ=="agent_message" {
                                            last_message=item.get("text").and_then(Value::as_str).unwrap_or("").chars().take(12000).collect();
                                            db.event(Some(task.id),&last_message)?;
                                        } else if typ=="command_execution" {
                                            // Persist completion and exit code, not full command output or environment.
                                            db.event(Some(task.id),&format!("Command ended; exit code: {}",item.get("exit_code").unwrap_or(&Value::Null)))?;
                                        } else {db.event(Some(task.id),&format!("Completed {typ}"))?;}
                                    }
                                }
                                _=>{}
                            }
                        } else {limited|=quota_error(&line);}
                    }
                }
            }
            line=errors.next_line(),if !stderr_done=>{
                match line?{None=>stderr_done=true,Some(line)=>{limited|=quota_error(&line);tail=line.chars().take(2000).collect();}}
            }
        }
    }
    let status = child.wait().await?;
    if limited {
        return Ok(Outcome::Interrupted("Provider reported a usage/rate limit; pause and refresh quota before retrying. Worktree retained.".into()));
    }
    if !status.success() || failed || !completed {
        // Auth/config/model errors are not reasoning failures and shouldn't trigger expensive escalation.
        let detail = tail.to_lowercase();
        if [
            "auth",
            "unauthorized",
            "forbidden",
            "model not found",
            "not supported",
            "invalid",
            "not available",
            "permission",
        ]
        .iter()
        .any(|s| detail.contains(s))
        {
            return Ok(Outcome::Infrastructure(format!("Codex failed: {tail}")));
        }
        return Ok(Outcome::Retry(format!(
            "Codex turn did not complete (exit {:?}): {tail}",
            status.code()
        )));
    }
    Ok(Outcome::Review(if last_message.is_empty() {
        "Codex turn completed. Inspect actual diff and tests.".into()
    } else {
        last_message
    }))
}
pub async fn run_gates(
    cfg: &Config,
    profile: &Profile,
    db: &Db,
    task: &Task,
    worktree: &Path,
) -> Result<()> {
    let id = task.id;
    for gate in &profile.gates {
        if !gate.roles.is_empty() && !gate.roles.contains(&task.role) {
            continue;
        }
        db.event(Some(id), &format!("Running gate {}", gate.name))?;
        let status = timeout(
            Duration::from_secs(cfg.provider.timeout_secs),
            Command::new(&gate.program)
                .args(&gate.args)
                .current_dir(worktree)
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .kill_on_drop(true)
                .output(),
        )
        .await
        .context("gate execution timed out")?
        .context("gate infrastructure could not launch command")?;
        if !status.status.success() {
            let output = format!(
                "{}\n{}",
                String::from_utf8_lossy(&status.stdout),
                String::from_utf8_lossy(&status.stderr)
            );
            let tail: String = output
                .chars()
                .rev()
                .take(6000)
                .collect::<String>()
                .chars()
                .rev()
                .collect();
            db.event(
                Some(id),
                &format!(
                    "Gate {} failed (exit {:?}): {}",
                    gate.name,
                    status.status.code(),
                    tail
                ),
            )?;
            if ["ENOTFOUND", "EAI_AGAIN", "ECONNRESET", "ETIMEDOUT"]
                .iter()
                .any(|code| tail.contains(code))
            {
                anyhow::bail!(
                    "gate infrastructure network failure in {}: {}",
                    gate.name,
                    tail
                );
            }
            anyhow::bail!("{} exited {:?}\n{}", gate.name, status.status.code(), tail);
        }
        db.event(Some(id), &format!("Passed gate {}", gate.name))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[tokio::test]
    async fn preparation_build_review_produces_handover_documents() {
        use std::os::unix::fs::PermissionsExt;
        let root = std::env::temp_dir().join(format!("forge-workflow-test-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let cli = root.join("fake-codex");
        std::fs::write(
            &cli,
            r####"#!/usr/bin/env python3
import json, pathlib, sys
prompt = sys.stdin.read()
if prompt.startswith("Research task"):
    stage, message = "research", "# Research\nObserved code"
elif prompt.startswith("Prepare an implementation brief"):
    stage, message = "brief", ("NEEDS_HUMAN\nChoose a compatible format" if "Decision test" in prompt else "# Brief\nImplement the requested change")
elif prompt.startswith("Independently review"):
    stage, message = "review", json.dumps({"verdict": "pass", "findings": []})
else:
    stage, message = "build", "## Implemented\nChange complete"
mode = sys.argv[sys.argv.index("-s") + 1]
with pathlib.Path("trace").open("a") as f:
    f.write(stage + ":" + mode + "\n")
print(json.dumps({"type": "item.completed", "item": {"type": "agent_message", "text": message}}))
print(json.dumps({"type": "turn.completed"}))
"####,
        )
        .unwrap();
        std::fs::set_permissions(&cli, std::fs::Permissions::from_mode(0o755)).unwrap();
        let project = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let (mut cfg, mut profile, contract) =
            crate::config::load(&project, Path::new("config/factory.toml")).unwrap();
        cfg.provider.mode = "codex".into();
        cfg.provider.codex_binary = cli.to_string_lossy().into_owned();
        cfg.provider.timeout_secs = 10;
        profile.gates.clear();
        profile.preparation_roles = vec!["qa".into()];
        profile.review_rounds = 2;
        let db = Db::open(Path::new(":memory:")).unwrap();
        let id = db
            .add(crate::db::NewTask {
                title: "Test workflow".into(),
                role: "qa".into(),
                objective: "Check behavior".into(),
                acceptance: "Produce evidence".into(),
                priority: 1,
                dependencies: vec![],
            })
            .unwrap();
        let task = db.get(id).unwrap();
        let dir = artifacts::new_run(&root, id).unwrap();
        let result = execute(Execution {
            cfg: &cfg,
            profile: &profile,
            contract: &contract,
            db: &db,
            task: &task,
            model: "test",
            worktree: Some(&root),
            state_dir: &root,
            documents: Some(&dir),
        })
        .await;
        assert!(matches!(result, Outcome::Review(_)));
        assert_eq!(
            std::fs::read_to_string(root.join("trace")).unwrap(),
            "research:read-only\nbrief:read-only\nbuild:workspace-write\nreview:read-only\n"
        );
        for name in ["research.md", "brief.md", "builder.md", "review.md"] {
            assert!(dir.join(name).is_file(), "{name}");
        }
        let decision_id = db
            .add(crate::db::NewTask {
                title: "Decision test".into(),
                role: "qa".into(),
                objective: "Choose format".into(),
                acceptance: "Preserve compatibility".into(),
                priority: 1,
                dependencies: vec![],
            })
            .unwrap();
        let decision_task = db.get(decision_id).unwrap();
        let decision_dir = artifacts::new_run(&root, decision_id).unwrap();
        let decision = execute(Execution {
            cfg: &cfg,
            profile: &profile,
            contract: &contract,
            db: &db,
            task: &decision_task,
            model: "test",
            worktree: Some(&root),
            state_dir: &root,
            documents: Some(&decision_dir),
        })
        .await;
        assert!(matches!(decision, Outcome::Blocked(_)));
        assert!(std::fs::read_to_string(decision_dir.join("brief.md"))
            .unwrap()
            .starts_with("NEEDS_HUMAN"));
        let trace = std::fs::read_to_string(root.join("trace")).unwrap();
        assert!(trace.ends_with("research:read-only\nbrief:read-only\n"));
        std::fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn review_reworks_within_budget_and_escalates_afterward() {
        let changes = r#"{"verdict":"changes","findings":["Missing validation"]}"#;
        assert!(
            matches!(review_decision(changes, 1, 2), Outcome::Retry(msg) if msg.contains("Missing validation"))
        );
        assert!(matches!(
            review_decision(changes, 2, 2),
            Outcome::Blocked(_)
        ));
        assert!(matches!(
            review_decision("invalid JSON", 1, 2),
            Outcome::Blocked(_)
        ));
        assert!(matches!(
            review_decision(r#"{"verdict":"pass","findings":[]}"#, 1, 2),
            Outcome::Review(_)
        ));
    }
}
