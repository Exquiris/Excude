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
            "git {}: {}{}",
            args.first().unwrap_or(&""),
            String::from_utf8_lossy(&output.stdout),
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
pub async fn repo_head(repo: &Path) -> Result<String> {
    git(repo, &["rev-parse", "HEAD"]).await
}

pub async fn require_ancestor(worktree: &Path, base: &str) -> Result<()> {
    git(worktree, &["merge-base", "--is-ancestor", base, "HEAD"]).await?;
    Ok(())
}

/// Read-only recovery details for a handover. A saved branch revision is not
/// evidence that a worker is still running; process liveness is not tracked.
pub async fn recovery_snapshot(repo: &Path, task: &Task) -> serde_json::Value {
    let revision = match task.branch.as_deref() {
        Some(branch) => git(
            repo,
            &[
                "rev-parse",
                "--verify",
                &format!("refs/heads/{branch}^{{commit}}"),
            ],
        )
        .await
        .ok(),
        None => None,
    };
    let worktree = task.worktree.as_deref();
    let present = worktree.map(Path::new).is_some_and(Path::exists);
    let change_status = if present {
        match git(Path::new(worktree.unwrap()), &["status", "--short"]).await {
            Ok(status) if status.is_empty() => "clean".to_owned(),
            Ok(status) => status,
            Err(_) => "unavailable".to_owned(),
        }
    } else {
        "unavailable".to_owned()
    };
    serde_json::json!({
        "attempt": task.attempts,
        "branch": task.branch,
        "revision": revision,
        "worktree": task.worktree,
        "worktree_present": present,
        "change_status": change_status,
        "worker_liveness": "unknown; the factory does not track worker process liveness",
    })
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

/// Start a dependent objective task from its declared, reviewed dependency
/// branches. Changes remain inside the task worktree until objective approval.
pub async fn prepare_objective_task(
    db: &Db,
    root: &Path,
    repo: &Path,
    task: &Task,
) -> Result<PathBuf> {
    let worktree = prepare(db, root, repo, task).await?;
    for dependency_id in &task.dependencies {
        let dependency = db.get(*dependency_id)?;
        anyhow::ensure!(
            dependency.status == "completed",
            "objective dependency #{dependency_id} is not accepted"
        );
        let branch = dependency.branch.as_deref().with_context(|| {
            format!("objective dependency #{dependency_id} has no output branch")
        })?;
        if git(&worktree, &["merge-base", "--is-ancestor", branch, "HEAD"])
            .await
            .is_ok()
        {
            continue;
        }
        git(&worktree, &["merge", "--no-edit", "--no-ff", branch])
            .await
            .with_context(|| format!("merging accepted objective dependency #{dependency_id}"))?;
    }
    Ok(worktree)
}

/// Turn reviewed worktree content into a durable branch commit without
/// integrating it into the project checkout.
pub async fn preserve_reviewed_output(
    repo: &Path,
    state: &Path,
    task: &Task,
    db: &Db,
) -> Result<()> {
    prepare_integration(repo, state, task, db).await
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

/// Compare a task against the current project base, including committed
/// task changes and uncommitted work copied into the verification snapshot.
pub async fn verification_base(repo: &Path, source: &Path) -> Result<String> {
    let main = git(repo, &["rev-parse", "HEAD"]).await?;
    git(source, &["merge-base", "HEAD", &main]).await
}

/// Fingerprint the task's tracked and untracked source files for verification evidence.
/// Ignored build output is excluded, as in the review checkout.
pub async fn source_fingerprint(source: &Path, base: &str) -> Result<String> {
    let mut files = review_files(source).await?;
    files.sort();
    let source = source.canonicalize()?;
    let base = base.to_owned();
    tokio::task::spawn_blocking(move || -> Result<String> {
        use std::io::Write;
        let mut child = std::process::Command::new("git")
            .args(["hash-object", "--stdin"])
            .current_dir(&source)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()?;
        let mut input = child.stdin.take().context("missing hash input")?;
        writeln!(input, "base:{base}")?;
        for file in files {
            let path = source.join(&file);
            anyhow::ensure!(
                path.parent()
                    .context("missing source parent")?
                    .canonicalize()?
                    .starts_with(&source),
                "source path escapes worktree"
            );
            let meta = std::fs::symlink_metadata(&path)?;
            let name = file.to_str().context("non-UTF8 source path")?;
            write!(input, "{}:{name}:", name.len())?;
            if meta.file_type().is_symlink() {
                let link = std::fs::read_link(path)?;
                let link = link.to_str().context("non-UTF8 link")?;
                write!(input, "link:{}:{link}", link.len())?;
            } else {
                anyhow::ensure!(meta.is_file(), "unsupported source file");
                #[cfg(unix)]
                let executable = {
                    use std::os::unix::fs::PermissionsExt;
                    meta.permissions().mode() & 0o111
                };
                #[cfg(not(unix))]
                let executable = 0;
                write!(input, "file:{executable}:{}:", meta.len())?;
                std::io::copy(&mut std::fs::File::open(path)?, &mut input)?;
            }
        }
        drop(input);
        let output = child.wait_with_output()?;
        anyhow::ensure!(output.status.success(), "git hash-object failed");
        Ok(String::from_utf8(output.stdout)?.trim().to_owned())
    })
    .await?
}

/// An independent checkout for reviewer tests. The original worktree and Git
/// metadata are never passed to the write-enabled reviewer.
pub struct ReviewSandbox {
    root: PathBuf,
    source: PathBuf,
    files: Vec<PathBuf>,
}
impl ReviewSandbox {
    pub fn path(&self) -> PathBuf {
        self.root.join("checkout")
    }
    pub async fn create(source: &Path, base: &str) -> Result<Self> {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)?
            .as_nanos();
        let root =
            std::env::temp_dir().join(format!("excude-review-{}-{stamp}", std::process::id()));
        let mut builder = std::fs::DirBuilder::new();
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            builder.mode(0o700);
        }
        builder
            .create(&root)
            .context("creating isolated review directory")?;
        let mut sandbox = Self {
            root,
            source: source.canonicalize()?,
            files: Vec::new(),
        };
        let checkout = sandbox.path();
        let output = Command::new("git")
            .args(["clone", "--no-local", "--no-checkout", "--"])
            .arg(&sandbox.source)
            .arg(&checkout)
            .kill_on_drop(true)
            .output()
            .await?;
        if !output.status.success() {
            bail!(
                "creating review clone: {}",
                String::from_utf8_lossy(&output.stderr)
            );
        }
        git(&checkout, &["remote", "remove", "origin"]).await?;
        git(&checkout, &["reset", "--mixed", base]).await?;
        use std::io::Write;
        std::fs::OpenOptions::new()
            .append(true)
            .open(checkout.join(".git/info/exclude"))?
            .write_all(b"\n/.excude-review-tmp/\n")?;
        std::fs::create_dir(checkout.join(".excude-review-tmp"))?;
        sandbox.files = review_files(&sandbox.source).await?;
        let dependencies = review_dependencies(&sandbox.source).await?;
        let source = sandbox.source.clone();
        let files = sandbox.files.clone();
        tokio::task::spawn_blocking(move || {
            copy_review_files(&source, &checkout, &files)?;
            let mut total = 0;
            for dir in dependencies {
                copy_dependency_tree(&source, &checkout, &dir, &mut total)?;
            }
            Ok::<_, anyhow::Error>(())
        })
        .await??;
        Ok(sandbox)
    }
    /// Populate only the disposable clone's index for gates that inspect
    /// staged changes. Its HEAD is the comparison base supplied to create().
    pub async fn stage_for_gates(&self) -> Result<()> {
        git(&self.path(), &["add", "-A", "--", "."])
            .await
            .context("staging disposable verification snapshot")?;
        Ok(())
    }
    pub async fn verify(&self) -> Result<()> {
        let checkout = self.path();
        let source = self.source.clone();
        let files = self.files.clone();
        let copy_path = checkout.clone();
        // Check the copied files directly, independently of the clone's index.
        tokio::task::spawn_blocking(move || {
            for file in &files {
                let original = source.join(file);
                let copy = copy_path.join(file);
                anyhow::ensure!(
                    copy.parent()
                        .context("missing review parent")?
                        .canonicalize()?
                        .starts_with(copy_path.canonicalize()?),
                    "review path escapes checkout"
                );
                let a = std::fs::symlink_metadata(&original)?;
                let b = std::fs::symlink_metadata(&copy)
                    .with_context(|| format!("reviewer removed {}", file.display()))?;
                if a.file_type().is_symlink() && b.file_type().is_symlink() {
                    anyhow::ensure!(
                        std::fs::read_link(&original)? == std::fs::read_link(&copy)?,
                        "reviewer changed {}",
                        file.display()
                    );
                } else {
                    anyhow::ensure!(
                        a.is_file()
                            && b.is_file()
                            && std::fs::read(&original)? == std::fs::read(&copy)?,
                        "reviewer changed source file {}",
                        file.display()
                    );
                }
            }
            Ok::<_, anyhow::Error>(())
        })
        .await??;
        for file in review_files(&checkout).await? {
            anyhow::ensure!(
                self.files.contains(&file),
                "reviewer added non-ignored file {}",
                file.display()
            );
        }
        Ok(())
    }
}
impl Drop for ReviewSandbox {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

async fn review_files(source: &Path) -> Result<Vec<PathBuf>> {
    let output = Command::new("git")
        .args([
            "ls-files",
            "-z",
            "--cached",
            "--others",
            "--exclude-standard",
        ])
        .current_dir(source)
        .kill_on_drop(true)
        .output()
        .await?;
    anyhow::ensure!(output.status.success(), "listing review files failed");
    let names = String::from_utf8(output.stdout).context("non-UTF8 review file name")?;
    let mut files = Vec::new();
    for name in names.split('\0').filter(|s| !s.is_empty()) {
        let path = PathBuf::from(name);
        anyhow::ensure!(
            path.components()
                .all(|c| matches!(c, std::path::Component::Normal(_))),
            "invalid review path"
        );
        if source.join(&path).symlink_metadata().is_ok() && !files.contains(&path) {
            files.push(path);
        }
    }
    Ok(files)
}

async fn review_dependencies(source: &Path) -> Result<Vec<PathBuf>> {
    let output = Command::new("git")
        .args([
            "ls-files",
            "--others",
            "--ignored",
            "--exclude-standard",
            "--directory",
            "-z",
        ])
        .current_dir(source)
        .kill_on_drop(true)
        .output()
        .await?;
    anyhow::ensure!(
        output.status.success(),
        "listing ignored dependencies failed"
    );
    let names = String::from_utf8(output.stdout).context("non-UTF8 dependency path")?;
    Ok(names
        .split('\0')
        .filter_map(|name| {
            let path = PathBuf::from(name);
            if path.file_name().is_some_and(|name| name == "node_modules")
                && path
                    .components()
                    .all(|c| matches!(c, std::path::Component::Normal(_)))
            {
                Some(path)
            } else {
                None
            }
        })
        .collect())
}

// Copy dependencies instead of linking them back to the original worktree.
fn copy_dependency_tree(
    source: &Path,
    checkout: &Path,
    relative: &Path,
    total: &mut u64,
) -> Result<()> {
    let from = source.join(relative);
    let to = checkout.join(relative);
    anyhow::ensure!(
        from.parent()
            .context("missing dependency parent")?
            .canonicalize()?
            .starts_with(source),
        "dependency path escapes source"
    );
    let meta = std::fs::symlink_metadata(&from)?;
    if meta.file_type().is_symlink() {
        let link = std::fs::read_link(&from)?;
        anyhow::ensure!(
            !link.is_absolute() && from.canonicalize()?.starts_with(source),
            "external dependency link"
        );
        #[cfg(unix)]
        std::os::unix::fs::symlink(link, to)?;
        #[cfg(not(unix))]
        anyhow::bail!("dependency symlinks unsupported on this platform");
    } else if meta.is_dir() {
        std::fs::create_dir_all(&to)?;
        anyhow::ensure!(
            to.canonicalize()?.starts_with(checkout.canonicalize()?),
            "dependency path escapes checkout"
        );
        for entry in std::fs::read_dir(from)? {
            copy_dependency_tree(source, checkout, &relative.join(entry?.file_name()), total)?;
        }
    } else {
        anyhow::ensure!(meta.is_file(), "unsupported dependency file");
        *total += meta.len();
        anyhow::ensure!(
            *total <= 1024 * 1024 * 1024,
            "review dependencies exceed 1 GiB"
        );
        std::fs::copy(from, to)?;
    }
    Ok(())
}

fn copy_review_files(source: &Path, checkout: &Path, files: &[PathBuf]) -> Result<()> {
    let mut total = 0u64;
    for file in files {
        let from = source.join(file);
        let to = checkout.join(file);
        let metadata = std::fs::symlink_metadata(&from)?;
        anyhow::ensure!(
            from.parent()
                .context("missing source parent")?
                .canonicalize()?
                .starts_with(source),
            "source path escapes checkout"
        );
        if let Some(parent) = to.parent() {
            std::fs::create_dir_all(parent)?;
            anyhow::ensure!(
                parent.canonicalize()?.starts_with(checkout.canonicalize()?),
                "review path escapes checkout"
            );
        }
        if metadata.file_type().is_symlink() {
            let link = std::fs::read_link(&from)?;
            anyhow::ensure!(
                !link.is_absolute() && from.canonicalize()?.starts_with(source),
                "external review symlink: {}",
                file.display()
            );
            #[cfg(unix)]
            std::os::unix::fs::symlink(link, &to)?;
            #[cfg(not(unix))]
            anyhow::bail!("symlinks in review snapshots are unsupported on this platform");
        } else {
            anyhow::ensure!(
                metadata.is_file(),
                "unsupported review file: {}",
                file.display()
            );
            total += metadata.len();
            anyhow::ensure!(
                metadata.len() <= 64 * 1024 * 1024 && total <= 512 * 1024 * 1024,
                "review snapshot exceeds size limit"
            );
            std::fs::copy(from, to)?;
        }
    }
    Ok(())
}

/// Completed tasks may no longer have a worktree. Read their registered branch
/// directly from Git without checking out files or following symlinks.
pub async fn read_task_document(
    repo: &Path,
    task: &Task,
    requested: &str,
    from: Option<&str>,
) -> Result<serde_json::Value> {
    let root = Path::new(
        task.worktree
            .as_deref()
            .context("no task worktree recorded")?,
    );
    if root.exists() {
        return read_document(task, requested, from).await;
    }
    let branch = task.branch.as_deref().context("no task branch recorded")?;
    anyhow::ensure!(
        branch == format!("factory/task-{}", task.id),
        "unexpected task branch"
    );
    let head = git(
        repo,
        &[
            "rev-parse",
            "--verify",
            &format!("refs/heads/{branch}^{{commit}}"),
        ],
    )
    .await?;
    let requested = Path::new(requested);
    let joined = if requested.is_absolute() {
        requested
            .strip_prefix(root)
            .context("document is outside the task worktree")?
            .to_path_buf()
    } else {
        let parent = from
            .and_then(|f| Path::new(f).parent())
            .unwrap_or(Path::new(""));
        parent.join(requested)
    };
    let mut relative = PathBuf::new();
    for component in joined.components() {
        match component {
            std::path::Component::Normal(name) => {
                anyhow::ensure!(
                    !name.to_string_lossy().starts_with('.'),
                    "hidden files cannot be opened"
                );
                relative.push(name);
            }
            std::path::Component::ParentDir => {
                anyhow::ensure!(relative.pop(), "document is outside the task worktree")
            }
            std::path::Component::CurDir => (),
            _ => bail!("document is outside the task worktree"),
        }
    }
    let extension = supported_extension(&relative)?;
    let relative = relative.to_str().context("non-UTF8 document path")?;
    let object = format!("{head}:{relative}");
    let size: usize = git(repo, &["cat-file", "-s", &object]).await?.parse()?;
    anyhow::ensure!(size <= 256_000, "document exceeds 256 KB");
    let output = Command::new("git")
        .args(["cat-file", "blob", &object])
        .current_dir(repo)
        .kill_on_drop(true)
        .output()
        .await?;
    anyhow::ensure!(output.status.success(), "document is not a Git blob");
    let content = String::from_utf8(output.stdout).context("document is not UTF-8")?;
    let base = git(repo, &["rev-parse", "--verify", &format!("{head}^1")])
        .await
        .ok();
    let mut patch = String::new();
    let mut truncated = false;
    if let Some(base) = &base {
        patch = git(
            repo,
            &[
                "--literal-pathspecs",
                "diff",
                "--no-ext-diff",
                "--no-textconv",
                "--no-color",
                base,
                &head,
                "--",
                relative,
            ],
        )
        .await?;
        if patch.len() > 120_000 {
            let mut end = 120_000;
            while !patch.is_char_boundary(end) {
                end -= 1;
            }
            patch.truncate(end);
            truncated = true;
        }
    }
    Ok(
        serde_json::json!({"path":relative,"kind":if extension == "md" {"markdown"} else {"source"},
        "content":content,"patch":patch,"diff_available":base.is_some(),"truncated":truncated}),
    )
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

fn supported_extension(path: &Path) -> Result<String> {
    let name = path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    anyhow::ensure!(
        ![
            "credentials",
            "secrets",
            "secret",
            "auth",
            "token",
            "private"
        ]
        .iter()
        .any(|word| name.split(['.', '-', '_']).any(|part| part == *word)),
        "potentially sensitive files cannot be opened"
    );
    let extension = path
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    anyhow::ensure!(
        matches!(
            extension.as_str(),
            "md" | "rs"
                | "py"
                | "js"
                | "cjs"
                | "mjs"
                | "ts"
                | "tsx"
                | "jsx"
                | "c"
                | "h"
                | "cpp"
                | "hpp"
                | "go"
                | "java"
                | "swift"
                | "sh"
                | "toml"
                | "json"
                | "yaml"
                | "yml"
                | "css"
                | "html"
        ),
        "unsupported document type"
    );
    Ok(extension)
}

/// Read a supported text document from the assigned worktree for the dashboard.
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
    let extension = supported_extension(&path)?;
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
    let content = String::from_utf8(bytes).context("document is not UTF-8")?;
    // Compare the current worktree, including committed task changes, to its
    // merge base with main. Never interpret the requested path as a pathspec.
    let base = git(&root, &["merge-base", "HEAD", "main"]).await.ok();
    let mut patch = String::new();
    let mut truncated = false;
    if let Some(ref base) = base {
        let output = Command::new("git")
            .arg("--literal-pathspecs")
            .args([
                "diff",
                "--no-ext-diff",
                "--no-textconv",
                "--no-color",
                base,
                "--",
                &relative,
            ])
            .current_dir(&root)
            .kill_on_drop(true)
            .output()
            .await?;
        anyhow::ensure!(
            output.status.success(),
            "could not inspect document changes"
        );
        patch = String::from_utf8_lossy(&output.stdout).into_owned();
        if patch.is_empty() {
            let tracked = Command::new("git")
                .args([
                    "--literal-pathspecs",
                    "ls-files",
                    "--error-unmatch",
                    "--",
                    &relative,
                ])
                .current_dir(&root)
                .output()
                .await?;
            if !tracked.status.success() {
                let output = Command::new("git")
                    .args([
                        "diff",
                        "--no-index",
                        "--no-ext-diff",
                        "--no-textconv",
                        "--no-color",
                        "--",
                        "/dev/null",
                        &relative,
                    ])
                    .current_dir(&root)
                    .kill_on_drop(true)
                    .output()
                    .await?;
                anyhow::ensure!(
                    matches!(output.status.code(), Some(0 | 1)),
                    "could not inspect new document"
                );
                patch = String::from_utf8_lossy(&output.stdout).into_owned();
            }
        }
        if patch.len() > 120_000 {
            let mut end = 120_000;
            while !patch.is_char_boundary(end) {
                end -= 1;
            }
            patch.truncate(end);
            truncated = true;
        }
    }
    Ok(
        serde_json::json!({"path":relative,"kind":if extension == "md" {"markdown"} else {"source"},
        "content":content,"patch":patch,"diff_available":base.is_some(),"truncated":truncated}),
    )
}

/// Integrate only the task's registered worktree into the checked-out main.
/// The caller serializes approvals and runs verification before cleanup.
async fn prepare_integration(repo: &Path, state: &Path, task: &Task, db: &Db) -> Result<()> {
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
    if merge_in_progress(path).await? {
        let files = unmerged_files(path).await?;
        check_conflict_markers(path, &files)?;
        db.event(
            Some(task.id),
            "Approval: finalizing task conflict resolution",
        )?;
    }
    if merge_in_progress(path).await? || !git(path, &["status", "--porcelain"]).await?.is_empty() {
        db.event(Some(task.id), "Approval: staging task changes")?;
        git(path, &["add", "-A", "--", "."]).await?;
        if merge_in_progress(path).await? {
            git(path, &["diff", "--cached", "--check"])
                .await
                .context("unresolved conflict markers or whitespace errors in task merge")?;
        }
        if merge_in_progress(path).await?
            || !git(path, &["diff", "--cached", "--name-only"])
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
    Ok(())
}

#[derive(Debug)]
pub struct MergeConflict(pub String);
impl std::fmt::Display for MergeConflict {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "Merge conflicts in task files; main unchanged: {}",
            self.0
        )
    }
}
impl std::error::Error for MergeConflict {}

