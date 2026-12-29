//! Specification approval for a single task in the existing trusted-project workflow.
use crate::db::Db;
use anyhow::{ensure, Result};
use rusqlite::{params, Connection, OptionalExtension};
use serde::Serialize;
use std::collections::BTreeMap;

#[derive(Debug, Serialize)]
pub struct Spec {
    pub revision: i64,
    pub approved: bool,
    pub base: Option<String>,
    pub brief: Option<String>,
}

pub fn init(conn: &Connection) -> Result<()> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS feature_specs (
            task_id INTEGER PRIMARY KEY REFERENCES tasks(id),
            revision INTEGER NOT NULL DEFAULT 0,
            approved INTEGER NOT NULL DEFAULT 0,
            base TEXT, brief TEXT
         );",
    )?;
    Ok(())
}

impl Db {
    pub fn feature_specs(&self) -> Result<BTreeMap<i64, Spec>> {
        let conn = self.0.lock().unwrap();
        let mut query =
            conn.prepare("SELECT task_id,revision,approved,base,CASE WHEN approved=0 THEN brief ELSE NULL END FROM feature_specs")?;
        let rows = query.query_map([], |row| {
            Ok((
                row.get(0)?,
                Spec {
                    revision: row.get(1)?,
                    approved: row.get(2)?,
                    base: row.get(3)?,
                    brief: row.get(4)?,
                },
            ))
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn feature_spec(&self, id: i64) -> Result<Option<Spec>> {
        Ok(self
            .0
            .lock()
            .unwrap()
            .query_row(
                "SELECT revision,approved,base,brief FROM feature_specs WHERE task_id=?1",
                [id],
                |row| {
                    Ok(Spec {
                        revision: row.get(0)?,
                        approved: row.get(1)?,
                        base: row.get(2)?,
                        brief: row.get(3)?,
                    })
                },
            )
            .optional()?)
    }

    pub fn record_feature_spec(&self, id: i64, base: &str, brief: &str) -> Result<()> {
        ensure!(
            !brief.trim().is_empty() && brief.len() <= 64 * 1024,
            "invalid specification length"
        );
        let mut conn = self.0.lock().unwrap();
        let tx = conn.transaction()?;
        let changed = tx.execute(
            "UPDATE feature_specs SET revision=revision+1,base=?2,brief=?3
             WHERE task_id=?1 AND approved=0 AND EXISTS (SELECT 1 FROM tasks WHERE id=?1 AND status='running')",
            params![id,base,brief],
        )?;
        ensure!(
            changed == 1,
            "task changed while drafting its specification"
        );
        tx.execute("UPDATE tasks SET status='blocked',attempts=0,summary='Specification ready for approval' WHERE id=?1",[id])?;
        tx.execute(
            "INSERT INTO events(task_id,message) VALUES (?1,'Specification ready for approval')",
            [id],
        )?;
        tx.commit()?;
        Ok(())
    }

    pub fn decide_feature_spec(
        &self,
        id: i64,
        revision: i64,
        feedback: Option<&str>,
    ) -> Result<()> {
        if let Some(feedback) = feedback {
            ensure!(
                !feedback.trim().is_empty() && feedback.len() <= 4000,
                "specification feedback must contain 1 to 4000 bytes"
            );
        }
        let mut conn = self.0.lock().unwrap();
        let tx = conn.transaction()?;
        let changed = tx.execute(
            "UPDATE feature_specs SET approved=?3,brief=CASE WHEN ?3 THEN brief ELSE NULL END
             WHERE task_id=?1 AND revision=?2 AND approved=0 AND brief IS NOT NULL
             AND EXISTS (SELECT 1 FROM tasks WHERE id=?1 AND status='blocked')",
            params![id, revision, feedback.is_none()],
        )?;
        ensure!(
            changed == 1,
            "specification changed or is no longer awaiting approval"
        );
        let summary = match feedback {
            Some(note) => format!(
                "Revise specification using this operator feedback:\n{}",
                crate::manifest::redact(note)
            ),
            None => "Specification approved. Implementation queued.".into(),
        };
        tx.execute(
            "UPDATE tasks SET status='queued',attempts=0,summary=?2 WHERE id=?1",
            params![id, summary],
        )?;
        tx.execute(
            "INSERT INTO events(task_id,message) VALUES (?1,?2)",
            params![
                id,
                if feedback.is_some() {
                    "Specification revision requested"
                } else {
                    "Specification approved via local API"
                }
            ],
        )?;
        tx.commit()?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use crate::db::{Db, NewTask};

    #[test]
    fn feature_requires_the_current_specification_before_building() -> anyhow::Result<()> {
        let db = Db::open(std::path::Path::new(":memory:"))?;
        let id = db.add_feature(NewTask {
            title: "Count zero".into(),
            role: "native".into(),
            objective: "Preserve zero".into(),
            acceptance: "Zero stays valid".into(),
            priority: 1,
            dependencies: vec![],
        })?;
        assert!(db.decide_feature_spec(id, 0, None).is_err());
        assert!(db.claim(id, "sol")?);
        db.record_feature_spec(id, "base", "# First spec")?;
        assert_eq!(db.get(id)?.status, "blocked");
        assert!(!db.claim(id, "sol")?);
        db.decide_feature_spec(id, 1, Some("Include the boundary case"))?;
        assert!(db.decide_feature_spec(id, 1, None).is_err());
        assert!(db.claim(id, "sol")?);
        db.record_feature_spec(id, "base", "# Revised spec")?;
        assert!(db.decide_feature_spec(id, 1, None).is_err());
        db.decide_feature_spec(id, 2, None)?;
        assert!(db.decide_feature_spec(id, 2, None).is_err());
        assert!(db.claim(id, "sol")?);
        let spec = db.feature_spec(id)?.unwrap();
        assert!(spec.approved);
        assert_eq!(spec.brief.as_deref(), Some("# Revised spec"));
        Ok(())
    }
}
