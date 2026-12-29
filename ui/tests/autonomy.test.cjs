const test = require("node:test");
const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const {JSDOM} = require("jsdom");
const read = name => fs.readFileSync(path.join(__dirname,"..",name),"utf8");
const tick = () => new Promise(resolve => setImmediate(resolve));

test("mock objective view renders untrusted text and submits bounded contract", async () => {
  const dom = new JSDOM(read("index.html"), {url:"http://localhost/",runScripts:"outside-only"});
  const w = dom.window;
  w.setInterval = () => 0;
  w.HTMLDialogElement.prototype.showModal = function(){this.open=true;};
  const requests = [];
  w.fetch = async (url, options) => {
    requests.push([url, options]);
    return {ok:true,json:async()=>({defaults:{repository:"synthetic",roles:["native"]},
      objectives:[{id:1,title:"<img src=x>",status:"ready"}]})};
  };
  w.eval(read("autonomy.js"));
  await tick();
  w.document.querySelector("#open-objectives").click();
  await tick();
  const workspace=w.document.querySelector("#objective-workspace");
  assert.equal(workspace.hidden,false);
  assert.equal(workspace.closest("dialog").id,"task-dialog");
  assert.equal(workspace.querySelector("[data-list] h3").textContent,"#1 <img src=x> · ready");
  assert.equal(workspace.querySelector("img"),null);
  const form = workspace.querySelector("[data-start]");
  form.elements.title.value="Test";
  form.elements.objective.value="Implement";
  form.elements.acceptance.value="Verify";
  form.dispatchEvent(new w.Event("submit",{bubbles:true,cancelable:true}));
  await tick();
  const payload = JSON.parse(requests.find(([url,opt])=>url==="/api/objectives" && opt.method==="POST")[1].body);
  assert.equal(payload.contract.provider,"mock");
  assert.equal(payload.contract.repository,"synthetic");
  assert.equal(payload.contract.independent_review,true);
  dom.window.close();
});

test("live objective view imports a bounded plan and keeps mock scenarios hidden", async () => {
  const dom = new JSDOM(read("index.html"), {url:"http://localhost/",runScripts:"outside-only"});
  const w = dom.window;
  w.setInterval = () => 0;
  w.HTMLDialogElement.prototype.showModal = function(){this.open=true;};
  const requests = [];
  w.fetch = async (url, options = {}) => {
    if (options.method === "POST") requests.push([url, JSON.parse(options.body)]);
    return {ok:true,json:async()=> options.method === "POST" ? {id:9} : {
      execution:"codex", defaults:{execution:"codex",repository:"/tmp/repo",roles:["native"]},
      objectives:[{id:9,title:"Plan",status:"paused",execution:"codex",tasks:[]}]
    }};
  };
  w.eval(read("autonomy.js"));
  await tick();
  w.document.querySelector("#open-objectives").click();
  await tick();
  assert.equal(w.document.querySelector("[data-live-plan]").hidden,false);
  assert.equal(w.document.querySelector("[data-mock]").hidden,true);
  const plan = {version:1,title:"Plan",repository:"/tmp/repo",max_workers:2,max_attempts:2,timeout_secs:600,tasks:[]};
  const workspace=w.document.querySelector("#objective-workspace");
  assert.equal(workspace.hidden,false);
  const draft = workspace.querySelector("[data-draft-collaboration]");
  draft.elements.title.value = "Feature";
  draft.elements.objective.value = "Implement feature";
  draft.elements.acceptance.value = "Tests pass";
  draft.dispatchEvent(new w.Event("submit",{bubbles:true,cancelable:true}));
  const generated = JSON.parse(workspace.querySelector("[data-import-plan] textarea").value);
  assert.equal(generated.max_followups,8);
  assert.deepEqual(generated.tasks[1].depends_on,["implement"]);
  assert.equal(requests.length,0);
  const form = workspace.querySelector("[data-import-plan]");
  form.elements.plan.value = JSON.stringify(plan);
  form.dispatchEvent(new w.Event("submit",{bubbles:true,cancelable:true}));
  await tick();
  assert.deepEqual(requests[0], ["/api/objectives/import-plan", plan]);
  dom.window.close();
});

test("fixture objective sends a versioned spec approval and an exact candidate decision", async () => {
  const dom = new JSDOM(read("index.html"), {url:"http://localhost/",runScripts:"outside-only"});
  const w = dom.window;
  w.setInterval = () => 0;
  w.HTMLDialogElement.prototype.showModal = function() { this.open = true; };
  const requests = [];
  const spec = {
    revision: 2, research: "Counter fixture", constraints: "Fixed fixture", verification_plan: "Check the snapshot",
    criteria: [{id:"AC-1", requirement:"<img src=x>"}], clarifications: ["Preserve zero"],
  };
  const delivery = {request:"Validate counts", specifications:[spec]};
  const objective = {id:7, title:"Counter", status:"awaiting_spec", tasks:[], delivery};
  w.fetch = async (url, options) => {
    if (options.method === "POST") requests.push([url, JSON.parse(options.body)]);
    return {ok:true, json:async () => ({defaults:{roles:["native"],delivery_fixture:true}, objectives:[objective]})};
  };
  try {
    w.eval(read("autonomy.js"));
    await tick();
    const opener = w.document.querySelector("#open-objectives");
    opener.click();
    await tick();
    const workspace = w.document.querySelector("#objective-workspace");
    const button = label => [...workspace.querySelectorAll("button")].find(item => item.textContent === label);
    assert.equal(workspace.querySelector("[data-delivery]").hidden, false);
    assert.equal(workspace.querySelector("img"), null);
    assert.match(workspace.textContent, /Preserve zero/);
    const form = workspace.querySelector("[data-submit-delivery]");
    form.dispatchEvent(new w.Event("submit", {bubbles:true,cancelable:true}));
    await tick();
    assert.equal(requests.at(-1)[0], "/api/objectives/delivery");
    assert.match(requests.at(-1)[1].objective, /Reject negative counts/);
    const clarification = [...workspace.querySelectorAll("label")].find(item => item.textContent === "Specification clarification").querySelector("textarea");
    clarification.value = "Leave zero unchanged.";
    button("Add clarification").click();
    await tick();
    assert.deepEqual(requests.at(-1), ["/api/objectives/7/delivery", {
      action:"revise", expected_revision:2, clarification:"Leave zero unchanged.",
    }]);
    button("Approve specification").click();
    await tick();
    assert.deepEqual(requests.at(-1), ["/api/objectives/7/delivery", {action:"approve_spec", expected_revision:2}]);

    objective.status = "ready";
    delivery.handoff = {
      summary:"Count validation delivered", branch:"refs/heads/objective/7", candidate:"verified-commit",
      verification:"Verified fixture", criteria:[{id:"AC-1",evidence:"Checked"}], limitations:"Simulated workers",
    };
    opener.click();
    await tick();
    assert.match(workspace.textContent, /verified-commit/);
    const decision = [...workspace.querySelectorAll("label")].find(item => item.textContent === "Decision on this candidate").querySelector("textarea");
    decision.value = "Accept verified fixture";
    button("Accept candidate").click();
    await tick();
    assert.deepEqual(requests.at(-1), ["/api/objectives/7/delivery", {
      action:"accept", candidate:"verified-commit", decision:"Accept verified fixture",
    }]);
  } finally {
    dom.window.close();
  }
});
