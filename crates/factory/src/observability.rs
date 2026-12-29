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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::NewTask;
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
