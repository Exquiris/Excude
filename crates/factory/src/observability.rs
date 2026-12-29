//! Read-only projections of recorded execution activity. These never authorize work.
use crate::db::{Db, Event};
use anyhow::Result;
use serde::Serialize;
use std::collections::BTreeMap;

#[derive(Default, Serialize)]
pub struct StageStats {
    pub calls: usize,
    pub completed: usize,
    pub failed: usize,
    pub active: usize,
    pub incomplete: usize,
    pub elapsed_seconds: i64,
}

#[derive(Default, Serialize)]
pub struct AgentStats {
    pub calls: usize,
    pub elapsed_seconds: i64,
    pub stages: BTreeMap<String, StageStats>,
}

pub fn current_task_stage(conn: &rusqlite::Connection, task: i64) -> Result<Option<String>> {
    use rusqlite::OptionalExtension;
    let running: bool = conn.query_row(
        "SELECT status='running' FROM tasks WHERE id=?1",
        [task],
        |r| r.get(0),
    )?;
    if !running {
        return Ok(None);
    }
    let stage: Option<String> = conn.query_row(
        "SELECT stage FROM agent_runs WHERE task_id=?1 AND status='running' ORDER BY id DESC LIMIT 1",
        [task], |r| r.get(0)).optional()?;
    if stage.is_some() {
        return Ok(stage);
    }
    let gate: Option<String> = conn.query_row(
        "SELECT message FROM events WHERE task_id=?1 AND (message LIKE 'Running gate %' OR message LIKE 'Passed gate %'
         OR message LIKE 'Workflow stage %')
         ORDER BY id DESC LIMIT 1", [task], |r| r.get(0)).optional()?;
    Ok(gate
        .filter(|message| message.starts_with("Running gate "))
        .map(|_| "verification".to_owned()))
}

/// Count structured CLI invocations. Older runs have no records and are not
/// inferred from model output. Durations have one-second resolution.
pub fn agent_stats(conn: &rusqlite::Connection, tasks: &[i64]) -> Result<AgentStats> {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)?
        .as_secs() as i64;
    let mut stats = AgentStats::default();
    let mut query = conn.prepare(
        "SELECT stage,started,finished,status FROM agent_runs WHERE task_id=?1 ORDER BY id",
    )?;
    for task in tasks {
        let rows = query.query_map([task], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, i64>(1)?,
                r.get::<_, Option<i64>>(2)?,
                r.get::<_, String>(3)?,
            ))
        })?;
        for row in rows {
            let (stage, start, finish, status) = row?;
            let entry = stats.stages.entry(stage).or_default();
            entry.calls += 1;
            if let Some(end) = finish {
                entry.elapsed_seconds += (end - start).max(0);
            } else if status == "running" {
                entry.elapsed_seconds += (now - start).max(0);
            }
            match status.as_str() {
                "completed" => entry.completed += 1,
                "failed" => entry.failed += 1,
                "running" => entry.active += 1,
                _ => entry.incomplete += 1,
            }
        }
    }
    stats.calls = stats.stages.values().map(|s| s.calls).sum();
    stats.elapsed_seconds = stats.stages.values().map(|s| s.elapsed_seconds).sum();
    Ok(stats)
}

/// Token counts reported by completed Codex turns. Cached input and reasoning
/// output are subsets of their respective totals, not additional tokens.
#[derive(Default, Serialize)]
pub struct TokenUsage {
    pub reported_turns: usize,
    pub input_tokens: Option<u64>,
    pub cached_input_tokens: Option<u64>,
    pub output_tokens: Option<u64>,
    pub reasoning_output_tokens: Option<u64>,
}

#[derive(Serialize)]
pub struct ObjectiveStats {
    pub wall_seconds: i64,
    pub approval_wait_seconds: i64,
    pub approval_wait_active: bool,
    pub review_calls: usize,
    pub security_review_calls: usize,
    pub correction_attempts: i64,
    pub tokens: TokenUsage,
}

fn add_tokens(total: &mut Option<u64>, value: Option<u64>) {
    if let Some(value) = value {
        *total = Some(total.unwrap_or(0).saturating_add(value));
    }
}

