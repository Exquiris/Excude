//! Runtime-local evidence correlation. This ledger is not an authentication
//! mechanism and is never exposed to workers or the HTTP API. A protected
//! backend is required before any live evidence can be accepted.
use crate::backend::Evidence;
use anyhow::{bail, ensure, Context, Result};
use std::collections::BTreeMap;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExecutionBinding {
    pub objective: Option<i64>,
    pub task: i64,
    pub execution: String,
    pub manifest: String,
    pub revision: String,
    pub artifact: String,
    pub policy: String,
}

impl ExecutionBinding {
    fn validate(&self) -> Result<()> {
        ensure!(
            self.task > 0 && self.objective.is_none_or(|id| id > 0),
            "invalid task or objective"
        );
        for field in [
            &self.execution,
            &self.manifest,
            &self.revision,
            &self.artifact,
            &self.policy,
        ] {
            ensure!(
                !field.trim().is_empty() && field.len() <= 256,
                "invalid execution binding"
            );
        }
        Ok(())
    }
}

#[derive(Clone, Debug)]
pub struct BoundEvidence {
    pub receipt: u64,
    pub binding: ExecutionBinding,
    pub evidence: Evidence,
}

#[derive(Default)]
pub struct SyntheticLedger {
    next: u64,
    issued: BTreeMap<u64, BoundEvidence>,
}
impl SyntheticLedger {
    /// Called only by the trusted synthetic adapter, never with API input.
    pub fn issue(
        &mut self,
        binding: &ExecutionBinding,
        evidence: Evidence,
    ) -> Result<BoundEvidence> {
        binding.validate()?;
        ensure!(
            evidence.simulated && evidence.version == 1,
            "only synthetic evidence may be issued"
        );
        ensure!(
            evidence.task_id == binding.task
                && evidence.manifest == binding.manifest
                && evidence.revision == binding.revision,
            "evidence does not match execution"
        );
        self.next = self
            .next
            .checked_add(1)
            .ok_or_else(|| anyhow::anyhow!("receipt exhausted"))?;
        let record = BoundEvidence {
            receipt: self.next,
            binding: binding.clone(),
            evidence,
        };
        self.issued.insert(record.receipt, record.clone());
        Ok(record)
    }
    pub fn consume(
        &mut self,
        expected: &ExecutionBinding,
        record: &BoundEvidence,
        require_live: bool,
    ) -> Result<Evidence> {
        expected.validate()?;
        if require_live {
            bail!("synthetic evidence cannot authorize live execution");
        }
        let issued = self
            .issued
            .get(&record.receipt)
            .ok_or_else(|| anyhow::anyhow!("unknown or consumed receipt"))?;
        ensure!(
            &issued.binding == expected
                && &record.binding == expected
                && issued.evidence == record.evidence,
            "stale, mismatched or fabricated evidence"
        );
        let evidence = issued.evidence.clone();
        self.issued.remove(&record.receipt);
        Ok(evidence)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn fixture() -> (ExecutionBinding, Evidence) {
        let b = ExecutionBinding {
            objective: Some(1),
            task: 2,
            execution: "run-3".into(),
            manifest: "manifest".into(),
            revision: "head".into(),
            artifact: "snapshot".into(),
            policy: "policy".into(),
        };
        let e = Evidence {
            version: 1,
            task_id: 2,
            manifest: "manifest".into(),
            revision: "head".into(),
            kind: "verification".into(),
            source: "synthetic".into(),
            status: "passed".into(),
            simulated: true,
            detail: "fixture".into(),
        };
        (b, e)
    }
    #[test]
    fn rejects_forgery_replay_stale_binding_and_live_use() {
        let (binding, e) = fixture();
        let mut ledger = SyntheticLedger::default();
        let receipt = ledger.issue(&binding, e).unwrap();
        let mut forged = receipt.clone();
        forged.evidence.status = "failed".into();
        assert!(ledger.consume(&binding, &forged, false).is_err());
        for field in 0..5 {
            let mut stale = binding.clone();
            match field {
                0 => stale.objective = Some(9),
                1 => stale.execution = "old".into(),
                2 => stale.artifact = "changed".into(),
                3 => stale.policy = "changed".into(),
                _ => stale.revision = "changed".into(),
            }
            assert!(ledger.consume(&stale, &receipt, false).is_err());
        }
        assert!(ledger.consume(&binding, &receipt, true).is_err());
        assert!(ledger.consume(&binding, &receipt, false).is_ok());
        assert!(ledger.consume(&binding, &receipt, false).is_err());
    }
    #[test]
    fn rejects_wrong_task_and_non_simulated_issuance() {
        let (binding, mut evidence) = fixture();
        let mut ledger = SyntheticLedger::default();
        evidence.task_id = 8;
        assert!(ledger.issue(&binding, evidence.clone()).is_err());
        evidence.task_id = binding.task;
        evidence.simulated = false;
        assert!(ledger.issue(&binding, evidence).is_err());
    }
}

/// Explicitly enumerated file bytes. No filesystem paths are opened by the
/// recipient. A trusted snapshot producer must determine the complete file set.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[allow(dead_code)] // Untracked inputs still lack a qualified producer.
pub enum EntryKind {
    Tracked,
    TrackedExecutable,
    Untracked,
    Generated,
}

pub const MAX_SNAPSHOT_ENTRIES: usize = 4096;
pub const MAX_SNAPSHOT_BYTES: usize = 64 * 1024 * 1024;

pub struct Snapshot {
    entries: BTreeMap<String, (EntryKind, Vec<u8>)>,
    digest: String,
}

impl Snapshot {
    pub fn from_entries(entries: Vec<(String, EntryKind, Vec<u8>)>) -> Result<Self> {
        use sha2::{Digest, Sha256};
        ensure!(
            entries.len() <= MAX_SNAPSHOT_ENTRIES,
            "snapshot entry limit exceeded"
        );
        let mut files = BTreeMap::new();
        let mut names = std::collections::BTreeSet::new();
        let mut directories = BTreeMap::new();
        let mut total = 0usize;
        for (path, kind, bytes) in entries {
            Self::validate_path(&path)?;
            total = total
                .checked_add(bytes.len())
                .ok_or_else(|| anyhow::anyhow!("snapshot too large"))?;
            ensure!(total <= MAX_SNAPSHOT_BYTES, "snapshot too large");
            ensure!(
                names.insert(path.to_ascii_lowercase()),
                "case-colliding snapshot path"
            );
            ensure!(
                files.insert(path, (kind, bytes)).is_none(),
                "duplicate snapshot path"
            );
        }
        let mut hash = Sha256::new();
        for (path, (kind, bytes)) in &files {
            for (index, _) in path.match_indices('/') {
                let prefix = &path[..index];
                let normalized = prefix.to_ascii_lowercase();
                ensure!(!names.contains(&normalized), "file and directory collision");
                let spelling = directories.entry(normalized).or_insert(prefix);
                ensure!(*spelling == prefix, "case-colliding snapshot directory");
            }
            hash.update((path.len() as u64).to_be_bytes());
            hash.update(path.as_bytes());
            hash.update([match kind {
                EntryKind::Tracked => 1,
                EntryKind::Untracked => 2,
                EntryKind::Generated => 3,
                EntryKind::TrackedExecutable => 4,
            }]);
            hash.update((bytes.len() as u64).to_be_bytes());
            hash.update(bytes);
        }
        Ok(Self {
            entries: files,
            digest: format!("{:x}", hash.finalize()),
        })
    }
    pub(crate) fn validate_path(path: &str) -> Result<()> {
        ensure!(
            !path.is_empty()
                && path.len() <= 1024
                && path.is_ascii()
                && !path.contains('\\')
                && !path.bytes().any(|b| b.is_ascii_control())
                && !path.starts_with('/')
                && path.split('/').all(|p| !p.is_empty()
                    && p != "."
                    && p != ".."
                    && !p.eq_ignore_ascii_case(".git")),
            "invalid snapshot path"
        );
        Ok(())
    }

