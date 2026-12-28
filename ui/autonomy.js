"use strict";
(() => {
  if (location.protocol === "file:" || new URLSearchParams(location.search).has("preview")) return;
  const button = document.getElementById("open-objectives");
  if (!button) return;
  const dialog = document.createElement("dialog");
  dialog.innerHTML = `<div class="dialog-heading"><div><h2>Objectives</h2><p>Mock execution only. Local operator identity is unverified.</p></div><button class="secondary" data-close>Close</button></div>
    <div data-list></div><details><summary>Authorize a mock objective</summary>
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
  document.body.append(dialog);
  const list = dialog.querySelector("[data-list]");
  const error = dialog.querySelector("[data-error]");
  const form = dialog.querySelector("form");
  let defaults;
  async function api(path, body) {
    const res = await fetch("/api/" + path, body ? {method:"POST",headers:{"Content-Type":"application/json"},body:JSON.stringify(body)} : {});
    const data = await res.json();
    if (!res.ok) throw Error(data.error || "Request failed");
    return data;
  }
  function showError(e) { error.textContent = e.message; }
  async function refresh() {
    const data = await api("objectives");
    defaults = data.defaults;
    const select = form.elements.role;
    if (!select.options.length) for (const role of defaults.roles) select.add(new Option(role,role));
    list.replaceChildren();
    for (const obj of data.objectives) {
      const section = document.createElement("section");
      const heading = document.createElement("h3");
      heading.textContent = `#${obj.id} ${obj.title} · ${obj.status}`;
      section.append(heading);
      const lifecycle = document.createElement("p");
      lifecycle.textContent = `${obj.running_workers || 0} running workers. ${obj.stop_pending ? "Stop pending. " : ""}${obj.stop_semantics || ""}`;
      section.append(lifecycle);
      const details = document.createElement("details");
      const summary = document.createElement("summary");
      summary.textContent = "Contract, tasks, proposals and evidence";
      const pre = document.createElement("pre");
      pre.style.whiteSpace = "pre-wrap";
      pre.textContent = JSON.stringify(obj,null,2);
      details.append(summary,pre); section.append(details);
      const actions = {active:["pause","cancel"],paused:["resume","cancel"],ready:["accept","reject","cancel"],escalated:["cancel"]}[obj.status] || [];
      for (const action of actions) {
        const b = document.createElement("button"); b.className="secondary"; b.textContent=action;
        b.onclick = async () => {
          const decision = ["accept","reject"].includes(action) ? prompt("Record your decision") : null;
          if (["accept","reject"].includes(action) && !decision) return;
          try { await api(`objectives/${obj.id}/action`,{action,decision}); error.textContent=""; await refresh(); } catch(e) { showError(e); }
        };
        section.append(b);
      }
      if (["paused","escalated"].includes(obj.status) && !obj.running_workers) {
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
      list.append(section);
    }
  }
  button.hidden = false;
  button.onclick = async () => { dialog.showModal(); try { await refresh(); } catch(e) { showError(e); } };
  dialog.querySelector("[data-close]").onclick = () => dialog.close();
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
  setInterval(() => { if (dialog.open) refresh().catch(showError); },5000);
  // Live mode rejects this endpoint and keeps the control hidden.
  api("objectives").catch(() => { button.hidden=true; });
  button.hidden = true;
  api("objectives").then(() => { button.hidden=false; }).catch(() => {});
})();
