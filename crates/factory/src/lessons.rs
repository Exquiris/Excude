use crate::db::{Db, Task};
use anyhow::{bail, Result};
use rusqlite::{params, OptionalExtension};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

#[derive(Clone, Debug, Serialize)]
pub struct Lesson {
    pub id: i64,
    pub task_id: Option<i64>,
    pub created_at: String,
    pub updated_at: String,
    pub role: String,
    pub title: String,
    pub expected: String,
    pub actual: String,
    pub cause: String,
    pub next_time: String,
    pub evidence: String,
    pub confidence: String,
    pub status: String,
    pub uses: i64,
    pub helpful: i64,
    pub unhelpful: i64,
}

#[derive(Clone, Debug, Deserialize)]
pub struct LessonInput {
    pub task_id: Option<i64>,
    pub role: String,
    pub title: String,
    pub expected: String,
    pub actual: String,
    pub cause: String,
    pub next_time: String,
    pub evidence: String,
    pub confidence: String,
    pub status: String,
}

#[derive(Deserialize)]
pub struct LessonProposal {
    pub title: String,
    pub expected: String,
    pub actual: String,
    pub cause: String,
    pub next_time: String,
    pub evidence: String,
    pub confidence: String,
}

impl LessonProposal {
    pub fn for_task(self, task: &Task) -> LessonInput {
        LessonInput {
            task_id: Some(task.id),
            role: task.role.clone(),
            title: self.title,
            expected: self.expected,
            actual: self.actual,
            cause: self.cause,
            next_time: self.next_time,
            evidence: self.evidence,
            confidence: self.confidence,
            status: "proposed".into(),
        }
    }
}

impl LessonInput {
    fn validate(&self) -> Result<()> {
        for (name, value, limit) in [
            ("role", &self.role, 80),
            ("title", &self.title, 200),
            ("expected", &self.expected, 1500),
            ("actual", &self.actual, 1500),
            ("cause", &self.cause, 1500),
            ("next_time", &self.next_time, 1500),
            ("evidence", &self.evidence, 2000),
        ] {
            if value.trim().is_empty() || value.chars().count() > limit {
                bail!("{name} must contain 1 to {limit} characters");
            }
        }
        if !["suspected", "confirmed", "verified"].contains(&self.confidence.as_str()) {
            bail!("invalid confidence");
        }
        if !["proposed", "active", "retired"].contains(&self.status.as_str()) {
            bail!("invalid lesson status");
        }
        Ok(())
    }
    fn key(&self) -> String {
        format!("{}|{}|{}", self.role, self.title, self.next_time)
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .to_lowercase()
    }
}

