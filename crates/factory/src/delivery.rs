//! Objective-driven delivery for the fixed, non-manifest mock fixture.
use crate::{
    autonomy::{insert_plan_tasks, Contract},
    config::{self, Config, Profile},
    db::Db,
    delivery_fixture::{self as fixture, Repo, Step},
    manifest::{digest, redact},
    objective_plan::{self, Plan, PlanTask},
};
use anyhow::{ensure, Context, Result};
use rusqlite::{params, Connection, OptionalExtension, Transaction};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::path::Path;

const ATTEMPTS: usize = 2;
const SECONDS: u64 = 600;
const FINDING: &str = "counter-review-1";

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Submit {
    pub title: String,
    pub objective: String,
}

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub enum Action {
    Revise {
        expected_revision: i64,
        clarification: String,
    },
    ApproveSpec {
        expected_revision: i64,
    },
    Accept {
        candidate: String,
        decision: String,
    },
    Reject {
        candidate: String,
        decision: String,
    },
    Recover,
    Cancel,
}

#[derive(Serialize)]
struct Criterion {
    id: &'static str,
    requirement: &'static str,
    evidence: &'static str,
}

const CRITERIA: [Criterion; 3] = [
    Criterion {
        id: "AC-1",
        requirement: "Reject negative integer counts with ValueError.",
        evidence: "Validated negative guard in counter.py and retained test_negative_rejected.",
    },
    Criterion {
        id: "AC-2",
        requirement: "Continue parsing positive counts and zero.",
        evidence:
            "Validated non-negative return path and retained positive test and added zero test.",
    },
    Criterion {
        id: "AC-3",
        requirement: "Add a regression test for zero without removing the existing tests.",
        evidence: "Compared the full test_counter.py blob with the fixture's expected coverage.",
    },
];

// The reviewed commit and its expected parent form a durable integration
// intent. A restart can replay the same compare-and-swap before completing
// the child and releasing its dependents.
#[derive(Debug)]
struct Candidate {
    base: String,
    revision: String,
    policy: String,
}

pub fn init(conn: &Connection) -> Result<()> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS objective_deliveries (
            objective_id INTEGER PRIMARY KEY REFERENCES objectives(id),
            request TEXT NOT NULL, latest_spec INTEGER NOT NULL DEFAULT 1,
            approved_spec INTEGER, started INTEGER, policy TEXT,
            base TEXT, candidate TEXT, implementation INTEGER REFERENCES tasks(id),
            coverage INTEGER REFERENCES tasks(id), recoverable INTEGER NOT NULL DEFAULT 0,
            recoveries INTEGER NOT NULL DEFAULT 0, handoff TEXT
         );
         CREATE TABLE IF NOT EXISTS objective_specs (
            objective_id INTEGER NOT NULL REFERENCES objective_deliveries(objective_id),
            revision INTEGER NOT NULL, body TEXT NOT NULL,
            PRIMARY KEY(objective_id,revision)
         );
         CREATE TABLE IF NOT EXISTS delivery_reviews (
            task_id INTEGER NOT NULL REFERENCES tasks(id), attempt INTEGER NOT NULL,
            base TEXT NOT NULL, candidate TEXT NOT NULL, policy TEXT NOT NULL,
            verdict TEXT NOT NULL, evidence TEXT NOT NULL,
            integrated INTEGER NOT NULL DEFAULT 0,
            PRIMARY KEY(task_id,attempt)
         );",
    )?;
    Ok(())
}

pub fn recover_interrupted(conn: &mut Connection) -> Result<()> {
    let tx = conn.transaction()?;
    tx.execute(
        "INSERT INTO objective_events(objective_id,kind,detail)
         SELECT d.objective_id,'worker_recovered','Requeued interrupted fixture attempt; verified integration intent is retained'
         FROM objective_deliveries d JOIN objectives o ON o.id=d.objective_id
         JOIN tasks t ON t.id IN (d.implementation,d.coverage)
         WHERE o.status='active' AND t.status='running'",
        [],
    )?;
    tx.execute(
        "UPDATE tasks SET status='queued',attempts=MAX(0,attempts-1),
         summary='Resuming interrupted deterministic fixture worker'
         WHERE status='running' AND EXISTS (
            SELECT 1 FROM objective_deliveries d JOIN objectives o ON o.id=d.objective_id
            WHERE o.status='active' AND tasks.id IN (d.implementation,d.coverage))",
        [],
    )?;
    tx.commit()?;
    Ok(())
}

pub fn available(cfg: &Config, profile: &Profile) -> bool {
    cfg.provider.mode == "mock"
        && !profile.manifest_required
        && profile.gates.is_empty()
        && profile.required_verification_roles.is_empty()
        && profile.required_capabilities.is_empty()
        && ["native", "qa"].iter().all(|&role| {
            profile.roles.iter().any(|r| r == role)
                && !profile.approval_roles.iter().any(|r| r == role)
                && !profile.read_only_roles.iter().any(|r| r == role)
                && config::route(profile, role, ATTEMPTS - 1, false).is_some()
        })
}

