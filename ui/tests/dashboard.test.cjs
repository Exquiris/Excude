const test = require("node:test");
const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const { JSDOM } = require("jsdom");
const ui = path.join(__dirname, "..");
const read = name => fs.readFileSync(path.join(ui, name), "utf8");

test("lab panel displays synthetic lifecycle status without dispatch controls", async () => {
  const dom = new JSDOM(read("index.html"), {url:"http://localhost/?preview",runScripts:"outside-only"});
  const {window}=dom;
  window.setInterval=()=>0;window.structuredClone=structuredClone;
  const vm=require("node:vm"), context=dom.getInternalVMContext(), run=code=>vm.runInContext(code,context);
  for(const file of ["vendor/marked.umd.js","vendor/purify.min.js","render.js","app.js"])run(read(file));
  await new Promise(resolve=>setImmediate(resolve));
  const panel=window.document.querySelector("#lab-status");
  assert.equal(panel.dataset.dispatchEnabled,"false");
  for(const label of ["Manifest","Approval","Evidence","Cleanup"])assert.match(panel.textContent,new RegExp(label));
  assert.match(panel.textContent,/not granted/);
  assert.match(panel.textContent,/partial/);
  assert.match(window.document.querySelector("#lab-caption").textContent,/preview snapshot/);
  assert.equal(window.document.querySelector(".lab-panel button"),null);
  assert.match(window.document.querySelector(".lab-note").textContent,/cannot grant approval, start a VM, or perform cleanup/);
  dom.window.close();
});

test("quota wait displays reset time and preserves manual pause", async () => {
  const dom = new JSDOM(read("index.html"), {url:"http://localhost/?preview",runScripts:"outside-only"});
  const {window}=dom;
  window.setInterval=()=>0;window.structuredClone=structuredClone;
  const vm=require("node:vm"), context=dom.getInternalVMContext(), run=code=>vm.runInContext(code,context);
  for(const file of ["vendor/marked.umd.js","vendor/purify.min.js","render.js","app.js"])run(read(file));
  await new Promise(resolve=>setImmediate(resolve));
  await run('api("/api/mock/quota",{remaining:9}).then(()=>api("/api/control",{paused:true})).then(()=>refresh())');
  assert.match(window.document.querySelector("#dispatch-label").textContent,/Dispatch paused/);
  assert.match(window.document.querySelector("#policy").textContent,/Waiting for quota.*Expected reset/);
  await run('api("/api/control",{paused:false}).then(()=>refresh())');
  assert.match(window.document.querySelector("#dispatch-label").textContent,/Waiting for quota/);
  dom.window.close();
});

test("dispatch budget can be edited and restored in preview", async () => {
  const dom = new JSDOM(read("index.html"), {url:"http://localhost/?preview",runScripts:"outside-only"});
  const {window}=dom;
  window.setInterval=()=>0;window.structuredClone=structuredClone;
  const vm=require("node:vm"), context=dom.getInternalVMContext(), run=code=>vm.runInContext(code,context);
  for(const file of ["vendor/marked.umd.js","vendor/purify.min.js","render.js","app.js"])run(read(file));
  const tick=()=>new Promise(resolve=>setImmediate(resolve));
  await tick();
  window.document.querySelector("#budget-tab").click();
  assert.equal(window.document.querySelector("#budget-panel").hidden,false);
  const form=window.document.querySelector("#budget-form"), field=form.elements.namedItem("conservation_percent");
  assert.equal(field.value,"40");
  field.value="30";field.dispatchEvent(new window.Event("input",{bubbles:true}));
  run("render()");
  assert.equal(field.value,"30");
  form.dispatchEvent(new window.Event("submit",{bubbles:true,cancelable:true}));
  await tick();
  assert.equal(run("mock.budget_settings.conservation_percent"),30);
  assert.equal(run("mock.budget_overridden"),true);
  window.document.querySelector("#reset-budget").click();
  await tick();
  assert.equal(field.value,"40");
  assert.equal(run("mock.budget_overridden"),false);
  dom.window.close();
});

