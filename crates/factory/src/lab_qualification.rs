//! Report-only qualification and cleanup verification for synthetic lab runs.
//! A successful result is synthetic evidence and grants no dispatch authority.
use crate::lab_manifest;
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Report {
    pub manifest_sha256: String,
    pub run_id: String,
    pub resources: Vec<ResourceObservation>,
    pub witnesses: Vec<WitnessObservation>,
    pub termination: TerminationObservation,
    pub cleanup: Vec<CleanupObservation>,
}

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ResourceObservation {
    pub resource_id: String,
    pub owner_run_id: String,
}

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct WitnessObservation {
    pub name: String,
    pub manifest_sha256: String,
    pub run_id: String,
    pub passed: bool,
}

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct TerminationObservation {
    pub process_tree_absent: bool,
    pub routes_revoked: bool,
    pub evidence_complete: bool,
}

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct CleanupObservation {
    pub resource_id: String,
    pub owner_run_id: String,
    pub removed: bool,
    pub failure: Option<String>,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    Verified,
    Quarantined,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct Verification {
    pub status: Status,
    pub synthetic: bool,
    pub live_dispatch_enabled: bool,
    pub reasons: Vec<String>,
}

/// Check exact manifest binding, required witnesses, resource ownership,
/// termination evidence and cleanup completeness. Uncertainty quarantines.
pub fn verify(manifest_bytes: &[u8], report: &Report) -> Result<Verification> {
    let manifest = lab_manifest::check(manifest_bytes)?;
    let value: serde_json::Value = serde_json::from_slice(manifest_bytes)?;
    let required: BTreeSet<String> = value["witnesses"]
        .as_array()
        .context("manifest witnesses are missing")?
        .iter()
        .map(|entry| {
            entry
                .as_str()
                .context("invalid manifest witness")
                .map(str::to_owned)
        })
        .collect::<Result<_>>()?;
    let mut reasons = Vec::new();
    if report.manifest_sha256 != manifest.sha256 || report.run_id != manifest.run_id {
        reasons.push("report identity does not match manifest".into());
    }

    let mut resources = BTreeMap::new();
    for resource in &report.resources {
        if resource.resource_id.trim().is_empty()
            || resource.owner_run_id != report.run_id
            || resources
                .insert(resource.resource_id.clone(), resource.owner_run_id.clone())
                .is_some()
        {
            reasons.push(format!(
                "resource ownership is invalid or ambiguous: {}",
                resource.resource_id
            ));
        }
    }

    let mut observed = BTreeSet::new();
    for witness in &report.witnesses {
        if !observed.insert(witness.name.clone()) {
            reasons.push(format!("duplicate witness: {}", witness.name));
        }
        if witness.manifest_sha256 != report.manifest_sha256 || witness.run_id != report.run_id {
            reasons.push(format!("witness identity mismatch: {}", witness.name));
        }
        if !witness.passed {
            reasons.push(format!("witness failed: {}", witness.name));
        }
    }
    for missing in required.difference(&observed) {
        reasons.push(format!("missing witness: {missing}"));
    }
    for unexpected in observed.difference(&required) {
        reasons.push(format!("unrequested witness: {unexpected}"));
    }

    if !report.termination.process_tree_absent {
        reasons.push("process-tree termination is unconfirmed".into());
    }
    if !report.termination.routes_revoked {
        reasons.push("routes or endpoints remain active".into());
    }
    if !report.termination.evidence_complete {
        reasons.push("termination evidence is incomplete".into());
    }

    let mut cleaned = BTreeSet::new();
    for cleanup in &report.cleanup {
        if !cleaned.insert(cleanup.resource_id.clone()) {
            reasons.push(format!("duplicate cleanup record: {}", cleanup.resource_id));
        }
        match resources.get(&cleanup.resource_id) {
            Some(owner)
                if owner == &cleanup.owner_run_id && cleanup.owner_run_id == report.run_id => {}
            _ => reasons.push(format!(
                "cleanup ownership mismatch: {}",
                cleanup.resource_id
            )),
        }
        if !cleanup.removed || cleanup.failure.is_some() {
            reasons.push(format!("cleanup failed: {}", cleanup.resource_id));
        }
    }
    for resource_id in resources.keys() {
        if !cleaned.contains(resource_id) {
            reasons.push(format!("missing cleanup record: {resource_id}"));
        }
    }
    let known_resources: BTreeSet<_> = resources.keys().cloned().collect();
    for resource_id in cleaned.difference(&known_resources) {
        reasons.push(format!(
            "cleanup references unknown resource: {resource_id}"
        ));
    }

    Ok(Verification {
        status: if reasons.is_empty() {
            Status::Verified
        } else {
            Status::Quarantined
        },
        synthetic: true,
        live_dispatch_enabled: false,
        reasons,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn fixture() -> (Vec<u8>, Report) {
        let manifest = json!({
            "schema":"runwrit.lab-manifest/v1", "manifest_id":"test", "revision":1,
            "run_id":"attempt-1", "fixture":"vm.scalar@1", "case_ids":["scalar"],
            "target":{"allocation":"lab","account":"synthetic","os":"test","kernel":"test",
                "arch":"arm64","mode":"networkless","controller":"fixture"},
            "artifacts":[{"role":"launcher","identity":"test","sha256":"a".repeat(64)}],
            "entrypoint":{"executable":"launcher","args":[],"cwd":"lab","environment":[]},
            "ceiling":"b".repeat(64), "requested_scope":["scalar"], "policy_epoch":1,
            "endpoints":[], "limits":{"wall_seconds":30,"stop_seconds":5,"workers":1,
                "processes":8,"vcpus":2,"memory_mib":512,"stage_mib":16,
                "output_bytes":65536,"evidence_bytes":262144,"retention_days":1},
            "witnesses":["host scalar", "host termination"],"cleanup":"lab only","authorization_ref":"pending"
        });
        let bytes = serde_json::to_vec(&manifest).unwrap();
        let digest = lab_manifest::check(&bytes).unwrap().sha256;
        let witness = |name: &str| WitnessObservation {
            name: name.into(),
            manifest_sha256: digest.clone(),
            run_id: "attempt-1".into(),
            passed: true,
        };
        let report = Report {
            manifest_sha256: digest.clone(),
            run_id: "attempt-1".into(),
            resources: vec![ResourceObservation {
                resource_id: "vm-1".into(),
                owner_run_id: "attempt-1".into(),
            }],
            witnesses: vec![witness("host scalar"), witness("host termination")],
            termination: TerminationObservation {
                process_tree_absent: true,
                routes_revoked: true,
                evidence_complete: true,
            },
            cleanup: vec![CleanupObservation {
                resource_id: "vm-1".into(),
                owner_run_id: "attempt-1".into(),
                removed: true,
                failure: None,
            }],
        };
        (bytes, report)
    }

    #[test]
    fn complete_synthetic_qualification_and_cleanup_verifies() {
        let (manifest, report) = fixture();
        let result = verify(&manifest, &report).unwrap();
        assert_eq!(result.status, Status::Verified);
        assert!(result.synthetic);
        assert!(!result.live_dispatch_enabled);
        assert!(result.reasons.is_empty());
    }

    #[test]
    fn ownership_missing_witness_termination_and_cleanup_failures_quarantine() {
        let (manifest, mut report) = fixture();
        report.resources[0].owner_run_id = "other-run".into();
        report.witnesses.pop();
        report.termination.process_tree_absent = false;
        report.cleanup[0].removed = false;
        report.cleanup[0].failure = Some("resource still present".into());
        let result = verify(&manifest, &report).unwrap();
        assert_eq!(result.status, Status::Quarantined);
        assert!(result.reasons.iter().any(|r| r.contains("ownership")));
        assert!(result.reasons.iter().any(|r| r.contains("missing witness")));
        assert!(result.reasons.iter().any(|r| r.contains("termination")));
        assert!(result.reasons.iter().any(|r| r.contains("cleanup failed")));
    }

    #[test]
    fn identity_mismatch_duplicate_and_missing_cleanup_quarantine() {
        let (manifest, mut report) = fixture();
        report.manifest_sha256 = "f".repeat(64);
        report.cleanup.clear();
        report.witnesses.push(report.witnesses[0].clone());
        let result = verify(&manifest, &report).unwrap();
        assert_eq!(result.status, Status::Quarantined);
        assert!(result.reasons.iter().any(|r| r.contains("identity")));
        assert!(result
            .reasons
            .iter()
            .any(|r| r.contains("duplicate witness")));
        assert!(result.reasons.iter().any(|r| r.contains("missing cleanup")));
    }
}
