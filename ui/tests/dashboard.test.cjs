const test = require("node:test");
const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const { JSDOM } = require("jsdom");
const ui = path.join(__dirname, "..");
const read = name => fs.readFileSync(path.join(ui, name), "utf8");

test("review inspector displays documents and a structured patch", async () => {
  const dom = new JSDOM(read("index.html"), { url: "http://localhost:8787/", runScripts: "outside-only" });
  const { window } = dom;
  window.setInterval = () => 0;
  const task = { id: 2, title: "Simulation", role: "simulation", status: "review", attempts: 1,
    dependencies: [], objective: "Implement", acceptance: "Test", worktree: "/tmp/task", summary: "**Done** [assets](/Users/example/ASSETS.md)" };
  const responses = {
    "/api/dashboard": { project: "Game", profile: "Game", mode: "codex", roles: ["simulation"],
      paused: true, max_workers: 2, reserve_percent: 10, dispatch: { limit: 1, reason: "Normal" },
      quota: { source: "mock", windows: [] }, tasks: [task], events: [] },
    "/api/tasks/2/documents": { runs: [{ id: "current", documents: [
      { name: "handover.md", title: "Handover", markdown: "# Handover\n\n**Verified**" },
      { name: "research.md", title: "Research", markdown: "# Findings" },
    ] }] },
    "/api/tasks/2/diff": { status: " M src.rs", patch: "diff --git a/src.rs b/src.rs\n@@ -1 +1 @@\n-old\n+new", truncated: false },
  };
  window.HTMLDialogElement.prototype.showModal = function () { this.open = true; };
  window.HTMLDialogElement.prototype.close = function () { this.open = false; this.dispatchEvent(new window.Event("close")); };
  window.fetch = async url => ({ ok: true, json: async () => url.includes("/file?")
    ? { path: "scene/ASSETS.md", markdown: "# Asset notes\n\n[more](other.md)" }
    : responses[url] || [] });
  for (const file of ["vendor/marked.umd.js", "vendor/purify.min.js", "render.js", "app.js"]) {
    window.eval(read(file));
  }
  await new Promise(resolve => setImmediate(resolve));
  assert.equal(window.document.querySelector("#document-content h1").textContent, "Handover");
  assert.equal(window.document.querySelector("#document-content strong").textContent, "Verified");
  assert.equal(window.document.querySelector("#diff-patch .added code").textContent, "+new");
  const actions = window.document.querySelector("#review-actions");
  assert.equal(actions.hidden, false);
  assert.deepEqual([...actions.querySelectorAll("button")].map(b => b.dataset.action), ["approve", "retry", "cancel"]);
  const select = window.document.querySelector("#document-select");
  select.value = "current:research.md";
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
