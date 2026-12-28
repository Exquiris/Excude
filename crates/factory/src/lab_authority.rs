//! Approval and VM adapter contracts for the synthetic lab slice.
//!
//! The authority trait is the trust boundary. This crate supplies only an
//! in-memory synthetic implementation for tests and demonstrations. It does
//! not authenticate a person or provide production key management.
use anyhow::{ensure, Result};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::sync::Mutex;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ApprovalBinding {
    pub principal: String,
    pub task_id: i64,
    pub manifest: String,
    pub effect: String,
    pub policy_revision: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Approval {
    pub id: String,
    pub binding: ApprovalBinding,
    pub issued_at_ms: u64,
    pub expires_at_ms: u64,
}

/// An approval accepted by an authority for one exact request. Its fields are
/// private so callers cannot construct an accepted result from untrusted data.
#[derive(Debug, PartialEq, Eq)]
pub struct VerifiedApproval {
    approval_id: String,
    binding: ApprovalBinding,
    expires_at_ms: u64,
}

impl VerifiedApproval {
    pub fn approval_id(&self) -> &str {
        &self.approval_id
    }

    pub fn binding(&self) -> &ApprovalBinding {
        &self.binding
    }
}

/// Implemented by a separately protected approval service in a live system.
/// Implementations must atomically reject replay and verify the exact binding.
pub trait ApprovalAuthority: Send + Sync {
    fn verify_and_consume(
        &self,
        approval: &Approval,
        expected: &ApprovalBinding,
        now_ms: u64,
    ) -> Result<VerifiedApproval>;
}

/// In-memory authority for deterministic synthetic tests only.
#[derive(Default)]
pub struct SyntheticApprovalAuthority {
    consumed: Mutex<BTreeSet<String>>,
}

impl ApprovalAuthority for SyntheticApprovalAuthority {
    fn verify_and_consume(
        &self,
        approval: &Approval,
        expected: &ApprovalBinding,
        now_ms: u64,
    ) -> Result<VerifiedApproval> {
        ensure!(!approval.id.trim().is_empty(), "approval ID is empty");
        ensure!(approval.binding == *expected, "approval binding mismatch");
        ensure!(approval.issued_at_ms <= now_ms, "approval is not yet valid");
        ensure!(now_ms < approval.expires_at_ms, "approval expired");
        ensure!(
            approval.expires_at_ms > approval.issued_at_ms,
            "invalid approval validity interval"
        );
        let mut consumed = self.consumed.lock().unwrap();
        ensure!(consumed.insert(approval.id.clone()), "approval replayed");
        Ok(VerifiedApproval {
            approval_id: approval.id.clone(),
            binding: approval.binding.clone(),
            expires_at_ms: approval.expires_at_ms,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VmDispatchRequest {
    pub binding: ApprovalBinding,
    pub live: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct VmDispatchReceipt {
    pub approval_id: String,
    pub task_id: i64,
    pub manifest: String,
    pub policy_revision: String,
    pub simulated: bool,
    pub live_dispatch_enabled: bool,
    pub dispatched: bool,
}

/// Platform adapter contract. Implementations receive an unforgeable verified
/// approval and must bind all effects to it. This slice exposes no live adapter.
pub trait VmAdapterContract: Send + Sync {
    fn dispatch(
        &self,
        request: &VmDispatchRequest,
        approval: VerifiedApproval,
        now_ms: u64,
    ) -> Result<VmDispatchReceipt>;
}

/// Synthetic adapter contract implementation. It validates identity and
/// records a non-dispatch receipt without launching a VM or process.
#[derive(Default)]
pub struct SyntheticVmAdapter;

impl VmAdapterContract for SyntheticVmAdapter {
    fn dispatch(
        &self,
        request: &VmDispatchRequest,
        approval: VerifiedApproval,
        now_ms: u64,
    ) -> Result<VmDispatchReceipt> {
        ensure!(!request.live, "live VM dispatch is disabled");
        ensure!(
            now_ms < approval.expires_at_ms,
            "approval expired before dispatch"
        );
        ensure!(
            request.binding == *approval.binding(),
            "verified approval does not match VM request"
        );
        ensure!(request.binding.task_id > 0, "invalid task ID");
        Ok(VmDispatchReceipt {
            approval_id: approval.approval_id().to_owned(),
            task_id: request.binding.task_id,
            manifest: request.binding.manifest.clone(),
            policy_revision: request.binding.policy_revision.clone(),
            simulated: true,
            live_dispatch_enabled: false,
            dispatched: false,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn binding() -> ApprovalBinding {
        ApprovalBinding {
            principal: "operator-fixture".into(),
            task_id: 7,
            manifest: "a".repeat(64),
            effect: "run-synthetic-fixture".into(),
            policy_revision: "policy-v3".into(),
        }
    }

    fn approval(id: &str, binding: ApprovalBinding) -> Approval {
        Approval {
            id: id.into(),
            binding,
            issued_at_ms: 100,
            expires_at_ms: 200,
        }
    }

    #[test]
    fn matching_approval_is_consumed_and_synthetic_adapter_does_not_dispatch() {
        let authority = SyntheticApprovalAuthority::default();
        let expected = binding();
        let accepted = authority
            .verify_and_consume(&approval("decision-1", expected.clone()), &expected, 150)
            .unwrap();
        let request = VmDispatchRequest {
            binding: expected,
            live: false,
        };
        let receipt = SyntheticVmAdapter
            .dispatch(&request, accepted, 150)
            .unwrap();
        assert!(receipt.simulated);
        assert!(!receipt.live_dispatch_enabled);
        assert!(!receipt.dispatched);
    }

    #[test]
    fn rejects_expired_replayed_and_mismatched_approvals() {
        let authority = SyntheticApprovalAuthority::default();
        let expected = binding();
        assert!(authority
            .verify_and_consume(&approval("expired", expected.clone()), &expected, 200)
            .is_err());

        let valid = approval("once", expected.clone());
        assert!(authority.verify_and_consume(&valid, &expected, 150).is_ok());
        assert!(authority
            .verify_and_consume(&valid, &expected, 150)
            .is_err());

        let mut changed_bindings = Vec::new();
        let mut changed = expected.clone();
        changed.principal = "different-principal".into();
        changed_bindings.push(changed);
        let mut changed = expected.clone();
        changed.task_id += 1;
        changed_bindings.push(changed);
        let mut changed = expected.clone();
        changed.manifest = "c".repeat(64);
        changed_bindings.push(changed);
        let mut changed = expected.clone();
        changed.effect = "different-effect".into();
        changed_bindings.push(changed);
        let mut changed = expected.clone();
        changed.policy_revision = "policy-v4".into();
        changed_bindings.push(changed);
        for (index, changed) in changed_bindings.into_iter().enumerate() {
            assert!(authority
                .verify_and_consume(
                    &approval(&format!("mismatch-{index}"), changed),
                    &expected,
                    150,
                )
                .is_err());
        }
    }

    #[test]
    fn rejects_live_dispatch_and_adapter_binding_mismatch() {
        let authority = SyntheticApprovalAuthority::default();
        let expected = binding();
        let approved = authority
            .verify_and_consume(&approval("decision-2", expected.clone()), &expected, 150)
            .unwrap();
        let live_request = VmDispatchRequest {
            binding: expected.clone(),
            live: true,
        };
        assert!(SyntheticVmAdapter
            .dispatch(&live_request, approved, 150)
            .is_err());
        let approved = authority
            .verify_and_consume(&approval("decision-3", expected.clone()), &expected, 150)
            .unwrap();
        let mut mismatched = expected;
        mismatched.manifest = "b".repeat(64);
        assert!(SyntheticVmAdapter
            .dispatch(
                &VmDispatchRequest {
                    binding: mismatched,
                    live: false,
                },
                approved,
                150,
            )
            .is_err());
    }

    #[test]
    fn approval_expiring_before_dispatch_is_rejected() {
        let authority = SyntheticApprovalAuthority::default();
        let expected = binding();
        let approved = authority
            .verify_and_consume(&approval("late", expected.clone()), &expected, 150)
            .unwrap();
        assert!(SyntheticVmAdapter
            .dispatch(
                &VmDispatchRequest {
                    binding: expected,
                    live: false
                },
                approved,
                200
            )
            .is_err());
    }
}