async fn merge_in_progress(path: &Path) -> Result<bool> {
    let output = Command::new("git")
        .args(["rev-parse", "--verify", "-q", "MERGE_HEAD"])
        .current_dir(path)
        .output()
        .await?;
    Ok(output.status.success())
}

async fn unmerged_files(path: &Path) -> Result<Vec<String>> {
    let output = Command::new("git")
        .args(["diff", "--name-only", "--diff-filter=U", "-z"])
        .current_dir(path)
        .output()
        .await?;
    anyhow::ensure!(output.status.success(), "cannot inspect merge conflicts");
    let names = String::from_utf8(output.stdout)
        .context("non-UTF8 conflict path requires manual review")?;
    Ok(names
        .split('\0')
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .collect())
}

/// Prepare only the registered task worktree. The worker edits the conflicted
/// files and the factory completes the merge during the next approval.
pub async fn prepare_conflict_resolution(
    repo: &Path,
    state: &Path,
    task: &Task,
    db: &Db,
) -> Result<String> {
    let path = prepare(db, state, repo, task).await?;
    if !merge_in_progress(&path).await? {
        prepare_integration(repo, state, task, db).await?;
        let main = repo_head(repo).await?;
        let result = git(&path, &["merge", "--no-commit", "--no-ff", &main]).await;
        if let Err(error) = result {
            if !merge_in_progress(&path).await? {
                return Err(error).context("could not prepare task conflict resolution");
            }
        }
    }
    let path = path.as_path();
    let files = unmerged_files(path).await?;
    anyhow::ensure!(
        merge_in_progress(path).await?,
        "task already contains current main; retry staged verification"
    );
    db.event(
        Some(task.id),
        "Prepared current main in task worktree for agent conflict resolution",
    )?;
    Ok(format!("The factory merged current main into this task worktree. Resolve the merge conflicts, preserving both tasks' intended changes. Conflicted files: {}. Edit conflict markers out of the files, run relevant tests, and leave the merge for the factory to commit. Do not run git merge, commit, or modify main.", if files.is_empty() { "none; inspect the merged changes".into() } else { files.join(", ") }))
}