fn bounded(text: &str, max: usize) -> bool {
    !text.trim().is_empty() && text.chars().count() <= max
}

fn spec(revision: i64, clarifications: &[String]) -> Value {
    json!({
        "revision": revision,
        "research": "Built-in counter fixture. counter.py uses int(value) without rejecting negative results. test_counter.py covers positive and negative inputs and lacks zero coverage.",
        "scope": ["counter.py", "test_counter.py"],
        "constraints": "Preserve the parse_count interface. Fixture-only commits and checks in the factory-owned repository.",
        "verification_plan": "Verify each commit's parent and changed files. Independently inspect committed fixture content against the contract. Repeat checks against the combined revision.",
        "criteria": CRITERIA.iter().map(|c| json!({"id":c.id,"requirement":c.requirement})).collect::<Vec<_>>(),
        "clarifications": clarifications,
    })
}

fn plan(title: &str, contract: &Contract) -> Plan {
    Plan {
        version: 1,
        title: title.into(),
        repository: contract.repository.clone(),
        max_workers: contract.max_workers,
        max_attempts: contract.max_attempts,
        timeout_secs: contract.timeout_secs,
        max_followups: 0,
        max_depth: 0,
        write_paths: Default::default(),
        tasks: vec![
            PlanTask {
                key: "implement".into(),
                title: "Reject negative counts and preserve zero".into(),
                role: "native".into(),
                objective: "Implement counter validation in the fixed fixture.".into(),
                acceptance: "AC-1 and AC-2. Keep the existing tests.".into(),
                depends_on: vec![],
            },
            PlanTask {
                key: "coverage".into(),
                title: "Add a regression test for zero".into(),
                role: "qa".into(),
                objective: "Start from the verified implementation and cover zero.".into(),
                acceptance: "AC-3. Preserve the negative and positive tests.".into(),
                depends_on: vec!["implement".into()],
            },
        ],
    }
}

fn policy(contract: &str, approved_spec: &str) -> String {
    digest(
        &serde_json::to_vec(&(fixture::policy(), contract, approved_spec))
            .expect("string tuple serializes"),
    )
}

fn event(tx: &Transaction<'_>, id: i64, kind: &str, detail: &str) -> Result<()> {
    tx.execute(
        "INSERT INTO objective_events(objective_id,kind,detail) VALUES (?1,?2,?3)",
        params![id, kind, detail],
    )?;
    Ok(())
}