test("human decision blockers offer a decision form and queue continuation", async () => {
  const dom = new JSDOM(read("index.html"), {url:"http://localhost/?preview",runScripts:"outside-only"});
  const {window}=dom;
  window.setInterval=()=>0;window.structuredClone=structuredClone;
  const vm=require("node:vm"), context=dom.getInternalVMContext(), run=code=>vm.runInContext(code,context);
  for(const file of ["vendor/marked.umd.js","vendor/purify.min.js","render.js","app.js"])run(read(file));
  const tick=()=>new Promise(resolve=>setImmediate(resolve));
  await tick();
  run('mock.tasks[0].status="blocked";mock.tasks[0].summary="Implementation brief needs a human decision. NEEDS_HUMAN";data=structuredClone(mock);selected=1;render()');
  assert.equal(window.document.querySelector("#decision-panel").hidden,false);
  assert.equal(window.document.querySelector('[data-action="retry"]'),null);
  window.document.querySelector("#task-details [data-action=decision]").click();
  assert.equal(window.document.activeElement.id,"decision-input");
  window.document.querySelector("#decision-input").value="Approve the proposed versioning policy.";
  window.document.querySelector("#decision-form").dispatchEvent(new window.Event("submit",{bubbles:true,cancelable:true}));
  await tick();
  assert.equal(run('mock.tasks[0].status'),"queued");
  assert.equal(run('mock.messages.at(-1).kind'),"decision");
  assert.equal(window.document.querySelector("#decision-panel").hidden,true);
  dom.window.close();
});

