//! Orchestration contract. Capabilities describe the backend, not inferred security.
use anyhow::{bail, ensure, Result};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Capabilities {
    pub backend: String,
    pub simulated: bool,
    pub features: BTreeSet<String>,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct SessionEvent {
    pub sequence: usize,
    pub kind: String,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Session {
    pub task_id: i64,
    pub manifest: String,
    pub revision: String,
    pub status: String,
    pub events: Vec<SessionEvent>,
    pub exit_code: Option<i32>,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Evidence {
    pub version: u32,
    pub task_id: i64,
    pub manifest: String,
    pub revision: String,
    pub kind: String,
    pub source: String,
    pub status: String,
    pub simulated: bool,
    pub detail: String,
}
/// Security guarantees require independent platform conformance. Neither
/// existing backend advertises any of these capabilities.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum SecurityCapability {
    ProtectedOperatorAuthority,
    RuntimeBoundIdentity,
    ControlPlaneIsolation,
    ScopedFilesystem,
    CredentialIsolation,
    NetworkPolicy,
    ConcurrentIsolation,
    ScopedArtifactTransfer,
    DeadlineEnforcement,
    ConfirmedTermination,
    IsolatedVerification,
    RevisionBoundEvidence,
}
pub const LIVE_OBJECTIVE_REQUIREMENTS: &[SecurityCapability] = &[
    SecurityCapability::ProtectedOperatorAuthority,
    SecurityCapability::RuntimeBoundIdentity,
    SecurityCapability::ControlPlaneIsolation,
    SecurityCapability::ScopedFilesystem,
    SecurityCapability::CredentialIsolation,
    SecurityCapability::NetworkPolicy,
    SecurityCapability::ConcurrentIsolation,
    SecurityCapability::ScopedArtifactTransfer,
    SecurityCapability::DeadlineEnforcement,
    SecurityCapability::ConfirmedTermination,
    SecurityCapability::IsolatedVerification,
    SecurityCapability::RevisionBoundEvidence,
];

pub trait ExecutionBackend {
    fn capabilities(&self) -> Capabilities;
    fn security_capabilities(&self) -> BTreeSet<SecurityCapability> {
        BTreeSet::new()
    }
    fn require_security(&self, required: &[SecurityCapability]) -> Result<()> {
        let caps = self.security_capabilities();
        for capability in required {
            ensure!(
                caps.contains(capability),
                "unsupported security capability {capability:?}"
            );
        }
        Ok(())
    }
    /// These operations must be implemented by a qualified backend before
    /// advertising the corresponding capabilities.
    #[allow(dead_code)]
    fn transfer_input(&self, _: &mut Session, _: &str, _: &[u8]) -> Result<()> {
        bail!("scoped input transfer unsupported")
    }
    #[allow(dead_code)]
    fn collect_artifact(&self, _: &Session, _: &str) -> Result<Vec<u8>> {
        bail!("scoped artifact collection unsupported")
    }
    #[allow(dead_code)]
    fn enforce_deadline(&self, _: &mut Session, _: u64) -> Result<()> {
        bail!("deadline enforcement unsupported")
    }
    #[allow(dead_code)]
    fn confirm_termination(&self, _: &Session) -> Result<bool> {
        bail!("termination confirmation unsupported")
    }
    fn preflight(&self, required: &[String]) -> Result<()> {
        let caps = self.capabilities();
        for feature in required {
            ensure!(
                caps.features.contains(feature),
                "unsupported backend capability {feature}"
            );
        }
        Ok(())
    }
    fn create(&self, task_id: i64, manifest: &str, revision: &str) -> Result<Session>;
    fn execute(&self, session: &mut Session) -> Result<()>;
    fn status(&self, session: &Session) -> String {
        session.status.clone()
    }
    fn cancel(&self, session: &mut Session) -> Result<()>;
    fn exit_status(&self, session: &Session) -> Option<i32> {
        session.exit_code
    }
    fn evidence(&self, session: &Session) -> Result<Vec<Evidence>>;
}

pub struct SyntheticBackend;
impl ExecutionBackend for SyntheticBackend {
    fn capabilities(&self) -> Capabilities {
        Capabilities {
            backend: "synthetic-v1".into(),
            simulated: true,
            features: ["structured_events", "cancellation", "evidence"]
                .into_iter()
                .map(str::to_owned)
                .collect(),
        }
    }
    fn create(&self, task_id: i64, manifest: &str, revision: &str) -> Result<Session> {
        ensure!(
            task_id > 0 && !manifest.is_empty() && !revision.is_empty(),
            "missing session identity"
        );
        Ok(Session {
            task_id,
            manifest: manifest.into(),
            revision: revision.into(),
            status: "created".into(),
            events: vec![SessionEvent {
                sequence: 1,
                kind: "created".into(),
            }],
            exit_code: None,
        })
    }
    fn execute(&self, session: &mut Session) -> Result<()> {
        ensure!(session.status == "created", "session cannot start");
        session.status = "running".into();
        session.events.push(SessionEvent {
            sequence: session.events.len() + 1,
            kind: "started".into(),
        });
        Ok(())
    }
    fn cancel(&self, session: &mut Session) -> Result<()> {
        ensure!(
            matches!(session.status.as_str(), "created" | "running"),
            "session cannot cancel"
        );
        session.status = "cancelled".into();
        session.exit_code = Some(130);
        session.events.push(SessionEvent {
            sequence: session.events.len() + 1,
            kind: "cancelled".into(),
        });
        Ok(())
    }
    fn evidence(&self, session: &Session) -> Result<Vec<Evidence>> {
        ensure!(session.events.len() <= 16, "event limit exceeded");
        Ok(vec![Evidence {
            version: 1,
            task_id: session.task_id,
            manifest: session.manifest.clone(),
            revision: session.revision.clone(),
            kind: "worker_report".into(),
            source: "synthetic-v1".into(),
            status: session.status.clone(),
            simulated: true,
            detail: "Synthetic session metadata only".into(),
        }])
    }
}
impl SyntheticBackend {
    pub fn complete(&self, session: &mut Session) -> Result<()> {
        if session.status != "running" {
            bail!("session is not running");
        }
        session.status = "completed".into();
        session.exit_code = Some(0);
        session.events.push(SessionEvent {
            sequence: session.events.len() + 1,
            kind: "completed".into(),
        });
        Ok(())
    }
}

/// Existing Codex execution has no verified independent containment contract.
pub struct LegacyCodexBackend;
impl ExecutionBackend for LegacyCodexBackend {
    fn capabilities(&self) -> Capabilities {
        Capabilities {
            backend: "legacy-codex".into(),
            simulated: false,
            features: BTreeSet::new(),
        }
    }
    fn create(&self, _: i64, _: &str, _: &str) -> Result<Session> {
        bail!("contract unsupported by legacy Codex")
    }
    fn execute(&self, _: &mut Session) -> Result<()> {
        bail!("contract unsupported by legacy Codex")
    }
    fn cancel(&self, _: &mut Session) -> Result<()> {
        bail!("contract unsupported by legacy Codex")
    }
    fn evidence(&self, _: &Session) -> Result<Vec<Evidence>> {
        bail!("contract unsupported by legacy Codex")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn capabilities_and_cancel_fail_closed() {
        let b = SyntheticBackend;
        assert!(b.preflight(&["isolated_execution".into()]).is_err());
        assert!(LegacyCodexBackend.preflight(&["evidence".into()]).is_err());
        let mut s = b.create(1, "digest", "revision").unwrap();
        b.execute(&mut s).unwrap();
        b.cancel(&mut s).unwrap();
        assert_eq!(b.exit_status(&s), Some(130));
        assert!(b.complete(&mut s).is_err());
        assert!(b.evidence(&s).unwrap()[0].simulated);
    }
    #[test]
    fn neither_backend_can_qualify_live_objectives() {
        for backend in [
            &SyntheticBackend as &dyn ExecutionBackend,
            &LegacyCodexBackend,
        ] {
            assert!(backend
                .require_security(LIVE_OBJECTIVE_REQUIREMENTS)
                .is_err());
            let mut session = SyntheticBackend.create(1, "manifest", "revision").unwrap();
            assert!(backend
                .transfer_input(&mut session, "file", b"fixture")
                .is_err());
            assert!(backend.collect_artifact(&session, "file").is_err());
            assert!(backend.enforce_deadline(&mut session, 60).is_err());
            assert!(backend.confirm_termination(&session).is_err());
        }
    }
}
