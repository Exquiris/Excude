use crate::db::{Db, Task};
use anyhow::{bail, Context, Result};
use std::{
    path::{Path, PathBuf},
    process::Stdio,
};
use tokio::process::Command;

async fn git(repo: &Path, args: &[&str]) -> Result<String> {
    let output = Command::new("git")
        .args(args)
        .current_dir(repo)
        .stdin(Stdio::null())
        .kill_on_drop(true)
        .output()
        .await?;
    if !output.status.success() {
        bail!(
            "git {}: {}",
            args.first().unwrap_or(&""),
            String::from_utf8_lossy(&output.stderr)
        );
    }
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_owned())
}
pub async fn validate_repo(repo: &Path) -> Result<()> {
    let root = git(repo, &["rev-parse", "--show-toplevel"]).await?;
    if Path::new(&root).canonicalize()? != repo.canonicalize()? {
        bail!("project.repo must be the root of its own Git repo");
    }
    git(repo, &["rev-parse", "--verify", "HEAD"]).await?;
    Ok(())
}
pub async fn prepare(db: &Db, root: &Path, repo: &Path, task: &Task) -> Result<PathBuf> {
    let paths = root.join("worktrees");
    std::fs::create_dir_all(&paths)?;
    let worktree = paths.join(format!("task-{}", task.id));
    let branch = format!("factory/task-{}", task.id);
    let path = worktree.to_str().context("non-UTF8 path")?;
    if worktree.exists() {
        if worktree.is_symlink() {
            bail!("refusing symlink worktree");
        }
        let top = git(&worktree, &["rev-parse", "--show-toplevel"]).await?;
        if Path::new(&top).canonicalize()? != worktree.canonicalize()? {
            bail!("worktree path is not a Git root");
        }
        let common = git(
            &worktree,
            &["rev-parse", "--path-format=absolute", "--git-common-dir"],
        )
        .await?;
        let expected = git(
            repo,
            &["rev-parse", "--path-format=absolute", "--git-common-dir"],
        )
        .await?;
        if Path::new(&common).canonicalize()? != Path::new(&expected).canonicalize()? {
            bail!("worktree belongs to another repo");
        }
        if git(&worktree, &["branch", "--show-current"]).await? != branch {
            bail!("unexpected worktree branch");
        }
    } else {
        git(repo, &["worktree", "add", "-b", &branch, path, "HEAD"]).await?;
    }
    db.workspace(task.id, path, &branch)?;
    Ok(worktree)
}
pub async fn verify_integrated(repo: &Path, task: &Task) -> Result<()> {
    let path = task.worktree.as_ref().context("no worktree recorded")?;
    let branch = task.branch.as_ref().context("no branch recorded")?;
    if !git(Path::new(path), &["status", "--porcelain"])
        .await?
        .is_empty()
    {
        bail!("worktree has uncommitted changes; review and commit before accepting");
    }
    git(repo, &["merge-base", "--is-ancestor", branch, "HEAD"])
        .await
        .context("merge the reviewed task branch into the project checkout before accepting")?;
    Ok(())
}

/// Read-only review evidence, including files not yet staged by the worker.
pub async fn review_diff(repo: &Path, task: &Task) -> Result<serde_json::Value> {
    let path = Path::new(task.worktree.as_ref().context("no worktree recorded")?);
    let branch = task.branch.as_ref().context("no branch recorded")?;
    let base = git(repo, &["merge-base", "HEAD", branch]).await?;
    let tracked = git(
        path,
        &[
            "diff",
            "--no-ext-diff",
            "--no-textconv",
            "--no-color",
            &base,
            "--",
        ],
    )
    .await?;
    let untracked = Command::new("git")
        .args(["ls-files", "--others", "--exclude-standard", "-z"])
        .current_dir(path)
        .output()
        .await?;
    if !untracked.status.success() {
        bail!("could not list untracked files");
    }
    let untracked = String::from_utf8(untracked.stdout).context("non-UTF8 file name in review")?;
    let mut patch = tracked;
    let mut truncated = false;
    for name in untracked.split('\0').filter(|name| !name.is_empty()) {
        if patch.len() >= 120_000 {
            truncated = true;
            break;
        }
        // Git represents symlinks as links in the patch without following them.
        let output = Command::new("git")
            .args([
                "diff",
                "--no-index",
                "--no-ext-diff",
                "--no-textconv",
                "--no-color",
                "--",
                "/dev/null",
                name,
            ])
            .current_dir(path)
            .output()
            .await?;
        if !matches!(output.status.code(), Some(0 | 1)) {
            bail!("could not read untracked file {name}");
        }
        patch.push('\n');
        patch.push_str(&String::from_utf8_lossy(&output.stdout));
    }
    if patch.len() > 120_000 {
        let mut end = 120_000;
        while !patch.is_char_boundary(end) {
            end -= 1;
        }
        patch.truncate(end);
        truncated = true;
    }
    let status = git(path, &["status", "--short"]).await?;
    Ok(serde_json::json!({"status":status,"patch":patch,"truncated":truncated,"base":base}))
}

