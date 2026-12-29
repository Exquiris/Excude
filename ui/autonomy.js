"use strict";
(() => {
  if (location.protocol === "file:" || new URLSearchParams(location.search).has("preview")) return;
  const button = document.getElementById("open-objectives");
  const dialog = document.getElementById("objective-workspace");
  if (!button || !dialog) return;
  dialog.innerHTML = `<div class="dialog-heading"><div><h2>Objectives</h2><p data-mode>Local objective controls. Operator identity is unverified.</p></div><button class="secondary" data-close>Close</button></div>
    <details data-collaboration hidden><summary>Draft a collaborative objective</summary>
    <p>Prepare an editable plan with an implementation task and a final integration task. Review the plan before importing it.</p>
    <form data-draft-collaboration>
    <label>Title<input name="title" required maxlength="160"></label>
    <label>Objective<textarea name="objective" required maxlength="32000"></textarea></label>
    <label>Acceptance criteria<textarea name="acceptance" required maxlength="16000"></textarea></label>
    <label>Implementation role<select name="implementation_role"></select></label>
    <label>Final verification role<select name="final_role"></select></label>
    <label>Maximum follow-ups<input name="followups" type="number" min="0" max="32" value="8" required></label>
    <label>Maximum depth<input name="depth" type="number" min="0" max="4" value="2" required></label>
    <button class="secondary">Prepare editable plan</button></form></details>
    <details data-live-plan hidden><summary>Import a fixed live objective plan</summary>
    <p>Review the bounded task graph before import. Import leaves it paused; resume starts live Codex workers.</p>
    <form data-import-plan><label>Objective plan JSON<textarea name="plan" rows="10" required placeholder='{"version":1,"title":"...","repository":"/absolute/repository/path","max_workers":2,"max_attempts":2,"timeout_secs":1800,"max_followups":8,"max_depth":2,"tasks":[]}'></textarea></label>
    <button class="primary">Import paused plan</button></form></details>
    <details data-delivery hidden><summary>Submit a fixture objective</summary>
    <p>Exercises counter validation in a disposable Git repository using simulated workers.</p>
    <form data-submit-delivery><label>Title<input name="title" required maxlength="200" value="Count validation"></label>
    <label>Objective<textarea name="objective" required maxlength="2000">Reject negative counts, preserve zero and positive values, and cover the behavior with tests.</textarea></label>
    <button class="primary">Draft specification</button></form></details>
    <div data-list></div><details data-mock><summary>Authorize a mock scenario</summary>
    <form data-start><label>Title<input name="title" required maxlength="200"></label>
    <label>Objective<textarea name="objective" required></textarea></label>
    <label>Acceptance criteria<textarea name="acceptance" required></textarea></label>
    <label>Role<select name="role"></select></label>
    <label>Scenario<select name="scenario"><option>simple</option><option>parallel</option><option>blocker</option></select></label>
    <label>Maximum workers<input name="workers" type="number" min="1" max="16" value="2" required></label>
    <label>Maximum follow-ups<input name="followups" type="number" min="0" max="32" value="4" required></label>
    <label>Maximum depth<input name="depth" type="number" min="0" max="4" value="2" required></label>
    <label>Maximum attempts<input name="attempts" type="number" min="1" max="5" value="2" required></label>
    <label>Time limit in seconds<input name="seconds" type="number" min="1" max="86400" value="600" required></label>
    <button class="primary">Authorize mock run</button></form></details><p data-error role="alert"></p>`;
  const list = dialog.querySelector("[data-list]");
  const error = dialog.querySelector("[data-error]");
  const form = dialog.querySelector("[data-start]");
  let defaults;
  let lastObjectives;
  const drafts = new Map();
  async function api(path, body) {
    const res = await fetch("/api/" + path, body ? {method:"POST",headers:{"Content-Type":"application/json"},body:JSON.stringify(body)} : {});
    const data = await res.json();
    if (!res.ok) throw Error(data.error || "Request failed");
    return data;
  }
  function showError(e) { error.textContent = e.message; }
  function text(parent, tag, content) {
    const node = document.createElement(tag);
    node.textContent = content;
    parent.append(node);
    return node;
  }
  function duration(seconds) {
    if (!Number.isFinite(seconds)) return "unavailable";
    const value = Math.max(0, Math.floor(seconds));
    const hours = Math.floor(value / 3600);
    const minutes = Math.floor((value % 3600) / 60);
    return [hours ? hours + "h" : "", minutes ? minutes + "m" : "", (value % 60) + "s"].filter(Boolean).join(" ");
  }
  function renderObjectiveStats(section, stats) {
    text(section, "h4", "Objective statistics");
    const list = text(section, "ul", "");
    text(list, "li", `Wall time · ${duration(stats.wall_seconds)}`);
    text(list, "li", `Approval wait · ${duration(stats.approval_wait_seconds)}${stats.approval_wait_active ? " · waiting now" : ""}`);
    text(list, "li", `Review calls · ${stats.review_calls} · security review calls · ${stats.security_review_calls}`);
    text(list, "li", `Additional task attempts · ${stats.correction_attempts}`);
    const tokens = stats.tokens;
    const count = value => value == null ? "unavailable" : Number(value).toLocaleString();
    if (!tokens?.reported_turns) {
      text(list, "li", "Token usage · unavailable (no reported turns)");
    } else {
      text(list, "li", `Reported tokens · ${count(tokens.input_tokens)} input · ${count(tokens.output_tokens)} output · ${tokens.reported_turns} turns`);
      text(list, "li", `Included in totals · ${count(tokens.cached_input_tokens)} cached input · ${count(tokens.reasoning_output_tokens)} reasoning output`);
      text(section, "p", "Token totals cover reported completed turns only. Interrupted or unreported turns may be missing.");
    }
  }
  function renderDelivery(section, obj) {
    const delivery = obj.delivery;
    const spec = delivery.specifications.at(-1);
    text(section, "p", delivery.request);
    text(section, "h4", `Specification v${spec.revision}`);
    text(section, "p", spec.research);
    text(section, "p", spec.constraints);
    const criteria = text(section, "ul", "");
    for (const criterion of spec.criteria) text(criteria, "li", `${criterion.id} · ${criterion.requirement}`);
    text(section, "p", spec.verification_plan);
    for (const clarification of spec.clarifications) text(section, "p", clarification);
    const tasks = obj.tasks.length ? text(section, "ul", "") : null;
    for (const task of obj.tasks) {
      const dependencies = task.dependencies.length ? ` · after #${task.dependencies.join(", #")}` : "";
      text(tasks, "li", `#${task.id} ${task.title} · ${task.status}${dependencies}`);
    }
    if (obj.status === "escalated") {
      const blocked = obj.events.at(-1);
      if (blocked) text(section, "p", blocked.detail);
    }
    const handoff = delivery.handoff;
    if (handoff) {
      text(section, "h4", "Objective handoff");
      text(section, "p", handoff.summary);
      if (handoff.repository) text(section, "p", handoff.repository);
      text(section, "code", `${handoff.branch} @ ${handoff.candidate}`);
      text(section, "p", handoff.verification);
      const evidence = text(section, "ul", "");
      for (const criterion of handoff.criteria) text(evidence, "li", `${criterion.id} · ${criterion.evidence}`);
      if (handoff.resolved_findings?.length) text(section, "p", `Resolved findings · ${handoff.resolved_findings.join(", ")}`);
      for (const deviation of handoff.plan_deviations || []) text(section, "p", deviation);
      text(section, "p", handoff.limitations);
    }
    async function send(action, fields, button, draftKey) {
      if (button) button.disabled = true;
      try {
        await api(`objectives/${obj.id}/delivery`, {action, ...fields});
        drafts.delete(draftKey);
        error.textContent = "";
        await refresh();
      } catch(e) { showError(e); }
      finally { if (button) button.disabled = false; }
    }
    function control(label, action, fields = {}, primary = false) {
      const button = text(section, "button", label);
      button.className = primary ? "primary" : "secondary";
      button.onclick = () => send(action, fields, button);
    }
    function noteForm(label, key, field, fields, actions) {
      const form = document.createElement("form");
      const noteLabel = text(form, "label", label);
      const note = document.createElement("textarea");
      note.required = true;
      note.maxLength = 2000;
      note.rows = 2;
      note.value = drafts.get(key) || "";
      note.oninput = () => drafts.set(key, note.value);
      noteLabel.append(note);
      for (const [action, name, primary] of actions) {
        const button = text(form, "button", name);
        button.type = "submit";
        button.value = action;
        button.className = primary ? "primary" : "secondary";
      }
      form.onsubmit = e => {
        e.preventDefault();
        if (!e.submitter || !note.value.trim()) return;
        return send(e.submitter.value, {...fields, [field]: note.value.trim()}, e.submitter, key);
      };
      section.append(form);
    }
    if (obj.status === "awaiting_spec") {
      const fields = {expected_revision: spec.revision};
      noteForm("Specification clarification", `spec/${obj.id}/${spec.revision}`, "clarification", fields, [
        ["revise", "Add clarification", false],
      ]);
      control("Approve specification", "approve_spec", fields, true);
    }
    if (obj.status === "escalated" && delivery.recoverable) control("Resume after recovery", "recover");
    if (obj.status === "ready") {
      noteForm("Decision on this candidate", `candidate/${obj.id}/${handoff.candidate}`, "decision", {candidate: handoff.candidate}, [
        ["accept", "Accept candidate", true],
        ["reject", "Reject candidate", false],
      ]);
    }
    if (["awaiting_spec", "active", "escalated", "ready"].includes(obj.status)) control("Cancel objective", "cancel");
  }
  async function refresh() {
    const data = await api("objectives");
    defaults = data.defaults;
    const execution = defaults.execution || data.execution || "mock";
    dialog.querySelector("[data-delivery]").hidden = !defaults.delivery_fixture;
    dialog.querySelector("[data-live-plan]").hidden = execution !== "codex";
    dialog.querySelector("[data-collaboration]").hidden = execution !== "codex";
    for (const select of dialog.querySelectorAll("[data-draft-collaboration] select")) {
      if (!select.options.length) for (const role of defaults.roles) select.add(new Option(role,role));
    }
    dialog.querySelector("[data-mock]").hidden = execution !== "mock";
    dialog.querySelector("[data-mode]").textContent = execution === "codex"
      ? "Live Codex execution · local dashboard authority is unverified"
      : "Mock execution only · local dashboard authority is unverified";
    const select = form.elements.role;
    if (!select.options.length) for (const role of defaults.roles) select.add(new Option(role,role));
    const snapshot = JSON.stringify(data.objectives);
    if (lastObjectives === snapshot) return;
    lastObjectives = snapshot;
    list.replaceChildren();
    for (const obj of data.objectives) {
      const section = document.createElement("section");
      const heading = document.createElement("h3");
      heading.textContent = `#${obj.id} ${obj.title} · ${obj.status}`;
      section.append(heading);
      if (obj.delivery) renderDelivery(section, obj);
      const accepted = (obj.tasks || []).filter(task => task.status === "completed").length;
      text(section, "p", `${accepted}/${(obj.tasks || []).length} accepted task outputs · ${obj.execution === "codex" ? "live Codex" : "mock"} execution`);
      if (obj.objective_stats) renderObjectiveStats(section, obj.objective_stats);
      if (obj.agent_stats) {
        const stats = obj.agent_stats;
        text(section, "h4", "Agent activity");
        text(section, "p", `${stats.calls} recorded calls · ${Math.round(stats.elapsed_seconds)}s combined agent time`);
        const stages = document.createElement("ul");
        for (const [stage, value] of Object.entries(stats.stages || {})) {
          text(stages, "li", `${stage} · ${value.calls} calls · ${value.elapsed_seconds}s · ${value.active} active · ${value.failed} failed · ${value.incomplete} incomplete`);
        }
        section.append(stages);
      }
      if (obj.review_findings?.length) {
        text(section, "h4", "Review findings");
        const findings = document.createElement("ul");
        for (const finding of obj.review_findings) {
          text(findings, "li", `#${finding.id} · task #${finding.task_id} · ${finding.stage} · ${finding.status} · ${finding.finding}`);
        }
        section.append(findings);
      }
      const notes = (obj.messages || []).filter(message => message.author?.startsWith("agent:"));
      if (notes.length) {
        text(section, "h4", "Agent notes");
        const board = document.createElement("ul");
        for (const note of notes) text(board, "li", `${note.author} · task #${note.task_id} · ${note.body}`);
        section.append(board);
      }
      if (obj.status === "ready") text(section, "p", "All planned tasks passed review. Objective integration decision required.");
      const graph = document.createElement("ul");
      for (const task of obj.tasks || []) {
        const dependencies = task.dependencies.length ? ` · after ${task.dependencies.map(id => `#${id}`).join(", ")}` : "";
        text(graph, "li", `#${task.id} ${task.title} · ${task.role} · ${task.current_stage || task.status} · ${task.model || "unassigned model"} · attempt ${task.attempts}${dependencies}`);
      }
      if (obj.tasks?.length) section.append(graph);
      if (obj.events?.length) {
        text(section, "h4", "Objective activity");
        const timeline = document.createElement("ol");
        for (const event of obj.events) text(timeline, "li", `${event.kind} · ${event.detail} · ${new Date(event.created * 1000).toLocaleString()}`);
        section.append(timeline);
      }
      const lifecycle = document.createElement("p");
      lifecycle.textContent = `${obj.running_workers || 0} running workers. ${obj.stop_pending ? "Stop pending. " : ""}${obj.stop_semantics || ""}`;
      if (!obj.delivery) section.append(lifecycle);
      const details = document.createElement("details");
      const summary = document.createElement("summary");
      summary.textContent = "Contract, tasks, proposals and evidence";
      const pre = document.createElement("pre");
      pre.style.whiteSpace = "pre-wrap";
      pre.textContent = JSON.stringify(obj,null,2);
      details.append(summary,pre); section.append(details);
      list.append(section);
      if (obj.delivery) continue;
      const actions = {active:["pause","cancel"],paused:["resume","cancel"],ready:["accept","reject","cancel"],escalated:defaults.execution === "codex" ? ["retry","cancel"] : ["cancel"]}[obj.status] || [];
      for (const action of actions) {
        const b = document.createElement("button"); b.className="secondary"; b.textContent=action;
        b.onclick = async () => {
          const decision = ["accept","reject"].includes(action) ? prompt("Record your decision") : null;
          if (["accept","reject"].includes(action) && !decision) return;
          try { await api(`objectives/${obj.id}/action`,{action,decision}); error.textContent=""; await refresh(); } catch(e) { showError(e); }
        };
        section.append(b);
      }
      if (defaults.execution === "mock" && ["paused","escalated"].includes(obj.status) && !obj.running_workers) {
        const amend = document.createElement("button");
        amend.className="secondary"; amend.textContent="Amend mock contract";
        amend.onclick = async () => {
          const reason = prompt("Reason for this amendment");
          if (!reason) return;
          const raw = prompt("Edit contract JSON",JSON.stringify(obj.contract,null,2));
          if (!raw) return;
          const retry = prompt("Rejected proposal IDs to reconsider, as a JSON array", "[]");
          if (retry === null) return;
          try {
            await api(`objectives/${obj.id}/amend`,{expected_revision:obj.contract_versions.at(-1).revision,
              contract:JSON.parse(raw),reason,retry_proposals:JSON.parse(retry)});
            error.textContent=""; await refresh();
          } catch(e) { showError(e); }
        };
        section.append(amend);
      }
    }
  }
  button.onclick = async () => {
    document.getElementById("task-fields").hidden = true;
    document.getElementById("multi-objective-actions").hidden = true;
    document.getElementById("feature-progress-view").hidden = true;
    document.getElementById("task-dialog").classList.add("workspace-open");
    dialog.hidden = false;
    try { await refresh(); } catch(e) { showError(e); }
  };
  const back = dialog.querySelector("[data-close]");
  back.type = "button";
  back.textContent = "Back";
  back.onclick = () => {
    dialog.hidden = true;
    document.getElementById("task-dialog").classList.remove("workspace-open");
    document.getElementById("multi-objective-actions").hidden = false;
  };
  dialog.querySelector("[data-import-plan]").onsubmit = async e => {
    e.preventDefault();
    const form = e.currentTarget;
    const submit = e.submitter;
    if (submit) submit.disabled = true;
    try {
      const plan = JSON.parse(form.elements.plan.value);
      const imported = await api("objectives/import-plan", plan);
      error.textContent = "";
      form.reset();
      await refresh();
      text(error, "span", `Imported objective #${imported.id}; it remains paused until resumed.`);
    } catch (e) { showError(e); }
    finally { if (submit) submit.disabled = false; }
  };
  dialog.querySelector("[data-draft-collaboration]").onsubmit = e => {
    e.preventDefault();
    if (!defaults) return;
    const fields = new FormData(e.currentTarget);
    const followups = Number(fields.get("followups"));
    const depth = followups ? Number(fields.get("depth")) : 0;
    if (followups && !depth) { showError(Error("Choose a depth above zero for follow-ups.")); return; }
    const title = String(fields.get("title")).trim();
    const objective = String(fields.get("objective")).trim();
    const acceptance = String(fields.get("acceptance")).trim();
    const plan = {version:1,title,repository:defaults.repository,
      max_workers:Math.min(4, defaults.max_workers || 1),max_attempts:3,timeout_secs:3600,
      max_followups:followups,max_depth:depth,tasks:[
        {key:"implement",title:"Implement objective",role:fields.get("implementation_role"),objective,acceptance,depends_on:[]},
        {key:"integrate",title:"Verify integrated objective",role:fields.get("final_role"),
          objective:`Inspect the combined changes for this objective and verify the acceptance criteria. Resolve integration issues within scope.\n${objective}`,
          acceptance,depends_on:["implement"]}
      ]};
    const importer = dialog.querySelector("[data-live-plan]");
    importer.open = true;
    importer.querySelector("textarea").value = JSON.stringify(plan,null,2);
    error.textContent = "Plan prepared for review. The final role needs an unconditional configured verification gate.";
  };
  dialog.querySelector("[data-submit-delivery]").onsubmit = async e => {
    e.preventDefault();
    const fields = new FormData(e.currentTarget);
    const submit = e.submitter;
    if (submit) submit.disabled = true;
    try {
      await api("objectives/delivery", {title: fields.get("title"), objective: fields.get("objective")});
      error.textContent = "";
      dialog.querySelector("[data-delivery]").open = false;
      await refresh();
    } catch (e) { showError(e); }
    finally { if (submit) submit.disabled = false; }
  };
  form.onsubmit = async e => {
    e.preventDefault();
    if (!defaults) return;
    const f = new FormData(form), role = f.get("role");
    try {
      await api("objectives",{title:f.get("title"),objective:f.get("objective"),acceptance:f.get("acceptance"),role,scenario:f.get("scenario"),
        contract:{version:1,repository:defaults.repository,roles:[role],models:["luna","sol","astra"],provider:"mock",
          max_workers:Number(f.get("workers")),max_followups:Number(f.get("followups")),max_depth:Number(f.get("depth")),
          max_attempts:Number(f.get("attempts")),timeout_secs:Number(f.get("seconds")),independent_review:true}});
      error.textContent=""; await refresh();
    } catch(e) { showError(e); }
  };
  setInterval(() => {
    if (!dialog.hidden && !list.querySelector("textarea:focus")) refresh().catch(showError);
  },5000);
  // Live mode rejects this endpoint and keeps the control hidden.
  api("objectives").catch(() => { button.hidden=true; });
  button.hidden = true;
  api("objectives").then(() => { button.hidden=false; }).catch(() => {});
})();
