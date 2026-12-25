"use strict";
(() => {
  const byId = id => document.getElementById(id);
  const svgNS = "http://www.w3.org/2000/svg";
  let open = false, selectedTask = null, snapshot = null, graphKey = "", stageKey = "";
  let events = [], requested = 0, lastFetch = 0, lastTaskState = "", chosenRound = "latest";
  let activityEvents = [], activityKey = "", activityScope = "selected";
  let observer;
  const element = (tag, className, text) => {
    const el = document.createElement(tag);
    if (className) el.className = className;
    if (text !== undefined) el.textContent = text;
    return el;
  };
  const taskState = task => {
    const waiting = task.dependencies.filter(id => !snapshot.tasks.some(t => t.id === id && t.status === "completed"));
    return task.status === "queued" && waiting.length ? "waiting" : task.status;
  };
  // Lay out dependencies from left to right. Unresolved cycles remain visible in the last column.
  function columns(tasks) {
    const levels = new Map(), remaining = new Map(tasks.map(t => [t.id, t]));
    while (remaining.size) {
      let progress = false;
      for (const [id, task] of remaining) {
        const deps = task.dependencies.filter(d => tasks.some(t => t.id === d));
        if (deps.some(d => !levels.has(d))) continue;
        levels.set(id, deps.length ? Math.max(...deps.map(d => levels.get(d))) + 1 : 0);
        remaining.delete(id); progress = true;
      }
      if (!progress) {
        const level = Math.max(-1, ...levels.values()) + 1;
        for (const id of remaining.keys()) levels.set(id, level);
        break;
      }
    }
    const result = [];
    for (const task of [...tasks].sort((a,b) => a.id-b.id)) {
      const level = levels.get(task.id) || 0;
      (result[level] ||= []).push(task);
    }
    return result.filter(Boolean);
  }
  function drawEdges() {
    if (!open || !snapshot) return;
    const canvas = byId("workflow-canvas"), svg = byId("workflow-edges");
    const bounds = canvas.getBoundingClientRect();
    svg.replaceChildren();
    const defs = document.createElementNS(svgNS, "defs"), marker = document.createElementNS(svgNS, "marker");
    marker.setAttribute("id", "workflow-arrow"); marker.setAttribute("viewBox", "0 0 10 10");
    marker.setAttribute("refX", "9"); marker.setAttribute("refY", "5");
    marker.setAttribute("markerWidth", "6"); marker.setAttribute("markerHeight", "6"); marker.setAttribute("orient", "auto-start-reverse");
    const arrow = document.createElementNS(svgNS, "path"); arrow.setAttribute("d", "M 0 0 L 10 5 L 0 10 z");
    arrow.setAttribute("fill", "currentColor"); marker.append(arrow); defs.append(marker); svg.append(defs);
    const nodes = new Map([...byId("workflow-graph").querySelectorAll("[data-task]")].map(el => [Number(el.dataset.task), el.getBoundingClientRect()]));
    for (const task of snapshot.tasks) for (const dep of task.dependencies) {
      const a = nodes.get(dep), b = nodes.get(task.id);
      if (!a || !b) continue;
      const x1 = a.right-bounds.left, y1 = a.top+a.height/2-bounds.top;
      const x2 = b.left-bounds.left, y2 = b.top+b.height/2-bounds.top;
      const bend = Math.max(24, Math.abs(x2-x1)/2);
      const path = document.createElementNS(svgNS, "path");
      path.setAttribute("d", `M ${x1} ${y1} C ${x1+bend} ${y1}, ${x2-bend} ${y2}, ${x2-3} ${y2}`);
      path.setAttribute("class", "workflow-edge" + (snapshot.tasks.find(t => t.id === dep)?.status === "completed" ? " ready" : ""));
      path.setAttribute("marker-end", "url(#workflow-arrow)"); svg.append(path);
    }
  }
  function renderGraph() {
    const graph = byId("workflow-graph");
    const key = JSON.stringify([selectedTask, snapshot.tasks.map(t => [t.id,t.title,t.status,t.role,t.dependencies,t.attempts])]);
    if (key === graphKey) return;
    graphKey = key;
    const focused = document.activeElement?.dataset?.task;
    graph.replaceChildren();
    for (const group of columns(snapshot.tasks)) {
      const col = element("div", "workflow-column");
      for (const task of group) {
        const state = taskState(task), button = element("button", "workflow-node state-"+state);
        button.type = "button"; button.dataset.task = task.id;
        button.setAttribute("aria-pressed", String(task.id === selectedTask));
        button.append(element("span", "workflow-node-meta", `#${task.id} · ${task.role}`),
          element("strong", "", task.title), element("span", "workflow-state", state));
        if (state === "running") button.append(element("span", "workflow-node-activity"));
        if (state === "waiting") {
          const missing = task.dependencies.filter(id => !snapshot.tasks.some(t => t.id === id && t.status === "completed"));
          button.append(element("span", "workflow-node-meta", "Waiting on "+missing.map(id => "#"+id).join(", ")));
        }
        button.onclick = () => selectTask(task.id);
        col.append(button);
      }
      graph.append(col);
    }
    if (!snapshot.tasks.length) graph.append(element("p", "", "No tasks yet."));
    if (focused) graph.querySelector(`[data-task="${focused}"]`)?.focus({preventScroll:true});
    drawEdges();
  }
  function updateNodeActivity() {
    for (const label of byId("workflow-graph").querySelectorAll(".workflow-node-activity")) {
      const id = Number(label.closest("[data-task]").dataset.task);
      const event = snapshot.events.find(e => e.task_id === id && usefulActivity(e));
      const text = event ? String(event.message) : "Waiting for a recorded event";
      label.textContent = text.length > 90 ? text.slice(0, 90)+"…" : text;
    }
  }
  function rounds() {
    const groups = [];
    let current;
    for (const event of [...events].reverse()) {
      if (/^Workflow attempt \d+ started$/.test(event.message)) {
        current = { id: String(event.id), label: event.message.replace("Workflow attempt ", "Attempt ").replace(" started", ""), events: [] };
        groups.push(current);
      } else {
        if (!current) { current = {id:"older",label:"Earlier activity",events:[]}; groups.push(current); }
        current.events.push(event);
      }
    }
    return groups;
  }
  function renderStages() {
    const task = snapshot?.tasks.find(t => t.id === selectedTask);
    byId("workflow-task-title").textContent = task ? `#${task.id} · ${task.title}` : "Task activity";
    byId("workflow-task-caption").textContent = task ? `${task.role} · ${taskState(task)}` : "Select a task above.";
    byId("workflow-inspect").disabled = !task;
    const reason = byId("workflow-reason");
    const waiting = task?.dependencies.filter(id => !snapshot.tasks.some(t => t.id === id && t.status === "completed")) || [];
    const explanation = task?.status === "queued" && waiting.length ? "Waiting for "+waiting.map(id => "#"+id).join(", ")
      : ["blocked","failed","interrupted"].includes(task?.status) ? (task.summary || "Inspect the task for details.").slice(0,500)
      : task?.status === "review" ? "Waiting for human approval." : "";
    reason.hidden = !explanation; reason.textContent = explanation;
    const groups = rounds(), select = byId("workflow-round"), target = byId("workflow-stages");
    const latest = groups.at(-1);
    if (chosenRound !== "latest" && !groups.some(g => g.id === chosenRound)) chosenRound = "latest";
    const group = chosenRound === "latest" ? latest : groups.find(g => g.id === chosenRound);
    const key = JSON.stringify([task?.id,task?.status,groups,chosenRound]);
    if (key === stageKey) return;
    stageKey = key;
    select.replaceChildren();
    const latestOption = element("option", "", latest ? "Latest · "+latest.label : "No recorded attempts");
    latestOption.value = "latest"; select.append(latestOption);
    for (const g of groups.slice(0,-1).reverse()) {
      const option = element("option", "", g.label); option.value = g.id; select.append(option);
    }
    select.value = chosenRound; select.disabled = groups.length < 2;
    target.replaceChildren();
    const steps = new Map();
    for (const e of group?.events || []) {
      let match = e.message.match(/^Workflow stage (researcher|planner|builder|reviewer) (started|completed|failed)$/);
      let name, state;
      if (match) {
        name = ({researcher:"Research",planner:"Implementation brief",builder:"Builder",reviewer:"Independent review"})[match[1]];
        state = match[2] === "started" ? "running" : match[2];
      } else if ((match = e.message.match(/^(Running|Passed) gate (.+)$/))) {
        name = match[2]; state = match[1] === "Running" ? "running" : "completed";
      } else if ((match = e.message.match(/^Gate (.+) failed \(exit/))) {
        name = match[1]; state = "failed";
      } else continue;
      const key = (e.message.startsWith("Workflow") ? "stage:" : "gate:") + name;
      steps.set(key, {name, state, time:e.created_at, kind:key.startsWith("stage:")?"Agent stage":"Host check"});
    }
    if (!steps.size) {
      target.append(element("p", "workflow-empty", "No stage events recorded for this attempt yet."));
      return;
    }
    for (const step of steps.values()) {
      const state = step.state === "running" && (group !== latest || task?.status !== "running") ? "interrupted" : step.state;
      const card = element("article", "workflow-step state-"+state);
      card.append(element("span", "workflow-node-meta", step.kind), element("strong", "", step.name),
        element("span", "workflow-state", state));
      if (step.time) card.append(element("time", "workflow-node-meta", new Date(step.time).toLocaleTimeString([], {hour:"2-digit",minute:"2-digit"})));
      target.append(card);
    }
  }
  function usefulActivity(event) {
    return event.task_id != null && event.message &&
      !/^(Completed turn usage:|Completed reasoning$|Completed tool call \(name unavailable\))/.test(event.message);
  }
  function renderActivity() {
    if (!open || !snapshot) return;
    const target = byId("workflow-activity");
    const source = activityScope === "all" ? snapshot.events : activityEvents;
    const items = (source || []).filter(usefulActivity).slice(0, 50);
    const running = snapshot.tasks.filter(t => t.status === "running").length;
    byId("workflow-activity-caption").textContent =
      `${running} running · ${activityScope === "all" ? "All tasks" : "Selected task"} · Updates automatically`;
    const key = JSON.stringify([activityScope, selectedTask, items.map(e=>e.id)]);
    if (key === activityKey) return;
    activityKey = key;
    const expanded = new Set([...target.querySelectorAll("details[open]")].map(el=>el.dataset.event));
    const scroll = target.scrollTop, height = target.scrollHeight;
    target.replaceChildren();
    if (!items.length) target.append(element("p", "workflow-empty", "No activity recorded yet."));
    for (const event of items) {
      const row = element("article", "workflow-activity-row");
      const meta = element("div", "workflow-activity-meta");
      const time = element("time", "", new Date(event.created_at).toLocaleTimeString([], {hour:"2-digit",minute:"2-digit",second:"2-digit"}));
      time.dateTime = event.created_at; meta.append(time);
      if (activityScope === "all") {
        const task = element("button", "secondary small", "Task #"+event.task_id);
        task.onclick = () => { activityScope = "selected"; byId("workflow-activity-scope").value = "selected"; selectTask(event.task_id); };
        meta.append(task);
      }
      row.append(meta);
      const message = String(event.message);
      const body = element("div", "workflow-activity-message", message.length > 220 ? message.slice(0, 220)+"…" : message);
      row.append(body);
      if (event.detail || message.length > 220) {
        const detail = element("details", "workflow-activity-detail"); detail.dataset.event = String(event.id);
        detail.open = expanded.has(String(event.id));
        detail.append(element("summary", "", event.detail ? "Command details" : "Full message"));
        if (message.length > 220) detail.append(element("pre", "", message));
        if (event.detail) detail.append(element("pre", "", event.detail));
        row.append(detail);
      }
      target.append(row);
    }
    if (scroll > 0) target.scrollTop = scroll + Math.max(0, target.scrollHeight-height);
  }
  async function loadEvents(force = false) {
    if (!open || selectedTask === null) return;
    const task = snapshot.tasks.find(t => t.id === selectedTask);
    if (!task) return;
    const state = `${task.status}:${task.attempts}`;
    if (!force && state === lastTaskState && Date.now()-lastFetch < 3000) return;
    lastFetch = Date.now(); lastTaskState = state;
    const token = ++requested, id = selectedTask;
    try {
      const [result, activity] = await Promise.all([
        api("/api/tasks/"+id+"/workflow"), api("/api/tasks/"+id+"/events")
      ]);
      if (!open || token !== requested || id !== selectedTask) return;
      events = result; activityEvents = activity; renderStages(); renderActivity();
    } catch (error) {
      if (open && token === requested) byId("workflow-stages").textContent = "Could not load workflow: "+error.message;
    }
  }
  function selectTask(id) {
    selectedTask = id; chosenRound = "latest"; events = []; activityEvents = []; stageKey = ""; requested++;
    renderGraph(); updateNodeActivity(); renderStages(); renderActivity(); void loadEvents(true);
  }
  function render(data) {
    snapshot = data;
    if (!open) return;
    byId("workflow-count").textContent = data.tasks.length+" tasks";
    if (selectedTask === null || !data.tasks.some(t => t.id === selectedTask)) {
      const task = data.tasks.find(t => t.status === "running") || data.tasks.find(t => t.status === "blocked") || data.tasks[0];
      if (task) selectTask(task.id);
    }
    renderGraph(); updateNodeActivity(); renderStages(); renderActivity(); void loadEvents();
  }
  function toggle(show) {
    open = show;
    byId("dashboard-view").hidden = show; byId("workflow-view").hidden = !show;
    byId("open-workflow").setAttribute("aria-pressed", String(show));
    if (show && snapshot) {
      graphKey = ""; render(snapshot);
      if (typeof ResizeObserver !== "undefined" && !observer) {
        observer = new ResizeObserver(drawEdges); observer.observe(byId("workflow-canvas"));
      }
    } else requested++;
  }
  byId("open-workflow").onclick = () => toggle(!open);
  byId("back-dashboard").onclick = () => toggle(false);
  byId("workflow-round").onchange = e => { chosenRound = e.target.value; renderStages(); };
  byId("workflow-activity-scope").onchange = e => { activityScope = e.target.value; renderActivity(); if (activityScope === "selected") void loadEvents(true); };
  byId("workflow-inspect").onclick = () => {
    if (selectedTask === null) return;
    selected = selectedTask; globalLog = false; toggle(false);
    if (snapshot) { window.render(); void loadBoard(); renderEvents().catch(e => notice(e.message,true)); }
    byId("task-details").scrollIntoView({block:"start"});
  };
  window.addEventListener("resize", drawEdges);
  window.ExcudeWorkflow = {render};
})();
