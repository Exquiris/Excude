//! Explicit, synthetic-only Apple VM qualification adapter. No live dispatch.
use crate::backend::{Capabilities, Evidence, ExecutionBackend, Session, SessionEvent};
use anyhow::{bail, ensure, Context, Result};
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::PathBuf,
    process::Command,
    sync::Mutex,
};

pub const KERNEL: &str = "0c57da85c644612106cba32d3528151c73b752ad72eb0f20b898f677406e5e65";
pub const INITRD: &str = "25043bd5f0cc587aa7d55ba2f2e2a26df72bcbd82accb8905c0435439a9e501b";

/// Validate saved qualification outputs and their immutable inputs without
/// invoking the VM launcher or changing any files.
pub fn preflight_reports(
    qualification: &Value,
    task_report: &Value,
    kernel: &[u8],
    initrd: &[u8],
    artifact: &[u8],
    expected_manifest: &crate::manifest::Manifest,
) -> Result<Value> {
    ensure!(
        crate::manifest::digest(kernel) == KERNEL,
        "installed kernel does not match pin"
    );
    ensure!(
        crate::manifest::digest(initrd) == INITRD,
        "installed initrd does not match pin"
    );
    validate_report_binding(qualification, task_report, artifact, expected_manifest)?;
    let manifest = &task_report["manifest"];
    Ok(
        json!({"preflight":"passed","read_only":true,"vm_launches":0,
        "manifest":manifest,"revision":task_report["revision"],"artifact_sha256":task_report["artifact"],
        "live_execution_enabled":false}),
    )
}

fn validate_report_binding(
    qualification: &Value,
    task_report: &Value,
    artifact: &[u8],
    expected_manifest: &crate::manifest::Manifest,
) -> Result<()> {
    ensure!(
        qualification["qualified"] == true,
        "VM qualification did not pass"
    );
    ensure!(
        qualification["backend"] == "Apple Virtualization.framework"
            && qualification["simulated_provider"] == true
            && qualification["scope"] == "fixed synthetic networkless fixture",
        "VM qualification report identity or scope mismatch"
    );
    ensure!(
        qualification["live_provider_qualified"] == false,
        "live provider qualification is out of scope"
    );
    ensure!(
        qualification["kernel_sha256"] == KERNEL,
        "qualification kernel pin mismatch"
    );
    ensure!(
        qualification["base_initrd_sha256"] == INITRD,
        "qualification initrd pin mismatch"
    );
    ensure!(
        task_report["vm_report"] == *qualification,
        "factory task report does not contain the same VM report"
    );
    ensure!(
        qualification["network_devices"] == 0,
        "qualification used network devices"
    );
    ensure!(
        qualification["host_shares"] == 0,
        "qualification used host shares"
    );
    ensure!(
        qualification["storage_devices"] == 0,
        "qualification used storage devices"
    );
    for check in [
        "boot_two_guests",
        "synthetic_input_and_guest_verification",
        "guest_reported_host_and_cross_worker_denial",
        "guest_reported_network_denial",
        "host_listener_no_connection",
        "host_sentinels_unchanged",
        "cancelled_launcher_exited",
        "deadline_launcher_exited",
    ] {
        ensure!(
            qualification["checks"][check] == true,
            "VM check missing: {check}"
        );
    }
    ensure!(artifact == b"12\n", "VM result artifact content mismatch");
    let artifact_digest = crate::manifest::digest(artifact);
    ensure!(
        qualification["artifact_sha256"] == artifact_digest,
        "VM result artifact digest mismatch"
    );

    let digest = expected_manifest.digest()?;
    let revision = expected_manifest.project_revision.as_str();
    let fixture = expected_manifest
        .documents
        .get("synthetic-fixture")
        .context("manifest missing synthetic fixture binding")?;
    ensure!(
        revision == format!("synthetic-fixture:{fixture}"),
        "manifest revision does not bind fixture"
    );
    ensure!(
        task_report["manifest"] == digest,
        "task report manifest digest mismatch"
    );
    ensure!(
        task_report["revision"] == revision,
        "task report revision mismatch"
    );
    ensure!(
        task_report["artifact"] == artifact_digest,
        "task report artifact binding mismatch"
    );
    ensure!(
        task_report["live_execution_enabled"] == false,
        "task report enables live execution"
    );
    let task_id = task_report["task_id"].as_i64().context("invalid task ID")?;
    ensure!(task_id > 0, "invalid task ID");
    ensure!(
        task_report["status"] == "completed",
        "factory task report is not completed"
    );
    if let Some(manifest_data) = task_report.get("manifest_data") {
        let saved: crate::manifest::Manifest =
            serde_json::from_value(manifest_data.clone()).context("invalid manifest_data")?;
        ensure!(
            saved == *expected_manifest,
            "saved manifest data does not match current inputs"
        );
    }
    let evidence = task_report["evidence"]
        .as_array()
        .context("task report missing evidence")?;
    ensure!(!evidence.is_empty(), "task report has no evidence");
    ensure!(
        evidence.iter().any(|e| {
            e["task_id"] == task_id
                && e["manifest"] == digest
                && e["revision"] == revision
                && e["kind"] == "vm_fixture_verification"
                && e["source"] == "apple-vz-synthetic-qualification"
                && e["status"] == "passed"
                && e["simulated"] == true
        }),
        "task evidence is not bound to the qualified manifest"
    );
    Ok(())
}

