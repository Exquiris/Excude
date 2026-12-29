//! One process, separate project databases and a shared dispatch ceiling.
use super::*;
use axum::{extract::Request, http::Uri, routing::any};
use std::{
    collections::{BTreeMap, HashSet},
    sync::atomic::{AtomicBool, Ordering},
};
use tokio::sync::{OwnedSemaphorePermit, Semaphore};
use tower::ServiceExt;

pub struct Capacity {
    slots: Arc<Semaphore>,
    limit: usize,
    paused: AtomicBool,
}
impl Capacity {
    pub fn new(limit: usize) -> Self {
        let limit = limit.clamp(1, 16);
        Self {
            slots: Arc::new(Semaphore::new(limit)),
            limit,
            paused: AtomicBool::new(false),
        }
    }
    pub fn paused(&self) -> bool {
        self.paused.load(Ordering::SeqCst)
    }
    pub fn acquire(&self) -> Result<OwnedSemaphorePermit> {
        anyhow::ensure!(!self.paused(), "factory dispatch is paused");
        self.slots
            .clone()
            .try_acquire_owned()
            .context("all factory worker slots are occupied")
    }
}

struct Project {
    app: App,
    router: Router,
    _lock: InstanceLock,
    name: String,
    priority: u8,
    archived: bool,
}
#[derive(Clone)]
pub struct Registry {
    projects: Arc<Mutex<BTreeMap<i64, Project>>>,
    _factory_lock: Option<Arc<InstanceLock>>,
    default: App,
    live: bool,
    projectless: bool,
    load_errors: Arc<Mutex<BTreeMap<i64, String>>>,
    changes: Arc<tokio::sync::Mutex<()>>,
}
impl Registry {
    pub async fn open(
        default: App,
        lock: InstanceLock,
        live: bool,
        projectless: bool,
    ) -> Result<Self> {
        {
            let conn = default.db.0.lock().unwrap();
            conn.execute_batch(
                "CREATE TABLE IF NOT EXISTS factory_projects (
                id INTEGER PRIMARY KEY AUTOINCREMENT, config TEXT NOT NULL UNIQUE,
                name TEXT NOT NULL, priority INTEGER NOT NULL DEFAULT 1,
                archived INTEGER NOT NULL DEFAULT 0,
                state_root TEXT, state_namespace TEXT)",
            )?;
            let columns = {
                let mut query = conn.prepare("PRAGMA table_info(factory_projects)")?;
                let rows = query
                    .query_map([], |row| row.get::<_, String>(1))?
                    .collect::<rusqlite::Result<HashSet<_>>>()?;
                rows
            };
            if !columns.contains("state_root") {
                conn.execute(
                    "ALTER TABLE factory_projects ADD COLUMN state_root TEXT",
                    [],
                )?;
            }
            if !columns.contains("state_namespace") {
                conn.execute(
                    "ALTER TABLE factory_projects ADD COLUMN state_namespace TEXT",
                    [],
                )?;
            }
            if !projectless {
                conn.execute(
                    "INSERT OR IGNORE INTO factory_projects(id,config,name) VALUES (1,?1,?2)",
                    rusqlite::params![
                        default
                            .root
                            .join(&default.config_path)
                            .canonicalize()?
                            .to_string_lossy(),
                        default.cfg.project.name
                    ],
                )?;
            }
        }
        let paused = default.db.setting("factory_paused")?.as_deref() == Some("true");
        default.capacity.paused.store(paused, Ordering::SeqCst);
        let (projects, factory_lock) = if projectless {
            (BTreeMap::new(), Some(Arc::new(lock)))
        } else {
            (
                BTreeMap::from([(
                    1,
                    Project {
                        app: default.clone(),
                        router: project_routes(default.clone()),
                        _lock: lock,
                        name: default.cfg.project.name.clone(),
                        priority: 1,
                        archived: false,
                    },
                )]),
                None,
            )
        };
        let registry = Self {
            projects: Arc::new(Mutex::new(projects)),
            _factory_lock: factory_lock,
            default,
            live,
            projectless,
            load_errors: Arc::new(Mutex::new(BTreeMap::new())),
            changes: Arc::new(tokio::sync::Mutex::new(())),
        };
        let rows = registry.rows()?;
        if !projectless {
            let default_path = registry
                .default
                .root
                .join(&registry.default.config_path)
                .canonicalize()?;
            anyhow::ensure!(
                rows.iter()
                    .any(|row| { row.0 == 1 && !row.4 && Path::new(&row.1) == default_path }),
                "default factory configuration does not match the saved registry"
            );
        }
        for (id, path, name, priority, archived, saved_state_root, saved_namespace) in rows {
            if !projectless && id == 1 {
                let mut projects = registry.projects.lock().unwrap();
                let p = projects.get_mut(&1).unwrap();
                p.name = name;
                p.priority = priority;
                p.archived = archived;
                continue;
            }
            // Archived entries retain their database and repository, but do not
            // open or execute until explicitly restored.
            if archived {
                continue;
            }
            let (cfg, _, _) = config::load(&registry.default.root, Path::new(&path))?;
            let repository = cfg
                .project
                .repo
                .canonicalize()
                .context("project repository does not exist")?;
            let (state_root, state_namespace) = match saved_state_root {
                Some(root) => (PathBuf::from(root), saved_namespace),
                None => {
                    let state = existing_namespaced_state(
                        &registry.default.root,
                        &cfg.provider.mode,
                        &repository,
                    )?;
                    let (root, namespace) = match state {
                        Some(namespace) => (registry.default.root.clone(), Some(namespace)),
                        None => (repository, cfg.project.state_namespace.clone()),
                    };
                    registry.default.db.0.lock().unwrap().execute(
                        "UPDATE factory_projects SET state_root=?2,state_namespace=?3 WHERE id=?1",
                        rusqlite::params![id, root.to_string_lossy(), namespace],
                    )?;
                    (root, namespace)
                }
            };
            match registry
                .load(&path, name, priority, state_root, state_namespace)
                .await
            {
                Ok(project) => {
                    registry.projects.lock().unwrap().insert(id, project);
                }
                Err(error) => {
                    let message = format!("{error:#}");
                    tracing::warn!(
                        project_id = id,
                        "Registered project could not be opened: {message}"
                    );
                    registry.load_errors.lock().unwrap().insert(id, message);
                }
            }
        }
        registry.start_monitor(registry.default.clone());
        let others: Vec<_> = registry
            .projects
            .lock()
            .unwrap()
            .iter()
            .filter(|(id, _)| **id != 1)
            .map(|(_, p)| p.app.clone())
            .collect();
        for app in others {
            registry.start_monitor(app);
        }
        let scheduler = registry.clone();
        tokio::spawn(async move {
            scheduler.schedule().await;
        });
        Ok(registry)
    }
    fn start_monitor(&self, app: App) {
        if self.live
            && app.cfg.provider.mode == "codex"
            && !Arc::ptr_eq(&app.quota, &self.default.quota)
        {
            return;
        }
        if app.cfg.provider.mode == "codex" && app.config_path != self.default.config_path {
            return;
        }
        tokio::spawn(async move {
            monitor_quota(app).await;
        });
    }
    fn rows(
        &self,
    ) -> Result<
        Vec<(
            i64,
            String,
            String,
            u8,
            bool,
            Option<String>,
            Option<String>,
        )>,
    > {
        let conn = self.default.db.0.lock().unwrap();
        let mut q = conn.prepare(
            "SELECT id,config,name,priority,archived,state_root,state_namespace
             FROM factory_projects ORDER BY id",
        )?;
        let rows = q.query_map([], |r| {
            Ok((
                r.get(0)?,
                r.get(1)?,
                r.get(2)?,
                r.get(3)?,
                r.get(4)?,
                r.get(5)?,
                r.get(6)?,
            ))
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }
    async fn load(
        &self,
        path: &str,
        name: String,
        priority: u8,
        state_root: PathBuf,
        state_namespace: Option<String>,
    ) -> Result<Project> {
        let (mut cfg, profile, contract) = config::load(&self.default.root, Path::new(path))?;
        anyhow::ensure!(
            cfg.provider.mode == self.default.cfg.provider.mode,
            "project config uses provider.mode='{}', but this factory uses provider.mode='{}'. Projects in one factory must use the same provider mode; update the project's factory config or run it in a separate factory",
            cfg.provider.mode,
            self.default.cfg.provider.mode
        );
        anyhow::ensure!(
            cfg.provider.codex_binary == self.default.cfg.provider.codex_binary,
            "projects must use the factory Codex executable"
        );
        let repo = cfg
            .project
            .repo
            .canonicalize()
            .context("project repository does not exist")?;
        for p in self.projects.lock().unwrap().values() {
            anyhow::ensure!(
                p.app.cfg.project.repo.canonicalize().ok().as_ref() != Some(&repo),
                "repository is already registered"
            );
        }
        cfg.server.port = self.default.cfg.server.port;
        let (mut app, lock) = open_project(
            self.default.root.clone(),
            PathBuf::from(path),
            cfg,
            profile,
            contract,
            self.live,
            true,
            state_namespace,
            self.default.capacity.clone(),
            Some(state_root),
        )
        .await?;
        if app.cfg.provider.mode == "codex" {
            app.quota = self.default.quota.clone();
        }
        // Restored and newly registered projects require an explicit resume.
        app.db.set_setting("project_archived", None)?;
        app.db.set_paused(true)?;
        let router = project_routes(app.clone());
        Ok(Project {
            app,
            router,
            _lock: lock,
            name,
            priority,
            archived: false,
        })
    }
    pub fn pause_all_for_shutdown(&self) {
        self.default.capacity.paused.store(true, Ordering::SeqCst);
        for p in self.projects.lock().unwrap().values() {
            let _ = p.app.db.set_paused(true);
        }
    }
    async fn schedule(&self) {
        let mut cursor = 0usize;
        loop {
            let queue: Vec<App> = {
                let projects = self.projects.lock().unwrap();
                let mut queue = Vec::new();
                for p in projects.values().filter(|p| !p.archived) {
                    for _ in 0..p.priority {
                        queue.push(p.app.clone());
                    }
                }
                queue
            };
            if !queue.is_empty() && !self.default.capacity.paused() {
                let mut idle = 0;
                while idle < queue.len() && self.default.capacity.slots.available_permits() > 0 {
                    let app = &queue[cursor % queue.len()];
                    cursor = cursor.wrapping_add(1);
                    match dispatch_once(app) {
                        Ok(true) => idle = 0,
                        Ok(false) => idle += 1,
                        Err(e) => {
                            tracing::warn!("project scheduler: {e:#}");
                            idle += 1;
                        }
                    }
                }
            }
            sleep(Duration::from_secs(1)).await;
        }
    }
    fn overview(&self) -> Result<Value> {
        let rows = self.rows()?;
        let projects = self.projects.lock().unwrap();
        let mut output = Vec::new();
        let mut activity = Vec::new();
        for (id, path, name, priority, archived, _, _) in rows {
            let mut item =
                json!({"id":id,"name":name,"config":path,"priority":priority,"archived":archived});
            if let Some(p) = projects.get(&id) {
                item["available"] = json!(true);
                let tasks = p.app.db.list()?;
                let count = |status: &str| tasks.iter().filter(|t| t.status == status).count();
                item["repository"] = json!(p.app.cfg.project.repo);
                item["profile"] = json!(p.app.profile.name);
                item["paused"] = json!(p.app.db.paused()?);
                item["running"] = json!(count("running"));
                item["completed"] = json!(count("completed"));
                item["pending"] = json!(count("queued"));
                let mut work_items = observability::project_work(&p.app.db, &tasks)?;
                let specs = p.app.db.feature_specs()?;
                for work in work_items.as_array_mut().unwrap() {
                    let id = work["id"].as_i64().unwrap();
                    work["decision_required"] = json!(
                        work["status"] == "review"
                            || (work["status"] == "blocked"
                                && specs
                                    .get(&id)
                                    .is_some_and(|s| !s.approved && s.brief.is_some()))
                    );
                }
                item["work_items"] = work_items;
                item["current_work"] = json!(tasks
                    .iter()
                    .filter(|task| task.status == "running")
                    .map(|task| json!({"id":task.id,"title":task.title,"role":task.role}))
                    .collect::<Vec<_>>());
                item["decisions"] = json!(
                    count("review")
                        + p.app
                            .db
                            .feature_specs()?
                            .iter()
                            .filter(|(id, s)| !s.approved
                                && s.brief.is_some()
                                && tasks.iter().any(|t| t.id == **id && t.status == "blocked"))
                            .count()
                );
                item["blocked"] = json!(count("blocked") + count("failed") + count("interrupted"));
                let features = p.app.db.feature_specs()?;
                item["features"] = json!(features.len());
                item["active_objectives"] = json!(
                    tasks
                        .iter()
                        .filter(|t| features.contains_key(&t.id)
                            && !["completed", "cancelled", "failed"].contains(&t.status.as_str()))
                        .count()
                        + p.app.db.objectives()?["objectives"]
                            .as_array()
                            .map_or(0, |items| items
                                .iter()
                                .filter(|o| !matches!(
                                    o["status"].as_str(),
                                    Some("completed" | "cancelled")
                                ))
                                .count())
                );
                let quota = p.app.quota.lock().unwrap().clone();
                let policy = quota::decision(&quota, &p.app.budget.lock().unwrap(), quota::now());
                item["quota"] = json!({"source":quota.source,"blocked":quota.blocked,"error":quota.error.is_some(),"dispatch_blocked":policy.limit == 0,"reason":policy.reason,"windows":quota.windows});
                item["worker_limit"] = json!(p.app.budget.lock().unwrap().max_concurrent_agents);
                // Repeated state observations refresh one visible entry. Execution
                // events remain chronological and are never collapsed with each other.
                let mut recent = Vec::new();
                let mut latest_state = HashSet::new();
                for event in p.app.db.events(None)? {
                    let Some((stage, outcome)) = observability::classify(&event.message) else {
                        continue;
                    };
                    let state_key = match (stage, outcome) {
                        ("factory", "paused" | "resumed")
                        | ("provider", "quota exhausted or unavailable" | "available") => {
                            Some((stage, outcome))
                        }
                        _ => None,
                    };
                    if state_key.is_some_and(|key| !latest_state.insert(key)) {
                        continue;
                    }
                    recent.push(json!({"at":event.created_at,"task_id":event.task_id,"stage":stage,"outcome":outcome,"project_id":id,"project_name":name}));
                    if recent.len() == 10 {
                        break;
                    }
                }
                activity.extend(recent.iter().cloned());
                item["activity"] = json!(recent);
            } else if let Some(error) = self.load_errors.lock().unwrap().get(&id) {
                item["available"] = json!(false);
                item["error"] = json!(error);
            }
            output.push(item);
        }
        activity.sort_by(|a, b| b["at"].as_str().cmp(&a["at"].as_str()));
        activity.truncate(30);
        Ok(json!({
            "projects":output,
            "activity":activity,
            "paused":self.default.capacity.paused(),
            "provider_mode":self.default.cfg.provider.mode,
            "worker_limit":self.default.capacity.limit,
            "running_workers":self.default.capacity.limit-self.default.capacity.slots.available_permits(),
            "default_project_id":if self.projectless { Value::Null } else { json!(1) }
        }))
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Register {
    root: String,
    name: Option<String>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Update {
    name: Option<String>,
    priority: Option<u8>,
    worker_limit: Option<usize>,
    paused: Option<bool>,
    archived: Option<bool>,
}
fn valid_name(name: &str) -> bool {
    !name.trim().is_empty() && name.chars().count() <= 100
}

fn worktree_uses_repository(worktree: &Path, repository: &Path) -> bool {
    let Ok(git_file) = std::fs::read_to_string(worktree.join(".git")) else {
        return false;
    };
    let Some(git_directory) = git_file.trim().strip_prefix("gitdir:") else {
        return false;
    };
    let git_directory = PathBuf::from(git_directory.trim());
    let git_directory = if git_directory.is_absolute() {
        git_directory
    } else {
        worktree.join(git_directory)
    };
    let Ok(git_directory) = git_directory.canonicalize() else {
        return false;
    };
    let Ok(worktrees_directory) = repository.join(".git/worktrees").canonicalize() else {
        return false;
    };
    git_directory.starts_with(worktrees_directory)
}

fn existing_namespaced_state(
    factory_root: &Path,
    provider_mode: &str,
    repository: &Path,
) -> Result<Option<String>> {
    let state_root = factory_root.join(".factory").join(provider_mode);
    let entries = match std::fs::read_dir(&state_root) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error).context("reading factory project state directories"),
    };
    let mut namespaces = Vec::new();
    for entry in entries {
        let entry = entry?;
        if !entry.file_type()?.is_dir() {
            continue;
        }
        let database = entry.path().join("factory.db");
        if !database.is_file() {
            continue;
        }
        let connection = match rusqlite::Connection::open_with_flags(
            &database,
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
        ) {
            Ok(connection) => connection,
            Err(_) => continue,
        };
        let worktrees = match connection
            .prepare("SELECT worktree FROM tasks WHERE worktree IS NOT NULL AND worktree != ''")
        {
            Ok(mut query) => query
                .query_map([], |row| row.get::<_, String>(0))?
                .collect::<rusqlite::Result<Vec<_>>>()?,
            Err(_) => continue,
        };
        if worktrees
            .iter()
            .any(|worktree| worktree_uses_repository(Path::new(worktree), repository))
        {
            let namespace = entry
                .file_name()
                .into_string()
                .map_err(|_| anyhow::anyhow!("factory state namespace is not valid UTF-8"))?;
            namespaces.push(namespace);
        }
    }
    namespaces.sort();
    anyhow::ensure!(
        namespaces.len() <= 1,
        "multiple existing project state directories match {}; resolve the duplicate state before registering it",
        repository.display()
    );
    Ok(namespaces.pop())
}

fn discovered_project_config(project_root: &Path) -> Option<PathBuf> {
    [
        project_root.join(".excude/factory.toml"),
        project_root.join("config/factory.toml"),
    ]
    .into_iter()
    .find(|path| path.is_file())
}

fn resolve_config_reference(
    reference: &str,
    config_directory: &Path,
    project_root: &Path,
    factory_root: &Path,
) -> Result<PathBuf> {
    let path = PathBuf::from(reference);
    if path.is_absolute() {
        return path
            .canonicalize()
            .with_context(|| format!("configuration input does not exist: {}", path.display()));
    }
    [
        config_directory.join(&path),
        project_root.join(&path),
        factory_root.join(&path),
    ]
    .into_iter()
    .find(|candidate| candidate.is_file())
    .with_context(|| format!("configuration input does not exist: {reference}"))?
    .canonicalize()
    .context("canonicalizing project configuration input")
}

fn materialize_project_config(
    reg: &Registry,
    project_id: i64,
    project_root: &Path,
    display_name: &str,
    source_config: &Path,
    project_config_found: bool,
) -> Result<PathBuf> {
    let source = std::fs::read_to_string(source_config)
        .with_context(|| format!("reading factory config {}", source_config.display()))?;
    let mut config: toml::Value = toml::from_str(&source).context("invalid factory config")?;
    let project = config
        .get_mut("project")
        .and_then(toml::Value::as_table_mut)
        .context("factory config has no [project] table")?;
    let profile_reference = project
        .get("profile")
        .and_then(toml::Value::as_str)
        .context("factory config has no project.profile")?;
    let profile_path = resolve_config_reference(
        profile_reference,
        source_config
            .parent()
            .context("factory config has no parent")?,
        project_root,
        &reg.default.root,
    )?;
    let mut profile: toml::Value = toml::from_str(
        &std::fs::read_to_string(&profile_path)
            .with_context(|| format!("reading project profile {}", profile_path.display()))?,
    )
    .context("invalid project profile")?;
    let profile_table = profile
        .as_table_mut()
        .context("project profile must be a TOML table")?;
    for key in ["contract", "guard_repository"] {
        if let Some(reference) = profile_table.get(key).and_then(toml::Value::as_str) {
            let resolved = resolve_config_reference(
                reference,
                profile_path
                    .parent()
                    .context("project profile has no parent")?,
                project_root,
                &reg.default.root,
            )?;
            profile_table.insert(
                key.to_owned(),
                toml::Value::String(resolved.to_string_lossy().into_owned()),
            );
        }
    }
    if let Some(workflow_sources) = profile_table
        .get_mut("workflow_sources")
        .and_then(toml::Value::as_table_mut)
    {
        for (name, value) in workflow_sources {
            let Some(reference) = value.as_str() else {
                bail!("workflow source {name} must be a path string");
            };
            let resolved = resolve_config_reference(
                reference,
                profile_path
                    .parent()
                    .context("project profile has no parent")?,
                project_root,
                &reg.default.root,
            )?;
            *value = toml::Value::String(resolved.to_string_lossy().into_owned());
        }
    }

    let config_directory = reg.default.state_dir.join("project-configs");
    std::fs::create_dir_all(&config_directory)?;
    let saved_profile = config_directory.join(format!("project-{project_id}-profile.toml"));
    std::fs::write(&saved_profile, toml::to_string_pretty(&profile)?)?;
    project.insert(
        "name".to_owned(),
        toml::Value::String(display_name.to_owned()),
    );
    project.insert(
        "repo".to_owned(),
        toml::Value::String(project_root.to_string_lossy().into_owned()),
    );
    project.insert(
        "profile".to_owned(),
        toml::Value::String(saved_profile.to_string_lossy().into_owned()),
    );
    if !project_config_found {
        // The factory's own state namespace belongs to the factory host. A project
        // created from defaults should use its normal per-repository state path.
        project.remove("state_namespace");
    }
    let saved_config = config_directory.join(format!("project-{project_id}.toml"));
    std::fs::write(&saved_config, toml::to_string_pretty(&config)?)?;
    Ok(saved_config)
}

async fn overview(State(reg): State<Registry>, headers: HeaderMap) -> ApiResult<Json<Value>> {
    local_mutation(&headers, reg.default.cfg.server.port)?;
    Ok(Json(reg.overview()?))
}
macro_rules! api_ensure {
    ($condition:expr, $message:literal $(,)?) => {
        if !$condition {
            return Err(anyhow::anyhow!($message).into());
        }
    };
}
async fn register(
    State(reg): State<Registry>,
    headers: HeaderMap,
    Json(input): Json<Register>,
) -> ApiResult<Json<Value>> {
    local_mutation(&headers, reg.default.cfg.server.port)?;
    let _change = reg.changes.lock().await;
    let requested_root = PathBuf::from(&input.root);
    let requested_root = if requested_root.is_absolute() {
        requested_root
    } else {
        reg.default.root.join(requested_root)
    };
    let project_root = requested_root
        .canonicalize()
        .with_context(|| format!("project root does not exist: {}", requested_root.display()))?;
    api_ensure!(project_root.is_dir(), "project root must be a directory");
    let found_config = discovered_project_config(&project_root);
    let source_config = found_config
        .clone()
        .unwrap_or_else(|| reg.default.root.join(&reg.default.config_path));
    let source_value: toml::Value = toml::from_str(&std::fs::read_to_string(&source_config)?)
        .context("invalid factory config")?;
    let config_name = source_value
        .get("project")
        .and_then(|project| project.get("name"))
        .and_then(toml::Value::as_str);
    let directory_name = project_root
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("Project");
    let name = input.name.unwrap_or_else(|| {
        if found_config.is_some() {
            config_name.unwrap_or(directory_name).to_owned()
        } else {
            directory_name.to_owned()
        }
    });
    api_ensure!(valid_name(&name), "invalid project name");
    for (_, path, _, _, _, _, _) in reg.rows()? {
        let (existing, _, _) = config::load(&reg.default.root, Path::new(&path))?;
        api_ensure!(
            existing.project.repo.canonicalize().ok().as_ref() != Some(&project_root),
            "repository is already registered"
        );
    }
    let id = reg.rows()?.iter().map(|row| row.0).max().unwrap_or(0) + 1;
    let path = materialize_project_config(
        &reg,
        id,
        &project_root,
        &name,
        &source_config,
        found_config.is_some(),
    )?;
    let (cfg, _, _) = config::load(&reg.default.root, &path)?;
    api_ensure!(
        cfg.project.repo.canonicalize().ok().as_ref() == Some(&project_root),
        "registered config does not target the requested project root"
    );
    let legacy_namespace =
        existing_namespaced_state(&reg.default.root, &cfg.provider.mode, &project_root)?;
    let (state_root, state_namespace) = match legacy_namespace {
        Some(namespace) => (reg.default.root.clone(), Some(namespace)),
        None => (project_root.clone(), cfg.project.state_namespace.clone()),
    };
    reg.default.db.0.lock().unwrap().execute(
        "INSERT INTO factory_projects(id,config,name,archived,state_root,state_namespace)
         VALUES (?1,?2,?3,1,?4,?5)",
        rusqlite::params![
            id,
            path.to_string_lossy(),
            name,
            state_root.to_string_lossy(),
            state_namespace
        ],
    )?;
    match reg
        .load(
            &path.to_string_lossy(),
            name,
            1,
            state_root,
            state_namespace,
        )
        .await
    {
        Ok(project) => {
            let app = project.app.clone();
            reg.projects.lock().unwrap().insert(id, project);
            reg.default
                .db
                .0
                .lock()
                .unwrap()
                .execute("UPDATE factory_projects SET archived=0 WHERE id=?1", [id])?;
            reg.start_monitor(app);
        }
        Err(error) => {
            // Only the unfinished registry row is removed. Repository and evidence are untouched.
            reg.default
                .db
                .0
                .lock()
                .unwrap()
                .execute("DELETE FROM factory_projects WHERE id=?1", [id])?;
            return Err(error.into());
        }
    }
    Ok(Json(json!({"id":id})))
}
async fn update(
    State(reg): State<Registry>,
    AxumPath(id): AxumPath<i64>,
    headers: HeaderMap,
    Json(input): Json<Update>,
) -> ApiResult<Json<Value>> {
    local_mutation(&headers, reg.default.cfg.server.port)?;
    let _change = reg.changes.lock().await;
    api_ensure!(
        input.name.as_ref().is_none_or(|n| valid_name(n)),
        "invalid project name"
    );
    api_ensure!(
        input.priority.is_none_or(|p| (1..=4).contains(&p)),
        "priority must be 1–4"
    );
    api_ensure!(
        input.worker_limit.is_none_or(|n| (1..=16).contains(&n)),
        "worker limit must be 1–16"
    );
    let (_, path, old_name, old_priority, old_archived, state_root, state_namespace) = reg
        .rows()?
        .into_iter()
        .find(|r| r.0 == id)
        .context("project not found")?;
    let archived = input.archived.unwrap_or(old_archived);
    api_ensure!(
        reg.projectless || id != 1 || !archived,
        "the default registry project cannot be archived"
    );
    if !archived && !reg.projects.lock().unwrap().contains_key(&id) {
        let (state_root, state_namespace) = match state_root {
            Some(root) => (PathBuf::from(root), state_namespace),
            None => {
                let (cfg, _, _) = config::load(&reg.default.root, Path::new(&path))?;
                let repository = cfg
                    .project
                    .repo
                    .canonicalize()
                    .context("project repository does not exist")?;
                match existing_namespaced_state(&reg.default.root, &cfg.provider.mode, &repository)?
                {
                    Some(namespace) => (reg.default.root.clone(), Some(namespace)),
                    None => (repository, cfg.project.state_namespace),
                }
            }
        };
        let project = reg
            .load(
                &path,
                input.name.clone().unwrap_or(old_name.clone()),
                input.priority.unwrap_or(old_priority),
                state_root.clone(),
                state_namespace.clone(),
            )
            .await?;
        reg.default.db.0.lock().unwrap().execute(
            "UPDATE factory_projects SET state_root=?2,state_namespace=?3 WHERE id=?1",
            rusqlite::params![id, state_root.to_string_lossy(), state_namespace],
        )?;
        let app = project.app.clone();
        reg.projects.lock().unwrap().insert(id, project);
        reg.load_errors.lock().unwrap().remove(&id);
        reg.start_monitor(app);
    }
    {
        let mut projects = reg.projects.lock().unwrap();
        if let Some(p) = projects.get_mut(&id) {
            let _dispatch = p.app.dispatch_lock.lock().unwrap();
            if archived {
                api_ensure!(
                    !p.app.db.list()?.iter().any(|t| t.status == "running"),
                    "wait for running workers before archiving"
                );
                p.app.db.set_paused(true)?;
                p.app.db.set_setting("project_archived", Some("true"))?;
            } else {
                p.app.db.set_setting("project_archived", None)?;
                if let Some(paused) = input.paused {
                    p.app.db.set_paused(paused)?;
                }
            }
            if let Some(limit) = input.worker_limit {
                let mut budget = p.app.budget.lock().unwrap();
                let mut controls = config::BudgetControls::from_budget(&budget);
                controls.max_concurrent_agents = limit;
                controls.apply(&mut budget)?;
                p.app
                    .db
                    .set_setting("budget_controls", Some(&serde_json::to_string(&controls)?))?;
            }
            p.archived = archived;
            if let Some(ref name) = input.name {
                p.name = name.clone();
            }
            if let Some(priority) = input.priority {
                p.priority = priority;
            }
        }
    }
    reg.default.db.0.lock().unwrap().execute(
        "UPDATE factory_projects SET name=?2,priority=?3,archived=?4 WHERE id=?1",
        rusqlite::params![
            id,
            input.name.unwrap_or(old_name),
            input.priority.unwrap_or(old_priority),
            archived
        ],
    )?;
    Ok(Json(json!({"ok":true})))
}
#[derive(Deserialize)]
struct Pause {
    paused: bool,
}
async fn pause(
    State(reg): State<Registry>,
    headers: HeaderMap,
    Json(input): Json<Pause>,
) -> ApiResult<Json<Value>> {
    local_mutation(&headers, reg.default.cfg.server.port)?;
    let _change = reg.changes.lock().await;
    let changed = reg.default.capacity.paused() != input.paused;
    reg.default.db.set_setting(
        "factory_paused",
        Some(if input.paused { "true" } else { "false" }),
    )?;
    reg.default
        .capacity
        .paused
        .store(input.paused, Ordering::SeqCst);
    if changed {
        reg.default.db.event(
            None,
            if input.paused {
                "Operator paused factory dispatch"
            } else {
                "Operator resumed factory dispatch"
            },
        )?;
    }
    Ok(Json(json!({"ok":true})))
}
async fn proxy(State(reg): State<Registry>, request: Request) -> Response {
    let id = match request.headers().get("x-excude-project") {
        None if reg.projectless => {
            return (StatusCode::NOT_FOUND, "Select a registered project").into_response()
        }
        None => 1,
        Some(v) => match v.to_str().ok().and_then(|s| s.parse::<i64>().ok()) {
            Some(id) => id,
            None => return (StatusCode::BAD_REQUEST, "Invalid project").into_response(),
        },
    };
    let router = {
        let projects = reg.projects.lock().unwrap();
        match projects.get(&id) {
            Some(p) if !p.archived => p.router.clone(),
            _ => return (StatusCode::NOT_FOUND, "Project unavailable").into_response(),
        }
    };
    router
        .oneshot(request)
        .await
        .unwrap_or_else(|never| match never {})
}
async fn home(State(reg): State<Registry>, uri: Uri) -> Response {
    if !reg.projectless {
        return Html(include_str!("../../../ui/index.html")).into_response();
    }
    let selected = uri.query().and_then(|query| {
        query
            .split('&')
            .find_map(|part| part.strip_prefix("project="))
    });
    if let Some(selected) = selected {
        let Ok(id) = selected.parse::<i64>() else {
            return (StatusCode::BAD_REQUEST, "Invalid project").into_response();
        };
        let available = reg
            .projects
            .lock()
            .unwrap()
            .get(&id)
            .is_some_and(|project| !project.archived);
        if !available {
            return (StatusCode::NOT_FOUND, "Project unavailable").into_response();
        }
        return Html(include_str!("../../../ui/index.html")).into_response();
    }
    Html(include_str!("../../../ui/factory.html")).into_response()
}
pub fn gateway(reg: Registry) -> Router {
    Router::new()
        .route("/", get(home))
        .merge(static_routes().with_state::<Registry>(()))
        .route(
            "/factory",
            get(|| async { Html(include_str!("../../../ui/factory.html")) }),
        )
        .route("/api/factory", get(overview))
        .route("/api/factory/projects", post(register))
        .route("/api/factory/projects/{id}", post(update))
        .route("/api/factory/pause", post(pause))
        .fallback(any(proxy))
        .with_state(reg)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn empty_factory_starts_without_a_default_project_and_registers_project_one() -> Result<()>
    {
        use axum::{
            body::{to_bytes, Body},
            http::Request as HttpRequest,
        };
        let suffix = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)?
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "excude-empty-factory-test-{}-{suffix}",
            std::process::id()
        ));
        std::fs::create_dir_all(root.join("config"))?;
        std::fs::create_dir_all(root.join("profiles/native"))?;
        std::fs::create_dir_all(root.join("repo-a"))?;
        std::fs::create_dir_all(root.join("repo-a/.excude"))?;
        let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        for file in [
            "profiles/native/profile.toml",
            "profiles/native/contract.md",
        ] {
            std::fs::copy(source.join(file), root.join(file))?;
        }
        let template = std::fs::read_to_string(source.join("config/factory.toml"))?;
        std::fs::write(
            root.join("config/factory.toml"),
            template.replace("workspace/project", "project-not-yet-registered"),
        )?;
        std::fs::write(
            root.join("repo-a/.excude/factory.toml"),
            template.replace("workspace/project", "repo-a"),
        )?;
        let (mut cfg, profile, contract) = config::load(&root, Path::new("config/factory.toml"))?;
        cfg.project.repo = root.join("project-not-yet-registered");
        let capacity = Arc::new(Capacity::new(2));
        let (app, lock) = open_project(
            root.clone(),
            "config/factory.toml".into(),
            cfg,
            profile,
            contract,
            false,
            false,
            Some("empty-factory-context".into()),
            capacity,
            None,
        )
        .await?;
        let reg = Registry::open(app, lock, false, true).await?;
        let router = gateway(reg.clone());

        let request = HttpRequest::builder()
            .uri("/api/factory")
            .header("host", "127.0.0.1:8787")
            .body(Body::empty())?;
        let response = router.clone().oneshot(request).await?;
        anyhow::ensure!(response.status().is_success());
        let overview: Value =
            serde_json::from_slice(&to_bytes(response.into_body(), 1024 * 1024).await?)?;
        assert!(overview["projects"].as_array().unwrap().is_empty());
        assert!(overview["default_project_id"].is_null());

        let request = HttpRequest::builder()
            .uri("/")
            .header("host", "127.0.0.1:8787")
            .body(Body::empty())?;
        let response = router.clone().oneshot(request).await?;
        anyhow::ensure!(response.status().is_success());
        let html = String::from_utf8(to_bytes(response.into_body(), 1024 * 1024).await?.to_vec())?;
        assert!(html.contains("Factory overview"));

        let request = HttpRequest::builder()
            .uri("/app.css")
            .header("host", "127.0.0.1:8787")
            .body(Body::empty())?;
        let response = router.clone().oneshot(request).await?;
        anyhow::ensure!(response.status().is_success());
        let stylesheet =
            String::from_utf8(to_bytes(response.into_body(), 1024 * 1024).await?.to_vec())?;
        assert!(stylesheet.contains(".factory-layout"));
        assert!(stylesheet.contains(".factory-registration"));

        let request = HttpRequest::builder()
            .uri("/api/factory/projects")
            .method("POST")
            .header("host", "127.0.0.1:8787")
            .header("content-type", "application/json")
            .body(Body::from(json!({"root":root.join("repo-a")}).to_string()))?;
        let response = router.clone().oneshot(request).await?;
        anyhow::ensure!(response.status().is_success());
        let registered: Value =
            serde_json::from_slice(&to_bytes(response.into_body(), 1024 * 1024).await?)?;
        assert_eq!(registered["id"], 1);
        assert!(reg.projects.lock().unwrap().contains_key(&1));
        assert!(reg
            .projects
            .lock()
            .unwrap()
            .get(&1)
            .unwrap()
            .app
            .db
            .list()?
            .is_empty());

        let request = HttpRequest::builder()
            .uri("/?project=1")
            .header("host", "127.0.0.1:8787")
            .body(Body::empty())?;
        let response = router.clone().oneshot(request).await?;
        anyhow::ensure!(response.status().is_success());
        let html = String::from_utf8(to_bytes(response.into_body(), 1024 * 1024).await?.to_vec())?;
        assert!(html.contains("id=\"dashboard-view\""));

        let request = HttpRequest::builder()
            .uri("/project-scope.js")
            .header("host", "127.0.0.1:8787")
            .body(Body::empty())?;
        let response = router.clone().oneshot(request).await?;
        anyhow::ensure!(response.status().is_success());
        let script =
            String::from_utf8(to_bytes(response.into_body(), 1024 * 1024).await?.to_vec())?;
        assert!(script.contains("X-Excude-Project"));
        assert_eq!(reg.rows()?.len(), 1);
        assert!(InstanceLock::acquire(
            &root.join(".factory/mock/empty-factory-context/running.lock")
        )
        .is_err());
        drop(router);
        drop(reg);
        let _ = std::fs::remove_dir_all(root);
        Ok(())
    }

    #[tokio::test]
    async fn registry_routes_and_schedules_projects_separately() -> Result<()> {
        use axum::{
            body::{to_bytes, Body},
            http::Request as HttpRequest,
        };
        let root =
            std::env::temp_dir().join(format!("excude-registry-test-{}", std::process::id()));
        std::fs::create_dir_all(root.join("config"))?;
        std::fs::create_dir_all(root.join("profiles/native"))?;
        std::fs::create_dir_all(root.join("repo-a"))?;
        std::fs::create_dir_all(root.join("repo-b"))?;
        let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        for file in [
            "profiles/native/profile.toml",
            "profiles/native/contract.md",
        ] {
            std::fs::copy(source.join(file), root.join(file))?;
        }
        let template = std::fs::read_to_string(source.join("config/factory.toml"))?;
        let first = template.replace("workspace/project", "repo-a").replace(
            "repo = \"repo-a\"",
            "repo = \"repo-a\"\nstate_namespace = \"registry-test\"",
        );
        let second = template.replace("workspace/project", "repo-b");
        std::fs::write(root.join("config/a.toml"), first)?;
        std::fs::write(root.join("config/b.toml"), second)?;
        let repository_git = root.join("repo-b/.git/worktrees/task-1");
        std::fs::create_dir_all(&repository_git)?;
        let existing_worktree = root.join(".factory/mock/exquiris-observe-live/worktrees/task-1");
        std::fs::create_dir_all(&existing_worktree)?;
        std::fs::write(
            existing_worktree.join(".git"),
            format!("gitdir: {}", repository_git.display()),
        )?;
        let existing_state = root.join(".factory/mock/exquiris-observe-live/factory.db");
        std::fs::create_dir_all(existing_state.parent().unwrap())?;
        let existing_db = Db::open(&existing_state)?;
        let existing_task = existing_db.add_feature(crate::db::NewTask {
            title: "Existing project task".into(),
            role: "qa".into(),
            objective: "Retain existing factory history".into(),
            acceptance: "Remain visible after registration".into(),
            priority: 1,
            dependencies: vec![],
        })?;
        existing_db.0.lock().unwrap().execute(
            "UPDATE tasks SET status='completed',worktree=?2 WHERE id=?1",
            rusqlite::params![existing_task, existing_worktree.to_string_lossy()],
        )?;
        drop(existing_db);
        let (cfg, profile, contract) = config::load(&root, Path::new("config/a.toml"))?;
        let capacity = Arc::new(Capacity::new(2));
        let (app, lock) = open_project(
            root.clone(),
            "config/a.toml".into(),
            cfg,
            profile,
            contract,
            false,
            true,
            None,
            capacity.clone(),
            None,
        )
        .await?;
        app.db.set_setting("factory_paused", Some("true"))?;
        let reg = Registry::open(app.clone(), lock, false, false).await?;
        let router = gateway(reg.clone());
        async fn call(
            router: &Router,
            path: &str,
            project: Option<i64>,
            body: Option<Value>,
        ) -> Result<Value> {
            let mut req = HttpRequest::builder()
                .uri(path)
                .header("host", "127.0.0.1:8787");
            if let Some(id) = project {
                req = req.header("x-excude-project", id);
            }
            let req = if let Some(body) = body {
                req.method("POST")
                    .header("content-type", "application/json")
                    .body(Body::from(body.to_string()))?
            } else {
                req.body(Body::empty())?
            };
            let res = router.clone().oneshot(req).await?;
            anyhow::ensure!(res.status().is_success(), "status {}", res.status());
            Ok(serde_json::from_slice(
                &to_bytes(res.into_body(), 1024 * 1024).await?,
            )?)
        }
        let registered = call(
            &router,
            "/api/factory/projects",
            None,
            Some(json!({"root":root.join("repo-b"),"name":"Runwrit Discovery"})),
        )
        .await?;
        let id = registered["id"].as_i64().unwrap();
        let saved_project = reg.rows()?.into_iter().find(|row| row.0 == id).unwrap();
        assert_eq!(saved_project.5.as_deref(), Some(root.to_str().unwrap()));
        assert_eq!(saved_project.6.as_deref(), Some("exquiris-observe-live"));
        let task = json!({"title":"Second only","role":"qa","objective":"Check","acceptance":"Pass","priority":1,"dependencies":[]});
        let running_task = call(&router, "/api/tasks", Some(id), Some(task)).await?["id"]
            .as_i64()
            .unwrap();
        let second_task = json!({"title":"Second queued","role":"qa","objective":"Check","acceptance":"Pass","priority":1,"dependencies":[]});
        call(&router, "/api/tasks", Some(id), Some(second_task)).await?;
        reg.projects
            .lock()
            .unwrap()
            .get(&id)
            .unwrap()
            .app
            .db
            .0
            .lock()
            .unwrap()
            .execute(
                "UPDATE tasks SET status='running' WHERE id=?1",
                [running_task],
            )?;
        assert!(
            call(&router, "/api/dashboard", Some(1), None).await?["tasks"]
                .as_array()
                .unwrap()
                .is_empty()
        );
        let project_tasks = call(&router, "/api/dashboard", Some(id), None).await?["tasks"]
            .as_array()
            .unwrap()
            .clone();
        assert_eq!(project_tasks.len(), 3, "{project_tasks:#?}");
        assert!(project_tasks
            .iter()
            .any(|task| task["title"] == "Existing project task"));
        let overview = call(&router, "/api/factory", None, None).await?;
        assert_eq!(overview["provider_mode"], "mock");
        let visible_project = overview["projects"]
            .as_array()
            .unwrap()
            .iter()
            .find(|project| project["id"] == id)
            .unwrap();
        assert_eq!(visible_project["current_work"][0]["title"], "Second only");
        assert_eq!(visible_project["current_work"][0]["role"], "qa");
        reg.projects
            .lock()
            .unwrap()
            .get(&id)
            .unwrap()
            .app
            .db
            .0
            .lock()
            .unwrap()
            .execute(
                "UPDATE tasks SET status='queued' WHERE id=?1",
                [running_task],
            )?;
        assert!(overview["activity"]
            .as_array()
            .unwrap()
            .iter()
            .any(|event| {
                event["project_id"] == id && event["project_name"] == "Runwrit Discovery"
            }));
        call(
            &router,
            "/api/factory/pause",
            None,
            Some(json!({"paused":true})),
        )
        .await?;
        call(
            &router,
            "/api/factory/pause",
            None,
            Some(json!({"paused":true})),
        )
        .await?;
        let pause_events = app
            .db
            .events(None)?
            .into_iter()
            .filter(|event| event.message == "Operator paused factory dispatch")
            .count();
        assert_eq!(
            pause_events, 0,
            "repeating the same pause is not new activity"
        );
        app.db.event(None, "Operator paused factory dispatch")?;
        app.db.event(None, "Operator paused factory dispatch")?;
        let latest_pause_at = app
            .db
            .events(None)?
            .into_iter()
            .find(|event| event.message == "Operator paused factory dispatch")
            .unwrap()
            .created_at;
        let overview = call(&router, "/api/factory", None, None).await?;
        let visible_pause = overview["activity"]
            .as_array()
            .unwrap()
            .iter()
            .find(|event| {
                event["project_id"] == 1
                    && event["stage"] == "factory"
                    && event["outcome"] == "paused"
            })
            .unwrap();
        assert_eq!(
            overview["activity"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|event| event["project_id"] == 1
                    && event["stage"] == "factory"
                    && event["outcome"] == "paused")
                .count(),
            1,
            "repeated legacy state events collapse to the latest overview entry"
        );
        assert_eq!(visible_pause["at"], latest_pause_at);
        call(
            &router,
            &format!("/api/factory/projects/{id}"),
            None,
            Some(json!({"paused":false,"worker_limit":1})),
        )
        .await?;
        let other = reg.projects.lock().unwrap().get(&id).unwrap().app.clone();
        {
            let mut quota = app.quota.lock().unwrap();
            for window in &mut quota.windows {
                window.remaining = 0;
            }
        }
        app.db.set_paused(true)?;
        capacity.paused.store(false, Ordering::SeqCst);
        assert!(!dispatch_once(&app)?);
        assert_eq!(app.db.setting("quota_wait")?, None);
        assert!(!app
            .db
            .events(None)?
            .iter()
            .any(|event| event.message == "Dispatcher waiting for quota"));
        assert!(dispatch_once(&other)?);
        assert!(
            !dispatch_once(&other)?,
            "the project limit must hold while global capacity remains"
        );
        assert_eq!(capacity.slots.available_permits(), 1);
        capacity.paused.store(true, Ordering::SeqCst);
        assert_eq!(reg.rows()?.len(), 2);
        // The spawned mock worker is allowed to finish before its temporary state is removed.
        sleep(Duration::from_millis(3000)).await;
        reg.pause_all_for_shutdown();
        drop(router);
        drop(reg);
        let _ = std::fs::remove_dir_all(root);
        Ok(())
    }

    #[test]
    fn capacity_is_shared_and_pause_prevents_new_claims() {
        let capacity = Capacity::new(2);
        let a = capacity.acquire().unwrap();
        let b = capacity.acquire().unwrap();
        assert!(capacity.acquire().is_err());
        drop(a);
        capacity.paused.store(true, Ordering::SeqCst);
        assert!(capacity.acquire().is_err());
        drop(b);
        capacity.paused.store(false, Ordering::SeqCst);
        assert!(capacity.acquire().is_ok());
    }
}
