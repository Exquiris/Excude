mod artifacts;
mod config;
mod db;
mod lessons;
mod provider;
mod quota;
mod workspace;
use anyhow::{bail, Context, Result};
use axum::{
    extract::{Path as AxumPath, Query, State},
    http::{header, HeaderMap, StatusCode},
    response::{Html, IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use config::{Config, Profile};
use db::{Db, NewTask, Task};
use quota::{Decision, Quota};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};
use tokio::time::{sleep, Duration};

#[derive(Clone)]
struct App {
    cfg: Arc<Config>,
    budget: Arc<Mutex<config::Budget>>,
    profile: Arc<Profile>,
    contract: Arc<String>,
    db: Db,
    quota: Arc<Mutex<Quota>>,
    state_dir: PathBuf,
    integration_lock: Arc<tokio::sync::Mutex<()>>,
    dispatch_lock: Arc<Mutex<()>>,
}
#[derive(Serialize)]
struct Dashboard {
    project: String,
    profile: String,
    mode: String,
    roles: Vec<String>,
    paused: bool,
    quota: Quota,
    dispatch: Decision,
    tasks: Vec<Task>,
    continuable_reviews: Vec<i64>,
    dispatch_reasons: std::collections::BTreeMap<i64, String>,
    budget_settings: config::BudgetControls,
    budget_overridden: bool,
    events: Vec<db::Event>,
    max_workers: usize,
    reserve_percent: u8,
}
struct ApiError(anyhow::Error);
impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (
            StatusCode::BAD_REQUEST,
            Json(json!({"error":format!("{:#}",self.0)})),
        )
            .into_response()
    }
}
impl<E: Into<anyhow::Error>> From<E> for ApiError {
    fn from(e: E) -> Self {
        Self(e.into())
    }
}
type ApiResult<T> = std::result::Result<T, ApiError>;

async fn list_lessons(State(app): State<App>, headers: HeaderMap) -> ApiResult<Json<Value>> {
    local_mutation(&headers, app.cfg.server.port)?;
    Ok(Json(json!({"lessons": app.db.lessons()?})))
}
async fn create_lesson(
    State(app): State<App>,
    headers: HeaderMap,
    Json(lesson): Json<lessons::LessonInput>,
) -> ApiResult<Json<Value>> {
    local_mutation(&headers, app.cfg.server.port)?;
    Ok(Json(json!({"id": app.db.insert_lesson(&lesson)?})))
}
async fn update_lesson(
    State(app): State<App>,
    AxumPath(id): AxumPath<i64>,
    headers: HeaderMap,
    Json(lesson): Json<lessons::LessonInput>,
) -> ApiResult<Json<Value>> {
    local_mutation(&headers, app.cfg.server.port)?;
    app.db.update_lesson(id, &lesson)?;
    Ok(Json(json!({"ok": true})))
}

