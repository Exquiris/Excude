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
  assert.equal(w.document.querySelector("dialog:last-child h3").textContent,"#1 <img src=x> · ready");
  assert.equal(w.document.querySelector("dialog:last-child img"),null);
  const form = w.document.querySelector("[data-start]");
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
    const dialog = w.document.querySelector("dialog:last-child");
    const button = label => [...dialog.querySelectorAll("button")].find(item => item.textContent === label);
    assert.equal(dialog.querySelector("[data-delivery]").hidden, false);
    assert.equal(dialog.querySelector("img"), null);
    assert.match(dialog.textContent, /Preserve zero/);
    const form = dialog.querySelector("[data-submit-delivery]");
    form.dispatchEvent(new w.Event("submit", {bubbles:true,cancelable:true}));
    await tick();
    assert.equal(requests.at(-1)[0], "/api/objectives/delivery");
    assert.match(requests.at(-1)[1].objective, /Reject negative counts/);
    const clarification = [...dialog.querySelectorAll("label")].find(item => item.textContent === "Specification clarification").querySelector("textarea");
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
    assert.match(dialog.textContent, /verified-commit/);
    const decision = [...dialog.querySelectorAll("label")].find(item => item.textContent === "Decision on this candidate").querySelector("textarea");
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