    pub(crate) fn files(&self) -> impl Iterator<Item = (&str, EntryKind, &[u8])> {
        self.entries
            .iter()
            .map(|(path, (kind, bytes))| (path.as_str(), *kind, bytes.as_slice()))
    }

    pub fn file_count(&self) -> usize {
        self.entries.len()
    }

    pub fn byte_count(&self) -> usize {
        self.entries.values().map(|(_, bytes)| bytes.len()).sum()
    }

    pub fn digest(&self) -> &str {
        &self.digest
    }
    #[allow(dead_code)]
    pub fn bytes(&self, path: &str) -> Option<&[u8]> {
        self.entries.get(path).map(|(_, bytes)| bytes.as_slice())
    }
}

/// A bounded file replacement returned by a worker. Paths are relative names,
/// and the recipient never opens a worker-supplied filesystem path.
#[derive(Debug)]
#[allow(dead_code)] // Awaiting a qualified transport.
pub struct ArtifactChange {
    pub path: String,
    pub previous_sha256: Option<String>,
    pub bytes: Vec<u8>,
    pub sha256: String,
}

#[derive(Debug)]
#[allow(dead_code)]
pub struct ArtifactReturn {
    pub binding: ExecutionBinding,
    pub base_snapshot: String,
    pub changes: Vec<ArtifactChange>,
}

/// Validate a return against a trusted base and an independently supplied
/// allowlist. Produces another in-memory snapshot. It cannot modify a checkout.
/// Deletions, links, mode changes and filesystem materialization are unsupported.
#[allow(dead_code)]
pub fn validate_artifact_return(
    expected: &ExecutionBinding,
    base: &Snapshot,
    allowed_paths: &std::collections::BTreeSet<String>,
    returned: ArtifactReturn,
) -> Result<Snapshot> {
    expected.validate()?;
    ensure!(
        expected.artifact == base.digest,
        "execution binding does not identify base snapshot"
    );
    ensure!(
        returned.binding == *expected,
        "artifact execution binding mismatch"
    );
    ensure!(
        returned.base_snapshot == base.digest,
        "artifact base snapshot changed"
    );
    apply_scoped_changes(base, allowed_paths, returned.changes)
}

pub(crate) fn apply_scoped_changes(
    base: &Snapshot,
    allowed_paths: &std::collections::BTreeSet<String>,
    changes: Vec<ArtifactChange>,
) -> Result<Snapshot> {
    use sha2::{Digest, Sha256};
    ensure!(
        !changes.is_empty() && changes.len() <= 128,
        "invalid artifact change count"
    );
    let mut seen = std::collections::BTreeSet::new();
    let mut total = 0usize;
    let mut entries = base.entries.clone();
    for change in changes {
        ensure!(
            allowed_paths.contains(&change.path) && seen.insert(change.path.clone()),
            "artifact path is outside scope or duplicated"
        );
        total = total
            .checked_add(change.bytes.len())
            .context("artifact size overflow")?;
        ensure!(total <= 16 * 1024 * 1024, "artifact return exceeds 16 MiB");
        let previous = entries
            .get(&change.path)
            .map(|(_, bytes)| format!("{:x}", Sha256::digest(bytes)));
        ensure!(
            previous == change.previous_sha256,
            "artifact previous content mismatch"
        );
        ensure!(
            format!("{:x}", Sha256::digest(&change.bytes)) == change.sha256,
            "artifact content digest mismatch"
        );
        let kind = entries
            .get(&change.path)
            .map(|(kind, _)| *kind)
            .unwrap_or(EntryKind::Generated);
        entries.insert(change.path, (kind, change.bytes));
    }
    Snapshot::from_entries(
        entries
            .into_iter()
            .map(|(path, (kind, bytes))| (path, kind, bytes))
            .collect(),
    )
}

#[cfg(test)]
mod snapshot_tests {
    use super::*;
    #[test]
    fn snapshot_binds_bytes_kind_and_paths() {
        let entry = |path: &str, kind| (path.to_owned(), kind, b"value".to_vec());
        let a = Snapshot::from_entries(vec![
            entry("a", EntryKind::Tracked),
            entry("b", EntryKind::Untracked),
        ])
        .unwrap();
        let b = Snapshot::from_entries(vec![
            entry("b", EntryKind::Untracked),
            entry("a", EntryKind::Tracked),
        ])
        .unwrap();
        let c = Snapshot::from_entries(vec![
            entry("a", EntryKind::Generated),
            entry("b", EntryKind::Untracked),
        ])
        .unwrap();
        assert_eq!(a.digest(), b.digest());
        assert_ne!(a.digest(), c.digest());
        assert_eq!(a.bytes("a"), Some(b"value".as_slice()));
        for path in ["../outside", "/absolute", ".git/config", "a/../b", "a\\b"] {
            assert!(Snapshot::from_entries(vec![entry(path, EntryKind::Tracked)]).is_err());
        }
        assert!(Snapshot::from_entries(vec![
            entry("a", EntryKind::Tracked),
            entry("a", EntryKind::Tracked)
        ])
        .is_err());
    }
}

#[cfg(test)]
mod artifact_return_tests {
    use super::*;
    use sha2::{Digest, Sha256};
    use std::collections::BTreeSet;