#[derive(Deserialize)]
struct LessonFeedback {
    helpful: bool,
}
async fn lesson_feedback(
    State(app): State<App>,
    AxumPath(id): AxumPath<i64>,
    headers: HeaderMap,
    Json(feedback): Json<LessonFeedback>,
) -> ApiResult<Json<Value>> {
    local_mutation(&headers, app.cfg.server.port)?;
    app.db.lesson_feedback(id, feedback.helpful)?;
    Ok(Json(json!({"ok": true})))
}

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt().init();
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|a| a == "--help" || a == "-h") {
        println!("Run from factory root. cargo run -p software-factory -- [--config config/factory.toml] [--live]");
        return Ok(());
    }
    let root = std::env::current_dir()?.canonicalize()?;
    let mut path = PathBuf::from("config/factory.toml");
    let mut live = false;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--config" => {
                i += 1;
                path = PathBuf::from(args.get(i).context("--config needs a path")?);
            }
            "--live" => live = true,
            unknown => bail!("unknown argument: {unknown}"),
        }
        i += 1;
    }
    let (cfg, profile, contract) = config::load(&root, &path)?;
    if cfg.provider.mode == "codex" {
        if !live {
            bail!("Live mode requires explicit --live");
        }
        workspace::validate_repo(&cfg.project.repo)
            .await
            .context("configure an existing, initialized game Git repository")?;
    } else if live {
        bail!("--live requires provider.mode=codex");
    }
    let base = root.join(".factory");
    // Never allow mock tasks to spill into real execution.
    let state_dir = base.join(&cfg.provider.mode);
    std::fs::create_dir_all(&state_dir)?;
    // An atomic lock prevents multiple factory instances sharing the same database.
    // If a process crashes, inspect workers then remove the lock manually.
    let lock_path = state_dir.join("running.lock");
    let _lock = InstanceLock::acquire(&lock_path)?;
    let db = Db::open(&state_dir.join("factory.db"))?;
    let mut budget = cfg.budget.clone();
    if let Some(value) = db.setting("budget_controls")? {
        let controls: config::BudgetControls =
            serde_json::from_str(&value).context("invalid saved budget settings")?;
        controls
            .apply(&mut budget)
            .context("invalid saved budget settings")?;
    }
    if cfg.provider.mode == "codex" {
        db.set_paused(true)?;
    }
    let initial = if cfg.provider.mode == "mock" {
        Quota::mock(&cfg)
    } else {
        Quota::unknown("Waiting for Codex usage probe")
    };
    let app = App {
        cfg: Arc::new(cfg),
        budget: Arc::new(Mutex::new(budget)),
        profile: Arc::new(profile),
        contract: Arc::new(contract),
        db,
        quota: Arc::new(Mutex::new(initial)),
        state_dir,
        integration_lock: Arc::new(tokio::sync::Mutex::new(())),
        dispatch_lock: Arc::new(Mutex::new(())),
    };
    if app.cfg.provider.mode == "mock" && app.db.list()?.is_empty() {
        seed_demo(&app)?;
    }
    let monitor = app.clone();
    tokio::spawn(async move {
        monitor_quota(monitor).await;
    });
    let scheduler = app.clone();
    tokio::spawn(async move {
        schedule(scheduler).await;
    });
    let routes = Router::new()
        .route(
            "/",
            get(|| async { Html(include_str!("../../../ui/index.html")) }),
        )
        .route(
            "/assets/excude-mark.svg",
            get(|| async {
                (
                    [(header::CONTENT_TYPE, "image/svg+xml")],
                    include_str!("../../../assets/excude-mark.svg"),
                )
            }),
        )
        .route(
            "/app.css",
            get(|| async {
                (
                    [(header::CONTENT_TYPE, "text/css; charset=utf-8")],
                    include_str!("../../../ui/app.css"),
                )
            }),
        )
        .route(
            "/app.js",
            get(|| async {
                (
                    [(
                        header::CONTENT_TYPE,
                        "application/javascript; charset=utf-8",
                    )],
                    include_str!("../../../ui/app.js"),
                )
            }),
        )
        .route(
            "/workflow.js",
            get(|| async {
                (
                    [(
                        header::CONTENT_TYPE,
                        "application/javascript; charset=utf-8",
                    )],
                    include_str!("../../../ui/workflow.js"),
                )
            }),
        )
        .route(
            "/vendor/marked.umd.js",
            get(|| async {
                (
                    [(
                        header::CONTENT_TYPE,
                        "application/javascript; charset=utf-8",
                    )],
                    include_str!("../../../ui/vendor/marked.umd.js"),
                )
            }),
        )
        .route(
            "/vendor/purify.min.js",
            get(|| async {
                (
                    [(
                        header::CONTENT_TYPE,
                        "application/javascript; charset=utf-8",
                    )],
                    include_str!("../../../ui/vendor/purify.min.js"),
                )
            }),
        )
        .route(
            "/render.js",
            get(|| async {
                (
                    [(
                        header::CONTENT_TYPE,
                        "application/javascript; charset=utf-8",
                    )],
                    include_str!("../../../ui/render.js"),
                )
            }),
        )
        .route("/api/dashboard", get(dashboard))
        .route("/api/tasks", post(add_task))
        .route("/api/lessons", get(list_lessons).post(create_lesson))
        .route("/api/lessons/{id}", axum::routing::patch(update_lesson))
        .route("/api/lessons/{id}/feedback", post(lesson_feedback))
        .route("/api/tasks/{id}/events", get(task_events))
        .route("/api/tasks/{id}/workflow", get(task_workflow))
        .route(
            "/api/tasks/{id}/verifications",
            get(task_verifications).post(verify_task),
        )
        .route(
            "/api/tasks/{id}/messages",
            get(task_messages).post(post_message),
        )
        .route("/api/tasks/{id}/diff", get(task_diff))
        .route("/api/tasks/{id}/documents", get(task_documents))
        .route("/api/tasks/{id}/file", get(task_file))
        .route("/api/tasks/{id}/action", post(task_action))
        .route("/api/control", post(control))
        .route("/api/budget", post(update_budget))
        .route("/api/budget/reset", post(reset_budget))
        .route("/api/mock/quota", post(mock_quota))
        .with_state(app.clone());
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", app.cfg.server.port)).await?;
    println!(
        "Factory dashboard: http://127.0.0.1:{} ({})",
        app.cfg.server.port, app.cfg.provider.mode
    );
    // On orderly shutdown stop dispatch; in-flight tasks are recovered as interrupted on next startup.
    axum::serve(listener, routes)
        .with_graceful_shutdown(async move {
            let _ = tokio::signal::ctrl_c().await;
            let _ = app.db.set_paused(true);
        })
        .await?;
    Ok(())
}