/// Read a Markdown document from the assigned worktree for the dashboard.
/// Canonical paths prevent traversal and symlink escapes.
pub async fn read_document(
    task: &Task,
    requested: &str,
    from: Option<&str>,
) -> Result<serde_json::Value> {
    use tokio::io::AsyncReadExt;
    let root = Path::new(
        task.worktree
            .as_deref()
            .context("no task worktree recorded")?,
    )
    .canonicalize()
    .context("task worktree is unavailable")?;
    let base = if let Some(from) = from {
        let parent_file = root
            .join(from)
            .canonicalize()
            .context("source document is unavailable")?;
        anyhow::ensure!(
            parent_file.starts_with(&root),
            "source document is outside the worktree"
        );
        parent_file
            .parent()
            .context("source document has no parent")?
            .to_path_buf()
    } else {
        root.clone()
    };
    let path = base
        .join(requested)
        .canonicalize()
        .context("document not found")?;
    anyhow::ensure!(
        path.starts_with(&root),
        "document is outside the task worktree"
    );
    anyhow::ensure!(
        path.extension()
            .and_then(|s| s.to_str())
            .is_some_and(|s| s.eq_ignore_ascii_case("md")),
        "only Markdown documents can be opened"
    );
    let relative = path.strip_prefix(&root)?.to_string_lossy().into_owned();
    anyhow::ensure!(
        !Path::new(&relative)
            .components()
            .any(|part| part.as_os_str().to_string_lossy().starts_with('.')),
        "hidden files cannot be opened"
    );
    let file = tokio::fs::File::open(&path).await?;
    anyhow::ensure!(
        file.metadata().await?.is_file(),
        "document is not a regular file"
    );
    let mut bytes = Vec::new();
    file.take(256_001).read_to_end(&mut bytes).await?;
    anyhow::ensure!(bytes.len() <= 256_000, "document exceeds 256 KB");
    let markdown = String::from_utf8(bytes).context("document is not UTF-8")?;
    Ok(serde_json::json!({"path":relative,"markdown":markdown}))
}