impl Db {
    pub fn is_delivery(&self, id: i64) -> Result<bool> {
        let conn = self.0.lock().unwrap();
        Ok(conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM objective_deliveries WHERE objective_id=?1)",
            [id],
            |r| r.get(0),
        )?)
    }

    pub fn submit_delivery(&self, input: Submit, cfg: &Config, profile: &Profile) -> Result<i64> {
        ensure!(available(cfg, profile), "objective delivery requires the fixed non-manifest mock fixture and eligible native and qa roles");
        ensure!(
            bounded(&input.title, 200) && bounded(&input.objective, 2000),
            "invalid objective title or request"
        );
        let contract = Contract {
            version: 1,
            repository: cfg.project.repo.to_string_lossy().into_owned(),
            roles: vec!["native".into(), "qa".into()],
            models: vec!["luna".into(), "sol".into(), "astra".into()],
            provider: "mock".into(),
            max_workers: 1,
            max_followups: 0,
            max_depth: 0,
            max_attempts: ATTEMPTS,
            timeout_secs: SECONDS,
            independent_review: true,
        };
        let title = redact(&input.title);
        objective_plan::validate(&plan(&title, &contract), cfg, profile)?;
        let raw = serde_json::to_string(&contract)?;
        let mut conn = self.0.lock().unwrap();
        let tx = conn.transaction()?;
        tx.execute(
            "INSERT INTO objectives(title,contract,scenario,status) VALUES (?1,?2,'\"simple\"','awaiting_spec')",
            params![title, raw],
        )?;
        let id = tx.last_insert_rowid();
        tx.execute(
            "INSERT INTO objective_contract_versions(objective_id,revision,contract,reason)
             VALUES (?1,1,?2,'Fixed counter fixture limits')",
            params![id, raw],
        )?;
        tx.execute(
            "INSERT INTO objective_deliveries(objective_id,request) VALUES (?1,?2)",
            params![id, redact(&input.objective)],
        )?;
        tx.execute(
            "INSERT INTO objective_specs(objective_id,revision,body) VALUES (?1,1,?2)",
            params![id, spec(1, &[]).to_string()],
        )?;
        event(&tx, id, "spec_proposed", "Counter fixture specification v1")?;
        tx.commit()?;
        Ok(id)
    }

    pub fn delivery_action(
        &self,
        id: i64,
        action: Action,
        cfg: &Config,
        profile: &Profile,
        state: &Path,
    ) -> Result<()> {
        ensure!(
            available(cfg, profile),
            "objective delivery requires the fixed mock fixture"
        );
        let mut conn = self.0.lock().unwrap();
        let tx = conn.transaction()?;
        let (status, latest, title, raw): (String, i64, String, String) = tx
            .query_row(
                "SELECT o.status,d.latest_spec,o.title,o.contract FROM objective_deliveries d
             JOIN objectives o ON o.id=d.objective_id WHERE o.id=?1",
                [id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .context("fixture objective not found")?;
        match action {
            Action::Revise {
                expected_revision,
                clarification,
            } => {
                ensure!(
                    status == "awaiting_spec" && latest == expected_revision,
                    "specification changed or is already approved"
                );
                ensure!(
                    latest < 16 && bounded(&clarification, 2000),
                    "invalid specification clarification or revision limit reached"
                );
                let previous: Value = serde_json::from_str(&spec_body(&tx, id, latest)?)?;
                let mut clarifications: Vec<String> =
                    serde_json::from_value(previous["clarifications"].clone())?;
                clarifications.push(redact(&clarification));
                tx.execute(
                    "INSERT INTO objective_specs(objective_id,revision,body) VALUES (?1,?2,?3)",
                    params![
                        id,
                        latest + 1,
                        spec(latest + 1, &clarifications).to_string()
                    ],
                )?;
                tx.execute(
                    "UPDATE objective_deliveries SET latest_spec=?2 WHERE objective_id=?1",
                    params![id, latest + 1],
                )?;
                event(
                    &tx,
                    id,
                    "spec_revised",
                    &format!(
                        "Specification v{} records an operator clarification",
                        latest + 1
                    ),
                )?;
            }
            Action::ApproveSpec { expected_revision } => {
                ensure!(
                    status == "awaiting_spec" && latest == expected_revision,
                    "specification changed or is already approved"
                );
                let contract: Contract = serde_json::from_str(&raw)?;
                let plan = plan(&title, &contract);
                let order = objective_plan::validate(&plan, cfg, profile)?;
                let approved = spec_body(&tx, id, latest)?;
                let ids = insert_plan_tasks(&tx, id, &plan, order)?;
                tx.execute(
                    "UPDATE objective_deliveries SET approved_spec=?2,policy=?3,started=unixepoch(),implementation=?4,coverage=?5
                     WHERE objective_id=?1",
                    params![id, latest, policy(&raw, &approved), ids["implement"], ids["coverage"]],
                )?;
                tx.execute("UPDATE objectives SET status='active' WHERE id=?1", [id])?;
                event(
                    &tx,
                    id,
                    "spec_approved",
                    &format!("Specification v{latest}; local operator identity unverified"),
                )?;
            }
            Action::Accept {
                ref candidate,
                ref decision,
            }
            | Action::Reject {
                ref candidate,
                ref decision,
            } => {
                ensure!(
                    status == "ready" && bounded(decision, 2000),
                    "objective is not ready or decision is missing"
                );
                let (base, revision, approved, stored_policy, handoff): (String, String, i64, String, String) = tx.query_row(
                    "SELECT base,candidate,approved_spec,policy,handoff FROM objective_deliveries WHERE objective_id=?1",
                    [id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
                )?;
                let handoff: Value = serde_json::from_str(&handoff)?;
                ensure!(
                    &revision == candidate
                        && stored_policy == policy(&raw, &spec_body(&tx, id, approved)?)
                        && handoff["candidate"] == revision
                        && handoff["policy"] == stored_policy,
                    "candidate or policy differs from the verified handoff"
                );
                let repo = Repo::at(state, id);
                repo.verify_combined(&base, &revision)?;
                repo.require(&revision)?;
                let accepted = matches!(action, Action::Accept { .. });
                let next = if accepted { "accepted" } else { "rejected" };
                tx.execute(
                    "UPDATE objectives SET status=?2,decision=?3 WHERE id=?1",
                    params![id, next, redact(decision)],
                )?;
                event(
                    &tx,
                    id,
                    next,
                    &format!("Operator decision bound to candidate {revision}"),
                )?;
            }
            Action::Recover => {
                ensure!(
                    status == "escalated",
                    "objective is not waiting for recovery"
                );
                let allowed = tx.execute(
                    "UPDATE objective_deliveries SET recoveries=recoveries+1,recoverable=0 WHERE objective_id=?1
                     AND recoverable=1 AND recoveries<2 AND unixepoch() < started+?2",
                    params![id, SECONDS],
                )?;
                ensure!(
                    allowed == 1,
                    "objective recovery is unavailable or its budget expired"
                );
                let changed = tx.execute(
                    "UPDATE tasks SET status='queued',
                     attempts=attempts-EXISTS(SELECT 1 FROM delivery_reviews r WHERE r.task_id=tasks.id
                       AND r.attempt=tasks.attempts AND r.verdict='pass' AND r.integrated=0)
                     WHERE status='blocked' AND id IN (SELECT task_id FROM objective_tasks WHERE objective_id=?1)
                     AND (attempts < ?2 OR EXISTS(SELECT 1 FROM delivery_reviews r WHERE r.task_id=tasks.id
                       AND r.attempt=tasks.attempts AND r.verdict='pass' AND r.integrated=0))",
                    params![id, ATTEMPTS],
                )?;
                ensure!(changed == 1, "no recoverable child remains");
                tx.execute("UPDATE objectives SET status='active' WHERE id=?1", [id])?;
                event(
                    &tx,
                    id,
                    "recovery_requested",
                    "Resuming the blocked fixture child",
                )?;
            }
            Action::Cancel => {
                ensure!(
                    matches!(
                        status.as_str(),
                        "awaiting_spec" | "active" | "escalated" | "ready"
                    ),
                    "objective has already closed"
                );
                tx.execute("UPDATE objectives SET status='cancelled' WHERE id=?1", [id])?;
                tx.execute(
                    "UPDATE tasks SET status='cancelled' WHERE status IN ('queued','blocked')
                     AND id IN (SELECT task_id FROM objective_tasks WHERE objective_id=?1)",
                    [id],
                )?;
                event(&tx, id, "cancelled", "Fixture objective cancelled")?;
            }
        }
        tx.commit()?;
        Ok(())
    }
}

fn spec_body(conn: &Connection, id: i64, revision: i64) -> Result<String> {
    Ok(conn.query_row(
        "SELECT body FROM objective_specs WHERE objective_id=?1 AND revision=?2",
        params![id, revision],
        |r| r.get(0),
    )?)
}

struct Claim {
    step: Step,
    attempt: usize,
    specification: i64,
    policy: String,
    initial: Option<String>,
    parent: Option<String>,
}

fn active_claim(conn: &Connection, id: i64, task: i64) -> Result<Option<Claim>> {
    type ClaimRow = (
        i64,
        usize,
        i64,
        String,
        String,
        Option<String>,
        Option<String>,
    );
    let row: Option<ClaimRow> = conn.query_row(
        "SELECT d.implementation,t.attempts,d.approved_spec,d.policy,o.contract,d.base,d.candidate
         FROM objective_deliveries d JOIN objectives o ON o.id=d.objective_id
         JOIN tasks t ON t.id IN (d.implementation,d.coverage)
         WHERE d.objective_id=?1 AND t.id=?2 AND t.status='running' AND o.status='active'
           AND unixepoch() < d.started+?3",
        params![id, task, SECONDS],
        |r| Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?,r.get(4)?,r.get(5)?,r.get(6)?)),
    ).optional()?;
    let Some((implement, attempt, specification, approved_policy, contract, initial, parent)) = row
    else {
        return Ok(None);
    };
    ensure!(
        approved_policy == policy(&contract, &spec_body(conn, id, specification)?),
        "fixture verification policy changed since specification approval"
    );
    let step = if task == implement {
        Step::Implementation
    } else {
        Step::Coverage
    };
    if step == Step::Coverage {
        let dependency_incorporated: bool = conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM delivery_reviews r JOIN tasks t ON t.id=r.task_id
             WHERE t.id=?1 AND t.status='completed' AND r.verdict='pass' AND r.integrated=1
               AND r.candidate=?2 AND r.policy=?3)",
            params![implement, parent, approved_policy],
            |r| r.get(0),
        )?;
        ensure!(
            dependency_incorporated,
            "dependent task is missing the verified implementation"
        );
    }
    Ok(Some(Claim {
        step,
        attempt,
        specification,
        policy: approved_policy,
        initial,
        parent,
    }))
}