struct InstanceLock(PathBuf);
impl InstanceLock {
    fn acquire(path: &Path) -> Result<Self> {
        use std::io::Write;
        let mut f=std::fs::OpenOptions::new().write(true).create_new(true).open(path)
            .context("Factory already running or stale running.lock; inspect processes before deleting lock")?;
        writeln!(f, "{}", std::process::id())?;
        Ok(Self(path.to_path_buf()))
    }
}
impl Drop for InstanceLock {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}
async fn dashboard(State(app): State<App>, headers: HeaderMap) -> ApiResult<Json<Dashboard>> {
    local_mutation(&headers, app.cfg.server.port)?;
    let quota = app.quota.lock().unwrap().clone();
    let budget = app.budget.lock().unwrap().clone();
    let dispatch = quota::decision(&quota, &budget, quota::now());
    let tasks = app.db.list()?;
    let continuable_reviews = tasks
        .iter()
        .filter(|t| can_continue_review(&app.profile, t))
        .map(|t| t.id)
        .collect();
    let dispatch_reasons = tasks
        .iter()
        .filter(|t| t.status == "queued")
        .filter_map(|t| {
            eligible_model(&app, t, &tasks, &dispatch)
                .err()
                .map(|e| (t.id, e.to_string()))
        })
        .collect();
    Ok(Json(Dashboard {
        project: app.cfg.project.name.clone(),
        profile: app.profile.name.clone(),
        mode: app.cfg.provider.mode.clone(),
        roles: app.profile.roles.clone(),
        paused: app.db.paused()?,
        quota,
        dispatch,
        tasks,
        continuable_reviews,
        dispatch_reasons,
        budget_settings: config::BudgetControls::from_budget(&budget),
        budget_overridden: app.db.setting("budget_controls")?.is_some(),
        events: app.db.events(None)?,
        max_workers: budget.max_concurrent_agents,
        reserve_percent: budget.reserve_percent,
    }))
}
fn can_continue_review(profile: &Profile, task: &Task) -> bool {
    task.status == "blocked"
        && task
            .summary
            .as_deref()
            .unwrap_or("")
            .starts_with("Independent review needs human attention (changes)")
        && task.attempts < profile.review_rounds
        && config::route(profile, &task.role, task.attempts, false).is_some()
}
// Browser cross-origin requests are rejected. Local process access is still trusted;
// this server is not designed for exposure to a LAN or public network.
fn local_mutation(headers: &HeaderMap, port: u16) -> Result<()> {
    let host = headers
        .get(header::HOST)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    let a = format!("127.0.0.1:{port}");
    let b = format!("localhost:{port}");
    if host != a && host != b {
        bail!("only the local dashboard is allowed");
    }
    if let Some(origin) = headers.get(header::ORIGIN).and_then(|v| v.to_str().ok()) {
        if origin != format!("http://{a}") && origin != format!("http://{b}") {
            bail!("cross-origin mutation rejected");
        }
    }
    Ok(())
}
async fn add_task(
    State(app): State<App>,
    headers: HeaderMap,
    Json(task): Json<NewTask>,
) -> ApiResult<Json<Value>> {
    local_mutation(&headers, app.cfg.server.port)?;
    if !app.profile.roles.contains(&task.role) {
        return Err(anyhow::anyhow!("role is not in selected profile").into());
    }
    Ok(Json(json!({"id":app.db.add(task)?})))
}
#[derive(Deserialize)]
struct VerifyRequest {
    confirm: bool,
}

async fn task_fingerprint(app: &App, task: &Task) -> Result<(PathBuf, String, String)> {
    let worktree = PathBuf::from(task.worktree.as_ref().context("no worktree recorded")?);
    let evidence = workspace::review_diff(&app.cfg.project.repo, task).await?;
    let base = evidence["base"]
        .as_str()
        .context("no review base")?
        .to_owned();
    let fingerprint = workspace::source_fingerprint(&worktree, &base).await?;
    Ok((worktree, base, fingerprint))
}

async fn task_verifications(
    State(app): State<App>,
    AxumPath(id): AxumPath<i64>,
    headers: HeaderMap,
) -> ApiResult<Json<Value>> {
    local_mutation(&headers, app.cfg.server.port)?;
    let task = app.db.get(id)?;
    let fingerprint = if task.worktree.is_some() {
        task_fingerprint(&app, &task)
            .await
            .ok()
            .map(|(_, _, hash)| hash)
    } else {
        None
    };
    Ok(Json(
        json!({"runs": app.db.verifications(id)?, "current_fingerprint": fingerprint}),
    ))
}