/// Project persisted lifecycle events without guessing missing historical
/// transitions. Approval waits cover specification and final handoff decisions.
pub fn objective_stats(
    conn: &rusqlite::Connection,
    id: i64,
    created: i64,
    status: &str,
    tasks: &[i64],
    agents: &AgentStats,
) -> Result<ObjectiveStats> {
    let now: i64 = conn.query_row("SELECT unixepoch()", [], |r| r.get(0))?;
    let mut events = conn
        .prepare("SELECT kind,created FROM objective_events WHERE objective_id=?1 ORDER BY id")?;
    let mut wait_start = None;
    let mut wait_seconds = 0;
    let mut end = None;
    for event in events.query_map([id], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))? {
        let (kind, at) = event?;
        match kind.as_str() {
            "spec_proposed" | "delivery_ready" | "verification_ready" => {
                wait_start.get_or_insert(at.max(created));
            }
            "spec_approved" | "accepted" | "rejected" | "accept" | "reject" | "cancelled"
            | "cancel" | "expired" => {
                if let Some(start) = wait_start.take() {
                    wait_seconds += (at - start).max(0);
                }
                if matches!(
                    kind.as_str(),
                    "accepted"
                        | "rejected"
                        | "accept"
                        | "reject"
                        | "cancelled"
                        | "cancel"
                        | "expired"
                ) {
                    end = Some(at);
                }
            }
            _ => {}
        }
    }
    let terminal = matches!(status, "accepted" | "rejected" | "cancelled");
    let finish = if terminal {
        end.unwrap_or(created)
    } else {
        now
    };
    if let Some(start) = wait_start {
        wait_seconds += (finish - start).max(0);
    }
    let mut tokens = TokenUsage::default();
    let mut usage = conn.prepare(
        "SELECT message FROM events WHERE task_id=?1 AND message LIKE 'Completed turn usage: %' ORDER BY id",
    )?;
    let mut attempts = conn.prepare("SELECT attempts FROM tasks WHERE id=?1")?;
    let mut corrections = 0;
    for task in tasks {
        let count: i64 = attempts.query_row([task], |r| r.get(0))?;
        corrections += (count - 1).max(0);
        for message in usage.query_map([task], |r| r.get::<_, String>(0))? {
            let message = message?;
            let Some(raw) = message.strip_prefix("Completed turn usage: ") else {
                continue;
            };
            let Ok(value) = serde_json::from_str::<serde_json::Value>(raw) else {
                continue;
            };
            if !value.is_object() {
                continue;
            }
            tokens.reported_turns += 1;
            add_tokens(&mut tokens.input_tokens, value["input_tokens"].as_u64());
            add_tokens(
                &mut tokens.cached_input_tokens,
                value["cached_input_tokens"].as_u64(),
            );
            add_tokens(&mut tokens.output_tokens, value["output_tokens"].as_u64());
            add_tokens(
                &mut tokens.reasoning_output_tokens,
                value["reasoning_output_tokens"].as_u64(),
            );
        }
    }
    Ok(ObjectiveStats {
        wall_seconds: (finish - created).max(0),
        approval_wait_seconds: wait_seconds,
        approval_wait_active: wait_start.is_some() && !terminal,
        review_calls: agents.stages.get("reviewer").map_or(0, |s| s.calls),
        security_review_calls: agents
            .stages
            .get("security-reviewer")
            .map_or(0, |s| s.calls),
        correction_attempts: corrections,
        tokens,
    })
}

#[derive(Debug, Serialize, PartialEq)]
pub struct Activity {
    pub id: i64,
    pub at: String,
    pub stage: &'static str,
    pub outcome: &'static str,
}

pub fn classify(message: &str) -> Option<(&'static str, &'static str)> {
    for (prefix, stage, outcome) in [
        ("Worker dispatched", "worker", "dispatched"),
        (
            "Dispatcher waiting for quota",
            "provider",
            "quota exhausted or unavailable",
        ),
        (
            "Quota available; dispatcher can resume",
            "provider",
            "available",
        ),
        ("Operator paused dispatch", "factory", "paused"),
        ("Operator resumed dispatch", "factory", "resumed"),
        ("Operator paused factory dispatch", "factory", "paused"),
        ("Operator resumed factory dispatch", "factory", "resumed"),
        ("Task queued", "queue", "recorded"),
        (
            "Specification ready for approval",
            "specification",
            "awaiting approval",
        ),
        (
            "Specification approved via local API",
            "specification",
            "approved",
        ),
        (
            "Specification revision requested",
            "specification",
            "revision requested",
        ),
        ("Workflow attempt ", "attempt", "started"),
        ("Running gate ", "verification", "started"),
        ("Passed gate ", "verification", "passed"),
        ("Gate ", "verification", "failed"),
        ("Starting independent review", "review", "started"),
        (
            "Starting independent security review",
            "security review",
            "started",
        ),
        (
            "Independent security review outcome: passed",
            "security review",
            "passed",
        ),
        (
            "Independent security review outcome: corrections requested",
            "security review",
            "corrections requested",
        ),
        (
            "Independent security review outcome: blocked",
            "security review",
            "blocked",
        ),
        ("Independent review outcome: passed", "review", "passed"),
        (
            "Independent review outcome: corrections requested",
            "review",
            "corrections requested",
        ),
        ("Independent review outcome: blocked", "review", "blocked"),
        ("Review continuation queued", "correction", "queued"),
        ("queued:", "retry", "queued"),
        ("review:", "handoff", "awaiting approval"),
        ("failed:", "execution", "failed"),
        ("blocked:", "execution", "blocked"),
        ("interrupted:", "execution", "interrupted"),
        ("Integration requested", "integration", "requested"),
        (
            "Operator changed state to completed",
            "acceptance",
            "completed",
        ),
        (
            "Operator changed state to cancelled",
            "execution",
            "cancelled",
        ),
        ("Independent reviewer failed", "review", "failed"),
        ("Independent reviewer timed out", "review", "interrupted"),
        ("Lesson #", "lesson", "proposed"),
        ("Reviewer returned no lesson", "lesson", "omitted"),
        (
            "Operator started host verification",
            "verification",
            "started",
        ),
        ("Host verification ", "verification", "recorded"),
        (
            "Staged verification requested",
            "integration verification",
            "started",
        ),
        ("Workflow approval recorded", "acceptance", "recorded"),
    ] {
        if message.starts_with(prefix) {
            return Some((stage, outcome));
        }
    }
    if let Some(rest) = message.strip_prefix("Workflow stage ") {
        let (stage, state) = rest.split_once(' ')?;
        let stage = match stage {
            "researcher" => "research",
            "planner" => "planning",
            "builder" => "implementation",
            "reviewer" => "review",
            "security-reviewer" => "security review",
            "analysis" => "analysis",
            _ => return None,
        };
        let state = match state {
            "started" => "started",
            "completed" => "completed",
            "failed" => "failed",
            _ => return None,
        };
        return Some((stage, state));
    }
    None
}

