//! Durable, bounded storage for synthetic lab evidence. This grants no authority.
use crate::{lab_controller::SyntheticStopEvidence, lab_manifest};
use anyhow::{ensure, Context, Result};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
};

const MAX_STORED_BYTES: u64 = 2 * 1024 * 1024;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct StoredEvidence {
    pub manifest_bytes: Vec<u8>,
    pub manifest_sha256: String,
    pub manifest_id: String,
    pub run_id: String,
    pub created_at: u64,
    pub expires_at: u64,
    pub evidence: SyntheticStopEvidence,
    pub integrity_sha256: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
struct EvidencePayload {
    manifest_bytes: Vec<u8>,
    manifest_sha256: String,
    manifest_id: String,
    run_id: String,
    created_at: u64,
    expires_at: u64,
    evidence: SyntheticStopEvidence,
}

pub struct LabEvidenceStore {
    root: PathBuf,
}

impl LabEvidenceStore {
    pub fn new(root: impl Into<PathBuf>) -> Result<Self> {
        let root = root.into();
        fs::create_dir_all(&root).context("creating lab evidence directory")?;
        ensure!(root.is_dir(), "lab evidence path is not a directory");
        Ok(Self { root })
    }

    /// Persists exact manifest bytes and matching synthetic evidence atomically.
    pub fn store(
        &self,
        manifest_bytes: &[u8],
        evidence: SyntheticStopEvidence,
        now: u64,
    ) -> Result<StoredEvidence> {
        let checked = lab_manifest::check(manifest_bytes)?;
        ensure!(
            evidence.source == "synthetic-controller",
            "only synthetic evidence may be stored"
        );
        ensure!(
            evidence.manifest == checked.sha256 && evidence.run == checked.run_id,
            "evidence does not match checked manifest"
        );
        let expires_at = now
            .checked_add(u64::from(checked.retention_days) * 86_400)
            .context("retention deadline overflow")?;
        let payload = EvidencePayload {
            manifest_bytes: manifest_bytes.to_vec(),
            manifest_sha256: checked.sha256.clone(),
            manifest_id: checked.manifest_id.clone(),
            run_id: checked.run_id.clone(),
            created_at: now,
            expires_at,
            evidence,
        };
        let payload_bytes = serde_json::to_vec(&payload)?;
        ensure!(
            payload_bytes.len() <= checked.evidence_bytes as usize,
            "lab evidence exceeds manifest byte limit"
        );
        let integrity_sha256 = format!("{:x}", Sha256::digest(&payload_bytes));
        let stored = StoredEvidence {
            manifest_bytes: payload.manifest_bytes.clone(),
            manifest_sha256: payload.manifest_sha256,
            manifest_id: payload.manifest_id,
            run_id: payload.run_id,
            created_at: payload.created_at,
            expires_at: payload.expires_at,
            evidence: payload.evidence,
            integrity_sha256,
        };
        let path = self.path(&stored.manifest_sha256);
        let bytes = serde_json::to_vec(&stored)?;
        atomic_write(&path, &bytes)?;
        Ok(stored)
    }

    pub fn load(&self, manifest_sha256: &str, now: u64) -> Result<Option<StoredEvidence>> {
        ensure!(
            manifest_sha256.len() == 64 && manifest_sha256.bytes().all(|b| b.is_ascii_hexdigit()),
            "invalid manifest digest"
        );
        let path = self.path(manifest_sha256);
        if !path.exists() {
            return Ok(None);
        }
        ensure!(
            fs::symlink_metadata(&path)?.is_file(),
            "evidence must be a regular file"
        );
        let mut bytes = Vec::new();
        fs::File::open(&path)?
            .take(MAX_STORED_BYTES + 1)
            .read_to_end(&mut bytes)?;
        ensure!(
            bytes.len() as u64 <= MAX_STORED_BYTES,
            "stored evidence too large"
        );
        let stored: StoredEvidence =
            serde_json::from_slice(&bytes).context("invalid stored lab evidence")?;
        ensure!(
            stored.manifest_sha256 == manifest_sha256,
            "stored evidence identity mismatch"
        );
        let checked = lab_manifest::check(&stored.manifest_bytes)?;
        ensure!(
            checked.sha256 == stored.manifest_sha256
                && checked.manifest_id == stored.manifest_id
                && checked.run_id == stored.run_id
                && stored.evidence.manifest == stored.manifest_sha256
                && stored.evidence.run == stored.run_id
                && stored.evidence.source == "synthetic-controller",
            "stored manifest binding mismatch"
        );
        ensure!(
            stored.expires_at
                == stored
                    .created_at
                    .checked_add(u64::from(checked.retention_days) * 86_400)
                    .context("stored retention deadline overflow")?,
            "stored retention deadline mismatch"
        );
        let payload = EvidencePayload {
            manifest_bytes: stored.manifest_bytes.clone(),
            manifest_sha256: stored.manifest_sha256.clone(),
            manifest_id: stored.manifest_id.clone(),
            run_id: stored.run_id.clone(),
            created_at: stored.created_at,
            expires_at: stored.expires_at,
            evidence: stored.evidence.clone(),
        };
        ensure!(
            stored.integrity_sha256
                == format!("{:x}", Sha256::digest(serde_json::to_vec(&payload)?)),
            "stored evidence integrity check failed"
        );
        ensure!(
            serde_json::to_vec(&payload)?.len() <= checked.evidence_bytes as usize,
            "stored evidence exceeds manifest byte limit"
        );
        if now >= stored.expires_at {
            fs::remove_file(path).context("removing expired lab evidence")?;
            return Ok(None);
        }
        Ok(Some(stored))
    }

    /// Removes expired records using each record's manifest-defined deadline.
    /// Malformed files are preserved for operator inspection.
    pub fn prune(&self, now: u64) -> Result<usize> {
        let mut removed = 0;
        for entry in fs::read_dir(&self.root)? {
            let entry = entry?;
            if entry.file_type()?.is_file()
                && entry.path().extension().is_some_and(|ext| ext == "json")
            {
                let Some(digest) = entry
                    .path()
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .map(str::to_owned)
                else {
                    continue;
                };
                if digest.len() != 64 || !digest.bytes().all(|b| b.is_ascii_hexdigit()) {
                    continue;
                }
                // load validates identity, integrity and the retention deadline before removal.
                if matches!(self.load(&digest, now), Ok(None)) {
                    removed += 1;
                }
            }
        }
        Ok(removed)
    }

    fn path(&self, digest: &str) -> PathBuf {
        self.root.join(format!("{digest}.json"))
    }
}

fn atomic_write(path: &Path, bytes: &[u8]) -> Result<()> {
    let parent = path.parent().context("evidence path has no parent")?;
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)?
        .as_nanos();
    let temp = parent.join(format!(
        ".{}.tmp-{}-{nonce}",
        path.file_name().unwrap_or_default().to_string_lossy(),
        std::process::id()
    ));
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&temp)
        .context("creating temporary evidence file")?;
    let result = (|| -> Result<()> {
        file.write_all(bytes)?;
        file.sync_all()?;
        // Publish without replacing an existing record or extending its retention.
        fs::hard_link(&temp, path).context("publishing new lab evidence")?;
        if let Ok(dir) = fs::File::open(parent) {
            let _ = dir.sync_all();
        }
        Ok(())
    })();
    let _ = fs::remove_file(temp);
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{json, Value};
    use std::time::{SystemTime, UNIX_EPOCH};

    fn fixture() -> (Vec<u8>, SyntheticStopEvidence) {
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
            "witnesses":["host scalar"],"cleanup":"lab only","authorization_ref":"pending"
        });
        let bytes = serde_json::to_vec(&manifest).unwrap();
        let digest = lab_manifest::check(&bytes).unwrap().sha256;
        (
            bytes,
            SyntheticStopEvidence {
                manifest: digest,
                run: "attempt-1".into(),
                source: "synthetic-controller".into(),
                process_tree_absent: true,
                routes_revoked: true,
                evidence_complete: true,
            },
        )
    }

    fn temp_dir() -> PathBuf {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        std::env::temp_dir().join(format!(
            "factory-lab-evidence-{}-{nonce}",
            std::process::id()
        ))
    }

    #[test]
    fn durable_round_trip_checks_integrity_and_manifest_binding() {
        let root = temp_dir();
        let (manifest, evidence) = fixture();
        let store = LabEvidenceStore::new(&root).unwrap();
        let saved = store.store(&manifest, evidence, 100).unwrap();
        drop(store);
        let reopened = LabEvidenceStore::new(&root).unwrap();
        assert_eq!(
            reopened.load(&saved.manifest_sha256, 101).unwrap(),
            Some(saved.clone())
        );
        let path = root.join(format!("{}.json", saved.manifest_sha256));
        let mut corrupted: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        corrupted["evidence"]["routes_revoked"] = json!(false);
        fs::write(path, serde_json::to_vec(&corrupted).unwrap()).unwrap();
        assert!(reopened.load(&saved.manifest_sha256, 101).is_err());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn retention_expires_on_read_and_prune_and_mismatches_are_rejected() {
        let root = temp_dir();
        let (manifest, evidence) = fixture();
        let store = LabEvidenceStore::new(&root).unwrap();
        let saved = store.store(&manifest, evidence.clone(), 100).unwrap();
        assert!(store
            .load(&saved.manifest_sha256, saved.expires_at)
            .unwrap()
            .is_none());
        let mut other = evidence;
        other.run = "other".into();
        assert!(store.store(&manifest, other, 100).is_err());
        store.store(&manifest, saved.evidence, 100).unwrap();
        assert_eq!(store.prune(saved.expires_at).unwrap(), 1);
        assert!(store
            .load(&saved.manifest_sha256, saved.expires_at)
            .unwrap()
            .is_none());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn duplicate_store_cannot_extend_retention_and_prune_preserves_corruption() {
        let root = temp_dir();
        let (manifest, evidence) = fixture();
        let store = LabEvidenceStore::new(&root).unwrap();
        let saved = store.store(&manifest, evidence.clone(), 100).unwrap();
        assert!(store.store(&manifest, evidence, 200).is_err());
        assert_eq!(
            store
                .load(&saved.manifest_sha256, 201)
                .unwrap()
                .unwrap()
                .expires_at,
            saved.expires_at
        );
        let path = root.join(format!("{}.json", saved.manifest_sha256));
        let mut corrupt: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        corrupt["expires_at"] = json!(1);
        fs::write(&path, serde_json::to_vec(&corrupt).unwrap()).unwrap();
        assert_eq!(store.prune(saved.expires_at).unwrap(), 0);
        assert!(path.exists());
        fs::remove_dir_all(root).unwrap();
    }
}