impl Db {
    pub fn lesson_metric(&self, name: &str) -> Result<()> {
        self.0.lock().unwrap().execute(
            "INSERT INTO lesson_metrics(name,count) VALUES (?1,1) ON CONFLICT(name) DO UPDATE SET count=count+1",
            [name],
        )?;
        Ok(())
    }
    pub fn lesson_metrics(&self) -> Result<std::collections::BTreeMap<String, i64>> {
        let conn = self.0.lock().unwrap();
        let mut stmt = conn.prepare("SELECT name,count FROM lesson_metrics ORDER BY name")?;
        let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }
    pub fn retrospective_signals(&self) -> Result<Vec<(i64, i64, String)>> {
        let conn = self.0.lock().unwrap();
        let mut stmt = conn.prepare("SELECT task_id,attempt,kind FROM retrospective_signals ORDER BY created DESC LIMIT 200")?;
        let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }
    pub fn lessons(&self) -> Result<Vec<Lesson>> {
        let conn = self.0.lock().unwrap();
        let mut stmt = conn.prepare("SELECT id,task_id,created_at,updated_at,role,title,expected,actual,cause,next_time,evidence,confidence,status,
            (SELECT count(*) FROM lesson_uses WHERE lesson_id=lessons.id),
            (SELECT count(*) FROM lesson_feedback WHERE lesson_id=lessons.id AND helpful=1),
            (SELECT count(*) FROM lesson_feedback WHERE lesson_id=lessons.id AND helpful=0)
            FROM lessons ORDER BY id DESC")?;
        let rows = stmt.query_map([], |r| {
            Ok(Lesson {
                id: r.get(0)?,
                task_id: r.get(1)?,
                created_at: r.get(2)?,
                updated_at: r.get(3)?,
                role: r.get(4)?,
                title: r.get(5)?,
                expected: r.get(6)?,
                actual: r.get(7)?,
                cause: r.get(8)?,
                next_time: r.get(9)?,
                evidence: r.get(10)?,
                confidence: r.get(11)?,
                status: r.get(12)?,
                uses: r.get(13)?,
                helpful: r.get(14)?,
                unhelpful: r.get(15)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }
    /// An identical lesson is retained without changing its status or human edits.
    pub fn insert_lesson(&self, lesson: &LessonInput) -> Result<i64> {
        lesson.validate()?;
        let conn = self.0.lock().unwrap();
        let inserted = conn.execute("INSERT OR IGNORE INTO lessons(task_id,role,title,expected,actual,cause,next_time,evidence,confidence,status,dedup_key) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11)",
            params![lesson.task_id,lesson.role,lesson.title,lesson.expected,lesson.actual,lesson.cause,lesson.next_time,lesson.evidence,lesson.confidence,lesson.status,lesson.key()])?;
        conn.execute("INSERT INTO lesson_metrics(name,count) VALUES (?1,1) ON CONFLICT(name) DO UPDATE SET count=count+1",
            [if inserted == 0 { "duplicates" } else { "inserted" }])?;
        Ok(conn.query_row(
            "SELECT id FROM lessons WHERE dedup_key=?1",
            [lesson.key()],
            |r| r.get(0),
        )?)
    }
    pub fn update_lesson(&self, id: i64, lesson: &LessonInput) -> Result<()> {
        lesson.validate()?;
        let conn = self.0.lock().unwrap();
        let previous: Option<String> = conn
            .query_row("SELECT status FROM lessons WHERE id=?1", [id], |r| r.get(0))
            .optional()?;
        let changed = conn.execute("UPDATE lessons SET task_id=?2,role=?3,title=?4,expected=?5,actual=?6,cause=?7,next_time=?8,evidence=?9,confidence=?10,status=?11,dedup_key=?12,updated_at=strftime('%Y-%m-%dT%H:%M:%SZ','now') WHERE id=?1",
            params![id,lesson.task_id,lesson.role,lesson.title,lesson.expected,lesson.actual,lesson.cause,lesson.next_time,lesson.evidence,lesson.confidence,lesson.status,lesson.key()])?;
        if changed == 0 {
            bail!("lesson not found");
        }
        if previous.as_deref() != Some("active") && lesson.status == "active" {
            conn.execute("INSERT INTO lesson_metrics(name,count) VALUES ('activated',1) ON CONFLICT(name) DO UPDATE SET count=count+1", [])?;
        }
        Ok(())
    }
    pub fn lesson_feedback(&self, id: i64, helpful: bool) -> Result<()> {
        let conn = self.0.lock().unwrap();
        conn.execute(
            "INSERT INTO lesson_feedback(lesson_id,helpful) VALUES (?1,?2)",
            params![id, helpful],
        )?;
        Ok(())
    }
    pub fn lesson_context(&self, task: &Task, stage: &str) -> Result<String> {
        let terms = |s: &str| -> HashSet<String> {
            s.split(|c: char| !c.is_alphanumeric())
                .filter(|w| w.len() >= 5)
                .map(str::to_lowercase)
                .collect()
        };
        let query = terms(&format!(
            "{} {} {}",
            task.title, task.objective, task.acceptance
        ));
        let mut ranked: Vec<_> = self
            .lessons()?
            .into_iter()
            .filter_map(|lesson| {
                if lesson.status == "retired"
                    || (lesson.status == "proposed" && lesson.task_id != Some(task.id))
                {
                    return None;
                }
                let overlap = terms(&format!(
                    "{} {} {}",
                    lesson.title, lesson.actual, lesson.next_time
                ))
                .intersection(&query)
                .count()
                .min(5);
                let role_match = lesson.role == task.role;
                let same_task = lesson.task_id == Some(task.id);
                if overlap == 0 && !role_match && !same_task {
                    return None;
                }
                Some((
                    (usize::from(same_task) * 10 + usize::from(role_match) * 3 + overlap) as i64
                        + (lesson.helpful - lesson.unhelpful).clamp(-2, 2),
                    lesson,
                ))
            })
            .collect();
        ranked.sort_by(|a, b| b.0.cmp(&a.0).then(b.1.id.cmp(&a.1.id)));
        let mut out = String::new();
        for (_, lesson) in ranked.into_iter().take(4) {
            let entry = format!("\nLesson #{} ({}, {}): {}\nExpected: {}\nActual: {}\nCause: {}\nAdvice: {}\nEvidence: {}\n",
                lesson.id,lesson.status,lesson.confidence,lesson.title,lesson.expected,lesson.actual,lesson.cause,lesson.next_time,lesson.evidence);
            if out.chars().count() + entry.chars().count() <= 4000 {
                out.push_str(&entry);
                self.0.lock().unwrap().execute(
                    "INSERT OR IGNORE INTO lesson_uses(lesson_id,task_id,attempt,stage) VALUES (?1,?2,?3,?4)",
                    params![lesson.id, task.id, (task.attempts + 1) as i64, stage],
                )?;
                self.lesson_metric("retrievals")?;
            }
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::NewTask;
    use std::path::Path;

    fn fixture() -> (Db, Task, Task, LessonInput) {
        let db = Db::open(Path::new(":memory:")).unwrap();
        let task = |title: &str| {
            let id = db
                .add(NewTask {
                    title: title.into(),
                    role: "qa".into(),
                    objective: "Browser smoke verification".into(),
                    acceptance: "Browser journey passes".into(),
                    priority: 1,
                    dependencies: vec![],
                })
                .unwrap();
            db.get(id).unwrap()
        };
        let first = task("Browser tests");
        let second = task("Browser regression");
        let lesson = LessonInput {
            task_id: Some(first.id),
            role: "qa".into(),
            title: "Browser host evidence".into(),
            expected: "Browser works".into(),
            actual: "Sandbox browser failed".into(),
            cause: "Suspected sandbox restriction".into(),
            next_time: "Check host evidence".into(),
            evidence: "Task checkpoint".into(),
            confidence: "suspected".into(),
            status: "proposed".into(),
        };
        (db, first, second, lesson)
    }

    #[test]
    fn proposals_are_scoped_until_activated_and_retired_lessons_are_excluded() {
        let (db, first, second, mut lesson) = fixture();
        let id = db.insert_lesson(&lesson).unwrap();
        assert_eq!(id, db.insert_lesson(&lesson).unwrap());
        assert!(db
            .lesson_context(&first, "builder")
            .unwrap()
            .contains("Browser host evidence"));
        assert!(db.lesson_context(&second, "builder").unwrap().is_empty());
        lesson.status = "active".into();
        db.update_lesson(id, &lesson).unwrap();
        assert!(db
            .lesson_context(&second, "reviewer")
            .unwrap()
            .contains("Browser host evidence"));
        db.lesson_feedback(id, true).unwrap();
        let saved = db.lessons().unwrap().remove(0);
        assert_eq!((saved.uses, saved.helpful, saved.unhelpful), (2, 1, 0));
        lesson.status = "retired".into();
        db.update_lesson(id, &lesson).unwrap();
        assert!(db.lesson_context(&first, "builder").unwrap().is_empty());
        assert_eq!(id, db.insert_lesson(&lesson).unwrap());
        assert_eq!(db.lessons().unwrap()[0].status, "retired");
    }

    #[test]
    fn context_is_bounded_and_invalid_lessons_are_rejected() {
        let (db, first, _, mut lesson) = fixture();
        for i in 0..12 {
            lesson.title = format!("Browser lesson {i}");
            lesson.status = "active".into();
            db.insert_lesson(&lesson).unwrap();
        }
        let context = db.lesson_context(&first, "builder").unwrap();
        assert_eq!(context.matches("Lesson #").count(), 4);
        assert!(context.chars().count() <= 4000);
        lesson.cause.clear();
        assert!(db.insert_lesson(&lesson).is_err());
        assert!(db.lesson_feedback(9999, true).is_err());
    }
}