async fn verify_task(
    State(app): State<App>,
    AxumPath(id): AxumPath<i64>,
    headers: HeaderMap,
    Json(request): Json<VerifyRequest>,
) -> ApiResult<Json<Value>> {
    local_mutation(&headers, app.cfg.server.port)?;
    if !request.confirm || app.cfg.provider.mode != "codex" {
        return Err(anyhow::anyhow!(
            "explicit confirmation and live mode are required to execute project gates"
        )
        .into());
    }
    let _integration = app
        .integration_lock
        .try_lock()
        .map_err(|_| anyhow::anyhow!("another operator action is in progress"))?;
    let task = app.db.get(id)?;
    if !["blocked", "review", "failed", "interrupted"].contains(&task.status.as_str()) {
        return Err(anyhow::anyhow!("verification requires a stopped task with a worktree").into());
    }
    let (worktree, base, fingerprint) = task_fingerprint(&app, &task).await?;
    let sandbox = workspace::ReviewSandbox::create(&worktree, &base).await?;
    app.db.event(
        Some(id),
        "Operator started host verification in disposable checkout",
    )?;
    let started = std::time::Instant::now();
    let result = provider::run_gates(&app.cfg, &app.profile, &app.db, &task, &sandbox.path()).await;
    let unchanged = workspace::source_fingerprint(&worktree, &base).await? == fingerprint;
    let copy_valid = sandbox.verify().await;
    let (status, report) = match (result, unchanged, copy_valid) {
        (_, false, _) => (
            "failed",
            "Task source changed during verification; results are stale.".to_owned(),
        ),
        (_, _, Err(error)) => (
            "failed",
            format!("Verification changed source in the test checkout: {error:#}"),
        ),
        (Err(error), _, _) => ("failed", format!("{error:#}")),
        (Ok(gates), _, _) if gates.is_empty() => (
            "failed",
            "No configured gates ran for this task.".to_owned(),
        ),
        (Ok(gates), _, _) => ("passed", format!("Passed host gates: {}", gates.join(", "))),
    };
    let report = format!("{report} ({} ms)", started.elapsed().as_millis());
    let report: String = report.chars().take(6000).collect();
    app.db
        .record_verification(id, &fingerprint, status, &report)?;
    app.db
        .event(Some(id), &format!("Host verification {status}: {report}"))?;
    Ok(Json(
        json!({"status": status, "report": report, "fingerprint": fingerprint}),
    ))
}

#[derive(Deserialize)]
struct NewMessage {
    kind: String,
    body: String,
}
async fn task_messages(
    State(app): State<App>,
    AxumPath(id): AxumPath<i64>,
    headers: HeaderMap,
) -> ApiResult<Json<Vec<db::Message>>> {
    local_mutation(&headers, app.cfg.server.port)?;
    app.db.get(id)?;
    Ok(Json(app.db.messages(id)?))
}
async fn post_message(
    State(app): State<App>,
    AxumPath(id): AxumPath<i64>,
    headers: HeaderMap,
    Json(message): Json<NewMessage>,
) -> ApiResult<Json<Value>> {
    local_mutation(&headers, app.cfg.server.port)?;
    app.db.get(id)?;
    if !matches!(message.kind.as_str(), "note" | "decision" | "answer") {
        return Err(anyhow::anyhow!("invalid message kind").into());
    }
    app.db
        .add_message(id, "human", &message.kind, &message.body)?;
    app.db.event(Some(id), "Human posted a task message")?;
    Ok(Json(json!({"ok": true})))
}

