//! Verify real objective source input in the existing networkless VM.
//! This path has no provider, worker dispatch, or artifact import authority.
use crate::{
    boundary::{EntryKind, Snapshot},
    git_snapshot::CommittedHead,
};
use anyhow::{bail, ensure, Context, Result};
use serde::Serialize;
use serde_json::Value;
use std::{path::Path, process::Stdio};
use tokio::{io::AsyncWriteExt, process::Command};

#[derive(Serialize)]
struct File<'a> {
    path: &'a str,
    bytes: usize,
    kind: u8,
}

#[derive(Serialize)]
struct Manifest<'a> {
    commit: &'a str,
    snapshot: &'a str,
    files: Vec<File<'a>>,
}

pub async fn check(
    root: &Path,
    head: &CommittedHead,
    snapshot: &Snapshot,
    verify_executor: bool,
) -> Result<Value> {
    let mut files = Vec::with_capacity(snapshot.file_count());
    for (path, kind, content) in snapshot.files() {
        let kind = match kind {
            EntryKind::Tracked => 1,
            EntryKind::TrackedExecutable => 4,
            _ => bail!("VM objective source must be a committed Git snapshot"),
        };
        files.push(File {
            path,
            bytes: content.len(),
            kind,
        });
    }
    let mut header = serde_json::to_vec(&Manifest {
        commit: &head.revision,
        snapshot: snapshot.digest(),
        files,
    })?;
    header.push(b'\n');
    let mut command = Command::new("python3");
    command
        .args(["-B", "-S"])
        .arg(root.join("scripts/vm_qualification/check_objective_input.py"))
        .current_dir(root)
        .env_clear()
        .env(
            "PATH",
            std::env::var_os("PATH").context("PATH unavailable for VM input verification")?,
        )
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if verify_executor {
        command.arg("--verify-executor");
    }
    let mut child = command.spawn().context("starting VM input verifier")?;
    let mut stdin = child
        .stdin
        .take()
        .context("missing VM source input stream")?;
    let write: std::io::Result<()> = async {
        stdin.write_all(&header).await?;
        for (_, _, content) in snapshot.files() {
            stdin.write_all(content).await?;
        }
        stdin.shutdown().await
    }
    .await;
    drop(stdin);
    let output = child.wait_with_output().await?;
    ensure!(
        output.status.success(),
        "VM input verification failed: {}",
        String::from_utf8_lossy(&output.stderr).trim()
    );
    write.context("sending committed source to VM input verifier")?;
    let report: Value =
        serde_json::from_slice(&output.stdout).context("invalid VM input report")?;
    ensure!(
        report["source_commit"] == head.revision
            && report["source_snapshot"] == snapshot.digest()
            && report["verified_files"].as_u64() == Some(snapshot.file_count() as u64)
            && report["guest_file_checks_and_modes"] == true
            && report["termination_confirmed"] == true
            && report["live_provider_started"] == false,
        "VM input report does not match the captured source or expected effect"
    );
    ensure!(
        !verify_executor
            || (report["executor"]["process_and_file_rpcs"] == true
                && report["executor"]["process_cancellation_confirmed"] == true
                && report["executor"]["app_server"]["environment"] == "excude-objective"
                && report["executor"]["app_server"]["inference_started"] == false
                && report["executor"]["app_server"]["termination_confirmed"] == true),
        "VM did not verify the requested Codex executor operation"
    );
    Ok(report)
}
