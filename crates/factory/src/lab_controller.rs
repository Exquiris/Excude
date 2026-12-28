//! Synthetic lifecycle model. No process launch or authorization authority.
use anyhow::{ensure, Result};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    Prepared,
    Running,
    Stopping,
    Complete,
    Quarantined,
}

/// Synthetic observations for the lifecycle model. These are not authenticated
/// witnesses and must never authorize a real process.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, PartialEq, Eq)]
pub struct SyntheticStopEvidence {
    pub manifest: String,
    pub run: String,
    pub source: String,
    pub process_tree_absent: bool,
    pub routes_revoked: bool,
    pub evidence_complete: bool,
}

#[derive(Debug)]
pub struct LabController {
    state: State,
    manifest: String,
    run: String,
    wall_ms: u64,
    stop_ms: u64,
    started: Option<u64>,
    stop_requested: Option<u64>,
    last_time: u64,
    outcome: Option<String>,
}

impl LabController {
    pub fn synthetic(manifest: &str, run: &str, wall_ms: u64, stop_ms: u64) -> Result<Self> {
        ensure!(
            manifest.len() == 64 && manifest.bytes().all(|b| b.is_ascii_hexdigit()),
            "invalid manifest digest"
        );
        ensure!(!run.is_empty() && run.len() <= 128, "invalid run identity");
        ensure!(
            (1..=30_000).contains(&wall_ms) && (1..=5_000).contains(&stop_ms),
            "invalid lifecycle limits"
        );
        Ok(Self {
            state: State::Prepared,
            manifest: manifest.into(),
            run: run.into(),
            wall_ms,
            stop_ms,
            started: None,
            stop_requested: None,
            last_time: 0,
            outcome: None,
        })
    }

    fn time(&mut self, now: u64) -> Result<()> {
        ensure!(now >= self.last_time, "monotonic clock moved backwards");
        self.last_time = now;
        Ok(())
    }

    /// Records a synthetic start event only. This method cannot launch anything.
    pub fn observe_start(&mut self, manifest: &str, run: &str, now: u64) -> Result<()> {
        ensure!(self.state == State::Prepared, "run cannot start twice");
        ensure!(
            self.manifest == manifest && self.run == run,
            "identity mismatch"
        );
        self.time(now)?;
        self.started = Some(now);
        self.state = State::Running;
        Ok(())
    }

    pub fn request_stop(&mut self, now: u64) -> Result<()> {
        ensure!(self.state == State::Running, "run is not active");
        self.time(now)?;
        self.stop_requested = Some(now);
        self.state = State::Stopping;
        Ok(())
    }

    /// Call from a trusted monotonic timer when a platform adapter is available.
    pub fn tick(&mut self, now: u64) -> Result<State> {
        self.time(now)?;
        if self.state == State::Running && now - self.started.unwrap() >= self.wall_ms {
            self.request_stop(now)?;
        }
        if self.state == State::Stopping && now - self.stop_requested.unwrap() >= self.stop_ms {
            self.state = State::Quarantined;
            self.outcome = Some("termination unconfirmed".into());
        }
        Ok(self.state)
    }

    /// Synthetic witness only. A stop acknowledgement cannot confirm termination.
    pub fn observe_termination(
        &mut self,
        manifest: &str,
        run: &str,
        now: u64,
        process_tree_absent: bool,
        routes_revoked: bool,
        evidence_complete: bool,
    ) -> Result<State> {
        ensure!(self.state == State::Stopping, "stop not pending");
        self.tick(now)?;
        ensure!(self.state == State::Stopping, "stop deadline exceeded");
        if manifest != self.manifest
            || run != self.run
            || !process_tree_absent
            || !routes_revoked
            || !evidence_complete
        {
            self.state = State::Quarantined;
            self.outcome = Some("termination evidence incomplete or mismatched".into());
        } else {
            self.state = State::Complete;
            self.outcome = Some("termination confirmed by synthetic witnesses".into());
        }
        Ok(self.state)
    }

    pub fn observe_synthetic_evidence(
        &mut self,
        evidence: &SyntheticStopEvidence,
        now: u64,
    ) -> Result<State> {
        ensure!(
            evidence.source == "synthetic-controller",
            "unexpected evidence source"
        );
        self.observe_termination(
            &evidence.manifest,
            &evidence.run,
            now,
            evidence.process_tree_absent,
            evidence.routes_revoked,
            evidence.evidence_complete,
        )
    }

    pub fn state(&self) -> State {
        self.state
    }
    pub fn outcome(&self) -> Option<&str> {
        self.outcome.as_deref()
    }
}

/// Run a deterministic lifecycle demonstration without launching processes.
pub fn synthetic_demo() -> Result<serde_json::Value> {
    let manifest = "a".repeat(64);
    let mut controller = LabController::synthetic(&manifest, "demo", 30_000, 5_000)?;
    let mut states = vec![format!("{:?}", controller.state())];
    controller.observe_start(&manifest, "demo", 0)?;
    states.push(format!("{:?}", controller.state()));
    states.push(format!("{:?}", controller.tick(30_000)?));
    let evidence = SyntheticStopEvidence {
        manifest,
        run: "demo".into(),
        source: "synthetic-controller".into(),
        process_tree_absent: true,
        routes_revoked: true,
        evidence_complete: true,
    };
    states.push(format!(
        "{:?}",
        controller.observe_synthetic_evidence(&evidence, 30_100)?
    ));
    Ok(
        serde_json::json!({"simulated": true, "processes_launched": 0,
        "states": states, "evidence": evidence, "outcome": controller.outcome()}),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    fn fixture() -> (LabController, String) {
        let digest = "a".repeat(64);
        (
            LabController::synthetic(&digest, "run-1", 30_000, 5_000).unwrap(),
            digest,
        )
    }

    #[test]
    fn deadline_requires_independent_stop_evidence() {
        let (mut c, d) = fixture();
        c.observe_start(&d, "run-1", 100).unwrap();
        assert_eq!(c.tick(30_100).unwrap(), State::Stopping);
        assert_eq!(
            c.observe_termination(&d, "run-1", 30_200, true, true, true)
                .unwrap(),
            State::Complete
        );
        assert!(c.observe_start(&d, "run-1", 31_000).is_err());
    }
    #[test]
    fn missing_or_wrong_witness_quarantines() {
        for (run, absent, revoked, evidence) in [
            ("other", true, true, true),
            ("run-1", false, true, true),
            ("run-1", true, false, true),
            ("run-1", true, true, false),
        ] {
            let (mut c, d) = fixture();
            c.observe_start(&d, "run-1", 0).unwrap();
            c.request_stop(1).unwrap();
            assert_eq!(
                c.observe_termination(&d, run, 2, absent, revoked, evidence)
                    .unwrap(),
                State::Quarantined
            );
        }
    }
    #[test]
    fn stop_timeout_and_stale_identity_are_rejected() {
        let (mut c, d) = fixture();
        assert!(c.observe_start(&d, "wrong", 1).is_err());
        c.observe_start(&d, "run-1", 10).unwrap();
        assert!(c.tick(9).is_err());
        c.request_stop(11).unwrap();
        assert!(c
            .observe_termination(&d, "run-1", 5011, true, true, true)
            .is_err());
        assert_eq!(c.state(), State::Quarantined);
        assert!(c.outcome().is_some());
    }
}