async fn task_events(
    State(app): State<App>,
    AxumPath(id): AxumPath<i64>,
    headers: HeaderMap,
) -> ApiResult<Json<Vec<db::Event>>> {
    local_mutation(&headers, app.cfg.server.port)?;
    Ok(Json(app.db.events(Some(id))?))
}
async fn task_workflow(
    State(app): State<App>,
    AxumPath(id): AxumPath<i64>,
    headers: HeaderMap,
) -> ApiResult<Json<Vec<db::Event>>> {
    local_mutation(&headers, app.cfg.server.port)?;
    app.db.get(id)?;
    Ok(Json(app.db.workflow_events(id)?))
}
#[derive(Deserialize)]
struct DocumentQuery {
    path: String,
    from: Option<String>,
}
async fn task_file(
    State(app): State<App>,
    AxumPath(id): AxumPath<i64>,
    Query(query): Query<DocumentQuery>,
    headers: HeaderMap,
) -> ApiResult<Json<Value>> {
    local_mutation(&headers, app.cfg.server.port)?;
    let task = app.db.get(id)?;
    Ok(Json(
        workspace::read_document(&task, &query.path, query.from.as_deref()).await?,
    ))
}
async fn task_documents(
    State(app): State<App>,
    AxumPath(id): AxumPath<i64>,
    headers: HeaderMap,
) -> ApiResult<Json<Value>> {
    local_mutation(&headers, app.cfg.server.port)?;
    let task = app.db.get(id)?;
    let runs = artifacts::documents(&app.state_dir, id)?;
    let checkpoint = artifacts::checkpoint(&task).ok().flatten();
    if !runs.is_empty() {
        let mut runs = serde_json::to_value(runs)?;
        if let Some(checkpoint) = checkpoint {
            if let Some(docs) = runs[0]["documents"].as_array_mut() {
                docs.push(
                    json!({"name":"checkpoint.md","title":"Task checkpoint","markdown":checkpoint}),
                );
            }
        }
        return Ok(Json(json!({"runs": runs})));
    }
    // Older tasks have no generated documents. Show the available evidence
    // without presenting the worker's summary as an independent verification.
    let status = if task.worktree.is_some() && task.branch.is_some() {
        workspace::review_diff(&app.cfg.project.repo, &task)
            .await
            .ok()
            .and_then(|v| v["status"].as_str().map(str::to_owned))
            .unwrap_or_else(|| "Change status unavailable".into())
    } else {
        "No worktree recorded".into()
    };
    let markdown = format!(
        "# Task #{} — {}\n\n**Status** {}\n\n## Objective\n\n{}\n\n## Acceptance criteria\n\n{}\n\n## Previous worker report\n\n{}\n\n## Current change status\n\n```text\n{}\n```\n\nThis handover was generated from the current task record. Inspect the patch for changes made after the worker report.",
        task.id, task.title, task.status, task.objective, task.acceptance,
        task.summary.as_deref().unwrap_or("No worker report recorded."), status
    );
    let mut documents =
        vec![json!({"name": "handover.md", "title": "Current handover", "markdown": markdown})];
    if let Some(checkpoint) = checkpoint {
        documents
            .push(json!({"name":"checkpoint.md","title":"Task checkpoint","markdown":checkpoint}));
    }
    Ok(Json(
        json!({"runs": [{"id": "current", "documents": documents}]}),
    ))
}
async fn task_diff(
    State(app): State<App>,
    AxumPath(id): AxumPath<i64>,
    headers: HeaderMap,
) -> ApiResult<Json<Value>> {
    local_mutation(&headers, app.cfg.server.port)?;
    let task = app.db.get(id)?;
    let diff = workspace::review_diff(&app.cfg.project.repo, &task).await?;
    Ok(Json(diff))
}
#[derive(Deserialize)]
struct Action {
    action: String,
    feedback: Option<String>,
}
async fn task_action(
    State(app): State<App>,
    AxumPath(id): AxumPath<i64>,
    headers: HeaderMap,
    Json(action): Json<Action>,
) -> ApiResult<Json<Value>> {
    local_mutation(&headers, app.cfg.server.port)?;
    let _integration = app.integration_lock.try_lock().map_err(|_| {
        anyhow::anyhow!("another integration is in progress; try again after it finishes")
    })?;
    match action.action.as_str() {
        "approve" => {
            let task = app.db.get(id)?;
            if task.status != "review" {
                return Err(anyhow::anyhow!("task is not awaiting review").into());
            }
            if app.cfg.provider.mode == "codex" {
                let repo = &app.cfg.project.repo;
                workspace::integrate(repo, &app.state_dir, &task, &app.db).await?;
                app.db
                    .event(Some(id), "Approval: verifying integrated checkout")?;
                provider::run_gates(&app.cfg, &app.profile, &app.db, &task, repo).await
                    .context("integrated verification failed; main may already contain the merge and the task worktree is retained")?;
                workspace::remove_integrated(repo, &task).await?;
                app.db.event(
                    Some(id),
                    "Approval: integrated checkout verified and task worktree removed",
                )?;
            }
            app.db.action(id, &["review"], "completed")?;
        }
        "dispatch" => dispatch_manual(&app, id)?,
        "continue_review" => {
            if !can_continue_review(&app.profile, &app.db.get(id)?) {
                return Err(anyhow::anyhow!(
                    "no review continuation remains in the configured budget"
                )
                .into());
            }
            app.db.continue_review(id)?;
        }
        "resolve_decision" => {
            let decision = action
                .feedback
                .as_deref()
                .context("a human decision is required")?;
            app.db.resolve_decision(id, decision)?;
        }
        "retry" => {
            if let Some(feedback) = action.feedback.as_deref() {
                if feedback.len() > 4000 {
                    return Err(anyhow::anyhow!("feedback exceeds 4000 bytes").into());
                }
            }
            app.db.request_rework(id, action.feedback.as_deref())?;
        }
        "cancel" => app.db.action(
            id,
            &["queued", "blocked", "review", "failed", "interrupted"],
            "cancelled",
        )?,
        _ => return Err(anyhow::anyhow!("unsupported action").into()),
    }
    Ok(Json(json!({"ok":true})))
}
#[derive(Deserialize)]
struct Control {
    paused: bool,
}
async fn control(
    State(app): State<App>,
    headers: HeaderMap,
    Json(c): Json<Control>,
) -> ApiResult<Json<Value>> {
    local_mutation(&headers, app.cfg.server.port)?;
    app.db.set_paused(c.paused)?;
    Ok(Json(json!({"ok":true})))
}

