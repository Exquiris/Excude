use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

#[derive(Clone, Debug, Deserialize)]
pub struct Config {
    pub server: Server,
    pub project: Project,
    pub provider: Provider,
    pub budget: Budget,
    pub mock: Mock,
}
#[derive(Clone, Debug, Deserialize)]
pub struct Server {
    pub port: u16,
}
#[derive(Clone, Debug, Deserialize)]
pub struct Project {
    pub name: String,
    pub repo: PathBuf,
    pub profile: PathBuf,
}
#[derive(Clone, Debug, Deserialize)]
pub struct Provider {
    pub mode: String,
    pub codex_binary: String,
    pub luna: String,
    pub sol: String,
    pub astra: String,
    pub reasoning_effort: String,
    pub timeout_secs: u64,
}
impl Provider {
    pub fn model(&self, tier: &str) -> &str {
        match tier {
            "astra" => &self.astra,
            "sol" => &self.sol,
            _ => &self.luna,
        }
    }
}
#[derive(Clone, Debug, Deserialize)]
pub struct Budget {
    pub monitor_interval_secs: u64,
    pub max_snapshot_age_secs: u64,
    pub max_concurrent_agents: usize,
    pub conservation_percent: u8,
    pub priority_only_percent: u8,
    pub checkpoint_percent: u8,
    pub pause_percent: u8,
    pub reserve_percent: u8,
    pub allow_paid_overage: bool,
    pub block_when_credits_present: bool,
}
#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct BudgetControls {
    pub max_concurrent_agents: usize,
    pub conservation_percent: u8,
    pub priority_only_percent: u8,
    pub checkpoint_percent: u8,
    pub pause_percent: u8,
    pub reserve_percent: u8,
}
impl BudgetControls {
    pub fn from_budget(b: &Budget) -> Self {
        Self {
            max_concurrent_agents: b.max_concurrent_agents,
            conservation_percent: b.conservation_percent,
            priority_only_percent: b.priority_only_percent,
            checkpoint_percent: b.checkpoint_percent,
            pause_percent: b.pause_percent,
            reserve_percent: b.reserve_percent,
        }
    }
    pub fn apply(&self, b: &mut Budget) -> Result<()> {
        if !(1..=16).contains(&self.max_concurrent_agents)
            || !(self.pause_percent <= self.checkpoint_percent
                && self.checkpoint_percent <= self.priority_only_percent
                && self.priority_only_percent <= self.conservation_percent
                && self.conservation_percent <= 100)
            || self.reserve_percent > 100
        {
            bail!("Use 1–16 workers and percentages from 0–100. Pause must be at or below checkpoint, checkpoint at or below priority-only, and priority-only at or below conservation.");
        }
        b.max_concurrent_agents = self.max_concurrent_agents;
        b.conservation_percent = self.conservation_percent;
        b.priority_only_percent = self.priority_only_percent;
        b.checkpoint_percent = self.checkpoint_percent;
        b.pause_percent = self.pause_percent;
        b.reserve_percent = self.reserve_percent;
        Ok(())
    }
}
#[derive(Clone, Debug, Deserialize)]
pub struct Mock {
    pub five_hour_remaining: u8,
    pub weekly_remaining: u8,
    pub task_duration_ms: u64,
}
#[derive(Clone, Debug, Deserialize)]
pub struct Profile {
    pub name: String,
    pub contract: PathBuf,
    pub roles: Vec<String>,
    #[serde(default)]
    pub gates: Vec<Gate>,
    /// Maximum builder/reviewer attempts before a human decision. Zero disables review.
    #[serde(default)]
    pub review_rounds: usize,
    /// Roles that receive a read-only research and brief preparation pass.
    #[serde(default)]
    pub preparation_roles: Vec<String>,
    #[serde(default)]
    pub route: BTreeMap<String, String>,
}
#[derive(Clone, Debug, Deserialize)]
pub struct Gate {
    pub name: String,
    #[serde(default)]
    pub roles: Vec<String>,
    pub program: String,
    #[serde(default)]
    pub args: Vec<String>,
    /// Run only when this project-relative file exists.
    #[serde(default)]
    pub when_exists: Option<PathBuf>,
}

pub fn load(root: &Path, path: &Path) -> Result<(Config, Profile, String)> {
    let mut cfg: Config = toml::from_str(&std::fs::read_to_string(root.join(path))?)
        .context("invalid factory configuration")?;
    cfg.project.repo = root.join(&cfg.project.repo);
    cfg.project.profile = root.join(&cfg.project.profile);
    let mut profile: Profile = toml::from_str(&std::fs::read_to_string(&cfg.project.profile)?)
        .context("invalid profile")?;
    profile.contract = root.join(&profile.contract);
    let contract = std::fs::read_to_string(&profile.contract)?;
    let b = &cfg.budget;
    if !matches!(cfg.provider.mode.as_str(), "mock" | "codex") {
        bail!("provider mode must be mock or codex");
    }
    if b.max_concurrent_agents == 0
        || b.max_concurrent_agents > 16
        || b.monitor_interval_secs == 0
        || b.max_snapshot_age_secs < b.monitor_interval_secs
        || cfg.provider.timeout_secs == 0
        || !(b.pause_percent <= b.checkpoint_percent
            && b.checkpoint_percent <= b.priority_only_percent
            && b.priority_only_percent <= b.conservation_percent
            && b.conservation_percent <= 100)
        || b.reserve_percent > 100
        || cfg.mock.five_hour_remaining > 100
        || cfg.mock.weekly_remaining > 100
    {
        bail!("invalid quota configuration");
    }
    if profile.review_rounds > 3 {
        bail!("review_rounds must be between 0 and 3");
    }
    if profile.roles.is_empty()
        || profile
            .route
            .values()
            .any(|x| !matches!(x.as_str(), "luna" | "sol" | "astra"))
    {
        bail!("invalid role or routing configuration");
    }
    Ok((cfg, profile, contract))
}
pub fn route(
    profile: &Profile,
    role: &str,
    attempt: usize,
    conservative: bool,
) -> Option<&'static str> {
    let tiers = ["luna", "luna", "sol", "sol", "astra"];
    let start = match profile.route.get(role).map(String::as_str) {
        Some("astra") => 4,
        Some("sol") => 2,
        _ => 0,
    };
    let index = start + attempt;
    let tier = *tiers.get(index)?;
    if conservative && tier != "luna" {
        None
    } else {
        Some(tier)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn escalation_is_bounded() {
        let p = Profile {
            name: "Game".into(),
            contract: "contract.md".into(),
            roles: vec!["planner".into(), "gameplay".into()],
            gates: vec![],
            review_rounds: 0,
            preparation_roles: vec![],
            route: BTreeMap::from([("planner".into(), "sol".into())]),
        };
        assert_eq!(
            (0..6)
                .map(|i| route(&p, "gameplay", i, false))
                .collect::<Vec<_>>(),
            vec![
                Some("luna"),
                Some("luna"),
                Some("sol"),
                Some("sol"),
                Some("astra"),
                None
            ]
        );
        assert_eq!(route(&p, "planner", 0, false), Some("sol"));
        assert_eq!(route(&p, "planner", 0, true), None);
    }
}
