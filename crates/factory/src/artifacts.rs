//! Human-readable task documents, kept outside project worktrees.
use anyhow::{Context, Result};
use serde::Serialize;
use std::{
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

const DOCUMENTS: [(&str, &str); 5] = [
    ("research.md", "Research"),
    ("brief.md", "Implementation brief"),
    ("builder.md", "Implementation report"),
    ("review.md", "Independent review"),
    ("handover.md", "Handover"),
];

pub fn task_dir(state: &Path, id: i64) -> PathBuf {
    state.join("artifacts").join(format!("task-{id}"))
}

pub fn new_run(state: &Path, id: i64) -> Result<PathBuf> {
    let stamp = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
    let dir = task_dir(state, id).join(stamp.to_string());
    std::fs::create_dir_all(&dir)?;
    Ok(dir)
}

fn runs(state: &Path, id: i64) -> Result<Vec<PathBuf>> {
    let root = task_dir(state, id);
    if !root.exists() {
        return Ok(vec![]);
    }
    let mut paths = Vec::new();
    for entry in std::fs::read_dir(root)? {
        let entry = entry?;
        if entry.file_type()?.is_dir()
            && entry
                .file_name()
                .to_string_lossy()
                .chars()
                .all(|c| c.is_ascii_digit())
        {
            paths.push(entry.path());
        }
    }
    paths.sort();
    paths.reverse();
    Ok(paths)
}

pub fn write(dir: &Path, name: &str, content: &str) -> Result<()> {
    anyhow::ensure!(
        DOCUMENTS.iter().any(|(file, _)| *file == name),
        "unknown document"
    );
    let temporary = dir.join(format!("{name}.tmp"));
    std::fs::write(&temporary, content)?;
    std::fs::rename(temporary, dir.join(name)).context("saving task document")
}

pub fn previous_brief(state: &Path, id: i64) -> Result<Option<(String, String)>> {
    for dir in runs(state, id)? {
        if let (Ok(research), Ok(brief)) = (
            std::fs::read_to_string(dir.join("research.md")),
            std::fs::read_to_string(dir.join("brief.md")),
        ) {
            return Ok(Some((research, brief)));
        }
    }
    Ok(None)
}

#[derive(Serialize)]
pub struct Document {
    pub name: &'static str,
    pub title: &'static str,
    pub markdown: String,
}
#[derive(Serialize)]
pub struct Run {
    pub round: usize,
    pub id: String,
    pub documents: Vec<Document>,
}

pub fn documents(state: &Path, id: i64) -> Result<Vec<Run>> {
    let mut result = Vec::new();
    let paths = runs(state, id)?;
    let total = paths.len();
    for (index, dir) in paths.into_iter().take(10).enumerate() {
        let mut documents = Vec::new();
        for (name, title) in DOCUMENTS {
            if let Ok(markdown) = std::fs::read_to_string(dir.join(name)) {
                documents.push(Document {
                    name,
                    title,
                    markdown,
                });
            }
        }
        if !documents.is_empty() {
            result.push(Run {
                round: total - index,
                id: dir
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned(),
                documents,
            });
        }
    }
    Ok(result)
}

/// Read the conventional project checkpoint from the assigned worktree.
pub fn checkpoint(task: &crate::db::Task) -> Result<Option<String>> {
    let Some(worktree) = task.worktree.as_ref() else {
        return Ok(None);
    };
    let root = Path::new(worktree)
        .canonicalize()
        .context("locating task worktree")?;
    let path = root
        .join("docs")
        .join(format!("task-{}-checkpoint.md", task.id));
    if !path.exists() {
        return Ok(None);
    }
    let resolved = path.canonicalize()?;
    anyhow::ensure!(
        resolved.starts_with(&root),
        "checkpoint is outside the task worktree"
    );
    let text = std::fs::read_to_string(resolved)?;
    Ok(Some(text.chars().take(128_000).collect()))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn stores_only_named_documents_and_preserves_runs() {
        let root = std::env::temp_dir().join(format!("forge-artifact-test-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let run = new_run(&root, 1).unwrap();
        assert!(write(&run, "../other", "bad").is_err());
        write(&run, "research.md", "# Findings").unwrap();
        write(&run, "brief.md", "# Brief").unwrap();
        assert_eq!(previous_brief(&root, 1).unwrap().unwrap().1, "# Brief");
        assert_eq!(documents(&root, 1).unwrap()[0].documents.len(), 2);
        let second = new_run(&root, 1).unwrap();
        write(&second, "handover.md", "# Handover").unwrap();
        let rounds = documents(&root, 1).unwrap();
        assert_eq!(rounds[0].round, 2);
        assert_eq!(rounds[1].round, 1);
        std::fs::remove_dir_all(root).unwrap();
    }
}