/// Integrate only the task's registered worktree into the checked-out main.
/// The caller serializes approvals and runs verification before cleanup.
pub async fn integrate(repo: &Path, state: &Path, task: &Task, db: &Db) -> Result<()> {
    let branch = task.branch.as_deref().context("no task branch recorded")?;
    anyhow::ensure!(
        branch == format!("factory/task-{}", task.id),
        "unexpected task branch"
    );
    let path = Path::new(task.worktree.as_deref().context("no worktree recorded")?);
    let expected = state.join("worktrees").join(format!("task-{}", task.id));
    anyhow::ensure!(path == expected, "unexpected task worktree path");
    anyhow::ensure!(
        git(repo, &["branch", "--show-current"]).await? == "main",
        "project checkout must be on main"
    );
    anyhow::ensure!(
        git(repo, &["status", "--porcelain", "--untracked-files=no"])
            .await?
            .is_empty(),
        "main has tracked changes; preserve or commit them before approving"
    );
    anyhow::ensure!(
        !repo.join(".git/MERGE_HEAD").exists(),
        "main has a merge in progress"
    );
    if !path.exists() {
        git(repo, &["merge-base", "--is-ancestor", branch, "HEAD"])
            .await
            .context("worktree missing and branch is not integrated")?;
        return Ok(());
    }
    anyhow::ensure!(!path.is_symlink(), "refusing symlink worktree");
    anyhow::ensure!(
        path.canonicalize()? == expected.canonicalize()?,
        "unexpected worktree location"
    );
    anyhow::ensure!(
        git(path, &["branch", "--show-current"]).await? == branch,
        "worktree branch changed"
    );
    let common = git(
        path,
        &["rev-parse", "--path-format=absolute", "--git-common-dir"],
    )
    .await?;
    let repo_common = git(
        repo,
        &["rev-parse", "--path-format=absolute", "--git-common-dir"],
    )
    .await?;
    anyhow::ensure!(
        Path::new(&common).canonicalize()? == Path::new(&repo_common).canonicalize()?,
        "worktree belongs to another repository"
    );
    let untracked = Command::new("git")
        .args(["ls-files", "--others", "--exclude-standard", "-z"])
        .current_dir(path)
        .output()
        .await?;
    anyhow::ensure!(
        untracked.status.success(),
        "could not inspect untracked files"
    );
    for name in untracked
        .stdout
        .split(|b| *b == 0)
        .filter(|s| !s.is_empty())
    {
        let name = std::str::from_utf8(name).context("non-UTF8 filename requires manual review")?;
        let base = Path::new(name)
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_lowercase();
        anyhow::ensure!(
            !(base == ".env"
                || (base.starts_with(".env.") && base != ".env.example")
                || base.ends_with(".pem")
                || base.ends_with(".key")
                || base == "credentials.json"),
            "potential secret file {name}; inspect it manually before approving"
        );
    }
    if !git(path, &["status", "--porcelain"]).await?.is_empty() {
        db.event(Some(task.id), "Approval: staging task changes")?;
        git(path, &["add", "-A", "--", "."]).await?;
        if !git(path, &["diff", "--cached", "--name-only"])
            .await?
            .is_empty()
        {
            let message = format!(
                "Task {}: {}",
                task.id,
                task.title.replace(['\n', '\r'], " ")
            );
            git(path, &["commit", "-m", &message])
                .await
                .context("task commit failed")?;
        }
    }
    anyhow::ensure!(
        git(path, &["status", "--porcelain"]).await?.is_empty(),
        "task worktree still has changes after commit"
    );
    db.event(Some(task.id), "Approval: checking merge into main")?;
    if git(repo, &["merge-base", "--is-ancestor", branch, "HEAD"])
        .await
        .is_err()
    {
        git(repo, &["merge-tree", "--write-tree", "HEAD", branch])
            .await
            .context("merge preflight failed; task commit retained for manual resolution")?;
        git(repo, &["merge", "--no-ff", "--no-edit", branch])
            .await
            .context("merge failed; inspect main and the retained task worktree")?;
        db.event(Some(task.id), "Approval: merged task branch into main")?;
    }
    verify_integrated(repo, task).await
}