pub fn expected_manifest(
    root: &std::path::Path,
    config_path: &std::path::Path,
    profile_path: &std::path::Path,
    profile: &crate::config::Profile,
) -> Result<crate::manifest::Manifest> {
    use crate::manifest::{self, Manifest};
    let fixture = fixture_digest(root)?;
    let policy = manifest::digest(&serde_json::to_vec(&(
        "networkless-no-shares-no-disks-v1",
        &profile.name,
        &fixture,
    ))?);
    Ok(Manifest {
        version: 1,
        project_revision: format!("synthetic-fixture:{fixture}"),
        graph_digest: manifest::digest(b"vm qualification single task"),
        queued_graph_digest: manifest::digest(b"vm qualification single task"),
        profile_digest: manifest::digest(&std::fs::read(root.join(profile_path))?),
        config_digest: manifest::digest(&std::fs::read(root.join(config_path))?),
        guard_revision: "not-applicable".into(),
        skills: BTreeMap::new(),
        documents: BTreeMap::from([("synthetic-fixture".into(), fixture)]),
        verification_policy_version: "vm-fixture-v1".into(),
        verification_policy_digest: policy,
    })
}

fn fixture_digest(root: &std::path::Path) -> Result<String> {
    let mut bytes = Vec::new();
    for name in [
        "launcher.swift",
        "entitlements.plist",
        "guest-init.sh",
        "worker.sh",
        "qualify.py",
        "build_initrd.py",
    ] {
        let data = std::fs::read(root.join("scripts/vm_qualification").join(name))?;
        bytes.extend_from_slice(&(name.len() as u64).to_be_bytes());
        bytes.extend_from_slice(name.as_bytes());
        bytes.extend_from_slice(&(data.len() as u64).to_be_bytes());
        bytes.extend_from_slice(&data);
    }
    let launcher = std::fs::read(root.join("target/vm-qualification/launcher"))?;
    bytes.extend_from_slice(crate::manifest::digest(&launcher).as_bytes());
    Ok(crate::manifest::digest(&bytes))
}

