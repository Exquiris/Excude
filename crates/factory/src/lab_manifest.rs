//! Offline validation of the initial networkless lab manifest.
//! Validation establishes shape and bounds only. It grants no authority.
use anyhow::{ensure, Context, Result};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;

const MAX_BYTES: usize = 64 * 1024;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    schema: String,
    manifest_id: String,
    revision: u32,
    run_id: String,
    fixture: String,
    case_ids: Vec<String>,
    target: Target,
    artifacts: Vec<Artifact>,
    entrypoint: Entrypoint,
    ceiling: String,
    requested_scope: Vec<String>,
    policy_epoch: u32,
    endpoints: Vec<String>,
    limits: Limits,
    witnesses: Vec<String>,
    cleanup: String,
    authorization_ref: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Target {
    allocation: String,
    account: String,
    os: String,
    kernel: String,
    arch: String,
    mode: String,
    controller: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Artifact {
    role: String,
    identity: String,
    sha256: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Entrypoint {
    executable: String,
    args: Vec<String>,
    cwd: String,
    environment: Vec<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Limits {
    wall_seconds: u32,
    stop_seconds: u32,
    workers: u32,
    processes: u32,
    vcpus: u32,
    memory_mib: u32,
    stage_mib: u32,
    output_bytes: u32,
    evidence_bytes: u32,
    retention_days: u32,
}

#[derive(Serialize)]
pub struct Check {
    pub sha256: String,
    pub manifest_id: String,
    pub run_id: String,
    pub evidence_bytes: u32,
    pub retention_days: u32,
    pub authorization_verified: bool,
    pub execution_ready: bool,
}

fn text(s: &str) -> bool {
    !s.trim().is_empty() && s.len() <= 1024 && !s.chars().any(char::is_control)
}
fn digest(s: &str) -> bool {
    s.len() == 64
        && s.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}
fn unique(values: &[String]) -> bool {
    !values.is_empty()
        && values.iter().all(|s| text(s))
        && values.iter().collect::<BTreeSet<_>>().len() == values.len()
}

/// Parse exact reviewed bytes. This function never resolves paths or launches a process.
pub fn check(bytes: &[u8]) -> Result<Check> {
    ensure!(bytes.len() <= MAX_BYTES, "manifest exceeds 64 KiB");
    let m: Manifest = serde_json::from_slice(bytes).context("invalid lab manifest JSON")?;
    ensure!(m.schema == "runwrit.lab-manifest/v1", "unsupported schema");
    ensure!(
        m.revision > 0 && m.policy_epoch > 0,
        "invalid revision or epoch"
    );
    for value in [
        &m.manifest_id,
        &m.run_id,
        &m.fixture,
        &m.target.allocation,
        &m.target.account,
        &m.target.os,
        &m.target.kernel,
        &m.target.arch,
        &m.target.mode,
        &m.target.controller,
        &m.entrypoint.executable,
        &m.entrypoint.cwd,
        &m.cleanup,
        &m.authorization_ref,
    ] {
        ensure!(text(value), "missing or invalid identity");
    }
    ensure!(digest(&m.ceiling), "invalid ceiling digest");
    ensure!(
        unique(&m.case_ids) && unique(&m.requested_scope) && unique(&m.witnesses),
        "cases, scope and witnesses must be nonempty and unique"
    );
    ensure!(
        m.endpoints.is_empty(),
        "initial manifest permits no network endpoints"
    );
    ensure!(
        m.entrypoint.args.iter().all(|s| text(s)),
        "invalid argument"
    );
    ensure!(
        m.entrypoint.environment.is_empty(),
        "initial manifest permits no environment overrides"
    );
    ensure!(
        !m.artifacts.is_empty() && m.artifacts.len() <= 128,
        "invalid artifact count"
    );
    let mut roles = BTreeSet::new();
    for a in &m.artifacts {
        ensure!(
            text(&a.role) && text(&a.identity) && digest(&a.sha256) && roles.insert(&a.role),
            "invalid or duplicate artifact"
        );
    }
    ensure!(
        roles.contains(&m.entrypoint.executable),
        "entrypoint must reference an artifact role"
    );
    let l = &m.limits;
    for (value, max) in [
        (l.wall_seconds, 30),
        (l.stop_seconds, 5),
        (l.workers, 1),
        (l.processes, 8),
        (l.vcpus, 2),
        (l.memory_mib, 512),
        (l.stage_mib, 16),
        (l.output_bytes, 65536),
        (l.evidence_bytes, 262144),
        (l.retention_days, 14),
    ] {
        ensure!(
            value > 0 && value <= max,
            "limit outside initial lab ceiling"
        );
    }
    Ok(Check {
        sha256: format!("{:x}", Sha256::digest(bytes)),
        manifest_id: m.manifest_id,
        run_id: m.run_id,
        evidence_bytes: m.limits.evidence_bytes,
        retention_days: m.limits.retention_days,
        authorization_verified: false,
        execution_ready: false,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{json, Value};
    fn fixture() -> Value {
        json!({
            "schema":"runwrit.lab-manifest/v1", "manifest_id":"test", "revision":1,
            "run_id":"attempt-1", "fixture":"vm.scalar@1", "case_ids":["scalar"],
            "target":{"allocation":"lab","account":"synthetic","os":"test","kernel":"test",
                "arch":"arm64","mode":"networkless","controller":"fixture"},
            "artifacts":[{"role":"launcher","identity":"test","sha256":"a".repeat(64)}],
            "entrypoint":{"executable":"launcher","args":[],"cwd":"lab","environment":[]},
            "ceiling":"b".repeat(64), "requested_scope":["scalar"], "policy_epoch":1,
            "endpoints":[], "limits":{"wall_seconds":30,"stop_seconds":5,"workers":1,
                "processes":8,"vcpus":2,"memory_mib":512,"stage_mib":16,
                "output_bytes":65536,"evidence_bytes":262144,"retention_days":14},
            "witnesses":["host scalar"],"cleanup":"lab only","authorization_ref":"pending"
        })
    }
    #[test]
    fn check_does_not_grant_authority_and_binds_exact_bytes() {
        let bytes = serde_json::to_vec(&fixture()).unwrap();
        let result = check(&bytes).unwrap();
        assert!(!result.authorization_verified && !result.execution_ready);
        let mut changed = bytes.clone();
        changed.push(b' ');
        assert_ne!(result.sha256, check(&changed).unwrap().sha256);
    }
    #[test]
    fn rejects_scope_expansion_and_malformed_inputs() {
        for (key, value) in [
            ("endpoints", json!(["public"])),
            ("case_ids", json!([])),
            ("ceiling", json!("bad")),
            ("revision", json!(0)),
            ("unexpected", json!(true)),
        ] {
            let mut f = fixture();
            f[key] = value;
            assert!(check(&serde_json::to_vec(&f).unwrap()).is_err());
        }
        let mut f = fixture();
        f["limits"]["workers"] = json!(2);
        assert!(check(&serde_json::to_vec(&f).unwrap()).is_err());
        assert!(check(&vec![b' '; MAX_BYTES + 1]).is_err());
    }
}