pub fn run(db: &Db, state: &Path, id: i64, task: i64) -> Result<()> {
    match prepare(db, state, id, task).and_then(|pending| {
        if let Some(candidate) = pending {
            publish(db, state, id, task, &candidate)?;
        }
        Ok(())
    }) {
        Ok(()) => finish_stopped(db, id, task),
        Err(error) => {
            let mut conn = db.0.lock().unwrap();
            let tx = conn.transaction()?;
            let changed = tx.execute(
                "UPDATE objectives SET status='escalated' WHERE id=?1 AND status='active'",
                [id],
            )?;
            if changed == 1 {
                let reason = redact(&format!("{error:#}"));
                tx.execute(
                    "UPDATE objective_deliveries SET recoverable=1 WHERE objective_id=?1",
                    [id],
                )?;
                tx.execute(
                    "UPDATE tasks SET status='blocked',summary=?2 WHERE id=?1 AND status='running'",
                    params![task, reason],
                )?;
                event(&tx, id, "fixture_blocked", &reason)?;
            }
            tx.commit()?;
            drop(conn);
            finish_stopped(db, id, task)
        }
    }
}

fn finish_stopped(db: &Db, id: i64, task: i64) -> Result<()> {
    db.0.lock().unwrap().execute(
        "UPDATE tasks SET status=CASE WHEN (SELECT status FROM objectives WHERE id=?1)='cancelled'
            THEN 'cancelled' ELSE 'interrupted' END, summary='Objective stopped or expired'
         WHERE id=?2 AND status='running' AND EXISTS (
            SELECT 1 FROM objectives o JOIN objective_deliveries d ON d.objective_id=o.id
            WHERE o.id=?1 AND (o.status IN ('cancelled','escalated') OR unixepoch() >= d.started+?3))",
        params![id, task, SECONDS],
    )?;
    Ok(())
}

