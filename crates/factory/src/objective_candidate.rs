//! Stage an operator-approved returned change set in a private Git repository.
//! Staging proves scope and committed bytes. It does not grant worker authority.
use crate::{
    boundary::{self, ArtifactChange, EntryKind, Snapshot},
    git_snapshot::{self, CommittedHead},
    manifest::digest,
    objective_plan::CheckedPlan,
};
use anyhow::{bail, ensure, Context, Result};
use serde::Deserialize;
use serde_json::{json, Value};
use std::{fs, io::Read, os::unix::fs::DirBuilderExt, path::Path, process::Stdio};
use tokio::{
    io::AsyncWriteExt,
    process::Command,
    time::{timeout, Duration},
};

// Bounds JSON expansion separately from the decoded limits in the artifact validator.
const MAX_RETURN_JSON: u64 = 40 * 1024 * 1024;

const OPERATOR_APPROVAL: &str = include_str!("../../../scripts/approve_candidate.swift");

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ReturnedCandidate {
    version: u32,
    draft_digest: String,
    base_revision: String,
    base_snapshot: String,
    changes: Vec<ReturnedFile>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ReturnedFile {
    path: String,
    previous_sha256: Option<String>,
    content: String,
    sha256: String,
}

fn prepare(checked: &CheckedPlan, payload: ReturnedCandidate) -> Result<Snapshot> {
    let base = checked
        .snapshot
        .as_ref()
        .context("objective source snapshot unavailable")?;
    ensure!(
        payload.version == 1
            && checked.report["draft_digest"] == payload.draft_digest
            && payload.base_revision == checked.head.revision
            && payload.base_snapshot == base.digest(),
        "returned candidate does not match the current plan and committed base"
    );
    let changes = payload
        .changes
        .into_iter()
        .map(|file| ArtifactChange {
            path: file.path,
            previous_sha256: file.previous_sha256,
            bytes: file.content.into_bytes(),
            sha256: file.sha256,
        })
        .collect();
    let result = boundary::apply_scoped_changes(base, &checked.write_paths, changes)?;
    // A newly returned file is tracked once materialized into a Git tree.
    Snapshot::from_entries(
        result
            .files()
            .map(|(path, kind, bytes)| {
                let materialized = if kind == EntryKind::Generated {
                    EntryKind::Tracked
                } else {
                    kind
                };
                (path.into(), materialized, bytes.to_vec())
            })
            .collect(),
    )
}

pub async fn stage(checked: &CheckedPlan, artifact_path: &Path, output: &Path) -> Result<Value> {
    let mut data = Vec::new();
    fs::File::open(artifact_path)
        .context("opening returned candidate")?
        .take(MAX_RETURN_JSON + 1)
        .read_to_end(&mut data)?;
    ensure!(
        data.len() as u64 <= MAX_RETURN_JSON,
        "returned candidate exceeds JSON size limit"
    );
    let candidate = prepare(
        checked,
        serde_json::from_slice(&data).context("invalid returned candidate")?,
    )?;
    let base = checked
        .snapshot
        .as_ref()
        .context("objective source snapshot unavailable")?;
    ensure!(
        candidate.digest() != base.digest(),
        "returned candidate contains no content changes"
    );

    let parent = output
        .parent()
        .filter(|path| !path.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let output = parent.canonicalize()?.join(
        output
            .file_name()
            .context("candidate directory name is missing")?,
    );
    ensure!(
        !output.starts_with(&checked.head.repository),
        "review directory must be outside the source repository"
    );

    let approval = digest(&serde_json::to_vec(&(
        "stage-untrusted-return-for-review-v1",
        &checked.report["draft_digest"],
        &checked.write_paths,
        candidate.digest(),
        &output,
    ))?);
    fs::DirBuilder::new()
        .mode(0o700)
        .create(&output)
        .context("create a new private review directory")?;
    eprintln!("Review candidate directory {:?}", output);
    eprintln!("Source commit {}", checked.head.revision);
    eprintln!("Candidate content digest {}", candidate.digest());
    eprintln!("Authorized paths {:?}", checked.write_paths);
    eprintln!("Approval digest {approval}");
    let result = async {
        approve(&output, &approval).await?;
        timeout(
            Duration::from_secs(120),
            materialize(checked, &candidate, &output, &approval),
        )
        .await
        .context("creating the private review branch timed out")?
    }
    .await;
    if result.is_err() {
        let _ = fs::remove_dir_all(&output);
    }
    result
}

async fn approve(directory: &Path, digest: &str) -> Result<()> {
    ensure!(
        cfg!(target_os = "macos"),
        "native candidate approval requires macOS"
    );
    let cache = directory.join("swift-module-cache");
    let reason = format!("Stage the exact Excude candidate for review. Approval digest {digest}");
    let status = timeout(
        Duration::from_secs(120),
        Command::new("/usr/bin/swift")
            .arg("-module-cache-path")
            .arg(&cache)
            .args(["-e", OPERATOR_APPROVAL, "--", &reason])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .kill_on_drop(true)
            .status(),
    )
    .await
    .context("native candidate approval timed out")??;
    ensure!(status.success(), "macOS did not approve this candidate");
    if cache.exists() {
        fs::remove_dir_all(cache)?;
    }
    Ok(())
}

async fn materialize(
    checked: &CheckedPlan,
    candidate: &Snapshot,
    directory: &Path,
    approval: &str,
) -> Result<Value> {
    let repository = directory.join("review.git");
    fs::create_dir(&repository)?;
    let object_format = if checked.head.tree.len() == 64 {
        "sha256"
    } else {
        "sha1"
    };
    run_git(
        &repository,
        &[
            "init",
            "--bare",
            "--template=",
            "--initial-branch=review",
            &format!("--object-format={object_format}"),
        ],
        None,
    )
    .await?;
    let base = checked
        .snapshot
        .as_ref()
        .context("objective source snapshot unavailable")?;
    let tree = create_tree(&repository, base).await?;
    ensure!(
        tree == checked.head.tree,
        "materialized base tree differs from committed objective input"
    );
    let original = format!("Review base for source commit {}", checked.head.revision);
    let base_commit = run_git(&repository, &["commit-tree", &tree, "-m", &original], None).await?;
    let next_tree = create_tree(&repository, candidate).await?;
    let revision = run_git(
        &repository,
        &[
            "commit-tree",
            &next_tree,
            "-p",
            &base_commit,
            "-m",
            "Stage objective candidate for review",
        ],
        None,
    )
    .await?;
    let readback = CommittedHead {
        repository: repository.clone(),
        revision: revision.clone(),
        tree: next_tree,
    };
    ensure!(
        readback.snapshot().await?.digest() == candidate.digest(),
        "private candidate tree differs from approved returned bytes"
    );
    run_git(&repository, &["update-ref", "--stdin"], Some(
        format!("start\ncreate refs/heads/base {base_commit}\ncreate refs/heads/review {revision}\nprepare\ncommit\n").as_bytes()
    )).await?;

    let report = json!({
        "repository":repository, "branch":"review", "base_branch":"base",
        "source_revision":checked.head.revision, "candidate_revision":revision,
        "candidate_snapshot":candidate.digest(), "operator_approval_digest":approval,
        "content_verified":true, "project_tests_run":false, "live_execution_authorized":false
    });
    fs::write(
        directory.join("candidate.json"),
        serde_json::to_vec_pretty(&report)?,
    )?;
    Ok(report)
}

async fn create_tree(repository: &Path, snapshot: &Snapshot) -> Result<String> {
    run_git(repository, &["read-tree", "--empty"], None).await?;
    let mut records = Vec::new();
    for (path, kind, bytes) in snapshot.files() {
        let mode = match kind {
            EntryKind::Tracked => "100644",
            EntryKind::TrackedExecutable => "100755",
            _ => bail!("review tree must contain tracked regular files"),
        };
        let blob = run_git(repository, &["hash-object", "-w", "--stdin"], Some(bytes)).await?;
        records.extend_from_slice(format!("{mode} {blob}\t{path}\0").as_bytes());
    }
    run_git(
        repository,
        &["update-index", "-z", "--index-info"],
        Some(&records),
    )
    .await?;
    run_git(repository, &["write-tree"], None).await
}

async fn run_git(repository: &Path, args: &[&str], input: Option<&[u8]>) -> Result<String> {
    let mut command = git_snapshot::git(repository);
    command
        .args([
            "-c",
            "core.hooksPath=/dev/null",
            "-c",
            "commit.gpgSign=false",
        ])
        .args(args)
        .env("GIT_AUTHOR_NAME", "Excude")
        .env("GIT_AUTHOR_EMAIL", "excude@example.invalid")
        .env("GIT_COMMITTER_NAME", "Excude")
        .env("GIT_COMMITTER_EMAIL", "excude@example.invalid");
    if input.is_some() {
        command.stdin(Stdio::piped());
    }
    let mut child = command.spawn()?;
    if let Some(bytes) = input {
        child
            .stdin
            .take()
            .context("missing Git input")?
            .write_all(bytes)
            .await?;
    }
    let output = child.wait_with_output().await?;
    ensure!(
        output.status.success(),
        "private review Git {} failed",
        args[0]
    );
    Ok(String::from_utf8(output.stdout)?.trim().to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        collections::BTreeSet,
        sync::atomic::{AtomicU64, Ordering},
    };

    struct TestDirectory(std::path::PathBuf);
    impl Drop for TestDirectory {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[tokio::test]
    async fn returned_bytes_are_scoped_and_staged_without_modifying_the_source() -> Result<()> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "excude-review-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&path)?;
        let directory = TestDirectory(path);
        let source = directory.0.join("source");
        let review = directory.0.join("review-output");
        fs::create_dir(&source)?;
        fs::create_dir(&review)?;
        run_git(
            &source,
            &["init", "--initial-branch=main", "--template="],
            None,
        )
        .await?;
        fs::write(source.join("counter.txt"), "zero\n")?;
        run_git(&source, &["add", "counter.txt"], None).await?;
        run_git(&source, &["commit", "-m", "Source"], None).await?;
        let head = CommittedHead::resolve(&source).await?;
        let snapshot = head.snapshot().await?;
        let dispatch_report = json!({"draft_digest":digest(b"reviewed plan")});
        let checked = CheckedPlan {
            report: dispatch_report,
            head,
            snapshot: Some(snapshot),
            write_paths: BTreeSet::from(["counter.txt".into(), "checks/zero.txt".into()]),
        };
        let former = checked.snapshot.as_ref().unwrap();
        let mut payload = json!({
            "version":1, "draft_digest":checked.report["draft_digest"],
            "base_revision":checked.head.revision, "base_snapshot":former.digest(),
            "changes":[
                {"path":"counter.txt","previous_sha256":digest(b"zero\n"),"content":"zero is valid\n","sha256":digest(b"zero is valid\n")},
                {"path":"checks/zero.txt","previous_sha256":null,"content":"0\n","sha256":digest(b"0\n")}
            ]
        });
        let candidate = prepare(&checked, serde_json::from_value(payload.clone())?)?;
        for (index, field, incorrect) in [
            (0, "path", json!("outside.txt")),
            (0, "previous_sha256", json!(digest(b"stale"))),
            (0, "sha256", json!(digest(b"modified"))),
        ] {
            let mut changed = payload.clone();
            changed["changes"][index][field] = incorrect;
            assert!(prepare(&checked, serde_json::from_value(changed)?).is_err());
        }
        payload["base_snapshot"] = json!(digest(b"stale base"));
        assert!(prepare(&checked, serde_json::from_value(payload)?).is_err());

        // Test the staging implementation directly. This does not issue an OS approval.
        let staged = materialize(&checked, &candidate, &review, "test").await?;
        let repo = review.join("review.git");
        assert_eq!(staged["content_verified"], true);
        assert_eq!(staged["project_tests_run"], false);
        assert_eq!(staged["candidate_snapshot"], candidate.digest());
        let delta = run_git(&repo, &["diff", "--name-status", "base", "review"], None).await?;
        assert_eq!(delta, "A\tchecks/zero.txt\nM\tcounter.txt");
        assert_eq!(
            CommittedHead::resolve(&source).await?.revision,
            checked.head.revision
        );
        assert_eq!(fs::read_to_string(source.join("counter.txt"))?, "zero\n");
        assert!(!source.join("checks").exists());
        Ok(())
    }
}
