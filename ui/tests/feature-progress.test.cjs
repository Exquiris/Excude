const {test} = require("node:test");
const assert = require("node:assert/strict");
const fs = require("node:fs");
const {JSDOM} = require("jsdom");

test("feature progress shows accepted work and recorded activity safely", async () => {
  const dom = new JSDOM('<dialog id="task-dialog"><div id="task-fields" hidden></div><div id="multi-objective-actions" hidden></div><div id="objective-workspace" hidden></div><section id="feature-progress-view" hidden></section><button id="open-feature-progress">View feature objectives</button></dialog>', {
    url:"http://localhost/", runScripts:"outside-only"
  });
  const {window} = dom;
  window.setInterval = () => 0;
  const task = {id:4,title:"Example",status:"review",role:"native",attempts:2,model:"model",acceptance:"All checks pass"};
  window.fetch = async path => ({ok:true,json:async()=>path === "/api/dashboard"
    ? {tasks:[task],feature_specs:{4:{}}}
    : {task,specification:{approved:true,brief:"<script>bad</script>"},
       completed_tasks:0,total_tasks:1,decision_required:true,
       activity:[{id:1,stage:"review",outcome:"passed",at:"2026-12-29T10:00:00Z"}],
       verifications:[],lessons:[],agent_stats:{calls:3,elapsed_seconds:42,stages:{builder:{calls:1,elapsed_seconds:20,active:0,failed:0,incomplete:0}}}}});
  window.eval(fs.readFileSync(require.resolve("../feature-progress.js"),"utf8"));
  window.document.getElementById("open-feature-progress").click();
  await new Promise(resolve=>setTimeout(resolve,0));
  const view=window.document.getElementById("feature-progress-view");
  assert.equal(view.closest("dialog").id,"task-dialog");
  assert.match(view.textContent,/0\/1 accepted tasks/);
  assert.match(view.textContent,/Operator decision required/);
  assert.match(view.textContent,/All checks pass/);
  assert.match(view.textContent,/review · passed/);
  assert.match(view.textContent,/3 recorded calls · 42s combined agent time/);
  assert.equal(view.querySelector("script"),null);
  dom.window.close();
});