    fn hash(bytes: &[u8]) -> String {
        format!("{:x}", Sha256::digest(bytes))
    }

    fn fixture() -> (Snapshot, ExecutionBinding, ArtifactReturn) {
        let base = Snapshot::from_entries(vec![(
            "src/lib.rs".into(),
            EntryKind::Tracked,
            b"old".to_vec(),
        )])
        .unwrap();
        let binding = ExecutionBinding {
            objective: Some(1),
            task: 2,
            execution: "run-1".into(),
            manifest: "manifest".into(),
            revision: "revision".into(),
            artifact: base.digest().into(),
            policy: "policy".into(),
        };
        let returned = ArtifactReturn {
            binding: binding.clone(),
            base_snapshot: base.digest().into(),
            changes: vec![ArtifactChange {
                path: "src/lib.rs".into(),
                previous_sha256: Some(hash(b"old")),
                bytes: b"new".to_vec(),
                sha256: hash(b"new"),
            }],
        };
        (base, binding, returned)
    }

    #[test]
    fn accepts_bound_change_without_mutating_base() {
        let (base, binding, returned) = fixture();
        let allowed = BTreeSet::from(["src/lib.rs".into()]);
        let result = validate_artifact_return(&binding, &base, &allowed, returned).unwrap();
        assert_eq!(base.bytes("src/lib.rs"), Some(b"old".as_slice()));
        assert_eq!(result.bytes("src/lib.rs"), Some(b"new".as_slice()));
        assert_ne!(base.digest(), result.digest());
    }

    #[test]
    fn rejects_wrong_binding_scope_and_content() {
        for case in 0..6 {
            let (base, binding, mut returned) = fixture();
            let allowed = BTreeSet::from(["src/lib.rs".into()]);
            match case {
                0 => returned.binding.task += 1,
                1 => returned.base_snapshot = "stale".into(),
                2 => returned.changes[0].path = "../outside".into(),
                3 => returned.changes[0].previous_sha256 = None,
                4 => returned.changes[0].sha256 = hash(b"forged"),
                _ => returned.changes[0].bytes = vec![0; 16 * 1024 * 1024 + 1],
            }
            assert!(validate_artifact_return(&binding, &base, &allowed, returned).is_err());
        }
    }
}
