//! Content correlation for orchestration. Hashes do not establish trust or identity.
use crate::{
    config::{Config, Profile},
    db::Task,
};
use anyhow::{bail, ensure, Context, Result};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    process::Command,
};

pub fn digest(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}
fn json_digest(value: &impl Serialize) -> Result<String> {
    Ok(digest(&serde_json::to_vec(value)?))
}
fn revision(root: &Path, fallback: &str) -> Result<String> {
    if root.join(".git").exists() {
        let out = Command::new("git")
            .args(["rev-parse", "--verify", "HEAD"])
            .current_dir(root)
            .output()
            .context("reading Git revision")?;
        ensure!(out.status.success(), "cannot validate Git revision");
        let head = String::from_utf8(out.stdout)?.trim().to_owned();
        ensure!(
            head.len() == 40 && head.bytes().all(|b| b.is_ascii_hexdigit()),
            "invalid Git revision"
        );
        Ok(format!("git:{head}"))
    } else {
        Ok(format!("declared-input-snapshot:{fallback}"))
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Manifest {
    pub version: u32,
    pub project_revision: String,
    pub graph_digest: String,
    pub queued_graph_digest: String,
    pub profile_digest: String,
    pub config_digest: String,
    pub guard_revision: String,
    pub skills: BTreeMap<String, String>,
    pub documents: BTreeMap<String, String>,
    pub verification_policy_version: String,
    pub verification_policy_digest: String,
}
impl Manifest {
    pub fn digest(&self) -> Result<String> {
        json_digest(self)
    }
}

#[derive(Clone)]
pub struct ContextFiles {
    snapshot_dir: PathBuf,
    config: PathBuf,
    profile: PathBuf,
    project: PathBuf,
    graph: PathBuf,
    guard: PathBuf,
    skills: BTreeMap<String, PathBuf>,
    policy: String,
    pinned: Option<String>,
}
impl ContextFiles {
    pub fn new(
        root: &Path,
        config: &Path,
        cfg: &Config,
        profile: &Profile,
        state: &Path,
    ) -> Result<Option<Self>> {
        if !profile.manifest_required {
            return Ok(None);
        }
        let graph = cfg
            .project
            .manifest_graph
            .as_ref()
            .context("manifest graph is required")?;
        let guard = profile
            .guard_repository
            .as_ref()
            .context("Guard repository is required")?;
        let policy = profile
            .verification_policy_version
            .clone()
            .context("verification policy version is required")?;
        ensure!(
            !policy.trim().is_empty(),
            "empty verification policy version"
        );
        let mut ctx = Self {
            snapshot_dir: state.join("input-snapshots"),
            config: root.join(config),
            profile: cfg.project.profile.clone(),
            project: cfg.project.repo.clone(),
            graph: cfg.project.repo.join(graph),
            guard: root.join(guard),
            skills: profile
                .workflow_sources
                .iter()
                .map(|(k, p)| (k.clone(), root.join(p)))
                .collect(),
            policy,
            pinned: None,
        };
        let guard_root = ctx
            .guard
            .canonicalize()
            .context("Guard repository missing")?;
        for path in ctx.skills.values() {
            ensure!(
                path.canonicalize()?.starts_with(&guard_root),
                "skill outside Guard repository"
            );
        }
        for (name, path) in &ctx.skills {
            ensure!(
                profile.workflow_text.get(name).map(|s| s.as_bytes())
                    == Some(Self::read(path)?.as_slice()),
                "loaded skill changed during startup"
            );
        }
        ensure!(!ctx.skills.is_empty(), "manifest requires selected skills");
        ctx.pinned = Some(ctx.pinned_digest(profile)?);
        Ok(Some(ctx))
    }
    fn read(path: &Path) -> Result<Vec<u8>> {
        let meta =
            std::fs::metadata(path).with_context(|| format!("missing input {}", path.display()))?;
        ensure!(
            meta.is_file() && meta.len() <= 4 * 1024 * 1024,
            "invalid or oversized input {}",
            path.display()
        );
        let bytes = std::fs::read(path)?;
        ensure!(
            bytes.len() <= 4 * 1024 * 1024,
            "input grew beyond size limit"
        );
        Ok(bytes)
    }
    fn snapshot(&self, bytes: &[u8]) -> Result<String> {
        use std::{
            io::Write,
            sync::atomic::{AtomicU64, Ordering},
        };
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let hash = digest(bytes);
        let mut dir = std::fs::DirBuilder::new();
        dir.recursive(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            dir.mode(0o700);
        }
        dir.create(&self.snapshot_dir)?;
        let path = self.snapshot_dir.join(&hash);
        if path.exists() {
            ensure!(
                digest(&Self::read(&path)?) == hash,
                "snapshot content mismatch"
            );
            return Ok(hash);
        }
        let temp = self.snapshot_dir.join(format!(
            ".tmp-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o400);
        }
        let mut file = options.open(&temp)?;
        let result = (|| -> Result<()> {
            file.write_all(bytes)?;
            file.sync_all()?;
            match std::fs::hard_link(&temp, &path) {
                Ok(()) => Ok(()),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                    ensure!(
                        digest(&Self::read(&path)?) == hash,
                        "snapshot content mismatch"
                    );
                    Ok(())
                }
                Err(e) => Err(e.into()),
            }
        })();
        let _ = std::fs::remove_file(temp);
        result?;
        Ok(hash)
    }
    fn pinned_digest(&self, profile: &Profile) -> Result<String> {
        let skills: BTreeMap<_, _> = self
            .skills
            .iter()
            .map(|(k, p)| Ok((k.clone(), digest(&Self::read(p)?))))
            .collect::<Result<_>>()?;
        let guard = revision(&self.guard, &json_digest(&skills)?)?;
        json_digest(&(
            digest(&Self::read(&self.config)?),
            digest(&Self::read(&self.profile)?),
            skills,
            guard,
            &self.policy,
            &profile
                .gates
                .iter()
                .map(|g| (&g.name, &g.roles, &g.program, &g.args, &g.when_exists))
                .collect::<Vec<_>>(),
        ))
    }
    pub fn capture(&self, profile: &Profile, tasks: &[Task]) -> Result<Manifest> {
        ensure!(
            self.pinned.as_ref() == Some(&self.pinned_digest(profile)?),
            "configuration or Guard changed; restart and review before continuing"
        );
        let graph_bytes = Self::read(&self.graph)?;
        self.snapshot(&graph_bytes)?;
        let graph: serde_json::Value = serde_json::from_slice(&graph_bytes)?;
        let entries = graph
            .get("tasks")
            .and_then(|v| v.as_array())
            .context("graph tasks missing")?;
        ensure!(
            !entries.is_empty() && entries.len() <= 1000,
            "invalid graph size"
        );
        // The queued graph must be the exact import of the reviewed source graph.
        ensure!(
            entries.len() == tasks.len(),
            "queued graph differs from source graph"
        );
        let mut ids = BTreeMap::new();
        let mut task_ids = std::collections::BTreeSet::new();
        for entry in entries {
            let title = entry
                .get("title")
                .and_then(|v| v.as_str())
                .context("missing title")?;
            let key = entry
                .get("key")
                .and_then(|v| v.as_str())
                .context("missing key")?;
            let task = tasks
                .iter()
                .find(|t| t.title == title)
                .context("task missing from queue")?;
            ensure!(task_ids.insert(task.id), "duplicate graph title");
            ensure!(
                ids.insert(key.to_owned(), task.id).is_none(),
                "duplicate graph key"
            );
        }
        for entry in entries {
            let title = entry["title"].as_str().context("missing title")?;
            let task = tasks
                .iter()
                .find(|t| t.title == title)
                .context("missing task")?;
            let mut objective = entry["objective"]
                .as_str()
                .context("missing objective")?
                .to_owned();
            for (field, label) in [
                ("inputs", "Inputs"),
                ("workflows", "Workflows"),
                ("deliverables", "Deliverables"),
                ("verification", "Verification"),
                ("out_of_scope", "Out Of Scope"),
            ] {
                let values = entry[field].as_array().context("missing graph field")?;
                objective.push_str(&format!("\n\n{label}\n"));
                objective.push_str(
                    &values
                        .iter()
                        .map(|v| {
                            v.as_str()
                                .map(|s| format!("- {s}"))
                                .context("invalid graph field")
                        })
                        .collect::<Result<Vec<_>>>()?
                        .join("\n"),
                );
            }
            objective.push_str(&format!(
                "\nResource preference: {}",
                entry["resource"].as_str().context("missing resource")?
            ));
            let deps = entry["depends_on"]
                .as_array()
                .context("missing dependencies")?
                .iter()
                .map(|v| {
                    ids.get(v.as_str().context("invalid dependency")?)
                        .copied()
                        .context("unknown dependency")
                })
                .collect::<Result<Vec<_>>>()?;
            ensure!(
                task.role == entry["role"].as_str().unwrap_or("")
                    && task.acceptance == entry["acceptance"].as_str().unwrap_or("")
                    && task.priority == entry["priority"].as_i64().unwrap_or(1)
                    && task.objective == objective
                    && task.dependencies == deps,
                "queued task differs from source graph"
            );
        }
        let project = self.project.canonicalize()?;
        let mut documents = BTreeMap::new();
        let mut total_bytes = 0usize;
        for task in entries {
            let inputs = task
                .get("inputs")
                .and_then(|v| v.as_array())
                .context("graph inputs missing")?;
            for input in inputs {
                let name = input.as_str().context("invalid input path")?;
                let path = project
                    .join(name)
                    .canonicalize()
                    .context("missing task input")?;
                ensure!(path.starts_with(&project), "task input outside project");
                if !documents.contains_key(name) {
                    ensure!(documents.len() < 256, "too many input documents");
                    let bytes = Self::read(&path)?;
                    total_bytes += bytes.len();
                    ensure!(
                        total_bytes <= 32 * 1024 * 1024,
                        "input snapshot exceeds size limit"
                    );
                    documents.insert(name.to_owned(), self.snapshot(&bytes)?);
                }
            }
        }
        let skills: BTreeMap<_, _> = self
            .skills
            .iter()
            .map(|(k, p)| Ok((k.clone(), self.snapshot(&Self::read(p)?)?)))
            .collect::<Result<_>>()?;
        let mut graph_tasks: Vec<_> = tasks
            .iter()
            .map(|t| {
                (
                    t.id,
                    &t.title,
                    &t.role,
                    &t.objective,
                    &t.acceptance,
                    t.priority,
                    &t.dependencies,
                )
            })
            .collect();
        graph_tasks.sort_by_key(|t| t.0);
        let graph_digest = digest(&graph_bytes);
        let snapshot = json_digest(&(&graph_digest, &documents))?;
        if documents.is_empty() {
            bail!("manifest has no project documents");
        }
        let manifest = Manifest {
            version: 1,
            project_revision: revision(&project, &snapshot)?,
            graph_digest,
            queued_graph_digest: json_digest(&graph_tasks)?,
            profile_digest: digest(&Self::read(&self.profile)?),
            config_digest: digest(&Self::read(&self.config)?),
            guard_revision: revision(&self.guard, &json_digest(&skills)?)?,
            skills,
            documents,
            verification_policy_version: self.policy.clone(),
            verification_policy_digest: self.pinned.clone().context("missing pin")?,
        };
        self.snapshot(&serde_json::to_vec(&manifest)?)?;
        Ok(manifest)
    }
}

/// Conservative best-effort filtering. Structured evidence never includes raw logs.
pub fn redact(text: &str) -> String {
    let lower = text.to_ascii_lowercase();
    if [
        "password",
        "passwd",
        "token=",
        "api_key",
        "api-key",
        "authorization",
        "bearer ",
        "private key",
        "begin openssh",
        "sk-",
        "ghp_",
        "github_pat_",
        "secret=",
        "cookie:",
    ]
    .iter()
    .any(|marker| lower.contains(marker))
    {
        return "[redacted sensitive content]".into();
    }
    text.chars().take(2000).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn changed_inputs_invalidate_manifest() {
        let root = std::env::temp_dir().join(format!("forge-manifest-test-{}", std::process::id()));
        std::fs::create_dir_all(root.join("guard")).unwrap();
        for name in ["config", "profile", "skill", "doc"] {
            std::fs::write(root.join(name), name).unwrap();
        }
        let graph = serde_json::json!({"tasks":[{"key":"a","title":"A","role":"qa",
            "objective":"Read","acceptance":"Report","priority":1,"depends_on":[],
            "inputs":["doc"],"workflows":["verify"],"deliverables":["Report"],
            "verification":["Check"],"out_of_scope":["Writes"],"resource":"luna"}]});
        std::fs::write(root.join("graph"), serde_json::to_vec(&graph).unwrap()).unwrap();
        let factory = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let (_, profile, _) =
            crate::config::load(&factory, Path::new("config/factory.toml")).unwrap();
        let mut ctx = ContextFiles {
            snapshot_dir: root.join("snapshots"),
            config: root.join("config"),
            profile: root.join("profile"),
            project: root.clone(),
            graph: root.join("graph"),
            guard: root.join("guard"),
            skills: BTreeMap::from([("verify".into(), root.join("skill"))]),
            policy: "v1".into(),
            pinned: None,
        };
        ctx.pinned = Some(ctx.pinned_digest(&profile).unwrap());
        let task = Task { id:1, title:"A".into(), role:"qa".into(),
            objective:"Read\n\nInputs\n- doc\n\nWorkflows\n- verify\n\nDeliverables\n- Report\n\nVerification\n- Check\n\nOut Of Scope\n- Writes\nResource preference: luna".into(),
            acceptance:"Report".into(), priority:1, dependencies:vec![], status:"queued".into(),
            attempts:0, model:None, thread_id:None, worktree:None, branch:None, summary:None };
        let initial = ctx
            .capture(&profile, std::slice::from_ref(&task))
            .unwrap()
            .digest()
            .unwrap();
        std::fs::write(root.join("doc"), "changed").unwrap();
        assert_ne!(
            initial,
            ctx.capture(&profile, std::slice::from_ref(&task))
                .unwrap()
                .digest()
                .unwrap()
        );
        std::fs::write(root.join("doc"), "doc").unwrap();
        std::fs::write(root.join("skill"), "changed").unwrap();
        assert!(ctx.capture(&profile, std::slice::from_ref(&task)).is_err());
        std::fs::write(root.join("skill"), "skill").unwrap();
        std::fs::write(root.join("profile"), "changed policy").unwrap();
        assert!(ctx.capture(&profile, std::slice::from_ref(&task)).is_err());
        std::fs::write(root.join("profile"), "profile").unwrap();
        std::fs::write(root.join("graph"), "{}").unwrap();
        assert!(ctx.capture(&profile, &[task]).is_err());
        std::fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn sensitive_text_is_redacted() {
        assert_eq!(
            redact("Authorization: Bearer test"),
            "[redacted sensitive content]"
        );
        assert_eq!(redact(&"x".repeat(5000)).len(), 2000);
    }
}