test("workflow shows dependencies, recorded stages and opens the inspector", async () => {
  const dom = new JSDOM(read("index.html"), { url:"http://localhost/?preview", runScripts:"outside-only" });
  const {window} = dom;
  window.setInterval = () => 0;
  window.structuredClone = structuredClone;
  window.HTMLElement.prototype.scrollIntoView = () => {};
  const vm = require("node:vm"), context = dom.getInternalVMContext();
  const run = code => vm.runInContext(code, context);
  for (const file of ["vendor/marked.umd.js","vendor/purify.min.js","render.js","app.js","workflow.js"]) run(read(file));
  const tick = () => new Promise(resolve => setImmediate(resolve));
  await tick();
  window.document.querySelector("#open-workflow").click();
  await tick();
  assert.equal(window.document.querySelector("#workflow-view").hidden, false);
  assert.equal(window.document.querySelectorAll(".workflow-node").length, 6);
  assert.match(window.document.querySelector(".workflow-node.state-waiting").textContent, /Waiting on/);
  window.document.querySelector('[data-task="4"]').click();
  await tick();
  assert.match(window.document.querySelector("#workflow-stages").textContent, /Builder/);
  assert.match(window.document.querySelector("#workflow-stages .state-running").textContent, /running/);
  run('event(4,"Command cargo test started")');
  window.document.querySelector('[data-task="1"]').click();
  window.document.querySelector('[data-task="4"]').click();
  await tick();
  assert.match(window.document.querySelector("#workflow-activity").textContent, /Command cargo test started/);
  const scope=window.document.querySelector("#workflow-activity-scope");
  scope.value="all";scope.dispatchEvent(new window.Event("change"));
  assert.ok(window.document.querySelector("#workflow-activity button"));
  scope.value="selected";scope.dispatchEvent(new window.Event("change"));
  await tick();
  run('event(4,"Workflow stage builder completed");event(4,"Workflow attempt 2 started");event(4,"Workflow stage reviewer started")');
  window.document.querySelector('[data-task="1"]').click();
  window.document.querySelector('[data-task="4"]').click();
  await tick();
  const round=window.document.querySelector("#workflow-round");
  assert.equal(round.options.length,2);
  round.value=round.options[1].value;
  round.dispatchEvent(new window.Event("change"));
  assert.match(window.document.querySelector("#workflow-stages").textContent,/Builder/);
  assert.doesNotMatch(window.document.querySelector("#workflow-stages").textContent,/Independent review/);
  window.document.querySelector("#workflow-inspect").click();
  assert.equal(window.document.querySelector("#dashboard-view").hidden, false);
  assert.match(window.document.querySelector("#detail-caption").textContent, /#4/);
  dom.window.close();
});

test("lessons can be added, searched, edited and rated in preview", async () => {
  const dom = new JSDOM(read("index.html"), { url: "http://localhost/?preview", runScripts: "outside-only" });
  const { window } = dom;
  window.setInterval = () => 0;
  window.structuredClone = structuredClone;
  window.HTMLElement.prototype.scrollIntoView = () => {};
  window.HTMLDialogElement.prototype.showModal = function () { this.open = true; };
  window.HTMLDialogElement.prototype.close = function () { this.open = false; };
  for (const file of ["vendor/marked.umd.js", "vendor/purify.min.js", "render.js", "app.js"]) window.eval(read(file));
  const tick = () => new Promise(resolve => setImmediate(resolve));
  window.document.querySelector("#open-lessons").click();
  await tick();
  window.document.querySelector("#new-lesson").click();
  const form = window.document.querySelector("#lesson-form");
  for (const [key, value] of Object.entries({title:"Browser evidence",role:"qa",expected:"Pass",actual:"Crash",cause:"Unknown",next_time:"Check host",evidence:"Task report"}))
    form.elements.namedItem(key).value = value;
  form.dispatchEvent(new window.Event("submit", { bubbles:true, cancelable:true }));
  await tick();
  assert.match(window.document.querySelector("#lesson-list").textContent, /Browser evidence/);
  window.document.querySelector(".lesson-actions button").click();
  form.elements.namedItem("status").value = "retired";
  form.dispatchEvent(new window.Event("submit", { bubbles:true, cancelable:true }));
  await tick();
  window.document.querySelector("#lesson-filter").value = "retired";
  window.document.querySelector("#lesson-filter").dispatchEvent(new window.Event("change"));
  [...window.document.querySelectorAll(".lesson-actions button")].find(b=>b.textContent==="Helpful").click();
  await tick();
  assert.match(window.document.querySelector("#lesson-list").textContent, /1 helpful/);
  dom.window.close();
});

test("review inspector displays documents and a structured patch", async () => {
  const dom = new JSDOM(read("index.html"), { url: "http://localhost:8787/", runScripts: "outside-only" });
  const { window } = dom;
  window.setInterval = () => 0;
  const task = { id: 2, title: "Simulation", role: "simulation", status: "review", priority: 1, attempts: 1,
    dependencies: [], objective: "Implement", acceptance: "Test", worktree: "/tmp/task", summary: "**Done** [assets](/Users/example/ASSETS.md)" };
  const responses = {
    "/api/lab/dashboard": { source:"synthetic", read_only:true, dispatch_enabled:false,
      manifest:{status:"checked",id:"demo-manifest-001",summary:"Synthetic manifest verified"},
      approval:{status:"not granted",summary:"No approval"}, evidence:{status:"synthetic",summary:"No process started"},
      cleanup:{status:"report only",summary:"No cleanup action"} },
    "/api/dashboard": { project: "Game", profile: "Game", mode: "codex", roles: ["simulation"],
      paused: true, max_workers: 2, reserve_percent: 10, dispatch: { limit: 1, reason: "Normal" },
      quota: { source: "mock", windows: [] }, tasks: [task, { ...task, id: 1, title: "Earlier", status: "queued", priority: 3 }], events: [
        { id: 8, task_id: 2, created_at: "2026-12-25T10:00:00Z", message: "Command ended", detail: "git status --short" }
      ] },
    "/api/tasks/2/documents": { runs: [{ id: "1798222312700658000", round: 2, documents: [
      { name: "handover.md", title: "Handover", markdown: "# Handover\n\n**Verified**" },
      { name: "research.md", title: "Research", markdown: "# Findings" },
    ] }, { id: "1798222003756997000", round: 1, documents: [
      { name: "handover.md", title: "Handover", markdown: "# Earlier handover" },
    ] }] },
    "/api/tasks/2/messages": [
      { id: 1, author: "builder", kind: "handoff", created_at: "2026-12-25T10:00:00Z", body: "## Implemented\n\n**Save indicator** updated. <script>alert(1)</script>" },
      { id: 2, author: "reviewer", kind: "handoff", created_at: "2026-12-25T10:01:00Z", body: '{"verdict":"blocked","findings":["Browser test unavailable"]}' },
    ],
    "/api/tasks/2/diff": { status: " M src.rs", patch: "diff --git a/src.rs b/src.rs\n@@ -1 +1 @@\n-old\n+new", truncated: false },
  };
  window.HTMLDialogElement.prototype.showModal = function () { this.open = true; };
  window.HTMLDialogElement.prototype.close = function () { this.open = false; this.dispatchEvent(new window.Event("close")); };
  window.fetch = async url => ({ ok: true, json: async () => url.includes("/file?")
    ? { path: "scene/ASSETS.md", kind: "markdown", content: "# Asset notes\n\n[more](other.md)" }
    : responses[url] || [] });
  for (const file of ["vendor/marked.umd.js", "vendor/purify.min.js", "render.js", "app.js"]) {
    window.eval(read(file));
  }
  await new Promise(resolve => setImmediate(resolve));
  const rowIds = () => [...window.document.querySelectorAll("#task-list tr")].map(row => row.dataset.id);
  assert.deepEqual(rowIds(), ["1", "2"]);
  window.document.querySelector('[data-sort="status"]').click();
  assert.deepEqual(rowIds(), ["2", "1"]);
  window.document.querySelector('[data-sort="priority"]').click();
  assert.deepEqual(rowIds(), ["1", "2"]);
  window.document.querySelector('[data-sort="priority"]').click();
  assert.deepEqual(rowIds(), ["2", "1"]);
  assert.equal(window.document.querySelector('[data-sort="priority"]').closest("th").getAttribute("aria-sort"), "ascending");
  assert.equal(window.document.querySelector("#document-content h1").textContent, "Handover");
  assert.equal(window.document.querySelector("#document-content strong").textContent, "Verified");
  assert.equal(window.document.querySelector("#diff-patch .added code").textContent, "+new");
  window.document.querySelector("#show-global").click();
  await new Promise(resolve => setImmediate(resolve));
  window.document.querySelector("[data-event-command]").click();
  assert.equal(window.document.querySelector("#command-content").textContent, "git status --short");
  window.document.querySelector("#close-command").click();
  window.document.querySelector("#messages-tab").click();
  assert.equal(window.document.querySelector("#message-board").hidden, false);
  assert.equal(window.document.querySelector("#events").hidden, true);
  await new Promise(resolve => setImmediate(resolve));
  const cards = window.document.querySelectorAll(".board-message");
  assert.equal(cards.length, 2);
  assert.equal(cards[0].querySelector(".message-verdict").textContent, "blocked");
  assert.equal(cards[0].querySelector(".board-body li").textContent, "Browser test unavailable");
  assert.equal(cards[1].querySelector(".board-body strong").textContent, "Save indicator");
  assert.equal(cards[1].querySelector("script"), null);
  assert.equal(window.document.querySelector("#message-composer").open, false);
  window.document.querySelector("#activity-tab").click();
  const actions = window.document.querySelector("#review-actions");
  assert.equal(actions.hidden, false);
  assert.deepEqual([...actions.querySelectorAll("button")].map(b => b.dataset.action), ["approve", "integrate_verified", "retry", "cancel"]);
  const select = window.document.querySelector("#document-select");
  const round = window.document.querySelector("#document-round");
  assert.deepEqual([...round.options].map(o => o.textContent), ["Round 2 · Latest", "Round 1"]);
  round.value = "1798222003756997000";
  round.dispatchEvent(new window.Event("change"));
  assert.equal(window.document.querySelector("#document-content h1").textContent, "Earlier handover");
  round.value = "1798222312700658000";
  round.dispatchEvent(new window.Event("change"));
  select.value = "1798222312700658000:research.md";
  select.dispatchEvent(new window.Event("change"));
  assert.equal(window.document.querySelector("#document-content h1").textContent, "Findings");
  const link = window.document.querySelector("#worker-summary a");
  link.dispatchEvent(new window.MouseEvent("click", { bubbles: true, cancelable: true, button: 0 }));
  await new Promise(resolve => setImmediate(resolve));
  assert.equal(window.document.querySelector("#document-dialog").open, true);
  assert.equal(window.document.querySelector("#linked-document h1").textContent, "Asset notes");
  window.document.querySelector("#close-document").click();
  assert.equal(window.document.querySelector("#document-dialog").open, false);
  task.status = "queued";
  task.dependencies = [99];
  window.document.querySelector('tr[data-id="2"]').click();
  let dispatch = window.document.querySelector("#task-details [data-action=dispatch]");
  assert.equal(dispatch.disabled, true);
  assert.match(dispatch.title, /Waiting for tasks/);
  task.dependencies = [];
  window.document.querySelector('tr[data-id="2"]').click();
  dispatch = window.document.querySelector("#task-details [data-action=dispatch]");
  assert.equal(dispatch.disabled, false);
  dom.window.close();
});

test("approval checkpoint offers a decision instead of dispatch", async () => {
  const dom = new JSDOM(fs.readFileSync(path.join(__dirname, "../index.html"), "utf8"),
    {url:"http://localhost/?preview",runScripts:"outside-only"});
  const {window}=dom;
  window.setInterval=()=>0;
  window.structuredClone=structuredClone;
  const vm=require("node:vm"), context=dom.getInternalVMContext();
  const run=code=>vm.runInContext(code,context);
  for(const file of ["vendor/marked.umd.js","vendor/purify.min.js","render.js","app.js"])
    run(fs.readFileSync(path.join(__dirname,"..",file),"utf8"));
  await new Promise(resolve=>setImmediate(resolve));
  run('data.approval_roles=["owner"];data.tasks[0].role="owner";data.tasks[0].status="queued";selected=1;render()');
  assert.ok(window.document.querySelector('#task-details [data-action="checkpoint"]'));
  assert.equal(window.document.querySelector('#task-details [data-action="dispatch"]'),null);
  dom.window.close();
});

test("live review distinguishes staged verification from integration", async () => {
  const dom = new JSDOM(read("index.html"), { url: "http://localhost:8791/", runScripts: "outside-only" });
  const { window } = dom;
  window.setInterval = () => 0;
  window.confirm = () => true;
  const task = { id: 2, title: "Source review", role: "architect", status: "review", priority: 2,
    attempts: 1, dependencies: [], objective: "Review pinned source", acceptance: "Cited memo",
    worktree: "/tmp/task-2", summary: "Memo ready" };
  const actions = [];
  const respond = value => ({ ok: true, json: async () => value });
  window.fetch = async (url, options = {}) => {
    if (url === "/api/lab/dashboard") return respond({ source:"synthetic", read_only:true, dispatch_enabled:false,
      manifest:{status:"checked",id:"demo-manifest-001",summary:"Synthetic manifest verified"},
      approval:{status:"not granted",summary:"No approval"}, evidence:{status:"synthetic",summary:"No process started"},
      cleanup:{status:"report only",summary:"No cleanup action"} });
    if (url === "/api/dashboard") return respond({ project: "Research", profile: "Native", mode: "codex",
      roles: ["architect"], paused: true, max_workers: 1, reserve_percent: 10,
      dispatch: { limit: 1, reason: "Paused" }, quota: { source: "mock", windows: [] },
      tasks: [task], events: [] });
    if (url === "/api/tasks/2/verifications") return respond({ current_fingerprint: "worktree-source",
      runs: [{ status: "staged_verified", fingerprint: "staged-tree-and-policy", created_at: "2026-12-27T17:20:00Z",
        report: "Staged gates passed: pinned-public-docs-memo" }] });
    if (url === "/api/tasks/2/action") {
      const action = JSON.parse(options.body).action;
      actions.push(action);
      if (action === "integrate_verified") task.status = "completed";
      return respond(action === "approve" ? { ok: true, integration_ready: true } : { ok: true });
    }
    if (url === "/api/tasks/2/documents") return respond({ runs: [] });
    if (url === "/api/tasks/2/diff") return respond({ status: " M research-memo.md", patch: "", truncated: false });
    return respond([]);
  };
  for (const file of ["vendor/marked.umd.js", "vendor/purify.min.js", "render.js", "app.js"])
    window.eval(read(file));
  const tick = () => new Promise(resolve => setImmediate(resolve));
  await tick(); await tick();
  assert.match(window.document.querySelector("#verification-results").textContent, /Staged integration/);
  assert.doesNotMatch(window.document.querySelector("#verification-results").textContent, /Older source/);
  window.document.querySelector('#review-actions [data-action="approve"]').click();
  await tick(); await tick();
  assert.deepEqual(actions, ["approve"]);
  assert.match(window.document.querySelector("#toast").textContent, /Staged verification passed/);
  assert.equal(task.status, "review");
  window.document.querySelector('#review-actions [data-action="integrate_verified"]').click();
  await tick(); await tick();
  assert.deepEqual(actions, ["approve", "integrate_verified"]);
  assert.equal(task.status, "completed");
  assert.match(window.document.querySelector("#toast").textContent, /integrated and completed/);
  dom.window.close();
});

test("merge conflicts offer agent resolution without blocking task inspection", async () => {
  const dom = new JSDOM(read("index.html"), {url:"http://localhost/?preview",runScripts:"outside-only"});
  const {window}=dom;
  window.setInterval=()=>0;window.structuredClone=structuredClone;
  const vm=require("node:vm"), context=dom.getInternalVMContext(), run=code=>vm.runInContext(code,context);
  for(const file of ["vendor/marked.umd.js","vendor/purify.min.js","render.js","app.js"])run(read(file));
  await new Promise(resolve=>setImmediate(resolve));
  run('data.mode="codex";data.tasks[0].status="review";selected=data.tasks[0].id;stagedState={taskId:selected,status:"staged_conflict"};renderDetail()');
  const details=window.document.querySelector("#task-details");
  assert.match(details.textContent,/Main is unchanged/);
  assert.match(details.querySelector('[data-action="retry"]').textContent,/Ask agent to resolve conflicts/);
  assert.equal(details.querySelector('[data-action="retry"]').disabled,false);
  assert.ok(details.querySelector('[data-action="approve"]'));
  dom.window.close();
});

test("local source references open numbered lines and expandable file changes", async () => {
  const dom = new JSDOM(read("index.html"), {url:"http://127.0.0.1:8797/?preview",runScripts:"outside-only"});
  const {window}=dom;
  window.setInterval=()=>0;window.structuredClone=structuredClone;
  const vm=require("node:vm"), context=dom.getInternalVMContext(), run=code=>vm.runInContext(code,context);
  for(const file of ["vendor/marked.umd.js","vendor/purify.min.js","render.js","app.js"])run(read(file));
  await new Promise(resolve=>setImmediate(resolve));
  const parsed=run('localFileReference("http://127.0.0.1:8797/Users/me/task-12/src/scoped.rs:148")');
  assert.equal(parsed.path,"/Users/me/task-12/src/scoped.rs");
  assert.equal(parsed.line,148);
  assert.equal(run('localFileReference("https://example.com/file.rs")'),null);
  assert.equal(run('localFileReference("docs/a.md#L2-L3").end'),3);
  run('linkedHistory=[];renderLinkedDocument({path:"src/a.rs",kind:"source",content:"one\\ntwo\\nthree",line:2,end:2,diff_available:true,patch:"diff --git a/src/a.rs b/src/a.rs\\n@@ -1 +1 @@\\n-old\\n+two"})');
  assert.equal(window.document.querySelector(".source-line.focused span").textContent,"2");
  assert.equal(window.document.querySelector("#linked-diff-details").open,true);
  assert.equal(window.document.querySelector("#linked-diff .added code").textContent,"+two");
  run('renderLinkedDocument({path:"docs/a.md",kind:"markdown",content:"# Title\\ntext",line:2,end:2,diff_available:false})');
  assert.equal(window.document.querySelector("#linked-document h1").textContent,"Title");
  assert.equal(window.document.querySelector(".markdown-line-marker").textContent,"Source line 2");
  window.document.querySelector("#document-source").click();
  assert.equal(window.document.querySelector(".source-line.focused span").textContent,"2");
  window.document.querySelector("#document-rendered").click();
  assert.equal(window.document.querySelector("#linked-document h1").textContent,"Title");
  dom.window.close();
});

test("dashboard dialogs dismiss only on a backdrop click", async () => {
  const dom = new JSDOM(read("index.html"), {url:"http://localhost/?preview",runScripts:"outside-only"});
  const {window}=dom;
  window.setInterval=()=>0;window.structuredClone=structuredClone;
  window.HTMLDialogElement.prototype.close=function(){this.open=false;this.dispatchEvent(new window.Event("close"));};
  for(const file of ["vendor/marked.umd.js","vendor/purify.min.js","render.js","app.js"])window.eval(read(file));
  await new Promise(resolve=>setImmediate(resolve));
  for(const dialog of window.document.querySelectorAll("dialog")){
    dialog.getBoundingClientRect=()=>({left:100,right:400,top:100,bottom:400});
    dialog.open=true;
    const send=(type,x,y,target=dialog)=>target.dispatchEvent(new window.MouseEvent(type,{bubbles:true,button:0,clientX:x,clientY:y}));
    send("pointerdown",150,150);send("click",150,150);
    assert.equal(dialog.open,true,"inside padding stays open");
    send("pointerdown",150,150);send("click",50,50);
    assert.equal(dialog.open,true,"dragging outside stays open");
    send("pointerdown",50,50);send("click",50,50);
    assert.equal(dialog.open,false,"backdrop closes");
  }
  dom.window.close();
});

test("New task offers live objective intake and shows pending specs in the review queue", async () => {
  const dom = new JSDOM(read("index.html"), {url:"http://localhost/?preview",runScripts:"outside-only"});
  const {window}=dom;
  window.setInterval=()=>0;
  window.structuredClone=structuredClone;
  window.HTMLDialogElement.prototype.showModal=function(){this.open=true;};
  window.HTMLDialogElement.prototype.close=function(){this.open=false;};
  const vm=require("node:vm");
  const run=code=>vm.runInContext(code,dom.getInternalVMContext());
  try {
    for (const file of ["vendor/marked.umd.js","vendor/purify.min.js","render.js","app.js"]) run(read(file));
    await new Promise(resolve=>setImmediate(resolve));
    const $=id=>window.document.getElementById(id);
    assert.equal(window.document.querySelector(".header-status #open-objectives"),null);
    assert.equal(window.document.querySelector(".header-status #open-feature-progress"),null);
    assert.ok(window.document.querySelector(".factory-overview-link"));
    $("new-task").click();
    assert.equal($("objective-kind").disabled,true);
    $("cancel-dialog").click();
    run(`data=structuredClone(mock);data.mode="codex";data.feature_roles=["native"];
      data.tasks[0].status="blocked";data.tasks[0].summary="Specification ready for approval";
      data.feature_specs={1:{revision:2,approved:false,brief:"# Proposed change"}};
      selected=1;filter="review";render();`);
    assert.match(window.document.querySelector("#task-list tr[data-id='1']").textContent,/Spec review/);
    assert.match(window.document.querySelector("#feature-spec").textContent,/Proposed change/);
    assert.ok(window.document.querySelector("#task-details [data-action=approve_spec]"));
    assert.equal(window.document.querySelector("#task-details [data-action=approve]"),null);
    $("new-task").click();
    const form=$("task-form");
    assert.equal(form.elements.kind.value,"task");
    assert.equal($("acceptance").required,true);
    assert.equal($("dependencies").disabled,false);
    $("multi-objective-kind").click();
    assert.equal($("task-fields").hidden,true);
    assert.equal($("multi-objective-actions").hidden,false);
    $("cancel-objectives").click();
    assert.equal($("task-fields").hidden,false);
    assert.equal($("multi-objective-actions").hidden,true);
    $("title").value="Import schedules";
    $("objective").value="Support schedule import from CSV files.";
    $("dependencies").value="1, 3";
    assert.equal($("objective-kind").disabled,false);
    $("objective-kind").click();
    assert.equal($("task-dialog-title").textContent,"Feature objective");
    assert.equal($("role").value,"native");
    assert.equal($("acceptance").required,false);
    assert.equal($("task-dependencies").hidden,true);
    assert.equal($("queue-task").textContent,"Draft specification");
    assert.equal($("title").value,"Import schedules");
    assert.equal($("objective").value,"Support schedule import from CSV files.");
    assert.equal(new window.FormData(form).has("dependencies"),false);

    run(`const submissions=[];const previewApi=api;api=(path,body,method)=>{
      if(body && ["/api/tasks","/api/features"].includes(path)){
        submissions.push({path,body});return Promise.resolve({id:1});
      }
      return previewApi(path,body,method);
    };`);
    await form.onsubmit({target:form,preventDefault(){}});
    $("new-task").click();
    assert.equal(form.elements.kind.value,"task");
    $("title").value="Implement CSV validation";
    $("objective").value="Reject rows with missing dates.";
    $("acceptance").value="The validation test passes.";
    $("dependencies").value="1, 3";
    await form.onsubmit({target:form,preventDefault(){}});
    assert.deepEqual(JSON.parse(run("JSON.stringify(submissions.map(({path,body})=>[path,body.dependencies]))")),[
      ["/api/features",[]],["/api/tasks",[1,3]],
    ]);
  } finally {
    dom.window.close();
  }
});