/// Called only after the merged checkout passes the configured gates.
pub async fn remove_integrated(repo: &Path, task: &Task) -> Result<()> {
    let path = Path::new(task.worktree.as_deref().context("no worktree recorded")?);
    if path.exists() {
        verify_integrated(repo, task).await?;
        git(
            repo,
            &[
                "worktree",
                "remove",
                path.to_str().context("non-UTF8 worktree path")?,
            ],
        )
        .await
        .context("could not remove task worktree; it has been retained")?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn integration_fixture(label: &str) -> (PathBuf, PathBuf, Task, Db) {
        let root =
            std::env::temp_dir().join(format!("forge-integration-{label}-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let repo = root.join("repo");
        let state = root.join("state");
        std::fs::create_dir_all(&repo).unwrap();
        std::fs::create_dir_all(state.join("worktrees")).unwrap();
        git(&repo, &["init", "-b", "main"]).await.unwrap();
        git(&repo, &["config", "user.name", "Test"]).await.unwrap();
        git(&repo, &["config", "user.email", "test@example.invalid"])
            .await
            .unwrap();
        std::fs::write(repo.join("file.txt"), "base\n").unwrap();
        git(&repo, &["add", "."]).await.unwrap();
        git(&repo, &["commit", "-m", "base"]).await.unwrap();
        let path = state.join("worktrees/task-1");
        git(
            &repo,
            &[
                "worktree",
                "add",
                "-b",
                "factory/task-1",
                path.to_str().unwrap(),
                "HEAD",
            ],
        )
        .await
        .unwrap();
        let db = Db::open(Path::new(":memory:")).unwrap();
        let id = db
            .add(crate::db::NewTask {
                title: "Test integration".into(),
                role: "qa".into(),
                objective: "Change file".into(),
                acceptance: "Merged".into(),
                priority: 1,
                dependencies: vec![],
            })
            .unwrap();
        let task = Task {
            worktree: Some(path.to_string_lossy().into_owned()),
            branch: Some("factory/task-1".into()),
            ..db.get(id).unwrap()
        };
        (root, state, task, db)
    }

    #[tokio::test]
    async fn document_viewer_resolves_relative_paths_and_rejects_escapes() {
        let (root, _, task, _) = integration_fixture("documents").await;
        let worktree = Path::new(task.worktree.as_ref().unwrap());
        std::fs::create_dir_all(worktree.join("docs/nested")).unwrap();
        std::fs::write(worktree.join("docs/nested/ASSETS.md"), "# Assets").unwrap();
        std::fs::write(worktree.join("docs/nested/other.md"), "# Other").unwrap();
        std::fs::write(root.join("outside.md"), "# Outside").unwrap();
        let doc = read_document(&task, "other.md", Some("docs/nested/ASSETS.md"))
            .await
            .unwrap();
        assert_eq!(doc["markdown"], "# Other");
        assert!(
            read_document(&task, root.join("outside.md").to_str().unwrap(), None)
                .await
                .is_err()
        );
        assert!(read_document(&task, "file.txt", None).await.is_err());
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(root.join("outside.md"), worktree.join("escape.md"))
                .unwrap();
            assert!(read_document(&task, "escape.md", None).await.is_err());
        }
        std::fs::remove_dir_all(root).unwrap();
    }
    #[tokio::test]
    async fn approval_commits_merges_and_removes_only_the_task_worktree() {
        let (root, state, task, db) = integration_fixture("success").await;
        let repo = root.join("repo");
        let worktree = Path::new(task.worktree.as_ref().unwrap());
        std::fs::write(worktree.join("file.txt"), "task change\n").unwrap();
        std::fs::write(worktree.join("new.txt"), "new file\n").unwrap();
        integrate(&repo, &state, &task, &db).await.unwrap();
        assert!(worktree.exists());
        assert_eq!(
            std::fs::read_to_string(repo.join("file.txt")).unwrap(),
            "task change\n"
        );
        remove_integrated(&repo, &task).await.unwrap();
        assert!(!worktree.exists());
        git(
            &repo,
            &["merge-base", "--is-ancestor", "factory/task-1", "main"],
        )
        .await
        .unwrap();
        // A repeated approval can finish after cleanup without re-committing.
        integrate(&repo, &state, &task, &db).await.unwrap();
        std::fs::remove_dir_all(root).unwrap();
    }

    #[tokio::test]
    async fn conflicting_merge_keeps_main_and_task_worktree() {
        let (root, state, task, db) = integration_fixture("conflict").await;
        let repo = root.join("repo");
        let worktree = Path::new(task.worktree.as_ref().unwrap());
        std::fs::write(worktree.join("file.txt"), "task change\n").unwrap();
        std::fs::write(repo.join("file.txt"), "main change\n").unwrap();
        git(&repo, &["add", "file.txt"]).await.unwrap();
        git(&repo, &["commit", "-m", "main change"]).await.unwrap();
        assert!(integrate(&repo, &state, &task, &db).await.is_err());
        assert!(worktree.exists());
        assert_eq!(
            std::fs::read_to_string(repo.join("file.txt")).unwrap(),
            "main change\n"
        );
        assert!(!repo.join(".git/MERGE_HEAD").exists());
        std::fs::remove_dir_all(root).unwrap();
    }
    #[tokio::test]
    async fn review_includes_tracked_and_untracked_changes() {
        let root = std::env::temp_dir().join(format!("forge-diff-test-{}", std::process::id()));
        std::fs::create_dir(&root).unwrap();
        git(&root, &["init"]).await.unwrap();
        std::fs::write(root.join("tracked.txt"), "before\n").unwrap();
        git(&root, &["add", "tracked.txt"]).await.unwrap();
        git(
            &root,
            &[
                "-c",
                "user.name=Test",
                "-c",
                "user.email=test@example.invalid",
                "commit",
                "-m",
                "base",
            ],
        )
        .await
        .unwrap();
        let branch = git(&root, &["branch", "--show-current"]).await.unwrap();
        std::fs::write(root.join("tracked.txt"), "after\n").unwrap();
        std::fs::write(root.join(" new file.txt"), "new content\n").unwrap();
        let task = Task {
            id: 1,
            title: "test".into(),
            role: "qa".into(),
            objective: "test".into(),
            acceptance: "test".into(),
            priority: 1,
            dependencies: vec![],
            status: "review".into(),
            attempts: 1,
            model: None,
            thread_id: None,
            worktree: Some(root.to_string_lossy().into_owned()),
            branch: Some(branch),
            summary: None,
        };
        let result = review_diff(&root, &task).await.unwrap();
        let patch = result["patch"].as_str().unwrap();
        assert!(patch.contains("+after"));
        assert!(patch.contains("+new content"));
        std::fs::remove_dir_all(root).unwrap();
    }
}
