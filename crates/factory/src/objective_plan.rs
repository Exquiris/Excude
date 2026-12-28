//! Read-only objective plan preflight. A digest identifies a draft, not an approval.
use crate::backend::{ExecutionBackend, LegacyCodexBackend, LIVE_OBJECTIVE_REQUIREMENTS};
use crate::config::{Config, Profile};
use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};
use tokio::process::Command;

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Plan {
    pub version: u32,
    pub title: String,
    pub repository: String,
    pub max_workers: usize,
    pub max_attempts: usize,
    pub timeout_secs: u64,
    pub tasks: Vec<PlanTask>,
}
#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct PlanTask {
    pub key: String,
    pub title: String,
    pub role: String,
    pub objective: String,
    pub acceptance: String,
    #[serde(default)]
    pub depends_on: Vec<String>,
}
fn valid_text(s: &str, limit: usize) -> bool {
    !s.trim().is_empty() && s.len() <= limit
}
pub fn validate(plan: &Plan, cfg: &Config, profile: &Profile) -> Result<Vec<String>> {
    if plan.version != 1
        || !valid_text(&plan.title, 200)
        || Path::new(&plan.repository) != cfg.project.repo
        || !(1..=cfg.budget.max_concurrent_agents).contains(&plan.max_workers)
        || !(1..=5).contains(&plan.max_attempts)
        || !(1..=86400).contains(&plan.timeout_secs)
        || plan.tasks.is_empty()
        || plan.tasks.len() > 64
    {
        bail!("invalid objective plan bounds or repository");
    }
    let mut by_key = BTreeMap::new();
    for t in &plan.tasks {
        if !valid_text(&t.key, 80)
            || !t
                .key
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
            || !valid_text(&t.title, 200)
            || !valid_text(&t.objective, 32000)
            || !valid_text(&t.acceptance, 16000)
            || !profile.roles.contains(&t.role)
            || profile.approval_roles.contains(&t.role)
            || !profile.verification_available(&t.role)
        {
            bail!("invalid task or unavailable role verification: {}", t.key);
        }
        if by_key.insert(t.key.clone(), t).is_some() {
            bail!("duplicate task key");
        }
    }
    for t in &plan.tasks {
        let mut seen = BTreeSet::new();
        for dep in &t.depends_on {
            if !by_key.contains_key(dep) || !seen.insert(dep) {
                bail!("invalid dependency for {}", t.key);
            }
        }
    }
    let mut ordered = Vec::new();
    let mut done = BTreeSet::new();
    while ordered.len() < by_key.len() {
        let next: Vec<String> = by_key
            .iter()
            .filter(|(k, t)| !done.contains(*k) && t.depends_on.iter().all(|d| done.contains(d)))
            .map(|(k, _)| k.clone())
            .collect();
        if next.is_empty() {
            bail!("dependency cycle");
        }
        for key in next {
            done.insert(key.clone());
            ordered.push(key);
        }
    }
    Ok(ordered)
}
async fn git(repo: &Path, args: &[&str]) -> Result<String> {
    let out = Command::new("git")
        .arg("-C")
        .arg(repo)
        .args(args)
        .output()
        .await
        .context("running git read-only preflight")?;
    if !out.status.success() {
        bail!("git preflight failed");
    }
    Ok(String::from_utf8(out.stdout)?.trim().to_owned())
}
pub async fn check(
    path: &Path,
    config_path: &Path,
    cfg: &Config,
    profile: &Profile,
    contract: &str,
) -> Result<Value> {
    let bytes = std::fs::read(path).context("reading objective plan")?;
    if bytes.len() > 1_000_000 {
        bail!("plan too large");
    }
    let plan: Plan = serde_json::from_slice(&bytes).context("invalid objective plan JSON")?;
    let order = validate(&plan, cfg, profile)?;
    let repo = cfg
        .project
        .repo
        .canonicalize()
        .context("repository unavailable")?;
    let top = git(&repo, &["rev-parse", "--show-toplevel"]).await?;
    if Path::new(&top).canonicalize()? != repo {
        bail!("configured path must be the Git repository root");
    }
    let revision = git(&repo, &["rev-parse", "--verify", "HEAD"]).await?;
    let security_preflight = LegacyCodexBackend
        .require_security(LIVE_OBJECTIVE_REQUIREMENTS)
        .err()
        .map(|error| error.to_string());
    let coverage: Vec<Value> = plan
        .tasks
        .iter()
        .map(|task| {
            let gates: Vec<&str> = profile
                .gates
                .iter()
                .filter(|g| {
                    g.when_exists.is_none() && (g.roles.is_empty() || g.roles.contains(&task.role))
                })
                .map(|g| g.name.as_str())
                .collect();
            json!({"task":task.key,"role":task.role,"unconditional_gates":gates,
            "initial_tier":crate::config::route(profile,&task.role,0,false)})
        })
        .collect();
    let mut hash = Sha256::new();
    for part in [
        bytes,
        std::fs::read(config_path)?,
        std::fs::read(&cfg.project.profile)?,
        contract.as_bytes().to_vec(),
        revision.as_bytes().to_vec(),
    ] {
        hash.update((part.len() as u64).to_be_bytes());
        hash.update(part);
    }
    Ok(json!({
        "version":1, "plan_valid":true, "execution_ready":false,
        "authority":"draft_only", "draft_digest":format!("{:x}",hash.finalize()),
        "repository":repo, "git_head":revision, "task_order":order,
        "provider":cfg.provider.mode, "profile":profile.name,
        "profile_mock_only":profile.mock_only, "manifest_required":profile.manifest_required,
        "backend_security_preflight_error":security_preflight,
        "review_rounds":profile.review_rounds, "verification_coverage":coverage,
        "blockers":[
            "No protected operator authorization or revocation channel",
            "Legacy Codex has no verified worker/control-plane containment capability",
            "No authenticated execution evidence bound to an immutable full-tree snapshot",
            "Host verification gates and integration require separately reviewed authority"
        ],
        "limits":"Git HEAD does not bind uncommitted or untracked files. No worker, gate, or approval was started."
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn fixture() -> (Plan, Config, Profile) {
        let cfg: Config = toml::from_str(include_str!("../../../config/factory.toml")).unwrap();
        let profile: Profile = toml::from_str(
            "name='test'\ncontract='test'\nroles=['native']\napproval_roles=['human']",
        )
        .unwrap();
        let plan: Plan = serde_json::from_value(json!({"version":1,"title":"Test","repository":cfg.project.repo,
            "max_workers":2,"max_attempts":2,"timeout_secs":60,"tasks":[
                {"key":"a","title":"A","role":"native","objective":"Do A","acceptance":"Test A"},
                {"key":"b","title":"B","role":"native","objective":"Do B","acceptance":"Test B","depends_on":["a"]}
            ]})).unwrap();
        (plan, cfg, profile)
    }
    #[test]
    fn validates_graph_and_rejects_cycles_and_privileges() {
        let (mut p, c, profile) = fixture();
        assert_eq!(validate(&p, &c, &profile).unwrap(), vec!["a", "b"]);
        p.tasks[0].depends_on.push("b".into());
        assert!(validate(&p, &c, &profile).is_err());
        p.tasks[0].depends_on.clear();
        p.tasks[1].role = "human".into();
        assert!(validate(&p, &c, &profile).is_err());
        p.tasks[1].role = "native".into();
        p.tasks[1].depends_on.push("missing".into());
        assert!(validate(&p, &c, &profile).is_err());
    }
    #[test]
    fn rejects_scope_and_unbounded_work() {
        let (mut p, c, profile) = fixture();
        p.repository = "/outside".into();
        assert!(validate(&p, &c, &profile).is_err());
        p.repository = c.project.repo.to_string_lossy().into_owned();
        p.max_workers = 17;
        assert!(validate(&p, &c, &profile).is_err());
    }
}
