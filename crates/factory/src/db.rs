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

impl Db {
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
          CREATE TABLE IF NOT EXISTS settings (key TEXT PRIMARY KEY, value TEXT NOT NULL);
          INSERT OR IGNORE INTO settings VALUES ('paused','false');")?;
        let db = Self(Arc::new(Mutex::new(conn)));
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
            params![task, fingerprint, status, report],
        )?;
        Ok(())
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
            params![task, author, kind, body],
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
            let conn = self.0.lock().unwrap();
            for dep in &task.dependencies {
                if conn
                    .query_row("SELECT id FROM tasks WHERE id=?1", [dep], |r| {
                        r.get::<_, i64>(0)
                    })
                    .optional()?
                    .is_none()
                {
                    bail!("dependency {dep} does not exist");
                }
            }
            conn.execute("INSERT INTO tasks(title,role,objective,acceptance,priority,dependencies) VALUES (?1,?2,?3,?4,?5,?6)",
             params![task.title,task.role,task.objective,task.acceptance,task.priority,serde_json::to_string(&task.dependencies)?])?;
            conn.last_insert_rowid()
        };
        self.event(Some(id), "Task queued")?;
        Ok(id)
    }
    pub fn claim(&self, id: i64, model: &str) -> Result<bool> {
        self.claim_with_mode(id, model, false)
    }
    pub fn claim_manual(&self, id: i64, model: &str) -> Result<bool> {
        self.claim_with_mode(id, model, true)
    }
    fn claim_with_mode(&self, id: i64, model: &str, manual: bool) -> Result<bool> {
        let n = self.0.lock().unwrap().execute(
            "UPDATE tasks SET status='running', attempts=attempts+1, model=?2 WHERE id=?1 AND status='queued' AND (?3 OR (SELECT value FROM settings WHERE key='paused')='false')",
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
            "Human decision recorded.\nDecision: {decision}\nPrevious result: {}",
            summary.unwrap_or_default()
        );
        tx.execute(
            "INSERT INTO messages(task_id,author,kind,body) VALUES (?1,'human','decision',?2)",
            params![id, decision],
        )?;
        tx.execute(
            "UPDATE tasks SET status='queued', attempts=0, summary=?2 WHERE id=?1",
            params![id, result],
        )?;
        tx.execute("INSERT INTO events(task_id,message) VALUES (?1,'Human decision recorded; task queued')", [id])?;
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
        self.0.lock().unwrap().execute(
            "UPDATE settings SET value=?1 WHERE key='paused'",
            [paused.to_string()],
        )?;
        self.event(
            None,
            if paused {
                "Operator paused dispatch"
            } else {
                "Operator resumed dispatch"
            },
        )
    }
    pub fn event(&self, task: Option<i64>, message: &str) -> Result<()> {
        let safe: String = message.chars().take(16000).collect();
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
            params![task, message],
        )?;
        tx.execute(
            "INSERT INTO event_details(event_id,detail) VALUES (?1,?2)",
            params![tx.last_insert_rowid(), detail],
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
            .starts_with("Human decision recorded."));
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
