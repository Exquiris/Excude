"use strict";
const $ = id => document.getElementById(id);
const esc = val => String(val ?? "").replace(/[&<>"']/g, c=>({"&":"&amp;","<":"&lt;",">":"&gt;",'"':"&quot;","'":"&#39;"}[c]));
const preview = location.protocol === "file:" || new URLSearchParams(location.search).has("preview");
const roles = ["planner","architect","native","qa","performance","integration"];
const priorities = ["Low","Normal","High","Critical"];
const mock = { project:"Example project",profile:"Native application",mode:"mock",roles,paused:false,max_workers:4,reserve_percent:10,
  quota:{source:"mock",windows:[{label:"5-hour allowance",remaining:68,reset_at:Date.now()/1000+9000},{label:"Weekly allowance",remaining:42,reset_at:Date.now()/1000+274000}]},
  tasks:[],events:[] };
const sample = [
  ["Define application contracts","architect",3,[],"review"],
  ["Implement data validation","native",2,[1],"queued"],
  ["Implement state persistence","native",2,[1],"queued"],
  ["Configure build pipeline","integration",1,[],"running"],
  ["Validate integration scenarios","qa",2,[2,3],"queued"],
  ["Initialize project workspace","integration",3,[],"completed"],
];
function event(task_id,message){mock.events.unshift({id:mock.events.length+1,task_id,created_at:new Date().toISOString(),message});}
if(preview){
  mock.tasks=sample.map(([title,role,priority,dependencies,status],i)=>({id:i+1,title,role,priority,dependencies,status,objective:"Preview objective: "+title,acceptance:"Demonstrate the workflow; no actual agent execution.",attempts:status==="queued"?0:1,model:status==="queued"?null:role==="architect"?"gpt-6.2-sol":"gpt-6-luna",summary:status==="review"?"Simulated result. Approve to unblock dependent tasks.":null}));
  event(1,"Implementation complete; awaiting review");event(4,"Mock Luna worker started");event(6,"Workspace initialized (mock)");
}
function demoDecision(){
  const remaining=Math.min(...mock.quota.windows.map(w=>w.remaining));
  return remaining<=5?{limit:0,reason:"Allowance near exhaustion",conservative:true,priority_only:true}:remaining<=10?{limit:0,reason:"Checkpoint/reserve threshold; no new work",conservative:true,priority_only:true}:remaining<=20?{limit:1,reason:"Priority-only mode",priority_only:true,conservative:true}:remaining<=40?{limit:2,reason:"Conservation mode",conservative:true}: {limit:4,reason:"Normal operation",conservative:false};
}
function finishMock(t){t.status="review";t.summary="Simulated result only. No Codex request or files changed.";event(t.id,"Mock worker finished; awaiting review");}
if(preview)setInterval(()=>{
  mock.tasks.filter(t=>t.status==="running").forEach(t=>{if(!t.started)t.started=Date.now();if(Date.now()-t.started>4200)finishMock(t);});
  if(mock.paused)return;
  const d=demoDecision();let slots=d.limit-mock.tasks.filter(t=>t.status==="running").length;
  for(const t of [...mock.tasks].sort((a,b)=>b.priority-a.priority||a.id-b.id)){
    if(slots<=0)break;
    if(t.status!=="queued"||(d.priority_only&&t.priority<2)||!t.dependencies.every(id=>mock.tasks.some(x=>x.id===id&&x.status==="completed")))continue;
    const sol=["architect","planner","performance","integration"].includes(t.role);
    if(d.conservative&&sol)continue;
    t.status="running";t.started=Date.now();t.attempts++;t.model=sol?"gpt-6.2-sol":"gpt-6-luna";event(t.id,"Mock worker started");slots--;
  }
},1000);
async function api(path,body){
  if(preview){
    if(path==="/api/dashboard"){mock.dispatch=demoDecision();mock.quota.observed_at=Date.now()/1000;return structuredClone(mock);}
    if(path==="/api/control"){mock.paused=body.paused;event(null,body.paused?"Dispatch paused":"Dispatch resumed");return {ok:true};}
    if(path==="/api/mock/quota"){mock.quota.windows.forEach(w=>w.remaining=body.remaining);event(null,"Mock quota: "+body.remaining+"%");return {ok:true};}
    if(path==="/api/tasks"){
      if(body.dependencies.some(id=>!mock.tasks.some(t=>t.id===id)))throw Error("Dependency does not exist");
      const id=Math.max(0,...mock.tasks.map(t=>t.id))+1;mock.tasks.push({...body,id,status:"queued",attempts:0});event(id,"Task queued");return {id};
    }
    const match=path.match(/^\/api\/tasks\/(\d+)\/(action|events)$/);
    if(match){const id=Number(match[1]),t=mock.tasks.find(t=>t.id===id);if(match[2]==="events")return mock.events.filter(e=>e.task_id===id);
      if(!t)throw Error("Task not found");t.status=({approve:"completed",retry:"queued",cancel:"cancelled",dispatch:"running"})[body.action];if(body.action==="retry")t.attempts=0;if(body.action==="dispatch"){t.status="running";t.started=Date.now();t.attempts++;}event(id,"Operator changed state to "+t.status);return {ok:true};}
  }
  const res=await fetch(path,{method:body===undefined?"GET":"POST",headers:body===undefined?{}:{"Content-Type":"application/json"},body:body===undefined?undefined:JSON.stringify(body)});
  const data=await res.json();if(!res.ok)throw Error(data.error||"Request failed");return data;
}
let data,selected=null,globalLog=true,filter="all",busy=false,notificationTimer, evidenceId=null, evidenceState="", integratingTask=null;
function notice(message,error=false){const t=$("toast");t.textContent=message;t.classList.toggle("error",error);t.hidden=false;clearTimeout(notificationTimer);notificationTimer=setTimeout(()=>t.hidden=true,5000);}
function statusBadge(s){return '<span class="badge badge-'+esc(s)+'">'+esc(s==="review"?"Needs review":s)+'</span>';}
function remainingLabel(w){if(!w.reset_at)return "Reset unavailable";const diff=Math.max(0,Math.round(w.reset_at-Date.now()/1000));const days=Math.floor(diff/86400),hours=Math.floor(diff%86400/3600),mins=Math.floor(diff%3600/60);return "Reset in "+(days?days+"d ":"")+(hours?hours+"h ":"")+mins+"m";}
function blocked(t){return t.dependencies.some(id=>!data.tasks.some(x=>x.id===id&&x.status==="completed"));}
function render(){
  $("project").textContent=data.project;$("profile").textContent=data.profile;$("mode").textContent=preview?"Static preview":data.mode==="mock"?"Mock mode":"Live Codex";
  $("subtitle").textContent=preview?"Interactive dashboard preview — no backend or Codex calls":"Task orchestration and resource monitoring";
  $("footer-mode").textContent=data.mode==="mock"?"No AI usage in mock mode":"Live execution uses your Codex allowance";
  $("refresh").textContent="Updated "+new Date().toLocaleTimeString([],{hour:"2-digit",minute:"2-digit"});
  $("pause").textContent=data.paused?"Resume dispatch":"Pause dispatch";
  const halted=data.paused||data.dispatch.limit===0;
  $("dispatch-label").innerHTML='<i></i>'+esc(data.paused?"Dispatch paused":data.dispatch.reason);$("dispatch-label").classList.toggle("halted",halted);
  const count=s=>data.tasks.filter(t=>t.status===s).length;
  $("running").textContent=count("running");$("running-sub").textContent=data.dispatch.limit+" dispatch slots · "+data.max_workers+" configured";
  $("queued").textContent=count("queued");$("queued-sub").textContent=data.tasks.filter(t=>t.status==="queued"&&blocked(t)).length+" waiting for dependencies";
  $("review").textContent=count("review");$("completed").textContent=count("completed");$("task-count").textContent=data.tasks.length+" tasks";
  $("task-list").innerHTML=[...data.tasks].sort((a,b)=>b.priority-a.priority||a.id-b.id).filter(t=>filter==="all" || (filter==="issues"?["failed","blocked","interrupted"].includes(t.status):t.status===filter)).map(t=>
    '<tr data-id="'+t.id+'" tabindex="0" class="'+(selected===t.id?"selected":"")+'" aria-label="Inspect task '+esc(t.title)+'"><td><div class="task-name">'+esc(t.title)+'</div><div class="task-meta">#'+t.id+' · '+esc(t.role)+(blocked(t)&&t.status==="queued"?" · waiting on "+esc(t.dependencies.join(", ")):"")+'</div></td><td>'+statusBadge(t.status)+'</td><td><span class="model">'+esc(t.model||"—")+'</span></td><td class="priority-'+esc(priorities[t.priority]?.toLowerCase())+'">'+esc(priorities[t.priority]||"Normal")+'</td></tr>').join("");
  $("empty").hidden=$("task-list").children.length>0;
  const q=data.quota;$("usage-source").textContent=q.source==="mock"?"Simulated quota; no tokens consumed":q.source==="unknown"?"Quota unavailable":"Codex app-server · latest snapshot";
  $("quota-windows").innerHTML=q.windows.map(w=>'<div class="window"><div class="window-label"><span>'+esc(w.label)+'</span><strong>'+esc(w.remaining)+'%</strong></div><div class="track"><div class="fill '+(w.remaining<=10?"danger":w.remaining<=40?"warn":"")+'" style="width:'+Math.min(100,Math.max(0,Number(w.remaining)))+'%"></div></div><div class="reset-label">'+esc(remainingLabel(w))+'</div></div>').join("")||'<div class="empty">No usable quota windows.</div>';
  $("policy").textContent=(q.error?q.error+" · ":"")+data.dispatch.reason;$("policy").classList.toggle("warn",data.dispatch.limit===0||data.dispatch.conservative);
  $("worker-limit").textContent=data.paused?0:data.dispatch.limit;$("reserve").textContent=data.reserve_percent+"%";$("mock-controls").hidden=data.mode!=="mock";
  if(!$("task-dialog").open)$("role").innerHTML=data.roles.map(r=>'<option>'+esc(r)+'</option>').join("");
  renderDetail();
}
function dispatchReason(task){
  const waiting=task.dependencies.filter(id=>!data.tasks.some(t=>t.id===id&&t.status==="completed"));
  if(waiting.length)return "Waiting for tasks "+waiting.map(id=>"#"+id).join(", ");
  if(data.dispatch.limit===0)return data.dispatch.reason;
  if(data.tasks.filter(t=>t.status==="running").length>=data.dispatch.limit)return "All worker slots are occupied";
  if(data.dispatch.priority_only&&task.priority<2)return "Quota policy permits high-priority tasks only";
  return "";
}
function renderDetail(){
  const t=data.tasks.find(x=>x.id===selected);
  if(!t){$("task-details").innerHTML='<div class="empty">Select a task in the queue.</div>';$("detail-caption").textContent="Select a task to inspect.";return;}
  $("review-evidence").hidden=!t.worktree;
  $("rework-feedback").hidden=!["review","blocked","failed","interrupted"].includes(t.status);
  const stateKey=t.id+":"+t.status+":"+t.attempts+":"+(t.worktree||"");
  if(evidenceId!==t.id){
    evidenceId=t.id;$("feedback").value="";$("diff-status").textContent="";$("diff-patch").replaceChildren();
    $("handover-panel").hidden=false;
    $("document-content").textContent="Loading documents…";
    $("document-select").replaceChildren();
  }
  if(evidenceState!==stateKey){
    evidenceState=stateKey;
    void loadDocuments(t.id);
    if(t.worktree)void loadDiff(t.id);
  }
  $("detail-caption").textContent="Task #"+t.id+" · "+t.role;
  const buttons=t.status==="review"?'<button data-action="approve" class="primary">Approve'+(data.mode==="codex"?" and merge":" simulated result")+'</button><button data-action="retry" class="secondary">Request rework</button><button data-action="cancel" class="secondary">Cancel</button>':["blocked","failed","interrupted"].includes(t.status)?'<button data-action="retry" class="primary">Retry after inspection</button><button data-action="cancel" class="secondary">Cancel</button>':t.status==="queued"?'<button data-action="dispatch" class="primary">Dispatch this task</button><button data-action="cancel" class="secondary">Cancel queued task</button>':"";
  $("task-details").innerHTML='<div class="detail-top"><h3>'+esc(t.title)+'</h3>'+statusBadge(t.status)+'</div><div class="detail-grid">'+
    [["Role",t.role],["Model",t.model||"Not assigned"],["Attempts",t.attempts],["Dependencies",t.dependencies.join(", ")||"None"],["Branch",t.branch||"—"],["Thread",t.thread_id||"—"],["Worktree",t.worktree||"—"]].map(([k,v])=>'<div><div class="dt">'+esc(k)+'</div><div class="dd">'+esc(v)+'</div></div>').join("")+
    '</div><div class="dt">Objective</div><p class="detail-text">'+esc(t.objective)+'</p><div class="dt">Acceptance criteria</div><p class="detail-text">'+esc(t.acceptance)+'</p>'+(t.summary?'<div class="dt">Latest result</div><div id="worker-summary" class="markdown-body"></div>':"")+
    '<div class="detail-actions">'+buttons+'</div>';
  if(t.summary)ExcudeRender.markdown($("worker-summary"),t.summary);
  $("review-actions").innerHTML=buttons;
  $("review-actions").hidden=!buttons;
  for(const button of document.querySelectorAll("#task-details [data-action], #review-actions [data-action]")) {
    if(integratingTask!==null)button.disabled=true;
    if(button.dataset.action==="dispatch"){
      const reason=dispatchReason(t);
      if(reason){button.disabled=true;button.title=reason;button.textContent="Dispatch unavailable";}
    }
  }
  $("integration-progress").hidden=integratingTask===null;
  $("integration-progress").textContent=integratingTask===null?"":"Integrating task #"+integratingTask+" · committing, merging and verifying…";
}
let documentRuns=[];
function showDocument(key){
  const [runId,name]=String(key).split(":");
  const run=documentRuns.find(r=>r.id===runId);
  const doc=run?.documents.find(d=>d.name===name);
  if(!doc)return;
  for(const button of $("document-tabs").querySelectorAll("button")) {
    button.setAttribute("aria-pressed", String(button.dataset.key===key));
  }
  $("document-caption").textContent=runId==="current"?"Current task evidence":"Saved handover · "+new Date(Number(BigInt(runId)/1000000n)).toLocaleString();
  ExcudeRender.markdown($("document-content"),doc.markdown);
}
// Reuse the inspector actions so both rows share the same checks and feedback.
$("review-actions").onclick=e=>{
  const button=e.target.closest("[data-action]");
  if(!button)return;
  const action=button.dataset.action;
  if(!["approve","retry","cancel","dispatch"].includes(action))return;
  $("task-details").querySelector('[data-action="'+action+'"]')?.click();
};
// Local Markdown links stay inside the task worktree and open in the viewer.
let linkedTaskId=null, linkedHistory=[];
function renderLinkedDocument(documentData){
  const path=documentData.path;
  $("document-dialog-path").textContent=path;
  ExcudeRender.markdown($("linked-document"),documentData.markdown);
  $("document-back").hidden=linkedHistory.length<2;
  $("document-dialog").scrollTop=0;
}
async function openLinkedDocument(taskId,path,from){
  const dialog=$("document-dialog");
  if(!dialog.open){
    linkedTaskId=taskId;linkedHistory=[];
    dialog.showModal();
  }
  $("document-dialog-path").textContent=path;
  $("linked-document").textContent="Loading document…";
  try{
    const params=new URLSearchParams({path});
    if(from)params.set("from",from);
    const result=await api("/api/tasks/"+taskId+"/file?"+params.toString());
    if(!dialog.open||linkedTaskId!==taskId)return;
    linkedHistory.push(result);
    renderLinkedDocument(result);
  }catch(error){
    if(dialog.open)$("linked-document").textContent="Could not open document. "+error.message;
  }
}
document.addEventListener("click",event=>{
  const link=event.target.closest("a");
  if(!link||!link.closest(".markdown-body")||event.button!==0||event.metaKey||event.ctrlKey||event.shiftKey||event.altKey)return;
  const href=link.getAttribute("href")||"";
  if(href.startsWith("#")){
    link.removeAttribute("target");
    return;
  }
  // HTTP links are external. Absolute and relative filesystem paths are
  // resolved by the server against the selected task, never by the browser.
  if(/^[a-z][a-z0-9+.-]*:/i.test(href)||href.startsWith("//"))return;
  const raw=href.split(/[?#]/,1)[0];
  let path;
  try{path=decodeURIComponent(raw);}catch{return;}
  if(!/\.md$/i.test(path))return;
  const taskId=link.closest("#document-dialog")?linkedTaskId:selected;
  if(taskId===null)return;
  event.preventDefault();
  const from=link.closest("#document-dialog")?linkedHistory.at(-1)?.path:undefined;
  void openLinkedDocument(taskId,path,from);
});
$("close-document").onclick=()=>$("document-dialog").close();
$("document-dialog").addEventListener("close",()=>{linkedTaskId=null;linkedHistory=[];});
$("document-back").onclick=()=>{
  if(linkedHistory.length>1){linkedHistory.pop();renderLinkedDocument(linkedHistory.at(-1));}
};
async function loadDocuments(id){
  try{
    const result=await api("/api/tasks/"+id+"/documents");
    if(evidenceId!==id)return;
    documentRuns=result.runs;
    const select=$("document-select"),previous=select.value;
    select.replaceChildren();
    for(const run of documentRuns){
      const docs=[...run.documents].sort((a,b)=>(a.name==="handover.md"?-1:0)-(b.name==="handover.md"?-1:0));
      for(const doc of docs){
        const option=document.createElement("option");
        option.value=run.id+":"+doc.name;
        option.textContent=doc.title+(documentRuns.length>1?" · run "+run.id.slice(-6):"");
        select.append(option);
      }
    }
    if([...select.options].some(o=>o.value===previous))select.value=previous;
    const tabs=$("document-tabs");
    tabs.replaceChildren();
    for(const option of select.options){
      const button=document.createElement("button");
      button.type="button";button.className="secondary small";
      button.textContent=option.textContent;button.dataset.key=option.value;
      button.onclick=()=>{select.value=option.value;showDocument(option.value);};
      tabs.append(button);
    }
    if(select.value)showDocument(select.value);
    else $("document-content").textContent="No documents recorded.";
  }catch(error){if(evidenceId===id)$("document-content").textContent=error.message;}
}
$("document-select").onchange=e=>showDocument(e.target.value);
$("refresh-documents").onclick=()=>{if(selected!==null)void loadDocuments(selected);};
async function loadDiff(id){
  $("diff-status").textContent="Loading changes…";
  try {
    const result=await api("/api/tasks/"+id+"/diff");
    if(evidenceId!==id)return;
    $("diff-status").textContent=result.status||"No uncommitted changes";
    ExcudeRender.patch($("diff-patch"),result.patch||"No patch",result.truncated);
  }catch(error){if(evidenceId===id)$("diff-status").textContent=error.message;}
}
$("load-diff").onclick=()=>{if(selected!==null)void loadDiff(selected);};
async function renderEvents(){
  $("log-caption").textContent=globalLog||selected===null?"Most recent factory events":"Task #"+selected+" events";
  const events=globalLog||selected===null?data.events:await api("/api/tasks/"+selected+"/events");
  $("events").innerHTML=events.map(e=>'<div class="event"><time datetime="'+esc(e.created_at)+'">'+esc(new Date(e.created_at).toLocaleTimeString([],{hour:"2-digit",minute:"2-digit"}))+'</time><div>'+(e.task_id?'<strong>Task #'+esc(e.task_id)+'</strong>':"<strong>Factory</strong>")+'<p>'+esc(e.message)+'</p></div></div>').join("")||'<div class="empty">No events yet.</div>';
}
async function refresh(){if(busy)return;busy=true;try{data=await api("/api/dashboard");if(selected===null&&data.tasks.length)selected=data.tasks.find(t=>t.status==="review")?.id??data.tasks[0].id;render();await renderEvents();}catch(e){notice(e.message,true);}finally{busy=false;}}
async function mutate(path,body){try{const result=await api(path,body);await refresh();return result;}catch(e){notice(e.message,true);throw e;}}
$("pause").onclick=()=>{if(data)mutate("/api/control",{paused:!data.paused}).catch(()=>{});};
$("new-task").onclick=()=>{$("task-form").reset();$("form-error").textContent="";$("task-dialog").showModal();};
$("close-dialog").onclick=$("cancel-dialog").onclick=()=>$("task-dialog").close();
$("task-form").onsubmit=async e=>{
  e.preventDefault();const f=new FormData(e.target),raw=String(f.get("dependencies")).trim();
  const dependencies=raw?raw.split(",").map(s=>Number(s.trim())):[];
  if(dependencies.some(n=>!Number.isSafeInteger(n)||n<=0)){$("form-error").textContent="Dependencies must be positive task IDs.";return;}
  const submit=e.target.querySelector("[type=submit]");submit.disabled=true;
  try{const r=await api("/api/tasks",{title:f.get("title"),role:f.get("role"),priority:Number(f.get("priority")),objective:f.get("objective"),acceptance:f.get("acceptance"),dependencies:[...new Set(dependencies)]});selected=r.id;globalLog=false;filter="all";$("filters").querySelectorAll("button").forEach(b=>b.classList.toggle("active",b.dataset.filter==="all"));$("task-dialog").close();await refresh();notice("Task queued");}catch(err){$("form-error").textContent=err.message;}finally{submit.disabled=false;}
};
$("filters").onclick=e=>{const b=e.target.closest("[data-filter]");if(!b)return;filter=b.dataset.filter;$("filters").querySelectorAll("button").forEach(x=>x.classList.toggle("active",x===b));if(data)render();};
function selectRow(row){if(!row)return;selected=Number(row.dataset.id);globalLog=false;render();renderEvents().catch(e=>notice(e.message,true));}
$("task-list").onclick=e=>selectRow(e.target.closest("tr[data-id]"));
$("task-list").onkeydown=e=>{if(e.key==="Enter"||e.key===" "){e.preventDefault();selectRow(e.target.closest("tr[data-id]"));}};
$("task-details").onclick=async e=>{const b=e.target.closest("[data-action]");if(!b||selected===null)return;const action=b.dataset.action;
  if(data.mode==="codex"&&action==="dispatch"&&!confirm("Dispatch only this task now? It will use Codex allowance. The queue's pause setting stays unchanged."))return;
  if(data.mode==="codex"&&action==="retry"&&!confirm("Confirm no old worker is still running and inspect the existing worktree before retrying."))return;
  if(data.mode==="codex"&&action==="approve"&&!confirm("Approve this task? Excude will commit its changes, merge into main, run integration checks and remove the task worktree after verification. The branch will be kept."))return;
  const id=selected;
  if(data.mode==="codex"&&action==="approve"){integratingTask=id;renderDetail();}
  b.disabled=true;try{await mutate("/api/tasks/"+id+"/action",{action,feedback:action==="retry"?$("feedback").value:undefined});notice(action==="dispatch"?"Task dispatched":"Task updated");}catch{}finally{integratingTask=null;b.disabled=false;if(data)renderDetail();}
};
$("show-global").onclick=()=>{globalLog=true;if(data)renderEvents().catch(e=>notice(e.message,true));};
$("mock-range").oninput=()=>{$("mock-value").textContent=$("mock-range").value+"%";};
$("mock-apply").onclick=()=>mutate("/api/mock/quota",{remaining:Number($("mock-range").value)}).catch(()=>{});
refresh();setInterval(refresh,1500);