async fn update_budget(
    State(app): State<App>,
    headers: HeaderMap,
    Json(controls): Json<config::BudgetControls>,
) -> ApiResult<Json<Value>> {
    local_mutation(&headers, app.cfg.server.port)?;
    let _dispatch = app.dispatch_lock.lock().unwrap();
    let mut budget = app.budget.lock().unwrap();
    let mut updated = budget.clone();
    controls.apply(&mut updated)?;
    app.db
        .set_setting("budget_controls", Some(&serde_json::to_string(&controls)?))?;
    *budget = updated;
    app.db
        .event(None, "Operator updated dispatch budget settings")?;
    Ok(Json(json!({"ok":true})))
}
async fn reset_budget(State(app): State<App>, headers: HeaderMap) -> ApiResult<Json<Value>> {
    local_mutation(&headers, app.cfg.server.port)?;
    let _dispatch = app.dispatch_lock.lock().unwrap();
    let mut budget = app.budget.lock().unwrap();
    app.db.set_setting("budget_controls", None)?;
    *budget = app.cfg.budget.clone();
    app.db.event(
        None,
        "Operator restored configured dispatch budget settings",
    )?;
    Ok(Json(json!({"ok":true})))
}
#[derive(Deserialize)]
struct MockQuota {
    remaining: u8,
}
async fn mock_quota(
    State(app): State<App>,
    headers: HeaderMap,
    Json(m): Json<MockQuota>,
) -> ApiResult<Json<Value>> {
    local_mutation(&headers, app.cfg.server.port)?;
    if app.cfg.provider.mode != "mock" || m.remaining > 100 {
        return Err(anyhow::anyhow!("not a valid mock quota change").into());
    }
    let mut q = app.quota.lock().unwrap();
    for w in &mut q.windows {
        w.remaining = m.remaining;
    }
    q.observed_at = quota::now();
    drop(q);
    app.db
        .event(None, &format!("Mock quota set to {}%", m.remaining))?;
    Ok(Json(json!({"ok":true})))
}
async fn monitor_quota(app: App) {
    loop {
        if app.cfg.provider.mode == "mock" {
            app.quota.lock().unwrap().observed_at = quota::now();
        } else {
            let q = match quota::probe(&app.cfg.provider.codex_binary).await {
                Ok(q) => q,
                Err(e) => Quota::unknown(format!("{e:#}")),
            };
            if let Some(err) = &q.error {
                tracing::warn!("Quota probe: {err}");
            }
            *app.quota.lock().unwrap() = q;
        }
        sleep(Duration::from_secs(app.cfg.budget.monitor_interval_secs)).await;
    }
}
async fn schedule(app: App) {
    // Single scheduler loop + process lock. Claim persisted before a worker starts.
    loop {
        if let Err(e) = dispatch_once(&app) {
            tracing::warn!("scheduler: {e:#}");
        }
        sleep(Duration::from_secs(1)).await;
    }
}
fn eligible_model<'a>(
    app: &'a App,
    task: &Task,
    tasks: &[Task],
    policy: &Decision,
) -> Result<&'a str> {
    if task.status != "queued" {
        bail!("task is not queued");
    }
    let active = tasks.iter().filter(|t| t.status == "running").count();
    if policy.limit == 0 {
        bail!("Dispatch is paused by the quota guard: {}", policy.reason);
    }
    if active >= policy.limit {
        bail!(
            "All {} worker slots are occupied. Wait for a worker to finish.",
            policy.limit
        );
    }
    if policy.priority_only && task.priority < 2 {
        bail!("quota policy permits high-priority tasks only");
    }
    for dependency in &task.dependencies {
        if !tasks
            .iter()
            .any(|t| t.id == *dependency && t.status == "completed")
        {
            bail!("waiting for dependency #{dependency}");
        }
    }
    let tier = config::route(&app.profile, &task.role, task.attempts, false)
        .context("model attempts exhausted; request rework after inspection")?;
    if policy.conservative && tier != "luna" {
        let remaining = app
            .quota
            .lock()
            .unwrap()
            .remaining()
            .map(|n| format!("{n}% remaining"))
            .unwrap_or_else(|| "remaining allowance unknown".into());
        let model = match tier {
            "sol" => "Sol",
            "astra" => "Astra",
            _ => "Luna",
        };
        bail!("Task #{} needs {model}. Conservation mode allows only Luna while allowance is at or below {}% ({remaining}). Wait for the quota to refresh above that threshold, or review the budget settings.",
            task.id, app.budget.lock().unwrap().conservation_percent);
    }
    Ok(app.cfg.provider.model(tier))
}

