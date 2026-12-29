use anyhow::{bail, Result};
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use std::{
    path::Path,
    sync::{Arc, Mutex},
};

#[derive(Clone)]
pub struct Db(pub(crate) Arc<Mutex<Connection>>);
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Task {
    pub id: i64,
    pub title: String,
    pub role: String,
    pub objective: String,
    pub acceptance: String,
    pub priority: i64,
    pub dependencies: Vec<i64>,
    pub status: String,
    pub attempts: usize,
    pub model: Option<String>,
    pub thread_id: Option<String>,
    pub worktree: Option<String>,
    pub branch: Option<String>,
    pub summary: Option<String>,
}
#[derive(Clone, Debug, Deserialize)]
pub struct NewTask {
    pub title: String,
    pub role: String,
    pub objective: String,
    pub acceptance: String,
    #[serde(default)]
    pub priority: i64,
    #[serde(default)]
    pub dependencies: Vec<i64>,
}
#[derive(Clone, Debug, Serialize)]
pub struct Message {
    pub id: i64,
    pub task_id: i64,
    pub created_at: String,
    pub author: String,
    pub kind: String,
    pub body: String,
}

#[derive(Clone, Debug, Serialize)]
pub struct Verification {
    pub id: i64,
    pub task_id: i64,
    pub created_at: String,
    pub fingerprint: String,
    pub status: String,
    pub report: String,
}

#[derive(Serialize)]
pub struct Event {
    pub id: i64,
    pub task_id: Option<i64>,
    pub created_at: String,
    pub message: String,
    pub detail: Option<String>,
}

/// A process invocation is recorded separately from free-form agent output.
/// Dropping the future (for example on timeout) records an interruption.
pub struct AgentRun {
    db: Db,
    id: i64,
    finished: bool,
}
impl AgentRun {
    pub fn finish(mut self, success: bool) -> Result<()> {
        self.db.0.lock().unwrap().execute(
            "UPDATE agent_runs SET status=?2,finished=unixepoch() WHERE id=?1",
            params![self.id, if success { "completed" } else { "failed" }],
        )?;
        self.finished = true;
        Ok(())
    }
}
impl Drop for AgentRun {
    fn drop(&mut self) {
        if !self.finished {
            let _ = self.db.0.lock().unwrap().execute(
                "UPDATE agent_runs SET status='interrupted',finished=unixepoch() WHERE id=?1 AND status='running'",
                [self.id],
            );
        }
    }
}

