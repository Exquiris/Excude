// Exercise the offline preview with a DOM implementation.
const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const { JSDOM } = require("../ui/node_modules/jsdom");
const ui = path.join(__dirname, "../ui");
const read = name => fs.readFileSync(path.join(ui, name), "utf8");
const dom = new JSDOM(read("index.html"), { url: "http://localhost/?preview", runScripts: "outside-only" });
const { window } = dom;
const vm = require("node:vm");
const context = dom.getInternalVMContext();
const run = code => vm.runInContext(code, context);
window.structuredClone = structuredClone;
window.setInterval = () => 0;
(async () => {
  for (const file of ["vendor/marked.umd.js", "vendor/purify.min.js", "render.js", "app.js"]) {
    run(read(file));
  }
  await new Promise(resolve => setImmediate(resolve));
  assert.match(window.document.querySelector("#task-list").textContent, /Define application contracts/);
  assert.equal(await run('api("/api/mock/quota",{remaining:9}).then(()=>demoDecision().limit)'), 0);
  assert.equal(await run('api("/api/mock/quota",{remaining:30}).then(()=>demoDecision().limit)'), 2);
  const id = await run('api("/api/tasks",{title:"Smoke task",role:"qa",objective:"Check",acceptance:"Pass",priority:2,dependencies:[]}).then(x=>x.id)');
  assert.equal(id, 7);
  await run('api("/api/tasks/1/messages",{kind:"answer",body:"Use the existing API"})');
  const messages = await run('api("/api/tasks/1/messages")');
  assert.equal(messages[0].body, "Use the existing API");
  await run('loadBoard()');
  assert.match(window.document.querySelector("#message-thread").textContent, /Use the existing API/);
  await run('api("/api/tasks/1/action",{action:"approve"})');
  assert.equal(run("mock.tasks[0].status"), "completed");
  await run('api("/api/control",{paused:true})');
  assert.equal(run("mock.paused"), true);
  console.log("Offline UI logic smoke passed");
})().catch(error => { console.error(error); process.exitCode = 1; }).finally(() => window.close());