fn spawn_claimed(app: &App, task: Task, model: String) {
    let worker = app.clone();
    tokio::spawn(async move {
        let id = task.id;
        if let Err(e) = run_task(worker.clone(), task, model).await {
            let _ = worker
                .db
                .finish(id, "interrupted", &format!("Worker error: {e:#}"), true);
        }
    });
}

fn dispatch_manual(app: &App, id: i64) -> Result<()> {
    // Serialize capacity checks and claims with the scheduler.
    let _guard = app.dispatch_lock.lock().unwrap();
    let tasks = app.db.list()?;
    let task = tasks
        .iter()
        .find(|t| t.id == id)
        .context("task not found")?;
    let quota = app.quota.lock().unwrap().clone();
    let policy = quota::decision(&quota, &app.budget.lock().unwrap(), quota::now());
    let model = eligible_model(app, task, &tasks, &policy)?.to_owned();
    if !app.db.claim_manual(id, &model)? {
        bail!("task state changed; refresh and try again");
    }
    spawn_claimed(app, task.clone(), model);
    Ok(())
}

fn dispatch_once(app: &App) -> Result<()> {
    let _guard = app.dispatch_lock.lock().unwrap();
    if app.db.paused()? {
        return Ok(());
    }
    let quota = app.quota.lock().unwrap().clone();
    let policy = quota::decision(&quota, &app.budget.lock().unwrap(), quota::now());
    let mut tasks = app.db.list()?;
    for index in 0..tasks.len() {
        let task = &tasks[index];
        let Ok(model) = eligible_model(app, task, &tasks, &policy).map(str::to_owned) else {
            continue;
        };
        if !app.db.claim(task.id, &model)? {
            continue;
        }
        spawn_claimed(app, task.clone(), model);
        tasks[index].status = "running".into();
    }
    Ok(())
}
fn refresh_workspace_metadata(db: &Db, task: Task) -> Result<Task> {
    let recorded = db.get(task.id)?;
    Ok(Task {
        worktree: recorded.worktree,
        branch: recorded.branch,
        ..task
    })
}

async fn run_task(app: App, task: Task, model: String) -> Result<()> {
    app.db.event(
        Some(task.id),
        &format!("Workflow attempt {} started", task.attempts + 1),
    )?;
    let worktree = if app.cfg.provider.mode == "codex" {
        Some(workspace::prepare(&app.db, &app.state_dir, &app.cfg.project.repo, &task).await?)
    } else {
        None
    };
    // prepare() records workspace metadata in SQLite. The scheduled Task is
    // an earlier snapshot, so refresh those fields before review.
    let task = if worktree.is_some() {
        refresh_workspace_metadata(&app.db, task)?
    } else {
        task
    };
    let documents = if worktree.is_some() {
        Some(artifacts::new_run(&app.state_dir, task.id)?)
    } else {
        None
    };
    let result = provider::execute(provider::Execution {
        cfg: &app.cfg,
        profile: &app.profile,
        contract: &app.contract,
        db: &app.db,
        task: &task,
        model: &model,
        worktree: worktree.as_deref(),
        state_dir: &app.state_dir,
        documents: documents.as_deref(),
    })
    .await;
    if let (Some(dir), Some(_)) = (documents.as_deref(), worktree.as_deref()) {
        let (label, report) = match &result {
            provider::Outcome::Review(s) => ("Ready for human review", s),
            provider::Outcome::Retry(s) => ("Rework requested", s),
            provider::Outcome::Interrupted(s) => ("Interrupted", s),
            provider::Outcome::Infrastructure(s) => ("Infrastructure failure", s),
            provider::Outcome::Blocked(s) => ("Blocked", s),
        };
        let current_task = app.db.get(task.id)?;
        let evidence = workspace::review_diff(&app.cfg.project.repo, &current_task)
            .await
            .ok();
        let status = evidence
            .as_ref()
            .and_then(|v| v["status"].as_str())
            .unwrap_or("Change status unavailable");
        let checks = app
            .db
            .events(Some(task.id))?
            .into_iter()
            .rev()
            .filter(|e| {
                e.message.starts_with("Passed gate")
                    || e.message.starts_with("Gate ")
                    || e.message.starts_with("Running gate")
                    || e.message.starts_with("Starting independent")
            })
            .map(|e| format!("- {}", e.message.replace('\n', "\n  ")))
            .collect::<Vec<_>>()
            .join("\n");
        let handover = format!(
            "# Task #{} — {}\n\n**Status** {}\n\n## Worker report\n\n{}\n\n## Changed files\n\n```text\n{}\n```\n\n## Verification activity\n\n{}\n\n## Human review\n\nInspect the patch and the evidence above before integrating. Review any unresolved findings and risks.\n",
            task.id, task.title, label, report, status,
            if checks.is_empty() { "No configured gate evidence recorded.".into() } else { checks }
        );
        artifacts::write(dir, "handover.md", &handover)?;
    }
    match result {
        provider::Outcome::Review(msg) => app.db.finish(task.id, "review", &msg, false)?,
        provider::Outcome::Retry(msg) => {
            let another =
                config::route(&app.profile, &task.role, task.attempts + 1, false).is_some();
            app.db.finish(
                task.id,
                if another { "queued" } else { "failed" },
                &msg,
                false,
            )?;
        }
        provider::Outcome::Interrupted(msg) => {
            if app.cfg.provider.mode == "codex" {
                *app.quota.lock().unwrap() =
                    Quota::unknown("Worker interrupted; waiting for refreshed quota");
            }
            app.db.finish(task.id, "interrupted", &msg, true)?;
        }
        provider::Outcome::Infrastructure(msg) => app.db.finish(task.id, "blocked", &msg, true)?,
        provider::Outcome::Blocked(msg) => app.db.finish(task.id, "blocked", &msg, false)?,
    }
    Ok(())
}
fn seed_demo(app: &App) -> Result<()> {
    let role = |r: &str| {
        if app.profile.roles.iter().any(|x| x == r) {
            r.to_owned()
        } else {
            app.profile.roles[0].clone()
        }
    };
    let add = |title: &str, r: &str, priority, dependencies: Vec<i64>| {
        app.db.add(NewTask {
            title: title.into(),
            role: role(r),
            objective: "Demonstration objective; no project work is performed.".into(),
            acceptance: "A simulated result can be reviewed in the dashboard.".into(),
            priority,
            dependencies,
        })
    };
    let a = add("Define application contracts", "architect", 3, vec![])?;
    let b = add("Implement data validation", "native", 2, vec![a])?;
    let c = add("Implement state persistence", "native", 2, vec![a])?;
    add("Configure build pipeline", "integration", 1, vec![])?;
    add("Validate integration scenarios", "qa", 2, vec![b, c])?;
    Ok(())
}

