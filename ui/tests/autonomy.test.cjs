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