impl Db {
    pub fn start_agent_run(&self, task: i64, stage: &str) -> Result<AgentRun> {
        let conn = self.0.lock().unwrap();
        conn.execute(
            "INSERT INTO agent_runs(task_id,stage) VALUES (?1,?2)",
            params![task, stage],
        )?;
        Ok(AgentRun {
            db: self.clone(),
            id: conn.last_insert_rowid(),
            finished: false,
        })
    }
    pub fn open(path: &Path) -> Result<Self> {
        let conn = Connection::open(path)?;
        conn.execute_batch("PRAGMA journal_mode=WAL; PRAGMA foreign_keys=ON;
          CREATE TABLE IF NOT EXISTS tasks (id INTEGER PRIMARY KEY, title TEXT NOT NULL, role TEXT NOT NULL,
            objective TEXT NOT NULL, acceptance TEXT NOT NULL, priority INTEGER NOT NULL, dependencies TEXT NOT NULL,
            status TEXT NOT NULL DEFAULT 'queued', attempts INTEGER NOT NULL DEFAULT 0,
            model TEXT, thread_id TEXT, worktree TEXT, branch TEXT, summary TEXT);
          CREATE TABLE IF NOT EXISTS events (id INTEGER PRIMARY KEY, task_id INTEGER REFERENCES tasks(id),
            created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%SZ','now')), message TEXT NOT NULL);
          CREATE TABLE IF NOT EXISTS verifications (id INTEGER PRIMARY KEY, task_id INTEGER NOT NULL REFERENCES tasks(id),
            created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%SZ','now')),
            fingerprint TEXT NOT NULL, status TEXT NOT NULL, report TEXT NOT NULL);
          CREATE TABLE IF NOT EXISTS event_details (event_id INTEGER PRIMARY KEY REFERENCES events(id), detail TEXT NOT NULL);
          CREATE TABLE IF NOT EXISTS agent_runs (id INTEGER PRIMARY KEY, task_id INTEGER NOT NULL REFERENCES tasks(id),
            stage TEXT NOT NULL, started INTEGER NOT NULL DEFAULT (unixepoch()), finished INTEGER,
            status TEXT NOT NULL DEFAULT 'running');
          CREATE INDEX IF NOT EXISTS agent_runs_task ON agent_runs(task_id,id);
          CREATE TABLE IF NOT EXISTS review_findings (id INTEGER PRIMARY KEY, task_id INTEGER NOT NULL REFERENCES tasks(id),
            stage TEXT NOT NULL, finding TEXT NOT NULL, fingerprint TEXT NOT NULL,
            status TEXT NOT NULL DEFAULT 'open', UNIQUE(task_id,stage,fingerprint));
          CREATE TABLE IF NOT EXISTS messages (id INTEGER PRIMARY KEY, task_id INTEGER NOT NULL REFERENCES tasks(id),
            created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%SZ','now')),
            author TEXT NOT NULL, kind TEXT NOT NULL, body TEXT NOT NULL);
          CREATE INDEX IF NOT EXISTS messages_task ON messages(task_id,id);
          CREATE TABLE IF NOT EXISTS lessons (id INTEGER PRIMARY KEY, task_id INTEGER REFERENCES tasks(id),
            created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%SZ','now')),
            updated_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%SZ','now')),
            role TEXT NOT NULL, title TEXT NOT NULL, expected TEXT NOT NULL, actual TEXT NOT NULL,
            cause TEXT NOT NULL, next_time TEXT NOT NULL, evidence TEXT NOT NULL,
            confidence TEXT NOT NULL, status TEXT NOT NULL, dedup_key TEXT NOT NULL UNIQUE);
          CREATE TABLE IF NOT EXISTS lesson_uses (lesson_id INTEGER NOT NULL REFERENCES lessons(id),
            task_id INTEGER NOT NULL REFERENCES tasks(id), attempt INTEGER NOT NULL, stage TEXT NOT NULL,
            PRIMARY KEY(lesson_id,task_id,attempt,stage));
          CREATE TABLE IF NOT EXISTS lesson_feedback (lesson_id INTEGER NOT NULL REFERENCES lessons(id),
            task_id INTEGER REFERENCES tasks(id), helpful INTEGER NOT NULL,
            created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%SZ','now')));
          CREATE TABLE IF NOT EXISTS lesson_metrics (name TEXT PRIMARY KEY, count INTEGER NOT NULL DEFAULT 0);
          CREATE TABLE IF NOT EXISTS retrospective_signals (
            task_id INTEGER NOT NULL REFERENCES tasks(id), attempt INTEGER NOT NULL,
            kind TEXT NOT NULL, created INTEGER NOT NULL DEFAULT (unixepoch()),
            PRIMARY KEY(task_id,attempt,kind));
          CREATE TABLE IF NOT EXISTS manifest_runs (task_id INTEGER PRIMARY KEY REFERENCES tasks(id),
            digest TEXT NOT NULL, revision TEXT NOT NULL, manifest TEXT NOT NULL);
          CREATE TABLE IF NOT EXISTS workflow_decisions (task_id INTEGER PRIMARY KEY REFERENCES tasks(id),
            digest TEXT NOT NULL, source TEXT NOT NULL, valid INTEGER NOT NULL DEFAULT 1);
          CREATE TABLE IF NOT EXISTS structured_evidence (id INTEGER PRIMARY KEY, task_id INTEGER NOT NULL REFERENCES tasks(id),
            digest TEXT NOT NULL, revision TEXT NOT NULL, kind TEXT NOT NULL, source TEXT NOT NULL,
            status TEXT NOT NULL, simulated INTEGER NOT NULL, detail TEXT NOT NULL,
            created INTEGER NOT NULL DEFAULT (unixepoch()));
          CREATE TABLE IF NOT EXISTS evidence_bindings (
            evidence_id INTEGER PRIMARY KEY REFERENCES structured_evidence(id) ON DELETE CASCADE,
            objective_id INTEGER, execution TEXT NOT NULL, artifact TEXT NOT NULL, policy TEXT NOT NULL);
          CREATE TABLE IF NOT EXISTS settings (key TEXT PRIMARY KEY, value TEXT NOT NULL);
          INSERT OR IGNORE INTO settings VALUES ('paused','false');")?;
        let db = Self(Arc::new(Mutex::new(conn)));
        db.0.lock().unwrap().execute(
            "UPDATE agent_runs SET status='interrupted' WHERE status='running'",
            [],
        )?;
        db.init_autonomy()?;
        crate::feature::init(&db.0.lock().unwrap())?;
        {
            let mut conn = db.0.lock().unwrap();
            crate::delivery::init(&conn)?;
            crate::delivery::recover_interrupted(&mut conn)?;
        }
        // Do not silently restart a potentially orphaned subprocess.
        let n = db.0.lock().unwrap().execute("UPDATE tasks SET status='interrupted', summary='Factory restarted during execution; check for surviving worker processes before retrying.' WHERE status='running'", [])?;
        if n > 0 {
            db.event(None, "Previous running tasks require manual recovery.")?;
        }
        Ok(db)
    }
    pub fn record_verification(
        &self,
        task: i64,
        fingerprint: &str,
        status: &str,
        report: &str,
    ) -> Result<()> {
        self.0.lock().unwrap().execute(
            "INSERT INTO verifications(task_id,fingerprint,status,report) VALUES (?1,?2,?3,?4)",
            params![task, fingerprint, status, crate::manifest::redact(report)],
        )?;
        Ok(())
    }
    pub fn staged_verified(&self, task: i64, identity: &str) -> Result<bool> {
        Ok(self
            .0
            .lock()
            .unwrap()
            .query_row(
                "SELECT fingerprint=?2 AND status='staged_verified' FROM verifications
             WHERE task_id=?1 AND status LIKE 'staged_%' ORDER BY id DESC LIMIT 1",
                params![task, identity],
                |r| r.get::<_, bool>(0),
            )
            .optional()?
            .unwrap_or(false))
    }
    pub fn verifications(&self, task: i64) -> Result<Vec<Verification>> {
        let conn = self.0.lock().unwrap();
        let mut stmt = conn.prepare("SELECT id,task_id,created_at,fingerprint,status,report FROM verifications WHERE task_id=?1 ORDER BY id DESC LIMIT 10")?;
        let rows = stmt
            .query_map([task], |r| {
                Ok(Verification {
                    id: r.get(0)?,
                    task_id: r.get(1)?,
                    created_at: r.get(2)?,
                    fingerprint: r.get(3)?,
                    status: r.get(4)?,
                    report: r.get(5)?,
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }
    pub fn add_message(&self, task: i64, author: &str, kind: &str, body: &str) -> Result<()> {
        let body = body.trim();
        if body.is_empty() || body.chars().count() > 4000 {
            bail!("message must contain 1 to 4000 characters");
        }
        self.0.lock().unwrap().execute(
            "INSERT INTO messages(task_id,author,kind,body) VALUES (?1,?2,?3,?4)",
            params![task, author, kind, crate::manifest::redact(body)],
        )?;
        Ok(())
    }
    pub fn messages(&self, task: i64) -> Result<Vec<Message>> {
        let conn = self.0.lock().unwrap();
        let mut stmt = conn.prepare("SELECT id,task_id,created_at,author,kind,body FROM messages WHERE task_id=?1 ORDER BY id DESC LIMIT 100")?;
        let mut messages = stmt
            .query_map([task], |r| {
                Ok(Message {
                    id: r.get(0)?,
                    task_id: r.get(1)?,
                    created_at: r.get(2)?,
                    author: r.get(3)?,
                    kind: r.get(4)?,
                    body: r.get(5)?,
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        messages.reverse();
        Ok(messages)
    }
    pub fn list(&self) -> Result<Vec<Task>> {
        let conn = self.0.lock().unwrap();
        let mut stmt = conn.prepare("SELECT id,title,role,objective,acceptance,priority,dependencies,status,attempts,model,thread_id,worktree,branch,summary FROM tasks ORDER BY priority DESC,id")?;
        let rows = stmt
            .query_map([], |r| {
                let deps: String = r.get(6)?;
                let dependencies = serde_json::from_str(&deps).map_err(|e| {
                    rusqlite::Error::FromSqlConversionFailure(
                        6,
                        rusqlite::types::Type::Text,
                        Box::new(e),
                    )
                })?;
                Ok(Task {
                    id: r.get(0)?,
                    title: r.get(1)?,
                    role: r.get(2)?,
                    objective: r.get(3)?,
                    acceptance: r.get(4)?,
                    priority: r.get(5)?,
                    dependencies,
                    status: r.get(7)?,
                    attempts: r.get::<_, i64>(8)? as usize,
                    model: r.get(9)?,
                    thread_id: r.get(10)?,
                    worktree: r.get(11)?,
                    branch: r.get(12)?,
                    summary: r.get(13)?,
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }
    pub fn get(&self, id: i64) -> Result<Task> {
        self.list()?
            .into_iter()
            .find(|t| t.id == id)
            .ok_or_else(|| anyhow::anyhow!("task not found"))
    }
    pub fn add(&self, task: NewTask) -> Result<i64> {
        self.add_task(task, false)
    }

    pub fn add_feature(&self, task: NewTask) -> Result<i64> {
        self.add_task(task, true)
    }

    fn add_task(&self, task: NewTask, feature: bool) -> Result<i64> {
        if task.title.trim().is_empty()
            || task.objective.trim().is_empty()
            || task.acceptance.trim().is_empty()
        {
            bail!("title, objective and acceptance criteria are required");
        }
        if task.title.len() > 200
            || task.objective.len() > 32000
            || task.acceptance.len() > 16000
            || !(0..=3).contains(&task.priority)
        {
            bail!("invalid task length or priority");
        }
        let id = {
            let mut conn = self.0.lock().unwrap();
            let tx = conn.transaction()?;
            for dep in &task.dependencies {
                if tx
                    .query_row("SELECT id FROM tasks WHERE id=?1", [dep], |r| {
                        r.get::<_, i64>(0)
                    })
                    .optional()?
                    .is_none()
                {
                    bail!("dependency {dep} does not exist");
                }
            }
            tx.execute("INSERT INTO tasks(title,role,objective,acceptance,priority,dependencies) VALUES (?1,?2,?3,?4,?5,?6)",
             params![task.title,task.role,task.objective,task.acceptance,task.priority,serde_json::to_string(&task.dependencies)?])?;
            let id = tx.last_insert_rowid();
            if feature {
                tx.execute("INSERT INTO feature_specs(task_id) VALUES (?1)", [id])?;
            }
            tx.commit()?;
            id
        };
        self.event(Some(id), "Task queued")?;
        Ok(id)
    }
    pub fn bind_run(&self, id: i64, manifest: &crate::manifest::Manifest) -> Result<()> {
        let digest = manifest.digest()?;
        self.0.lock().unwrap().execute(
            "INSERT INTO manifest_runs(task_id,digest,revision,manifest) VALUES (?1,?2,?3,?4)
             ON CONFLICT(task_id) DO UPDATE SET digest=excluded.digest,revision=excluded.revision,manifest=excluded.manifest",
            params![id,digest,manifest.project_revision,serde_json::to_string(manifest)?])?;
        Ok(())
    }
    pub fn invalidate_decisions(&self, current: Option<&str>) -> Result<()> {
        self.0.lock().unwrap().execute(
            "UPDATE workflow_decisions SET valid=0 WHERE valid=1 AND (?1 IS NULL OR digest<>?1)",
            [current],
        )?;
        Ok(())
    }
    pub fn approved_for(&self, id: i64, digest: &str) -> Result<bool> {
        Ok(self
            .0
            .lock()
            .unwrap()
            .query_row(
                "SELECT valid AND digest=?2 FROM workflow_decisions WHERE task_id=?1",
                params![id, digest],
                |r| r.get::<_, bool>(0),
            )
            .optional()?
            .unwrap_or(false))
    }
    pub fn record_evidence(
        &self,
        evidence: &crate::backend::Evidence,
        retention: u32,
    ) -> Result<i64> {
        if evidence.version != 1 || !(1..=365).contains(&retention) {
            bail!("invalid evidence version or retention");
        }
        let conn = self.0.lock().unwrap();
        let binding: Option<(String, String)> = conn
            .query_row(
                "SELECT digest,revision FROM manifest_runs WHERE task_id=?1",
                [evidence.task_id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        if binding.as_ref() != Some(&(evidence.manifest.clone(), evidence.revision.clone())) {
            bail!("evidence does not match task manifest and revision");
        }
        // Only structured backend metadata is accepted. Never persist raw output.
        conn.execute("INSERT INTO structured_evidence(task_id,digest,revision,kind,source,status,simulated,detail)
            VALUES (?1,?2,?3,?4,?5,?6,?7,?8)",
            params![evidence.task_id,evidence.manifest,evidence.revision,
            crate::manifest::redact(&evidence.kind),crate::manifest::redact(&evidence.source),
            crate::manifest::redact(&evidence.status),evidence.simulated,crate::manifest::redact(&evidence.detail)])?;
        let id = conn.last_insert_rowid();
        conn.execute(
            "DELETE FROM structured_evidence WHERE created < unixepoch() - ?1",
            [i64::from(retention) * 86400],
        )?;
        Ok(id)
    }
    pub fn bind_synthetic_evidence(
        &self,
        evidence: &crate::backend::Evidence,
        binding: &crate::boundary::ExecutionBinding,
        retention: u32,
    ) -> Result<()> {
        if !evidence.simulated
            || evidence.task_id != binding.task
            || evidence.manifest != binding.manifest
            || evidence.revision != binding.revision
        {
            bail!("invalid synthetic evidence binding");
        }
        let id = self.record_evidence(evidence, retention)?;
        self.0.lock().unwrap().execute(
            "INSERT INTO evidence_bindings(evidence_id,objective_id,execution,artifact,policy) VALUES (?1,?2,?3,?4,?5)",
            params![id,binding.objective,binding.execution,binding.artifact,binding.policy])?;
        Ok(())
    }
    pub fn prune_evidence(&self, retention: u32) -> Result<()> {
        if !(1..=365).contains(&retention) {
            bail!("invalid evidence retention");
        }
        self.0.lock().unwrap().execute(
            "DELETE FROM structured_evidence WHERE created < unixepoch() - ?1",
            [i64::from(retention) * 86400],
        )?;
        Ok(())
    }
    pub fn evidence_for(&self, id: i64) -> Result<Vec<crate::backend::Evidence>> {
        let conn = self.0.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT task_id,digest,revision,kind,source,status,simulated,detail
            FROM structured_evidence WHERE task_id=?1 ORDER BY id",
        )?;
        let rows = stmt
            .query_map([id], |r| {
                Ok(crate::backend::Evidence {
                    version: 1,
                    task_id: r.get(0)?,
                    manifest: r.get(1)?,
                    revision: r.get(2)?,
                    kind: r.get(3)?,
                    source: r.get(4)?,
                    status: r.get(5)?,
                    simulated: r.get(6)?,
                    detail: r.get(7)?,
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }
    pub fn approve_bound(
        &self,
        id: i64,
        digest: &str,
        checkpoint: bool,
        decision: &str,
    ) -> Result<()> {
        if decision.trim().is_empty() || decision.len() > 4000 {
            bail!("decision required");
        }
        let mut conn = self.0.lock().unwrap();
        let tx = conn.transaction()?;
        let (status, deps): (String, String) = tx.query_row(
            "SELECT status,dependencies FROM tasks WHERE id=?1",
            [id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        if status != if checkpoint { "queued" } else { "review" } {
            bail!("task is not awaiting workflow approval");
        }
        for dep in serde_json::from_str::<Vec<i64>>(&deps)? {
            let valid: bool = tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM tasks t JOIN workflow_decisions d ON d.task_id=t.id
                WHERE t.id=?1 AND t.status='completed' AND d.valid=1 AND d.digest=?2)",
                params![dep, digest],
                |r| r.get(0),
            )?;
            if !valid {
                bail!("dependency has no current workflow approval");
            }
        }
        if !checkpoint {
            let valid: bool = tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM structured_evidence
                WHERE task_id=?1 AND digest=?2 AND kind='worker_report' AND status='completed')",
                params![id, digest],
                |r| r.get(0),
            )?;
            if !valid {
                bail!("missing current worker evidence");
            }
            let verified: bool = tx.query_row("SELECT EXISTS(SELECT 1 FROM structured_evidence
                WHERE task_id=?1 AND digest=?2 AND kind='deterministic_verification' AND status='passed')",
                params![id, digest], |r| r.get(0))?;
            if !verified {
                bail!("missing current deterministic verification");
            }
        }
        tx.execute("INSERT INTO workflow_decisions(task_id,digest,source,valid) VALUES (?1,?2,'local_api_unverified',1)
            ON CONFLICT(task_id) DO UPDATE SET digest=excluded.digest,source=excluded.source,valid=1",
            params![id,digest])?;
        tx.execute(
            "UPDATE tasks SET status='completed',summary=?2 WHERE id=?1",
            params![id, crate::manifest::redact(decision)],
        )?;
        tx.execute("INSERT INTO events(task_id,message) VALUES (?1,'Workflow approval recorded via unverified local API')", [id])?;
        tx.commit()?;
        Ok(())
    }
    /// Complete an approval-only task without invoking a worker.
    pub fn approve_checkpoint(&self, id: i64, decision: &str) -> Result<()> {
        let decision = decision.trim();
        if decision.is_empty() || decision.len() > 4000 {
            bail!("checkpoint decision must contain 1 to 4000 bytes");
        }
        let mut conn = self.0.lock().unwrap();
        let tx = conn.transaction()?;
        let (status, deps): (String, String) = tx.query_row(
            "SELECT status,dependencies FROM tasks WHERE id=?1",
            [id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        if status != "queued" {
            bail!("checkpoint is not queued");
        }
        for dep in serde_json::from_str::<Vec<i64>>(&deps)? {
            let state: String =
                tx.query_row("SELECT status FROM tasks WHERE id=?1", [dep], |r| r.get(0))?;
            if state != "completed" {
                bail!("checkpoint waiting for dependency {dep}");
            }
        }
        tx.execute(
            "INSERT INTO messages(task_id,author,kind,body) VALUES (?1,'local_api_unverified','checkpoint',?2)",
            params![id, crate::manifest::redact(decision)],
        )?;
        tx.execute(
            "UPDATE tasks SET status='completed',summary=?2 WHERE id=?1",
            params![id, crate::manifest::redact(decision)],
        )?;
        tx.execute(
            "INSERT INTO events(task_id,message) VALUES (?1,'Workflow checkpoint approved via unverified local API')",
            [id],
        )?;
        tx.commit()?;
        Ok(())
    }
    pub fn claim(&self, id: i64, model: &str) -> Result<bool> {
        self.claim_with_mode(id, model, false)
    }
    pub fn claim_manual(&self, id: i64, model: &str) -> Result<bool> {
        self.claim_with_mode(id, model, true)
    }
    fn claim_with_mode(&self, id: i64, model: &str, manual: bool) -> Result<bool> {
        let n = self.0.lock().unwrap().execute(
            "UPDATE tasks SET status='running', attempts=attempts+1, model=?2 WHERE id=?1 AND status='queued'
             AND (?3 OR (SELECT value FROM settings WHERE key='paused')='false')
             AND NOT EXISTS (SELECT 1 FROM json_each(tasks.dependencies) d LEFT JOIN tasks parent ON parent.id=d.value
                             WHERE parent.id IS NULL OR parent.status!='completed')",
            params![id, model, manual],
        )?;
        if n == 1 {
            self.event(
                Some(id),
                &format!(
                    "{} worker started on {model}",
                    if manual {
                        "Manually dispatched"
                    } else {
                        "Scheduled"
                    }
                ),
            )?;
        }
        Ok(n == 1)
    }
    pub fn workspace(&self, id: i64, worktree: &str, branch: &str) -> Result<()> {
        self.0.lock().unwrap().execute(
            "UPDATE tasks SET worktree=?2, branch=?3 WHERE id=?1",
            params![id, worktree, branch],
        )?;
        Ok(())
    }
    pub fn thread(&self, id: i64, thread: &str) -> Result<()> {
        self.0.lock().unwrap().execute(
            "UPDATE tasks SET thread_id=?2 WHERE id=?1",
            params![id, thread],
        )?;
        Ok(())
    }
    pub fn finish(&self, id: i64, status: &str, summary: &str, refund: bool) -> Result<()> {
        let n = self.0.lock().unwrap().execute("UPDATE tasks SET status=?2, summary=?3, attempts=MAX(0,attempts-?4) WHERE id=?1 AND status='running'", params![id,status,summary,if refund {1} else {0}])?;
        if n == 1 {
            self.event(Some(id), &format!("{status}: {summary}"))?;
            // Signals contain only identifiers and state, never worker output.
            // A signal requests examination of evidence and is not a lesson.
            let conn = self.0.lock().unwrap();
            let attempt: i64 =
                conn.query_row("SELECT attempts FROM tasks WHERE id=?1", [id], |r| r.get(0))?;
            if attempt >= 2 && !refund {
                let kind = match status {
                    "queued" | "failed" | "blocked" => Some("repeated_failure"),
                    "review" => Some("recovery"),
                    _ => None,
                };
                if let Some(kind) = kind {
                    conn.execute("INSERT OR IGNORE INTO retrospective_signals(task_id,attempt,kind) VALUES (?1,?2,?3)", params![id,attempt,kind])?;
                }
            }
        }
        Ok(())
    }
    pub fn action(&self, id: i64, from: &[&str], to: &str) -> Result<()> {
        let changed = {
            let conn = self.0.lock().unwrap();
            let old: String =
                conn.query_row("SELECT status FROM tasks WHERE id=?1", [id], |r| r.get(0))?;
            if !from.contains(&old.as_str()) {
                bail!("action not valid for {old}");
            }
            conn.execute("UPDATE tasks SET status=?2, attempts=CASE WHEN ?2='queued' THEN 0 ELSE attempts END WHERE id=?1 AND status=?3",params![id,to,old])?
        };
        if changed != 1 {
            bail!("task state changed; retry");
        }
        self.event(Some(id), &format!("Operator changed state to {to}"))?;
        Ok(())
    }
    pub fn request_rework(&self, id: i64, feedback: Option<&str>) -> Result<()> {
        let previous = self.get(id)?;
        if !["blocked", "interrupted", "review", "failed"].contains(&previous.status.as_str()) {
            bail!("task cannot be reworked from {}", previous.status);
        }
        if previous.status == "blocked"
            && Self::needs_decision(previous.summary.as_deref().unwrap_or(""))
        {
            bail!("record a human decision before continuing this task");
        }
        let summary = format!(
            "Rework requested.\nOperator feedback: {}\nPrevious result: {}",
            feedback
                .filter(|s| !s.trim().is_empty())
                .unwrap_or("Address outstanding acceptance issues."),
            previous.summary.as_deref().unwrap_or("No previous result")
        );
        self.0.lock().unwrap().execute(
            "UPDATE tasks SET status='queued', attempts=0, summary=?2 WHERE id=?1 AND status=?3",
            params![id, summary, previous.status],
        )?;
        self.event(Some(id), &summary)
    }
    pub fn resolve_decision(&self, id: i64, decision: &str) -> Result<()> {
        let decision = decision.trim();
        if decision.is_empty() || decision.chars().count() > 4000 {
            bail!("decision must contain 1 to 4000 characters");
        }
        let mut conn = self.0.lock().unwrap();
        let tx = conn.transaction()?;
        let (status, summary): (String, Option<String>) =
            tx.query_row("SELECT status,summary FROM tasks WHERE id=?1", [id], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })?;
        if status != "blocked" || !Self::needs_decision(summary.as_deref().unwrap_or("")) {
            bail!("task is not waiting for a human decision");
        }
        let result = format!(
            "Workflow decision recorded via unverified local API.\nDecision: {}\nPrevious result: {}",
            crate::manifest::redact(decision), summary.unwrap_or_default()
        );
        tx.execute(
            "INSERT INTO messages(task_id,author,kind,body) VALUES (?1,'local_api_unverified','decision',?2)",
            params![id, crate::manifest::redact(decision)],
        )?;
        tx.execute(
            "UPDATE tasks SET status='queued', attempts=0, summary=?2 WHERE id=?1",
            params![id, result],
        )?;
        tx.execute("INSERT INTO events(task_id,message) VALUES (?1,'Unverified workflow decision recorded; task queued')", [id])?;
        tx.commit()?;
        Ok(())
    }
    pub fn continue_review(&self, id: i64) -> Result<()> {
        let changed = self.0.lock().unwrap().execute(
            "UPDATE tasks SET status='queued' WHERE id=?1 AND status='blocked' AND summary LIKE 'Independent review needs human attention (changes)%'",
            [id],
        )?;
        if changed != 1 {
            bail!("task is not blocked on review changes");
        }
        self.event(
            Some(id),
            "Review continuation queued with previous findings",
        )
    }
    pub fn needs_decision(summary: &str) -> bool {
        summary.contains("NEEDS_HUMAN") || summary.contains("needs a human decision")
    }
    pub fn paused(&self) -> Result<bool> {
        Ok(self.0.lock().unwrap().query_row(
            "SELECT value FROM settings WHERE key='paused'",
            [],
            |r| r.get::<_, String>(0),
        )? == "true")
    }
    pub fn setting(&self, key: &str) -> Result<Option<String>> {
        Ok(self
            .0
            .lock()
            .unwrap()
            .query_row("SELECT value FROM settings WHERE key=?1", [key], |r| {
                r.get(0)
            })
            .optional()?)
    }
    pub fn set_setting(&self, key: &str, value: Option<&str>) -> Result<()> {
        let conn = self.0.lock().unwrap();
        if let Some(value) = value {
            conn.execute("INSERT INTO settings(key,value) VALUES (?1,?2) ON CONFLICT(key) DO UPDATE SET value=excluded.value", params![key,value])?;
        } else {
            conn.execute("DELETE FROM settings WHERE key=?1", [key])?;
        }
        Ok(())
    }
    pub fn set_paused(&self, paused: bool) -> Result<()> {
        let changed = {
            let conn = self.0.lock().unwrap();
            let current: String =
                conn.query_row("SELECT value FROM settings WHERE key='paused'", [], |row| {
                    row.get(0)
                })?;
            if (current == "true") == paused {
                false
            } else {
                conn.execute(
                    "UPDATE settings SET value=?1 WHERE key='paused'",
                    [paused.to_string()],
                )?;
                true
            }
        };
        if changed {
            self.event(
                None,
                if paused {
                    "Operator paused dispatch"
                } else {
                    "Operator resumed dispatch"
                },
            )?;
        }
        Ok(())
    }
    pub fn event(&self, task: Option<i64>, message: &str) -> Result<()> {
        let safe = crate::manifest::redact(message);
        self.0.lock().unwrap().execute(
            "INSERT INTO events(task_id,message) VALUES (?1,?2)",
            params![task, safe],
        )?;
        Ok(())
    }
    pub fn event_with_detail(&self, task: i64, message: &str, detail: &str) -> Result<()> {
        let mut conn = self.0.lock().unwrap();
        let tx = conn.transaction()?;
        tx.execute(
            "INSERT INTO events(task_id,message) VALUES (?1,?2)",
            params![task, crate::manifest::redact(message)],
        )?;
        tx.execute(
            "INSERT INTO event_details(event_id,detail) VALUES (?1,?2)",
            params![tx.last_insert_rowid(), crate::manifest::redact(detail)],
        )?;
        tx.commit()?;
        Ok(())
    }
    pub fn events(&self, task: Option<i64>) -> Result<Vec<Event>> {
        let conn = self.0.lock().unwrap();
        let mut stmt = conn.prepare("SELECT e.id,e.task_id,e.created_at,e.message,d.detail FROM events e LEFT JOIN event_details d ON d.event_id=e.id WHERE (?1 IS NULL OR e.task_id=?1) ORDER BY e.id DESC LIMIT 100")?;
        let entries = stmt
            .query_map([task], |r| {
                Ok(Event {
                    id: r.get(0)?,
                    task_id: r.get(1)?,
                    created_at: r.get(2)?,
                    message: r.get(3)?,
                    detail: r.get(4)?,
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(entries)
    }

    /// Lifecycle records only. Tool output must not displace stage transitions
    /// from the objective timeline.
    pub fn lifecycle_events(&self, task: i64) -> Result<Vec<Event>> {
        let conn = self.0.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT id,task_id,created_at,message FROM events WHERE task_id=?1 AND (
             message LIKE 'Task queued%' OR message LIKE 'Specification %' OR
             message LIKE 'Workflow attempt %' OR message LIKE 'Workflow stage %' OR
             message LIKE 'Worker dispatched%' OR
             message LIKE 'Running gate %' OR message LIKE 'Passed gate %' OR
             message LIKE 'Gate %' OR message LIKE 'Starting independent review%' OR
             message LIKE 'Starting independent security review%' OR message LIKE 'Independent security review outcome:%' OR
             message LIKE 'Independent reviewer %' OR message LIKE 'Independent review outcome:%' OR message LIKE 'Lesson #%'
             OR message LIKE 'Reviewer returned no lesson%' OR
             message LIKE 'Operator started host verification%' OR message LIKE 'Host verification %'
             OR message LIKE 'Staged verification requested%' OR message LIKE 'Workflow approval recorded%'
             OR message LIKE 'Integration requested%' OR message LIKE 'Review continuation queued%'
             OR message LIKE 'Operator changed state to%' OR message LIKE 'queued:%'
             OR message LIKE 'review:%' OR message LIKE 'failed:%' OR message LIKE 'blocked:%'
             OR message LIKE 'interrupted:%')
             ORDER BY id DESC LIMIT 500"
        )?;
        let rows = stmt.query_map([task], |r| {
            Ok(Event {
                id: r.get(0)?,
                task_id: r.get(1)?,
                created_at: r.get(2)?,
                message: r.get(3)?,
                detail: None,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn workflow_events(&self, task: i64) -> Result<Vec<Event>> {
        let conn = self.0.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT id,task_id,created_at,message FROM events
            WHERE task_id=?1 AND (message LIKE 'Workflow %' OR message LIKE 'Running gate %'
            OR message LIKE 'Passed gate %' OR message LIKE 'Gate % failed%')
            ORDER BY id DESC LIMIT 300",
        )?;
        let rows = stmt.query_map([task], |r| {
            Ok(Event {
                id: r.get(0)?,
                task_id: r.get(1)?,
                created_at: r.get(2)?,
                message: r.get(3)?,
                detail: None,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn human_decision_is_required_and_queues_without_approving() {
        let db = Db::open(Path::new(":memory:")).unwrap();
        let id = db
            .add(NewTask {
                title: "Architecture".into(),
                role: "architect".into(),
                objective: "Choose".into(),
                acceptance: "Review".into(),
                priority: 1,
                dependencies: vec![],
            })
            .unwrap();
        assert!(db.claim_manual(id, "test").unwrap());
        db.finish(
            id,
            "blocked",
            "Implementation brief needs a human decision. NEEDS_HUMAN",
            false,
        )
        .unwrap();
        assert!(db.request_rework(id, None).is_err());
        assert!(db.resolve_decision(id, "  ").is_err());
        db.resolve_decision(id, "Use the proposed versioning policy.")
            .unwrap();
        let task = db.get(id).unwrap();
        assert_eq!(task.status, "queued");
        assert_eq!(task.attempts, 0);
        assert!(task
            .summary
            .unwrap()
            .starts_with("Workflow decision recorded via unverified local API."));
        let messages = db.messages(id).unwrap();
        assert_eq!(messages.last().unwrap().kind, "decision");
        assert!(db.resolve_decision(id, "Duplicate").is_err());
    }
    #[test]
    fn workflow_events_exclude_unrelated_activity() {
        let db = Db::open(Path::new(":memory:")).unwrap();
        let id = db
            .add(NewTask {
                title: "Workflow".into(),
                role: "qa".into(),
                objective: "Check".into(),
                acceptance: "Pass".into(),
                priority: 1,
                dependencies: vec![],
            })
            .unwrap();
        db.event(Some(id), "Workflow attempt 1 started").unwrap();
        db.event(Some(id), "Command ended").unwrap();
        db.event(Some(id), "Running gate Browser smoke").unwrap();
        db.event(Some(id), "Passed gate Browser smoke").unwrap();
        let events = db.workflow_events(id).unwrap();
        assert_eq!(events.len(), 3);
        assert_eq!(events[0].message, "Passed gate Browser smoke");
        assert_eq!(events[2].message, "Workflow attempt 1 started");
    }
    #[test]
    fn event_details_are_returned_with_their_event() {
        let db = Db::open(Path::new(":memory:")).unwrap();
        let id = db
            .add(NewTask {
                title: "Test".into(),
                role: "qa".into(),
                objective: "Check".into(),
                acceptance: "Pass".into(),
                priority: 1,
                dependencies: vec![],
            })
            .unwrap();
        db.event_with_detail(id, "Command ended", "git status")
            .unwrap();
        let events = db.events(Some(id)).unwrap();
        assert_eq!(events[0].detail.as_deref(), Some("git status"));
        assert!(events[1].detail.is_none());
    }
    #[test]
    fn manual_claim_does_not_resume_the_queue() {
        let db = Db::open(Path::new(":memory:")).unwrap();
        let id = db
            .add(NewTask {
                title: "Manual".into(),
                role: "qa".into(),
                objective: "Check".into(),
                acceptance: "Pass".into(),
                priority: 1,
                dependencies: vec![],
            })
            .unwrap();
        db.set_paused(true).unwrap();
        assert!(!db.claim(id, "test").unwrap());
        assert!(db.claim_manual(id, "test").unwrap());
        assert!(db.paused().unwrap());
        assert!(!db.claim_manual(id, "test").unwrap());
    }
    #[test]
    fn rework_feedback_survives_claim() {
        let db = Db::open(Path::new(":memory:")).unwrap();
        let id = db
            .add(NewTask {
                title: "Review".into(),
                role: "qa".into(),
                objective: "Check".into(),
                acceptance: "Pass".into(),
                priority: 1,
                dependencies: vec![],
            })
            .unwrap();
        assert!(db.claim(id, "test").unwrap());
        db.finish(id, "review", "Original result", false).unwrap();
        db.request_rework(id, Some("Fix the save validation"))
            .unwrap();
        assert!(db.claim(id, "test").unwrap());
        let task = db.get(id).unwrap();
        assert!(task.summary.unwrap().contains("Fix the save validation"));
        assert!(db.request_rework(id, None).is_err());
    }
    #[test]
    fn evidence_and_approvals_are_bound_to_manifest_and_task() {
        let db = Db::open(Path::new(":memory:")).unwrap();
        let id = db
            .add(NewTask {
                title: "A".into(),
                role: "qa".into(),
                objective: "Check".into(),
                acceptance: "Report".into(),
                priority: 1,
                dependencies: vec![],
            })
            .unwrap();
        let manifest: crate::manifest::Manifest = serde_json::from_value(serde_json::json!({
            "version":1,"project_revision":"rev","graph_digest":"graph","queued_graph_digest":"queue",
            "profile_digest":"profile","config_digest":"config","guard_revision":"guard",
            "skills":{},"documents":{},"verification_policy_version":"v1","verification_policy_digest":"policy"
        })).unwrap();
        let digest = manifest.digest().unwrap();
        db.bind_run(id, &manifest).unwrap();
        let mut evidence = crate::backend::Evidence {
            version: 1,
            task_id: id,
            manifest: digest.clone(),
            revision: "wrong".into(),
            kind: "worker_report".into(),
            source: "synthetic".into(),
            status: "completed".into(),
            simulated: true,
            detail: "Bearer test".into(),
        };
        assert!(db.record_evidence(&evidence, 7).is_err());
        evidence.revision = "rev".into();
        evidence.task_id = id + 1;
        assert!(db.record_evidence(&evidence, 7).is_err());
        evidence.task_id = id;
        db.record_evidence(&evidence, 7).unwrap();
        assert_eq!(
            db.evidence_for(id).unwrap()[0].detail,
            "[redacted sensitive content]"
        );
        assert!(db.claim(id, "luna").unwrap());
        db.finish(id, "review", "report", false).unwrap();
        assert!(db.approve_bound(id, &digest, false, "review").is_err());
        evidence.kind = "deterministic_verification".into();
        evidence.status = "passed".into();
        db.record_evidence(&evidence, 7).unwrap();
        db.approve_bound(id, &digest, false, "review").unwrap();
        assert!(db.approved_for(id, &digest).unwrap());
        db.invalidate_decisions(Some("new-manifest")).unwrap();
        assert!(!db.approved_for(id, &digest).unwrap());
        assert!(db.approve_bound(id, &digest, false, "replay").is_err());
        db.record_verification(id, "tree-and-policy", "staged_verified", "synthetic")
            .unwrap();
        assert!(db.staged_verified(id, "tree-and-policy").unwrap());
        assert!(!db.staged_verified(id, "changed-policy").unwrap());
        db.record_verification(id, "pending", "staged_pending", "new attempt")
            .unwrap();
        assert!(!db.staged_verified(id, "tree-and-policy").unwrap());
    }
    #[test]
    fn restart_marks_running_tasks_interrupted() {
        let root = std::env::temp_dir().join(format!("forge-restart-test-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let path = root.join("state.db");
        let db = Db::open(&path).unwrap();
        let id = db
            .add(NewTask {
                title: "Interrupted".into(),
                role: "qa".into(),
                objective: "Check".into(),
                acceptance: "Evidence".into(),
                priority: 1,
                dependencies: vec![],
            })
            .unwrap();
        assert!(db.claim(id, "luna").unwrap());
        drop(db);
        let reopened = Db::open(&path).unwrap();
        assert_eq!(reopened.get(id).unwrap().status, "interrupted");
        assert!(!reopened.claim(id, "luna").unwrap());
        drop(reopened);
        std::fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn checkpoint_requires_completed_dependencies_and_decision() {
        let db = Db::open(Path::new(":memory:")).unwrap();
        let make = |title: &str, dependencies| NewTask {
            title: title.into(),
            role: "owner".into(),
            objective: "Review".into(),
            acceptance: "Decision".into(),
            priority: 1,
            dependencies,
        };
        let parent = db.add(make("Research", vec![])).unwrap();
        let gate = db.add(make("Decision", vec![parent])).unwrap();
        assert!(db.approve_checkpoint(gate, "accepted").is_err());
        assert!(db.claim(parent, "sol").unwrap());
        db.finish(parent, "review", "evidence", false).unwrap();
        db.action(parent, &["review"], "completed").unwrap();
        assert!(db.approve_checkpoint(gate, " ").is_err());
        db.approve_checkpoint(gate, "Reviewed evidence; accept discovery scope")
            .unwrap();
        assert_eq!(db.get(gate).unwrap().status, "completed");
        assert_eq!(db.messages(gate).unwrap()[0].kind, "checkpoint");
        assert!(db.approve_checkpoint(gate, "again").is_err());
    }
    #[test]
    fn dependencies_and_state_transitions() {
        let db = Db::open(Path::new(":memory:")).unwrap();
        let mk = |title: &str, deps: Vec<i64>| NewTask {
            title: title.into(),
            role: "qa".into(),
            objective: "Check".into(),
            acceptance: "Pass".into(),
            priority: 1,
            dependencies: deps,
        };
        assert!(db.add(mk("Missing", vec![100])).is_err());
        let id = db.add(mk("Parent", vec![])).unwrap();
        let child = db.add(mk("Child", vec![id])).unwrap();
        assert_eq!(db.get(child).unwrap().dependencies, vec![id]);
        db.set_paused(true).unwrap();
        assert!(!db.claim(id, "luna").unwrap());
        db.set_paused(false).unwrap();
        assert!(db.claim(id, "luna").unwrap());
        assert!(!db.claim(id, "luna").unwrap());
        db.finish(id, "review", "ready", false).unwrap();
        db.action(id, &["review"], "completed").unwrap();
        assert_eq!(db.get(id).unwrap().status, "completed");
        assert!(db.action(id, &["review"], "completed").is_err());
    }
}
