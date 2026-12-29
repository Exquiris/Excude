"use strict";
const $ = id => document.getElementById(id);
const esc = val => String(val ?? "").replace(/[&<>"']/g, c=>({"&":"&amp;","<":"&lt;",">":"&gt;",'"':"&quot;","'":"&#39;"}[c]));
const preview = location.protocol === "file:" || new URLSearchParams(location.search).has("preview");
const roles = ["planner","architect","native","qa","performance","integration"];
const priorities = ["Low","Normal","High","Critical"];
const defaultBudget = {max_concurrent_agents:4,conservation_percent:40,priority_only_percent:20,checkpoint_percent:10,pause_percent:5,reserve_percent:10};
const mock = { messages:[], lessons:[], project:"Example project",profile:"Native application",mode:"mock",roles,paused:false,max_workers:4,reserve_percent:10,
  budget_settings:{...defaultBudget},budget_overridden:false,
  quota:{source:"mock",windows:[{label:"5-hour allowance",remaining:68,reset_at:Date.now()/1000+9000},{label:"Weekly allowance",remaining:42,reset_at:Date.now()/1000+274000}]},
  tasks:[],events:[],lab:{source:"synthetic",read_only:true,dispatch_enabled:false,
    manifest:{status:"checked",id:"demo-manifest-001",summary:"Saved synthetic reports bind to the current fixture and pass read-only preflight"},
    approval:{status:"not granted",summary:"No operator approval is recorded"},
    evidence:{status:"synthetic",summary:"Synthetic stop evidence only; no VM or process was started"},
    cleanup:{status:"partial",summary:"Synthetic launcher exit checks passed. No owned-resource cleanup report is saved."}} };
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
  event(4,"Workflow attempt 1 started");event(4,"Workflow stage builder started");
}
function demoDecision(){
  const remaining=Math.min(...mock.quota.windows.map(w=>w.remaining));
  const b=mock.budget_settings;
  return remaining<=b.pause_percent?{limit:0,reason:"Allowance near exhaustion",conservative:true,priority_only:true}:remaining<=Math.max(b.checkpoint_percent,b.reserve_percent)?{limit:0,reason:"Checkpoint/reserve threshold; no new work",conservative:true,priority_only:true}:remaining<=b.priority_only_percent?{limit:1,reason:"Priority-only mode",priority_only:true,conservative:true}:remaining<=b.conservation_percent?{limit:Math.min(2,b.max_concurrent_agents),reason:"Conservation mode",conservative:true}: {limit:b.max_concurrent_agents,reason:"Normal operation",conservative:false};
}
function finishMock(t){t.status="review";t.summary="Simulated result only. No Codex request or files changed.";event(t.id,"Workflow stage builder completed");event(t.id,"Mock worker finished; awaiting review");}
if(preview)setInterval(()=>{
  mock.quota.windows.forEach(w=>{if(w.reset_at && w.reset_at<=Date.now()/1000){w.remaining=100;w.reset_at=null;}});
  mock.tasks.filter(t=>t.status==="running").forEach(t=>{if(!t.started)t.started=Date.now();if(Date.now()-t.started>4200)finishMock(t);});
  if(mock.paused)return;
  const d=demoDecision();let slots=d.limit-mock.tasks.filter(t=>t.status==="running").length;
  for(const t of [...mock.tasks].sort((a,b)=>b.priority-a.priority||a.id-b.id)){
    if(slots<=0)break;
    if(t.status!=="queued"||(d.priority_only&&t.priority<2)||!t.dependencies.every(id=>mock.tasks.some(x=>x.id===id&&x.status==="completed")))continue;
    const sol=["architect","planner","performance","integration"].includes(t.role);
    if(d.conservative&&sol)continue;
    t.status="running";t.started=Date.now();t.attempts++;t.model=sol?"gpt-6.2-sol":"gpt-6-luna";event(t.id,"Workflow attempt "+t.attempts+" started");event(t.id,"Workflow stage builder started");event(t.id,"Mock worker started");slots--;
  }
},1000);
async function api(path,body,method){
  if(preview){
    if(path==="/api/lab/dashboard")return structuredClone(mock.lab);
    if(path==="/api/budget"||path==="/api/budget/reset"){
      const b=path.endsWith("/reset")?{...defaultBudget}:body;
      if(!b||!Number.isInteger(b.max_concurrent_agents)||b.max_concurrent_agents<1||b.max_concurrent_agents>16||
        ["pause_percent","checkpoint_percent","priority_only_percent","conservation_percent","reserve_percent"].some(k=>!Number.isInteger(b[k])||b[k]<0||b[k]>100)||
        !(b.pause_percent<=b.checkpoint_percent&&b.checkpoint_percent<=b.priority_only_percent&&b.priority_only_percent<=b.conservation_percent))throw Error("Invalid dispatch budget thresholds.");
      mock.budget_settings={...b};mock.budget_overridden=path==="/api/budget";mock.max_workers=b.max_concurrent_agents;mock.reserve_percent=b.reserve_percent;
      return {ok:true};
    }
    if(path==="/api/lessons"){
      if(body===undefined)return {lessons:structuredClone(mock.lessons)};
      const id=Math.max(0,...mock.lessons.map(l=>l.id))+1;
      mock.lessons.unshift({...body,id,created_at:new Date().toISOString()});return {id};
    }
    const feedback=path.match(/^\/api\/lessons\/(\d+)\/feedback$/);
    if(feedback){const item=mock.lessons.find(l=>l.id===Number(feedback[1]));if(!item)throw Error("Lesson not found");
      const key=body.helpful?"helpful":"unhelpful";item[key]=(item[key]||0)+1;return {ok:true};}
    const lesson=path.match(/^\/api\/lessons\/(\d+)$/);
    if(lesson){const item=mock.lessons.find(l=>l.id===Number(lesson[1]));if(!item)throw Error("Lesson not found");Object.assign(item,body);return {ok:true};}
    if(path==="/api/dashboard"){mock.dispatch=demoDecision();mock.quota.observed_at=Date.now()/1000;
      const resets=mock.quota.windows.filter(w=>w.remaining<=Math.max(mock.budget_settings.pause_percent,mock.budget_settings.checkpoint_percent,mock.budget_settings.reserve_percent)).map(w=>w.reset_at);
      mock.quota_wait=mock.dispatch.limit===0?{reason:mock.dispatch.reason,expected_reset_at:resets.length&&resets.every(Boolean)?Math.max(...resets):null}:null;
      mock.task_quota_waits={};
      if(mock.quota_wait)for(const t of mock.tasks)if(t.status==="queued"&&t.dependencies.every(id=>mock.tasks.some(x=>x.id===id&&x.status==="completed")))mock.task_quota_waits[t.id]=mock.quota_wait;
      return structuredClone(mock);}
    if(path==="/api/control"){mock.paused=body.paused;event(null,body.paused?"Dispatch paused":"Dispatch resumed");return {ok:true};}
    if(path==="/api/mock/quota"){mock.quota.windows.forEach(w=>w.remaining=body.remaining);event(null,"Mock quota: "+body.remaining+"%");return {ok:true};}
    if(path==="/api/tasks"){
      if(body.dependencies.some(id=>!mock.tasks.some(t=>t.id===id)))throw Error("Dependency does not exist");
      const id=Math.max(0,...mock.tasks.map(t=>t.id))+1;mock.tasks.push({...body,id,status:"queued",attempts:0});event(id,"Task queued");return {id};
    }
    const board=path.match(/^\/api\/tasks\/(\d+)\/messages$/);
    if(board){
      const id=Number(board[1]);if(!mock.tasks.some(t=>t.id===id))throw Error("Task not found");
      if(body===undefined)return structuredClone(mock.messages.filter(m=>m.task_id===id));
      if(!["note","decision","answer"].includes(body.kind)||!body.body.trim()||body.body.length>4000)throw Error("Invalid message");
      mock.messages.push({id:mock.messages.length+1,task_id:id,created_at:new Date().toISOString(),author:"human",kind:body.kind,body:body.body.trim()});
      return {ok:true};
    }
    const workflow=path.match(/^\/api\/tasks\/(\d+)\/workflow$/);
    if(workflow)return structuredClone(mock.events.filter(e=>e.task_id===Number(workflow[1])&&e.message.startsWith("Workflow ")));
    const match=path.match(/^\/api\/tasks\/(\d+)\/(action|events)$/);
    if(match){const id=Number(match[1]),t=mock.tasks.find(t=>t.id===id);if(match[2]==="events")return mock.events.filter(e=>e.task_id===id);
      if(!t)throw Error("Task not found");t.status=({approve:"completed",retry:"queued",resolve_decision:"queued",cancel:"cancelled",dispatch:"running"})[body.action];if(["retry","resolve_decision"].includes(body.action))t.attempts=0;if(body.action==="resolve_decision"){t.summary="Human decision recorded. "+body.feedback;mock.messages.push({id:mock.messages.length+1,task_id:id,created_at:new Date().toISOString(),author:"human",kind:"decision",body:body.feedback});}if(body.action==="dispatch"){t.status="running";t.started=Date.now();t.attempts++;}event(id,"Operator changed state to "+t.status);return {ok:true};}
  }
  const res=await fetch(path,{method:method||(body===undefined?"GET":"POST"),headers:body===undefined?{}:{"Content-Type":"application/json"},body:body===undefined?undefined:JSON.stringify(body)});
  const data=await res.json();if(!res.ok)throw Error(data.error||"Request failed");return data;
}
const requestedTask=Number(new URLSearchParams(location.search).get("task"))||null;
let timelineKey="",timelineRequest=0;
async function loadTimeline(id){
  const token=++timelineRequest;const panel=$("task-story");if(!panel)return;panel.hidden=false;
  try{const events=await api("/api/tasks/"+id+"/timeline");if(token!==timelineRequest)return;
    $("task-timeline").replaceChildren(...events.map(e=>{const li=document.createElement("li");li.textContent=new Date(e.at).toLocaleString()+" · "+e.stage+" · "+e.outcome;return li;}));
    $("timeline-status").textContent=events.length?"":"No recorded lifecycle transitions.";
    const last=events.at(-1);
    $("task-now").textContent=last?"Latest recorded transition · "+last.stage+" · "+last.outcome:"No current activity recorded.";
  }catch(e){if(token===timelineRequest)$("timeline-status").textContent="Timeline unavailable: "+e.message;}
}
let data,selected=null,globalLog=true,filter="all",taskSort="id",taskSortDirection=1,busy=false,notificationTimer, evidenceId=null, evidenceState="", integratingTask=null, integratingKind=null, stagedState={taskId:null,status:""};
function notice(message,error=false){const t=$("toast");t.textContent=message;t.classList.toggle("error",error);t.hidden=false;clearTimeout(notificationTimer);notificationTimer=setTimeout(()=>t.hidden=true,5000);}
function statusBadge(s,label){return '<span class="badge badge-'+esc(s.replaceAll(" ","-"))+'">'+esc(label||(s==="review"?"Needs review":s))+'</span>';}
function pendingSpecification(task){
  const spec=data.feature_specs?.[task.id];
  return task.status==="blocked" && Boolean(spec?.brief) && !spec.approved;
}
function remainingLabel(w){if(!w.reset_at)return "Reset unavailable";const diff=Math.max(0,Math.round(w.reset_at-Date.now()/1000));const days=Math.floor(diff/86400),hours=Math.floor(diff%86400/3600),mins=Math.floor(diff%3600/60);return "Reset in "+(days?days+"d ":"")+(hours?hours+"h ":"")+mins+"m";}
function blocked(t){return t.dependencies.some(id=>!data.tasks.some(x=>x.id===id&&x.status==="completed"));}
function render(){
  $("project").textContent=data.project;$("profile").textContent=data.profile;$("mode").textContent=preview?"Static preview":data.mode==="mock"?"Mock mode":"Live Codex";
  $("subtitle").textContent=preview?"Interactive dashboard preview — no backend or Codex calls":"Task orchestration and resource monitoring";
  $("footer-mode").textContent=data.mode==="mock"?"No AI usage in mock mode":"Live execution uses your Codex allowance";
  $("refresh").textContent="Updated "+new Date().toLocaleTimeString([],{hour:"2-digit",minute:"2-digit"});
  $("pause").textContent=data.paused?"Resume dispatch":"Pause dispatch";
  const halted=data.paused||data.dispatch.limit===0;
  $("dispatch-label").innerHTML='<i></i>'+esc(data.paused?"Dispatch paused":data.dispatch.limit===0?"Waiting for quota":data.dispatch.reason);$("dispatch-label").classList.toggle("halted",halted);
  const count=s=>data.tasks.filter(t=>t.status===s).length;
  $("running").textContent=count("running");$("running-sub").textContent=data.dispatch.limit+" dispatch slots · "+data.max_workers+" configured";
  $("queued").textContent=count("queued");$("queued-sub").textContent=data.tasks.filter(t=>t.status==="queued"&&blocked(t)).length+" waiting for dependencies";
  $("review").textContent=count("review")+data.tasks.filter(pendingSpecification).length;$("completed").textContent=count("completed");$("task-count").textContent=data.tasks.length+" tasks";
  const statusOrder=["blocked","failed","interrupted","review","running","queued","completed","cancelled"];
  const compare=(a,b)=>{
    let result=taskSort==="priority"?a.priority-b.priority:
      taskSort==="status"?(statusOrder.indexOf(a.status)+1||99)-(statusOrder.indexOf(b.status)+1||99):
      taskSort==="model"?String(a.model||"").localeCompare(String(b.model||"")):a.id-b.id;
    if(!result)result=a.id-b.id;
    return result*taskSortDirection;
  };
  const focusedRow=document.activeElement?.closest("#task-list tr[data-id]")?.dataset.id;
  $("task-list").innerHTML=[...data.tasks].sort(compare).filter(t=>filter==="all" || (filter==="issues"?["failed","blocked","interrupted"].includes(t.status)&&!pendingSpecification(t):
      filter==="review"?t.status==="review"||pendingSpecification(t):t.status===filter)).map(t=>
    '<tr data-id="'+t.id+'" tabindex="0" class="'+(selected===t.id?"selected":"")+'" aria-label="Inspect task '+esc(t.title)+'"><td><div class="task-name">'+esc(t.title)+'</div><div class="task-meta">#'+t.id+' · '+esc(t.role)+(blocked(t)&&t.status==="queued"?" · waiting on "+esc(t.dependencies.join(", ")):"")+'</div></td><td>'+statusBadge(pendingSpecification(t)?"review":data.task_quota_waits?.[t.id]?"waiting for quota":t.status,pendingSpecification(t)?"Spec review":undefined)+'</td><td><span class="model">'+esc(t.model||"—")+'</span></td><td class="priority-'+esc(priorities[t.priority]?.toLowerCase())+'">'+esc(priorities[t.priority]||"Normal")+'</td></tr>').join("");
  document.querySelectorAll(".tasks-panel th").forEach(th=>{
    const button=th.querySelector("[data-sort]");if(!button)return;
    const active=button.dataset.sort===taskSort;
    th.setAttribute("aria-sort",active?(taskSortDirection===1?"ascending":"descending"):"none");
    button.querySelector("span").textContent=active?(taskSortDirection===1?"↑":"↓"):"";
  });
  if(focusedRow)$("task-list").querySelector('tr[data-id="'+focusedRow+'"]')?.focus({preventScroll:true});
  $("empty").hidden=$("task-list").children.length>0;
  const q=data.quota;$("usage-source").textContent=q.source==="mock"?"Simulated quota; no tokens consumed":q.source==="magnitude-local"?"Magnitude · local model availability":q.source==="unknown"?"Quota unavailable":"Codex app-server · latest snapshot";
  $("quota-windows").innerHTML=q.windows.map(w=>'<div class="window"><div class="window-label"><span>'+esc(w.label)+'</span><strong>'+esc(w.remaining)+'%</strong></div><div class="track"><div class="fill '+(w.remaining<=10?"danger":w.remaining<=40?"warn":"")+'" style="width:'+Math.min(100,Math.max(0,Number(w.remaining)))+'%"></div></div><div class="reset-label">'+esc(remainingLabel(w))+'</div></div>').join("")||(q.source==="magnitude-local"?'<div class="empty">Local inference has no Codex account quota. One worker at a time.</div>':'<div class="empty">No usable quota windows.</div>');
  const wait=data.quota_wait;
  const reset=wait?.expected_reset_at?" · Expected reset: "+new Date(wait.expected_reset_at*1000).toLocaleString():" · Reset time unavailable";
  $("policy").textContent=(q.error?q.error+" · ":"")+(wait?"Waiting for quota: "+wait.reason+reset:data.dispatch.reason);$("policy").classList.toggle("warn",data.dispatch.limit===0||data.dispatch.conservative);
  $("worker-limit").textContent=data.paused?0:data.dispatch.limit;$("reserve").textContent=data.reserve_percent+"%";$("mock-controls").hidden=data.mode!=="mock";
  if(data.budget_settings&&!budgetDirty) fillBudget(data.budget_settings);
  $("budget-source").textContent=data.budget_overridden?"Saved in the factory database.":"Using configuration defaults.";
  renderDetail();
  window.ExcudeWorkflow?.render(data);
}
function renderLab(lab){
  const items=[["Manifest",lab.manifest],["Approval",lab.approval],["Evidence",lab.evidence],["Cleanup",lab.cleanup]];
  $("lab-caption").textContent=lab.source==="saved synthetic reports"?"Validated against current saved reports":"Synthetic preview snapshot";
  $("lab-status").innerHTML=items.map(([label,item])=>'<article class="lab-item"><div class="dt">'+esc(label)+'</div><strong>'+esc(item.status)+'</strong><p>'+esc(item.summary)+'</p>'+(item.id?'<code>'+esc(item.id)+'</code>':"")+'</article>').join("");
  $("lab-status").dataset.dispatchEnabled=String(lab.dispatch_enabled);
}
function dispatchReason(task){
  if(data.dispatch_reasons?.[task.id])return data.dispatch_reasons[task.id];
  const waiting=task.dependencies.filter(id=>!data.tasks.some(t=>t.id===id&&t.status==="completed"));
  if(waiting.length)return "Waiting for tasks "+waiting.map(id=>"#"+id).join(", ");
  if(data.dispatch.limit===0)return data.dispatch.reason;
  if(data.tasks.filter(t=>t.status==="running").length>=data.dispatch.limit)return "All worker slots are occupied";
  if(data.dispatch.priority_only&&task.priority<2)return "Quota policy permits high-priority tasks only";
  return "";
}
let decisionTask=null;
function renderDetail(){
  const t=data.tasks.find(x=>x.id===selected);
  if(!t){$("decision-panel").hidden=true;decisionTask=null;$("task-details").innerHTML='<div class="empty">Select a task in the queue.</div>';$("detail-caption").textContent="Select a task to inspect.";return;}
  const needsDecision=t.status==="blocked"&&(/NEEDS_HUMAN|needs a human decision/.test(t.summary||""));
  $("decision-panel").hidden=!needsDecision;
  if(decisionTask!==(needsDecision?t.id:null)){
    decisionTask=needsDecision?t.id:null;$("decision-input").value="";
  }
  $("review-evidence").hidden=!t.worktree;
  $("verification-panel").hidden=!t.worktree||!["blocked","review","failed","interrupted"].includes(t.status);
  $("rework-feedback").hidden=needsDecision||!["review","blocked","failed","interrupted"].includes(t.status);
  const timelineState=t.id+":"+t.status+":"+t.attempts;
  if(timelineKey!==timelineState || t.status==="running"){timelineKey=timelineState;void loadTimeline(t.id);}
  const stateKey=t.id+":"+t.status+":"+t.attempts+":"+(t.worktree||"");
  if(evidenceId!==t.id){
    evidenceId=t.id;$("feedback").value="";$("diff-status").textContent="";$("diff-patch").replaceChildren();
    $("handover-panel").hidden=false;
    $("document-content").textContent="Loading documents…";
    $("document-select").replaceChildren();
    $("document-round").replaceChildren();
  }
  if(evidenceState!==stateKey){
    evidenceState=stateKey;
    stagedState={taskId:null,status:""};
    void loadDocuments(t.id);
    if(t.worktree){void loadDiff(t.id);void loadVerifications(t.id);}
  }
  $("detail-caption").textContent="Task #"+t.id+" · "+t.role;
  const canContinue=(data.continuable_reviews||[]).includes(t.id);
  let dispatchExplanation=t.status==="queued"?dispatchReason(t):"";
  const taskWait=data.task_quota_waits?.[t.id];
  if(taskWait)dispatchExplanation="Waiting for quota: "+taskWait.reason+(taskWait.expected_reset_at?" · Expected reset: "+new Date(taskWait.expected_reset_at*1000).toLocaleString():" · Reset time unavailable");
  if(dispatchExplanation.includes("Conservation mode")){
    const window=[...(data.quota.windows||[])].sort((a,b)=>a.remaining-b.remaining)[0];
    if(window?.reset_at)dispatchExplanation+=" Next reported reset: "+new Date(window.reset_at*1000).toLocaleString()+".";
  }
  const checkpoint=t.status==="queued"&&(data.approval_roles||[]).includes(t.role);
  const stagedPassed=stagedState.taskId===t.id&&stagedState.status==="staged_verified";
  const stagedConflict=stagedState.taskId===t.id&&stagedState.status==="staged_conflict";
  const liveReviewButtons=stagedConflict?'<button data-action="retry" class="primary">Ask agent to resolve conflicts</button><button data-action="approve" class="secondary">Recheck merge</button>':stagedPassed?'<button data-action="integrate_verified" class="primary">Integrate verified tree</button><button data-action="approve" class="secondary">Re-run staged verification</button>':'<button data-action="approve" class="primary">Run staged verification</button><button data-action="integrate_verified" class="secondary">Integrate verified tree</button>';
  const spec = data.feature_specs?.[t.id];
  const awaitingSpec = pendingSpecification(t);
  if(awaitingSpec){
    $("verification-panel").hidden=true;
    $("rework-feedback").hidden=false;
  }
  const objectiveId = data.objective_tasks?.[t.id];
  if (objectiveId) {
    $("verification-panel").hidden = true;
    $("rework-feedback").hidden = true;
  }
  const specButtons='<button data-action="approve_spec" class="primary">Approve specification</button><button data-action="revise_spec" class="secondary">Revise specification</button><button data-action="cancel" class="secondary">Cancel</button>';
  const buttons=objectiveId?"":awaitingSpec?specButtons:checkpoint?'<button data-action="checkpoint" class="primary">Record approval</button><button data-action="cancel" class="secondary">Cancel</button>':needsDecision?'<button data-action="decision" class="primary">Provide decision</button><button data-action="cancel" class="secondary">Cancel</button>':t.status==="review"?(data.mode==="codex"?liveReviewButtons:'<button data-action="approve" class="primary">Approve simulated result</button>')+(stagedConflict?'':'<button data-action="retry" class="secondary">Request rework</button>')+'<button data-action="cancel" class="secondary">Cancel</button>':canContinue?'<button data-action="continue_review" class="primary">Continue review loop</button><button data-action="cancel" class="secondary">Cancel</button>':["blocked","failed","interrupted"].includes(t.status)?'<button data-action="retry" class="primary">Retry after inspection</button><button data-action="cancel" class="secondary">Cancel</button>':t.status==="queued"?'<button data-action="dispatch" class="primary">Dispatch this task</button><button data-action="cancel" class="secondary">Cancel queued task</button>':"";
  $("task-details").innerHTML='<div class="detail-top"><h3>'+esc(t.title)+'</h3>'+statusBadge(awaitingSpec?"review":t.status,awaitingSpec?"Spec review":undefined)+'</div><div class="detail-grid">'+
    [["Role",t.role],["Model",t.model||"Not assigned"],["Attempts",t.attempts],["Dependencies",t.dependencies.join(", ")||"None"],["Branch",t.branch||"—"],["Thread",t.thread_id||"—"],["Worktree",t.worktree||"—"]].map(([k,v])=>'<div><div class="dt">'+esc(k)+'</div><div class="dd">'+esc(v)+'</div></div>').join("")+
    '</div><div class="dt">Objective</div><p class="detail-text">'+esc(t.objective)+'</p><div class="dt">Acceptance criteria</div><p class="detail-text">'+esc(t.acceptance)+'</p>'+(t.summary?'<div class="dt">Latest result</div><div id="worker-summary" class="markdown-body"></div>':"")+
    (awaitingSpec?'<h4>Proposed specification v'+esc(spec.revision)+'</h4><div id="feature-spec" class="markdown-body"></div>':"")+
    (objectiveId?'<p class="dispatch-explanation">Managed by objective #'+esc(objectiveId)+'.</p>':"")+
    (dispatchExplanation?'<p class="dispatch-explanation">'+esc(dispatchExplanation)+'</p>':"")+
    (stagedConflict&&t.status==="review"?'<p class="dispatch-explanation">Main is unchanged. Ask the agent to resolve the conflicts in the task worktree, then verify again.</p>':"")+
    (t.status==="review"&&data.mode==="codex"?'<p class="dispatch-explanation">Staged verification runs host checks and leaves this task in review. Integration is a separate action that rechecks the verified tree.</p>':"")+
    '<div class="detail-actions">'+buttons+'</div>';
  if(t.summary)ExcudeRender.markdown($("worker-summary"),t.summary);
  if(awaitingSpec)ExcudeRender.markdown($("feature-spec"),spec.brief);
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
  $("integration-progress").textContent=integratingTask===null?"":integratingKind==="approve"?"Verifying staged changes for task #"+integratingTask+" · main remains unchanged…":"Integrating verified tree for task #"+integratingTask+" into main…";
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
  if(!["approve","integrate_verified","retry","cancel","dispatch","decision","continue_review","approve_spec","revise_spec"].includes(action))return;
  $("task-details").querySelector('[data-action="'+action+'"]')?.click();
};
// Resolve local references in the task viewer instead of navigating the browser.
let linkedTaskId=null, linkedHistory=[], linkedRequest=0;
function localFileReference(href){
  let raw=href, fragment="";
  // Markdown generators sometimes emit absolute links to the dashboard origin.
  try {
    if(/^https?:\/\//i.test(raw)){
      const url=new URL(raw);
      if(url.origin!==window.location.origin)return null;
      raw=url.pathname+url.search+url.hash;
    } else if(/^[a-z][a-z0-9+.-]*:/i.test(raw)||raw.startsWith("//"))return null;
    const hash=raw.indexOf("#");
    if(hash>=0){fragment=decodeURIComponent(raw.slice(hash+1));raw=raw.slice(0,hash);}
    raw=decodeURIComponent(raw.split("?")[0]);
  }catch{return null;}
  let line=0,end=0;
  const suffix=raw.match(/:(\d+)(?::\d+)?(?:-(\d+))?$/);
  if(suffix){line=Number(suffix[1]);end=Number(suffix[2]||line);raw=raw.slice(0,-suffix[0].length);}
  const anchor=fragment.match(/^L(\d+)(?:-L?(\d+))?$/i);
  if(anchor){line=Number(anchor[1]);end=Number(anchor[2]||line);}
  if(!/\.(md|rs|py|js|cjs|mjs|ts|tsx|jsx|c|h|cpp|hpp|go|java|swift|sh|toml|json|yaml|yml|css|html)$/i.test(raw))return null;
  if(!Number.isSafeInteger(line)||line<1){line=0;end=0;}
  return {path:raw,line,end:Number.isSafeInteger(end)&&end>=line?end:line,fragment:anchor?"":fragment};
}
function renderLinkedDocument(documentData){
  const {path,content,kind,line,end,fragment}=documentData;
  const article=$("linked-document"), markdown=kind==="markdown";
  $("document-dialog-path").textContent=path+(line?":"+line:"");
  $("document-view-controls").hidden=!markdown;
  $("document-rendered").hidden=!markdown;
  function showSource(){
    const row=ExcudeRender.source(article,content,line,end);
    if(row)row.scrollIntoView?.({block:"center"});
    $("document-source").setAttribute("aria-pressed","true");
    $("document-rendered").setAttribute("aria-pressed","false");
  }
  function showMarkdown(){
    article.className="markdown-body";
    ExcudeRender.markdown(article,content,line,end);
    article.querySelector(".markdown-line-marker")?.scrollIntoView?.({block:"center"});
    $("document-source").setAttribute("aria-pressed","false");
    $("document-rendered").setAttribute("aria-pressed","true");
    if(fragment){
      const slug=s=>s.toLowerCase().trim().replace(/[^\p{L}\p{N} _-]/gu,"").replace(/\s+/g,"-");
      [...article.querySelectorAll("h1,h2,h3,h4,h5,h6")].find(h=>slug(h.textContent)===fragment)?.scrollIntoView?.();
    }
  }
  $("document-source").onclick=showSource;
  $("document-rendered").onclick=showMarkdown;
  $("document-dialog").scrollTop=0;
  if(!markdown)showSource();else showMarkdown();
  const details=$("linked-diff-details");
  details.hidden=false;
  details.open=!!line&&!!documentData.patch;
  $("linked-diff-status").textContent=!documentData.diff_available?"Git comparison unavailable.":documentData.patch?"Compared with the task's merge base with main.":"No changes in this file against the task merge base.";
  if(documentData.patch)ExcudeRender.patch($("linked-diff"),documentData.patch,documentData.truncated);
  else $("linked-diff").replaceChildren();
  $("document-back").hidden=linkedHistory.length<2;
}
async function openLinkedDocument(taskId,reference,from){
  const dialog=$("document-dialog"), request=++linkedRequest;
  if(!dialog.open){
    linkedTaskId=taskId;linkedHistory=[];
    dialog.showModal();
  }
  $("document-dialog-path").textContent=reference.path;
  $("linked-document").className="markdown-body";
  $("linked-document").textContent="Loading document…";
  $("document-view-controls").hidden=true;
  $("linked-diff-details").hidden=true;
  try{
    const params=new URLSearchParams({path:reference.path});
    if(from)params.set("from",from);
    const result=await api("/api/tasks/"+taskId+"/file?"+params.toString());
    if(!dialog.open||linkedTaskId!==taskId||request!==linkedRequest)return;
    const entry={...result,line:reference.line,end:reference.end,fragment:reference.fragment};
    linkedHistory.push(entry);
    renderLinkedDocument(entry);
  }catch(error){
    if(dialog.open&&request===linkedRequest)$("linked-document").textContent="Could not open document. "+error.message;
  }
}
document.addEventListener("click",event=>{
  const link=event.target.closest("a");
  if(!link||!link.closest(".markdown-body")||event.button!==0||event.metaKey||event.ctrlKey||event.shiftKey||event.altKey)return;
  const href=link.getAttribute("href")||"";
  if(href.startsWith("#")){
    const anchor=href.match(/^#L(\d+)(?:-L?(\d+))?$/i);
    const current=linkedHistory.at(-1);
    if(anchor&&link.closest("#document-dialog")&&current&&linkedTaskId!==null){
      event.preventDefault();
      void openLinkedDocument(linkedTaskId,{path:current.path,line:Number(anchor[1]),end:Number(anchor[2]||anchor[1]),fragment:""});
    }else link.removeAttribute("target");
    return;
  }
  const reference=localFileReference(href);
  const taskId=link.closest("#document-dialog")?linkedTaskId:selected;
  if(!reference||taskId===null)return;
  event.preventDefault();
  const from=link.closest("#document-dialog")?linkedHistory.at(-1)?.path:undefined;
  void openLinkedDocument(taskId,reference,from);
});
$("close-document").onclick=()=>$("document-dialog").close();
$("document-dialog").addEventListener("close",()=>{linkedTaskId=null;linkedHistory=[];linkedRequest++;});
$("document-back").onclick=()=>{
  if(linkedHistory.length>1){linkedRequest++;linkedHistory.pop();renderLinkedDocument(linkedHistory.at(-1));}
};
function roundLabel(run,index){
  if(run.id==="current")return "Current evidence";
  const round=run.round??(documentRuns.length-index);
  return "Round "+round+(index===0?" · Latest":"");
}
function showRun(runId,previousDocument=""){
  const run=documentRuns.find(r=>r.id===runId);
  const select=$("document-select"),tabs=$("document-tabs");
  select.replaceChildren();tabs.replaceChildren();
  if(!run)return;
  const docs=[...run.documents].sort((a,b)=>(a.name==="handover.md"?-1:0)-(b.name==="handover.md"?-1:0));
  for(const doc of docs){
    const option=document.createElement("option");
    option.value=run.id+":"+doc.name;option.textContent=doc.title;select.append(option);
    const button=document.createElement("button");
    button.type="button";button.className="secondary small";
    button.textContent=doc.title;button.dataset.key=option.value;
    button.onclick=()=>{select.value=option.value;showDocument(option.value);};tabs.append(button);
  }
  if(docs.some(d=>d.name===previousDocument))select.value=run.id+":"+previousDocument;
  if(select.value)showDocument(select.value);
}
async function loadDocuments(id){
  try{
    const result=await api("/api/tasks/"+id+"/documents");
    if(evidenceId!==id)return;
    const rounds=$("document-round"),previousRound=rounds.value,previousDoc=$("document-select").value.split(":")[1];
    documentRuns=result.runs;
    rounds.replaceChildren();
    documentRuns.forEach((run,index)=>{
      const option=document.createElement("option");
      option.value=run.id;option.textContent=roundLabel(run,index);rounds.append(option);
    });
    if(documentRuns.some(r=>r.id===previousRound))rounds.value=previousRound;
    showRun(rounds.value,previousDoc);
    if(!documentRuns.length)$("document-content").textContent="No documents recorded.";
  }catch(error){if(evidenceId===id)$("document-content").textContent=error.message;}
}
$("document-round").onchange=e=>showRun(e.target.value,$("document-select").value.split(":")[1]);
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
let verifyingTask=null;
async function loadVerifications(id){
  try{
    const result=await api("/api/tasks/"+id+"/verifications");
    if(selected!==id)return;
    const runs=result.runs||[];
    const latestStage=runs.find(run=>run.status.startsWith("staged_"));
    const legacyConflict=latestStage?.status==="staged_failed"&&/CONFLICT|unresolved conflict markers/.test(latestStage.report||"");
    stagedState={taskId:id,status:legacyConflict?"staged_conflict":latestStage?.status||""};
    $("verification-results").innerHTML=runs.map(run=>{
      const source=run.status.startsWith("staged_")?"Staged integration":run.fingerprint===result.current_fingerprint?"Current source":"Older source";
      return '<div class="verification-result"><strong>'+esc(run.status)+'</strong> · '+esc(source)+' · '+esc(messageTime(run.created_at))+'<p>'+esc(run.report)+'</p></div>';
    }).join("")||'<p class="board-help">No host verification recorded.</p>';
    if(data)renderDetail();
  }catch(error){if(selected===id)$("verification-results").textContent=error.message;}
}
$("run-verification").onclick=async()=>{
  const id=selected;
  if(id===null||verifyingTask!==null)return;
  if(!confirm("Run this task's configured gates on the host? Project scripts will execute in a disposable checkout and may install dependencies."))return;
  verifyingTask=id;$("run-verification").disabled=true;
  $("verification-results").textContent="Running host checks…";
  try{
    await api("/api/tasks/"+id+"/verifications",{confirm:true});
    if(selected===id)await loadVerifications(id);
  }catch(error){if(selected===id)$("verification-results").textContent=error.message;}
  finally{verifyingTask=null;$("run-verification").disabled=false;}
};
let boardTask=null, boardSignature="", boardRequest=0, activityView="events";
function showActivityView(view){
  activityView=view;
  $("events").hidden=view!=="events";
  $("message-board").hidden=view!=="messages"||selected===null;
  $("show-global").hidden=view!=="events";
  $("activity-tab").setAttribute("aria-pressed",String(view==="events"));
  $("messages-tab").setAttribute("aria-pressed",String(view==="messages"));
  $("log-caption").textContent=view==="messages"?(selected===null?"Select a task":"Task #"+selected+" messages"):(globalLog||selected===null?"Most recent factory events":"Task #"+selected+" events");
}
$("activity-tab").onclick=()=>showActivityView("events");
$("messages-tab").onclick=()=>{showActivityView("messages");void loadBoard();};
function reviewMessage(body){
  try{
    const value=JSON.parse(body);
    if(value && typeof value.verdict==="string" && Array.isArray(value.findings))
      return {verdict:value.verdict,findings:value.findings.filter(f=>typeof f==="string")};
  }catch{}
  return null;
}
function messagePreview(body){
  return String(body).split("\n")
    .filter(line=>line.trim()&&!/^\s*(?:#{1,6}\s|`{3}|[-*_]{3,}\s*$)/.test(line))
    .join(" ").replace(/^\s*[-*+]\s+/,"").replace(/\*\*|__|`/g,"")
    .replace(/\[([^\]]+)\]\([^)]+\)/g,"$1").replace(/\s+/g," ").trim();
}
function messageTime(value){
  const date=new Date(value);
  if(Number.isNaN(date.getTime()))return "";
  return date.toLocaleDateString()===new Date().toLocaleDateString()
    ?date.toLocaleTimeString([],{hour:"2-digit",minute:"2-digit"})
    :date.toLocaleDateString([],{month:"short",day:"numeric"})+" "+date.toLocaleTimeString([],{hour:"2-digit",minute:"2-digit"});
}
const boardDrafts=new Map();
async function loadBoard(){
  const id=selected;
  showActivityView(activityView);
  if(id===null)return;
  if(boardTask!==id){
    if(boardTask!==null)boardDrafts.set(boardTask,{body:$("message-body").value,kind:$("message-kind").value});
    boardTask=id;boardSignature="";
    const draft=boardDrafts.get(id);
    $("message-body").value=draft?.body||"";$("message-kind").value=draft?.kind||"note";
    $("message-composer").open=Boolean(draft?.body);
    $("message-thread").textContent="Loading messages…";
  }
  const request=++boardRequest;
  try{
    const messages=await api("/api/tasks/"+id+"/messages");
    if(selected!==id||request!==boardRequest)return;
    const signature=JSON.stringify(messages);
    if(signature===boardSignature)return;
    boardSignature=signature;
    const expanded=new Set([...$("message-thread").querySelectorAll("details[open]")].map(d=>d.dataset.id));
    const ordered=[...messages].reverse();
    $("message-thread").innerHTML=ordered.map(m=>{
      const review=reviewMessage(m.body);
      const preview=review?(review.findings[0]||"No findings reported."):messagePreview(m.body);
      const author=m.author==="human"?"You":String(m.author).replace(/^./,c=>c.toUpperCase());
      const verdict=review?'<span class="message-verdict verdict-'+esc(["pass","changes","blocked"].includes(review.verdict)?review.verdict:"unknown")+'">'+esc(review.verdict)+'</span>':"";
      return '<details class="board-message" data-id="'+esc(m.id)+'" '+(expanded.has(String(m.id))?"open":"")+'><summary><span class="message-meta"><strong>'+esc(author)+'</strong><span class="message-kind">'+esc(m.kind)+'</span>'+verdict+'<time datetime="'+esc(m.created_at)+'">'+esc(messageTime(m.created_at))+'</time></span><span class="board-preview">'+esc(preview.length>160?preview.slice(0,160)+"…":preview)+'</span></summary><div class="board-body markdown-body"></div></details>';
    }).join("")||'<p class="empty">No messages yet. Start a discussion below.</p>';
    $("message-thread").querySelectorAll(".board-message").forEach((card,index)=>{
      const message=ordered[index],body=card.querySelector(".board-body"),review=reviewMessage(message.body);
      if(review){
        const heading=document.createElement("p");heading.textContent="Review verdict · "+review.verdict;body.append(heading);
        if(review.findings.length){
          const list=document.createElement("ul");
          for(const finding of review.findings){const item=document.createElement("li");item.textContent=finding;list.append(item);}
          body.append(list);
        }
      }else ExcudeRender.markdown(body,message.body);
    });
  }catch(error){if(selected===id&&request===boardRequest)$("message-thread").textContent="Could not load messages: "+error.message;}
}
$("message-form").onsubmit=async e=>{
  e.preventDefault();const id=selected,body=$("message-body").value.trim(),kind=$("message-kind").value;
  if(id===null||!body)return;
  const button=e.target.querySelector("button");button.disabled=true;
  try{
    await api("/api/tasks/"+id+"/messages",{kind,body});
    if(selected===id&&$("message-body").value.trim()===body){
      $("message-body").value="";$("message-composer").open=false;
    }
    boardDrafts.delete(id);
    await loadBoard();notice("Message posted");
  }catch(error){notice(error.message,true);}finally{button.disabled=false;}
};
let visibleEvents=new Map();
$("events").onclick=e=>{
  const button=e.target.closest("[data-event-command]");if(!button)return;
  const event=visibleEvents.get(button.dataset.eventCommand);if(!event?.detail)return;
  $("command-caption").textContent=(event.task_id?"Task #"+event.task_id+" · ":"")+event.message;
  $("command-content").textContent=event.detail;
  $("command-dialog").showModal();
};
$("close-command").onclick=()=>$("command-dialog").close();
async function renderEvents(){
  if(activityView==="events")$("log-caption").textContent=globalLog||selected===null?"Most recent factory events":"Task #"+selected+" events";
  const events=globalLog||selected===null?data.events:await api("/api/tasks/"+selected+"/events");
  visibleEvents=new Map(events.map(e=>[String(e.id),e]));
  $("events").innerHTML=events.map(e=>'<div class="event"><time datetime="'+esc(e.created_at)+'">'+esc(new Date(e.created_at).toLocaleTimeString([],{hour:"2-digit",minute:"2-digit"}))+'</time><div>'+(e.task_id?'<strong>Task #'+esc(e.task_id)+'</strong>':"<strong>Factory</strong>")+'<p>'+esc(e.message)+'</p>'+(e.detail?'<button type="button" class="secondary small" data-event-command="'+esc(e.id)+'">View command</button>':"")+'</div></div>').join("")||'<div class="empty">No events yet.</div>';
}
async function refresh(){if(busy)return;busy=true;try{const results=await Promise.all([api("/api/dashboard"),api("/api/lab/dashboard")]);data=results[0];renderLab(results[1]);if(selected===null&&data.tasks.length)selected=data.tasks.find(t=>t.id===requestedTask)?.id??data.tasks.find(t=>t.status==="review")?.id??data.tasks[0].id;render();await Promise.all([renderEvents(),loadBoard()]);}catch(e){notice(e.message,true);}finally{busy=false;}}
async function mutate(path,body){try{const result=await api(path,body);await refresh();return result;}catch(e){notice(e.message,true);throw e;}}
$("pause").onclick=()=>{if(data)mutate("/api/control",{paused:!data.paused}).catch(()=>{});};
function updateTaskForm(){
  const kind=$("task-form").elements.kind.value;
  const feature=kind==="objective";
  const multiObjective=kind==="multi-objective";
  const roles=feature?data.feature_roles:data.roles;
  const roleSelect=$("role"), previousRole=roleSelect.value;
  roleSelect.replaceChildren(...roles.map(role=>new Option(role,role)));
  if(roles.includes(previousRole))roleSelect.value=previousRole;
  $("task-dialog-title").textContent=multiObjective?"Objectives":feature?"Feature objective":"New task";
  $("task-dialog-description").textContent=multiObjective?"Import a task graph or inspect objective execution.":feature?"Excude drafts a spec for your approval, then builds and reviews the change.":"Queue a bounded task with explicit completion criteria.";
  $("task-fields").hidden=multiObjective;
  $("multi-objective-actions").hidden=!multiObjective;
  $("feature-objective-actions").hidden=!feature;
  $("objective-label").textContent=feature?"What should Excude build?":"Task instructions";
  $("task-dependencies").hidden=feature;
  $("dependencies").disabled=feature;
  $("acceptance").required=!feature;
  $("acceptance-label").textContent=feature?"Acceptance criteria (optional)":"Acceptance criteria";
  $("queue-task").textContent=feature?"Draft specification":"Queue task";
  $("form-error").textContent="";
}
$("new-task").onclick=()=>{
  if(!data)return;
  $("task-form").reset();
  const unavailable=!data.feature_roles?.length;
  $("objective-kind").disabled=unavailable;
  $("objective-unavailable").hidden=!unavailable;
  $("objective-workspace").hidden=true;
  $("feature-progress-view").hidden=true;
  $("task-dialog").classList.remove("workspace-open");
  updateTaskForm();
  $("task-dialog").showModal();
};
$("task-kind").onchange=updateTaskForm;
$("cancel-objectives").onclick=()=>{
  $("task-form").elements.kind.value="task";
  updateTaskForm();
};
$("close-dialog").onclick=$("cancel-dialog").onclick=()=>$("task-dialog").close();
$("task-form").onsubmit=async e=>{
  e.preventDefault();const f=new FormData(e.target),feature=f.get("kind")==="objective";
  if(f.get("kind")==="multi-objective")return;
  const raw=String(f.get("dependencies")??"").trim();
  const dependencies=raw?raw.split(",").map(s=>Number(s.trim())):[];
  if(dependencies.some(n=>!Number.isSafeInteger(n)||n<=0)){$("form-error").textContent="Dependencies must be positive task IDs.";return;}
  const submit=e.target.querySelector("[type=submit]");submit.disabled=true;
  try{const r=await api(feature?"/api/features":"/api/tasks",{title:f.get("title"),role:f.get("role"),priority:Number(f.get("priority")),objective:f.get("objective"),acceptance:f.get("acceptance"),dependencies:[...new Set(dependencies)]});selected=r.id;globalLog=false;filter="all";$("filters").querySelectorAll("button").forEach(b=>b.classList.toggle("active",b.dataset.filter==="all"));$("task-dialog").close();await refresh();notice(feature?"Objective queued for specification":"Task queued");}catch(err){$("form-error").textContent=err.message;}finally{submit.disabled=false;}
};
$("task-list").closest(".tasks-panel").querySelector("thead").onclick=e=>{const button=e.target.closest("[data-sort]");if(!button)return;const next=button.dataset.sort;if(taskSort===next)taskSortDirection*=-1;else{taskSort=next;taskSortDirection=next==="priority"?-1:1;}document.querySelector(".tasks-table-wrap").scrollTop=0;if(data)render();};
$("filters").onclick=e=>{const b=e.target.closest("[data-filter]");if(!b)return;filter=b.dataset.filter;$("filters").querySelectorAll("button").forEach(x=>x.classList.toggle("active",x===b));if(data)render();};
function selectRow(row){if(!row)return;selected=Number(row.dataset.id);globalLog=false;render();void loadBoard();renderEvents().catch(e=>notice(e.message,true));}
$("task-list").onclick=e=>selectRow(e.target.closest("tr[data-id]"));
$("task-list").onkeydown=e=>{if(e.key==="Enter"||e.key===" "){e.preventDefault();selectRow(e.target.closest("tr[data-id]"));}};
$("task-details").onclick=async e=>{const b=e.target.closest("[data-action]");if(!b||selected===null)return;const action=b.dataset.action;
  if(action==="decision"){$("decision-input").focus();return;}
  if(action==="approve_spec"||action==="revise_spec"){
    const id=selected, spec_revision=data.feature_specs?.[id]?.revision;
    const feedback=action==="revise_spec"?$("feedback").value.trim():undefined;
    if(action==="revise_spec"&&!feedback){notice("Enter feedback in Rework instructions.",true);$("feedback").focus();return;}
    b.disabled=true;
    try{await mutate("/api/tasks/"+id+"/action",{action,spec_revision,feedback});$("feedback").value="";notice(action==="approve_spec"?"Specification approved. Build queued.":"Specification revision queued.");}
    catch{}finally{b.disabled=false;}
    return;
  }
  if(action==="checkpoint"){
    const feedback=prompt("Record your decision and the evidence reviewed. Approval may unblock dependent tasks.");
    if(!feedback?.trim())return;
    try{await mutate("/api/tasks/"+selected+"/action",{action:"approve",feedback});notice("Checkpoint recorded");}catch{}
    return;
  }
  if(data.mode==="codex"&&action==="continue_review"&&!confirm("Queue another review round using the remaining model tier? It may start immediately and consume Codex allowance."))return;
  if(data.mode==="codex"&&action==="dispatch"&&!confirm("Dispatch only this task now? It will use Codex allowance. The queue's pause setting stays unchanged."))return;
  if(data.mode==="codex"&&action==="retry"&&!confirm("Confirm no old worker is still running and inspect the existing worktree before retrying."))return;
  if(data.mode==="codex"&&action==="approve"&&!confirm("Run configured host gates on a staged merge? Main will remain unchanged."))return;
  if(data.mode==="codex"&&action==="integrate_verified"&&!confirm("Integrate the currently verified tree into main and remove the task worktree?"))return;
  const id=selected;
  if(data.mode==="codex"&&["approve","integrate_verified"].includes(action)){integratingTask=id;integratingKind=action;renderDetail();}
  b.disabled=true;try{
    const result=await mutate("/api/tasks/"+id+"/action",{action,feedback:action==="retry"?$("feedback").value:undefined});
    if(action==="approve"&&result.integration_ready){await loadVerifications(id);notice("Staged verification passed. Review the result, then integrate the verified tree.");}
    else if(action==="integrate_verified")notice("Task integrated and completed.");
    else notice(action==="dispatch"?"Task dispatched":"Task updated");
  }catch{if(action==="approve")await loadVerifications(id);}finally{integratingTask=null;integratingKind=null;b.disabled=false;if(data)renderDetail();}
};
$("decision-form").onsubmit=async e=>{
  e.preventDefault();const id=decisionTask,feedback=$("decision-input").value.trim();
  if(id===null||!feedback)return;
  const button=e.target.querySelector("button");button.disabled=true;
  try{await mutate("/api/tasks/"+id+"/action",{action:"resolve_decision",feedback});notice("Decision recorded and task queued");}
  catch{}finally{button.disabled=false;}
};
$("show-global").onclick=()=>{globalLog=true;if(data)renderEvents().catch(e=>notice(e.message,true));};
$("mock-range").oninput=()=>{$("mock-value").textContent=$("mock-range").value+"%";};
$("mock-apply").onclick=()=>mutate("/api/mock/quota",{remaining:Number($("mock-range").value)}).catch(()=>{});
let budgetDirty=false;
function fillBudget(settings){
  const form=$("budget-form");
  for(const [key,value] of Object.entries(settings)){
    const field=form.elements.namedItem(key);if(field)field.value=value;
  }
}
function showUsageTab(budget){
  $("usage-overview").hidden=budget;$("budget-panel").hidden=!budget;
  $("usage-tab").setAttribute("aria-pressed",String(!budget));
  $("budget-tab").setAttribute("aria-pressed",String(budget));
}
$("usage-tab").onclick=()=>showUsageTab(false);
$("budget-tab").onclick=()=>showUsageTab(true);
$("budget-form").oninput=()=>{budgetDirty=true;};
$("budget-form").onsubmit=async e=>{
  e.preventDefault();const form=e.target, settings=Object.fromEntries([...new FormData(form)].map(([k,v])=>[k,Number(v)]));
  const button=form.querySelector('[type="submit"]');button.disabled=true;
  try{
    await mutate("/api/budget",settings);budgetDirty=false;$("budget-error").textContent="";
    if(data?.budget_settings)fillBudget(data.budget_settings);
    notice("Dispatch budget saved");
  }catch(error){$("budget-error").textContent=error.message;}finally{button.disabled=false;}
};
$("reset-budget").onclick=async()=>{
  try{
    await mutate("/api/budget/reset",{});budgetDirty=false;$("budget-error").textContent="";
    if(data?.budget_settings)fillBudget(data.budget_settings);
    notice("Configured budget restored");
  }catch(error){$("budget-error").textContent=error.message;}
};
let lessonItems=[], editingLesson=null;
const lessonFields=["title","role","task_id","expected","actual","cause","next_time","evidence","confidence","status"];
function renderLessons(){
  const query=$("lesson-search").value.trim().toLowerCase(), status=$("lesson-filter").value;
  const items=lessonItems.filter(l=>(status==="all"||l.status===status)&&lessonFields.some(k=>String(l[k]??"").toLowerCase().includes(query)));
  const list=$("lesson-list");list.replaceChildren();
  if(!items.length){list.textContent="No matching lessons yet.";return;}
  for(const l of items){
    const card=document.createElement("article");card.className="lesson-card";
    const heading=document.createElement("h3");heading.textContent="#"+l.id+" · "+l.title;card.append(heading);
    const meta=document.createElement("p");meta.className="board-help";meta.textContent=l.status+" · "+l.confidence+" · "+l.role+(l.task_id?" · Task #"+l.task_id:"")+" · Used "+(l.uses||0)+" times · "+(l.helpful||0)+" helpful / "+(l.unhelpful||0)+" unhelpful";card.append(meta);
    const details=document.createElement("details"), summary=document.createElement("summary");summary.textContent="Read lesson";details.append(summary);
    for(const [key,label] of [["expected","Expected"],["actual","Actual"],["cause","Cause"],["next_time","Next time"],["evidence","Evidence"]]){
      const p=document.createElement("p"), strong=document.createElement("strong");strong.textContent=label+": ";p.append(strong,document.createTextNode(l[key]));details.append(p);
    }
    card.append(details);
    const actions=document.createElement("div");actions.className="lesson-actions";
    const edit=document.createElement("button");edit.className="secondary small";edit.textContent="Edit";edit.onclick=()=>editLesson(l);actions.append(edit);
    for(const [label,helpful] of [["Helpful",true],["Unhelpful",false]]){
      const vote=document.createElement("button");vote.className="secondary small";vote.textContent=label;
      vote.onclick=async()=>{vote.disabled=true;try{await api("/api/lessons/"+l.id+"/feedback",{helpful});await loadLessons();notice("Feedback recorded");}catch(e){notice(e.message,true);vote.disabled=false;}};
      actions.append(vote);
    }
    if(l.task_id){const task=document.createElement("button");task.className="secondary small";task.textContent="View task";task.onclick=()=>{
      $("lessons-dialog").close();selected=l.task_id;globalLog=false;render();void loadBoard();renderEvents().catch(e=>notice(e.message,true));
    };actions.append(task);}
    card.append(actions);list.append(card);
  }
}
async function loadLessons(){
  try{lessonItems=(await api("/api/lessons")).lessons;renderLessons();}
  catch(e){$("lesson-list").textContent=e.message;}
}
function editLesson(lesson=null){
  editingLesson=lesson?.id??null;
  const form=$("lesson-form");form.reset();
  for(const key of lessonFields)if(lesson)form.elements.namedItem(key).value=lesson[key]??"";
  if(!lesson){form.elements.namedItem("status").value="active";form.elements.namedItem("role").value="general";}
  $("lesson-form-title").textContent=lesson?"Edit lesson #"+lesson.id:"Add lesson";
  $("lesson-error").textContent="";form.hidden=false;form.scrollIntoView({block:"nearest"});
}
$("open-lessons").onclick=()=>{$("lesson-form").hidden=true;$("lesson-search").value="";$("lesson-filter").value="all";$("lessons-dialog").showModal();void loadLessons();};
$("close-lessons").onclick=()=>$("lessons-dialog").close();
$("new-lesson").onclick=()=>editLesson();
$("cancel-lesson").onclick=()=>{$("lesson-form").hidden=true;};
$("lesson-search").oninput=$("lesson-filter").onchange=renderLessons;
$("lesson-form").onsubmit=async e=>{
  e.preventDefault();
  const form=e.target, values=new FormData(form), input=Object.fromEntries(lessonFields.map(k=>[k,String(values.get(k)??"").trim()]));
  input.task_id=input.task_id?Number(input.task_id):null;
  const button=form.querySelector("[type=submit]");button.disabled=true;
  try{
    await api(editingLesson===null?"/api/lessons":"/api/lessons/"+editingLesson,input,editingLesson===null?"POST":"PATCH");
    form.hidden=true;await loadLessons();notice("Lesson saved");
  }catch(error){$("lesson-error").textContent=error.message;}finally{button.disabled=false;}
};
// Native dialogs retarget backdrop clicks to the dialog element. Require the
// press and release to be outside so dragging out of a dialog stays safe.
for(const dialog of document.querySelectorAll("dialog")){
  let pressedOutside=false;
  const outside=event=>{
    if(event.target!==dialog)return false;
    const rect=dialog.getBoundingClientRect();
    return event.clientX<rect.left||event.clientX>rect.right||
      event.clientY<rect.top||event.clientY>rect.bottom;
  };
  dialog.addEventListener("pointerdown",event=>{
    pressedOutside=event.button===0&&outside(event);
  });
  dialog.addEventListener("pointercancel",()=>{pressedOutside=false;});
  dialog.addEventListener("click",event=>{
    const dismiss=pressedOutside&&event.button===0&&outside(event);
    pressedOutside=false;
    if(dismiss&&dialog.open)dialog.close();
  });
  dialog.addEventListener("close",()=>{pressedOutside=false;});
}
refresh();setInterval(refresh,1500);
