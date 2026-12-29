const {test} = require("node:test");
const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const {JSDOM} = require("jsdom");
const tick = () => new Promise(resolve=>setImmediate(resolve));

test("empty factory overview offers project registration", async () => {
  const html = fs.readFileSync(path.join(__dirname,"../factory.html"),"utf8");
  const requests = [];
  const dom = new JSDOM(html, {
    url:"http://localhost/",
    runScripts:"dangerously",
    beforeParse(window) {
      window.setInterval = () => 0;
      window.fetch = async (url, options={}) => {
        requests.push([url, options]);
        return {ok:true,json:async()=>({projects:[],paused:false,
          provider_mode:"mock",worker_limit:4,running_workers:0,default_project_id:null,
          activity:[{project_id:2,project_name:"Runwrit Discovery",stage:"worker",outcome:"dispatched",at:"2026-01-01T00:00:00Z"}]})};
      };
    }
  });
  const w = dom.window;
  await tick();
  assert.match(w.document.querySelector("#summary").textContent,/0 projects/);
  assert.match(w.document.body.textContent,/Add project/);
  assert.equal(w.document.querySelector(".topbar .brand-logo").getAttribute("src"),"/assets/excude-mark.svg");
  assert.match(w.document.querySelector("#factory-mode").textContent,/mock · Factory running/i);
  const activityLink=w.document.querySelector("#activity a");
  assert.equal(activityLink.textContent,"Runwrit Discovery");
  assert.equal(activityLink.getAttribute("href"),"/?project=2");
  const css=fs.readFileSync(path.join(__dirname,"../app.css"),"utf8");
  assert.match(css,/\.factory-activity\s*\{[^}]*min-height:\s*180px;[^}]*max-height:\s*360px;[^}]*overflow-y:\s*auto;/s);
  const form = w.document.querySelector("#register");
  form.elements.root.value="/work/demo";
  form.dispatchEvent(new w.Event("submit",{bubbles:true,cancelable:true}));
  await tick();
  const request = requests.find(([url,options])=>url==="/api/factory/projects" && options.method==="POST");
  assert.ok(request);
  assert.equal(JSON.parse(request[1].body).root,"/work/demo");
  dom.window.close();
});

test("factory overview reports a project whose state is held by another instance", async () => {
  const html = fs.readFileSync(path.join(__dirname,"../factory.html"),"utf8");
  const dom = new JSDOM(html, {
    url:"http://localhost/",
    runScripts:"dangerously",
    beforeParse(window) {
      window.setInterval = () => 0;
      window.fetch = async () => ({ok:true,json:async()=>({
        projects:[{id:4,name:"Specula",archived:false,available:false,error:"Factory already running or stale running.lock"}],
        activity:[],paused:false,provider_mode:"codex",worker_limit:4,running_workers:0,default_project_id:null
      })});
    }
  });
  await tick();
  const card=dom.window.document.querySelector(".factory-project-card");
  assert.match(card.textContent,/Project state unavailable/);
  assert.match(card.textContent,/Factory already running or stale running\.lock/);
  assert.doesNotMatch(card.textContent,/undefined running/);
  assert.equal(card.querySelector(".factory-open-project"),null);
  dom.window.close();
});
