'use strict';
(() => {
  const $=id=>document.getElementById(id);let view=null;
  const cell=(tr,t,cls)=>{const td=document.createElement('td');td.textContent=t;if(cls)td.className=cls;tr.append(td);return td;};
  const mcpText=l=>l.length?l.map(s=>`${s.name} (${s.kind}${s.target?' · '+s.target:''}${s.has_env?' · has secrets, hidden':''})`).join(', '):'none';
  let noteTimer=null;
  function note(t){$('int-note').textContent=t;clearTimeout(noteTimer);noteTimer=setTimeout(()=>{$('int-note').textContent='';},3000);}
  function draw(){
    const body=$('cc-body');body.replaceChildren();if(!view)return;
    const q=$('cc-filter').value.trim().toLowerCase();
    for(const p of view.projects.filter(p=>!q||p.path.toLowerCase().includes(q))){
      const tr=document.createElement('tr');cell(tr,p.path,'mono');
      cell(tr,p.trusted===null?'—':p.trusted?'Yes':'No');cell(tr,String(p.allowed_tools));cell(tr,String(p.history_entries));cell(tr,mcpText(p.mcp));
      if(!p.exists)tr.title='Folder no longer exists';body.append(tr);
    }
  }
  async function load(){
    const head=(line,full)=>{$('cc-note').textContent=line;const h=$('cc-help');h.title=full;h.setAttribute('aria-label',full);};
    try{view=await AppIPC.invoke('claude_config_view');}catch(e){head(String(e),String(e));return;}
    if(view.found){const n=view.top_level_keys;head(`Read-only; values are never shown · ${Math.round(view.size/1024)} KB, ${n} ${n===1?'entry':'entries'}`,`${view.note} File size ${Math.round(view.size/1024)} KB, ${n} top-level ${n===1?'entry':'entries'}${view.has_account_data?', includes account data (not shown)':''}.`);}
    else head('No ~/.claude.json yet','No ~/.claude.json found. Claude Code creates it on first use.');
    $('cc-projects').textContent=String(view.projects.length);$('cc-global').textContent=String(view.global_mcp.length);
    $('cc-untrusted').textContent=String(view.projects.filter(p=>p.trusted===false).length);$('cc-missing').textContent=String(view.projects.filter(p=>!p.exists).length);
    $('cc-mcp').textContent=mcpText(view.global_mcp);draw();
  }
  $('cc-filter').oninput=draw;$('cc-reload').onclick=load;AppNav.onShow('cc',load);
})();
(() => {
  const $=id=>document.getElementById(id),invoke=(c,a={})=>AppIPC.invoke(c,a);
  const cell=(tr,t,cls)=>{const td=document.createElement('td');td.textContent=t;if(cls)td.className=cls;tr.append(td);};
  let inv=[];
  function tab(name){
    for(const b of document.querySelectorAll('#cc-tabs [data-cc-tab]')){b.setAttribute('aria-selected',String(b.dataset.ccTab===name));b.tabIndex=b.dataset.ccTab===name?0:-1;}
    for(const n of ['integration','projects','settings','skills','memory','history'])$('cc-pane-'+n).hidden=n!==name;
    if(name==='integration')window.AppIntegration?.load();if(name==='settings')loadSettings();if(name==='skills')loadInv();if(name==='memory')loadMem();if(name==='history')loadHist();
  }
  async function loadSettings(){
    let v;try{v=await invoke('claude_settings_view');}catch(e){$('cs-note').textContent=String(e);return;}
    $('cs-note').textContent=v.note;
    $('cs-allow').textContent=String(v.allow.length);$('cs-deny').textContent=String(v.deny.length);$('cs-ask').textContent=String(v.ask.length);$('cs-hooks').textContent=String(v.hooks.length);
    $('cs-mode').textContent=(v.default_mode?`Default permission mode: ${v.default_mode}. `:'')+v.files.map(f=>`${f.name}: ${f.refused?`not read — ${f.refused}`:!f.found?'not found':f.valid?'read':'not valid JSON'}`).join(' · ');
    const rules=$('cs-rules');rules.replaceChildren();
    for(const [kind,list] of [['Deny',v.deny],['Ask',v.ask],['Allow',v.allow]])for(const r of list){const tr=document.createElement('tr');cell(tr,kind);cell(tr,r.text,'mono');cell(tr,r.source);rules.append(tr);}
    const hooks=$('cs-hook-rows');hooks.replaceChildren();
    for(const h of v.hooks){const tr=document.createElement('tr');cell(tr,h.event);cell(tr,h.matcher||'any');cell(tr,h.kind);cell(tr,h.program||'—','mono');cell(tr,h.source);hooks.append(tr);}
    const other=[];if(v.model)other.push(`Model: ${v.model}`);if(v.status_line)other.push(`Status line program: ${v.status_line}`);if(v.helpers_set.length)other.push(`Helper commands set (not shown): ${v.helpers_set.join(', ')}`);
    other.push(v.env_names.length?`Environment variable names (values never shown): ${v.env_names.join(', ')}`:'No environment variables set in these files');if(v.plugins.length)other.push(`Enabled plugins: ${v.plugins.join(', ')}`);
    $('cs-other').textContent=other.join(' · ');
  }
  function drawInv(){
    const q=$('ci-filter').value.trim().toLowerCase();const body=$('ci-rows');body.replaceChildren();
    for(const e of inv.filter(e=>!q||(e.name+' '+e.description).toLowerCase().includes(q))){const tr=document.createElement('tr');cell(tr,e.kind);cell(tr,e.name,'mono');cell(tr,e.description);cell(tr,e.extra);body.append(tr);}
  }
  async function loadInv(){try{inv=await invoke('claude_inventory');}catch{inv=[];}drawInv();}
  let mem=[],sess=[];
  async function showMem(){
    const k=$('cm-select').value;if(!k){$('cm-text').textContent='';$('cm-meta').textContent='No memory or instruction files found.';return;}
    try{const f=await invoke('claude_memory_read',{key:k});$('cm-text').textContent=f.text;$('cm-meta').textContent=f.truncated?'Showing the first 64 KB.':'';}catch(e){$('cm-text').textContent='';$('cm-meta').textContent=String(e);}
  }
  async function loadMem(){
    try{mem=await invoke('claude_memory_list');}catch{mem=[];}
    const sel=$('cm-select');sel.replaceChildren();
    for(const e of mem){const o=document.createElement('option');o.value=e.key;o.textContent=`${e.group} / ${e.name}`;sel.append(o);}
    showMem();
  }
  function drawHist(){
    const q=$('ch-filter').value.trim().toLowerCase();const body=$('ch-rows');body.replaceChildren();
    for(const s of sess.filter(s=>!q||(s.project+' '+s.id).toLowerCase().includes(q)).slice(0,200)){
      const tr=document.createElement('tr');cell(tr,new Date(s.modified*1000).toLocaleString());cell(tr,s.project);cell(tr,s.size>=1048576?`${(s.size/1048576).toFixed(1)} MB`:`${Math.max(1,Math.round(s.size/1024))} KB`);cell(tr,s.resume,'mono');body.append(tr);
    }
  }
  async function loadHist(){try{sess=await invoke('claude_sessions_list');}catch{sess=[];}drawHist();}
  $('cm-select').onchange=showMem;$('ch-filter').oninput=drawHist;
  for(const b of document.querySelectorAll('#cc-tabs [data-cc-tab]'))b.onclick=()=>tab(b.dataset.ccTab);
  document.getElementById('cc-tabs').addEventListener('keydown',e=>{const bs=[...document.querySelectorAll('#cc-tabs [data-cc-tab]')];const cur=bs.findIndex(b=>b.tabIndex===0);let j=-1;if(e.key==='ArrowRight')j=(cur+1)%bs.length;else if(e.key==='ArrowLeft')j=(cur-1+bs.length)%bs.length;else if(e.key==='Home')j=0;else if(e.key==='End')j=bs.length-1;if(j<0)return;e.preventDefault();tab(bs[j].dataset.ccTab);bs[j].focus();});
  $('ci-filter').oninput=drawInv;
  AppNav.onShow('cc',()=>tab('integration'));
  window.AppCcTabs={select:tab};
})();
// Claude config › Integration: one line per integration agentVIEW understands, derived from the read-only status commands it already has.
// Hooks are matched on what claude_settings_view({integration:true}) reports per hook, fixed names and flags only (never command text):
// which app log file the hook appends to, and whether it is installed (the generated filter, appending to that file). Snippets go only
// to the clipboard; the app never writes Claude or Codex settings and never sends text to a session. Loads when the tab is shown; no poller.
(() => {
  const $=id=>document.getElementById(id),invoke=(c,a={})=>AppIPC.invoke(c,a);
  const WORD={installed:'installed',partial:'partial',missing:'not installed'},DOT={installed:'●',partial:'◐',missing:'○'};
  const ago=t=>{const s=Math.max(0,Date.now()/1000-t);return s<90?'just now':s<5400?`${Math.round(s/60)}m ago`:s<172800?`${Math.round(s/3600)}h ago`:`${Math.round(s/86400)}d ago`;};
  let rows=[],brief='',seq=0,where='~/.claude/settings.json';
  // Only the event entries that are not installed yet, so merging never registers a working hook a second time.
  function only(snippet,events){try{const j=JSON.parse(snippet),h={};if(Object.keys(j.hooks||{}).every(e=>events.includes(e)))return snippet;for(const e of events)if(j.hooks&&j.hooks[e])h[e]=j.hooks[e];return JSON.stringify({hooks:h},null,2);}catch{return snippet;}}
  // Hook rows: every expected event has an installed hook -> installed. Hooks that only relate to the log file (a mention, another
  // folder or event or matcher, a changed filter) or cover some events -> partial "configured"; the snippet then carries only the
  // missing events. No such hook but the log has lines -> partial (set up outside your user settings).
  function hookRow(key,name,events,hooks,st){
    const mine=hooks.filter(h=>h.marker===key),got=events.filter(e=>mine.some(h=>h.matched&&h.event===e)),miss=events.filter(e=>!got.includes(e));
    const seen=st&&st.last_at?`last line ${ago(st.last_at)}`:'no line logged yet';
    if(!miss.length)return {key,name,state:'installed',detail:`${events.join(' + ')} hook in your Claude settings · ${seen}`};
    const snippet=st?.snippet?only(st.snippet,miss):undefined,entry=`${miss.join(' + ')} entr${miss.length===1?'y':'ies'}`;
    if(mine.length){
      const bad=mine.some(h=>!h.matched&&miss.includes(h.event));
      return {key,name,state:'partial',detail:`configured, ${st&&st.last_at?`last line ${ago(st.last_at)}`:'no events seen yet'} — ${got.length?`only ${got.join(', ')} matches`:'does not match'} the snippet; copy the ${entry} and ${bad?`put it in place of the ${miss.join(' + ')} hook that does not match in`:'merge it into'} ${where}`,snippet,miss};
    }
    if(st&&st.last_at)return {key,name,state:'partial',detail:`lines logged ${ago(st.last_at)} but no hook in your user settings — set up elsewhere? Otherwise merge the ${entry} into ${where}`,snippet,miss};
    return {key,name,state:'missing',detail:'',snippet,miss};
  }
  const WHY={signals:'needs-you is guessed from the terminal only',files:'Flow shows no files read or changed',tasks:'Flow shows no task timeline',codex:'no turn-finished signal from Codex seen',limits:'Usage shows no 5-hour or 7-day plan limits',alerts:'nobody is told when a session waits',background:'closing the window stops your sessions'};
  const ACTION={codex:'copy the line into ~/.codex/config.toml',limits:'copy the line into your status line script',alerts:'Settings › Notifications',background:'Settings › General › When I close the window'};
  function build(r){
    const v=r.settings,hooks=v?v.hooks:[],out=[];
    where=v&&v.root_from_env?'$CLAUDE_CONFIG_DIR/settings.json':'~/.claude/settings.json';
    out.push(hookRow('signals','Waiting signals',['Notification'],hooks,r.signals));
    out.push(hookRow('files','Files hook',['PostToolUse'],hooks,r.files));
    out.push(hookRow('tasks','Tasks hooks',['UserPromptSubmit','Stop'],hooks,r.tasks));
    // Codex config is never read: the row says installed only once a signal line arrived.
    out.push(r.codex&&r.codex.last_at?{key:'codex',name:'Codex notify',state:'installed',detail:`turn-finished line ${ago(r.codex.last_at)}`}:{key:'codex',name:'Codex notify',state:'missing',detail:'',snippet:r.codex?.snippet});
    out.push(r.limits&&r.limits.limits?{key:'limits',name:'Plan limits line',state:'installed',detail:`status line data ${ago(Date.now()/1000-(r.limits.age_s||0))}`}:{key:'limits',name:'Plan limits line',state:'missing',detail:'',snippet:r.limits?.snippet});
    // wait_alert's own counts: desktop on, and how many enabled webhooks listen for "waiting" (no names or addresses are fetched).
    const w=r.wait;
    if(w){const n=w.webhooks||0,ch=w.desktop||n>0,listen=[w.desktop&&'desktop',n&&`${n} webhook${n===1?'':'s'}`].filter(Boolean).join(' + ');
      out.push(w.enabled&&ch?{key:'alerts',name:'Alerts',state:'installed',detail:`after ${w.minutes} min · ${listen}`,go:'notifications'}
        :w.enabled?{key:'alerts',name:'Alerts',state:'partial',detail:'alert is on but no channel listens — Settings › Notifications: desktop or a webhook with "waiting"',go:'notifications'}
        :ch?{key:'alerts',name:'Alerts',state:'partial',detail:`${listen} listening, but the waiting alert is off — Settings › Notifications`,go:'notifications'}
        :{key:'alerts',name:'Alerts',state:'missing',detail:'',go:'notifications'});}
    const close=r.prefs?.close_behavior;
    if(close)out.push(close==='background'?{key:'background',name:'Background',state:'installed',detail:'closing the window keeps sessions running',go:'general'}:{key:'background',name:'Background',state:'missing',detail:'',go:'general'});
    for(const x of out)if(x.state==='missing')x.detail=`${WHY[x.key]} — ${ACTION[x.key]||`copy the snippet and merge its entries into ${where}`}`;
    return out;
  }
  // Clipboard only. The hidden-textarea copy runs first (it never waits on a permission prompt); the async clipboard API is the fallback, with a time limit.
  async function copy(text){
    const t=document.createElement('textarea');t.value=text;t.setAttribute('readonly','');t.style.position='fixed';t.style.opacity='0';document.body.append(t);t.select();let ok=false;try{ok=document.execCommand('copy');}catch{}t.remove();
    if(ok)return true;
    try{return await Promise.race([navigator.clipboard.writeText(text).then(()=>true),new Promise(r=>setTimeout(()=>r(false),1500))]);}catch{return false;}
  }
  let noteTimer=null;
  function note(t){$('int-note').textContent=t;clearTimeout(noteTimer);noteTimer=setTimeout(()=>{$('int-note').textContent='';},3000);}
  function draw(){
    const body=$('int-rows');body.replaceChildren();
    for(const x of rows){
      const tr=document.createElement('tr');tr.className='int-row';tr.dataset.key=x.key;tr.dataset.state=x.state;
      const s=document.createElement('td');s.className='int-state';const d=document.createElement('span');d.className='int-dot';d.setAttribute('aria-hidden','true');d.textContent=DOT[x.state];s.append(d,WORD[x.state]);
      const n=document.createElement('td');n.textContent=x.name;
      const det=document.createElement('td');det.className='int-detail';det.textContent=x.detail;det.title=x.detail;
      const a=document.createElement('td');
      if(x.snippet&&x.state!=='installed'){const b=document.createElement('button');b.type='button';b.textContent='Copy snippet';b.setAttribute('aria-label',`Copy the ${x.name} snippet`);b.onclick=async()=>note(await copy(x.snippet)?`· copied the ${x.name} ${x.miss?`${x.miss.join(' + ')} entr${x.miss.length===1?'y':'ies'} — merge into ${where} yourself`:'line — paste it yourself'}`:'· copy failed — the same snippet is shown in Settings');a.append(b);}
      else if(x.go&&x.state!=='installed'){const b=document.createElement('button');b.type='button';b.textContent='Open settings';b.onclick=()=>{AppNav.navigate('settings');window.AppSettingsTabs?.select(x.go);};a.append(b);}
      tr.append(s,n,det,a);body.append(tr);
    }
    const c=k=>rows.filter(x=>x.state===k).length;
    $('int-sum').textContent=`${c('installed')} installed · ${c('partial')} partial · ${c('missing')} not installed`;
    $('int-how').textContent=`To install a hook: merge, never replace. In ${where}, add each entry of the copied "hooks" object to the list under the same event name (add the event, or "hooks", when missing) and keep everything else.`;
    $('int-brief').textContent=brief;
    const on=rows.filter(x=>x.state==='installed').map(x=>x.name.toLowerCase()),part=rows.filter(x=>x.state==='partial').map(x=>x.name.toLowerCase());
    $('int-brief-meta').textContent=`from live state: ${on.length?on.join(', '):'nothing extra installed'}${part.length?` · partial, left out: ${part.join(', ')}`:''}`;
  }
  let loading=Promise.resolve();
  function load(){return loading=fill();}
  async function fill(){
    const my=++seq;
    const keys=['settings','signals','codex','files','tasks','limits','wait'];
    const got=await Promise.allSettled([invoke('claude_settings_view',{integration:true}),invoke('claude_hook_status'),invoke('codex_hook_status'),invoke('files_access_status'),invoke('tasks_status'),invoke('claude_limits_status',{}),invoke('wait_alert',{})]);
    if(my!==seq)return;
    const r={};keys.forEach((k,i)=>{r[k]=got[i].status==='fulfilled'?got[i].value:null;});r.prefs=window.AppPrefs?.current||null;
    rows=build(r);
    // The brief promises only what is installed: a partial capability is left out (the meta line names it). Alerts only when the
    // alert is on and at least one enabled channel listens for "waiting" (the installed state above).
    const on={};for(const x of rows)if(x.state==='installed')on[x.key]=true;if(on.alerts)on.alerts={minutes:r.wait.minutes};
    brief=window.AgentBrief?window.AgentBrief.make(on):'';
    draw();
    if(!r.settings)$('int-sum').textContent+=' · Claude settings could not be read';
  }
  $('int-brief-copy').onclick=async()=>note(await copy(brief)?'· brief copied — give it to an agent yourself; nothing is sent to a session':'· copy failed — select the brief and copy it');
  $('cc-reload').addEventListener('click',()=>{if(!$('cc-pane-integration').hidden)load();});
  let close=null;
  window.addEventListener('agentview:preferences',e=>{const c=e.detail?.close_behavior;if(c===close)return;const was=close;close=c;if(was!==null&&!$('cc-pane-integration').hidden&&document.body.dataset.page==='cc')load();});
  // Flow's hook lines land here: after the newest load has drawn the rows, the hook's row gets keyboard focus and is scrolled into view.
  async function reveal(key){
    let p;do{p=loading;await p.catch(()=>{});}while(p!==loading);
    const tr=[...document.querySelectorAll('#int-rows .int-row')].find(r=>r.dataset.key===key);if(!tr||$('cc-pane-integration').hidden)return;
    tr.tabIndex=-1;tr.scrollIntoView({block:'nearest'});tr.focus({preventScroll:true});
  }
  window.AppIntegration={load,reveal,get rows(){return rows.map(x=>({key:x.key,state:x.state,detail:x.detail,snippet:!!x.snippet}));},get brief(){return brief;}};
})();
