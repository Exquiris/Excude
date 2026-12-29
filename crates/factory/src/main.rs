mod artifacts;
mod autonomy;
mod backend;
mod boundary;
mod config;
mod db;
mod delivery;
mod delivery_fixture;
mod feature;
mod git_snapshot;
mod instance_lock;
#[allow(dead_code)] // Protected authority and VM adapter remain unconnected to live dispatch.
mod lab_authority;
#[allow(dead_code)] // Synthetic controller awaiting a qualified platform adapter.
mod lab_controller;
#[allow(dead_code)] // Synthetic evidence store awaiting a qualified lab lifecycle.
mod lab_evidence;
mod lab_manifest;
mod lab_qualification;
mod lessons;
mod manifest;
mod objective_candidate;
mod objective_plan;
mod observability;
mod provider;
mod quota;
mod registry;
mod review;
mod vm_backend;
mod vm_objective_input;
mod workspace;
use anyhow::{bail, Context, Result};
use axum::{
    extract::{Path as AxumPath, Query, State},
    http::{header, HeaderMap, StatusCode},
    response::{Html, IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use backend::ExecutionBackend;
use config::{Config, Profile};
use db::{Db, NewTask, Task};
use instance_lock::InstanceLock;
use quota::{Decision, Quota};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    io::Read,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};
use tokio::time::{sleep, Duration};

#[derive(Clone)]
struct App {
    root: PathBuf,
    config_path: PathBuf,
    cfg: Arc<Config>,
    budget: Arc<Mutex<config::Budget>>,
    profile: Arc<Profile>,
    contract: Arc<String>,
    db: Db,
    quota: Arc<Mutex<Quota>>,
    state_dir: PathBuf,
    manifests: Option<manifest::ContextFiles>,
    sessions: Arc<Mutex<std::collections::HashMap<i64, tokio::sync::watch::Sender<bool>>>>,
    integration_lock: Arc<tokio::sync::Mutex<()>>,
    dispatch_lock: Arc<Mutex<()>>,
    wake: Arc<tokio::sync::Notify>,
    capacity: Arc<registry::Capacity>,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
struct QuotaWait {
    reason: String,
    expected_reset_at: Option<u64>,
}
#[derive(Serialize)]
struct Dashboard {
    project: String,
    profile: String,
    mode: String,
    roles: Vec<String>,
    approval_roles: Vec<String>,
    routes: std::collections::BTreeMap<String, String>,
    workflows: std::collections::BTreeMap<String, Vec<String>>,
    paused: bool,
    quota: Quota,
    dispatch: Decision,
    quota_wait: Option<QuotaWait>,
    task_quota_waits: std::collections::BTreeMap<i64, QuotaWait>,
    tasks: Vec<Task>,
    objective_tasks: std::collections::BTreeMap<i64, i64>,
    feature_roles: Vec<String>,
    feature_specs: std::collections::BTreeMap<i64, feature::Spec>,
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

fn feature_roles(app: &App) -> Vec<String> {
    if app.cfg.provider.mode != "codex" || app.manifests.is_some() {
        return vec![];
    }
    app.profile
        .roles
        .iter()
        .filter(|role| {
            !app.profile.approval_roles.contains(role)
                && !app.profile.read_only_roles.contains(role)
                && app.profile.verification_available(role)
        })
        .cloned()
        .collect()
}

async fn submit_feature(
    State(app): State<App>,
    headers: HeaderMap,
    Json(mut input): Json<NewTask>,
) -> ApiResult<Json<Value>> {
    local_mutation(&headers, app.cfg.server.port)?;
    if !feature_roles(&app).contains(&input.role) || !input.dependencies.is_empty() {
        return Err(
            anyhow::anyhow!("submit one feature with an eligible trusted-project role").into(),
        );
    }
    if input.acceptance.trim().is_empty() {
        input.acceptance =
            "Meet the approved specification and report verification evidence.".into();
    }
    let id = app.db.add_feature(input)?;
    app.wake.notify_one();
    Ok(Json(json!({"id":id})))
}

async fn feature_progress(
    State(app): State<App>,
    AxumPath(id): AxumPath<i64>,
    headers: HeaderMap,
) -> ApiResult<Json<observability::FeatureProgress>> {
    local_mutation(&headers, app.cfg.server.port)?;
    Ok(Json(observability::feature_progress(&app.db, id)?))
}

fn autonomy_available(app: &App) -> Result<()> {
    if !["mock", "codex"].contains(&app.cfg.provider.mode.as_str()) || app.manifests.is_some() {
        bail!("bounded objectives require a supported non-manifest project profile");
    }
    Ok(())
}
fn mock_autonomy_available(app: &App) -> Result<()> {
    autonomy_available(app)?;
    if app.cfg.provider.mode != "mock" {
        bail!("this scenario uses simulated workers and is available only in mock mode");
    }
    Ok(())
}
async fn list_objectives(State(app): State<App>, headers: HeaderMap) -> ApiResult<Json<Value>> {
    local_mutation(&headers, app.cfg.server.port)?;
    autonomy_available(&app)?;
    let mut value = app.db.objectives()?;
    value["defaults"] = json!({"repository":app.cfg.project.repo.to_string_lossy(),
        "execution":app.cfg.provider.mode,
        "max_workers":app.cfg.budget.max_concurrent_agents,
        "roles":app.profile.roles.iter().filter(|r| !app.profile.approval_roles.contains(r)).collect::<Vec<_>>(),
        "delivery_fixture":delivery::available(&app.cfg, &app.profile)});
    value["execution"] = json!(app.cfg.provider.mode);
    Ok(Json(value))
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ObjectiveMessage {
    kind: String,
    body: String,
    reply_to: Option<i64>,
}
async fn objective_message(
    State(app): State<App>,
    AxumPath(id): AxumPath<i64>,
    headers: HeaderMap,
    Json(message): Json<ObjectiveMessage>,
) -> ApiResult<Json<Value>> {
    local_mutation(&headers, app.cfg.server.port)?;
    autonomy_available(&app)?;
    Ok(Json(
        json!({"id":app.db.objective_message(id,&message.kind,&message.body,message.reply_to)?}),
    ))
}
async fn lesson_metrics(State(app): State<App>, headers: HeaderMap) -> ApiResult<Json<Value>> {
    local_mutation(&headers, app.cfg.server.port)?;
    Ok(Json(
        json!({"metrics":app.db.lesson_metrics()?,"retrospective_signals":app.db.retrospective_signals()?}),
    ))
}
async fn start_objective(
    State(app): State<App>,
    headers: HeaderMap,
    Json(start): Json<autonomy::Start>,
) -> ApiResult<Json<Value>> {
    local_mutation(&headers, app.cfg.server.port)?;
    mock_autonomy_available(&app)?;
    let repo = app.cfg.project.repo.to_string_lossy();
    let id = app.db.start_objective(start, &repo, &app.profile)?;
    app.wake.notify_one();
    Ok(Json(
        json!({"id":id,"authority":"local_api_unverified","execution":"mock_only"}),
    ))
}
async fn submit_delivery(
    State(app): State<App>,
    headers: HeaderMap,
    Json(input): Json<delivery::Submit>,
) -> ApiResult<Json<Value>> {
    local_mutation(&headers, app.cfg.server.port)?;
    mock_autonomy_available(&app)?;
    let id = app.db.submit_delivery(input, &app.cfg, &app.profile)?;
    Ok(Json(
        json!({"id":id,"status":"awaiting_spec","execution":"mock_only"}),
    ))
}

async fn delivery_action(
    State(app): State<App>,
    AxumPath(id): AxumPath<i64>,
    headers: HeaderMap,
    Json(action): Json<delivery::Action>,
) -> ApiResult<Json<Value>> {
    local_mutation(&headers, app.cfg.server.port)?;
    mock_autonomy_available(&app)?;
    let worker = app.clone();
    tokio::task::spawn_blocking(move || {
        let _guard = worker.dispatch_lock.lock().unwrap();
        worker
            .db
            .delivery_action(id, action, &worker.cfg, &worker.profile, &worker.state_dir)
    })
    .await
    .context("fixture objective action failed")??;
    app.wake.notify_one();
    Ok(Json(json!({"ok":true,"authority":"local_api_unverified"})))
}

async fn import_objective_plan(
    State(app): State<App>,
    headers: HeaderMap,
    Json(plan): Json<objective_plan::Plan>,
) -> ApiResult<Json<Value>> {
    local_mutation(&headers, app.cfg.server.port)?;
    autonomy_available(&app)?;
    let _guard = app.dispatch_lock.lock().unwrap();
    let result = if app.cfg.provider.mode == "codex" {
        app.db.import_live_plan(&plan, &app.cfg, &app.profile)?
    } else {
        app.db.import_mock_plan(&plan, &app.cfg, &app.profile)?
    };
    Ok(Json(result))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ObjectiveDraftRequest {
    prompt: String,
    title: Option<String>,
    max_workers: Option<usize>,
    max_followups: Option<usize>,
    max_depth: Option<usize>,
}

async fn draft_objective_plan(
    State(app): State<App>,
    headers: HeaderMap,
    Json(input): Json<ObjectiveDraftRequest>,
) -> ApiResult<Json<Value>> {
    local_mutation(&headers, app.cfg.server.port)?;
    autonomy_available(&app)?;
    if input.prompt.trim().is_empty() || input.prompt.len() > 32_000 {
        return Err(anyhow::anyhow!("prompt must contain 1–32,000 bytes").into());
    }
    if input
        .max_workers
        .is_some_and(|workers| !(1..=app.cfg.budget.max_concurrent_agents).contains(&workers))
    {
        return Err(anyhow::anyhow!(
            "max_workers must be between 1 and the selected project's configured worker limit"
        )
        .into());
    }
    let role_is_eligible = |role: &str| {
        app.profile.roles.iter().any(|allowed| allowed == role)
            && !app
                .profile
                .approval_roles
                .iter()
                .any(|reserved| reserved == role)
            && !app
                .profile
                .read_only_roles
                .iter()
                .any(|reserved| reserved == role)
            && app.profile.verification_available(role)
    };
    let role = ["native", "gameplay", "backend", "frontend", "implementer"]
        .into_iter()
        .find(|role| role_is_eligible(role))
        .or_else(|| {
            app.profile
                .roles
                .iter()
                .find(|role| role_is_eligible(role))
                .map(String::as_str)
        })
        .map(str::to_owned)
        .ok_or_else(|| {
            anyhow::anyhow!("project profile has no allowed role with required verification")
        })?;
    let title = input
        .title
        .filter(|value| !value.trim().is_empty())
        .unwrap_or_else(|| {
            input
                .prompt
                .lines()
                .next()
                .unwrap_or("Collaborative objective")
                .trim()
                .chars()
                .take(200)
                .collect()
        });
    let plan = objective_plan::Plan {
        version: 1,
        title,
        repository: app.cfg.project.repo.to_string_lossy().into_owned(),
        max_workers: input.max_workers.unwrap_or(2).min(app.cfg.budget.max_concurrent_agents),
        max_attempts: 2,
        timeout_secs: app.cfg.provider.timeout_secs,
        max_followups: input.max_followups.unwrap_or(0),
        max_depth: input.max_depth.unwrap_or_else(|| if input.max_followups.unwrap_or(0) > 0 { 1 } else { 0 }),
        write_paths: Default::default(),
        tasks: vec![
            objective_plan::PlanTask {
                key: "implementation_a".into(),
                title: "Implement one independently reviewable part".into(),
                role: role.clone(),
                objective: format!("Implement one independently reviewable part of this objective. Scope: requested behaviour in the selected project. Exclude unrelated refactors, policy and permission changes, publishing, and automatic integration. User request: {}", input.prompt),
                acceptance: "Implement the assigned part with focused changes and report changed files and evidence.".into(),
                depends_on: vec![],
            },
            objective_plan::PlanTask {
                key: "implementation_b".into(),
                title: "Implement another independently reviewable part".into(),
                role: role.clone(),
                objective: format!("Implement another independently reviewable part of this objective. Coordinate through the approved task boundaries; do not duplicate implementation_a. Scope: requested behaviour in the selected project. Exclude unrelated refactors, policy and permission changes, publishing, and automatic integration. User request: {}", input.prompt),
                acceptance: "Avoid duplicating implementation_a; report changed files and evidence.".into(),
                depends_on: vec![],
            },
            objective_plan::PlanTask {
                key: "final_verification".into(),
                title: "Review and verify the objective".into(),
                role,
                objective: format!("Review both implementation tasks against the complete objective and identify unresolved human decisions. Final integration remains an explicit operator decision. User request: {}", input.prompt),
                acceptance: "Check the objective criteria, run configured verification gates, and record risks and unresolved decisions.".into(),
                depends_on: vec!["implementation_a".into(), "implementation_b".into()],
            },
        ],
    };
    let validation = match objective_plan::validate(&plan, &app.cfg, &app.profile) {
        Ok(order) => json!({"valid":true,"task_order":order,"blockers":[]}),
        Err(error) => json!({"valid":false,"task_order":[],"blockers":[format!("{error:#}")]}),
    };
    Ok(Json(json!({
        "project":{"name":app.cfg.project.name,"repository":app.cfg.project.repo},
        "draft_kind":"static_template_fallback",
        "planner_available":false,
        "specification":{
            "objective":input.prompt,
            "intended_outcome":"Deliver the requested capability and provide reviewable verification evidence.",
            "scope":"Implement the prompt's requested behaviour within the selected project.",
            "exclusions":"No unrelated refactors, policy changes, permission changes, publishing, or automatic integration.",
            "acceptance_criteria":["The requested behaviour is implemented.","Configured verification gates pass or report concrete blockers.","Independent review resolves findings or escalates them."],
            "estimated_scope":"Three planned tasks: two independent initial work streams and one final verification task. The static fallback may need task-specific refinement.",
            "risks":["The template cannot infer feature boundaries from prose; the two broad implementation tasks may overlap until refined."],
            "human_decision_points":["Review and approve this specification before submission.","Review and approve final integration separately."]
        },
        "plan":plan,
        "validation":validation,
        "dispatch":"paused_on_submission"
    })))
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ObjectiveAction {
    action: String,
    decision: Option<String>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ObjectiveAmendment {
    expected_revision: i64,
    contract: autonomy::Contract,
    reason: String,
    #[serde(default)]
    retry_proposals: Vec<i64>,
}
async fn amend_objective(
    State(app): State<App>,
    AxumPath(id): AxumPath<i64>,
    headers: HeaderMap,
    Json(amendment): Json<ObjectiveAmendment>,
) -> ApiResult<Json<Value>> {
    local_mutation(&headers, app.cfg.server.port)?;
    mock_autonomy_available(&app)?;
    let _guard = app.dispatch_lock.lock().unwrap();
    let revision = app.db.amend_objective(
        id,
        amendment.expected_revision,
        amendment.contract,
        &amendment.reason,
        &amendment.retry_proposals,
        &app.cfg.project.repo.to_string_lossy(),
        &app.profile,
    )?;
    Ok(Json(
        json!({"revision":revision,"authority":"local_api_unverified","status":"paused"}),
    ))
}

async fn integrate_live_objective(app: &App, objective_id: i64) -> Result<()> {
    let mapping = app.db.managed_tasks()?;
    let all_tasks = app.db.list()?;
    let tasks: Vec<_> = all_tasks
        .into_iter()
        .filter(|task| mapping.get(&task.id) == Some(&objective_id))
        .collect();
    anyhow::ensure!(!tasks.is_empty(), "objective has no task graph");
    anyhow::ensure!(
        tasks.iter().all(|task| task.status == "completed"),
        "all objective tasks must pass review before integration"
    );
    let depended_on: std::collections::BTreeSet<i64> = tasks
        .iter()
        .flat_map(|task| task.dependencies.iter().copied())
        .collect();
    let terminals: Vec<_> = tasks
        .iter()
        .filter(|task| !depended_on.contains(&task.id))
        .collect();
    anyhow::ensure!(
        terminals.len() == 1,
        "live objective must have one final task branch"
    );
    let final_task = terminals[0];
    let staged = workspace::StagedIntegration::create(
        &app.cfg.project.repo,
        &app.state_dir,
        final_task,
        &app.db,
    )
    .await?;
    app.db.event(
        Some(final_task.id),
        "Objective integration verification started",
    )?;
    let gates = provider::run_gates_with_evidence(
        &app.cfg,
        &app.profile,
        &app.db,
        final_task,
        &staged.path(),
        None,
    )
    .await?;
    anyhow::ensure!(!gates.is_empty(), "no objective integration gates ran");
    staged.validate(&app.cfg.project.repo, final_task).await?;
    staged
        .apply(&app.cfg.project.repo, &app.state_dir, final_task, &app.db)
        .await?;
    for task in &tasks {
        workspace::remove_integrated(&app.cfg.project.repo, task).await?;
    }
    app.db.record_live_integration(objective_id, "accept")?;
    app.db.event(
        Some(final_task.id),
        &format!(
            "Objective integration verified and accepted; gates: {}",
            gates.join(", ")
        ),
    )?;
    Ok(())
}

async fn objective_action(
    State(app): State<App>,
    AxumPath(id): AxumPath<i64>,
    headers: HeaderMap,
    Json(action): Json<ObjectiveAction>,
) -> ApiResult<Json<Value>> {
    local_mutation(&headers, app.cfg.server.port)?;
    autonomy_available(&app)?;
    let _integration = app.integration_lock.try_lock().map_err(|_| {
        anyhow::anyhow!("another integration is in progress; try again after it finishes")
    })?;
    if action.action == "accept" && app.cfg.provider.mode == "codex" {
        let decision = action.decision.as_deref().unwrap_or("");
        if decision.trim().is_empty() || decision.len() > 4000 {
            return Err(anyhow::anyhow!("a bounded integration decision is required").into());
        }
        let objective_list = app.db.objectives()?;
        let status = objective_list["objectives"]
            .as_array()
            .and_then(|items| items.iter().find(|item| item["id"] == id))
            .and_then(|item| item["status"].as_str())
            .context("objective not found")?;
        if status != "ready" {
            return Err(anyhow::anyhow!("objective is not awaiting integration").into());
        }
        integrate_live_objective(&app, id).await?;
    }
    let _dispatch = app.dispatch_lock.lock().unwrap();
    app.db
        .objective_action(id, &action.action, action.decision.as_deref())?;
    if action.action == "reject" && app.cfg.provider.mode == "codex" {
        app.db.record_live_integration(id, "reject")?;
    }
    app.wake.notify_one();
    Ok(Json(json!({"ok":true,"authority":"local_api_unverified"})))
}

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
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().is_some_and(|arg| arg == "objective") {
        return run_objective_command(&args[1..]);
    }
    if args
        .first()
        .is_some_and(|arg| matches!(arg.as_str(), "projects" | "task" | "skill"))
    {
        return run_excude_command(&args);
    }
    if args.first().is_some_and(|arg| arg == "config") {
        return run_config_command(&args[1..]);
    }
    if args.first().is_some_and(|arg| arg == "overview") {
        if args.iter().any(|arg| arg == "--help" || arg == "-h") {
            println!("Usage: excude overview start [--config PATH] [--live]\n\nStarts the local multi-project overview in the foreground. Without ~/.excude/config.yaml, it uses config/factory.toml (mock mode). For live Codex dispatch, select a config with provider.mode=codex and pass --live explicitly.");
            return Ok(());
        }
        anyhow::ensure!(
            args.get(1).is_some_and(|action| action == "start"),
            "usage: excude overview start [--config PATH] [--live]"
        );
        args.drain(0..2);
        args.insert(0, "--factory-only".into());
    }
    if args.iter().any(|a| a == "--help" || a == "-h") {
        print_help();
        return Ok(());
    }
    let working_root = std::env::current_dir()?.canonicalize()?;
    let (mut root, mut path) = if args.iter().any(|argument| argument == "--config") {
        (working_root.clone(), PathBuf::from("config/factory.toml"))
    } else {
        resolve_factory_config(None)?
    };
    let mut live = false;
    let mut factory_only = false;
    let mut check_plan: Option<PathBuf> = None;
    let mut verify_vm_input = false;
    let mut verify_vm_executor = false;
    let mut stage_candidate = None;
    let mut qualify_vm = false;
    let mut check_lab = None;
    let mut check_lab_cleanup = None;
    let mut check_vm_preflight = false;
    let mut demo_lab = false;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--config" => {
                i += 1;
                path = PathBuf::from(args.get(i).context("--config needs a path")?);
                root = working_root.clone();
            }
            "--live" => live = true,
            "--factory-only" => factory_only = true,
            "--qualify-vm" => qualify_vm = true,
            "--verify-vm-input" => verify_vm_input = true,
            "--verify-vm-executor" => verify_vm_executor = true,
            "--check-vm-preflight" => check_vm_preflight = true,
            "--demo-lab-controller" => demo_lab = true,
            "--check-lab-manifest" => {
                i += 1;
                check_lab = Some(PathBuf::from(
                    args.get(i)
                        .context("--check-lab-manifest needs a JSON file")?,
                ));
            }
            "--check-lab-cleanup" => {
                i += 1;
                let manifest = PathBuf::from(
                    args.get(i)
                        .context("--check-lab-cleanup needs a manifest path")?,
                );
                i += 1;
                let report = PathBuf::from(
                    args.get(i)
                        .context("--check-lab-cleanup needs a report path")?,
                );
                check_lab_cleanup = Some((manifest, report));
            }
            "--stage-objective-candidate" => {
                let paths = args.get(i + 1..i + 4).context(
                    "--stage-objective-candidate needs plan, result and new directory paths",
                )?;
                stage_candidate = Some((
                    PathBuf::from(&paths[0]),
                    PathBuf::from(&paths[1]),
                    PathBuf::from(&paths[2]),
                ));
                i += 3;
            }
            "--check-objective-plan" => {
                i += 1;
                check_plan = Some(PathBuf::from(
                    args.get(i)
                        .context("--check-objective-plan needs a JSON file")?,
                ));
            }
            unknown => bail!("unknown argument: {unknown}"),
        }
        i += 1;
    }
    anyhow::ensure!(
        !factory_only
            || !(qualify_vm
                || verify_vm_input
                || verify_vm_executor
                || check_vm_preflight
                || demo_lab
                || check_plan.is_some()
                || check_lab.is_some()
                || check_lab_cleanup.is_some()),
        "--factory-only starts the dashboard and cannot be combined with qualification or diagnostic commands"
    );
    if let Some((plan, artifact, directory)) = stage_candidate {
        anyhow::ensure!(
            !live
                && !qualify_vm
                && !verify_vm_input
                && !verify_vm_executor
                && !check_vm_preflight
                && !demo_lab
                && check_plan.is_none()
                && check_lab.is_none()
                && check_lab_cleanup.is_none(),
            "Candidate staging cannot be combined with dispatch or other checks"
        );
        let (cfg, profile, contract) = config::load(&root, &path)?;
        let checked = objective_plan::check(
            &root.join(plan),
            &root.join(&path),
            &cfg,
            &profile,
            &contract,
        )
        .await?;
        let report =
            objective_candidate::stage(&checked, &root.join(artifact), &root.join(directory))
                .await?;
        println!("{}", serde_json::to_string_pretty(&report)?);
        return Ok(());
    }
    if verify_vm_input || verify_vm_executor {
        anyhow::ensure!(
            !(verify_vm_input && verify_vm_executor)
                && check_plan.is_some()
                && !live
                && !qualify_vm
                && !check_vm_preflight
                && !demo_lab
                && check_lab.is_none()
                && check_lab_cleanup.is_none(),
            "Choose one VM verification with --check-objective-plan and no dispatch or other checks"
        );
    }
    if demo_lab {
        anyhow::ensure!(
            !live
                && !qualify_vm
                && !check_vm_preflight
                && check_plan.is_none()
                && check_lab.is_none()
                && check_lab_cleanup.is_none(),
            "synthetic lab demo cannot start execution"
        );
        println!(
            "{}",
            serde_json::to_string_pretty(&lab_controller::synthetic_demo()?)?
        );
        return Ok(());
    }
    if let Some(file) = check_lab {
        anyhow::ensure!(
            !live
                && !qualify_vm
                && !check_vm_preflight
                && check_plan.is_none()
                && check_lab_cleanup.is_none(),
            "lab manifest check cannot start execution"
        );
        use std::io::Read;
        let mut bytes = Vec::new();
        std::fs::File::open(file)?
            .take(65537)
            .read_to_end(&mut bytes)?;
        println!(
            "{}",
            serde_json::to_string_pretty(&lab_manifest::check(&bytes)?)?
        );
        return Ok(());
    }
    if let Some((manifest_path, report_path)) = check_lab_cleanup {
        anyhow::ensure!(
            !live
                && !qualify_vm
                && !check_vm_preflight
                && check_plan.is_none()
                && check_lab.is_none(),
            "lab cleanup verification is report-only and cannot be combined with execution options"
        );
        let manifest = std::fs::read(manifest_path).context("reading lab manifest")?;
        let report: lab_qualification::Report = serde_json::from_slice(
            &std::fs::read(report_path).context("reading synthetic qualification report")?,
        )
        .context("invalid synthetic qualification report")?;
        let result = lab_qualification::verify(&manifest, &report)?;
        println!("{}", serde_json::to_string_pretty(&result)?);
        anyhow::ensure!(
            result.status == lab_qualification::Status::Verified,
            "lab run quarantined by qualification or cleanup verification"
        );
        return Ok(());
    }
    if check_vm_preflight {
        anyhow::ensure!(
            !live && !qualify_vm && check_plan.is_none() && check_lab.is_none(),
            "VM preflight is read-only and cannot be combined with execution options"
        );
        let lab = root.join("target/vm-qualification");
        let qualification: serde_json::Value = serde_json::from_slice(
            &std::fs::read(lab.join("qualification.json"))
                .context("reading VM qualification report")?,
        )
        .context("invalid VM qualification report")?;
        let task_report: serde_json::Value = serde_json::from_slice(
            &std::fs::read(lab.join("factory-task-report.json"))
                .context("reading VM factory task report")?,
        )
        .context("invalid VM factory task report")?;
        let (cfg, profile, _) = config::load(&root, &path)?;
        let expected_manifest =
            vm_backend::expected_manifest(&root, &path, &cfg.project.profile, &profile)?;
        let result = vm_backend::preflight_reports(
            &qualification,
            &task_report,
            &std::fs::read(lab.join("vmlinuz")).context("reading pinned VM kernel")?,
            &std::fs::read(lab.join("initrd.gz")).context("reading pinned VM initrd")?,
            &std::fs::read(lab.join("result.txt")).context("reading VM result artifact")?,
            &expected_manifest,
        )?;
        println!("{}", serde_json::to_string_pretty(&result)?);
        return Ok(());
    }
    let (cfg, profile, contract) = config::load(&root, &path)?;
    if qualify_vm {
        if live || check_plan.is_some() || cfg.provider.mode != "mock" {
            bail!("VM qualification requires mock configuration and cannot enable live execution");
        }
        return vm_backend::qualify_task(&root, &path, &cfg.project.profile, &profile);
    }
    if let Some(plan) = check_plan {
        if live {
            bail!("plan checking cannot enable live execution");
        }
        let mut checked = objective_plan::check(
            &root.join(plan),
            &root.join(&path),
            &cfg,
            &profile,
            &contract,
        )
        .await?;
        if verify_vm_input || verify_vm_executor {
            let snapshot = checked.snapshot.as_ref().with_context(|| {
                format!(
                    "source snapshot unavailable: {}",
                    checked.report["source_snapshot_error"]
                )
            })?;
            let result =
                vm_objective_input::check(&root, &checked.head, snapshot, verify_vm_executor)
                    .await?;
            checked.report["vm_input_verification"] = result;
            if verify_vm_executor {
                checked.report["limits"] = json!("The isolated executor ran a fixed diagnostic. No inference turn, project gate, or approval was started.");
            }
        }
        println!("{}", serde_json::to_string_pretty(&checked.report)?);
        if !verify_vm_input && !verify_vm_executor && checked.report["execution_ready"] != true {
            bail!("objective execution blocked by missing authority and containment capabilities");
        }
        return Ok(());
    }
    if cfg.provider.mode == "codex" {
        if profile.manifest_required {
            backend::LegacyCodexBackend.preflight(&["isolated_execution".into()])?;
            bail!("manifest-required live dispatch is disabled");
        }
        if profile.mock_only {
            bail!("selected profile permits mock execution only; live execution requires independent review");
        }
        if !live {
            bail!("Live mode requires explicit --live");
        }
        if !factory_only {
            workspace::validate_repo(&cfg.project.repo)
                .await
                .with_context(|| {
                    format!(
                        "configure project.repo to an existing, initialized Git repository (current value: {})",
                        cfg.project.repo.display()
                    )
                })?;
        }
    } else if live {
        bail!("--live requires provider.mode=codex");
    }
    let port = cfg.server.port;
    let capacity = Arc::new(registry::Capacity::new(cfg.budget.max_concurrent_agents));
    let namespace = factory_only.then(|| "factory-registry-context".to_owned());
    let (app, lock) = open_project(
        root.clone(),
        path.clone(),
        cfg,
        profile,
        contract,
        live,
        !factory_only,
        namespace,
        capacity.clone(),
        None,
    )
    .await?;
    let registry = registry::Registry::open(app.clone(), lock, live, factory_only).await?;
    let routes = registry::gateway(registry.clone());
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", port)).await?;
    println!(
        "Factory dashboard: http://127.0.0.1:{} ({})",
        port, app.cfg.provider.mode
    );
    // On orderly shutdown stop dispatch; in-flight tasks are recovered as interrupted on next startup.
    axum::serve(listener, routes)
        .with_graceful_shutdown(async move {
            let _ = tokio::signal::ctrl_c().await;
            registry.pause_all_for_shutdown();
        })
        .await?;
    Ok(())
}

fn print_help() {
    println!(
        r#"Excude — local agent factory

Usage: excude <command> [options]

Commands:
  overview start       Start the local multi-project overview
  config init/show/set Manage the global factory config
  projects list        List registered projects
  task create          Create one task in a selected project
  objective create     Draft and submit a collaborative objective
  objective submit     Submit a reviewed multi-task plan file
  skill install        Install the reusable Codex skill

Run `excude <command> --help` for command options.

Legacy server and diagnostics:
  --live, --factory-only, --check-objective-plan, --stage-objective-candidate,
  --check-lab-manifest, --check-lab-cleanup, --check-vm-preflight"#
    );
}

fn run_objective_command(args: &[String]) -> Result<()> {
    if args.iter().any(|arg| arg == "--help" || arg == "-h") {
        match args.first().map(String::as_str) {
            Some("submit") => println!("Usage: excude objective submit --project ID_OR_NAME --plan-file PATH [--config PATH] [--submit] [--json]\n\nSubmits a version 1 multi-task plan after profile and graph validation. Submission stays paused."),
            _ => println!("Usage: excude objective create PROMPT|--prompt-file PATH --project ID_OR_NAME [options]\n\nOptions: --config PATH, --title TITLE, --max-workers N, --max-followups N, --max-depth N, --dry-run, --json, --submit\n\nDrafts a reviewable objective. Submission stays paused; --submit confirms the displayed plan."),
        }
        return Ok(());
    }
    if args.first().is_some_and(|arg| arg == "submit") {
        return run_objective_plan_submit(&args[1..]);
    }
    anyhow::ensure!(args.first().is_some_and(|arg| arg == "create"), "usage: excude objective create <prompt> [--project ID_OR_NAME] [--prompt-file PATH] [--title TITLE] [--max-workers N] [--max-followups N] [--max-depth N] [--dry-run] [--json] [--submit]");
    let options = parse_objective_args(&args[1..])?;
    let ObjectiveOptions {
        config_path,
        prompt,
        prompt_file,
        project,
        title,
        max_workers,
        max_followups,
        max_depth,
        dry_run,
        json_output,
        submit,
    } = options;
    let prompt = read_objective_prompt(prompt, prompt_file)?;
    anyhow::ensure!(!prompt.trim().is_empty(), "prompt is empty");
    let (root, selected_config) = resolve_factory_config(config_path.as_deref())?;
    let (cfg, _, _) = config::load(&root, &selected_config)?;
    let mut client = ObjectiveApi::new(cfg.server.port);
    let overview = client.get("/api/factory", None)?;
    let projects = overview["projects"]
        .as_array()
        .context("factory overview has no projects array")?;
    let selected = match project {
        Some(selector) => {
            let matches: Vec<&Value> = projects
                .iter()
                .filter(|candidate| {
                    candidate["id"]
                        .as_i64()
                        .is_some_and(|id| id.to_string() == selector)
                        || candidate["name"]
                            .as_str()
                            .is_some_and(|name| name.eq_ignore_ascii_case(&selector))
                })
                .collect();
            anyhow::ensure!(
                matches.len() == 1,
                if matches.is_empty() {
                    format!("no registered project matches '{selector}'")
                } else {
                    format!("project name '{selector}' is ambiguous; use its numeric ID")
                }
            );
            matches[0]
        }
        None => {
            let id = overview["default_project_id"].as_i64().context(
                "multi-project factory requires --project with a registered project ID or name",
            )?;
            projects
                .iter()
                .find(|candidate| candidate["id"].as_i64() == Some(id))
                .context("default project is unavailable")?
        }
    };
    anyhow::ensure!(
        selected["available"] == true && selected["archived"] != true,
        "selected project is unavailable or archived"
    );
    client.project_id = selected["id"].as_i64();
    let mut draft_request = json!({"prompt":prompt});
    if let Some(value) = title {
        draft_request["title"] = json!(value);
    }
    if let Some(value) = max_workers {
        draft_request["max_workers"] = json!(value);
    }
    if let Some(value) = max_followups {
        draft_request["max_followups"] = json!(value);
    }
    if let Some(value) = max_depth {
        draft_request["max_depth"] = json!(value);
    }
    let draft = client.post("/api/objectives/draft", draft_request)?;
    anyhow::ensure!(
        draft["validation"]["valid"] == true,
        "draft validation failed: {}",
        draft["validation"]["blockers"]
    );
    if dry_run || (json_output && !submit) {
        println!("{}", serde_json::to_string_pretty(&draft)?);
        return Ok(());
    }
    if !json_output {
        println!("Project: {} (id {})", selected["name"], selected["id"]);
        println!(
            "Draft type: static template fallback; review and refine this plan before submission."
        );
        println!("{}", serde_json::to_string_pretty(&draft["specification"])?);
        println!(
            "Task graph: {}",
            serde_json::to_string_pretty(&draft["plan"]["tasks"])?
        );
        if !submit {
            use std::io::Write;
            print!("Submit this validated specification paused? Type 'submit' to continue: ");
            std::io::stdout().flush()?;
            let mut answer = String::new();
            std::io::stdin().read_line(&mut answer)?;
            if answer.trim() != "submit" {
                println!("Draft not submitted.");
                return Ok(());
            }
        }
    }
    let result = client.post("/api/objectives/import-plan", draft["plan"].clone())?;
    if json_output {
        println!(
            "{}",
            serde_json::to_string_pretty(
                &json!({"project":selected,"draft":draft,"objective":result,"status":"paused","dispatch":"paused"})
            )?
        );
    } else {
        println!("Created objective {} for {}. Status: paused. Inspect it in the Objectives view or with MCP objective_progress.", result["id"], selected["name"]);
    }
    Ok(())
}

fn run_objective_plan_submit(args: &[String]) -> Result<()> {
    let mut config_path = None;
    let mut project = None;
    let mut plan_file = None;
    let mut json_output = false;
    let mut submit = false;
    let mut index = 0;
    while index < args.len() {
        let option = args[index].as_str();
        match option {
            "--json" => json_output = true,
            "--submit" => submit = true,
            "--config" => {
                index += 1;
                config_path = Some(PathBuf::from(
                    args.get(index).context("--config requires a path")?,
                ));
            }
            "--project" | "--plan-file" => {
                index += 1;
                let value = args
                    .get(index)
                    .context("objective submit option requires a value")?;
                if option == "--project" {
                    project = Some(value.clone());
                } else {
                    plan_file = Some(PathBuf::from(value));
                }
            }
            unknown => anyhow::bail!("unknown objective submit option: {unknown}"),
        }
        index += 1;
    }
    let project = project.context("--project is required")?;
    let plan_path = plan_file.context("--plan-file is required")?;
    let bytes = std::fs::read(&plan_path)
        .with_context(|| format!("reading objective plan {}", plan_path.display()))?;
    anyhow::ensure!(bytes.len() <= 1_000_000, "objective plan exceeds 1 MB");
    let plan: Value = serde_json::from_slice(&bytes).context("invalid objective plan JSON")?;
    let api = cli_api(config_path.as_deref())?;
    let registered = cli_project(&api, &project)?;
    if !submit {
        println!("Project: {} (id {})", registered["name"], registered["id"]);
        println!("Plan file: {}", plan_path.display());
        println!("{}", serde_json::to_string_pretty(&plan)?);
        println!("The factory revalidates this graph and stores it paused. It will not enable or resume dispatch.");
        use std::io::Write;
        print!("Submit this objective? Type 'submit' to continue: ");
        std::io::stdout().flush()?;
        let mut answer = String::new();
        std::io::stdin().read_line(&mut answer)?;
        if answer.trim() != "submit" {
            println!("Objective not submitted.");
            return Ok(());
        }
    }
    let mut scoped = api;
    scoped.project_id = registered["id"].as_i64();
    let result = scoped.post("/api/objectives/import-plan", plan)?;
    if json_output {
        println!(
            "{}",
            serde_json::to_string_pretty(
                &json!({"project":registered,"objective":result,"status":"paused","dispatch":"paused","validation":{"valid":true}})
            )?
        );
    } else {
        println!(
            "Submitted objective {} to {}. Status: paused.",
            result["id"], registered["name"]
        );
    }
    Ok(())
}

fn run_excude_command(args: &[String]) -> Result<()> {
    if args.iter().any(|arg| arg == "--help" || arg == "-h") {
        match args.first().map(String::as_str) {
            Some("projects") => println!("Usage: excude projects list [--config PATH] [--json]\n\nLists registered projects and their availability."),
            Some("task") => println!("Usage: excude task create --project ID_OR_NAME --title TITLE --role ROLE --objective TEXT --acceptance TEXT [options]\n\nOptions: --config PATH, --priority N, --depends-on ID,ID, --dry-run, --submit\n\nTask creation asks for confirmation because an active factory can dispatch it."),
            Some("skill") => println!("Usage: excude skill install [--user|--project] [--force]\n\nInstalls the bundled excude skill for the current user or project. Existing content is preserved unless --force is passed."),
            _ => print_help(),
        }
        return Ok(());
    }
    match args.first().map(String::as_str) {
        Some("projects") if args.get(1).is_some_and(|action| action == "list") => {
            let mut json_output = false;
            let mut config_path = None;
            let mut index = 2;
            while index < args.len() {
                match args[index].as_str() {
                    "--json" => json_output = true,
                    "--config" => {
                        index += 1;
                        config_path = Some(PathBuf::from(
                            args.get(index).context("--config requires a path")?,
                        ));
                    }
                    unknown => anyhow::bail!("unknown projects list option: {unknown}"),
                }
                index += 1;
            }
            let (root, config_file) = resolve_factory_config(config_path.as_deref())?;
            let (cfg, _, _) = config::load(&root, &config_file)?;
            let api = ObjectiveApi::new(cfg.server.port);
            let projects = match api.get("/api/factory", None) {
                Ok(overview) => overview["projects"]
                    .as_array()
                    .context("factory overview has no projects array")?
                    .clone(),
                Err(error) if is_connection_refused(&error) => {
                    read_offline_projects(&root, &config_file, &cfg)?
                }
                Err(error) => return Err(error),
            };
            if json_output {
                println!("{}", serde_json::to_string_pretty(&projects)?);
            } else if projects.is_empty() {
                println!("No projects are registered.");
            } else {
                println!("ID  NAME  STATUS  PROFILE  REPOSITORY");
                for project in &projects {
                    println!("{}  {}  {}  {}  {}", project["id"], project["name"].as_str().unwrap_or("unknown"),
                        project["status"].as_str().unwrap_or_else(|| if project["available"] == true { "available" } else { "unavailable" }),
                        project["profile"].as_str().unwrap_or("unknown"),
                        project["repository"].as_str().unwrap_or("unknown"));
                }
            }
            Ok(())
        }
        Some("task") if args.get(1).is_some_and(|action| action == "create") => {
            run_task_create(&args[2..])
        }
        Some("skill") if args.get(1).is_some_and(|action| action == "install") => {
            run_skill_install(&args[2..])
        }
        _ => anyhow::bail!("usage: excude projects list [--json] | task create ... | skill install [--user|--project] [--force]"),
    }
}

fn is_connection_refused(error: &anyhow::Error) -> bool {
    error.chain().any(|cause| {
        cause
            .downcast_ref::<std::io::Error>()
            .is_some_and(|io_error| {
                matches!(
                    io_error.kind(),
                    std::io::ErrorKind::ConnectionRefused | std::io::ErrorKind::PermissionDenied
                )
            })
    })
}

fn read_offline_projects(root: &Path, config_path: &Path, cfg: &Config) -> Result<Vec<Value>> {
    let state_dir = root
        .join(".factory")
        .join(&cfg.provider.mode)
        .join("factory-registry-context");
    let database_path = state_dir.join("factory.db");
    anyhow::ensure!(
        database_path.is_file(),
        "factory is stopped and no local project registry exists at {}; start the overview once to initialize it",
        database_path.display()
    );
    let connection = rusqlite::Connection::open_with_flags(
        &database_path,
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .with_context(|| {
        format!(
            "opening local registry {} read-only",
            database_path.display()
        )
    })?;
    let mut statement = connection
        .prepare("SELECT id, name, config, archived FROM factory_projects ORDER BY id")?;
    let rows = statement.query_map([], |row| {
        let id: i64 = row.get(0)?;
        let name: String = row.get(1)?;
        let project_config: String = row.get(2)?;
        let archived: bool = row.get(3)?;
        Ok(json!({
            "id": id,
            "name": name,
            "config": project_config,
            "archived": archived,
            "available": false,
            "status": if archived { "archived" } else { "factory_unreachable" },
            "profile": "unknown",
            "repository": "unknown",
            "registry_source": "local_database",
            "factory_config": config_path.display().to_string(),
        }))
    })?;
    rows.collect::<rusqlite::Result<Vec<_>>>()
        .context("reading the local project registry")
}

fn cli_api(config_path: Option<&Path>) -> Result<ObjectiveApi> {
    let (root, selected_config) = resolve_factory_config(config_path)?;
    let (cfg, _, _) = config::load(&root, &selected_config)?;
    Ok(ObjectiveApi::new(cfg.server.port))
}

fn cli_project(api: &ObjectiveApi, selector: &str) -> Result<Value> {
    anyhow::ensure!(
        !selector.trim().is_empty(),
        "project ID or name is required"
    );
    let overview = api.get("/api/factory", None)?;
    let projects = overview["projects"]
        .as_array()
        .context("factory overview has no projects array")?;
    let matches: Vec<&Value> = projects
        .iter()
        .filter(|project| {
            project["id"]
                .as_i64()
                .is_some_and(|id| id.to_string() == selector)
                || project["name"]
                    .as_str()
                    .is_some_and(|name| name.eq_ignore_ascii_case(selector))
        })
        .collect();
    anyhow::ensure!(
        matches.len() == 1,
        if matches.is_empty() {
            format!("no registered project matches '{selector}'")
        } else {
            format!("project name '{selector}' is ambiguous; use its numeric ID")
        }
    );
    let project = matches[0];
    anyhow::ensure!(
        project["available"] == true && project["archived"] != true,
        "selected project is unavailable or archived"
    );
    Ok(project.clone())
}

fn run_task_create(args: &[String]) -> Result<()> {
    let mut config_path = None;
    let mut project = None;
    let mut title = None;
    let mut role = None;
    let mut objective = None;
    let mut acceptance = None;
    let mut priority = 1_i64;
    let mut dependencies = Vec::new();
    let mut dry_run = false;
    let mut submit = false;
    let mut index = 0;
    while index < args.len() {
        let option = args[index].as_str();
        if matches!(option, "--dry-run" | "--submit") {
            dry_run |= option == "--dry-run";
            submit |= option == "--submit";
            index += 1;
            continue;
        }
        index += 1;
        let value = args.get(index).context("task option requires a value")?;
        match option {
            "--project" => project = Some(value.clone()),
            "--title" => title = Some(value.clone()),
            "--role" => role = Some(value.clone()),
            "--objective" => objective = Some(value.clone()),
            "--acceptance" => acceptance = Some(value.clone()),
            "--priority" => priority = value.parse().context("invalid --priority")?,
            "--config" => config_path = Some(PathBuf::from(value)),
            "--depends-on" => {
                dependencies = value
                    .split(',')
                    .map(|item| {
                        item.parse::<i64>()
                            .context("dependencies must be comma-separated positive task IDs")
                    })
                    .collect::<Result<Vec<_>>>()?;
                anyhow::ensure!(
                    dependencies.iter().all(|id| *id > 0),
                    "dependencies must be positive task IDs"
                );
            }
            unknown => anyhow::bail!("unknown task option: {unknown}"),
        }
        index += 1;
    }
    anyhow::ensure!(!(dry_run && submit), "choose either --dry-run or --submit");
    let project = project.context("--project is required")?;
    let api = cli_api(config_path.as_deref())?;
    let registered = cli_project(&api, &project)?;
    let payload = json!({
        "title": title.context("--title is required")?,
        "role": role.context("--role is required")?,
        "objective": objective.context("--objective is required")?,
        "acceptance": acceptance.context("--acceptance is required")?,
        "priority": priority,
        "dependencies": dependencies,
    });
    if dry_run {
        println!(
            "{}",
            serde_json::to_string_pretty(
                &json!({"project":registered,"task":payload,"status":"draft"})
            )?
        );
        return Ok(());
    }
    if !submit {
        println!("Project: {} (id {})", registered["name"], registered["id"]);
        println!(
            "Task: {} · role {} · priority {}",
            payload["title"], payload["role"], payload["priority"]
        );
        println!("A submitted task may start a worker if factory dispatch is active.");
        use std::io::Write;
        print!("Create this task? Type 'submit' to continue: ");
        std::io::stdout().flush()?;
        let mut answer = String::new();
        std::io::stdin().read_line(&mut answer)?;
        if answer.trim() != "submit" {
            println!("Task not created.");
            return Ok(());
        }
    }
    let mut scoped = api;
    scoped.project_id = registered["id"].as_i64();
    let result = scoped.post("/api/tasks", payload)?;
    println!(
        "Created task {} in {} (project {}).",
        result["id"], registered["name"], registered["id"]
    );
    Ok(())
}

fn run_skill_install(args: &[String]) -> Result<()> {
    let mut scope = "user";
    let mut force = false;
    for argument in args {
        match argument.as_str() {
            "--user" => scope = "user",
            "--project" => scope = "project",
            "--force" => force = true,
            unknown => anyhow::bail!("unknown skill install option: {unknown}"),
        }
    }
    let target = if scope == "project" {
        std::env::current_dir()?.join(".agents/skills/excude/SKILL.md")
    } else {
        PathBuf::from(std::env::var_os("HOME").context("HOME is unavailable; use --project")?)
            .join(".agents/skills/excude/SKILL.md")
    };
    let content = include_str!("../../../skills/excude/SKILL.md");
    let already_installed = target.exists() && std::fs::read_to_string(&target)? == content;
    install_skill_file(&target, force, content)?;
    if already_installed {
        println!("Excude skill is already installed at {}", target.display());
    } else {
        println!("Installed Excude skill at {}", target.display());
    }
    Ok(())
}

fn install_skill_file(target: &Path, force: bool, content: &str) -> Result<()> {
    if target.exists() {
        let existing = std::fs::read_to_string(target)
            .with_context(|| format!("reading existing skill {}", target.display()))?;
        if existing == content {
            return Ok(());
        }
        anyhow::ensure!(
            force,
            "skill already exists at {}; pass --force to replace it",
            target.display()
        );
    }
    std::fs::create_dir_all(target.parent().context("skill target has no parent")?)
        .with_context(|| format!("creating skill directory for {}", target.display()))?;
    std::fs::write(target, content)
        .with_context(|| format!("installing skill at {}", target.display()))?;
    Ok(())
}

#[derive(Default)]
struct ObjectiveOptions {
    config_path: Option<PathBuf>,
    prompt: Option<String>,
    prompt_file: Option<PathBuf>,
    project: Option<String>,
    title: Option<String>,
    max_workers: Option<usize>,
    max_followups: Option<usize>,
    max_depth: Option<usize>,
    dry_run: bool,
    json_output: bool,
    submit: bool,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct ExcudeGlobalConfig {
    factory_root: PathBuf,
    factory_config: PathBuf,
}

fn global_config_path() -> Result<PathBuf> {
    let home = std::env::var_os("HOME").context("HOME is not set; use --config or set HOME")?;
    Ok(PathBuf::from(home).join(".excude/config.yaml"))
}

fn read_global_config(path: &Path) -> Result<ExcudeGlobalConfig> {
    let yaml = std::fs::read_to_string(path)
        .with_context(|| format!("reading global Excude config {}", path.display()))?;
    let config: ExcudeGlobalConfig = serde_saphyr::from_str(&yaml)
        .with_context(|| format!("invalid global Excude config {}", path.display()))?;
    anyhow::ensure!(
        config.factory_root.is_absolute(),
        "factory_root in {} must be an absolute path",
        path.display()
    );
    Ok(config)
}

fn resolve_factory_config(explicit_config: Option<&Path>) -> Result<(PathBuf, PathBuf)> {
    let cwd = std::env::current_dir()?.canonicalize()?;
    if let Some(path) = explicit_config {
        return Ok((cwd, path.to_path_buf()));
    }
    resolve_factory_config_from(&cwd, &global_config_path()?, explicit_config)
}

fn resolve_factory_config_from(
    cwd: &Path,
    global_path: &Path,
    explicit_config: Option<&Path>,
) -> Result<(PathBuf, PathBuf)> {
    if let Some(path) = explicit_config {
        return Ok((cwd.to_path_buf(), path.to_path_buf()));
    }
    if global_path.is_file() {
        let global = read_global_config(global_path)?;
        let root = global.factory_root.canonicalize().with_context(|| {
            format!(
                "factory root does not exist: {}",
                global.factory_root.display()
            )
        })?;
        anyhow::ensure!(
            root.is_dir(),
            "factory root is not a directory: {}",
            root.display()
        );
        return Ok((root, global.factory_config));
    }
    Ok((cwd.to_path_buf(), PathBuf::from("config/factory.toml")))
}

fn write_global_config(path: &Path, config: &ExcudeGlobalConfig) -> Result<()> {
    std::fs::create_dir_all(path.parent().context("global config path has no parent")?)?;
    let yaml = serde_saphyr::to_string(config).context("serializing global Excude config")?;
    let temporary = path.with_extension("yaml.tmp");
    std::fs::write(&temporary, yaml)
        .with_context(|| format!("writing temporary config {}", temporary.display()))?;
    std::fs::rename(&temporary, path)
        .with_context(|| format!("replacing global config {}", path.display()))
}

fn update_global_config(path: &Path, key: &str, value: &str) -> Result<()> {
    let mut global = read_global_config(path)?;
    match key {
        "factory-root" => {
            global.factory_root = PathBuf::from(value)
                .canonicalize()
                .with_context(|| format!("factory root does not exist: {value}"))?;
        }
        "factory-config" => global.factory_config = PathBuf::from(value),
        unknown => anyhow::bail!(
            "unsupported global config key '{unknown}'; use factory-root or factory-config"
        ),
    }
    let _ = config::load(&global.factory_root, &global.factory_config).with_context(|| {
        format!(
            "validating factory config {}",
            global.factory_config.display()
        )
    })?;
    write_global_config(path, &global)
}

fn initialize_global_config(
    global_path: &Path,
    factory_root: &Path,
    selected_config: Option<&Path>,
    force: bool,
) -> Result<ExcudeGlobalConfig> {
    anyhow::ensure!(
        force || !global_path.exists(),
        "global config already exists at {}; use `excude config set` or pass --force to replace it",
        global_path.display()
    );
    let root = factory_root
        .canonicalize()
        .with_context(|| format!("factory root does not exist: {}", factory_root.display()))?;
    anyhow::ensure!(
        root.is_dir(),
        "factory root is not a directory: {}",
        root.display()
    );
    let config_path = selected_config.map(Path::to_path_buf).unwrap_or_else(|| {
        let local = PathBuf::from("config/local.toml");
        if root.join(&local).is_file() {
            local
        } else {
            PathBuf::from("config/factory.toml")
        }
    });
    let _ = config::load(&root, &config_path)
        .with_context(|| format!("validating factory config {}", config_path.display()))?;
    let global = ExcudeGlobalConfig {
        factory_root: root,
        factory_config: config_path,
    };
    write_global_config(global_path, &global)?;
    Ok(global)
}

fn run_config_command(args: &[String]) -> Result<()> {
    if args.iter().any(|arg| arg == "--help" || arg == "-h") {
        println!("Usage: excude config init [--factory-root PATH] [--factory-config PATH] [--force]\n       excude config show\n       excude config set factory-root|factory-config VALUE\n\nManages ~/.excude/config.yaml, which points to an existing factory checkout and its local TOML config.");
        return Ok(());
    }
    match args.first().map(String::as_str) {
        Some("init") => {
            let mut factory_root = std::env::current_dir()?;
            let mut factory_config = None;
            let mut force = false;
            let mut index = 1;
            while index < args.len() {
                match args[index].as_str() {
                    "--factory-root" => {
                        index += 1;
                        factory_root = PathBuf::from(
                            args.get(index).context("--factory-root requires a path")?,
                        );
                    }
                    "--factory-config" => {
                        index += 1;
                        factory_config = Some(PathBuf::from(
                            args.get(index)
                                .context("--factory-config requires a path")?,
                        ));
                    }
                    "--force" => force = true,
                    unknown => anyhow::bail!("unknown config init option: {unknown}"),
                }
                index += 1;
            }
            let global_path = global_config_path()?;
            let global = initialize_global_config(
                &global_path,
                &factory_root,
                factory_config.as_deref(),
                force,
            )?;
            println!("Initialized {}", global_path.display());
            println!("Factory root: {}", global.factory_root.display());
            println!("Factory config: {}", global.factory_config.display());
            Ok(())
        }
        Some("show") => {
            let path = global_config_path()?;
            let global = read_global_config(&path)?;
            let root = global.factory_root.canonicalize()?;
            let (cfg, _, _) = config::load(&root, &global.factory_config)?;
            println!("Global config: {}", path.display());
            println!("Factory root: {}", root.display());
            println!("Factory config: {}", global.factory_config.display());
            println!("Provider mode: {}", cfg.provider.mode);
            println!("Overview port: {}", cfg.server.port);
            Ok(())
        }
        Some("set") => {
            anyhow::ensure!(
                args.len() == 3,
                "usage: excude config set factory-root|factory-config VALUE"
            );
            let path = global_config_path()?;
            update_global_config(&path, &args[1], &args[2])?;
            println!("Updated {}", path.display());
            Ok(())
        }
        _ => anyhow::bail!("usage: excude config init|show|set"),
    }
}

fn parse_objective_args(args: &[String]) -> Result<ObjectiveOptions> {
    let mut options = ObjectiveOptions::default();
    let mut index = 0;
    while index < args.len() {
        let argument = &args[index];
        let mut value = || -> Result<&str> {
            index += 1;
            args.get(index)
                .map(String::as_str)
                .context("option requires a value")
        };
        match argument.as_str() {
            "--config" => options.config_path = Some(PathBuf::from(value()?)),
            "--project" => options.project = Some(value()?.to_owned()),
            "--prompt-file" => options.prompt_file = Some(PathBuf::from(value()?)),
            "--title" => options.title = Some(value()?.to_owned()),
            "--max-workers" => {
                options.max_workers =
                    Some(value()?.parse::<usize>().context("invalid --max-workers")?)
            }
            "--max-followups" => {
                options.max_followups = Some(
                    value()?
                        .parse::<usize>()
                        .context("invalid --max-followups")?,
                )
            }
            "--max-depth" => {
                options.max_depth = Some(value()?.parse::<usize>().context("invalid --max-depth")?)
            }
            "--dry-run" => options.dry_run = true,
            "--json" => options.json_output = true,
            "--submit" => options.submit = true,
            option if option.starts_with('-') => bail!("unknown objective option: {option}"),
            value if options.prompt.is_none() => options.prompt = Some(value.to_owned()),
            value => bail!("unexpected positional argument: {value}"),
        }
        index += 1;
    }
    anyhow::ensure!(
        !(options.prompt.is_some() && options.prompt_file.is_some()),
        "pass a prompt or --prompt-file, not both"
    );
    Ok(options)
}

fn read_objective_prompt(prompt: Option<String>, prompt_file: Option<PathBuf>) -> Result<String> {
    anyhow::ensure!(
        !(prompt.is_some() && prompt_file.is_some()),
        "pass a prompt or --prompt-file, not both"
    );
    Ok(match (prompt, prompt_file) {
        (Some(prompt), None) => prompt,
        (None, Some(path)) => std::fs::read_to_string(&path)
            .with_context(|| format!("reading prompt file {}", path.display()))?,
        (Some(_), Some(_)) => unreachable!(),
        (None, None) => bail!("provide a prompt or --prompt-file"),
    })
}

struct ObjectiveApi {
    port: u16,
    project_id: Option<i64>,
}
impl ObjectiveApi {
    fn new(port: u16) -> Self {
        Self {
            port,
            project_id: None,
        }
    }
    fn get(&self, path: &str, body: Option<Value>) -> Result<Value> {
        self.request(path, body)
    }
    fn post(&self, path: &str, body: Value) -> Result<Value> {
        self.request(path, Some(body))
    }
    fn request(&self, path: &str, body: Option<Value>) -> Result<Value> {
        use std::io::{Read, Write};
        let is_post = body.is_some();
        let payload = body
            .map(|value| serde_json::to_vec(&value))
            .transpose()?
            .unwrap_or_default();
        let mut stream = std::net::TcpStream::connect(("127.0.0.1", self.port))
            .context("cannot reach local Excude; start the factory overview first")?;
        let project_header = self
            .project_id
            .map(|id| format!("X-Excude-Project: {id}\r\n"))
            .unwrap_or_default();
        write!(stream, "{} {path} HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nConnection: close\r\n{project_header}Content-Type: application/json\r\nContent-Length: {}\r\n\r\n", if is_post {"POST"} else {"GET"}, self.port, payload.len())?;
        stream.write_all(&payload)?;
        let mut response = Vec::new();
        stream.read_to_end(&mut response)?;
        let split = response
            .windows(4)
            .position(|window| window == b"\r\n\r\n")
            .context("invalid Excude HTTP response")?;
        let headers = String::from_utf8_lossy(&response[..split]);
        let status = headers.lines().next().unwrap_or_default();
        let body = &response[split + 4..];
        if !status.contains(" 200 ") {
            bail!(
                "Excude request failed ({status}): {}",
                String::from_utf8_lossy(body)
            );
        }
        serde_json::from_slice(body).context("invalid JSON response from Excude")
    }
}

#[allow(clippy::too_many_arguments)]
async fn open_project(
    root: PathBuf,
    path: PathBuf,
    mut cfg: Config,
    profile: Profile,
    contract: String,
    live: bool,
    validate_repository: bool,
    namespace: Option<String>,
    capacity: Arc<registry::Capacity>,
    state_root: Option<PathBuf>,
) -> Result<(App, InstanceLock)> {
    if cfg.provider.mode == "codex" {
        anyhow::ensure!(
            live && !profile.mock_only && !profile.manifest_required,
            "live project requires --live and a supported profile"
        );
        if validate_repository {
            workspace::validate_repo(&cfg.project.repo).await?;
        }
    }
    if let Some(namespace) = namespace {
        cfg.project.state_namespace = Some(namespace);
    }
    let registered_project_state = state_root.is_some();
    let base = state_root.unwrap_or_else(|| root.clone()).join(".factory");
    // Never allow mock tasks to spill into real execution.
    let mut state_dir = base.join(&cfg.provider.mode);
    if let Some(namespace) = &cfg.project.state_namespace {
        state_dir = state_dir.join(namespace);
    }
    let new_namespace =
        cfg.project.state_namespace.is_some() && !state_dir.join("factory.db").exists();
    std::fs::create_dir_all(&state_dir)?;
    // An atomic lock prevents multiple factory instances sharing the same database.
    // If a process crashes, inspect workers then remove the lock manually.
    let lock_path = state_dir.join("running.lock");
    let lock = InstanceLock::acquire(&lock_path)?;
    let db = Db::open(&state_dir.join("factory.db"))?;
    let mut budget = cfg.budget.clone();
    if let Some(value) = db.setting("budget_controls")? {
        let controls: config::BudgetControls =
            serde_json::from_str(&value).context("invalid saved budget settings")?;
        controls
            .apply(&mut budget)
            .context("invalid saved budget settings")?;
    }
    if cfg.provider.mode == "codex" || new_namespace {
        db.set_paused(true)?;
    }
    let initial = if cfg.provider.mode == "mock" {
        match db.setting("mock_quota")? {
            Some(saved) => serde_json::from_str(&saved).context("invalid saved mock quota")?,
            None => Quota::mock(&cfg),
        }
    } else {
        Quota::unknown("Waiting for Codex usage probe")
    };
    let manifests = manifest::ContextFiles::new(&root, &path, &cfg, &profile, &state_dir)?;
    let app = App {
        root: root.clone(),
        config_path: path.clone(),
        cfg: Arc::new(cfg),
        budget: Arc::new(Mutex::new(budget)),
        profile: Arc::new(profile),
        contract: Arc::new(contract),
        db,
        quota: Arc::new(Mutex::new(initial)),
        state_dir,
        manifests,
        sessions: Arc::new(Mutex::new(Default::default())),
        integration_lock: Arc::new(tokio::sync::Mutex::new(())),
        dispatch_lock: Arc::new(Mutex::new(())),
        wake: Arc::new(tokio::sync::Notify::new()),
        capacity,
    };
    if app.cfg.provider.mode == "mock"
        && !registered_project_state
        && app.cfg.project.state_namespace.is_none()
        && app.db.list()?.is_empty()
    {
        seed_demo(&app)?;
    }
    Ok((app, lock))
}

fn static_routes() -> Router {
    Router::new()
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
            "/project-scope.js",
            get(|| async {
                (
                    [(
                        header::CONTENT_TYPE,
                        "application/javascript; charset=utf-8",
                    )],
                    include_str!("../../../ui/project-scope.js"),
                )
            }),
        )
        .route(
            "/feature-progress.js",
            get(|| async {
                (
                    [(
                        header::CONTENT_TYPE,
                        "application/javascript; charset=utf-8",
                    )],
                    include_str!("../../../ui/feature-progress.js"),
                )
            }),
        )
        .route(
            "/autonomy.js",
            get(|| async {
                (
                    [(
                        header::CONTENT_TYPE,
                        "application/javascript; charset=utf-8",
                    )],
                    include_str!("../../../ui/autonomy.js"),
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
}

fn project_routes(app: App) -> Router {
    Router::new()
        .route(
            "/",
            get(|| async { Html(include_str!("../../../ui/index.html")) }),
        )
        .merge(static_routes().with_state::<App>(()))
        .route("/api/dashboard", get(dashboard))
        .route("/api/lab/dashboard", get(lab_dashboard))
        .route(
            "/api/objectives",
            get(list_objectives).post(start_objective),
        )
        .route("/api/objectives/import-plan", post(import_objective_plan))
        .route("/api/objectives/draft", post(draft_objective_plan))
        .route("/api/objectives/delivery", post(submit_delivery))
        .route("/api/objectives/{id}/delivery", post(delivery_action))
        .route("/api/objectives/{id}/action", post(objective_action))
        .route("/api/objectives/{id}/amend", post(amend_objective))
        .route("/api/objectives/{id}/messages", post(objective_message))
        .route("/api/lesson-metrics", get(lesson_metrics))
        .route("/api/tasks", post(add_task))
        .route("/api/features", post(submit_feature))
        .route("/api/features/{id}/progress", get(feature_progress))
        .route("/api/lessons", get(list_lessons).post(create_lesson))
        .route("/api/lessons/{id}", axum::routing::patch(update_lesson))
        .route("/api/lessons/{id}/feedback", post(lesson_feedback))
        .route("/api/tasks/{id}/events", get(task_events))
        .route("/api/tasks/{id}/timeline", get(task_timeline))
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
        .with_state(app)
}

/// Synthetic lab status for the read-only dashboard. This is intentionally
/// independent from the approval authority, evidence store, and VM adapter.
async fn lab_dashboard(State(app): State<App>) -> Json<Value> {
    Json(lab_dashboard_snapshot(&app))
}

fn lab_dashboard_snapshot(app: &App) -> Value {
    let lab = app.root.join("target/vm-qualification");
    let files = [
        "qualification.json",
        "factory-task-report.json",
        "vmlinuz",
        "initrd.gz",
        "result.txt",
    ];
    let loaded = files.map(|name| read_lab_file(&lab.join(name)));
    let missing = loaded.iter().any(|entry| matches!(entry, Ok(None)));
    let unreadable = loaded.iter().any(Result::is_err);

    let (manifest, evidence, cleanup) = if missing || unreadable {
        let status = if unreadable {
            "quarantined"
        } else {
            "unavailable"
        };
        let summary = if unreadable {
            "A saved report or pinned artifact could not be read as a regular bounded file."
        } else {
            "One or more saved qualification reports or pinned artifacts are missing."
        };
        (
            json!({"status":status,"summary":summary}),
            json!({"status":status,"summary":summary}),
            json!({"status":status,"summary":summary}),
        )
    } else {
        let bytes: Vec<Vec<u8>> = loaded
            .into_iter()
            .map(|entry| entry.expect("checked above").expect("checked above"))
            .collect();
        let reports: Result<(Value, Value)> = (|| {
            Ok((
                serde_json::from_slice(&bytes[0])?,
                serde_json::from_slice(&bytes[1])?,
            ))
        })();
        let validated: Result<(Value, Value)> = reports.and_then(|(qualification, task_report)| {
            let expected = vm_backend::expected_manifest(
                &app.root,
                &app.config_path,
                &app.cfg.project.profile,
                &app.profile,
            )?;
            let checked = vm_backend::preflight_reports(
                &qualification,
                &task_report,
                &bytes[2],
                &bytes[3],
                &bytes[4],
                &expected,
            )?;
            Ok((checked, qualification))
        });
        match validated {
            Ok((checked, qualification)) => {
                let digest = checked["manifest"].as_str().unwrap_or("unknown");
                let cleanup_checks = qualification["checks"]["cancelled_launcher_exited"] == true
                    && qualification["checks"]["deadline_launcher_exited"] == true;
                let cleanup = if cleanup_checks {
                    json!({"status":"partial","summary":"Synthetic cancellation and deadline launcher exit checks passed. No owned-resource cleanup report is saved."})
                } else {
                    json!({"status":"quarantined","summary":"Required synthetic launcher exit checks are missing or failed."})
                };
                (
                    json!({"status":"checked","id":digest,"summary":"Saved reports bind to the current synthetic fixture and pass read-only preflight."}),
                    json!({"status":"synthetic","summary":format!("Task evidence is bound to manifest {digest} and the saved result artifact.")}),
                    cleanup,
                )
            }
            Err(_) => {
                let status = "quarantined";
                let summary = "Saved reports or artifacts failed parsing, pin, fixture, or evidence binding checks.";
                (
                    json!({"status":status,"summary":summary}),
                    json!({"status":status,"summary":summary}),
                    json!({"status":status,"summary":summary}),
                )
            }
        }
    };
    json!({
        "source":"saved synthetic reports",
        "read_only":true,
        "dispatch_enabled":false,
        "manifest":manifest,
        "approval":{"status":"not granted","summary":"No operator approval is recorded or connected to this dashboard."},
        "evidence":evidence,
        "cleanup":cleanup
    })
}

fn read_lab_file(path: &Path) -> Result<Option<Vec<u8>>> {
    const MAX_LAB_REPORT_BYTES: u64 = 2 * 1024 * 1024;
    let metadata = match std::fs::symlink_metadata(path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error.into()),
    };
    anyhow::ensure!(
        metadata.file_type().is_file(),
        "lab input is not a regular file"
    );
    anyhow::ensure!(
        metadata.len() <= MAX_LAB_REPORT_BYTES,
        "lab input exceeds size limit"
    );
    let file = std::fs::File::open(path)?;
    let mut bytes = Vec::with_capacity(metadata.len() as usize);
    file.take(MAX_LAB_REPORT_BYTES + 1)
        .read_to_end(&mut bytes)?;
    anyhow::ensure!(
        bytes.len() as u64 <= MAX_LAB_REPORT_BYTES,
        "lab input exceeds size limit"
    );
    Ok(Some(bytes))
}

async fn dashboard(State(app): State<App>, headers: HeaderMap) -> ApiResult<Json<Dashboard>> {
    local_mutation(&headers, app.cfg.server.port)?;
    let quota = app.quota.lock().unwrap().clone();
    let budget = app.budget.lock().unwrap().clone();
    let dispatch = quota::decision(&quota, &budget, quota::now());
    let quota_wait = app
        .db
        .setting("quota_wait")?
        .map(|s| serde_json::from_str(&s))
        .transpose()?;
    let tasks = app.db.list()?;
    let task_quota_waits = tasks
        .iter()
        .filter(|t| {
            t.status == "queued"
                && app.profile.roles.contains(&t.role)
                && !app.profile.approval_roles.contains(&t.role)
                && t.dependencies
                    .iter()
                    .all(|id| tasks.iter().any(|d| d.id == *id && d.status == "completed"))
        })
        .filter_map(|t| {
            let threshold = if dispatch.limit == 0 {
                return Some((
                    t.id,
                    QuotaWait {
                        reason: dispatch.reason.clone(),
                        expected_reset_at: quota::expected_reset(&quota, &budget, quota::now()),
                    },
                ));
            } else if dispatch.priority_only && t.priority < 2 {
                budget.priority_only_percent
            } else if dispatch.conservative
                && config::route(&app.profile, &t.role, t.attempts, false)
                    .is_some_and(|tier| tier != "luna")
            {
                budget.conservation_percent
            } else {
                return None;
            };
            Some((
                t.id,
                QuotaWait {
                    reason: if dispatch.priority_only && t.priority >= 2 {
                        "Conservation mode permits only Luna".into()
                    } else {
                        dispatch.reason.clone()
                    },
                    expected_reset_at: quota::reset_below(&quota, threshold, quota::now()),
                },
            ))
        })
        .collect();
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
        approval_roles: app.profile.approval_roles.clone(),
        routes: app.profile.route.clone(),
        workflows: app.profile.workflows.clone(),
        paused: app.db.paused()?,
        quota,
        dispatch,
        quota_wait,
        task_quota_waits,
        tasks,
        objective_tasks: app.db.managed_tasks()?,
        feature_roles: feature_roles(&app),
        feature_specs: app.db.feature_specs()?,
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
    if !task_role_is_dispatchable(&app.profile, &task.role) {
        return Err(anyhow::anyhow!(
            "role is unavailable, approval-only, or read-only in the selected profile"
        )
        .into());
    }
    let id = app.db.add(task)?;
    app.wake.notify_one();
    Ok(Json(json!({"id":id})))
}

fn task_role_is_dispatchable(profile: &Profile, role: &str) -> bool {
    profile.roles.iter().any(|allowed| allowed == role)
        && !profile
            .approval_roles
            .iter()
            .any(|reserved| reserved == role)
        && !profile
            .read_only_roles
            .iter()
            .any(|reserved| reserved == role)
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
    app.db.prune_evidence(app.profile.evidence_retention_days)?;
    let evidence = app.db.evidence_for(id)?;
    let current = if app.manifests.is_some() {
        current_manifest(&app, &app.db.list()?)
            .ok()
            .flatten()
            .and_then(|m| m.digest().ok().map(|d| (d, m.project_revision)))
    } else {
        None
    };
    let coverage: std::collections::BTreeMap<_, _> = [
        "worker_report",
        "deterministic_verification",
        "independent_review",
    ]
    .into_iter()
    .map(|kind| {
        let status = evidence
            .iter()
            .rev()
            .find(|e| e.kind == kind)
            .map(|e| {
                if app.manifests.is_some()
                    && !current.as_ref().is_some_and(|(digest, revision)| {
                        e.manifest == *digest && e.revision == *revision
                    })
                {
                    "stale"
                } else {
                    e.status.as_str()
                }
            })
            .unwrap_or("missing");
        (kind, status)
    })
    .collect();
    Ok(Json(
        json!({"runs": app.db.verifications(id)?, "current_fingerprint": fingerprint,
        "structured_evidence": evidence, "evidence_coverage": coverage,
        "human_authorization": "unverified"}),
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
    sandbox.stage_for_gates().await?;
    app.db.event(
        Some(id),
        "Operator started host verification in disposable checkout",
    )?;
    let started = std::time::Instant::now();
    let checkout = sandbox.path();
    let evidence = checkout.join(".excude-review-tmp/browser-evidence");
    let result = provider::run_gates_with_evidence(
        &app.cfg,
        &app.profile,
        &app.db,
        &task,
        &checkout,
        Some(&evidence),
    )
    .await;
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
        .add_message(id, "local_api_unverified", &message.kind, &message.body)?;
    app.db
        .event(Some(id), "Unverified local API posted a task message")?;
    Ok(Json(json!({"ok": true})))
}

async fn task_timeline(
    State(app): State<App>,
    AxumPath(id): AxumPath<i64>,
    headers: HeaderMap,
) -> ApiResult<Json<Value>> {
    local_mutation(&headers, app.cfg.server.port)?;
    app.db.get(id)?;
    Ok(Json(json!(observability::task_timeline(&app.db, id)?)))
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
        workspace::read_task_document(
            &app.cfg.project.repo,
            &task,
            &query.path,
            query.from.as_deref(),
        )
        .await?,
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
    let recovery = workspace::recovery_snapshot(&app.cfg.project.repo, &task).await;
    let markdown = format!(
        "# Task #{} — {}\n\n**Status** {}\n\n## Recovery snapshot\n\n- Attempt: {}\n- Branch: `{}`\n- Recorded revision: `{}`\n- Worktree: `{}` ({})\n- Current change status: `{}`\n- Worker liveness: unknown; the factory does not track worker process liveness.\n\n## Objective\n\n{}\n\n## Acceptance criteria\n\n{}\n\n## Previous worker report\n\n{}\n\n## Next safe step\n\nInspect the recorded revision and current worktree diff, then rerun any verification whose result is missing or still in progress. Do not assume a worker has stopped based on this record.\n",
        task.id, task.title, task.status,
        task.attempts,
        recovery["branch"].as_str().unwrap_or("unavailable"),
        recovery["revision"]
            .as_str().unwrap_or("unavailable"),
        recovery["worktree"].as_str().unwrap_or("not recorded"),
        if recovery["worktree_present"].as_bool().unwrap_or(false) { "present" } else { "missing or not recorded" },
        status,
        task.objective, task.acceptance,
        task.summary.as_deref().unwrap_or("No worker report recorded.")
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
    spec_revision: Option<i64>,
    feedback: Option<String>,
}
fn staged_identity(
    app: &App,
    staged: &workspace::StagedIntegration,
    task: &Task,
) -> Result<String> {
    Ok(manifest::digest(&serde_json::to_vec(&(
        staged.identity()?,
        task.id,
        &task.role,
        &app.profile.gates,
        &app.profile.required_verification_roles,
        app.cfg.provider.timeout_secs,
    ))?))
}
async fn task_action(
    State(app): State<App>,
    AxumPath(id): AxumPath<i64>,
    headers: HeaderMap,
    Json(action): Json<Action>,
) -> ApiResult<Json<Value>> {
    local_mutation(&headers, app.cfg.server.port)?;
    if app.db.objective_for_task(id)?.is_some() {
        return Err(anyhow::anyhow!(
            "objective-managed tasks cannot be advanced through task actions"
        )
        .into());
    }
    let _integration = app.integration_lock.try_lock().map_err(|_| {
        anyhow::anyhow!("another integration is in progress; try again after it finishes")
    })?;
    match action.action.as_str() {
        "approve_spec" | "revise_spec" => {
            let task = app.db.get(id)?;
            if !feature_roles(&app).contains(&task.role) {
                return Err(anyhow::anyhow!(
                    "feature specification actions are unavailable for this role"
                )
                .into());
            }
            let revision = action
                .spec_revision
                .context("the reviewed specification revision is required")?;
            let feedback = if action.action == "revise_spec" {
                Some(
                    action
                        .feedback
                        .as_deref()
                        .context("specification feedback is required")?,
                )
            } else {
                None
            };
            app.db.decide_feature_spec(id, revision, feedback)?;
        }
        "approve" => {
            let task = app.db.get(id)?;
            if app.manifests.is_some() {
                let tasks = app.db.list()?;
                let manifest = current_manifest(&app, &tasks)?.context("manifest required")?;
                let digest = manifest.digest()?;
                let checkpoint = app.profile.approval_roles.contains(&task.role);
                let decision = if checkpoint {
                    action
                        .feedback
                        .as_deref()
                        .context("checkpoint requires a decision")?
                } else {
                    "Workflow review accepted via local API"
                };
                if checkpoint {
                    app.db.bind_run(id, &manifest)?;
                }
                app.db.approve_bound(id, &digest, checkpoint, decision)?;
                return Ok(Json(json!({"ok":true,"authority":"local_api_unverified"})));
            }
            if app.profile.approval_roles.contains(&task.role) {
                let decision = action
                    .feedback
                    .as_deref()
                    .context("checkpoint requires a decision")?;
                app.db.approve_checkpoint(id, decision)?;
                return Ok(Json(json!({"ok":true})));
            }
            if task.status != "review" {
                return Err(anyhow::anyhow!("task is not awaiting review").into());
            }
            if app.cfg.provider.mode == "codex" {
                let repo = &app.cfg.project.repo;
                app.db.record_verification(
                    id,
                    "pending",
                    "staged_pending",
                    "Staged verification requested",
                )?;
                let staged = match workspace::StagedIntegration::create(
                    repo,
                    &app.state_dir,
                    &task,
                    &app.db,
                )
                .await
                {
                    Ok(staged) => staged,
                    Err(error) => {
                        let detail = format!("{error:#}");
                        let status = if error.downcast_ref::<workspace::MergeConflict>().is_some() {
                            "staged_conflict"
                        } else {
                            "staged_failed"
                        };
                        app.db
                            .record_verification(id, "unavailable", status, &detail)?;
                        return Err(anyhow::anyhow!("{detail}").into());
                    }
                };
                let checkout = staged.path();
                let evidence = checkout.join(".excude-review-tmp/browser-evidence");
                app.db.event(
                    Some(id),
                    "Verifying staged integration before modifying main",
                )?;
                let result = provider::run_gates_with_evidence(
                    &app.cfg,
                    &app.profile,
                    &app.db,
                    &task,
                    &checkout,
                    Some(&evidence),
                )
                .await;
                let identity = staged_identity(&app, &staged, &task)?;
                let verified = result.and_then(|gates| {
                    if gates.is_empty() {
                        bail!("no integration gates ran");
                    }
                    Ok(gates)
                });
                if let Err(error) = staged.validate(repo, &task).await {
                    app.db.record_verification(
                        id,
                        &identity,
                        "staged_failed",
                        &format!("{error:#}"),
                    )?;
                    return Err(error.into());
                }
                match verified {
                    Ok(gates) => app.db.record_verification(
                        id,
                        &identity,
                        "staged_verified",
                        &format!("Staged gates passed: {}", gates.join(", ")),
                    )?,
                    Err(error) => {
                        app.db.record_verification(
                            id,
                            &identity,
                            "staged_failed",
                            &format!("{error:#}"),
                        )?;
                        return Err(
                            anyhow::anyhow!("staged verification failed; main unchanged").into(),
                        );
                    }
                }
                return Ok(Json(json!({"ok":true,"integration_ready":true})));
            }
            app.db.action(id, &["review"], "completed")?;
        }
        "integrate_verified" => {
            if app.cfg.provider.mode != "codex" || app.manifests.is_some() {
                return Err(anyhow::anyhow!("integration is unavailable for this backend").into());
            }
            let task = app.db.get(id)?;
            if task.status != "review" {
                return Err(anyhow::anyhow!("task is not awaiting review").into());
            }
            let repo = &app.cfg.project.repo;
            let staged =
                workspace::StagedIntegration::create(repo, &app.state_dir, &task, &app.db).await?;
            if !app
                .db
                .staged_verified(id, &staged_identity(&app, &staged, &task)?)?
            {
                return Err(anyhow::anyhow!(
                    "current staged tree has no successful verification; verify again"
                )
                .into());
            }
            staged.apply(repo, &app.state_dir, &task, &app.db).await?;
            workspace::remove_integrated(repo, &task).await?;
            app.db.action(id, &["review"], "completed")?;
            app.db
                .event(Some(id), "Integration requested via unverified local API")?;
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
            if app
                .db
                .feature_spec(id)?
                .is_some_and(|spec| !spec.approved && spec.brief.is_some())
            {
                return Err(anyhow::anyhow!("approve or revise the pending specification").into());
            }

            if let Some(feedback) = action.feedback.as_deref() {
                if feedback.len() > 4000 {
                    return Err(anyhow::anyhow!("feedback exceeds 4000 bytes").into());
                }
            }
            let task = app.db.get(id)?;
            let conflict = app.cfg.provider.mode == "codex"
                && task.status == "review"
                && app
                    .db
                    .verifications(id)?
                    .iter()
                    .find(|v| v.status.starts_with("staged_"))
                    .is_some_and(|v| {
                        v.status == "staged_conflict"
                            || (v.status == "staged_failed"
                                && (v.report.contains("CONFLICT")
                                    || v.report.contains("unresolved conflict markers")))
                    });
            if conflict {
                let instructions = workspace::prepare_conflict_resolution(
                    &app.cfg.project.repo,
                    &app.state_dir,
                    &task,
                    &app.db,
                )
                .await?;
                let feedback = format!(
                    "{}\nOperator feedback: {}",
                    instructions,
                    action
                        .feedback
                        .as_deref()
                        .unwrap_or("Resolve the integration conflicts.")
                );
                app.db.request_rework(id, Some(&feedback))?;
                app.db.record_verification(
                    id,
                    "pending",
                    "staged_rework",
                    "Conflict resolution queued for the agent",
                )?;
            } else {
                app.db.request_rework(id, action.feedback.as_deref())?;
            }
        }
        "cancel" => {
            let task = app.db.get(id)?;
            if task.status == "running" {
                let sessions = app.sessions.lock().unwrap();
                let sender = sessions
                    .get(&id)
                    .context("running backend does not support cancellation")?;
                sender.send(true).context("session already stopped")?;
            } else {
                app.db.action(
                    id,
                    &["queued", "blocked", "review", "failed", "interrupted"],
                    "cancelled",
                )?;
            }
        }
        _ => return Err(anyhow::anyhow!("unsupported action").into()),
    }
    app.wake.notify_one();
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
    app.wake.notify_one();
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
    app.wake.notify_one();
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
    app.wake.notify_one();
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
    app.db
        .set_setting("mock_quota", Some(&serde_json::to_string(&*q)?))?;
    drop(q);
    app.wake.notify_one();
    app.db
        .event(None, &format!("Mock quota set to {}%", m.remaining))?;
    Ok(Json(json!({"ok":true})))
}
async fn monitor_quota(app: App) {
    loop {
        if app.cfg.provider.mode == "mock" {
            let mut q = app.quota.lock().unwrap();
            let time = quota::now();
            let mut reset = false;
            for w in &mut q.windows {
                if w.reset_at.is_some_and(|t| t <= time) {
                    w.remaining = 100;
                    w.reset_at = w.minutes.and_then(|m| time.checked_add(m * 60));
                    reset = true;
                }
            }
            q.observed_at = time;
            if reset {
                if let Err(e) = app.db.set_setting(
                    "mock_quota",
                    Some(&serde_json::to_string(&*q).unwrap_or_default()),
                ) {
                    tracing::warn!("Persisting mock quota: {e:#}");
                }
            }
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
        app.wake.notify_one();
        let time = quota::now();
        let next_reset = app
            .quota
            .lock()
            .unwrap()
            .windows
            .iter()
            .filter_map(|w| w.reset_at)
            .filter(|t| *t > time)
            .min();
        let delay = next_reset
            .map(|t| t - time)
            .unwrap_or(u64::MAX)
            .min(app.cfg.budget.monitor_interval_secs)
            .max(1);
        sleep(Duration::from_secs(delay)).await;
    }
}
fn eligible_model<'a>(
    app: &'a App,
    task: &Task,
    tasks: &[Task],
    policy: &Decision,
) -> Result<&'a str> {
    if !app.profile.roles.contains(&task.role) {
        bail!("task role is not in the active profile");
    }
    if app.profile.approval_roles.contains(&task.role) {
        bail!("approval checkpoint requires an explicit human decision");
    }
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
    if let Some(id) = app.db.objective_for_task(task.id)? {
        autonomy_available(app)?;
        if app.db.is_delivery(id)? && !delivery::available(&app.cfg, &app.profile) {
            bail!("fixture delivery is disabled for this profile");
        }
        app.db.objective_dispatch(task.id, Some(tier))?;
    }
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

fn current_manifest(app: &App, tasks: &[Task]) -> Result<Option<manifest::Manifest>> {
    let Some(context) = &app.manifests else {
        return Ok(None);
    };
    let result = context.capture(&app.profile, tasks);
    match result {
        Ok(manifest) => {
            app.db.invalidate_decisions(Some(&manifest.digest()?))?;
            Ok(Some(manifest))
        }
        Err(error) => {
            app.db.invalidate_decisions(None)?;
            Err(error)
        }
    }
}
fn validate_dispatch(app: &App, task: &Task, manifest: Option<&manifest::Manifest>) -> Result<()> {
    if let Some(manifest) = manifest {
        if app.cfg.provider.mode != "mock" {
            bail!("manifest execution requires synthetic backend");
        }
        backend::SyntheticBackend.preflight(&app.profile.required_capabilities)?;
        let digest = manifest.digest()?;
        for dep in &task.dependencies {
            if !app.db.approved_for(*dep, &digest)? {
                bail!("dependency approval is stale or missing");
            }
        }
    }
    Ok(())
}
fn spawn_claimed(
    app: &App,
    task: Task,
    model: String,
    manifest: Option<manifest::Manifest>,
    permit: tokio::sync::OwnedSemaphorePermit,
) {
    let worker = app.clone();
    if let Some(manifest) = manifest {
        let (sender, receiver) = tokio::sync::watch::channel(false);
        app.sessions.lock().unwrap().insert(task.id, sender);
        tokio::spawn(async move {
            let _permit = permit;
            let id = task.id;
            let result = run_synthetic(&worker, &task, manifest, receiver).await;
            worker.sessions.lock().unwrap().remove(&id);
            if let Err(error) = result {
                let _ = worker.db.finish(
                    id,
                    "blocked",
                    &format!("Synthetic session failed: {error:#}"),
                    true,
                );
            }
            worker.wake.notify_one();
        });
    } else {
        tokio::spawn(async move {
            let _permit = permit;
            let id = task.id;
            if let Err(e) = run_task(worker.clone(), task, model).await {
                let summary = format!("Worker error: {e:#}");
                let recorded = if worker.cfg.provider.mode == "codex"
                    && worker.db.objective_for_task(id).ok().flatten().is_some()
                {
                    worker
                        .db
                        .finish_live_objective_task(id, "interrupted", &summary, true)
                } else {
                    worker.db.finish(id, "interrupted", &summary, true)
                };
                if let Err(record_error) = recorded {
                    tracing::warn!(
                        "could not record worker failure for task {id}: {record_error:#}"
                    );
                }
            }
            worker.wake.notify_one();
        });
    }
}
async fn run_synthetic(
    app: &App,
    task: &Task,
    manifest: manifest::Manifest,
    mut cancel: tokio::sync::watch::Receiver<bool>,
) -> Result<()> {
    let digest = manifest.digest()?;
    let backend = backend::SyntheticBackend;
    backend.preflight(&app.profile.required_capabilities)?;
    let mut session = backend.create(task.id, &digest, &manifest.project_revision)?;
    backend.execute(&mut session)?;
    tokio::select! {
        _ = cancel.changed() => { backend.cancel(&mut session)?; }
        _ = sleep(Duration::from_millis(app.cfg.mock.task_duration_ms)) => { backend.complete(&mut session)?; }
    }
    let tasks = app.db.list()?;
    let current = current_manifest(app, &tasks)?;
    if current.as_ref().map(|m| m.digest()).transpose()?.as_deref() != Some(&digest) {
        bail!("inputs changed during synthetic execution");
    }
    for event in &session.events {
        app.db.event_with_detail(task.id, "Synthetic session event", &serde_json::to_string(
            &json!({"version":1,"task_id":task.id,"manifest":digest,"revision":manifest.project_revision,
                "sequence":event.sequence,"kind":event.kind,"simulated":true}))?)?;
    }
    let snapshot = boundary::Snapshot::from_entries(vec![(
        "manifest.json".into(),
        boundary::EntryKind::Generated,
        serde_json::to_vec(&manifest)?,
    )])?;
    let binding = boundary::ExecutionBinding {
        objective: None,
        task: task.id,
        execution: format!("synthetic:{}:{}", task.id, task.attempts + 1),
        manifest: digest.clone(),
        revision: manifest.project_revision.clone(),
        // This is a declared-input digest, not a full working-tree snapshot.
        artifact: format!("synthetic-manifest:{}", snapshot.digest()),
        policy: manifest.verification_policy_digest.clone(),
    };
    let mut ledger = boundary::SyntheticLedger::default();
    let mut record = |evidence| -> Result<()> {
        let receipt = ledger.issue(&binding, evidence)?;
        let verified = ledger.consume(&binding, &receipt, false)?;
        app.db
            .bind_synthetic_evidence(&verified, &binding, app.profile.evidence_retention_days)?;
        Ok(())
    };
    for evidence in backend.evidence(&session)? {
        record(evidence)?;
    }
    let status = backend.status(&session);
    if status == "cancelled" {
        app.db
            .finish(task.id, "cancelled", "Synthetic session cancelled", false)?;
    } else if backend.exit_status(&session) == Some(0) {
        for (kind, source, result) in [
            (
                "deterministic_verification",
                "factory-manifest-preflight",
                "passed",
            ),
            ("independent_review", "none", "missing"),
        ] {
            record(backend::Evidence {
                version: 1,
                task_id: task.id,
                manifest: digest.clone(),
                revision: manifest.project_revision.clone(),
                kind: kind.into(),
                source: source.into(),
                status: result.into(),
                simulated: true,
                detail: "Synthetic contract check only; no runtime containment tested".into(),
            })?;
        }
        app.db.finish(
            task.id,
            "review",
            "Synthetic result; workflow review required",
            false,
        )?;
    } else {
        bail!("unexpected synthetic exit");
    }
    Ok(())
}
fn dispatch_manual(app: &App, id: i64) -> Result<()> {
    // Serialize capacity checks and claims with the scheduler.
    let _guard = app.dispatch_lock.lock().unwrap();
    anyhow::ensure!(
        app.db.setting("project_archived")?.as_deref() != Some("true"),
        "project is archived"
    );
    let tasks = app.db.list()?;
    anyhow::ensure!(
        tasks.iter().filter(|task| task.status == "running").count()
            < app.budget.lock().unwrap().max_concurrent_agents,
        "project worker limit is full"
    );
    let task = tasks
        .iter()
        .find(|t| t.id == id)
        .context("task not found")?;
    let quota = app.quota.lock().unwrap().clone();
    let policy = quota::decision(&quota, &app.budget.lock().unwrap(), quota::now());
    let model = eligible_model(app, task, &tasks, &policy)?.to_owned();
    let manifest = current_manifest(app, &tasks)?;
    validate_dispatch(app, task, manifest.as_ref())?;
    let permit = app.capacity.acquire()?;
    if !app.db.claim_manual(id, &model)? {
        bail!("task state changed; refresh and try again");
    }
    app.db.event(Some(id), "Worker dispatched")?;
    if let Some(m) = &manifest {
        if let Err(error) = app.db.bind_run(id, m) {
            app.db
                .finish(id, "blocked", "Could not bind manifest", true)?;
            return Err(error);
        }
    }
    spawn_claimed(app, task.clone(), model, manifest, permit);
    Ok(())
}

fn dispatch_once(app: &App) -> Result<bool> {
    if app.capacity.paused() {
        return Ok(false);
    }
    let _guard = app.dispatch_lock.lock().unwrap();
    if app.db.setting("project_archived")?.as_deref() == Some("true") {
        return Ok(false);
    }
    app.db.expire_objectives()?;
    // Pausing is an operator decision. Provider quota transitions observed during
    // that pause are retained in telemetry, but do not create misleading activity
    // until dispatch is enabled again and the scheduler can act on them.
    if app.db.paused()? {
        return Ok(false);
    }
    let quota = app.quota.lock().unwrap().clone();
    let budget = app.budget.lock().unwrap().clone();
    let time = quota::now();
    let policy = quota::decision(&quota, &budget, time);
    let saved = app.db.setting("quota_wait")?;
    // Preserve the last estimate while the initial live probe is pending.
    if quota.error.as_deref() != Some("Waiting for Codex usage probe") || saved.is_none() {
        let wait = (policy.limit == 0).then(|| QuotaWait {
            reason: policy.reason.clone(),
            expected_reset_at: quota::expected_reset(&quota, &budget, time),
        });
        let next = wait.as_ref().map(serde_json::to_string).transpose()?;
        if saved != next {
            app.db.set_setting("quota_wait", next.as_deref())?;
            app.db.event(
                None,
                if wait.is_some() {
                    "Dispatcher waiting for quota"
                } else {
                    "Quota available; dispatcher can resume"
                },
            )?;
        }
    }
    if policy.limit == 0 {
        return Ok(false);
    }
    let tasks = app.db.list()?;
    if tasks.iter().filter(|task| task.status == "running").count() >= budget.max_concurrent_agents
    {
        return Ok(false);
    }
    if !tasks.iter().any(|t| {
        t.status == "queued"
            && !app.profile.approval_roles.contains(&t.role)
            && t.dependencies
                .iter()
                .all(|id| tasks.iter().any(|d| d.id == *id && d.status == "completed"))
    }) {
        return Ok(false);
    }
    let manifest = current_manifest(app, &tasks)?;
    for index in 0..tasks.len() {
        let task = &tasks[index];
        let Ok(model) = eligible_model(app, task, &tasks, &policy).map(str::to_owned) else {
            continue;
        };
        if validate_dispatch(app, task, manifest.as_ref()).is_err() {
            continue;
        }
        let Ok(permit) = app.capacity.acquire() else {
            return Ok(false);
        };
        if !app.db.claim(task.id, &model)? {
            continue;
        }
        app.db.event(Some(task.id), "Worker dispatched")?;
        if let Some(m) = &manifest {
            if let Err(error) = app.db.bind_run(task.id, m) {
                app.db
                    .finish(task.id, "blocked", "Could not bind manifest", true)?;
                return Err(error);
            }
        }
        spawn_claimed(app, task.clone(), model, manifest.clone(), permit);
        return Ok(true);
    }
    Ok(false)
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
    let objective = app.db.objective_for_task(task.id)?;
    if let Some(id) = objective {
        if app.db.is_delivery(id)? {
            mock_autonomy_available(&app)?;
            anyhow::ensure!(
                delivery::available(&app.cfg, &app.profile),
                "fixture delivery is disabled for this profile"
            );
            sleep(Duration::from_millis(app.cfg.mock.task_duration_ms)).await;
            return tokio::task::spawn_blocking(move || {
                delivery::run(&app.db, &app.state_dir, id, task.id)
            })
            .await
            .context("fixture worker failed")?;
        }
    }
    app.db.event(
        Some(task.id),
        &format!("Workflow attempt {} started", task.attempts + 1),
    )?;
    let worktree = if app.cfg.provider.mode == "codex" {
        let path = if objective.is_some() {
            workspace::prepare_objective_task(&app.db, &app.state_dir, &app.cfg.project.repo, &task)
                .await?
        } else {
            workspace::prepare(&app.db, &app.state_dir, &app.cfg.project.repo, &task).await?
        };
        Some(path)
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
    let objective_profile = if objective.is_some() && app.cfg.provider.mode == "codex" {
        let mut profile = (*app.profile).clone();
        // A first review plus a correction attempt is needed for the objective
        // feedback loop. The objective's own attempt and model limits still apply.
        profile.review_rounds = profile.review_rounds.max(2);
        Some(profile)
    } else {
        None
    };
    let execution = provider::Execution {
        cfg: &app.cfg,
        profile: objective_profile.as_ref().unwrap_or(&app.profile),
        contract: &app.contract,
        db: &app.db,
        task: &task,
        model: &model,
        worktree: worktree.as_deref(),
        state_dir: &app.state_dir,
        documents: documents.as_deref(),
    };
    let feature = app.db.feature_spec(task.id)?;
    let result = if feature.as_ref().is_some_and(|spec| !spec.approved) {
        anyhow::ensure!(
            feature_roles(&app).contains(&task.role),
            "feature execution is unavailable for this role"
        );
        let worktree = worktree
            .as_deref()
            .context("feature requires a live worktree")?;
        let documents = documents
            .as_deref()
            .context("feature requires artifact storage")?;
        let base = workspace::repo_head(worktree).await?;
        let before = workspace::source_fingerprint(worktree, &base).await?;
        let drafted = provider::prepare_feature(&execution, worktree).await;
        anyhow::ensure!(
            workspace::repo_head(worktree).await? == base
                && workspace::source_fingerprint(worktree, &base).await? == before,
            "read-only specification stage changed its worktree"
        );
        match drafted {
            Ok(brief) if brief.trim_start().starts_with("NEEDS_HUMAN") => {
                artifacts::write(documents, "brief.md", &brief)?;
                provider::Outcome::Blocked(brief)
            }
            Ok(brief) => {
                artifacts::write(documents, "brief.md", &brief)?;
                app.db.record_feature_spec(task.id, &base, &brief)?;
                return Ok(());
            }
            Err(outcome) => outcome,
        }
    } else {
        if feature.is_some() {
            anyhow::ensure!(
                feature_roles(&app).contains(&task.role),
                "feature execution is unavailable for this role"
            );
        }
        provider::execute(execution).await
    };
    if objective.is_some() {
        autonomy_available(&app)?;
        if app.cfg.provider.mode == "codex" {
            return match result {
                provider::Outcome::Review(summary) => {
                    let current = app.db.get(task.id)?;
                    if current.worktree.is_some() {
                        if let Err(error) = workspace::preserve_reviewed_output(
                            &app.cfg.project.repo,
                            &app.state_dir,
                            &current,
                            &app.db,
                        )
                        .await
                        {
                            return app.db.finish_live_objective_task(
                                task.id,
                                "blocked",
                                &format!("Could not preserve reviewed task output: {error:#}"),
                                true,
                            );
                        }
                        app.db
                            .event(Some(task.id), "Reviewed objective task output preserved")?;
                    }
                    app.db
                        .finish_live_objective_task(task.id, "completed", &summary, false)
                }
                provider::Outcome::Retry(summary) => {
                    let another =
                        config::route(&app.profile, &task.role, task.attempts + 1, false).is_some();
                    app.db.finish_live_objective_task(
                        task.id,
                        if another { "queued" } else { "failed" },
                        &summary,
                        false,
                    )
                }
                provider::Outcome::Interrupted(summary) => {
                    app.db
                        .finish_live_objective_task(task.id, "interrupted", &summary, true)
                }
                provider::Outcome::Infrastructure(summary) => app
                    .db
                    .finish_live_objective_task(task.id, "blocked", &summary, true),
                provider::Outcome::Blocked(summary) => app
                    .db
                    .finish_live_objective_task(task.id, "blocked", &summary, false),
            };
        }
        return match result {
            provider::Outcome::Review(_) => app.db.finish_mock_objective(task.id),
            _ => {
                app.db
                    .finish(task.id, "blocked", "Mock objective execution failed", false)?;
                Ok(())
            }
        };
    }
    if let (Some(dir), Some(_)) = (documents.as_deref(), worktree.as_deref()) {
        let (label, report) = match &result {
            provider::Outcome::Review(s) => ("Ready for human review", s),
            provider::Outcome::Retry(s) => ("Rework requested", s),
            provider::Outcome::Interrupted(s) => ("Interrupted", s),
            provider::Outcome::Infrastructure(s) => ("Infrastructure failure", s),
            provider::Outcome::Blocked(s) => ("Blocked", s),
        };
        let current_task = app.db.get(task.id)?;
        let recovery = workspace::recovery_snapshot(&app.cfg.project.repo, &current_task).await;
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
            "# Task #{} — {}\n\n**Status** {}\n\n## Recovery snapshot\n\n- Attempt: {}\n- Branch: `{}`\n- Recorded revision: `{}`\n- Worktree: `{}` ({})\n- Current change status: `{}`\n- Worker liveness: unknown; the factory does not track worker process liveness.\n\n## Worker report\n\n{}\n\n## Verification activity\n\n{}\n\n## Next safe step\n\nInspect the recorded revision and current worktree diff, then rerun any verification whose result is missing or still in progress. Do not assume a worker has stopped based on this record.\n",
            task.id, task.title, label, current_task.attempts,
            recovery["branch"].as_str().unwrap_or("unavailable"),
            recovery["revision"].as_str().unwrap_or("unavailable"),
            recovery["worktree"].as_str().unwrap_or("not recorded"),
            if recovery["worktree_present"].as_bool().unwrap_or(false) { "present" } else { "missing or not recorded" },
            recovery["change_status"].as_str().unwrap_or("unavailable"),
            report,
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
                app.wake.notify_one();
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

#[cfg(test)]
mod lab_dashboard_tests {
    use super::*;

    fn test_app(root: PathBuf) -> App {
        let source_root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let (cfg, profile, contract) =
            config::load(&source_root, Path::new("config/factory.toml")).unwrap();
        let budget = cfg.budget.clone();
        App {
            root,
            config_path: PathBuf::from("config/factory.toml"),
            cfg: Arc::new(cfg),
            budget: Arc::new(Mutex::new(budget)),
            profile: Arc::new(profile),
            contract: Arc::new(contract),
            db: Db::open(Path::new(":memory:")).unwrap(),
            quota: Arc::new(Mutex::new(Quota::unknown("test"))),
            state_dir: PathBuf::new(),
            manifests: None,
            sessions: Arc::new(Mutex::new(Default::default())),
            integration_lock: Arc::new(tokio::sync::Mutex::new(())),
            dispatch_lock: Arc::new(Mutex::new(())),
            wake: Arc::new(tokio::sync::Notify::new()),
            capacity: Arc::new(registry::Capacity::new(4)),
        }
    }

    fn temp_root(name: &str) -> PathBuf {
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        std::env::temp_dir().join(format!(
            "lab-dashboard-{name}-{}-{nonce}",
            std::process::id()
        ))
    }

    #[test]
    fn missing_lab_reports_are_unavailable_and_dispatch_stays_disabled() {
        let root = temp_root("missing");
        let app = test_app(root.clone());
        let status = lab_dashboard_snapshot(&app);
        assert_eq!(status["source"], "saved synthetic reports");
        assert_eq!(status["read_only"], true);
        assert_eq!(status["dispatch_enabled"], false);
        assert_eq!(status["manifest"]["status"], "unavailable");
        assert_eq!(status["evidence"]["status"], "unavailable");
        assert_eq!(status["approval"]["status"], "not granted");
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn invalid_saved_reports_are_quarantined_without_enabling_dispatch() {
        let root = temp_root("invalid");
        let lab = root.join("target/vm-qualification");
        std::fs::create_dir_all(&lab).unwrap();
        for name in [
            "qualification.json",
            "factory-task-report.json",
            "vmlinuz",
            "initrd.gz",
            "result.txt",
        ] {
            std::fs::write(lab.join(name), b"{}").unwrap();
        }
        let status = lab_dashboard_snapshot(&test_app(root.clone()));
        assert_eq!(status["manifest"]["status"], "quarantined");
        assert_eq!(status["evidence"]["status"], "quarantined");
        assert_eq!(status["cleanup"]["status"], "quarantined");
        assert_eq!(status["dispatch_enabled"], false);
        let _ = std::fs::remove_dir_all(root);
    }
}

#[cfg(test)]
mod objective_cli_tests {
    use super::{
        initialize_global_config, install_skill_file, is_connection_refused, parse_objective_args,
        read_global_config, read_objective_prompt, read_offline_projects,
        resolve_factory_config_from, task_role_is_dispatchable, update_global_config,
    };
    use crate::config::Profile;
    use std::path::{Path, PathBuf};

    fn temporary_prompt_path() -> PathBuf {
        std::env::temp_dir().join(format!(
            "excude-prompt-{}-{}.md",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ))
    }

    fn temporary_registry_root() -> PathBuf {
        std::env::temp_dir().join(format!(
            "excude-registry-cli-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ))
    }

    #[test]
    fn global_config_initializes_from_existing_local_config_and_routes_from_other_directories() {
        let repository_root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../..")
            .canonicalize()
            .unwrap();
        // config/local.toml is gitignored, so a clean checkout does not have it.
        let expected = if repository_root.join("config/local.toml").is_file() {
            PathBuf::from("config/local.toml")
        } else {
            PathBuf::from("config/factory.toml")
        };
        let temp_root = temporary_registry_root();
        std::fs::create_dir_all(&temp_root).unwrap();
        let global_path = temp_root.join(".excude/config.yaml");
        let global = initialize_global_config(&global_path, &repository_root, None, false).unwrap();

        assert_eq!(global.factory_root, repository_root);
        assert_eq!(global.factory_config, expected);
        let stored = read_global_config(&global_path).unwrap();
        assert_eq!(stored.factory_config, expected);

        let caller = temp_root.join("another-directory");
        std::fs::create_dir_all(&caller).unwrap();
        let (root, selected_config) =
            resolve_factory_config_from(&caller, &global_path, None).unwrap();
        assert_eq!(root, repository_root);
        assert_eq!(selected_config, expected);

        let explicit = Path::new("config/factory.toml");
        let (root, selected_config) =
            resolve_factory_config_from(&caller, &global_path, Some(explicit)).unwrap();
        assert_eq!(root, caller);
        assert_eq!(selected_config, explicit);

        update_global_config(&global_path, "factory-config", "config/factory.toml").unwrap();
        assert_eq!(
            read_global_config(&global_path).unwrap().factory_config,
            PathBuf::from("config/factory.toml")
        );
        assert!(
            update_global_config(&global_path, "factory-config", "config/missing.toml").is_err()
        );
        assert_eq!(
            read_global_config(&global_path).unwrap().factory_config,
            PathBuf::from("config/factory.toml")
        );
        std::fs::remove_dir_all(temp_root).unwrap();
    }

    #[test]
    fn global_config_does_not_replace_existing_file_without_force() {
        let repository_root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let temp_root = temporary_registry_root();
        std::fs::create_dir_all(&temp_root).unwrap();
        let global_path = temp_root.join("config.yaml");
        std::fs::write(&global_path, "preserve: this\n").unwrap();

        let result = initialize_global_config(&global_path, repository_root.as_path(), None, false);

        assert!(result.is_err());
        assert_eq!(
            std::fs::read_to_string(&global_path).unwrap(),
            "preserve: this\n"
        );
        std::fs::remove_dir_all(temp_root).unwrap();
    }

    #[test]
    fn offline_project_list_reads_registry_without_mutating_it() {
        let root = temporary_registry_root();
        let state = root.join(".factory/mock/factory-registry-context");
        std::fs::create_dir_all(&state).unwrap();
        let database = state.join("factory.db");
        let connection = rusqlite::Connection::open(&database).unwrap();
        connection
            .execute_batch(
                "CREATE TABLE factory_projects (
                    id INTEGER PRIMARY KEY,
                    config TEXT NOT NULL,
                    name TEXT NOT NULL,
                    archived INTEGER NOT NULL DEFAULT 0
                );
                INSERT INTO factory_projects(id, config, name, archived) VALUES
                    (1, '/projects/arx/config/factory.toml', 'Arx', 0),
                    (2, '/projects/old/config/factory.toml', 'Old', 1);",
            )
            .unwrap();
        drop(connection);

        let source_root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let (cfg, _, _) =
            crate::config::load(&source_root, Path::new("config/factory.toml")).unwrap();
        let projects =
            read_offline_projects(&root, Path::new("config/factory.toml"), &cfg).unwrap();

        assert_eq!(projects.len(), 2);
        assert_eq!(projects[0]["id"], 1);
        assert_eq!(projects[0]["status"], "factory_unreachable");
        assert_eq!(projects[0]["available"], false);
        assert_eq!(projects[1]["status"], "archived");
        assert_eq!(projects[0]["config"], "/projects/arx/config/factory.toml");
        assert!(database.is_file());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn offline_project_list_does_not_create_a_missing_registry() {
        let root = temporary_registry_root();
        let source_root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let (cfg, _, _) =
            crate::config::load(&source_root, Path::new("config/factory.toml")).unwrap();

        let error =
            read_offline_projects(&root, Path::new("config/factory.toml"), &cfg).unwrap_err();

        assert!(error
            .to_string()
            .contains("no local project registry exists"));
        assert!(!root
            .join(".factory/mock/factory-registry-context/factory.db")
            .exists());
        assert!(!is_connection_refused(&error));
    }

    #[test]
    fn reads_the_entire_prompt_file() {
        let path = temporary_prompt_path();
        let expected = "Build a bounded API.\nAcceptance: cancellation is observable.\n";
        std::fs::write(&path, expected).unwrap();
        assert_eq!(
            read_objective_prompt(None, Some(path.clone())).unwrap(),
            expected
        );
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn rejects_missing_or_conflicting_prompt_sources() {
        let path = temporary_prompt_path();
        std::fs::write(&path, "from file").unwrap();
        assert!(read_objective_prompt(None, None).is_err());
        assert!(read_objective_prompt(Some("inline".into()), Some(path.clone())).is_err());
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn parses_prompt_file_project_and_bounded_options() {
        let args = [
            "--prompt-file".into(),
            "brief.md".into(),
            "--project".into(),
            "Arx".into(),
            "--max-workers".into(),
            "2".into(),
            "--max-followups".into(),
            "4".into(),
            "--max-depth".into(),
            "2".into(),
            "--config".into(),
            "config/local.toml".into(),
            "--dry-run".into(),
            "--json".into(),
        ];
        let options = parse_objective_args(&args).unwrap();
        assert_eq!(options.prompt_file, Some(PathBuf::from("brief.md")));
        assert_eq!(options.project.as_deref(), Some("Arx"));
        assert_eq!(options.max_workers, Some(2));
        assert_eq!(options.max_followups, Some(4));
        assert_eq!(options.max_depth, Some(2));
        assert_eq!(
            options.config_path,
            Some(PathBuf::from("config/local.toml"))
        );
        assert!(options.dry_run && options.json_output);
    }

    #[test]
    fn rejects_invalid_cli_bounds_and_unknown_options() {
        let args = ["--max-workers".into(), "many".into()];
        assert!(parse_objective_args(&args).is_err());
        let args = ["--surprise".into()];
        assert!(parse_objective_args(&args).is_err());
    }

    #[test]
    fn task_cli_cannot_queue_approval_only_or_read_only_roles() {
        let profile: Profile = toml::from_str(
            "name='test'\ncontract='test'\nroles=['native','researcher','owner']\napproval_roles=['owner']\nread_only_roles=['researcher']",
        ).unwrap();
        assert!(task_role_is_dispatchable(&profile, "native"));
        assert!(!task_role_is_dispatchable(&profile, "researcher"));
        assert!(!task_role_is_dispatchable(&profile, "owner"));
        assert!(!task_role_is_dispatchable(&profile, "missing"));
    }

    #[test]
    fn skill_install_is_idempotent_and_requires_force_to_replace() {
        let root = temporary_prompt_path().with_extension("install-test");
        let target = root.join("skills/excude/SKILL.md");
        install_skill_file(&target, false, "bundled skill").unwrap();
        install_skill_file(&target, false, "bundled skill").unwrap();
        assert!(install_skill_file(&target, false, "new skill").is_err());
        assert_eq!(std::fs::read_to_string(&target).unwrap(), "bundled skill");
        install_skill_file(&target, true, "new skill").unwrap();
        assert_eq!(std::fs::read_to_string(&target).unwrap(), "new skill");
        std::fs::remove_dir_all(root).unwrap();
    }
}
