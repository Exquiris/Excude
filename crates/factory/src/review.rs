//! Persistent review findings. Only a reviewer for the same task and stage
//! can close a finding, and silence never resolves it.
use crate::db::Db;
use anyhow::{bail, Result};
use rusqlite::params;
use serde_json::{json, Value};

pub fn findings(conn: &rusqlite::Connection, tasks: &[i64]) -> Result<Vec<Value>> {
    let mut stmt = conn.prepare(
        "SELECT id,stage,finding,status FROM review_findings WHERE task_id=?1 ORDER BY id",
    )?;
    let mut result = Vec::new();
    for task in tasks {
        let rows = stmt.query_map([task], |r| {
            Ok(json!({
                "task_id":task,"id":r.get::<_,i64>(0)?,"stage":r.get::<_,String>(1)?,
                "finding":r.get::<_,String>(2)?,"status":r.get::<_,String>(3)?
            }))
        })?;
        result.extend(rows.collect::<rusqlite::Result<Vec<_>>>()?);
    }
    Ok(result)
}

pub fn open_findings(db: &Db, task: i64, stage: &str) -> Result<Vec<Value>> {
    let conn = db.0.lock().unwrap();
    let mut stmt = conn.prepare(
        "SELECT id,finding FROM review_findings WHERE task_id=?1 AND stage=?2 AND status='open' ORDER BY id")?;
    let rows = stmt.query_map(params![task, stage], |r| {
        Ok(json!({"id":r.get::<_,i64>(0)?,"finding":r.get::<_,String>(1)?}))
    })?;
    Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
}

pub fn record(db: &Db, task: i64, stage: &str, message: &str) -> Result<String> {
    let mut verdict: Value = serde_json::from_str(message)?;
    let decision = verdict["verdict"].as_str().unwrap_or("");
    if !["pass", "changes", "blocked"].contains(&decision) {
        bail!("invalid review verdict");
    }
    let findings: Vec<String> = serde_json::from_value(verdict["findings"].clone())?;
    if findings.len() > 32
        || findings
            .iter()
            .any(|f| f.trim().is_empty() || f.len() > 4000)
    {
        bail!("invalid review findings");
    }
    let resolved: Vec<i64> = match verdict.get("resolved_ids") {
        Some(ids) => serde_json::from_value(ids.clone())?,
        None => vec![],
    };
    let mut conn = db.0.lock().unwrap();
    let tx = conn.transaction()?;
    for id in resolved {
        let changed = tx.execute(
            "UPDATE review_findings SET status='closed' WHERE id=?1 AND task_id=?2 AND stage=?3 AND status='open'",
            params![id,task,stage])?;
        if changed != 1 {
            bail!("resolved finding does not belong to this review");
        }
    }
    if decision == "changes" {
        if findings.is_empty() {
            bail!("changes verdict requires findings");
        }
        for finding in findings {
            let text = crate::manifest::redact(&finding);
            let fingerprint = text
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ")
                .to_lowercase();
            tx.execute("INSERT INTO review_findings(task_id,stage,finding,fingerprint) VALUES (?1,?2,?3,?4)
                ON CONFLICT(task_id,stage,fingerprint) DO UPDATE SET status='open'",
                params![task,stage,text,fingerprint])?;
        }
    }
    let mut stmt = tx.prepare(
        "SELECT id,finding FROM review_findings WHERE task_id=?1 AND stage=?2 AND status='open' ORDER BY id")?;
    let open = stmt
        .query_map(params![task, stage], |r| {
            Ok(format!(
                "#{} {}",
                r.get::<_, i64>(0)?,
                r.get::<_, String>(1)?
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    drop(stmt);
    // A pass cannot silently discard findings from an earlier round.
    if decision == "pass" && !open.is_empty() {
        verdict["verdict"] = json!("changes");
        verdict["findings"] = json!(open);
    }
    tx.commit()?;
    Ok(verdict.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::NewTask;
    #[test]
    fn findings_require_explicit_scoped_resolution() -> Result<()> {
        let db = Db::open(std::path::Path::new(":memory:"))?;
        let task = db.add_feature(NewTask {
            title: "Test".into(),
            role: "native".into(),
            objective: "Build".into(),
            acceptance: "Pass".into(),
            priority: 1,
            dependencies: vec![],
        })?;
        record(
            &db,
            task,
            "security",
            r#"{"verdict":"changes","findings":["Missing authorization"]}"#,
        )?;
        let id = open_findings(&db, task, "security")?[0]["id"]
            .as_i64()
            .unwrap();
        let pass = record(&db, task, "security", r#"{"verdict":"pass","findings":[]}"#)?;
        assert_eq!(serde_json::from_str::<Value>(&pass)?["verdict"], "changes");
        assert!(record(
            &db,
            task,
            "code",
            &json!({"verdict":"pass","findings":[],"resolved_ids":[id]}).to_string()
        )
        .is_err());
        let pass = record(
            &db,
            task,
            "security",
            &json!({"verdict":"pass","findings":[],"resolved_ids":[id]}).to_string(),
        )?;
        assert_eq!(serde_json::from_str::<Value>(&pass)?["verdict"], "pass");
        assert!(open_findings(&db, task, "security")?.is_empty());
        Ok(())
    }
}
