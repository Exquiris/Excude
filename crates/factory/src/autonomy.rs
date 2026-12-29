//! Bounded objective graphs and their durable execution state.
use crate::{config::Profile, db::Db};
use anyhow::{bail, Context, Result};
use rusqlite::{params, OptionalExtension, Transaction};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeMap;

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Contract {
    pub version: u32,
    pub repository: String,
    pub roles: Vec<String>,
    pub models: Vec<String>,
    pub provider: String,
    pub max_workers: usize,
    pub max_followups: usize,
    pub max_depth: usize,
    pub max_attempts: usize,
    pub timeout_secs: u64,
    pub independent_review: bool,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Start {
    pub title: String,
    pub objective: String,
    pub acceptance: String,
    pub role: String,
    pub contract: Contract,
    pub scenario: Scenario,
}
#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Scenario {
    Simple,
    Parallel,
    Blocker,
}
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Proposal {
    pub title: String,
    pub reason: String,
    pub outcome: String,
    pub acceptance: String,
    pub role: String,
    pub dependencies: Vec<i64>,
    pub evidence: Vec<String>,
}

fn bounded(s: &str, max: usize) -> bool {
    !s.trim().is_empty() && s.len() <= max
}
impl Contract {
    fn validate(&self, repo: &str, profile: &Profile, role: &str, provider: &str) -> Result<()> {
        if self.version != 1
            || self.provider != provider
            || !["mock", "codex"].contains(&self.provider.as_str())
            || self.repository != repo
            || !self.independent_review
            || !(1..=16).contains(&self.max_workers)
            || self.max_followups > 32
            || self.max_depth > 4
            || !(1..=5).contains(&self.max_attempts)
            || !(1..=86400).contains(&self.timeout_secs)
            || self.roles.is_empty()
            || self.models.is_empty()
            || self
                .models
                .iter()
                .any(|m| !["luna", "sol", "astra"].contains(&m.as_str()))
            || self
                .roles
                .iter()
                .any(|r| !profile.roles.contains(r) || profile.approval_roles.contains(r))
            || !self.roles.contains(&role.to_string())
        {
            bail!("invalid objective execution contract");
        }
        Ok(())
    }
}