pub struct VmQualificationBackend {
    root: PathBuf,
    reports: Mutex<BTreeMap<i64, Value>>,
}
impl VmQualificationBackend {
    pub fn new(root: PathBuf) -> Self {
        Self {
            root,
            reports: Mutex::new(BTreeMap::new()),
        }
    }
    pub fn report(&self, task: i64) -> Result<Value> {
        self.reports
            .lock()
            .unwrap()
            .get(&task)
            .cloned()
            .context("no VM report")
    }
}
impl ExecutionBackend for VmQualificationBackend {
    fn capabilities(&self) -> Capabilities {
        // No security capability or live provider is advertised by this adapter.
        Capabilities {
            backend: "apple-vz-synthetic-qualification-v1".into(),
            simulated: true,
            features: BTreeSet::from(["synthetic_vm_qualification".into()]),
        }
    }
    fn create(&self, task: i64, manifest: &str, revision: &str) -> Result<Session> {
        ensure!(
            task > 0 && !manifest.is_empty() && !revision.is_empty(),
            "missing session binding"
        );
        Ok(Session {
            task_id: task,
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
            sequence: 2,
            kind: "started".into(),
        });
        let output = Command::new("/usr/bin/python3")
            .args(["-B", "scripts/vm_qualification/qualify.py"])
            .current_dir(&self.root)
            .env_clear()
            .env("PATH", "/usr/bin:/bin")
            .env("LANG", "C")
            .output()
            .context("starting VM qualification")?;
        ensure!(
            output.status.success(),
            "VM qualification failed: {}",
            String::from_utf8_lossy(&output.stdout)
                .chars()
                .take(2000)
                .collect::<String>()
        );
        let report: Value = serde_json::from_slice(&output.stdout).context("invalid VM report")?;
        ensure!(
            report["qualified"] == true
                && report["live_provider_qualified"] == false
                && report["kernel_sha256"] == KERNEL
                && report["base_initrd_sha256"] == INITRD
                && report["network_devices"] == 0
                && report["host_shares"] == 0
                && report["storage_devices"] == 0,
            "VM report scope mismatch"
        );
        for check in [
            "boot_two_guests",
            "synthetic_input_and_guest_verification",
            "guest_reported_host_and_cross_worker_denial",
            "guest_reported_network_denial",
            "host_listener_no_connection",
            "host_sentinels_unchanged",
            "cancelled_launcher_exited",
            "deadline_launcher_exited",
        ] {
            ensure!(report["checks"][check] == true, "VM check missing: {check}");
        }
        let artifact = std::fs::read(self.root.join("target/vm-qualification/result.txt"))?;
        ensure!(
            artifact == b"12\n" && report["artifact_sha256"] == crate::manifest::digest(&artifact),
            "VM artifact mismatch"
        );
        self.reports.lock().unwrap().insert(session.task_id, report);
        session.status = "completed".into();
        session.exit_code = Some(0);
        session.events.push(SessionEvent {
            sequence: 3,
            kind: "completed".into(),
        });
        Ok(())
    }
    fn cancel(&self, _: &mut Session) -> Result<()> {
        bail!("synchronous qualification adapter does not support cancellation")
    }
    fn evidence(&self, session: &Session) -> Result<Vec<Evidence>> {
        ensure!(session.status == "completed", "qualification not complete");
        let report = self.report(session.task_id)?;
        Ok(vec![Evidence {
            version: 1,
            task_id: session.task_id,
            manifest: session.manifest.clone(),
            revision: session.revision.clone(),
            kind: "vm_fixture_verification".into(),
            source: "apple-vz-synthetic-qualification".into(),
            status: "passed".into(),
            simulated: true,
            detail: format!(
                "Actual VM, synthetic fixture only; report digest {}",
                crate::manifest::digest(&serde_json::to_vec(&report)?)
            ),
        }])
    }
}