fn prepare(db: &Db, state: &Path, id: i64, task: i64) -> Result<Option<Candidate>> {
    let claim = active_claim(&db.0.lock().unwrap(), id, task)?;
    let Some(mut claim) = claim else {
        return Ok(None);
    };
    let repo = Repo::at(state, id);
    if claim.initial.is_none() {
        let initial = repo.setup()?;
        repo.require(&initial)?;
        let conn = db.0.lock().unwrap();
        if active_claim(&conn, id, task)?.is_none() {
            return Ok(None);
        }
        conn.execute(
            "UPDATE objective_deliveries SET base=?2,candidate=?2 WHERE objective_id=?1 AND base IS NULL",
            params![id, initial],
        )?;
        claim.initial = Some(initial.clone());
        claim.parent = Some(initial);
    }
    let base = claim
        .parent
        .as_deref()
        .context("objective candidate is missing")?;
    let pending: Option<Candidate> =
        db.0.lock()
            .unwrap()
            .query_row(
                "SELECT base,candidate,policy FROM delivery_reviews WHERE task_id=?1 AND attempt=?2
         AND verdict='pass' AND integrated=0",
                params![task, claim.attempt],
                |r| {
                    Ok(Candidate {
                        base: r.get(0)?,
                        revision: r.get(1)?,
                        policy: r.get(2)?,
                    })
                },
            )
            .optional()?;
    if pending.is_some() {
        return Ok(pending);
    }
    repo.require(base)?;
    let candidate = repo.build(base, claim.step, claim.attempt)?;
    repo.verify_delta(base, &candidate, claim.step)?;
    let passed = repo.review(&candidate, claim.step)?;
    let verdict = if passed { "pass" } else { "changes" };
    let mut conn = db.0.lock().unwrap();
    let tx = conn.transaction()?;
    if active_claim(&tx, id, task)?.is_none() {
        return Ok(None);
    }
    let was_rejected: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM delivery_reviews WHERE task_id=?1 AND verdict='changes')",
        [task],
        |r| r.get(0),
    )?;
    let finding = match (claim.step, passed) {
        (Step::Implementation, false) => {
            json!({"id":FINDING,"status":"open","detail":"The candidate rejects zero. It must preserve zero as a valid count."})
        }
        (Step::Implementation, true) if was_rejected => {
            json!({"id":FINDING,"status":"closed","detail":"Rechecked the non-negative return path on the corrected commit."})
        }
        _ => Value::Null,
    };
    let evidence = json!({
        "verification": "Commit parent and permitted file delta checked",
        "review": verdict, "finding": finding, "simulated": true,
    });
    tx.execute(
        "INSERT INTO delivery_reviews(task_id,attempt,base,candidate,policy,verdict,evidence)
         VALUES (?1,?2,?3,?4,?5,?6,?7)",
        params![
            task,
            claim.attempt,
            base,
            candidate,
            claim.policy,
            verdict,
            evidence.to_string()
        ],
    )?;
    if passed {
        event(
            &tx,
            id,
            "integration_prepared",
            &format!("Task #{task} verified against {candidate}"),
        )?;
    } else if claim.attempt < ATTEMPTS {
        tx.execute(
            "UPDATE tasks SET status='queued',summary='Independent fixture review found a regression; correction queued' WHERE id=?1",
            [task],
        )?;
        event(
            &tx,
            id,
            "correction_queued",
            &format!("Task #{task}, {FINDING}, candidate {candidate}"),
        )?;
    } else {
        tx.execute("UPDATE tasks SET status='blocked',summary='Fixture review budget exhausted' WHERE id=?1", [task])?;
        tx.execute("UPDATE objectives SET status='escalated' WHERE id=?1", [id])?;
        event(
            &tx,
            id,
            "review_budget_exhausted",
            &format!("Task #{task} still has a blocking review finding"),
        )?;
    }
    tx.commit()?;
    Ok(passed.then_some(Candidate {
        base: base.into(),
        revision: candidate,
        policy: claim.policy,
    }))
}