impl Db {
    pub fn init_autonomy(&self) -> Result<()> {
        self.0.lock().unwrap().execute_batch(
            "CREATE TABLE IF NOT EXISTS objectives (
                id INTEGER PRIMARY KEY, contract TEXT NOT NULL, title TEXT NOT NULL,
                scenario TEXT NOT NULL, status TEXT NOT NULL, created INTEGER NOT NULL DEFAULT (unixepoch()),
                decision TEXT);
             CREATE TABLE IF NOT EXISTS objective_tasks (
                task_id INTEGER PRIMARY KEY REFERENCES tasks(id), objective_id INTEGER NOT NULL REFERENCES objectives(id),
                depth INTEGER NOT NULL, parent_id INTEGER REFERENCES tasks(id));
             CREATE TABLE IF NOT EXISTS proposals (
                id INTEGER PRIMARY KEY, objective_id INTEGER NOT NULL REFERENCES objectives(id),
                origin INTEGER NOT NULL REFERENCES tasks(id), fingerprint TEXT NOT NULL,
                body TEXT NOT NULL, status TEXT NOT NULL, reason TEXT NOT NULL,
                task_id INTEGER REFERENCES tasks(id), UNIQUE(objective_id,fingerprint));
             CREATE TABLE IF NOT EXISTS objective_events (
                id INTEGER PRIMARY KEY, objective_id INTEGER NOT NULL REFERENCES objectives(id),
                kind TEXT NOT NULL, detail TEXT NOT NULL, created INTEGER NOT NULL DEFAULT (unixepoch()));
             CREATE TABLE IF NOT EXISTS objective_messages (
                id INTEGER PRIMARY KEY, objective_id INTEGER NOT NULL REFERENCES objectives(id),
                task_id INTEGER REFERENCES tasks(id), author TEXT NOT NULL, kind TEXT NOT NULL,
                body TEXT NOT NULL, reply_to INTEGER REFERENCES objective_messages(id),
                status TEXT NOT NULL DEFAULT 'open');
             CREATE TABLE IF NOT EXISTS objective_contract_versions (
                objective_id INTEGER NOT NULL REFERENCES objectives(id), revision INTEGER NOT NULL,
                contract TEXT NOT NULL, reason TEXT NOT NULL, created INTEGER NOT NULL DEFAULT (unixepoch()),
                PRIMARY KEY(objective_id,revision));
             CREATE TABLE IF NOT EXISTS objective_plan_imports (
                digest TEXT PRIMARY KEY, objective_id INTEGER NOT NULL UNIQUE REFERENCES objectives(id),
                task_ids TEXT NOT NULL);
             INSERT OR IGNORE INTO objective_contract_versions(objective_id,revision,contract,reason)
                SELECT id,1,contract,'Initial mock contract' FROM objectives;"
        )?;
        Ok(())
    }

    /// Import a fixed graph. It remains paused until an operator reviews and
    /// explicitly resumes it.
    pub fn import_mock_plan(
        &self,
        plan: &crate::objective_plan::Plan,
        cfg: &crate::config::Config,
        profile: &Profile,
    ) -> Result<Value> {
        if cfg.provider.mode != "mock" || profile.manifest_required {
            bail!("fixed objective import requires non-manifest mock mode");
        }
        self.import_plan(plan, cfg, profile)
    }

    pub fn import_live_plan(
        &self,
        plan: &crate::objective_plan::Plan,
        cfg: &crate::config::Config,
        profile: &Profile,
    ) -> Result<Value> {
        if cfg.provider.mode != "codex" || profile.mock_only || profile.manifest_required {
            bail!("live objective import requires a supported Codex project profile");
        }
        // A single terminal branch gives the final review one complete tree to
        // verify and lets the operator accept the objective in one integration.
        let referenced: std::collections::BTreeSet<_> = plan
            .tasks
            .iter()
            .flat_map(|task| task.depends_on.iter())
            .collect();
        let terminals = plan
            .tasks
            .iter()
            .filter(|task| !referenced.contains(&task.key))
            .count();
        if terminals != 1 {
            bail!("a live objective plan must converge on one final task that includes all planned work");
        }
        let final_task = plan
            .tasks
            .iter()
            .find(|task| !referenced.contains(&task.key))
            .context("live objective final task is missing")?;
        if !profile.gates.iter().any(|gate| {
            gate.when_exists.is_none()
                && (gate.roles.is_empty() || gate.roles.contains(&final_task.role))
        }) {
            bail!(
                "the final live objective task needs an unconditional configured verification gate"
            );
        }
        self.import_plan(plan, cfg, profile)
    }

    fn import_plan(
        &self,
        plan: &crate::objective_plan::Plan,
        cfg: &crate::config::Config,
        profile: &Profile,
    ) -> Result<Value> {
        let order = crate::objective_plan::validate(plan, cfg, profile)?;
        let roles: Vec<String> = plan
            .tasks
            .iter()
            .map(|t| t.role.clone())
            .collect::<std::collections::BTreeSet<_>>()
            .into_iter()
            .collect();
        let contract = Contract {
            version: 1,
            repository: plan.repository.clone(),
            roles,
            models: vec!["luna".into(), "sol".into(), "astra".into()],
            provider: cfg.provider.mode.clone(),
            max_workers: plan.max_workers,
            max_followups: plan.max_followups,
            max_depth: plan.max_depth,
            max_attempts: plan.max_attempts,
            timeout_secs: plan.timeout_secs,
            independent_review: true,
        };
        for task in &plan.tasks {
            contract.validate(&plan.repository, profile, &task.role, &cfg.provider.mode)?;
        }
        let digest = crate::manifest::digest(&serde_json::to_vec(plan)?);
        let mut conn = self.0.lock().unwrap();
        let tx = conn.transaction()?;
        let existing: Option<(i64, String)> = tx
            .query_row(
                "SELECT objective_id,task_ids FROM objective_plan_imports WHERE digest=?1",
                [&digest],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        if let Some((id, raw)) = existing {
            return Ok(
                json!({"id":id,"task_ids":serde_json::from_str::<Value>(&raw)?,
                "digest":digest,"reused":true,"execution":cfg.provider.mode}),
            );
        }
        tx.execute(
            "INSERT INTO objectives(contract,title,scenario,status) VALUES (?1,?2,'\"simple\"','paused')",
            params![serde_json::to_string(&contract)?, plan.title])?;
        let id = tx.last_insert_rowid();
        tx.execute(
            "INSERT INTO objective_contract_versions(objective_id,revision,contract,reason)
            VALUES (?1,1,?2,'Initial fixed plan')",
            params![id, serde_json::to_string(&contract)?],
        )?;
        let ids = insert_plan_tasks(&tx, id, plan, order)?;
        tx.execute(
            "INSERT INTO objective_plan_imports(digest,objective_id,task_ids) VALUES (?1,?2,?3)",
            params![digest, id, serde_json::to_string(&ids)?],
        )?;
        tx.execute(
            "INSERT INTO objective_events(objective_id,kind,detail) VALUES (?1,'plan_imported',?2)",
            params![
                id,
                format!(
                    "Fixed {} plan {digest}; local API identity unverified",
                    cfg.provider.mode
                )
            ],
        )?;
        tx.commit()?;
        Ok(
            json!({"id":id,"task_ids":ids,"digest":digest,"reused":false,"execution":cfg.provider.mode}),
        )
    }

    pub fn start_objective(&self, start: Start, repo: &str, profile: &Profile) -> Result<i64> {
        start
            .contract
            .validate(repo, profile, &start.role, "mock")?;
        if !bounded(&start.title, 200)
            || !bounded(&start.objective, 32000)
            || !bounded(&start.acceptance, 16000)
        {
            bail!("invalid objective text");
        }
        let mut conn = self.0.lock().unwrap();
        let tx = conn.transaction()?;
        tx.execute(
            "INSERT INTO objectives(contract,title,scenario,status) VALUES (?1,?2,?3,'active')",
            params![
                serde_json::to_string(&start.contract)?,
                start.title,
                serde_json::to_string(&start.scenario)?
            ],
        )?;
        let id = tx.last_insert_rowid();
        tx.execute("INSERT INTO objective_contract_versions(objective_id,revision,contract,reason) VALUES (?1,1,?2,'Initial mock contract')",
            params![id,serde_json::to_string(&start.contract)?])?;
        tx.execute("INSERT INTO tasks(title,role,objective,acceptance,priority,dependencies) VALUES (?1,?2,?3,?4,1,'[]')",
            params![start.title,start.role,start.objective,start.acceptance])?;
        let task = tx.last_insert_rowid();
        tx.execute(
            "INSERT INTO objective_tasks VALUES (?1,?2,0,NULL)",
            params![task, id],
        )?;
        tx.execute("INSERT INTO objective_events(objective_id,kind,detail) VALUES (?1,'authorized','local API, unverified operator identity')",[id])?;
        tx.commit()?;
        Ok(id)
    }

    pub fn objective_for_task(&self, task: i64) -> Result<Option<i64>> {
        Ok(self
            .0
            .lock()
            .unwrap()
            .query_row(
                "SELECT objective_id FROM objective_tasks WHERE task_id=?1",
                [task],
                |r| r.get(0),
            )
            .optional()?)
    }

    /// Follow-ups are permitted only for an active, explicitly bounded live
    /// objective with a final task that has not started. The final task remains
    /// the single integration branch and depends on every accepted follow-up.
    pub fn live_followup_context(&self, task: i64) -> Result<Option<String>> {
        let conn = self.0.lock().unwrap();
        let row: Option<(i64, String, i64)> = conn.query_row(
            "SELECT o.id,o.contract,x.depth FROM objectives o JOIN objective_tasks x ON x.objective_id=o.id
             WHERE x.task_id=?1 AND o.status='active' AND json_extract(o.contract,'$.provider')='codex'",
            [task], |r| Ok((r.get(0)?,r.get(1)?,r.get(2)?))).optional()?;
        let Some((id, raw, depth)) = row else {
            return Ok(None);
        };
        let contract: Contract = serde_json::from_str(&raw)?;
        if depth as usize >= contract.max_depth || contract.max_followups == 0 {
            return Ok(None);
        }
        let mut stmt = conn.prepare(
            "SELECT t.id,t.title,t.status,t.dependencies FROM tasks t JOIN objective_tasks x ON x.task_id=t.id
             WHERE x.objective_id=?1 ORDER BY t.id")?;
        let rows = stmt
            .query_map([id], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, String>(3)?,
                ))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let dependencies: std::collections::BTreeSet<i64> = rows
            .iter()
            .map(|r| serde_json::from_str::<Vec<i64>>(&r.3))
            .collect::<serde_json::Result<Vec<_>>>()?
            .into_iter()
            .flatten()
            .collect();
        let terminals: Vec<_> = rows
            .iter()
            .filter(|r| !dependencies.contains(&r.0))
            .collect();
        if terminals.len() != 1 || terminals[0].0 == task || terminals[0].2 != "queued" {
            return Ok(None);
        }
        Ok(Some(json!({"origin":task,"final_task":terminals[0].0,"roles":contract.roles,
            "tasks":rows.iter().map(|r| json!({"id":r.0,"title":r.1,"status":r.2})).collect::<Vec<_>>()}).to_string()))
    }

    /// Shared context is advisory. Notes cannot authorize tasks or change the contract.
    pub fn agent_board_context(&self, task: i64) -> Result<Option<String>> {
        let conn = self.0.lock().unwrap();
        let objective: Option<i64> = conn.query_row(
            "SELECT o.id FROM objectives o JOIN objective_tasks x ON x.objective_id=o.id
             WHERE x.task_id=?1 AND o.status='active' AND json_extract(o.contract,'$.provider')='codex'",
            [task], |r| r.get(0)).optional()?;
        let Some(id) = objective else { return Ok(None) };
        let mut tasks = conn.prepare(
            "SELECT t.id,t.title,t.role,t.status FROM tasks t JOIN objective_tasks x ON x.task_id=t.id
             WHERE x.objective_id=?1 ORDER BY t.id LIMIT 96")?;
        let tasks = tasks.query_map([id], |r| Ok(json!({"id":r.get::<_,i64>(0)?,
            "title":r.get::<_,String>(1)?,"role":r.get::<_,String>(2)?,"status":r.get::<_,String>(3)?})))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let mut notes = conn.prepare(
            "SELECT task_id,author,body FROM objective_messages WHERE objective_id=?1
             AND author LIKE 'agent:%' ORDER BY id DESC LIMIT 12",
        )?;
        let notes = notes
            .query_map([id], |r| {
                Ok(json!({"task":r.get::<_,Option<i64>>(0)?,
            "author":r.get::<_,String>(1)?,"note":r.get::<_,String>(2)?}))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(Some(json!({"tasks":tasks,"notes":notes}).to_string()))
    }

    pub fn record_agent_notes(&self, task: i64, stage: &str, notes: &[String]) -> Result<()> {
        if notes.len() > 4 || notes.iter().any(|n| !bounded(n, 800)) {
            bail!("invalid agent notes");
        }
        let mut conn = self.0.lock().unwrap();
        let tx = conn.transaction()?;
        let id: i64 = tx.query_row(
            "SELECT o.id FROM objectives o JOIN objective_tasks x ON x.objective_id=o.id
             JOIN tasks t ON t.id=x.task_id WHERE x.task_id=?1 AND t.status='running'
             AND o.status='active' AND json_extract(o.contract,'$.provider')='codex'",
            [task],
            |r| r.get(0),
        )?;
        for note in notes {
            let note = crate::manifest::redact(note);
            let author = format!("agent:{stage}");
            tx.execute("INSERT INTO objective_messages(objective_id,task_id,author,kind,body)
                SELECT ?1,?2,?3,'finding',?4 WHERE NOT EXISTS
                (SELECT 1 FROM objective_messages WHERE objective_id=?1 AND task_id=?2 AND author=?3 AND body=?4)",
                params![id,task,author,note])?;
        }
        tx.commit()?;
        Ok(())
    }

    pub fn record_live_followups(&self, task: i64, proposals: &[Proposal]) -> Result<()> {
        if proposals.len() > 8 {
            bail!("too many follow-up proposals in one review");
        }
        let mut conn = self.0.lock().unwrap();
        let tx = conn.transaction()?;
        let (id, raw, depth): (i64, String, i64) = tx.query_row(
            "SELECT o.id,o.contract,x.depth FROM objectives o JOIN objective_tasks x ON x.objective_id=o.id
             JOIN tasks t ON t.id=x.task_id WHERE x.task_id=?1 AND o.status='active'
             AND t.status='running' AND json_extract(o.contract,'$.provider')='codex'",
            [task], |r| Ok((r.get(0)?,r.get(1)?,r.get(2)?)))?;
        let contract: Contract = serde_json::from_str(&raw)?;
        let mut stmt = tx.prepare(
            "SELECT t.id,t.status,t.dependencies FROM tasks t JOIN objective_tasks x ON x.task_id=t.id
             WHERE x.objective_id=?1")?;
        let rows = stmt
            .query_map([id], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                ))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        drop(stmt);
        let dependencies: std::collections::BTreeSet<i64> = rows
            .iter()
            .map(|r| serde_json::from_str::<Vec<i64>>(&r.2))
            .collect::<serde_json::Result<Vec<_>>>()?
            .into_iter()
            .flatten()
            .collect();
        let terminals: Vec<_> = rows
            .iter()
            .filter(|r| !dependencies.contains(&r.0))
            .collect();
        if terminals.len() != 1 || terminals[0].0 == task || terminals[0].1 != "queued" {
            bail!("follow-ups require a queued final integration task");
        }
        let terminal = terminals[0].0;
        let mut terminal_deps: Vec<i64> = serde_json::from_str(&terminals[0].2)?;
        for proposal in proposals {
            // A child must follow its originating task and cannot depend on the
            // final task, which will itself depend on the child.
            if !proposal.dependencies.contains(&task) || proposal.dependencies.contains(&terminal) {
                bail!("follow-up must depend on its origin and cannot depend on the final task");
            }
            if let Some(child) = insert_proposal(&tx, id, task, depth, &contract, proposal)? {
                terminal_deps.push(child);
            }
        }
        tx.execute(
            "UPDATE tasks SET dependencies=?2 WHERE id=?1 AND status='queued'",
            params![terminal, serde_json::to_string(&terminal_deps)?],
        )?;
        tx.commit()?;
        Ok(())
    }

    pub fn managed_tasks(&self) -> Result<BTreeMap<i64, i64>> {
        let conn = self.0.lock().unwrap();
        let mut query = conn.prepare("SELECT task_id,objective_id FROM objective_tasks")?;
        let rows = query.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn objective_dispatch(&self, task: i64, model: Option<&str>) -> Result<()> {
        let conn = self.0.lock().unwrap();
        let row: Option<(i64,String,String,i64)> = conn.query_row(
            "SELECT o.id,o.contract,o.status,COALESCE(d.started,o.created) FROM objectives o JOIN objective_tasks t ON t.objective_id=o.id LEFT JOIN objective_deliveries d ON d.objective_id=o.id WHERE t.task_id=?1",
            [task], |r| Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?))).optional()?;
        let Some((id, raw, status, created)) = row else {
            return Ok(());
        };
        let contract: Contract = serde_json::from_str(&raw)?;
        let now: i64 = conn.query_row("SELECT unixepoch()", [], |r| r.get(0))?;
        if status != "active" || now >= created + contract.timeout_secs as i64 {
            bail!("objective paused, stopped or expired");
        }
        if let Some(model) = model {
            if !contract.models.iter().any(|m| m == model) {
                bail!("model outside objective contract");
            }
        }
        let attempts: usize =
            conn.query_row("SELECT attempts FROM tasks WHERE id=?1", [task], |r| {
                r.get(0)
            })?;
        if attempts >= contract.max_attempts {
            bail!("objective attempt limit reached");
        }
        let active: usize = conn.query_row("SELECT count(*) FROM tasks t JOIN objective_tasks x ON x.task_id=t.id WHERE x.objective_id=?1 AND t.status='running'",[id],|r| r.get(0))?;
        if active >= contract.max_workers {
            bail!("objective worker limit reached");
        }
        Ok(())
    }

    pub fn expire_objectives(&self) -> Result<()> {
        let mut conn = self.0.lock().unwrap();
        let tx = conn.transaction()?;
        let ids = {
            let mut stmt = tx.prepare("SELECT o.id FROM objectives o LEFT JOIN objective_deliveries d ON d.objective_id=o.id WHERE o.status IN ('active','paused') AND COALESCE(d.started,o.created) + json_extract(o.contract,'$.timeout_secs') <= unixepoch()")?;
            let rows = stmt.query_map([], |r| r.get::<_, i64>(0))?;
            rows.collect::<rusqlite::Result<Vec<_>>>()?
        };
        for id in ids {
            tx.execute("UPDATE objectives SET status='escalated' WHERE id=?1", [id])?;
            tx.execute("INSERT INTO objective_events(objective_id,kind,detail) VALUES (?1,'expired','Execution deadline reached')",[id])?;
        }
        tx.commit()?;
        Ok(())
    }

    // Called only after a trusted mock execution has been claimed. The origin
    // is the runtime's task ID and cannot be selected by a worker API.
    pub fn finish_mock_objective(&self, origin: i64) -> Result<()> {
        let mut conn = self.0.lock().unwrap();
        let tx = conn.transaction()?;
        let row: Option<(i64, i64, String, String, String)> = tx
            .query_row(
                "SELECT o.id,x.depth,o.contract,o.scenario,o.status FROM objectives o
             JOIN objective_tasks x ON x.objective_id=o.id JOIN tasks t ON t.id=x.task_id
             WHERE x.task_id=?1 AND t.status='running'",
                [origin],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
            )
            .optional()?;
        let Some((id, depth, raw, scenario, status)) = row else {
            bail!("no active objective execution");
        };
        let contract: Contract = serde_json::from_str(&raw)?;
        let scenario: Scenario = serde_json::from_str(&scenario)?;
        let role: String =
            tx.query_row("SELECT role FROM tasks WHERE id=?1", [origin], |r| r.get(0))?;
        let now: i64 = tx.query_row("SELECT unixepoch()", [], |r| r.get(0))?;
        if status == "cancelled"
            || status == "escalated"
            || status == "rejected"
            || now >= {
                let created: i64 =
                    tx.query_row("SELECT created FROM objectives WHERE id=?1", [id], |r| {
                        r.get(0)
                    })?;
                created + contract.timeout_secs as i64
            }
        {
            tx.execute("UPDATE tasks SET status='interrupted',summary='Objective stopped or expired' WHERE id=?1",[origin])?;
            tx.commit()?;
            return Ok(());
        }
        // The mock reviewer checks runtime evidence independently of the
        // worker's success message. It cannot verify real code or isolation.
        let (acceptance, deps, attempts): (String, String, usize) = tx.query_row(
            "SELECT acceptance,dependencies,attempts FROM tasks WHERE id=?1",
            [origin],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )?;
        let mut review_ok = bounded(&acceptance, 16000)
            && contract.roles.contains(&role)
            && attempts <= contract.max_attempts
            && contract.independent_review;
        for dependency in serde_json::from_str::<Vec<i64>>(&deps)? {
            let valid: bool = tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM tasks t JOIN objective_tasks x ON x.task_id=t.id WHERE t.id=?1 AND x.objective_id=?2 AND t.status='completed')",
                params![dependency,id], |r| r.get(0))?;
            review_ok &= valid;
        }
        if !review_ok {
            tx.execute(
                "UPDATE tasks SET status='blocked',summary='Mock verification failed' WHERE id=?1",
                [origin],
            )?;
            tx.execute("UPDATE objectives SET status='escalated' WHERE id=?1", [id])?;
            tx.execute("INSERT INTO objective_events(objective_id,kind,detail) VALUES (?1,'mock_review_failed',?2)",params![id,format!("task:{origin}")])?;
            tx.commit()?;
            return Ok(());
        }
        let proposals = crate::provider::mock_proposals(scenario, depth, origin, &role);
        for proposal in proposals {
            insert_proposal(&tx, id, origin, depth, &contract, &proposal)?;
        }
        if matches!(scenario, Scenario::Blocker) && depth == 0 {
            tx.execute("INSERT INTO objective_messages(objective_id,task_id,author,kind,body) VALUES (?1,?2,'mock_runtime','blocker','Synthetic blocker requires investigation')",params![id,origin])?;
        }
        if matches!(scenario, Scenario::Blocker) && depth > 0 {
            tx.execute("UPDATE objective_messages SET status='resolved' WHERE objective_id=?1 AND kind='blocker' AND author='mock_runtime'",[id])?;
        }
        tx.execute("UPDATE tasks SET status='completed',summary='Simulated implementation and independent review passed; no files changed' WHERE id=?1",[origin])?;
        tx.execute("INSERT INTO objective_events(objective_id,kind,detail) VALUES (?1,'mock_review_passed',?2)",params![id,format!("task:{origin}")])?;
        let remaining: i64 = tx.query_row("SELECT count(*) FROM tasks t JOIN objective_tasks x ON x.task_id=t.id WHERE x.objective_id=?1 AND t.status!='completed'",[id],|r| r.get(0))?;
        let blockers: i64 = tx.query_row(
            "SELECT count(*) FROM objective_messages WHERE objective_id=?1 AND kind='blocker' AND author='mock_runtime' AND status='open'",
            [id], |r| r.get(0))?;
        if blockers > 0 && remaining == 0 {
            tx.execute(
                "UPDATE objectives SET status='escalated' WHERE id=?1 AND status='active'",
                [id],
            )?;
        } else if remaining == 0 {
            tx.execute(
                "UPDATE objectives SET status='ready' WHERE id=?1 AND status='active'",
                [id],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    /// A live fixed-plan task is accepted only after the real provider path has
    /// run its configured gates and independent reviewer. No mock proposals or
    /// simulated evidence are generated here.
    pub fn finish_live_objective_task(
        &self,
        task_id: i64,
        status: &str,
        summary: &str,
        refund: bool,
    ) -> Result<()> {
        if !["completed", "queued", "blocked", "failed", "interrupted"].contains(&status) {
            bail!("invalid live objective task result");
        }
        let mut conn = self.0.lock().unwrap();
        let tx = conn.transaction()?;
        let (objective, objective_status, contract_raw): (i64, String, String) = tx.query_row(
            "SELECT o.id,o.status,o.contract FROM objectives o JOIN objective_tasks x ON x.objective_id=o.id WHERE x.task_id=?1",
            [task_id],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )?;
        let contract: Contract = serde_json::from_str(&contract_raw)?;
        let objective_is_active = objective_status == "active";
        let attempts: usize =
            tx.query_row("SELECT attempts FROM tasks WHERE id=?1", [task_id], |row| {
                row.get(0)
            })?;
        let exhausted_retry = status == "queued" && attempts >= contract.max_attempts;
        let stored_status = if !objective_is_active && status == "completed" {
            "interrupted"
        } else if exhausted_retry {
            "failed"
        } else {
            status
        };
        let stored_summary = if exhausted_retry {
            format!("Objective attempt limit reached: {summary}")
        } else if objective_is_active {
            summary.to_owned()
        } else {
            "Objective stopped before this task output could be accepted".to_owned()
        };
        let changed = tx.execute(
            "UPDATE tasks SET status=?2,summary=?3,attempts=MAX(0,attempts-?4) WHERE id=?1 AND status='running'",
            params![task_id,stored_status,crate::manifest::redact(&stored_summary),refund],
        )?;
        if changed != 1 {
            bail!("objective task is no longer running");
        }
        tx.execute(
            "INSERT INTO events(task_id,message) VALUES (?1,?2)",
            params![
                task_id,
                crate::manifest::redact(&format!("{stored_status}: {stored_summary}"))
            ],
        )?;
        if objective_is_active && stored_status == "completed" {
            tx.execute(
                "INSERT INTO events(task_id,message) VALUES (?1,'Accepted objective task output after verification and independent review')",
                [task_id],
            )?;
            let unfinished: i64 = tx.query_row(
                "SELECT count(*) FROM tasks t JOIN objective_tasks x ON x.task_id=t.id WHERE x.objective_id=?1 AND t.status!='completed'",
                [objective],
                |row| row.get(0),
            )?;
            if unfinished == 0 {
                tx.execute(
                    "UPDATE objectives SET status='ready' WHERE id=?1 AND status='active'",
                    [objective],
                )?;
                tx.execute(
                    "INSERT INTO objective_events(objective_id,kind,detail) VALUES (?1,'verification_ready','All planned tasks passed their configured verification and independent review')",
                    [objective],
                )?;
            }
        } else if objective_is_active && stored_status != "queued" {
            tx.execute(
                "UPDATE objectives SET status='escalated' WHERE id=?1 AND status='active'",
                [objective],
            )?;
            tx.execute(
                "INSERT INTO objective_events(objective_id,kind,detail) VALUES (?1,'task_blocked',?2)",
                params![objective, format!("Task #{task_id} ended {stored_status}")],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    pub fn record_live_integration(&self, objective: i64, action: &str) -> Result<()> {
        let conn = self.0.lock().unwrap();
        let kind = match action {
            "accept" => "integration_accepted",
            "reject" => "integration_rejected",
            _ => bail!("invalid live objective integration decision"),
        };
        conn.execute(
            "INSERT INTO objective_events(objective_id,kind,detail) VALUES (?1,?2,'Operator decision recorded via local dashboard')",
            params![objective, kind],
        )?;
        Ok(())
    }

    /// Mock-only operator amendment. Historical versions and rejected proposals
    /// remain visible. Reconsideration is explicit and revalidates the proposal.
    #[allow(clippy::too_many_arguments)]
    pub fn amend_objective(
        &self,
        id: i64,
        expected_revision: i64,
        contract: Contract,
        reason: &str,
        retry_proposals: &[i64],
        repo: &str,
        profile: &Profile,
    ) -> Result<i64> {
        if !bounded(reason, 4000) || retry_proposals.len() > 32 {
            bail!("amendment requires a bounded reason and proposal list");
        }
        let mut conn = self.0.lock().unwrap();
        let tx = conn.transaction()?;
        let fixture: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM objective_deliveries WHERE objective_id=?1)",
            [id],
            |r| r.get(0),
        )?;
        if fixture {
            bail!("use fixture objective actions for this delivery");
        }
        let (status,created,root_role): (String,i64,String) = tx.query_row(
            "SELECT o.status,o.created,t.role FROM objectives o JOIN objective_tasks x ON x.objective_id=o.id JOIN tasks t ON t.id=x.task_id WHERE o.id=?1 AND x.depth=0",
            [id], |r| Ok((r.get(0)?,r.get(1)?,r.get(2)?)))?;
        if !["paused", "escalated"].contains(&status.as_str()) {
            bail!("pause or escalate the objective before amending");
        }
        contract.validate(repo, profile, &root_role, "mock")?;
        let running: i64 = tx.query_row("SELECT count(*) FROM tasks t JOIN objective_tasks x ON x.task_id=t.id WHERE x.objective_id=?1 AND t.status='running'",[id],|r|r.get(0))?;
        if running != 0 {
            bail!("wait for running workers to finish");
        }
        let now: i64 = tx.query_row("SELECT unixepoch()", [], |r| r.get(0))?;
        if created + contract.timeout_secs as i64 <= now {
            bail!("amended deadline has expired");
        }
        let mut q = tx.prepare("SELECT t.role,t.attempts,x.depth FROM tasks t JOIN objective_tasks x ON x.task_id=t.id WHERE x.objective_id=?1")?;
        let tasks = q
            .query_map([id], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, usize>(1)?,
                    r.get::<_, usize>(2)?,
                ))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        drop(q);
        if tasks.iter().any(|(role, attempt, depth)| {
            !contract.roles.contains(role)
                || *attempt > contract.max_attempts
                || *depth > contract.max_depth
        }) || tasks.len().saturating_sub(1) > contract.max_followups
        {
            bail!("amendment excludes existing work");
        }
        let current: i64 = tx.query_row("SELECT coalesce(max(revision),0) FROM objective_contract_versions WHERE objective_id=?1",[id],|r|r.get(0))?;
        if current != expected_revision {
            bail!("contract revision changed; inspect the current contract");
        }
        let revision = current + 1;
        let raw = serde_json::to_string(&contract)?;
        tx.execute("INSERT INTO objective_contract_versions(objective_id,revision,contract,reason) VALUES (?1,?2,?3,?4)",
            params![id,revision,raw,crate::manifest::redact(reason)])?;
        tx.execute(
            "UPDATE objectives SET contract=?2 WHERE id=?1",
            params![id, raw],
        )?;
        for proposal_id in retry_proposals {
            let (origin,depth,body): (i64,i64,String) = tx.query_row(
                "SELECT p.origin,x.depth,p.body FROM proposals p JOIN objective_tasks x ON x.task_id=p.origin WHERE p.id=?1 AND p.objective_id=?2 AND p.status='rejected'",
                params![proposal_id,id],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?)))?;
            let proposal: Proposal = serde_json::from_str(&body)?;
            tx.execute("UPDATE proposals SET status='superseded',fingerprint=fingerprint || ?2 WHERE id=?1",
                params![proposal_id,format!("|revision:{revision}")])?;
            insert_proposal(&tx, id, origin, depth, &contract, &proposal)?;
        }
        tx.execute("UPDATE tasks SET status='queued' WHERE status IN ('blocked','interrupted','failed') AND attempts < ?2 AND id IN (SELECT task_id FROM objective_tasks WHERE objective_id=?1)",
            params![id,contract.max_attempts])?;
        tx.execute("UPDATE objectives SET status='paused' WHERE id=?1", [id])?;
        tx.execute("INSERT INTO objective_events(objective_id,kind,detail) VALUES (?1,'contract_amended',?2)",
            params![id,format!("Revision {revision}: {}",crate::manifest::redact(reason))])?;
        tx.commit()?;
        Ok(revision)
    }

    pub fn objective_action(&self, id: i64, action: &str, decision: Option<&str>) -> Result<()> {
        let mut conn = self.0.lock().unwrap();
        let tx = conn.transaction()?;
        let fixture: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM objective_deliveries WHERE objective_id=?1)",
            [id],
            |r| r.get(0),
        )?;
        if fixture {
            bail!("use fixture objective actions for this delivery");
        }
        let status: String = tx
            .query_row("SELECT status FROM objectives WHERE id=?1", [id], |r| {
                r.get(0)
            })
            .context("objective not found")?;
        if action == "retry" {
            if status != "escalated" {
                bail!("only an escalated objective can retry failed tasks");
            }
            let contract_raw: String =
                tx.query_row("SELECT contract FROM objectives WHERE id=?1", [id], |r| {
                    r.get(0)
                })?;
            let contract: Contract = serde_json::from_str(&contract_raw)?;
            let running: i64 = tx.query_row(
                "SELECT count(*) FROM tasks t JOIN objective_tasks x ON x.task_id=t.id WHERE x.objective_id=?1 AND t.status='running'",
                [id],
                |r| r.get(0),
            )?;
            if running != 0 {
                bail!("wait for running objective tasks to stop before retrying");
            }
            let changed = tx.execute(
                "UPDATE tasks SET status='queued' WHERE status IN ('blocked','failed','interrupted') AND attempts < ?2 AND id IN (SELECT task_id FROM objective_tasks WHERE objective_id=?1)",
                params![id, contract.max_attempts],
            )?;
            if changed == 0 {
                bail!("no failed objective task has retry attempts remaining");
            }
            tx.execute("UPDATE objectives SET status='active' WHERE id=?1", [id])?;
            tx.execute(
                "INSERT INTO objective_events(objective_id,kind,detail) VALUES (?1,'retry','Operator queued eligible failed tasks for retry')",
                [id],
            )?;
            tx.commit()?;
            return Ok(());
        }
        let next = match (status.as_str(), action) {
            ("active", "pause") => "paused",
            ("paused", "resume") => {
                let unfinished: i64 = tx.query_row("SELECT count(*) FROM tasks t JOIN objective_tasks x ON x.task_id=t.id WHERE x.objective_id=?1 AND t.status!='completed'",[id],|r| r.get(0))?;
                let blockers: i64 = tx.query_row("SELECT count(*) FROM objective_messages WHERE objective_id=?1 AND kind='blocker' AND author='mock_runtime' AND status='open'",[id],|r| r.get(0))?;
                if blockers > 0 && unfinished == 0 {
                    "escalated"
                } else if unfinished == 0 {
                    "ready"
                } else {
                    "active"
                }
            }
            ("active" | "paused" | "escalated" | "ready", "cancel") => "cancelled",
            ("ready", "accept") => "accepted",
            ("ready", "reject") => "rejected",
            _ => bail!("invalid objective transition"),
        };
        if matches!(action, "accept" | "reject") && !decision.is_some_and(|d| bounded(d, 4000)) {
            bail!("a decision is required");
        }
        let note = crate::manifest::redact(decision.unwrap_or(""));
        tx.execute(
            "UPDATE objectives SET status=?2,decision=?3 WHERE id=?1",
            params![id, next, note],
        )?;
        if next == "cancelled" {
            tx.execute("UPDATE tasks SET status='cancelled' WHERE status='queued' AND id IN (SELECT task_id FROM objective_tasks WHERE objective_id=?1)",[id])?;
        }
        tx.execute(
            "INSERT INTO objective_events(objective_id,kind,detail) VALUES (?1,?2,?3)",
            params![id, action, note],
        )?;
        tx.commit()?;
        Ok(())
    }

    pub fn objective_message(
        &self,
        id: i64,
        kind: &str,
        body: &str,
        reply_to: Option<i64>,
    ) -> Result<i64> {
        if ![
            "finding",
            "decision",
            "challenge",
            "response",
            "review_request",
            "help_request",
            "blocker",
        ]
        .contains(&kind)
            || !bounded(body, 2000)
        {
            bail!("invalid message");
        }
        let mut conn = self.0.lock().unwrap();
        let tx = conn.transaction()?;
        let count: i64 = tx.query_row(
            "SELECT count(*) FROM objective_messages WHERE objective_id=?1",
            [id],
            |r| r.get(0),
        )?;
        if count >= 100 {
            bail!("objective message limit reached");
        }
        if let Some(parent) = reply_to {
            let valid: bool = tx.query_row("SELECT EXISTS(SELECT 1 FROM objective_messages WHERE id=?1 AND objective_id=?2 AND status='open')",params![parent,id],|r| r.get(0))?;
            if !valid {
                bail!("reply target is not an open message in this objective");
            }
            tx.execute(
                "UPDATE objective_messages SET status='resolved' WHERE id=?1",
                [parent],
            )?;
        }
        tx.execute("INSERT INTO objective_messages(objective_id,author,kind,body,reply_to) VALUES (?1,'local_api_unverified',?2,?3,?4)",
            params![id,kind,crate::manifest::redact(body),reply_to])?;
        let message = tx.last_insert_rowid();
        tx.commit()?;
        Ok(message)
    }

    pub fn objectives(&self) -> Result<Value> {
        let conn = self.0.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT id,title,contract,status,created,decision FROM objectives ORDER BY id DESC",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, i64>(4)?,
                r.get::<_, Option<String>>(5)?,
            ))
        })?;
        let mut out = vec![];
        for row in rows {
            let (id, title, contract, status, created, decision) = row?;
            let mut q = conn.prepare("SELECT t.id,t.title,t.status,x.depth,x.parent_id,t.role,t.attempts,t.model,t.dependencies,t.summary FROM objective_tasks x JOIN tasks t ON t.id=x.task_id WHERE x.objective_id=?1 ORDER BY t.id")?;
            let mut tasks = q.query_map([id],|r| Ok(json!({"id":r.get::<_,i64>(0)?,"title":r.get::<_,String>(1)?,"status":r.get::<_,String>(2)?,"depth":r.get::<_,i64>(3)?,"parent":r.get::<_,Option<i64>>(4)?,"role":r.get::<_,String>(5)?,"attempts":r.get::<_,i64>(6)?,"model":r.get::<_,Option<String>>(7)?,"dependencies":serde_json::from_str::<Value>(&r.get::<_,String>(8)?).unwrap_or(Value::Null),"summary":r.get::<_,Option<String>>(9)?})))?.collect::<rusqlite::Result<Vec<_>>>()?;
            for task in &mut tasks {
                if let Some(task_id) = task["id"].as_i64() {
                    task["current_stage"] =
                        json!(crate::observability::current_task_stage(&conn, task_id)?);
                }
            }
            let mut q = conn.prepare("SELECT origin,status,reason,task_id,body,id FROM proposals WHERE objective_id=?1 ORDER BY id")?;
            let proposals = q.query_map([id],|r| Ok(json!({"origin":r.get::<_,i64>(0)?,"status":r.get::<_,String>(1)?,"reason":r.get::<_,String>(2)?,"task_id":r.get::<_,Option<i64>>(3)?,"body":r.get::<_,String>(4)?,"id":r.get::<_,i64>(5)?})))?.collect::<rusqlite::Result<Vec<_>>>()?;
            let mut q = conn.prepare("SELECT kind,detail,created FROM objective_events WHERE objective_id=?1 ORDER BY id")?;
            let events = q.query_map([id],|r| Ok(json!({"kind":r.get::<_,String>(0)?,"detail":r.get::<_,String>(1)?,"created":r.get::<_,i64>(2)?})))?.collect::<rusqlite::Result<Vec<_>>>()?;
            let mut q = conn.prepare("SELECT id,task_id,author,kind,body,reply_to,status FROM objective_messages WHERE objective_id=?1 ORDER BY id")?;
            let messages = q.query_map([id],|r| Ok(json!({"id":r.get::<_,i64>(0)?,"task_id":r.get::<_,Option<i64>>(1)?,"author":r.get::<_,String>(2)?,"kind":r.get::<_,String>(3)?,"body":r.get::<_,String>(4)?,"reply_to":r.get::<_,Option<i64>>(5)?,"status":r.get::<_,String>(6)?})))?.collect::<rusqlite::Result<Vec<_>>>()?;
            let mut q = conn.prepare("SELECT revision,contract,reason,created FROM objective_contract_versions WHERE objective_id=?1 ORDER BY revision")?;
            let versions = q.query_map([id],|r| Ok(json!({"revision":r.get::<_,i64>(0)?,"contract":serde_json::from_str::<Value>(&r.get::<_,String>(1)?).unwrap_or(Value::Null),"reason":r.get::<_,String>(2)?,"created":r.get::<_,i64>(3)?})))?.collect::<rusqlite::Result<Vec<_>>>()?;
            let running = tasks.iter().filter(|t| t["status"] == "running").count();
            let task_ids: Vec<i64> = tasks.iter().filter_map(|t| t["id"].as_i64()).collect();
            let agent_stats = crate::observability::agent_stats(&conn, &task_ids)?;
            let objective_stats = crate::observability::objective_stats(
                &conn,
                id,
                created,
                &status,
                &task_ids,
                &agent_stats,
            )?;
            let findings = crate::review::findings(&conn, &task_ids)?;
            let contract_value: Value = serde_json::from_str(&contract)?;
            let execution = contract_value["provider"].as_str().unwrap_or("mock");
            let mut objective = json!({"id":id,"title":title,"contract":contract_value,"status":status,"created":created,"decision":decision,"tasks":tasks,"proposals":proposals,"events":events,"messages":messages,"contract_versions":versions,"simulated":execution == "mock","execution":execution,
                "agent_stats":agent_stats,"objective_stats":objective_stats,
                "review_findings":findings,
                "running_workers":running,"scheduling_enabled":status == "active",
                "stop_pending":matches!(status.as_str(),"cancelled"|"escalated") && running > 0,
                "stop_semantics":if execution == "mock" { "Pause prevents new scheduling. Cancellation and expiry do not terminate running workers; mock results are discarded when they return." } else { "Pause prevents new scheduling. Cancellation and expiry do not terminate a running Codex worker; its result is recorded as interrupted and is not accepted." }});
            if let Some(delivery) = crate::delivery::view(&conn, id)? {
                objective["delivery"] = delivery;
            }
            out.push(objective);
        }
        let execution = out
            .first()
            .and_then(|objective| objective["execution"].as_str())
            .unwrap_or("mock");
        Ok(json!({"objectives":out,"authority":"local_api_unverified","execution":execution}))
    }
}

