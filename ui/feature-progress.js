"use strict";
(() => {
  if (location.protocol === "file:" || new URLSearchParams(location.search).has("preview")) return;
  const button = document.getElementById("open-feature-progress");
  const dialog = document.getElementById("feature-progress-view");
  if (!button || !dialog) return;
  const heading = document.createElement("div");
  heading.className = "dialog-heading";
  const title = document.createElement("h2");
  title.textContent = "Feature objectives";
  const close = document.createElement("button");
  close.className = "secondary";
  close.type = "button";
  close.textContent = "Back";
  close.onclick = () => {
    dialog.hidden = true;
    document.getElementById("task-dialog").classList.remove("workspace-open");
    document.getElementById("task-fields").hidden = false;
  };
  heading.append(title, close);
  const select = document.createElement("select");
  select.setAttribute("aria-label", "Select feature objective");
  const content = document.createElement("div");
  const error = document.createElement("p");
  error.setAttribute("role", "alert");
  dialog.append(heading, select, content, error);
  let request = 0;
  function add(parent, tag, value) {
    const node = document.createElement(tag);
    node.textContent = value;
    parent.append(node);
    return node;
  }
  async function get(path) {
    const res = await fetch(path);
    const body = await res.json();
    if (!res.ok) throw Error(body.error || "Unable to load objective");
    return body;
  }
  async function refresh() {
    const token = ++request;
    try {
      const board = await get("/api/dashboard");
      if (token !== request || dialog.hidden) return;
      const selected = select.value;
      const features = board.tasks.filter(t => Object.hasOwn(board.feature_specs || {}, t.id));
      select.replaceChildren(...features.map(t => new Option(`#${t.id} · ${t.title} · ${t.status}`, t.id)));
      if (features.some(t => String(t.id) === selected)) select.value = selected;
      if (!features.length) {
        content.replaceChildren();
        add(content, "p", "No feature objectives have been created in this project.");
        return;
      }
      const progress = await get(`/api/features/${select.value}/progress`);
      if (token !== request || dialog.hidden) return;
      error.textContent = "";
      content.replaceChildren();
      const task = progress.task;
      add(content, "h3", task.title);
      add(content, "p", `Status: ${task.status} · ${progress.completed_tasks}/${progress.total_tasks} accepted tasks`);
      if (progress.current_stage) add(content, "p", `Current recorded stage: ${progress.current_stage}`);
      const reason = board.dispatch_reasons?.[task.id];
      if (task.status === "queued") add(content, "p", board.paused ? "Factory dispatch is paused." : reason || "Ready for dispatch.");
      if (progress.decision_required) add(content, "p", "Operator decision required. Open the task inspector to act.");
      else if (["blocked", "failed", "interrupted"].includes(task.status))
        add(content, "p", task.summary || "Inspect the task for the blocking reason.");
      add(content, "p", `Role: ${task.role} · Model: ${task.model || "Unassigned"} · Attempts: ${task.attempts}`);
      if (progress.agent_stats) {
        const stats = progress.agent_stats;
        add(content, "h4", "Agent activity");
        add(content, "p", `${stats.calls} recorded calls · ${stats.elapsed_seconds}s combined agent time`);
        const stages = add(content, "ul", "");
        for (const [stage, value] of Object.entries(stats.stages || {})) {
          add(stages, "li", `${stage} · ${value.calls} calls · ${value.elapsed_seconds}s · ${value.active} active · ${value.failed} failed · ${value.incomplete} incomplete`);
        }
      }
      const inspect = add(content, "button", "Open task inspector");
      inspect.className = "secondary";
      inspect.onclick = () => {
        dialog.hidden = true;
        document.getElementById("task-dialog").classList.remove("workspace-open");
        document.getElementById("task-fields").hidden = false;
        const row = document.querySelector(`#task-list tr[data-id="${Number(task.id)}"]`);
        if (row) { row.click(); row.scrollIntoView({block:"center"}); }
        else {
          document.querySelector('#filters [data-filter="all"]')?.click();
          const visible = document.querySelector(`#task-list tr[data-id="${Number(task.id)}"]`);
          if (visible) { visible.click(); visible.scrollIntoView({block:"center"}); }
        }
      };
      const spec = add(content, "details", "");
      add(spec, "summary", progress.specification?.approved ? "Approved specification" : "Proposed specification");
      add(spec, "pre", progress.specification?.brief || "No specification recorded yet.");
      add(content, "h4", "Acceptance criteria");
      add(content, "p", task.acceptance);
      add(content, "h4", "Activity");
      const timeline = add(content, "ol", "");
      for (const event of progress.activity) {
        const item = add(timeline, "li", `${event.stage} · ${event.outcome} · ${new Date(event.at).toLocaleString()}`);
        item.dataset.eventId = event.id;
      }
      if (!progress.activity.length) add(content, "p", "No lifecycle events recorded.");
      add(content, "h4", "Verification");
      for (const run of progress.verifications) add(content, "p", `${run.status} · ${run.created_at}`);
      if (!progress.verifications.length) add(content, "p", "No persisted verification reports.");
      add(content, "h4", "Lessons");
      for (const lesson of progress.lessons) add(content, "p", `${lesson.title} · ${lesson.status}`);
      if (!progress.lessons.length) add(content, "p", "No lessons recorded for this task.");
    } catch (e) { if (token === request) error.textContent = e.message; }
  }
  button.onclick = () => {
    document.getElementById("task-fields").hidden = true;
    document.getElementById("multi-objective-actions").hidden = true;
    document.getElementById("objective-workspace").hidden = true;
    document.getElementById("task-dialog").classList.add("workspace-open");
    dialog.hidden = false;
    refresh();
  };
  select.onchange = refresh;
  setInterval(() => { if (!dialog.hidden && document.activeElement !== select) refresh(); }, 5000);
})();