fn publish(db: &Db, state: &Path, id: i64, task: i64, intent: &Candidate) -> Result<()> {
    let repo = Repo::at(state, id);
    let claim = active_claim(&db.0.lock().unwrap(), id, task)?;
    let Some(claim) = claim else {
        return Ok(());
    };
    ensure!(
        claim.parent.as_deref() == Some(&intent.base) && claim.policy == intent.policy,
        "prepared integration has a stale base or policy"
    );
    repo.verify_delta(&intent.base, &intent.revision, claim.step)?;
    ensure!(
        repo.review(&intent.revision, claim.step)?,
        "prepared candidate failed fresh independent fixture review"
    );
    if claim.step == Step::Coverage {
        repo.verify_combined(
            claim
                .initial
                .as_deref()
                .context("missing fixture baseline")?,
            &intent.revision,
        )?;
    }

    let mut conn = db.0.lock().unwrap();
    let tx = conn.transaction()?;
    if active_claim(&tx, id, task)?.is_none() {
        return Ok(());
    }
    let handoff = if claim.step == Step::Coverage {
        let corrected: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM delivery_reviews r JOIN objective_tasks t ON t.task_id=r.task_id
             WHERE t.objective_id=?1 AND r.verdict='changes' AND json_extract(r.evidence,'$.finding.id')=?2)",
            params![id, FINDING], |r| r.get(0),
        )?;
        let specification: Value = serde_json::from_str(&spec_body(&tx, id, claim.specification)?)?;
        Some(json!({
            "specification_revision": claim.specification,
            "specification": specification,
            "repository": repo.path,
            "branch": repo.branch,
            "candidate": intent.revision,
            "policy": intent.policy,
            "summary": "Added count validation and zero regression coverage.",
            "verification": "Combined commit checked against the approved file scope and full fixture content.",
            "independent_review": "Detailed fixture content review passed on the combined commit.",
            "criteria": CRITERIA,
            "resolved_findings": if corrected { vec![FINDING] } else { vec![] },
            "unresolved_findings": [],
            "plan_deviations": if corrected { vec!["The counter implementation needed a bounded review correction."] } else { vec![] },
            "limitations": "Synthetic workers and source checks. No project commands or live provider ran.",
            "next_action": "Inspect and accept or reject this exact candidate.",
        }).to_string())
    } else {
        None
    };
    let updated = tx.execute(
        "UPDATE delivery_reviews SET integrated=1 WHERE task_id=?1 AND attempt=?2 AND base=?3
         AND candidate=?4 AND policy=?5 AND verdict='pass' AND integrated=0",
        params![
            task,
            claim.attempt,
            intent.base,
            intent.revision,
            intent.policy
        ],
    )?;
    ensure!(updated == 1, "prepared evidence is missing or stale");
    // Ref update is serialized with cancellation and durable DB transitions.
    // Rollback leaves the original prepared intent available for crash replay.
    repo.advance(&intent.base, &intent.revision)?;
    tx.execute(
        "UPDATE objective_deliveries SET candidate=?2,handoff=?3 WHERE objective_id=?1",
        params![id, intent.revision, handoff],
    )?;
    tx.execute(
        "UPDATE tasks SET status='completed',summary=?2 WHERE id=?1 AND status='running'",
        params![
            task,
            format!(
                "Independently verified and incorporated into objective branch at {}",
                intent.revision
            )
        ],
    )?;
    event(
        &tx,
        id,
        "child_integrated",
        &format!("Task #{task} at {}", intent.revision),
    )?;
    if handoff.is_some() {
        tx.execute("UPDATE objectives SET status='ready' WHERE id=?1", [id])?;
        event(&tx, id, "delivery_ready", &intent.revision)?;
    }
    tx.commit()?;
    Ok(())
}