pub(crate) fn insert_plan_tasks(
    tx: &Transaction<'_>,
    objective: i64,
    plan: &crate::objective_plan::Plan,
    order: Vec<String>,
) -> Result<BTreeMap<String, i64>> {
    let mut ids = BTreeMap::<String, i64>::new();
    for key in order {
        let task = plan
            .tasks
            .iter()
            .find(|t| t.key == key)
            .context("validated task missing")?;
        let deps: Vec<i64> = task.depends_on.iter().map(|d| ids[d]).collect();
        tx.execute(
            "INSERT INTO tasks(title,role,objective,acceptance,priority,dependencies)
                VALUES (?1,?2,?3,?4,1,?5)",
            params![
                task.title,
                task.role,
                task.objective,
                task.acceptance,
                serde_json::to_string(&deps)?
            ],
        )?;
        let task_id = tx.last_insert_rowid();
        tx.execute(
            "INSERT INTO objective_tasks(task_id,objective_id,depth,parent_id)
                VALUES (?1,?2,0,NULL)",
            params![task_id, objective],
        )?;
        ids.insert(key, task_id);
    }
    Ok(ids)
}

fn insert_proposal(
    tx: &rusqlite::Transaction<'_>,
    id: i64,
    origin: i64,
    depth: i64,
    c: &Contract,
    p: &Proposal,
) -> Result<Option<i64>> {
    let mut sanitized = p.clone();
    sanitized.title = crate::manifest::redact(&sanitized.title);
    sanitized.reason = crate::manifest::redact(&sanitized.reason);
    sanitized.outcome = crate::manifest::redact(&sanitized.outcome);
    sanitized.acceptance = crate::manifest::redact(&sanitized.acceptance);
    let p = &sanitized;
    // Stable normalized title and outcome prevent exact equivalent duplicates.
    let key = format!(
        "{}|{}",
        p.title.trim().to_lowercase(),
        p.outcome.trim().to_lowercase()
    );
    let duplicate: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM proposals WHERE objective_id=?1 AND fingerprint=?2)",
        params![id, key],
        |r| r.get(0),
    )?;
    if duplicate {
        return Ok(None);
    }
    let count: i64 = tx.query_row(
        "SELECT count(*) FROM objective_tasks WHERE objective_id=?1 AND depth>0",
        [id],
        |r| r.get(0),
    )?;
    let mut error = None;
    if depth as usize >= c.max_depth || count as usize >= c.max_followups {
        error = Some("execution boundary exceeded");
    } else if !c.roles.contains(&p.role) {
        error = Some("role outside contract");
    } else if !bounded(&p.title, 200)
        || !bounded(&p.reason, 1500)
        || !bounded(&p.outcome, 32000)
        || !bounded(&p.acceptance, 16000)
        || p.evidence.is_empty()
        || p.evidence.len() > 8
        || p.dependencies.len() > 64
        || p.dependencies
            .iter()
            .collect::<std::collections::BTreeSet<_>>()
            .len()
            != p.dependencies.len()
        || p.evidence.iter().any(|e| e != &format!("task:{origin}"))
    {
        error = Some("invalid proposal or evidence");
    } else {
        for dep in &p.dependencies {
            let valid: bool = tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM objective_tasks WHERE task_id=?1 AND objective_id=?2)",
                params![dep, id],
                |r| r.get(0),
            )?;
            if !valid {
                error = Some("dependency outside objective");
                break;
            }
        }
    }
    let body = json!({"title":p.title,"reason":p.reason,"outcome":p.outcome,"acceptance":p.acceptance,"role":p.role,"dependencies":p.dependencies,"evidence":p.evidence});
    // Proposal text is stored as task data. It never becomes a host command.
    tx.execute("INSERT INTO proposals(objective_id,origin,fingerprint,body,status,reason) VALUES (?1,?2,?3,?4,?5,?6)",
        params![id,origin,key,body.to_string(),if error.is_some() {"rejected"} else {"accepted"},error.unwrap_or("validated")])?;
    let proposal = tx.last_insert_rowid();
    if error.is_none() {
        tx.execute("INSERT INTO tasks(title,role,objective,acceptance,priority,dependencies) VALUES (?1,?2,?3,?4,1,?5)",
            params![p.title,p.role,p.outcome,p.acceptance,serde_json::to_string(&p.dependencies)?])?;
        let task = tx.last_insert_rowid();
        tx.execute(
            "INSERT INTO objective_tasks VALUES (?1,?2,?3,?4)",
            params![task, id, depth + 1, origin],
        )?;
        tx.execute(
            "UPDATE proposals SET task_id=?2 WHERE id=?1",
            params![proposal, task],
        )?;
        return Ok(Some(task));
    }
    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;
    #[test]
    fn fixed_mock_import_is_atomic_paused_and_idempotent() {
        let db = Db::open(Path::new(":memory:")).unwrap();
        let cfg: crate::config::Config =
            toml::from_str(include_str!("../../../config/factory.toml")).unwrap();
        let profile: Profile =
            toml::from_str("name='test'\ncontract='test'\nroles=['native','qa']").unwrap();
        let raw = json!({
            "version":1,"title":"Fixture","repository":cfg.project.repo,
            "max_workers":1,"max_attempts":2,"timeout_secs":600,
            "tasks":[
                {"key":"build","title":"Build","role":"native","objective":"Build","acceptance":"Pass"},
                {"key":"verify","title":"Verify","role":"qa","objective":"Verify","acceptance":"Pass","depends_on":["build"]}
            ]
        });
        let plan: crate::objective_plan::Plan = serde_json::from_value(raw.clone()).unwrap();
        let mut cyclic = raw.clone();
        cyclic["tasks"][0]["depends_on"] = json!(["verify"]);
        let cyclic = serde_json::from_value(cyclic).unwrap();
        assert!(db.import_mock_plan(&cyclic, &cfg, &profile).is_err());
        assert!(db.list().unwrap().is_empty());
        let imported = db.import_mock_plan(&plan, &cfg, &profile).unwrap();
        let id = imported["id"].as_i64().unwrap();
        let build = imported["task_ids"]["build"].as_i64().unwrap();
        let verify = imported["task_ids"]["verify"].as_i64().unwrap();
        assert_eq!(db.objective_for_task(build).unwrap(), Some(id));
        assert_eq!(db.objective_for_task(verify).unwrap(), Some(id));
        assert_eq!(db.get(verify).unwrap().dependencies, vec![build]);
        assert!(db.objective_dispatch(build, Some("luna")).is_err());
        assert_eq!(
            db.objectives().unwrap()["objectives"][0]["status"],
            "paused"
        );
        assert!(
            !db.paused().unwrap(),
            "objective submission must not change factory dispatch state"
        );
        let again = db.import_mock_plan(&plan, &cfg, &profile).unwrap();
        assert_eq!(again["id"], id);
        assert_eq!(again["reused"], true);
        assert_eq!(db.list().unwrap().len(), 2);
        db.set_paused(true).unwrap();
        db.objective_action(id, "resume", None).unwrap();
        assert!(!db.claim(build, "luna").unwrap());
        db.set_paused(false).unwrap();
        for task in [build, verify] {
            db.objective_dispatch(task, Some("luna")).unwrap();
            assert!(db.claim(task, "luna").unwrap());
            db.finish_mock_objective(task).unwrap();
        }
        assert_eq!(db.objectives().unwrap()["objectives"][0]["status"], "ready");
    }

    #[test]
    fn live_fixed_plan_advances_only_after_real_review_result_is_recorded() -> Result<()> {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let (mut cfg, mut profile, _) =
            crate::config::load(&root, Path::new("config/factory.toml"))?;
        cfg.provider.mode = "codex".into();
        profile.gates = vec![crate::config::Gate {
            name: "Objective final verification".into(),
            roles: vec!["qa".into()],
            program: "true".into(),
            args: vec![],
            when_exists: None,
        }];
        let db = Db::open(Path::new(":memory:"))?;
        db.set_paused(true)?;
        let plan: crate::objective_plan::Plan = serde_json::from_value(json!({
            "version":1,"title":"Live dependent graph","repository":cfg.project.repo,
            "max_workers":2,"max_attempts":2,"timeout_secs":600,
            "tasks":[
                {"key":"build","title":"Build","role":"native","objective":"Build","acceptance":"Pass"},
                {"key":"verify","title":"Verify","role":"qa","objective":"Verify","acceptance":"Pass","depends_on":["build"]}
            ]
        }))?;
        let imported = db.import_live_plan(&plan, &cfg, &profile)?;
        let objective_id = imported["id"].as_i64().unwrap();
        let build = imported["task_ids"]["build"].as_i64().unwrap();
        let verify = imported["task_ids"]["verify"].as_i64().unwrap();
        assert_eq!(db.objectives()?["objectives"][0]["execution"], "codex");
        assert_eq!(db.objectives()?["objectives"][0]["simulated"], false);
        assert!(db.objective_dispatch(build, Some("luna")).is_err());
        db.objective_action(objective_id, "resume", None)?;
        db.set_paused(false)?;
        assert!(db.objective_dispatch(build, Some("luna")).is_ok());
        assert!(db.claim(build, "gpt-6-luna")?);
        db.finish_live_objective_task(build, "completed", "Real reviewer passed", false)?;
        assert_eq!(
            db.get(build)?.summary.as_deref(),
            Some("Real reviewer passed")
        );
        assert_eq!(db.objectives()?["objectives"][0]["status"], "active");
        assert!(db.objective_dispatch(verify, Some("luna")).is_ok());
        assert!(db.claim(verify, "gpt-6-luna")?);
        db.finish_live_objective_task(verify, "blocked", "Reviewer needs corrections", false)?;
        assert_eq!(db.objectives()?["objectives"][0]["status"], "escalated");
        db.objective_action(objective_id, "retry", None)?;
        assert_eq!(db.get(verify)?.status, "queued");
        assert!(db.claim(verify, "gpt-6-luna")?);
        db.finish_live_objective_task(verify, "completed", "Final reviewer passed", false)?;
        assert_eq!(db.objectives()?["objectives"][0]["status"], "ready");
        assert!(db
            .events(Some(build))?
            .iter()
            .any(|event| event.message.starts_with("Accepted objective task output")));
        Ok(())
    }

    #[test]
    fn live_plan_rejects_multiple_unjoined_outputs() -> Result<()> {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let (mut cfg, profile, _) = crate::config::load(&root, Path::new("config/factory.toml"))?;
        cfg.provider.mode = "codex".into();
        let db = Db::open(Path::new(":memory:"))?;
        db.set_paused(true)?;
        let plan: crate::objective_plan::Plan = serde_json::from_value(json!({
            "version":1,"title":"Unjoined graph","repository":cfg.project.repo,
            "max_workers":2,"max_attempts":2,"timeout_secs":600,
            "tasks":[
                {"key":"a","title":"A","role":"native","objective":"A","acceptance":"Pass"},
                {"key":"b","title":"B","role":"qa","objective":"B","acceptance":"Pass"}
            ]
        }))?;
        assert!(db.import_live_plan(&plan, &cfg, &profile).is_err());
        assert!(db.list()?.is_empty());
        Ok(())
    }
    #[test]
    fn live_followups_are_bounded_and_join_the_final_task() -> Result<()> {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let (mut cfg, mut profile, _) =
            crate::config::load(&root, Path::new("config/factory.toml"))?;
        cfg.provider.mode = "codex".into();
        profile.gates = vec![crate::config::Gate {
            name: "Final verification".into(),
            roles: vec!["qa".into()],
            program: "true".into(),
            args: vec![],
            when_exists: None,
        }];
        let db = Db::open(Path::new(":memory:"))?;
        db.set_paused(true)?;
        let plan: crate::objective_plan::Plan = serde_json::from_value(json!({
            "version":1,"title":"Follow-up graph","repository":cfg.project.repo,
            "max_workers":2,"max_attempts":2,"timeout_secs":600,
            "max_followups":1,"max_depth":1,
            "tasks":[
                {"key":"build","title":"Build","role":"native","objective":"Build","acceptance":"Pass"},
                {"key":"verify","title":"Verify","role":"qa","objective":"Verify","acceptance":"Pass","depends_on":["build"]}
            ]
        }))?;
        let imported = db.import_live_plan(&plan, &cfg, &profile)?;
        let objective = imported["id"].as_i64().unwrap();
        let build = imported["task_ids"]["build"].as_i64().unwrap();
        let final_task = imported["task_ids"]["verify"].as_i64().unwrap();
        db.objective_action(objective, "resume", None)?;
        db.set_paused(false)?;
        assert!(db.claim(build, "luna")?);
        assert!(db.live_followup_context(build)?.is_some());
        db.record_agent_notes(build, "builder", &["Check the edge case".into()])?;
        db.record_agent_notes(build, "builder", &["Check the edge case".into()])?;
        assert!(db
            .agent_board_context(final_task)?
            .unwrap()
            .contains("Check the edge case"));
        assert_eq!(
            db.objectives()?["objectives"][0]["messages"]
                .as_array()
                .unwrap()
                .len(),
            1
        );
        let proposal: Proposal = serde_json::from_value(json!({
            "title":"Check edge case","reason":"Coverage gap","outcome":"Add regression coverage",
            "acceptance":"Regression passes","role":"qa","dependencies":[build],
            "evidence":[format!("task:{build}")]
        }))?;
        let mut invalid = proposal.clone();
        invalid.dependencies.push(final_task);
        assert!(db.record_live_followups(build, &[invalid]).is_err());
        assert_eq!(db.list()?.len(), 2);
        db.record_live_followups(build, &[proposal])?;
        let child = db
            .list()?
            .into_iter()
            .find(|t| t.title == "Check edge case")
            .unwrap();
        assert_eq!(child.dependencies, vec![build]);
        assert!(db.get(final_task)?.dependencies.contains(&child.id));
        db.finish_live_objective_task(build, "completed", "Reviewed", false)?;
        assert!(db.live_followup_context(child.id)?.is_none());
        assert!(!db.claim(final_task, "luna")?);
        assert!(db.claim(child.id, "luna")?);
        db.finish_live_objective_task(child.id, "completed", "Reviewed", false)?;
        assert!(db.claim(final_task, "luna")?);
        Ok(())
    }
    fn fixture(scenario: Scenario) -> (Db, i64, i64) {
        let db = Db::open(Path::new(":memory:")).unwrap();
        db.init_autonomy().unwrap();
        let profile: Profile =
            toml::from_str("name='test'\ncontract='test'\nroles=['worker']").unwrap();
        let contract = Contract {
            version: 1,
            repository: "synthetic".into(),
            roles: vec!["worker".into()],
            models: vec!["luna".into()],
            provider: "mock".into(),
            max_workers: 1,
            max_followups: 3,
            max_depth: 2,
            max_attempts: 2,
            timeout_secs: 600,
            independent_review: true,
        };
        let start = Start {
            title: "Fixture".into(),
            objective: "Implement".into(),
            acceptance: "Test".into(),
            role: "worker".into(),
            contract,
            scenario,
        };
        let id = db.start_objective(start, "synthetic", &profile).unwrap();
        let task = db.objectives().unwrap()["objectives"][0]["tasks"][0]["id"]
            .as_i64()
            .unwrap();
        (db, id, task)
    }
    #[test]
    fn scenarios_complete_only_after_followups_and_acceptance() {
        for (scenario, expected) in [
            (Scenario::Simple, 1),
            (Scenario::Parallel, 3),
            (Scenario::Blocker, 2),
        ] {
            let (db, id, root) = fixture(scenario);
            assert!(db
                .objective_action(id, "accept", Some("premature"))
                .is_err());
            db.objective_dispatch(root, Some("luna")).unwrap();
            assert!(db.objective_dispatch(root, Some("astra")).is_err());
            assert!(db.claim(root, "mock").unwrap());
            db.finish_mock_objective(root).unwrap();
            let snapshot = db.objectives().unwrap();
            let tasks = snapshot["objectives"][0]["tasks"].as_array().unwrap();
            assert_eq!(tasks.len(), expected);
            for task in tasks.iter().skip(1) {
                let child = task["id"].as_i64().unwrap();
                db.objective_dispatch(child, Some("luna")).unwrap();
                assert!(db.claim(child, "mock").unwrap());
                db.finish_mock_objective(child).unwrap();
            }
            assert_eq!(db.objectives().unwrap()["objectives"][0]["status"], "ready");
            db.objective_action(id, "accept", Some("Reviewed fixture"))
                .unwrap();
            assert_eq!(
                db.objectives().unwrap()["objectives"][0]["status"],
                "accepted"
            );
        }
    }
    #[test]
    fn pause_cancel_and_message_scope() {
        let (db, id, root) = fixture(Scenario::Blocker);
        db.objective_action(id, "pause", None).unwrap();
        assert!(db.objective_dispatch(root, None).is_err());
        db.objective_action(id, "resume", None).unwrap();
        let msg = db
            .objective_message(id, "finding", "Synthetic finding", None)
            .unwrap();
        assert!(db
            .objective_message(id + 1, "response", "Wrong objective", Some(msg))
            .is_err());
        db.objective_message(id, "response", "Acknowledged", Some(msg))
            .unwrap();
        db.objective_action(id, "cancel", None).unwrap();
        assert!(db.objective_dispatch(root, None).is_err());
        assert!(db.objective_action(id, "resume", None).is_err());
    }
    #[test]
    fn proposal_limits_and_scope_are_transactional() {
        let (db, id, root) = fixture(Scenario::Simple);
        let mut conn = db.0.lock().unwrap();
        let tx = conn.transaction().unwrap();
        let c: Contract = serde_json::from_str(
            &tx.query_row::<String, _, _>(
                "SELECT contract FROM objectives WHERE id=?1",
                [id],
                |r| r.get(0),
            )
            .unwrap(),
        )
        .unwrap();
        let mut p = Proposal {
            title: "A".into(),
            reason: "reason".into(),
            outcome: "outcome".into(),
            acceptance: "test".into(),
            role: "admin".into(),
            dependencies: vec![root],
            evidence: vec![format!("task:{root}")],
        };
        insert_proposal(&tx, id, root, 0, &c, &p).unwrap();
        p.title = "B".into();
        p.role = "worker".into();
        p.dependencies = vec![9999];
        insert_proposal(&tx, id, root, 0, &c, &p).unwrap();
        p.title = "C".into();
        p.dependencies = vec![root];
        insert_proposal(&tx, id, root, 2, &c, &p).unwrap();
        p.title = "D".into();
        insert_proposal(&tx, id, root, 0, &c, &p).unwrap();
        insert_proposal(&tx, id, root, 0, &c, &p).unwrap();
        let rejected: i64 = tx
            .query_row(
                "SELECT count(*) FROM proposals WHERE status='rejected'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        let accepted: i64 = tx
            .query_row(
                "SELECT count(*) FROM proposals WHERE status='accepted'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!((rejected, accepted), (3, 1));
        tx.commit().unwrap();
    }
    #[test]
    fn rejected_nonblocking_proposals_do_not_prevent_completion() {
        let (db, _, root) = fixture(Scenario::Parallel);
        db.0.lock()
            .unwrap()
            .execute(
                "UPDATE objectives SET contract=json_set(contract,'$.max_followups',0)",
                [],
            )
            .unwrap();
        db.claim(root, "mock").unwrap();
        db.finish_mock_objective(root).unwrap();
        assert_eq!(db.objectives().unwrap()["objectives"][0]["status"], "ready");
    }
    #[test]
    fn amendment_recovers_blocker_without_losing_completed_work() {
        let (db, id, root) = fixture(Scenario::Blocker);
        db.0.lock()
            .unwrap()
            .execute(
                "UPDATE objectives SET contract=json_set(contract,'$.max_followups',0) WHERE id=?1",
                [id],
            )
            .unwrap();
        db.claim(root, "mock").unwrap();
        db.finish_mock_objective(root).unwrap();
        let snapshot = db.objectives().unwrap();
        let obj = &snapshot["objectives"][0];
        assert_eq!(obj["status"], "escalated");
        let proposal = obj["proposals"][0]["id"].as_i64().unwrap();
        let mut c: Contract = serde_json::from_value(obj["contract"].clone()).unwrap();
        c.max_followups = 1;
        let profile: Profile =
            toml::from_str("name='test'\ncontract='test'\nroles=['worker']").unwrap();
        assert_eq!(
            db.amend_objective(
                id,
                1,
                c,
                "Authorize one investigation",
                &[proposal],
                "synthetic",
                &profile
            )
            .unwrap(),
            2
        );
        db.objective_action(id, "resume", None).unwrap();
        let snapshot = db.objectives().unwrap();
        let obj = &snapshot["objectives"][0];
        assert_eq!(obj["contract_versions"].as_array().unwrap().len(), 2);
        assert_eq!(db.get(root).unwrap().status, "completed");
        let child = obj["tasks"][1]["id"].as_i64().unwrap();
        db.claim(child, "mock").unwrap();
        db.finish_mock_objective(child).unwrap();
        assert_eq!(db.objectives().unwrap()["objectives"][0]["status"], "ready");
    }
    #[test]
    fn worker_limit_and_deadline_fail_closed() {
        let (db, id, root) = fixture(Scenario::Parallel);
        db.claim(root, "mock").unwrap();
        db.finish_mock_objective(root).unwrap();
        let snapshot = db.objectives().unwrap();
        let tasks = snapshot["objectives"][0]["tasks"].as_array().unwrap();
        let first = tasks[1]["id"].as_i64().unwrap();
        let second = tasks[2]["id"].as_i64().unwrap();
        db.objective_dispatch(first, Some("luna")).unwrap();
        db.claim(first, "mock").unwrap();
        assert!(db.objective_dispatch(second, Some("luna")).is_err());
        db.0.lock()
            .unwrap()
            .execute("UPDATE objectives SET created=0 WHERE id=?1", [id])
            .unwrap();
        db.expire_objectives().unwrap();
        assert!(db.objective_dispatch(second, None).is_err());
        db.finish_mock_objective(first).unwrap();
        assert_eq!(db.get(first).unwrap().status, "interrupted");
        assert_eq!(
            db.objectives().unwrap()["objectives"][0]["status"],
            "escalated"
        );
    }
}