fn check_conflict_markers(path: &Path, files: &[String]) -> Result<()> {
    for name in files {
        let file = path.join(name);
        if !file.exists() {
            continue;
        } // Deletion can resolve a conflict.
        let meta = std::fs::symlink_metadata(&file)?;
        if !meta.is_file() || meta.file_type().is_symlink() {
            continue;
        }
        let bytes = std::fs::read(&file)?;
        anyhow::ensure!(
            !bytes
                .split(|b| *b == b'\n')
                .any(|line| line.starts_with(b"<<<<<<< ")
                    || line.starts_with(b">>>>>>> ")
                    || line == b"======="),
            "unresolved conflict markers in {name}; request conflict resolution"
        );
    }
    Ok(())
}

/// Verify a prospective merge in a disposable checkout before modifying main.
pub struct StagedIntegration {
    sandbox: ReviewSandbox,
    main_head: String,
    task_head: String,
    staged_tree: String,
    fingerprint: String,
}
impl StagedIntegration {
    pub fn path(&self) -> PathBuf {
        self.sandbox.path()
    }
    pub async fn create(repo: &Path, state: &Path, task: &Task, db: &Db) -> Result<Self> {
        prepare_integration(repo, state, task, db).await?;
        let main_head = repo_head(repo).await?;
        let branch = task.branch.as_deref().context("missing task branch")?;
        let task_head = git(repo, &["rev-parse", branch]).await?;
        let sandbox = ReviewSandbox::create(repo, &main_head).await?;
        let checkout = sandbox.path();
        if git(
            &checkout,
            &["merge-base", "--is-ancestor", &task_head, "HEAD"],
        )
        .await
        .is_err()
        {
            if let Err(error) =
                git(&checkout, &["merge", "--no-commit", "--no-ff", &task_head]).await
            {
                let files = unmerged_files(&checkout).await?;
                if !files.is_empty() {
                    return Err(MergeConflict(files.join(", ")).into());
                }
                return Err(error).context("staged merge failed; main unchanged");
            }
        }
        let staged_tree = git(&checkout, &["write-tree"]).await?;
        let fingerprint = source_fingerprint(&checkout, &main_head).await?;
        Ok(Self {
            sandbox,
            main_head,
            task_head,
            staged_tree,
            fingerprint,
        })
    }
    pub fn identity(&self) -> Result<String> {
        Ok(crate::manifest::digest(&serde_json::to_vec(&(
            &self.main_head,
            &self.task_head,
            &self.staged_tree,
            &self.fingerprint,
        ))?))
    }
    pub async fn validate(&self, repo: &Path, task: &Task) -> Result<()> {
        ensure_unchanged(
            repo_head(repo).await? == self.main_head,
            "main changed during verification",
        )?;
        let branch = task.branch.as_deref().context("missing task branch")?;
        ensure_unchanged(
            git(repo, &["rev-parse", branch]).await? == self.task_head,
            "task branch changed during verification",
        )?;
        ensure_unchanged(
            source_fingerprint(&self.path(), &self.main_head).await? == self.fingerprint,
            "staged source changed during verification",
        )?;
        Ok(())
    }
    pub async fn apply(self, repo: &Path, state: &Path, task: &Task, db: &Db) -> Result<()> {
        self.validate(repo, task).await?;
        integrate(repo, state, task, db).await?;
        let actual = git(repo, &["rev-parse", "HEAD^{tree}"]).await?;
        ensure_unchanged(
            actual == self.staged_tree,
            "integrated tree differs from verified tree; inspect main",
        )?;
        Ok(())
    }
}
fn ensure_unchanged(condition: bool, message: &str) -> Result<()> {
    if !condition {
        bail!("{message}");
    }
    Ok(())
}