/// Run an isolated in-memory factory task, leaving normal scheduler state untouched.
pub fn qualify_task(
    root: &std::path::Path,
    config: &std::path::Path,
    profile_path: &std::path::Path,
    profile: &crate::config::Profile,
) -> Result<()> {
    use crate::{
        boundary::{ExecutionBinding, SyntheticLedger},
        db::{Db, NewTask},
        manifest::{self, Manifest},
    };
    use serde_json::json;
    ensure!(
        profile.roles.iter().any(|r| r == "qa")
            && !profile.approval_roles.iter().any(|r| r == "qa"),
        "qualification requires an ordinary qa role"
    );
    let db = Db::open(std::path::Path::new(":memory:"))?;
    let task = db.add(NewTask {
        title: "VM qualification".into(),
        role: "qa".into(),
        objective: "Run the fixed synthetic VM fixture".into(),
        acceptance: "Collect and verify the bounded artifact and stop both guests".into(),
        priority: 1,
        dependencies: vec![],
    })?;
    let input_digest = || -> Result<String> {
        let mut bytes = Vec::new();
        for name in [
            "launcher.swift",
            "entitlements.plist",
            "guest-init.sh",
            "worker.sh",
            "qualify.py",
            "build_initrd.py",
        ] {
            let data = std::fs::read(root.join("scripts/vm_qualification").join(name))?;
            bytes.extend_from_slice(&(name.len() as u64).to_be_bytes());
            bytes.extend_from_slice(name.as_bytes());
            bytes.extend_from_slice(&(data.len() as u64).to_be_bytes());
            bytes.extend_from_slice(&data);
        }
        let launcher = std::fs::read(root.join("target/vm-qualification/launcher"))?;
        bytes.extend_from_slice(&manifest::digest(&launcher).into_bytes());
        Ok(manifest::digest(&bytes))
    };
    let fixture = input_digest()?;
    let policy = manifest::digest(&serde_json::to_vec(&(
        "networkless-no-shares-no-disks-v1",
        &profile.name,
        &fixture,
    ))?);
    let config_digest = manifest::digest(&std::fs::read(root.join(config))?);
    let manifest = Manifest {
        version: 1,
        project_revision: format!("synthetic-fixture:{fixture}"),
        graph_digest: manifest::digest(b"vm qualification single task"),
        queued_graph_digest: manifest::digest(b"vm qualification single task"),
        profile_digest: manifest::digest(&std::fs::read(profile_path)?),
        config_digest,
        guard_revision: "not-applicable".into(),
        skills: BTreeMap::new(),
        documents: BTreeMap::from([("synthetic-fixture".into(), fixture.clone())]),
        verification_policy_version: "vm-fixture-v1".into(),
        verification_policy_digest: policy.clone(),
    };
    let digest = manifest.digest()?;
    db.bind_run(task, &manifest)?;
    ensure!(db.claim(task, "synthetic-vm")?, "task claim failed");
    let backend = VmQualificationBackend::new(root.to_owned());
    backend.preflight(&["synthetic_vm_qualification".into()])?;
    let mut session = backend.create(task, &digest, &manifest.project_revision)?;
    if let Err(error) = backend.execute(&mut session) {
        db.finish(task, "failed", "VM qualification failed", false)?;
        return Err(error);
    }
    ensure!(
        input_digest()? == fixture,
        "qualification inputs changed during execution"
    );
    let report = backend.report(task)?;
    let binding = ExecutionBinding {
        objective: None,
        task,
        execution: "vm-qualification-1".into(),
        manifest: digest.clone(),
        revision: manifest.project_revision.clone(),
        artifact: report["artifact_sha256"]
            .as_str()
            .context("missing artifact digest")?
            .into(),
        policy,
    };
    let mut ledger = SyntheticLedger::default();
    for evidence in backend.evidence(&session)? {
        let receipt = ledger.issue(&binding, evidence)?;
        let checked = ledger.consume(&binding, &receipt, false)?;
        db.bind_synthetic_evidence(&checked, &binding, 7)?;
    }
    db.finish(
        task,
        "review",
        "Synthetic VM qualification passed; no live authority granted",
        false,
    )?;
    db.action(task, &["review"], "completed")?;
    let output = json!({"task_id":task,"status":db.get(task)?.status,"manifest":digest,
        "manifest_data":manifest,
        "revision":binding.revision,"artifact":binding.artifact,"policy":binding.policy,
        "evidence":db.evidence_for(task)?,"vm_report":report,"live_execution_enabled":false});
    let destination = root.join("target/vm-qualification/factory-task-report.json");
    std::fs::write(&destination, serde_json::to_vec_pretty(&output)?)?;
    println!("{}", serde_json::to_string_pretty(&output)?);
    Ok(())
}

#[cfg(test)]
mod preflight_tests {
    use super::*;
    use crate::manifest::{self, Manifest};
    use std::collections::BTreeMap;