#[cfg(test)]
mod workspace_metadata_tests {
    use super::*;

    #[test]
    fn review_continuation_requires_actionable_findings_and_remaining_budget() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let (_, mut profile, _) = config::load(&root, Path::new("config/factory.toml")).unwrap();
        profile.review_rounds = 3;
        profile.route.insert("architect".into(), "sol".into());
        let db = Db::open(Path::new(":memory:")).unwrap();
        let id = db
            .add(NewTask {
                title: "Contract".into(),
                role: "architect".into(),
                objective: "Define".into(),
                acceptance: "Validate".into(),
                priority: 1,
                dependencies: vec![],
            })
            .unwrap();
        for _ in 0..2 {
            assert!(db.claim_manual(id, "sol").unwrap());
            db.finish(
                id,
                "blocked",
                "Independent review needs human attention (changes)\nFix fixture",
                false,
            )
            .unwrap();
            if db.get(id).unwrap().attempts == 1 {
                assert!(can_continue_review(&profile, &db.get(id).unwrap()));
                db.continue_review(id).unwrap();
            }
        }
        let task = db.get(id).unwrap();
        assert!(can_continue_review(&profile, &task));
        db.continue_review(id).unwrap();
        assert_eq!(db.get(id).unwrap().attempts, 2);
        assert!(db.claim_manual(id, "astra").unwrap());
        db.finish(
            id,
            "blocked",
            "Independent review needs human attention (changes)\nFix fixture",
            false,
        )
        .unwrap();
        assert!(!can_continue_review(&profile, &db.get(id).unwrap()));
        let mut decision = task;
        decision.summary = Some("Implementation brief needs a human decision. NEEDS_HUMAN".into());
        assert!(!can_continue_review(&profile, &decision));
    }

    #[test]
    fn prepared_workspace_is_visible_to_review_without_changing_attempt_index() {
        let db = Db::open(Path::new(":memory:")).unwrap();
        let id = db
            .add(NewTask {
                title: "Test".into(),
                role: "qa".into(),
                objective: "Check".into(),
                acceptance: "Pass".into(),
                priority: 1,
                dependencies: vec![],
            })
            .unwrap();
        let scheduled = db.get(id).unwrap();
        db.workspace(id, "/tmp/task", "factory/task-1").unwrap();
        let refreshed = refresh_workspace_metadata(&db, scheduled).unwrap();
        assert_eq!(refreshed.worktree.as_deref(), Some("/tmp/task"));
        assert_eq!(refreshed.branch.as_deref(), Some("factory/task-1"));
        assert_eq!(refreshed.attempts, 0);
    }
}