fn project(event: Event) -> Option<Activity> {
    let (stage, outcome) = classify(&event.message)?;
    Some(Activity {
        id: event.id,
        at: event.created_at,
        stage,
        outcome,
    })
}

fn active_stage(activity: &[Activity]) -> Option<&'static str> {
    let mut active = Vec::new();
    for event in activity {
        if event.outcome == "started" {
            active.retain(|stage| *stage != event.stage);
            active.push(event.stage);
        } else if matches!(
            event.outcome,
            "completed" | "passed" | "failed" | "corrections requested"
        ) {
            active.retain(|stage| *stage != event.stage);
        }
    }
    active.last().copied()
}

#[derive(Serialize)]
pub struct FeatureProgress {
    pub task: crate::db::Task,
    pub specification: Option<crate::feature::Spec>,
    pub activity: Vec<Activity>,
    pub current_stage: Option<&'static str>,
    pub decision_required: bool,
    pub completed_tasks: usize,
    pub total_tasks: usize,
    pub verifications: Vec<crate::db::Verification>,
    pub lessons: Vec<crate::lessons::Lesson>,
    pub agent_stats: AgentStats,
}

pub fn feature_progress(db: &Db, id: i64) -> Result<FeatureProgress> {
    let specification = db.feature_spec(id)?;
    anyhow::ensure!(specification.is_some(), "not a feature objective");
    let task = db.get(id)?;
    let mut activity: Vec<_> = db
        .lifecycle_events(id)?
        .into_iter()
        .filter_map(project)
        .collect();
    activity.reverse();
    // Only an unmatched persisted start event can describe current work.
    let current_stage = (task.status == "running")
        .then(|| active_stage(&activity))
        .flatten();
    let decision_required = task.status == "review"
        || (task.status == "blocked"
            && specification
                .as_ref()
                .is_some_and(|s| !s.approved && s.brief.is_some()));
    let completed_tasks = usize::from(task.status == "completed");
    let agent_stats = agent_stats(&db.0.lock().unwrap(), &[id])?;
    Ok(FeatureProgress {
        task,
        specification,
        activity,
        current_stage,
        decision_required,
        completed_tasks,
        agent_stats,
        total_tasks: 1,
        verifications: db.verifications(id)?,
        lessons: db
            .lessons()?
            .into_iter()
            .filter(|l| l.task_id == Some(id))
            .collect(),
    })
}

/// Lifecycle transitions only, excluding arbitrary command output.
pub fn task_timeline(db: &Db, id: i64) -> Result<Vec<Activity>> {
    let mut events: Vec<_> = db
        .lifecycle_events(id)?
        .into_iter()
        .filter_map(project)
        .collect();
    events.reverse();
    Ok(events)
}