pub async fn integrate(repo: &Path, state: &Path, task: &Task, db: &Db) -> Result<()> {
    prepare_integration(repo, state, task, db).await?;
    if !Path::new(task.worktree.as_deref().context("missing worktree")?).exists() {
        return Ok(());
    }
    let branch = task.branch.as_deref().context("no task branch recorded")?;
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
    async fn integrated_gate_outputs_do_not_modify_main() {
        let (root, _, task, _) = integration_fixture("integrated-gate-output").await;
        let repo = root.join("repo");
        let head = repo_head(&repo).await.unwrap();
        let sandbox = ReviewSandbox::create(&repo, &head).await.unwrap();
        let evidence = sandbox.path().join(".excude-review-tmp/browser-evidence");
        std::fs::create_dir_all(&evidence).unwrap();
        std::fs::write(evidence.join("context-loss-fallback.png"), "generated").unwrap();
        sandbox.verify().await.unwrap();
        assert!(git(&repo, &["status", "--porcelain"])
            .await
            .unwrap()
            .is_empty());
        assert!(!repo.join(".excude-review-tmp").exists());
        drop(sandbox);
        std::fs::remove_dir_all(root).unwrap();
        let _ = task;
    }

    #[tokio::test]
    async fn dependent_objective_worktree_contains_reviewed_dependency_without_changing_main() {
        let (root, state, first, db) = integration_fixture("objective-dependency").await;
        let repo = root.join("repo");
        let first_worktree = Path::new(first.worktree.as_deref().unwrap());
        std::fs::write(first_worktree.join("file.txt"), "accepted dependency\n").unwrap();
        git(first_worktree, &["add", "file.txt"]).await.unwrap();
        git(first_worktree, &["commit", "-m", "accepted dependency"])
            .await
            .unwrap();
        db.workspace(
            first.id,
            first.worktree.as_deref().unwrap(),
            first.branch.as_deref().unwrap(),
        )
        .unwrap();
        db.action(first.id, &["queued"], "completed").unwrap();
        let second_id = db
            .add(crate::db::NewTask {
                title: "Dependent task".into(),
                role: "qa".into(),
                objective: "Use accepted work".into(),
                acceptance: "Dependency is present".into(),
                priority: 1,
                dependencies: vec![first.id],
            })
            .unwrap();
        let second = db.get(second_id).unwrap();
        let second_worktree = prepare_objective_task(&db, &state, &repo, &second)
            .await
            .unwrap();
        assert_eq!(
            std::fs::read_to_string(second_worktree.join("file.txt")).unwrap(),
            "accepted dependency\n"
        );
        assert_eq!(
            std::fs::read_to_string(repo.join("file.txt")).unwrap(),
            "base\n"
        );
        assert_eq!(
            repo_head(&repo).await.unwrap(),
            git(&repo, &["rev-parse", "main"]).await.unwrap()
        );
        db.workspace(
            second_id,
            second_worktree.to_str().unwrap(),
            "factory/task-2",
        )
        .unwrap();
        std::fs::write(second_worktree.join("verify.txt"), "dependent output\n").unwrap();
        git(&second_worktree, &["add", "verify.txt"]).await.unwrap();
        git(&second_worktree, &["commit", "-m", "dependent output"])
            .await
            .unwrap();
        db.action(second_id, &["queued"], "completed").unwrap();
        let final_task = db.get(second_id).unwrap();
        let staged = StagedIntegration::create(&repo, &state, &final_task, &db)
            .await
            .unwrap();
        assert_eq!(
            std::fs::read_to_string(staged.path().join("file.txt")).unwrap(),
            "accepted dependency\n"
        );
        assert_eq!(
            std::fs::read_to_string(staged.path().join("verify.txt")).unwrap(),
            "dependent output\n"
        );
        staged.apply(&repo, &state, &final_task, &db).await.unwrap();
        assert_eq!(
            std::fs::read_to_string(repo.join("file.txt")).unwrap(),
            "accepted dependency\n"
        );
        remove_integrated(&repo, &first).await.unwrap();
        remove_integrated(&repo, &final_task).await.unwrap();
        std::fs::remove_dir_all(root).unwrap();
    }

    #[tokio::test]
    async fn fingerprint_tracks_source_changes_and_ignores_build_output() {
        let (root, _, task, _) = integration_fixture("fingerprint").await;
        let source = Path::new(task.worktree.as_ref().unwrap());
        let base = git(source, &["rev-parse", "HEAD"]).await.unwrap();
        let original = source_fingerprint(source, &base).await.unwrap();
        std::fs::write(source.join("file.txt"), "changed\n").unwrap();
        let changed = source_fingerprint(source, &base).await.unwrap();
        assert_ne!(original, changed);
        std::fs::write(source.join("new.txt"), "new\n").unwrap();
        let untracked = source_fingerprint(source, &base).await.unwrap();
        assert_ne!(changed, untracked);
        std::fs::write(source.join(".gitignore"), "build/\n").unwrap();
        let ignored = source_fingerprint(source, &base).await.unwrap();
        std::fs::create_dir(source.join("build")).unwrap();
        std::fs::write(source.join("build/output"), "generated").unwrap();
        assert_eq!(ignored, source_fingerprint(source, &base).await.unwrap());
        std::fs::remove_file(source.join("file.txt")).unwrap();
        assert_ne!(ignored, source_fingerprint(source, &base).await.unwrap());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[tokio::test]
    async fn review_checkout_allows_test_output_but_rejects_source_changes() {
        let (root, _, task, _) = integration_fixture("review-sandbox").await;
        let source = Path::new(task.worktree.as_ref().unwrap());
        std::fs::write(source.join("file.txt"), "task change\n").unwrap();
        std::fs::write(source.join("new.txt"), "untracked\n").unwrap();
        std::fs::write(source.join(".gitignore"), "node_modules/\n").unwrap();
        std::fs::create_dir_all(source.join("node_modules/example")).unwrap();
        std::fs::write(source.join("node_modules/example/index.js"), "dependency").unwrap();
        let base = git(source, &["rev-parse", "HEAD"]).await.unwrap();
        let sandbox = ReviewSandbox::create(source, &base).await.unwrap();
        let checkout = sandbox.path();
        assert_eq!(
            std::fs::read_to_string(checkout.join("file.txt")).unwrap(),
            "task change\n"
        );
        assert_eq!(
            std::fs::read_to_string(checkout.join("new.txt")).unwrap(),
            "untracked\n"
        );
        assert_eq!(
            std::fs::read_to_string(checkout.join("node_modules/example/index.js")).unwrap(),
            "dependency"
        );
        std::fs::write(checkout.join(".excude-review-tmp/result"), "test output").unwrap();
        sandbox.verify().await.unwrap();
        std::fs::write(checkout.join("file.txt"), "review edit\n").unwrap();
        assert!(sandbox.verify().await.is_err());
        assert_eq!(
            std::fs::read_to_string(source.join("file.txt")).unwrap(),
            "task change\n"
        );
        drop(sandbox);
        assert!(!checkout.exists());
        std::fs::remove_dir_all(root).unwrap();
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
        assert_eq!(doc["content"], "# Other");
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
        let staged = StagedIntegration::create(&repo, &state, &task, &db)
            .await
            .unwrap();
        staged.apply(&repo, &state, &task, &db).await.unwrap();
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
    async fn failed_staged_verification_leaves_main_unchanged() {
        let (root, state, task, db) = integration_fixture("staged-failure").await;
        let repo = root.join("repo");
        let head = repo_head(&repo).await.unwrap();
        std::fs::write(
            Path::new(task.worktree.as_ref().unwrap()).join("file.txt"),
            "task change\n",
        )
        .unwrap();
        let staged = StagedIntegration::create(&repo, &state, &task, &db)
            .await
            .unwrap();
        assert_eq!(repo_head(&repo).await.unwrap(), head);
        let factory = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let (cfg, mut profile, _) =
            crate::config::load(&factory, Path::new("config/factory.toml")).unwrap();
        profile.gates = vec![crate::config::Gate {
            name: "synthetic failure".into(),
            roles: vec![],
            program: "/usr/bin/false".into(),
            args: vec![],
            when_exists: None,
        }];
        assert!(
            crate::provider::run_gates(&cfg, &profile, &db, &task, &staged.path())
                .await
                .is_err()
        );
        profile.mock_only = true;
        assert!(
            crate::provider::run_gates(&cfg, &profile, &db, &task, &staged.path())
                .await
                .is_err()
        );
        assert_eq!(repo_head(&repo).await.unwrap(), head);
        std::fs::write(
            staged.path().join("file.txt"),
            "verification changed source\n",
        )
        .unwrap();
        assert!(staged.apply(&repo, &state, &task, &db).await.is_err());
        assert_eq!(repo_head(&repo).await.unwrap(), head);
        assert_eq!(
            std::fs::read_to_string(repo.join("file.txt")).unwrap(),
            "base\n"
        );
        std::fs::remove_dir_all(root).unwrap();
    }
    #[tokio::test]
    async fn source_viewer_reads_worktree_and_completed_branch_safely() {
        let (root, state, task, db) = integration_fixture("source-viewer").await;
        let repo = root.join("repo");
        let worktree = Path::new(task.worktree.as_ref().unwrap());
        std::fs::write(worktree.join("module.rs"), "fn example() {}\n").unwrap();
        let live = read_task_document(&repo, &task, "module.rs", None)
            .await
            .unwrap();
        assert_eq!(live["kind"], "source");
        assert!(live["patch"].as_str().unwrap().contains("+fn example()"));
        assert!(read_task_document(&repo, &task, "../outside.rs", None)
            .await
            .is_err());
        let staged = StagedIntegration::create(&repo, &state, &task, &db)
            .await
            .unwrap();
        staged.apply(&repo, &state, &task, &db).await.unwrap();
        remove_integrated(&repo, &task).await.unwrap();
        let absolute = worktree.join("module.rs");
        let saved = read_task_document(&repo, &task, absolute.to_str().unwrap(), None)
            .await
            .unwrap();
        assert_eq!(saved["content"], "fn example() {}\n");
        assert!(saved["patch"].as_str().unwrap().contains("+fn example()"));
        assert!(read_task_document(&repo, &task, "../../outside.rs", None)
            .await
            .is_err());
        assert!(read_task_document(&repo, &task, "/etc/passwd", None)
            .await
            .is_err());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[tokio::test]
    async fn parallel_task_conflict_can_be_resolved_and_verified() {
        let (root, state, task, db) = integration_fixture("conflict-resolution").await;
        let repo = root.join("repo");
        let worktree = Path::new(task.worktree.as_ref().unwrap());
        // Both tasks started from the same base. The first lands before the second.
        std::fs::write(worktree.join("file.txt"), "second task\n").unwrap();
        std::fs::write(repo.join("file.txt"), "first task\n").unwrap();
        git(&repo, &["add", "file.txt"]).await.unwrap();
        git(&repo, &["commit", "-m", "first task"]).await.unwrap();
        let first_head = repo_head(&repo).await.unwrap();
        let error = StagedIntegration::create(&repo, &state, &task, &db)
            .await
            .err()
            .unwrap();
        assert!(error.downcast_ref::<MergeConflict>().is_some());
        assert_eq!(repo_head(&repo).await.unwrap(), first_head);
        let instructions = prepare_conflict_resolution(&repo, &state, &task, &db)
            .await
            .unwrap();
        assert!(instructions.contains("file.txt"));
        assert!(merge_in_progress(worktree).await.unwrap());
        assert!(StagedIntegration::create(&repo, &state, &task, &db)
            .await
            .is_err());
        assert_eq!(repo_head(&repo).await.unwrap(), first_head);
        // Simulate the agent preserving both changes in the task worktree.
        std::fs::write(worktree.join("file.txt"), "first task\nsecond task\n").unwrap();
        let staged = StagedIntegration::create(&repo, &state, &task, &db)
            .await
            .unwrap();
        assert_eq!(repo_head(&repo).await.unwrap(), first_head);
        staged.apply(&repo, &state, &task, &db).await.unwrap();
        assert_eq!(
            std::fs::read_to_string(repo.join("file.txt")).unwrap(),
            "first task\nsecond task\n"
        );
        remove_integrated(&repo, &task).await.unwrap();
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
    async fn gate_snapshot_stages_untracked_files_without_touching_source_index() {
        let (root, _state, task, _db) = integration_fixture("gate-index").await;
        let source = Path::new(task.worktree.as_ref().unwrap());
        let base = git(source, &["rev-parse", "HEAD"]).await.unwrap();
        std::fs::write(source.join("new.md"), "# New document\n").unwrap();
        let snapshot = ReviewSandbox::create(source, &base).await.unwrap();
        snapshot.stage_for_gates().await.unwrap();
        assert_eq!(
            git(&snapshot.path(), &["diff", "--cached", "--name-only"])
                .await
                .unwrap(),
            "new.md"
        );
        assert!(git(source, &["diff", "--cached", "--name-only"])
            .await
            .unwrap()
            .is_empty());
        snapshot.verify().await.unwrap();
        drop(snapshot);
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
        let recovery = recovery_snapshot(&root, &task).await;
        assert_eq!(recovery["revision"].as_str().unwrap().len(), 40);
        assert_eq!(recovery["worktree_present"], true);
        assert_eq!(
            recovery["worker_liveness"],
            "unknown; the factory does not track worker process liveness"
        );
        assert!(recovery["change_status"]
            .as_str()
            .unwrap()
            .contains("tracked.txt"));
        std::fs::remove_dir_all(root).unwrap();
    }
}