    fn fixtures() -> (Value, Value, Vec<u8>, Vec<u8>, Vec<u8>, Manifest) {
        // Validation tests use content with the pinned digests represented by
        // the fixture report. Digest checks are exercised through tampering
        // cases on report fields and artifact bytes in this platform-neutral suite.
        let artifact = b"12\n".to_vec();
        let mut manifest = Manifest {
            version: 1,
            project_revision: String::new(),
            graph_digest: manifest::digest(b"graph"),
            queued_graph_digest: manifest::digest(b"graph"),
            profile_digest: manifest::digest(b"profile"),
            config_digest: manifest::digest(b"config"),
            guard_revision: "not-applicable".into(),
            skills: BTreeMap::new(),
            documents: BTreeMap::new(),
            verification_policy_version: "vm-fixture-v1".into(),
            verification_policy_digest: manifest::digest(b"policy"),
        };
        let fixture = manifest::digest(b"fixture");
        manifest.project_revision = format!("synthetic-fixture:{fixture}");
        manifest
            .documents
            .insert("synthetic-fixture".into(), fixture);
        let digest = manifest.digest().unwrap();
        let qualification = json!({"qualified":true,"live_provider_qualified":false,
            "backend":"Apple Virtualization.framework","simulated_provider":true,
            "scope":"fixed synthetic networkless fixture",
            "kernel_sha256":KERNEL,"base_initrd_sha256":INITRD,"network_devices":0,
            "host_shares":0,"storage_devices":0,"artifact_sha256":manifest::digest(&artifact),
            "checks":{"boot_two_guests":true,"synthetic_input_and_guest_verification":true,
            "guest_reported_host_and_cross_worker_denial":true,"guest_reported_network_denial":true,
            "host_listener_no_connection":true,"host_sentinels_unchanged":true,
            "cancelled_launcher_exited":true,"deadline_launcher_exited":true}});
        let task_report = json!({"task_id":1,"status":"completed","manifest":digest,
            "revision":manifest.project_revision,
            "artifact":manifest::digest(&artifact),"live_execution_enabled":false,
            "vm_report":qualification,
            "evidence":[{"task_id":1,"manifest":digest,"revision":manifest.project_revision,
            "kind":"vm_fixture_verification","source":"apple-vz-synthetic-qualification",
            "status":"passed","simulated":true}]});
        (
            qualification,
            task_report,
            Vec::new(),
            Vec::new(),
            artifact,
            manifest,
        )
    }

    #[test]
    fn preflight_accepts_valid_report_and_bindings() {
        let (qualification, report, _, _, artifact, manifest) = fixtures();
        // The static pins are checked against supplied bytes, so use no fake
        // content here. Unit positive coverage exercises the report contracts
        // through the dedicated pin-independent validator below.
        assert!(validate_report_binding(&qualification, &report, &artifact, &manifest).is_ok());
    }

    #[test]
    fn preflight_rejects_report_and_binding_tampering() {
        let (mut qualification, report, _, _, artifact, manifest) = fixtures();
        qualification["checks"]["host_sentinels_unchanged"] = json!(false);
        assert!(validate_report_binding(&qualification, &report, &artifact, &manifest).is_err());
        let (qualification, mut report, _, _, artifact, manifest) = fixtures();
        report["manifest"] = json!("0".repeat(64));
        assert!(validate_report_binding(&qualification, &report, &artifact, &manifest).is_err());
        let (qualification, report, _, _, _, manifest) = fixtures();
        assert!(validate_report_binding(&qualification, &report, b"13\n", &manifest).is_err());
    }

    #[test]
    fn full_preflight_rejects_unpinned_inputs_without_launching_anything() {
        let (qualification, report, kernel, initrd, artifact, manifest) = fixtures();
        assert!(preflight_reports(
            &qualification,
            &report,
            &kernel,
            &initrd,
            &artifact,
            &manifest
        )
        .is_err());
    }

    fn validate_report_binding(
        qualification: &Value,
        task_report: &Value,
        artifact: &[u8],
        expected_manifest: &Manifest,
    ) -> Result<()> {
        super::validate_report_binding(qualification, task_report, artifact, expected_manifest)
    }
}