/// Read-only overview of unfinished work and recorded lifecycle activity.
pub fn project_work(db: &Db, tasks: &[crate::db::Task]) -> Result<serde_json::Value> {
    use serde_json::json;
    let conn = db.0.lock().unwrap();
    let mut mapping = conn.prepare(
        "SELECT x.task_id,o.id,o.title,o.status FROM objective_tasks x JOIN objectives o ON o.id=x.objective_id",
    )?;
    let mut by_task = BTreeMap::new();
    for row in mapping.query_map([], |r| {
        Ok((
            r.get::<_, i64>(0)?,
            r.get::<_, i64>(1)?,
            r.get::<_, String>(2)?,
            r.get::<_, String>(3)?,
        ))
    })? {
        let (task, id, title, status) = row?;
        by_task.insert(task, (id, title, status));
    }
    let mut recent = conn.prepare(
        "SELECT id,created_at,message FROM events WHERE task_id=?1 ORDER BY id DESC LIMIT 500",
    )?;
    let mut rows = Vec::new();
    for task in tasks {
        if matches!(task.status.as_str(), "completed" | "cancelled") {
            continue;
        }
        let objective = by_task
            .get(&task.id)
            .map(|(id, title, status)| json!({"id":id,"title":title,"status":status}));
        let stage = current_task_stage(&conn, task.id)?;
        let mut last = None;
        for event in recent.query_map([task.id], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
            ))
        })? {
            let (id, at, message) = event?;
            if let Some((stage, outcome)) = classify(&message) {
                last = Some(json!({"id":id,"at":at,"stage":stage,"outcome":outcome}));
                break;
            }
        }
        rows.push(json!({"id":task.id,"title":task.title,"role":task.role,
            "status":task.status,"attempts":task.attempts,"model":task.model,
            "objective":objective,"current_stage":stage,"last_event":last,
            "dependencies":task.dependencies}));
    }
    Ok(json!(rows))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::NewTask;
    #[test]
    fn overview_projects_only_recorded_work_and_lifecycle() -> Result<()> {
        let db = Db::open(std::path::Path::new(":memory:"))?;
        let id = db.add_feature(NewTask {
            title: "Example".into(),
            role: "builder".into(),
            objective: "Build".into(),
            acceptance: "Test".into(),
            priority: 1,
            dependencies: vec![],
        })?;
        db.event(Some(id), "Task queued")?;
        db.event(Some(id), "secret arbitrary output")?;
        let view = project_work(&db, &db.list()?)?;
        assert_eq!(view[0]["id"], id);
        assert_eq!(view[0]["current_stage"], serde_json::Value::Null);
        assert_eq!(view[0]["last_event"]["stage"], "queue");
        let timeline = task_timeline(&db, id)?;
        assert!(!serde_json::to_string(&timeline)?.contains("secret arbitrary"));
        Ok(())
    }

    #[test]
    fn counts_structured_agent_runs_and_interruptions() -> Result<()> {
        let db = Db::open(std::path::Path::new(":memory:"))?;
        let id = db.add_feature(NewTask {
            title: "Example".into(),
            role: "builder".into(),
            objective: "Build".into(),
            acceptance: "Test".into(),
            priority: 1,
            dependencies: vec![],
        })?;
        db.start_agent_run(id, "builder")?.finish(true)?;
        let active = db.start_agent_run(id, "security-reviewer")?;
        let stats = agent_stats(&db.0.lock().unwrap(), &[id])?;
        assert_eq!(stats.calls, 2);
        assert_eq!(stats.stages["security-reviewer"].active, 1);
        drop(active);
        let stats = agent_stats(&db.0.lock().unwrap(), &[id])?;
        assert_eq!(stats.stages["builder"].completed, 1);
        assert_eq!(stats.stages["security-reviewer"].incomplete, 1);
        Ok(())
    }
    #[test]
    fn projects_only_known_events_without_raw_messages() -> Result<()> {
        let db = Db::open(std::path::Path::new(":memory:"))?;
        let id = db.add_feature(NewTask {
            title: "Example".into(),
            role: "builder".into(),
            objective: "Build".into(),
            acceptance: "Test".into(),
            priority: 1,
            dependencies: vec![],
        })?;
        assert!(db.claim(id, "model")?);
        db.event(Some(id), "Workflow stage builder started")?;
        db.event(Some(id), "Running gate unit started")?;
        db.event(Some(id), "Passed gate unit")?;
        db.event(Some(id), "Starting independent review")?;
        db.event(Some(id), "untrusted arbitrary model output")?;
        for _ in 0..110 {
            db.event(Some(id), "unrelated tool output")?;
        }
        let view = feature_progress(&db, id)?;
        assert_eq!(view.current_stage, Some("review"));
        assert!(!serde_json::to_string(&view.activity)?.contains("untrusted"));
        db.finish(id, "review", "Ready", false)?;
        let view = feature_progress(&db, id)?;
        assert_eq!(view.current_stage, None);
        assert!(view.decision_required);
        assert_eq!(view.completed_tasks, 0);
        Ok(())
    }
}
