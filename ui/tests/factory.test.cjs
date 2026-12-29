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
  assert.match(card.textContent,/State unavailable/);
  assert.match(card.textContent,/Factory already running or stale running\.lock/);
  assert.doesNotMatch(card.textContent,/undefined running/);
  assert.equal(card.querySelector(".factory-open-project"),null);
  dom.window.close();
});

test("factory overview makes each available project's dispatch state and workload visible", async () => {
  const html = fs.readFileSync(path.join(__dirname,"../factory.html"),"utf8");
  const dom = new JSDOM(html, {
    url:"http://localhost/",
    runScripts:"dangerously",
    beforeParse(window) {
      window.setInterval = () => 0;
      window.fetch = async () => ({ok:true,json:async()=>({
        projects:[{id:8,name:"Northstar",available:true,archived:false,paused:false,running:2,pending:3,decisions:1,blocked:4,active_objectives:5,worker_limit:4,priority:2,quota:{dispatch_blocked:false},current_work:[{id:14,title:"Build navigation shell",role:"native"},{id:15,title:"Add smoke coverage",role:"qa"}]}],
        activity:[],paused:false,provider_mode:"mock",worker_limit:4,running_workers:2,default_project_id:8
      })});
    }
  });
  await tick();
  const card=dom.window.document.querySelector(".factory-project-card");
  assert.match(card.querySelector(".factory-status-badge").textContent,/Dispatch enabled/);
  assert.deepEqual([...card.querySelectorAll(".factory-project-metrics dt")].map(el=>el.textContent),["Running","Queued","Decisions","Blocked","Objectives"]);
  assert.deepEqual([...card.querySelectorAll(".factory-project-metrics dd")].map(el=>el.textContent),["2","3","1","4","5"]);
  assert.deepEqual([...card.querySelectorAll(".factory-current-work li strong")].map(el=>el.textContent),["Build navigation shell","Add smoke coverage"]);
  assert.match(card.querySelector(".factory-current-work").textContent,/#14 · native/);
  dom.window.close();
});

test("overview links decisions and shows recorded objective activity without interpreting text as HTML", async () => {
  const html=fs.readFileSync(path.join(__dirname,"../factory.html"),"utf8");
  const dom=new JSDOM(html,{url:"http://localhost/",runScripts:"dangerously",beforeParse(w){
    w.setInterval=()=>0;
    w.fetch=async()=>({ok:true,json:async()=>({paused:false,provider_mode:"mock",worker_limit:4,running_workers:1,
      projects:[{id:2,name:"Arx",available:true,priority:1,worker_limit:2,work_items:[
        {id:9,title:"<script>bad</script>",status:"review",decision_required:true,objective:{title:"Policy validation"}},
        {id:10,title:"Build policy",status:"running",current_stage:"builder",attempts:2}
      ]}],activity:[]})});
  }});
  await tick();
  const d=dom.window.document;
  assert.equal(d.querySelector("#needs-you a").getAttribute("href"),"/?project=2&task=9");
  assert.match(d.querySelector(".factory-project-card").textContent,/Policy validation/);
  assert.equal(d.querySelector(".factory-project-card script"),null);
  d.querySelector("#view-floor").click();
  assert.equal(d.querySelector("#floor").hidden,false);
  assert.equal(d.querySelector("#projects").hidden,true);
  d.querySelector("#view-overview").click();
  assert.equal(d.querySelector("#projects").hidden,false);
  dom.window.close();
});