pub fn view(conn: &Connection, id: i64) -> Result<Option<Value>> {
    let repo: Option<Value> = conn
        .query_row(
            "SELECT d.request,d.latest_spec,d.approved_spec,d.base,d.candidate,
                d.recoverable=1 AND d.recoveries<2 AND unixepoch()<d.started+?2 AND EXISTS (
                    SELECT 1 FROM tasks t WHERE t.id IN (d.implementation,d.coverage) AND t.status='blocked'
                    AND (t.attempts<?3 OR EXISTS(SELECT 1 FROM delivery_reviews r WHERE r.task_id=t.id
                        AND r.attempt=t.attempts AND r.verdict='pass' AND r.integrated=0))
                ),d.handoff,d.started
             FROM objective_deliveries d WHERE d.objective_id=?1",
            params![id, SECONDS, ATTEMPTS],
            |r| {
                Ok(json!({
                    "request":r.get::<_,String>(0)?,"latest_spec":r.get::<_,i64>(1)?,
                    "approved_spec":r.get::<_,Option<i64>>(2)?,"base":r.get::<_,Option<String>>(3)?,
                    "candidate":r.get::<_,Option<String>>(4)?,"recoverable":r.get::<_,Option<bool>>(5)?.unwrap_or(false),
                    "handoff":r.get::<_,Option<String>>(6)?,"started":r.get::<_,Option<i64>>(7)?
                }))
            },
        )
        .optional()?;
    let Some(mut report) = repo else {
        return Ok(None);
    };
    let mut specs =
        conn.prepare("SELECT body FROM objective_specs WHERE objective_id=?1 ORDER BY revision")?;
    let specs = specs
        .query_map([id], |r| r.get::<_, String>(0))?
        .map(|r| Ok(serde_json::from_str::<Value>(&r?)?))
        .collect::<Result<Vec<_>>>()?;
    let mut reviews = conn.prepare(
        "SELECT r.task_id,r.attempt,r.base,r.candidate,r.policy,r.evidence,r.integrated
         FROM delivery_reviews r JOIN objective_tasks t ON t.task_id=r.task_id
         WHERE t.objective_id=?1 ORDER BY r.task_id,r.attempt",
    )?;
    let reviews = reviews.query_map([id], |r| {
        Ok((
            r.get::<_, i64>(0)?, r.get::<_, i64>(1)?, r.get::<_, String>(2)?,
            r.get::<_, String>(3)?, r.get::<_, String>(4)?, r.get::<_, String>(5)?, r.get::<_, bool>(6)?,
        ))
    })?.map(|r| {
        let (task,attempt,base,candidate,policy,evidence,integrated) = r?;
        Ok(json!({"task_id":task,"attempt":attempt,"base":base,"candidate":candidate,"policy":policy,
            "evidence":serde_json::from_str::<Value>(&evidence)?,"integrated":integrated}))
    }).collect::<Result<Vec<_>>>()?;
    if let Some(raw) = report["handoff"].as_str() {
        report["handoff"] = serde_json::from_str(raw)?;
    }
    report["specifications"] = json!(specs);
    report["reviews"] = json!(reviews);
    Ok(Some(report))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        fs,
        path::PathBuf,
        sync::atomic::{AtomicU64, Ordering},
    };

    struct Fixture {
        state: PathBuf,
        cfg: Config,
        profile: Profile,
        id: i64,
        first: i64,
        second: i64,
    }

    impl Fixture {
        fn start() -> Result<(Self, Db)> {
            static NEXT: AtomicU64 = AtomicU64::new(0);
            let state = std::env::temp_dir().join(format!(
                "excude-delivery-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            fs::create_dir(&state)?;
            let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
            let (cfg, profile, _) = config::load(&root, Path::new("config/factory.toml"))?;
            let db = Db::open(&state.join("factory.db"))?;
            let id = db.submit_delivery(
                Submit {
                    title: "Counter".into(),
                    objective: "Preserve zero".into(),
                },
                &cfg,
                &profile,
            )?;
            db.delivery_action(
                id,
                Action::ApproveSpec {
                    expected_revision: 1,
                },
                &cfg,
                &profile,
                &state,
            )?;
            let tasks = db.list()?;
            let first = tasks
                .iter()
                .find(|task| task.dependencies.is_empty())
                .unwrap()
                .id;
            let second = tasks
                .iter()
                .find(|task| task.dependencies == [first])
                .unwrap()
                .id;
            Ok((
                Self {
                    state,
                    cfg,
                    profile,
                    id,
                    first,
                    second,
                },
                db,
            ))
        }

        fn action(&self, db: &Db, action: Action) -> Result<()> {
            db.delivery_action(self.id, action, &self.cfg, &self.profile, &self.state)
        }

        fn prepare_correction(&self, db: &Db) -> Result<Candidate> {
            assert!(db.claim(self.first, "luna")?);
            assert!(prepare(db, &self.state, self.id, self.first)?.is_none());
            assert_eq!(db.get(self.first)?.status, "queued");
            assert!(db.claim(self.first, "luna")?);
            prepare(db, &self.state, self.id, self.first)?.context("missing prepared correction")
        }

        fn objective(&self, db: &Db) -> Result<Value> {
            Ok(db.objectives()?["objectives"][0].clone())
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.state);
        }
    }

    #[test]
    fn integration_conflict_keeps_dependency_waiting_and_recovers_verified_intent() -> Result<()> {
        let (fixture, db) = Fixture::start()?;
        let intent = fixture.prepare_correction(&db)?;
        let repo = Repo::at(&fixture.state, fixture.id);
        let lock = repo.path.join(format!("{}.lock", repo.branch));
        fs::write(&lock, "")?;
        run(&db, &fixture.state, fixture.id, fixture.first)?;

        let blocked = fixture.objective(&db)?;
        assert_eq!(blocked["status"], "escalated");
        assert_eq!(blocked["delivery"]["recoverable"], true);
        assert_eq!(db.get(fixture.first)?.status, "blocked");
        assert_eq!(db.get(fixture.second)?.attempts, 0);
        assert_eq!(blocked["delivery"]["candidate"], intent.base);
        assert_eq!(blocked["delivery"]["reviews"][1]["integrated"], false);
        repo.require(&intent.base)?;

        fs::remove_file(lock)?;
        fixture.action(&db, Action::Recover)?;
        assert!(db.claim(fixture.first, "luna")?);
        run(&db, &fixture.state, fixture.id, fixture.first)?;
        repo.require(&intent.revision)?;
        assert_eq!(db.get(fixture.first)?.attempts, ATTEMPTS);
        assert_eq!(db.get(fixture.first)?.status, "completed");
        assert!(db.claim(fixture.second, "luna")?);
        run(&db, &fixture.state, fixture.id, fixture.second)?;
        assert_eq!(fixture.objective(&db)?["status"], "ready");
        Ok(())
    }

    #[test]
    fn restart_replays_ref_update_before_releasing_dependent_task() -> Result<()> {
        let (fixture, db) = Fixture::start()?;
        let intent = fixture.prepare_correction(&db)?;
        let repo = Repo::at(&fixture.state, fixture.id);
        // Simulate a crash after the ref update but before its DB transaction commits.
        repo.advance(&intent.base, &intent.revision)?;
        assert_eq!(db.get(fixture.first)?.status, "running");
        drop(db);

        let restarted = Db::open(&fixture.state.join("factory.db"))?;
        assert_eq!(restarted.get(fixture.first)?.status, "queued");
        assert_eq!(restarted.get(fixture.second)?.attempts, 0);
        assert!(restarted.claim(fixture.first, "luna")?);
        run(&restarted, &fixture.state, fixture.id, fixture.first)?;
        let snapshot = fixture.objective(&restarted)?;
        assert_eq!(snapshot["delivery"]["reviews"].as_array().unwrap().len(), 2);
        assert_eq!(snapshot["delivery"]["candidate"], intent.revision);
        assert_eq!(restarted.get(fixture.first)?.status, "completed");
        assert_eq!(restarted.get(fixture.first)?.attempts, ATTEMPTS);
        repo.require(&intent.revision)?;
        Ok(())
    }

    #[test]
    fn fixture_is_unavailable_to_live_and_manifest_profiles() -> Result<()> {
        let (fixture, db) = Fixture::start()?;
        let mut cfg = fixture.cfg.clone();
        let mut profile = fixture.profile.clone();
        assert!(available(&cfg, &profile));
        cfg.provider.mode = "codex".into();
        assert!(!available(&cfg, &profile));
        assert!(db
            .delivery_action(fixture.id, Action::Cancel, &cfg, &profile, &fixture.state)
            .is_err());
        cfg.provider.mode = "mock".into();
        profile.manifest_required = true;
        assert!(!available(&cfg, &profile));
        assert!(db
            .submit_delivery(
                Submit {
                    title: "Invalid".into(),
                    objective: "Invalid".into()
                },
                &cfg,
                &profile
            )
            .is_err());
        Ok(())
    }

    #[test]
    fn cancelled_objective_cannot_publish_a_prepared_candidate() -> Result<()> {
        let (fixture, db) = Fixture::start()?;
        let intent = fixture.prepare_correction(&db)?;
        fixture.action(&db, Action::Cancel)?;
        run(&db, &fixture.state, fixture.id, fixture.first)?;
        Repo::at(&fixture.state, fixture.id).require(&intent.base)?;
        assert_eq!(fixture.objective(&db)?["status"], "cancelled");
        assert_eq!(db.get(fixture.first)?.status, "cancelled");
        assert_eq!(db.get(fixture.second)?.status, "cancelled");
        Ok(())
    }

    #[test]
    fn stale_prepared_evidence_cannot_advance_the_branch() -> Result<()> {
        let (fixture, db) = Fixture::start()?;
        let intent = fixture.prepare_correction(&db)?;
        db.0.lock().unwrap().execute(
            "UPDATE delivery_reviews SET policy='prior-policy' WHERE task_id=?1 AND verdict='pass'",
            [fixture.first],
        )?;
        run(&db, &fixture.state, fixture.id, fixture.first)?;
        Repo::at(&fixture.state, fixture.id).require(&intent.base)?;
        assert_eq!(fixture.objective(&db)?["status"], "escalated");
        assert_eq!(db.get(fixture.first)?.status, "blocked");
        assert_eq!(db.get(fixture.second)?.attempts, 0);
        Ok(())
    }
}
