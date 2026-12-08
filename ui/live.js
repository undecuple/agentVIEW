'use strict';
(() => {
  const $=id=>document.getElementById(id), invoke=(cmd,args={})=>AppIPC.invoke(cmd,args);
  let sessions=[],selected=null,busy=false,polling=false,refreshing=false,inspected=false,mutation=0;
  const terminals=new Map(),tools=new Map();
  let removeFor=null,confirming=false,prefsInitialized=false,lastPreferred=null,rosterSig='',wakePoll=()=>{},sleeper=null;
  const providerName=value=>value==='codex'?'Codex':'Claude Code';
  const notice=text=>{$('live-notice').textContent=text;};
  const current=()=>sessions.find(s=>s.id===selected);
  const active=s=>s&&s.status==='running';
  // Opt-in resume after a restart: lists sessions that are interrupted, or stopped with a saved conversation, and resumes only the ones a person confirms, by exact saved ID. Nothing is resent.
  let resumeAll=false,armedFocus=false;
  const resumable=s=>s.status==='interrupted'||((s.status==='stopped'||s.status==='exited')&&!!s.provider_session_id);
  // Resume all and the optional resume at startup keep each refusal's own text: a marker on that session's tab and a "Not resumed"
  // list under the resume card, with an action where one exists. A refusal is dropped once that session runs or its CLI is inspected again.
  const CLOSED='closed with the app',AUTOKEY='agentview.resumeOnStartDone';
  let refusals=new Map(),resumeOutcome=null,autoDone=false,toolsReady=Promise.resolve();
  // 'register': the saved executable, version or recipe no longer matches (follow CLI updates off, or a new recipe). Inspect cannot fix that.
  const REGISTER_AGAIN='Saved CLI executable/version/recipe changed; review and register a new session before launch';
  const refusalKind=text=>/project directory/i.test(text)?'folder':/identity|bootstrap|session ID/i.test(text)?'identity':/register a new session|recipe/i.test(text)?'register':/inspect|probe|CLI|executable/i.test(text)?'cli':'';
  // Follow: which conversation each Claude session really continues (after /resume inside the CLI). The app checks the project's
  // transcript folder at most every 30 s per session (the page asks every 5 s and gets the saved answer in between); it switches only an unambiguous running session, and otherwise only shows the newer one.
  let follows=new Map(),followSig='';
  const ago=t=>{const s=Math.max(0,Math.round(Date.now()/1000-t));return s<90?`${s} s`:s<5400?`${Math.round(s/60)} min`:s<172800?`${Math.round(s/3600)} h`:`${Math.round(s/86400)} d`;};
  const newerOf=s=>{const f=follows.get(s.id);return f&&f.saved===s.provider_session_id&&f.newer&&(f.decision==='offer'||f.decision==='ambiguous')?f:null;};
  async function checkFollow(){try{const list=await invoke('live_follow_check');const sig=JSON.stringify(list);if(sig===followSig)return;followSig=sig;follows=new Map(list.map(f=>[f.app_session_id,f]));
    if(list.some(f=>sessions.some(s=>s.id===f.app_session_id&&s.provider_session_id!==f.saved))){rosterSig='';await refresh();}render();}catch{}}
  async function useLatest(s,start){const f=newerOf(s);if(!f||busy)return false;try{const next=await invoke('live_use_conversation',{id:s.id,expected:s.provider_session_id,conversation:f.newer.id});sessions=sessions.map(x=>x.id===s.id?next:x);follows.delete(s.id);followSig='';}catch(e){notice(`Not switched: ${String(e)}`);return false;}
    if(start){selected=s.id;render();$('live-start').click();}else{notice(`Saved conversation is now ${f.newer.id.slice(0,8)}. Nothing was started or resent.`);render();}checkFollow();return true;}
  function renderFollow(s){
    const box=$('live-follow'),text=$('live-follow-text'),use=$('live-follow-use'),f=s&&follows.get(s.id),n=s&&newerOf(s);
    let m='';use.hidden=true;
    if(n){m=`Newer conversation found in this folder: ${n.newer.id.slice(0,8)} · last activity ${ago(n.newer.modified)} ago${n.candidates>1?` (${n.candidates} newer)`:''}.`;
      use.hidden=false;use.disabled=busy;use.textContent=active(s)?'Use it':'Resume latest';use.title=active(s)?'Save it as this session\'s conversation; the running process is not touched':'Save it as this session\'s conversation, then resume it';use.onclick=()=>useLatest(s,!active(s));}
    else if(f&&f.followed&&f.followed.how!=='undo'&&f.followed.new_id===s.provider_session_id){const e=f.followed,at=Date.parse(e.at)/1000;m=`Now following conversation ${e.new_id.slice(0,8)} (switched ${ago(at)} ago${e.how==='auto'?', automatically':''}).`;
      use.hidden=false;use.disabled=busy;use.textContent='Undo';use.title=`Go back to conversation ${e.old_id}; nothing is started or resent`;
      use.onclick=async()=>{if(busy)return;try{const next=await invoke('live_use_conversation',{id:s.id,expected:s.provider_session_id,conversation:e.old_id,undo:true});sessions=sessions.map(x=>x.id===s.id?next:x);follows.delete(s.id);followSig='';notice(`Saved conversation is back to ${e.old_id.slice(0,8)}. Nothing was started or resent.`);render();checkFollow();}catch(err){notice(`Not undone: ${String(err)}`);}};}
    text.textContent=m;box.hidden=!m;
  }
  // Konsole-style tabs: one tab per opened session. Closing a tab never stops its process. Open tabs and their order are a per-viewer
  // convenience kept in localStorage (session IDs only); without it the page still works and opens tabs for running sessions.
  const TABKEY='agentview.liveTabs',okId=v=>typeof v==='string'&&/^[0-9a-f-]{36}$/i.test(v);
  let tabs=[],tabsLoaded=false;
  const savedTabs=(()=>{try{const v=JSON.parse(localStorage.getItem(TABKEY)||'null');return Array.isArray(v)?v.filter(okId).slice(0,64):null;}catch{return null;}})();
  function saveTabs(){try{localStorage.setItem(TABKEY,JSON.stringify(tabs));}catch{}}
  function openTab(id){if(okId(id)&&!tabs.includes(id)){tabs.push(id);saveTabs();}}
  function closeTab(id){
    const i=tabs.indexOf(id);if(i<0)return;const s=sessions.find(x=>x.id===id);
    const msg=s&&active(s)?`Tab closed. ${s.display_name||s.label} is still running; open it again from ▾ all or Ctrl+K.`:'';
    tabs.splice(i,1);saveTabs();
    if(selected===id){const next=tabs[Math.min(i,tabs.length-1)];if(next)select(next);else{selected=null;render();}}else render();
    notice(msg);
  }
  function moveTab(id,d){const i=tabs.indexOf(id),j=i+d;if(i<0||j<0||j>=tabs.length)return;[tabs[i],tabs[j]]=[tabs[j],tabs[i]];saveTabs();render();}
  // One status language for tabs, the list, the session bar and the switcher: a dot plus a word, never colour alone. The state
  // is the Board's own (`live_states`, read once for all of them in states.js), so a tab and its Board row never disagree.
  // Until the first read arrives a session shows its process state only: running reads "working", never "needs you".
  // A state row is used only while it describes the roster's launch and process status (SS.matches): a row read before a
  // start or a stop, or for an earlier launch, never overrides the newer roster; the process state shows until a fresh read.
  const SS=window.AppStates;
  const STATES={running:'working',bootstrapping:'working',launching:'working',stopped:'stopped',registered:'stopped',interrupted:'stopped',exited:'stopped',bootstrap_unknown:'refused',launch_failed:'refused'};
  function stateOf(s){
    if(!s)return{cls:'stopped',word:'not started',reason:'',idle:'',rank:4};
    const r=SS.get(s.id);
    if(SS.matches(r,s)){const cls=SS.NAME[r.state]?r.state:'working';return{cls,word:SS.word(r),reason:r.reason||'',idle:SS.idle(r),since:r.since,rank:SS.ORDER.indexOf(cls),fresh:SS.fresh(s.id)};}
    const cls=STATES[s.status]||'stopped';return{cls,word:SS.NAME[cls],reason:'',idle:'',rank:SS.ORDER.indexOf(cls)};
  }
  const GLYPH=SS.DOT;
  function dotEl(st){const d=document.createElement('span');d.className=`dot st-${st.cls}${st.fresh?' pulse':''}`;d.setAttribute('aria-hidden','true');if(st.cls==='refused')d.textContent='✕';return d;}
  // Short name: the label the person set (not the project title). A suffix every label shares ("-coord") is left out.
  function sharedSuffix(){const ls=sessions.map(s=>s.label||'');if(ls.length<2)return '';const m=ls[0].match(/[-_ ][^-_ ]+$/);if(!m)return '';return ls.every(l=>l.endsWith(m[0])&&l.length>m[0].length)?m[0]:'';}
  // The saved display name ends in " · Claude" or " · Codex" (the provider's own session list needs it); where the provider is
  // shown next to the name, drop that suffix so it reads once.
  const nameOf=s=>String(s.display_name||s.label||'').replace(/ · (Claude|Codex)$/,'');
  const shortOf=(s,cut)=>{const l=s.label||s.display_name||s.id;return cut&&l.endsWith(cut)?l.slice(0,-cut.length):l;};
  let shownTab=null;
  // Enter or Space on a control that opens a session or types into it (a tab, a session-list row, a prompt chip): held, see hold() below.
  const activates=e=>(e.key==='Enter'||e.key===' ')&&!e.altKey&&!e.ctrlKey&&!e.metaKey;
  function keyOpen(e,el,fn){if(!activates(e))return false;e.preventDefault();if(!e.repeat){hold(e.code||e.key,el);fn();}return true;}
  // A modal (the switcher, a page jump, a confirmation) owns the keyboard: page and tab shortcuts do nothing behind it.
  const modalOpen=()=>!!document.querySelector('dialog[open]');
  function activeInView(){const on=$('live-tabs').querySelector('[aria-selected=true]');if(on&&!$('live').hidden)on.scrollIntoView({block:'nearest',inline:'nearest'});}
  function tabTitle(s,st,i){const r=refusals.get(s.id);return `${s.display_name||s.label} · ${st.word}${st.reason?` (${st.reason})`:''}${i<9?` · Alt+${i+1}`:''}${r?` · Not resumed: ${r.reason}`:''}`;}
  const addText=(s,st,cut)=>`${GLYPH[st.cls]} ${shortOf(s,cut)} · ${st.word}${tabs.includes(s.id)?'':' · no tab'}`;
  function renderTabs(){
    // Rebuilding empties the strip, which would reset its scroll position: keep it.
    // A redraw keeps the keyboard focus on the tab that had it.
    const strip=$('live-tabs'),add=$('live-tab-add'),scrolled=strip.scrollLeft,had=strip.contains(document.activeElement)?document.activeElement.closest('[data-tab]')?.dataset.tab:null;strip.replaceChildren();
    if(tabsLoaded){const before=tabs.length;tabs=tabs.filter(id=>sessions.some(s=>s.id===id));if(tabs.length!==before)saveTabs();}
    if(selected&&!tabs.includes(selected))openTab(selected);
    const cut=sharedSuffix();
    tabs.forEach((id,i)=>{
      const s=sessions.find(x=>x.id===id);if(!s)return;const name=shortOf(s,cut),run=active(s),st=stateOf(s);
      const tab=document.createElement('div');tab.className='live-tab';tab.setAttribute('role','tab');tab.dataset.tab=id;tab.dataset.state=st.cls;
      tab.setAttribute('aria-selected',String(id===selected));tab.setAttribute('aria-controls','live-terminal');tab.tabIndex=id===selected?0:-1;
      tab.setAttribute('aria-label',`${name}, ${st.word}`);tab.title=tabTitle(s,st,i);
      const dot=dotEl(st);
      const label=document.createElement('span');label.className='live-tab-name';label.textContent=name;
      const x=document.createElement('button');x.type='button';x.className='live-tab-close';x.tabIndex=-1;x.textContent='×';
      x.setAttribute('aria-label',run?`Close tab ${name} (the session keeps running)`:`Close tab ${name}`);
      x.title=run?'Close tab. The session keeps running; Stop process ends it.':'Close tab';
      x.onclick=e=>{e.stopPropagation();closeTab(id);};
      tab.onclick=()=>select(id);
      tab.onmousedown=e=>{if(e.button===1)e.preventDefault();};
      tab.onauxclick=e=>{if(e.button===1){e.preventDefault();closeTab(id);}};
      tab.onkeydown=e=>{
        const k=tabs.indexOf(id);let j=-1;
        if(e.key==='ArrowRight')j=(k+1)%tabs.length;else if(e.key==='ArrowLeft')j=(k-1+tabs.length)%tabs.length;else if(e.key==='Home')j=0;else if(e.key==='End')j=tabs.length-1;
        else if(e.key==='Delete'){e.preventDefault();closeTab(id);$('live-tabs').querySelector('[aria-selected=true]')?.focus();return;}
        else if(keyOpen(e,tab,()=>select(id)))return;
        if(j>=0){e.preventDefault();select(tabs[j],true);}
      };
      const r=refusals.get(id);let mark=null;
      if(r){mark=document.createElement('span');mark.className='live-tab-refused';mark.textContent='!';mark.title=`Not resumed: ${r.reason}`;mark.setAttribute('aria-label',`Not resumed: ${r.reason}`);}
      tab.append(...[dot,label,mark,x].filter(Boolean));strip.append(tab);
    });
    strip.scrollLeft=scrolled;
    if(had)[...strip.children].find(t=>t.dataset.tab===had)?.focus({preventScroll:true});
    // Keep the active tab in view when the selection changes (not on every refresh, so a strip scrolled by hand stays put).
    if(selected!==shownTab){shownTab=selected;requestAnimationFrame(activeInView);}
    // ▾ lists every session with its state; picking one opens (or switches to) its tab.
    // While the ▾ list has the focus (it may be open), its options are relabelled in place, never replaced.
    const opts=[...add.options].slice(1);
    if(document.activeElement===add&&opts.length===sessions.length&&opts.every((o,i)=>o.value===sessions[i].id)){opts.forEach((o,i)=>{const t=addText(sessions[i],stateOf(sessions[i]),cut);if(o.textContent!==t)o.textContent=t;});add.options[0].textContent=`▾ all ${sessions.length}`;add.disabled=!sessions.length;renderNeeds();return;}
    add.replaceChildren();
    const head=document.createElement('option');head.value='';head.textContent=`▾ all ${sessions.length}`;add.append(head);
    for(const s of sessions){const st=stateOf(s),o=document.createElement('option');o.value=s.id;o.textContent=addText(s,st,cut);o.title=s.display_name||s.label;add.append(o);}
    add.value='';add.disabled=!sessions.length;
    renderNeeds();
  }
  // "● N need you" at the left of the tab strip (amber, hidden at 0). Each click opens the next session that needs you, in
  // the Board's order, after the one shown now; it only selects a tab.
  function needing(){return SS.waiting().filter(r=>SS.matches(r,sessions.find(s=>s.id===r.id)));}
  function renderNeeds(){
    const n=needing().length,b=$('live-needs'),text=`${n} need you`;
    b.hidden=!n;if($('live-needs-text').textContent!==text){$('live-needs-text').textContent=text;b.setAttribute('aria-label',`${text}: open the next one`);}
  }
  $('live-needs').onclick=()=>{const w=needing();if(!w.length)return;const i=w.findIndex(r=>r.id===selected);select(w[(i+1)%w.length].id);};
  // Enter or Space on the pill is held like a tab's (keyOpen): the focus stays on the pill and every repeat is dropped until
  // the key is released, so a held Enter cannot answer the permission menu of the session it opened.
  $('live-needs').onkeydown=e=>keyOpen(e,$('live-needs'),()=>$('live-needs').click());
  function renderResume(){
    const box=$('live-resume'),list=sessions.filter(resumable);
    box.hidden=!list.length;if(!list.length){resumeAll=false;return;}
    const head=document.createElement('p');head.textContent=`${list.length} saved session${list.length===1?' is':'s are'} not running. You can pick up where ${list.length===1?'it':'each'} left off. Nothing was restarted or resent. Each one resumes its saved conversation in its own folder, with your usual permission mode (${[...new Set(list.map(s=>s.provider==='claude'?'claude --resume':'codex resume'))].join(' and ')}).`;
    const row=document.createElement('div');row.className='inline-form';
    for(const s of list){const b=document.createElement('button');b.type='button';b.dataset.resume=s.id;const why=!tools.has(s.provider)?`Inspect ${providerName(s.provider)} first (Provider & project setup)`:((s.attempted||s.bootstrap_attempted)&&!s.provider_session_id)?'Saved session ID is missing':'';b.disabled=busy||!!why;b.title=why;b.textContent=`Resume ${s.label||s.id}`;b.onclick=()=>{selected=s.id;render();$('live-start').click();};row.append(b);
      const n=newerOf(s);if(n){const l=document.createElement('button');l.type='button';l.dataset.resumeLatest=s.id;l.disabled=busy||!!why;l.title=why||`Newer conversation ${n.newer.id} · last activity ${ago(n.newer.modified)} ago`;l.textContent=`Resume latest ${s.label||s.id} (${n.newer.id.slice(0,8)} · ${ago(n.newer.modified)} ago)`;l.onclick=()=>useLatest(s,true);row.append(l);}}
    const all=document.createElement('button');all.type='button';all.id='live-resume-all';all.disabled=busy||!list.length;all.textContent=resumeAll?`Confirm: resume all ${list.length}`:`Resume all (${list.length})`;
    all.onclick=async()=>{
      if(!resumeAll){resumeAll=true;armedFocus=true;renderResume();return;}
      resumeAll=false;if(busy)return;await resumeSessions(list,0,false);
    };
    row.append(all);box.replaceChildren(head,row);
    if(armedFocus){armedFocus=false;all.focus();}
  }
  // Why a session cannot be resumed before asking the backend (the same checks that disable its own Resume button).
  function precheck(s){
    if(!tools.has(s.provider)){const was=changedTools.get(s.provider);return was?`${providerName(s.provider)} CLI changed since your Inspect (${was.changed}); inspect it again`:`${providerName(s.provider)} CLI has not been inspected in this app; inspect it first`;}
    if((s.attempted||s.bootstrap_attempted)&&!s.provider_session_id)return 'Saved session ID is missing; review this session\'s identity first';
    return '';
  }
  // One at a time (with `gap` ms between starts at startup). Only live_start is called: nothing is typed into a session.
  // A start that gives no answer within START_WAIT ms is listed as not resumed so the others still go ahead; busy is always
  // cleared, even when something throws.
  const START_WAIT=60000;
  function startOrTimeout(id){
    let timer;const late=new Promise((_,no)=>{timer=setTimeout(()=>no(Error(`No answer from the start within ${START_WAIT/1000} s; it may still be starting, so check this session before resuming it again`)),START_WAIT);});
    return Promise.race([invoke('live_start',{id}),late]).finally(()=>clearTimeout(timer));
  }
  async function resumeSessions(list,gap,auto){
    busy=true;mutation++;render();let ok=0;const refused=[];
    try{
      for(const [i,s] of list.entries()){
        if(i&&gap)await new Promise(r=>setTimeout(r,gap));
        openTab(s.id);notice(`${auto?'Resuming at startup':'Resuming'} ${i+1} of ${list.length}: ${s.display_name||s.label}…`);
        // The 30-session limit is the session manager's own check: live_start refuses with that reason, listed like any other.
        let why=precheck(s);
        if(!why){try{const started=await startOrTimeout(s.id);sessions=sessions.map(x=>x.id===s.id?started:x);SS.read(true);refusals.delete(s.id);ok++;continue;}catch(e){why=String(e);}}
        refusals.set(s.id,{reason:why,kind:refusalKind(why)});refused.push(s.id);
      }
    }catch(e){notice(`Resume stopped: ${String(e)}`);}
    finally{resumeOutcome={auto,refused};busy=false;mutation++;rosterSig='';}
    notice(`${auto?'Resumed at startup':'Resumed'} ${ok} session${ok===1?'':'s'}${refused.length?`; ${refused.length} not resumed (listed below)`:''}. No prompt was sent automatically.`);
    await refresh().catch(()=>{});render();
  }
  function refusalAction(s,r){
    const b=document.createElement('button');b.type='button';b.dataset.refusalAction=r.kind;b.disabled=busy;
    if(r.kind==='cli'){b.textContent='Inspect';b.title=`Inspect the ${providerName(s.provider)} CLI again (Provider & project setup)`;b.onclick=()=>{$('live-setup').open=true;$('live-provider').value=s.provider;showTool();$('live-probe').click();};}
    else if(r.kind==='folder'||r.kind==='register'){b.textContent='Register again';b.title='Fill in Provider & project setup with this name and the saved folder';
      b.onclick=()=>{$('live-setup').open=true;$('live-provider').value=s.provider;showTool();$('live-label').value=s.label;$('live-directory').value=s.project_dir;$('live-directory').focus();
        notice(r.kind==='folder'?'Correct the folder if it moved, then press Register project. The old entry stays until you remove it.':'Review the CLI above, then press Register project: the new entry uses the inspected CLI. The old entry stays until you remove it.');};}
    else if(r.kind==='identity'){b.textContent='Open session';b.title='Open this session to review its saved identity';b.onclick=()=>select(s.id);}
    else return null;
    return b;
  }
  function renderOutcome(){
    const box=$('live-resume-result');
    for(const id of [...refusals.keys()]){const s=sessions.find(x=>x.id===id);if(s?active(s):tabsLoaded)refusals.delete(id);}
    const ids=resumeOutcome?resumeOutcome.refused.filter(id=>refusals.has(id)&&sessions.some(s=>s.id===id)):[];
    box.hidden=!ids.length;if(!ids.length){box.replaceChildren();return;}
    const head=document.createElement('p');head.textContent=`Not resumed${resumeOutcome.auto?' at startup':''} (${ids.length}):`;
    const ul=document.createElement('ul');
    for(const id of ids){
      const s=sessions.find(x=>x.id===id),r=refusals.get(id),li=document.createElement('li');li.dataset.refused=id;
      const name=document.createElement('strong');name.textContent=s.display_name||s.label;li.append(name,document.createTextNode(` · ${r.reason} `));
      const act=refusalAction(s,r);if(act)li.append(act);ul.append(li);
    }
    box.replaceChildren(head,ul);
  }
  // Tabs, the session list and the bar's dot and word: everything that shows a state (a new state read redraws only these).
  function renderStates(){
    renderTabs();
    // The session list (hidden unless the person turns it on): one line per session, the same dot and word as the tabs.
    const roster=$('live-roster'),hadRow=roster.contains(document.activeElement)?document.activeElement.dataset.session:null;roster.replaceChildren();const cut=sharedSuffix();
    for(const s of sessions.filter(s=>!$('live-filter').value||s.provider===$('live-filter').value)){
      const st=stateOf(s),button=document.createElement('button');button.type='button';button.className='live-session';button.dataset.session=s.id;button.setAttribute('aria-pressed',String(selected===s.id));
      button.title=`${nameOf(s)} · ${providerName(s.provider)} · ${st.word}`;
      const name=document.createElement('span');name.className='live-row-name';name.textContent=shortOf(s,cut);
      const state=document.createElement('span');state.className='live-row-state';state.textContent=st.word;
      button.append(dotEl(st),name,state);button.onclick=()=>select(s.id);button.onkeydown=e=>keyOpen(e,button,()=>select(s.id));roster.append(button);
      if(s.id===hadRow)button.focus({preventScroll:true});
    }
    renderBar();
  }
  function renderBar(){
    const s=current(),st=stateOf(s);
    $('live-dot').className=`dot st-${st.cls}${st.fresh?' pulse':''}`;$('live-dot').textContent=st.cls==='refused'?'✕':'';
    $('live-state').textContent=s?`· ${st.word}`:'Not started';$('live-state').dataset.state=s?st.cls:'';$('live-state').title=s&&st.reason?`${st.word}: ${st.reason}`:'';
  }
  // A state read that changes only states (an idle time ticking, a new word) patches the tabs, the ▾ list and the session
  // list in place: rebuilding them every few seconds would drop the keyboard focus on a tab and replace the options of an
  // open ▾ list. Anything else (tabs, names, the filter) falls back to a full redraw. Returns false when it cannot patch.
  function patchStates(){
    const strip=$('live-tabs'),add=$('live-tab-add'),roster=$('live-roster'),cut=sharedSuffix(),byId=new Map(sessions.map(s=>[s.id,s]));
    const tabEls=[...strip.children],rows=[...roster.children],opts=[...add.options].slice(1);
    const shown=sessions.filter(s=>!$('live-filter').value||s.provider===$('live-filter').value);
    if((selected&&!tabs.includes(selected))||tabEls.length!==tabs.length||tabEls.some((t,i)=>t.dataset.tab!==tabs[i]||!byId.has(tabs[i])||t.querySelector('.live-tab-name')?.textContent!==shortOf(byId.get(tabs[i]),cut)))return false;
    if(opts.length!==sessions.length||opts.some((o,i)=>o.value!==sessions[i].id))return false;
    if(rows.length!==shown.length||rows.some((b,i)=>b.dataset.session!==shown[i].id||b.querySelector('.live-row-name')?.textContent!==shortOf(shown[i],cut)))return false;
    const dot=(el,st)=>{const d=el.querySelector('.dot'),cls=`dot st-${st.cls}${st.fresh?' pulse':''}`;if(d&&d.className!==cls)d.className=cls;if(d)d.textContent=st.cls==='refused'?'✕':'';};
    tabEls.forEach((t,i)=>{const s=byId.get(tabs[i]),st=stateOf(s);t.dataset.state=st.cls;dot(t,st);t.setAttribute('aria-label',`${shortOf(s,cut)}, ${st.word}`);t.title=tabTitle(s,st,i);});
    opts.forEach((o,i)=>{const t=addText(sessions[i],stateOf(sessions[i]),cut);if(o.textContent!==t)o.textContent=t;});
    rows.forEach((b,i)=>{const s=shown[i],st=stateOf(s);dot(b,st);b.title=`${nameOf(s)} · ${providerName(s.provider)} · ${st.word}`;const w=b.querySelector('.live-row-state');if(w.textContent!==st.word)w.textContent=st.word;});
    renderBar();renderNeeds();return true;
  }
  function render(){
    renderOutcome();renderResume();renderStates();
    const s=current();
    $('live-name').textContent=s?nameOf(s):'Select a registered project';$('live-name').title=s?s.project_dir:'';
    {const k=$('live-kind'),p=s?s.provider:'';if(k.dataset.provider!==p){k.dataset.provider=p;k.replaceChildren();if(s){const long=document.createElement('span'),short=document.createElement('span');long.className='kind-long';short.className='kind-short';long.textContent=providerName(p);short.textContent=p==='codex'?'Codex':'Claude';k.append('· ',long,short);}}}$('live-rc-badge').hidden=!(s&&s.remote_control);
    $('live-project').textContent=s?s.project_dir:'';$('live-project').title=s?s.project_dir:'';
    $('live-identity').textContent=s?`${s.project_dir} · App ${s.id} · Provider ${s.provider_session_id||'not established'}${(f=>f&&f.how!=='undo'&&f.new_id===s.provider_session_id?` · followed from ${f.old_id} at ${f.at} (${f.how})`:'')(follows.get(s.id)?.followed)} · ${s.version} · ${s.executable}`:'Session IDs and launch recipes are saved. Terminal content is kept in memory only.';
    $('live-start').textContent=s&&!tools.has(s.provider)?`Inspect ${providerName(s.provider)} first`:s&&(s.attempted||s.bootstrap_attempted)&&!s.provider_session_id?'Identity needs review':s&&s.attempted?'Resume saved ID':'Start new session';
    $('live-start').disabled=busy||!s||active(s)||!tools.has(s.provider)||((s.attempted||s.bootstrap_attempted)&&!s.provider_session_id);$('live-stop').disabled=busy||!active(s);
    // Start only shows while the session is not running; Stop always shows.
    $('live-start').hidden=!!s&&active(s);
    $('live-more-resume').disabled=$('live-start').disabled||!s.attempted;
    $('live-hint').textContent=!s?(sessions.length?'Select a session tab.':'No sessions yet. Press + to register a project.'):active(s)?'':!tools.has(s.provider)?`Inspect ${providerName(s.provider)} first: + opens New session.`:((s.attempted||s.bootstrap_attempted)&&!s.provider_session_id)?'This session needs its saved identity reviewed before it can resume.':'';
    {const b=$('live-banner');let m='';
      if(s&&s.status==='exited')m=`This session ended${s.exit_info?' ('+s.exit_info+')':''}${s.exit_at?' at '+new Date(s.exit_at).toLocaleTimeString():''}. Nothing was resent. Start it to resume the saved conversation.`;
      else if(s&&s.status==='interrupted')m='This session was running when the app last closed. Nothing was resent. Start it to resume.';
      else if(s&&s.status==='bootstrap_unknown')m='Setup of this session was interrupted. Check it in the provider before starting.';
      b.textContent=m;b.hidden=!m;b.dataset.bad=String(!!s&&s.status==='exited'&&!!s.exit_info&&s.exit_info!=='exit 0');}
    renderFollow(s);renderExtra(s);
    $('live-quick-target').textContent=s?`Paste target: ${providerName(s.provider)} · ${s.label}`:'Select a running coordinator';
    document.querySelectorAll('[data-quick],#live-paste-custom').forEach(button=>button.disabled=busy||!active(s));
    for(const [key,t] of terminals)t.host.hidden=!s||key!==`${s.id}:${s.generation}`;
    if(s){const t=terminal(s);t.host.hidden=false;fit(t,s);}
  }
  function renderExtra(s){
    const stopped=!!s&&!active(s)&&!busy,claude=!!s&&s.provider==='claude';
    $('live-more').disabled=!s;if(!s)morePanel(false);
    if(removeFor!==(s?s.id:null)){removeFor=s?s.id:null;removeUi(false);confirming=false;}
    $('live-remote-note').hidden=!confirming;
    if(document.activeElement!==$('live-rename'))$('live-rename').value=s?s.label:'';
    $('live-rename').disabled=!stopped;$('live-rename-save').disabled=!stopped;
    $('live-remove').disabled=!stopped;
    for(const id of ['term-copy-sel','term-copy-last','term-copy-all','live-more-copy-last','live-more-copy-all'])$(id).disabled=!s;$('term-paste').disabled=!s||!active(s);
    $('live-remote').hidden=!claude;
    if(!claude)return;
    const on=!!s.remote_control;
    $('live-remote-state').textContent=on?(active(s)?'On for this run (started with it)':'On at next start'):('Off');
    if(!confirming){
      $('live-remote-enable').hidden=on;$('live-remote-disable').hidden=!on;$('live-remote-confirm').hidden=true;$('live-remote-cancel').hidden=true;
    }
    $('live-remote-enable').disabled=!stopped;$('live-remote-disable').disabled=!stopped;
  }
  function fit(t,s){
    if($('live').hidden||t.host.hidden)return;
    try{const geometry=`${t.host.clientWidth}:${t.host.clientHeight}`,changed=t.geometry!==geometry;t.geometry=geometry;
      t.fit.fit();if(changed&&document.activeElement===t.term.textarea)requestAnimationFrame(()=>t.host.scrollIntoView({block:'nearest',inline:'nearest'}));if(active(s))invoke('live_resize',{id:s.id,generation:s.generation,cols:t.term.cols,rows:t.term.rows}).catch(e=>notice(String(e)));}catch(e){notice(`Terminal resize failed: ${String(e)}`);}
  }
  function terminal(s){
    const key=`${s.id}:${s.generation}`;if(terminals.has(key))return terminals.get(key);
    // Discard prior launch scrollback when this exact session gets a new generation.
    for(const [old,t] of terminals){if(t.id===s.id){t.term.dispose();t.host.remove();terminals.delete(old);}}
    const host=document.createElement('div');host.className='terminal-instance';$('live-terminal').append(host);
    const p=AppPrefs.current;
    const term=new Terminal({cursorBlink:p?.terminal_cursor_blink??true,scrollback:p?.terminal_scrollback??2000,fontSize:p?.terminal_font_size??13,theme:terminalTheme(),allowProposedApi:false,linkHandler:{activate:()=>notice('Copy this URL into your browser to open it.')}});
    const fit=new FitAddon.FitAddon();term.loadAddon(fit);term.open(host);
    // No link addon, clipboard integration, title handler or HTML interpretation.
    term.parser.registerOscHandler(52,()=>true);
    // Copy and paste are explicit keys or buttons. The terminal itself never writes to the clipboard on its own (OSC 52 stays blocked above).
    term.attachCustomKeyEventHandler(ev=>{
      if(ev.type==='keydown'&&ev.ctrlKey&&ev.shiftKey&&!ev.altKey&&!ev.metaKey){
        if(ev.code==='KeyC'){ev.preventDefault();copySelection();return false;}
        if(ev.code==='KeyV'){ev.preventDefault();pasteFromClipboard();return false;}
      }
      return true;
    });
    term.onSelectionChange(()=>{if($('term-copy-on-select').checked&&term.hasSelection())copyText(term.getSelection()).then(ok=>termNote(ok?'Copied the selection.':'Could not copy; press Ctrl+Shift+C.'));});
    term.parser.registerOscHandler(8,()=>true);
    const t={id:s.id,generation:s.generation,term,fit,host,offset:0,input:Promise.resolve(),pending:0};terminals.set(key,t);
    term.onData(data=>{
      if(!active(current())||selected!==t.id||current().generation!==t.generation)return;
      if(new TextEncoder().encode(data).length>16384||t.pending>=64){notice('Input too large or pending. Paste smaller chunks.');return;}
      t.pending++;t.quiet=0;wakePoll();
      t.input=t.input.then(async()=>{
        const now=sessions.find(item=>item.id===t.id);
        if(!now||now.generation!==t.generation||!active(now)){notice('Pending input cancelled because its session stopped or changed. It was not replayed.');return;}
        try{const count=await invoke('live_write',{id:t.id,generation:t.generation,data});if(count!==new TextEncoder().encode(data).length)notice('Only part of the input was accepted. Delivery is uncertain; inspect the original session before typing again.');}
        catch(e){notice(`Input not confirmed; it will not be retried: ${String(e)}`);}
      }).finally(()=>t.pending--);
    });
    return t;
  }
  // A key that opens a session or pastes into it may still be held down: Enter on a Board row, a tab, a session-list row, a
  // prompt chip or in the switcher, Ctrl+Shift+J, or Enter (Space on a button) on any other control of the Sessions page.
  // Until that key's keyup the focus stays on the control (or the session's tab, when the control was redrawn or is on
  // another page), never the terminal, and every repeat is dropped, so a held key cannot reach the CLI as input (a
  // repeated Enter would answer a waiting permission menu or submit a pasted prompt). The keyup then moves the focus into
  // the terminal, unless the person has moved the focus to another control meanwhile. A window blur ends the hold and
  // leaves the focus where it is.
  let held=null,heldFocus=false,heldEl=null;
  function hold(code,el){held=typeof code==='string'&&code?code:null;heldFocus=false;heldEl=held?(el||document.activeElement):null;}
  window.addEventListener('keydown',ev=>{
    if(held){if(ev.repeat||ev.code===held){ev.preventDefault();ev.stopImmediatePropagation();}return;}
    const t=ev.target;if(ev.repeat||!ev.code||!activates(ev)||!t?.closest||!t.closest('#live')||t.closest('.xterm,#live-terminal'))return;
    if(ev.key==='Enter'||t.closest('button,[role=tab],summary'))hold(ev.code,t);
  },true);
  // Where the focus waits while a key is held: the control itself, its redrawn session-list row, or the session's tab.
  function deferFocus(){
    heldFocus=true;const a=document.activeElement;
    if(a&&a===heldEl&&a.isConnected&&$('live').contains(a)&&!a.closest('.xterm,#live-terminal'))return;
    const id=heldEl?.dataset?.session,back=(id&&$('live-roster').querySelector(`[data-session="${CSS.escape(id)}"]`))||$('live-tabs').querySelector('[aria-selected=true]');
    heldEl=back||null;back?.focus();
  }
  // Every move of the focus into a terminal goes through here.
  function focusTerm(t){if(held){deferFocus();return;}t.term.focus();t.host.scrollIntoView({block:'nearest',inline:'nearest'});}
  window.addEventListener('keyup',ev=>{
    if(!held||ev.code!==held)return;held=null;const back=heldEl;heldEl=null;if(!heldFocus)return;heldFocus=false;
    const s=current(),tab=$('live-tabs').querySelector('[aria-selected=true]');
    const a=document.activeElement;
    if(s&&!$('live').hidden&&(!a||a===back||a===tab||a===document.body||!$('live').contains(a)))focusTerm(terminal(s));
  },true);
  window.addEventListener('blur',()=>{held=null;heldFocus=false;heldEl=null;});
  function select(id,focusTab){selected=id;openTab(id);recent=[id,...recent.filter(x=>x!==id)].slice(0,64);notice('');render();const s=current();if(s){const t=terminal(s);$('live-tabs').querySelector('[aria-selected=true]')?.scrollIntoView({block:'nearest',inline:'nearest'});if(focusTab){heldFocus=false;$('live-tabs').querySelector('[aria-selected=true]')?.focus();}else focusTerm(t);}}
  // A new state read patches the tabs, the bar and the lists in place and redraws an open switcher (only when something shown changed).
  // The switcher also shows the time since each state began, so its own signature includes that text and the `since` it sorts by.
  let stateSig='',swSig='';
  const swSigOf=()=>JSON.stringify(sessions.map(s=>{const st=stateOf(s);return[s.id,st.cls,st.word,st.idle,st.since??null,st.reason];}));
  SS.subscribe(()=>{
    const sig=JSON.stringify(sessions.map(s=>{const st=stateOf(s);return[s.id,st.cls,st.word,st.reason,!!st.fresh];}));
    if(sig!==stateSig){stateSig=sig;if(tabsLoaded&&!patchStates())renderStates();}else renderNeeds();
    if($('live-switcher').open&&swSigOf()!==swSig)swRender();
  });
  // One roster read at a time; a caller that arrives meanwhile waits for the read already running.
  let inflight=null;
  function refresh(){return inflight||(inflight=refreshNow().finally(()=>{inflight=null;}));}
  // A changed roster asks for a new state read too, and redraws an open switcher (its highlight stays on the same session).
  async function refreshNow(){if(refreshing)return;refreshing=true;const epoch=mutation;try{const next=await invoke('live_snapshot');if(epoch!==mutation)return;const sig=JSON.stringify(next);const same=sig===rosterSig;rosterSig=sig;sessions=next;if(!same)SS.read(true);if(!tabsLoaded){tabsLoaded=true;tabs=[...new Set([...(savedTabs??sessions.filter(active).map(s=>s.id)),...tabs])].filter(id=>sessions.some(s=>s.id===id));if(!selected)selected=tabs[0]??sessions[0]?.id??null;render();}else if(!same)render();if(!same&&$('live-switcher').open)swRender();}catch(e){notice(String(e));}finally{refreshing=false;}}
  function terminalTheme(){
    const css=getComputedStyle(document.documentElement),color=name=>css.getPropertyValue(name).trim();
    return {background:color('--bg'),foreground:color('--text'),cursor:color('--accent'),black:color('--surface'),red:color('--red'),green:color('--green'),yellow:color('--yellow'),blue:color('--accent'),magenta:color('--magenta'),cyan:color('--cyan'),white:color('--text'),brightBlack:color('--muted'),brightRed:color('--red'),brightGreen:color('--green'),brightYellow:color('--yellow'),brightBlue:color('--accent'),brightMagenta:color('--purple'),brightCyan:color('--cyan'),brightWhite:color('--text')};
  }
  function applyTerminalPrefs(){
    const p=AppPrefs.current;if(!p)return;
    for(const t of terminals.values()){t.term.options.fontSize=p.terminal_font_size;t.term.options.scrollback=p.terminal_scrollback;t.term.options.cursorBlink=p.terminal_cursor_blink;t.term.options.theme=terminalTheme();}
    requestAnimationFrame(()=>{const s=current();if(s)fit(terminal(s),s);});
  }
  function applyPreferences(p){
    if(lastPreferred!==p.preferred_provider){lastPreferred=p.preferred_provider;$('live-provider').value=p.preferred_provider;showTool();}
    if(!prefsInitialized){$('live-filter').value=p.remember_filters?p.live_provider_filter:'';prefsInitialized=true;}
    $('quick-buttons').replaceChildren();
    for(const preset of p.quick_prompts){const b=document.createElement('button');b.type='button';b.dataset.quick=preset.id;b.textContent=preset.label;$('quick-buttons').append(b);}
    applyTerminalPrefs();render();
  }
  window.addEventListener('agentview:preferences',e=>applyPreferences(e.detail));
  window.addEventListener('agentview:theme',applyTerminalPrefs);
  // Remembered inspections: the app restores the person's earlier Inspect when the same CLI file is unchanged (checked
  // natively: path, regular non-link file, not group/other writable, identity, SHA-256). It never runs the CLI here.
  const changedTools=new Map();
  async function loadTools(){try{const list=await invoke('live_tools');changedTools.clear();
    for(const t of list){if(t.changed)changedTools.set(t.provider,t);else{tools.set(t.provider,t);changedTools.delete(t.provider);}}
    showTool();}catch{}}
  window.addEventListener('agentview:navigate',e=>{if(e.detail==='sessions'){inspected=true;loadTools();refresh().then(checkFollow);render();}});
  // The Board opens a session's tab through these. They only select a tab or arm the existing Resume all button (it still
  // asks for its confirming click); nothing is started, typed or sent from here.
  // `resumable` is the Resume panel's own filter; the Board uses it to offer Resume all exactly when this page would.
  window.AppLive={
    resumable,
    // `key` is the KeyboardEvent.code that opened it, if any: the terminal gets the focus only after that key's keyup.
    hold,
    async open(id,key){if(key)hold(key);if(!okId(id))return false;AppNav.navigate('sessions');await refresh();if(!sessions.some(s=>s.id===id))return false;select(id);return true;},
    async resumeAll(){AppNav.navigate('sessions');await refresh();render();const b=$('live-resume-all');if(!b)return;if(!resumeAll&&!b.disabled)b.click();else b.focus();},
  };
  function showTool(){
    const provider=$('live-provider').value,tool=tools.get(provider);
    $('live-probe').textContent=`Inspect ${providerName(provider)} CLI`;
    const was=changedTools.get(provider);
    $('live-tool').textContent=tool?(tool.remembered?`${providerName(provider)}: remembered from your earlier Inspect: ${tool.executable} ${tool.version}, unchanged since (checked by hash). Review the project before starting.`:`${providerName(provider)} · ${tool.executable} · ${tool.version}. Review this tool and project before starting.`)
      :was?`${providerName(provider)} changed (${was.version} → ?): ${was.changed}. Inspect it again.`:`${providerName(provider)} has not been inspected. No process starts automatically.`;
    $('live-forget').hidden=!(tool&&tool.remembered);
    $('live-register').disabled=!tool;render();
  }
  $('live-provider').onchange=showTool;
  $('live-filter').onchange=()=>{render();AppPrefs.remember({live_provider_filter:$('live-filter').value});};
  $('live-probe').onclick=async()=>{const provider=$('live-provider').value;try{const tool=await invoke('live_probe',{provider});tools.set(provider,tool);changedTools.delete(provider);
    // A CLI refusal is dropped only when the session would now pass: the inspected CLI matches its saved one, or the
    // saved record may follow an inspected update (Settings › General). Otherwise it shows what the start will answer.
    const follow=!!AppPrefs.current?.follow_cli_updates;
    for(const [id,r] of [...refusals]){const s=sessions.find(x=>x.id===id);if(r.kind!=='cli'||s?.provider!==provider)continue;
      if(follow||(s.executable===tool.executable&&s.version===tool.version))refusals.delete(id);else refusals.set(id,{reason:REGISTER_AGAIN,kind:'register'});}
    showTool();inspected=true;await refresh();}catch(e){notice(String(e));}};
  $('live-forget').onclick=async()=>{const provider=$('live-provider').value;try{await invoke('live_forget_tool',{provider});tools.delete(provider);changedTools.delete(provider);showTool();notice(`${providerName(provider)}: the remembered inspection is deleted. Inspect it again before starting.`);}catch(e){notice(String(e));}};
  $('live-create').onsubmit=async event=>{event.preventDefault();if(busy)return;busy=true;mutation++;try{const s=await invoke('live_create',{provider:$('live-provider').value,label:$('live-label').value,projectDir:$('live-directory').value});selected=s.id;await refresh();notice('Project registered. Start explicitly after reviewing the directory and CLI above.');}catch(e){notice(String(e));}finally{busy=false;render();}};
  // Changes in the selected session's repository: files changed now and commits since the app started or resumed the session. Read-only git on the Rust side.
  let chgTimer=null,chgFor=null;
  async function loadChanges(){
    const s=current(),box=$('live-changes-body'),note=$('live-changes-note');
    if(!$('live-changes').open)return;
    if(!s){box.replaceChildren();note.textContent='Select a session.';return;}
    try{
      const r=await invoke('session_changes',{id:s.id});if(current()?.id!==s.id)return;
      const frag=document.createDocumentFragment();
      const h=document.createElement('p');h.textContent=`${r.repo} · branch ${r.branch||'unknown'} · ${r.total} changed file${r.total===1?'':'s'}${r.hidden_by_policy?` (${r.hidden_by_policy} hidden by the deny rules)`:''}`;frag.append(h);
      if(r.files.length){const ul=document.createElement('ul');for(const f of r.files.slice(0,100)){const li=document.createElement('li');li.textContent=`${f.state}  ${f.path}`;ul.append(li);}frag.append(ul);}
      const c=document.createElement('p');c.textContent=r.since_s!=null?`Commits since this session was started in this app run (${Math.max(1,Math.round(r.since_s/60))} min ago): ${r.commits.length}`:`Start time unknown after a restart; the latest ${r.commits.length} commits:`;frag.append(c);
      if(r.commits.length){const ul=document.createElement('ul');for(const k of r.commits){const li=document.createElement('li');li.textContent=`${k.id}  ${k.date}  ${k.subject}`;ul.append(li);}frag.append(ul);}
      box.replaceChildren(frag);note.textContent=r.note;
    }catch(e){box.replaceChildren();note.textContent=String(e);}
  }
  $('live-changes').addEventListener('toggle',()=>{clearInterval(chgTimer);chgTimer=null;if($('live-changes').open){loadChanges();chgTimer=setInterval(()=>{if(!document.hidden&&!$('live-changes').closest('[hidden]'))loadChanges();},10000);}});
  $('live-changes-reload').onclick=loadChanges;
  new MutationObserver(()=>{if(current()?.id!==chgFor){chgFor=current()?.id;loadChanges();}}).observe($('live-roster'),{childList:true,subtree:true,attributes:true});
  $('live-start').onclick=async()=>{const s=current();if(!s||busy)return;busy=true;mutation++;render();notice(`Starting ${providerName(s.provider)}; waiting for native session setup. Closing cancels startup.`);try{const started=await invoke('live_start',{id:s.id});sessions=sessions.map(item=>item.id===s.id?started:item);SS.read(true);$('live-setup').open=false;notice('Process launched. Follow native provider prompts; no prompt was sent automatically.');}catch(e){notice(`Launch failed: ${String(e)}`);await refresh();}finally{busy=false;render();if(current()?.id===s.id&&active(current()))focusTerm(terminal(current()));}};
  $('live-stop').onclick=async()=>{const s=current();if(!s||busy)return;busy=true;mutation++;render();try{await invoke('live_stop',{id:s.id,generation:s.generation});SS.read(true);await refresh();notice('Process stopped. Resume will use this saved ID; unsaved terminal input is not replayed.');}catch(e){notice(String(e));}finally{busy=false;render();}};
  async function copyText(text){
    try{await navigator.clipboard.writeText(text);return true;}catch{}
    const t=document.createElement('textarea');t.value=text;t.setAttribute('readonly','');t.style.cssText='position:fixed;left:-9999px;top:0';document.body.append(t);t.select();
    let ok=false;try{ok=document.execCommand('copy');}catch{}t.remove();return ok;
  }
  let termNoteTimer=null;
  function termNote(text){const n=$('term-note');n.textContent=text;clearTimeout(termNoteTimer);termNoteTimer=setTimeout(()=>{n.textContent='';},3000);}
  // The text of the terminal buffer; a line the terminal wrapped is joined back into one line so copied commands and paths stay whole.
  function bufferText(term,lastLines){
    const b=term.buffer.active,n=b.length,start=lastLines?Math.max(0,n-lastLines):0,out=[];
    for(let i=start;i<n;i++){const l=b.getLine(i);if(!l)continue;const t=l.translateToString(true);if(l.isWrapped&&out.length)out[out.length-1]+=t;else out.push(t);}
    while(out.length&&!out[out.length-1].trim())out.pop();
    return out.join('\n');
  }
  async function copyWith(get,empty,done){
    const s=current();if(!s)return;const t=terminal(s);const text=get(t.term);
    if(!text){termNote(empty);return;}
    termNote(await copyText(text)?done:'Could not copy. Select the text and press Ctrl+Shift+C.');focusTerm(t);
  }
  const copySelection=()=>copyWith(term=>term.hasSelection()?term.getSelection():'','Select some text in the terminal first.','Copied the selection.');
  async function pasteFromClipboard(){
    const s=current();if(!s||!active(s))return;const t=terminal(s);let text='';
    try{text=await navigator.clipboard.readText();}catch{termNote('The clipboard cannot be read here. Press Ctrl+V inside the terminal instead.');focusTerm(t);return;}
    // The toolbar and Ctrl+Shift+V paste one line and never its line ending: xterm turns a line break into Enter, which would send it.
    const one=clipLine(text);
    if(one===null){termNote('Paste has several lines — paste in the terminal itself to send it');focusTerm(t);return;}
    if(one)t.term.paste(one);focusTerm(t);
  }
  // One trailing line break is dropped; text that still holds a line break or a control character (C0 except tab, DEL, C1, so no escape sequence either) gives null.
  function clipLine(text){const one=text.replace(/(\r\n|\n|\r)$/,'');return /[\u0000-\u0008\u000a-\u001f\u007f-\u009f\u2028\u2029]/.test(one)?null:one;}
  $('term-copy-sel').onclick=copySelection;
  $('term-copy-last').onclick=()=>copyWith(term=>bufferText(term,100),'There is no output yet.','Copied the last 100 lines.');
  $('term-copy-all').onclick=()=>copyWith(term=>bufferText(term,0),'There is no output yet.','Copied all output kept in the terminal.');
  $('term-paste').onclick=pasteFromClipboard;
  // At a narrow width the bar hides its copy buttons; the ⋯ menu then offers the two that have no key (CSS shows them).
  $('live-more-copy-last').onclick=()=>{morePanel(false);$('term-copy-last').click();};
  $('live-more-copy-all').onclick=()=>{morePanel(false);$('term-copy-all').click();};
  try{$('term-copy-on-select').checked=localStorage.getItem('agentview.copyOnSelect')==='1';}catch{}
  $('term-copy-on-select').onchange=()=>{try{localStorage.setItem('agentview.copyOnSelect',$('term-copy-on-select').checked?'1':'0');}catch{}};
  function pastePrompt(text){
    const s=current();if(!active(s)||busy){notice('Select a running coordinator first.');return;}
    if(!text.trim()||text.length>4000||/[\u0000-\u001f\u007f-\u009f\u061c\u200b\u200e\u200f\u2060\u2028-\u202e\u2066-\u2069\ufeff]/.test(text)){notice('Use a single-line prompt without control characters.');return;}
    const t=terminal(s);focusTerm(t);t.term.paste(text);
    notice(`Pasted into ${providerName(s.provider)} · ${s.label}. Review it in the native prompt; Enter was not added.`);
  }
  const quick=button=>{const p=AppPrefs.current?.quick_prompts.find(p=>p.id===button.dataset.quick);if(p)pastePrompt(p.prompt);};
  $('quick-buttons').onclick=e=>{const button=e.target.closest('[data-quick]');if(button)quick(button);};
  // A chip opened by a key pastes at once; the focus stays on the chip until that key is released (hold), so a held Enter cannot submit the text.
  $('quick-buttons').onkeydown=e=>{const button=e.target.closest('[data-quick]');if(button&&!button.disabled)keyOpen(e,button,()=>quick(button));};
  $('live-paste-custom').onclick=()=>pastePrompt($('live-custom').value);
  const mutate=async(command,args,done)=>{if(busy)return;busy=true;mutation++;render();try{const next=await invoke(command,args);sessions=sessions.map(x=>x.id===next.id?next:x);rosterSig='';notice(done);}catch(e){notice(String(e));}finally{busy=false;confirming=false;render();}};
  $('live-rename-form').onsubmit=e=>{e.preventDefault();const s=current();if(s)mutate('live_rename',{id:s.id,label:$('live-rename').value},'Renamed. Claude Code shows the new name the next time the session starts.');};
  function removeUi(on){$('live-remove').hidden=on;$('live-remove-note').hidden=!on;$('live-remove-confirm').hidden=!on;$('live-remove-cancel').hidden=!on;}
  $('live-remove').onclick=()=>{const s=current();if(!s)return;$('live-remove-confirm').textContent=`Confirm: remove ${s.label||'this project'} from this app`;removeUi(true);};
  $('live-remove-cancel').onclick=()=>removeUi(false);
  $('live-remove-confirm').onclick=async()=>{
    const s=current();if(!s||busy)return;busy=true;mutation++;
    try{await invoke('live_remove',{id:s.id});for(const [key,t] of terminals){if(t.id===s.id){t.term.dispose();t.host.remove();terminals.delete(key);}}
      sessions=sessions.filter(x=>x.id!==s.id);selected=sessions.length?sessions[0].id:null;rosterSig='';notice(`Removed ${s.label||'the project'} from this app. Your project folder and its history were not touched.`);}
    catch(e){notice(String(e));}
    finally{busy=false;removeUi(false);render();}};
  $('live-remote-enable').onclick=()=>{confirming=true;$('live-remote-enable').hidden=true;$('live-remote-note').hidden=false;$('live-remote-confirm').hidden=false;$('live-remote-cancel').hidden=false;};
  $('live-remote-cancel').onclick=()=>{confirming=false;render();};
  $('live-remote-confirm').onclick=()=>{const s=current();if(s)mutate('live_set_remote',{id:s.id,enabled:true},'Remote Control will be on the next time this session starts.');};
  $('live-remote-disable').onclick=()=>{const s=current();if(s)mutate('live_set_remote',{id:s.id,enabled:false},'Remote Control is off for the next start.');};
  // Terminal-first layout: everything that is not the terminal is one line, a closed drop-down or a toggle.
  // Per-viewer conveniences in localStorage (may be unavailable; the defaults then apply): the session list and the prompt chips.
  const pref=(k,v)=>{try{if(v===undefined)return localStorage.getItem(k);localStorage.setItem(k,v);}catch{}return null;};
  function morePanel(on){$('live-more-panel').hidden=!on;$('live-more').setAttribute('aria-expanded',String(on));if(!on)removeUi(false);}
  $('live-more').onclick=()=>{const on=$('live-more-panel').hidden;morePanel(on);if(on){$('live-setup').open=false;$('live-more-panel').querySelector('button:not(:disabled):not([hidden]),input:not(:disabled)')?.focus();}};
  $('live-more-resume').onclick=()=>{morePanel(false);$('live-start').click();};
  function showRoster(on){$('live-side').hidden=!on;$('live-layout').dataset.roster=on?'on':'off';const b=$('live-roster-toggle');b.setAttribute('aria-pressed',String(on));b.title=on?'Hide the session list':'Show the session list beside the terminal';}
  showRoster(pref('agentview.liveRoster')==='on');
  $('live-roster-toggle').onclick=()=>{const on=$('live-side').hidden;showRoster(on);pref('agentview.liveRoster',on?'on':'off');};
  function showQuick(on){$('live-quick').hidden=!on;$('live-quick-toggle').setAttribute('aria-expanded',String(on));}
  showQuick(pref('agentview.liveQuick')==='on');
  $('live-quick-toggle').onclick=()=>{const on=$('live-quick').hidden;showQuick(on);pref('agentview.liveQuick',on?'on':'off');};
  $('live-setup').addEventListener('toggle',()=>{if($('live-setup').open){morePanel(false);if(!tools.size)$('live-probe').focus();else $('live-label').focus();}});
  // A click outside the New session panel or the ⋯ menu closes it; Esc does too (not inside the terminal, where Esc belongs to the CLI).
  document.addEventListener('pointerdown',e=>{
    if($('live').hidden)return;
    if($('live-setup').open&&!$('live-setup').contains(e.target)&&!e.target.closest?.('dialog'))$('live-setup').open=false;
    if(!$('live-more-panel').hidden&&!$('live-more-panel').contains(e.target)&&e.target!==$('live-more'))morePanel(false);
  });
  document.addEventListener('keydown',e=>{
    // Focus inside an open <details> (the drop-down itself, Changes, templates): the page-wide Esc handler closes that one layer.
    if($('live').hidden||e.key!=='Escape'||e.target.closest?.('.xterm,dialog,details[open]'))return;
    if(!$('live-more-panel').hidden){morePanel(false);$('live-more').focus();}
    else if($('live-setup').open){$('live-setup').open=false;$('live-setup').querySelector('summary').focus();}
  });
  // The Live page fills the window below its own top: the terminal takes whatever the one-line bars leave.
  function sizeLive(){if($('live').hidden)return;const top=Math.max(0,Math.round($('live').getBoundingClientRect().top+window.scrollY));$('live').style.setProperty('--live-top',`${top}px`);}
  window.addEventListener('resize',sizeLive);AppNav.onShow('sessions',()=>requestAnimationFrame(sizeLive));
  new ResizeObserver(sizeLive).observe(document.querySelector('main'));
  // One fit per frame for the visible terminal, shared by the resize observer and the display scale watch below.
  let fitFrame=0,redraw=false,scaleQuery=null;
  function queueFit(again){redraw=redraw||again;if(fitFrame)return;
    fitFrame=requestAnimationFrame(()=>{fitFrame=0;const r=redraw;redraw=false;const s=current();if(!s)return;const t=terminal(s);fit(t,s);if(r&&!t.host.hidden)t.term.refresh(0,t.term.rows-1);});}
  new ResizeObserver(()=>queueFit(false)).observe($('live-terminal'));
  // Display scaling (another monitor, a new fractional scale) changes devicePixelRatio without resizing the element: refit and
  // redraw the visible terminal then. One media query for the current ratio, re-armed after each change; no timer. xterm
  // re-measures its cells in its own listener for the same change, which runs after this one, so the fit waits for the next
  // frame (fitting here would read the old cell height and could clip the bottom row). Background tabs refit when shown.
  (function watchScale(){scaleQuery=matchMedia(`(resolution: ${devicePixelRatio}dppx)`);scaleQuery.addEventListener('change',()=>{watchScale();queueFit(true);},{once:true});})();
  window.AppLive.scaleQuery=()=>scaleQuery;
  // Quick switcher: Ctrl+K anywhere except inside a terminal (there Ctrl+K belongs to the CLI) and the Notes page (its own page jump).
  // Lists sessions by name with their state; typing filters, Up/Down move, Enter opens that session's tab, Esc closes. Never sends input.
  // The highlight follows a session, not a row: a state change that reorders the list keeps the same session highlighted.
  let recent=[],swItems=[],swAt=0,swId=null,swBack=null;
  const swDialog=$('live-switcher'),swInput=$('live-switch-input'),swList=$('live-switch-list');
  function swRender(){
    const q=swInput.value.trim().toLowerCase(),cut=sharedSuffix();
    // Matches the short name, then the project folder; not the shared suffix or the provider, which every row has.
    swItems=sessions.map(s=>{const st=stateOf(s),name=shortOf(s,cut),full=s.display_name||s.label||'',at=name.toLowerCase().indexOf(q),dir=String(s.project_dir||'').split('/').pop().toLowerCase();
      return{s,st,name,full,at,hit:!q||at>=0||dir.includes(q)};}).filter(x=>x.hit)
      // Sessions that need you first (waiting longest first), then the ones opened most recently, then the Board's order.
      .sort((a,b)=>(b.st.cls==='needs_you')-(a.st.cls==='needs_you')||(a.st.cls==='needs_you'?(a.st.since??0)-(b.st.since??0):0)
        ||((i=>i<0?1e9:i)(recent.indexOf(a.s.id))-(i=>i<0?1e9:i)(recent.indexOf(b.s.id)))||a.st.rank-b.st.rank||a.name.localeCompare(b.name));
    // The highlight follows its session when a state read re-sorts the rows; only if that session is no longer listed does it stay at the same place.
    const kept=swItems.findIndex(x=>x.s.id===swId);swAt=kept>=0?kept:Math.min(swAt,Math.max(0,swItems.length-1));swId=swItems[swAt]?.s.id??null;swSig=swSigOf();swList.replaceChildren();
    swItems.forEach((x,i)=>{
      const li=document.createElement('li');li.id=`live-sw-${i}`;li.setAttribute('role','option');li.setAttribute('aria-selected',String(i===swAt));li.dataset.session=x.s.id;
      const n=document.createElement('span');n.className='live-row-name';
      if(q&&x.at>=0){const u=document.createElement('u');u.textContent=x.name.slice(x.at,x.at+q.length);n.append(x.name.slice(0,x.at),u,x.name.slice(x.at+q.length));}else n.textContent=x.name;
      // `● name   state   idle 4m`: the state word in its colour, then the time since that state began (empty while working).
      const w=document.createElement('span');w.className='live-row-state';w.dataset.state=x.st.cls;w.textContent=x.st.cls==='idle'?'idle':x.st.word;
      const k=document.createElement('span');k.className='live-row-idle';k.textContent=x.st.idle;
      li.title=`${x.full} · ${providerName(x.s.provider)} · ${x.st.word}${x.st.reason?` (${x.st.reason})`:''}`;
      li.append(dotEl(x.st),n,w,k);li.onclick=()=>swOpen(i);swList.append(li);
    });
    if(!swItems.length){const li=document.createElement('li');li.className='muted';li.textContent=sessions.length?'No session matches.':'No sessions yet. Press + on the Sessions page to register one.';swList.append(li);}
    swInput.setAttribute('aria-activedescendant',swItems.length?`live-sw-${swAt}`:'');
    swList.querySelector('[aria-selected=true]')?.scrollIntoView({block:'nearest'});
  }
  async function openSwitcher(){
    if(swDialog.open)return;swBack=document.activeElement;swInput.value='';swAt=0;swId=null;
    try{swDialog.showModal();}catch{return;}
    SS.watch('switcher',true);swRender();swInput.focus();await Promise.all([refresh(),SS.read()]);if(swDialog.open)swRender();
  }
  function swOpen(i,e){
    const x=swItems[i];if(!x)return;if(e?.type==='keydown')hold(e.code||e.key);swDialog.close();swBack=null;
    if($('live').hidden)AppNav.navigate('sessions');
    select(x.s.id);
  }
  swInput.addEventListener('input',()=>{swAt=0;swId=null;swRender();});
  swInput.addEventListener('keydown',e=>{
    if(e.key==='ArrowDown'||e.key==='ArrowUp'){e.preventDefault();if(swItems.length){swAt=(swAt+(e.key==='ArrowDown'?1:-1)+swItems.length)%swItems.length;swId=swItems[swAt].s.id;swRender();}}
    else if(e.key==='Enter'){e.preventDefault();swOpen(swAt,e);}
    else if(e.key==='Escape'){e.preventDefault();e.stopPropagation();swDialog.close();}
  });
  swDialog.addEventListener('click',e=>{if(e.target===swDialog)swDialog.close();});
  swDialog.addEventListener('close',()=>{SS.watch('switcher',false);if(swBack&&document.contains(swBack))swBack.focus?.();swBack=null;});
  $('live-switch').onclick=openSwitcher;
  document.addEventListener('keydown',e=>{
    if(!(e.ctrlKey||e.metaKey)||e.altKey||e.shiftKey||e.key.toLowerCase()!=='k')return;
    if(e.target.closest?.('.xterm,#live-terminal')||!$('notes').hidden||document.querySelector('dialog[open]'))return;
    e.preventDefault();openSwitcher();
  });
  // The roster (and so every background tab's state) refreshes every 5 s; only the visible terminal polls faster (below).
  // An open switcher keeps reading the roster too, on any page; its state reads come from the one 5 s schedule in states.js
  // (SS.watch above), never from a timer here. It redraws when either changes (refreshNow, SS.subscribe); the highlight stays
  // on the same session.
  setInterval(()=>{if(document.hidden)return;if((swDialog.open||inspected&&!$('live').hidden)&&!busy)refresh();},5000);
  setInterval(()=>{if(!document.hidden&&inspected&&!busy)checkFollow();},5000);
  // Adaptive terminal poll: 120 ms while output flows, backing off to 1 s when idle; paused while the window is hidden.
  async function pollTerminal(){
    const s=current();if(document.hidden||polling||!s||$('live').hidden||!s.generation)return 500;polling=true;const t=terminal(s),key=`${s.id}:${s.generation}`;
    try{const result=await invoke('live_read',{id:s.id,generation:s.generation,offset:t.offset});
      if(selected!==s.id||current()?.generation!==s.generation||terminals.get(key)!==t)return;
      if(result.truncated){t.term.reset();notice('Older terminal output was dropped from the bounded memory buffer.');}
      const bin=atob(result.data),bytes=new Uint8Array(bin.length);for(let i=0;i<bin.length;i++)bytes[i]=bin.charCodeAt(i);
      t.quiet=bytes.length?0:(t.quiet||0)+1;if(bytes.length)t.term.write(bytes);t.offset=result.next_offset;
      if(!result.running&&active(s))await refresh();
    }catch(e){notice(`Terminal unavailable: ${String(e)}`);}finally{polling=false;}
    const q=terminals.get(key)?.quiet||0;return q<5?120:q<20?300:1000;
  }
  // Tab keys (Live page only). Ctrl+PageUp/PageDown cycle, Ctrl+Shift+PageUp/PageDown move the active tab, Alt+1..9 jump. These combos are
  // taken before the terminal sees them; every other key reaches the terminal unchanged. Alt+1..9 jumps tabs only while the focus is in
  // the terminal or the tab strip; elsewhere it keeps opening sidebar pages.
  window.addEventListener('keydown',ev=>{
    if($('live').hidden||ev.metaKey||!tabs.length||modalOpen())return;
    const i=tabs.indexOf(selected);let handled=false;
    if(ev.ctrlKey&&!ev.altKey&&(ev.key==='PageUp'||ev.key==='PageDown')){
      const d=ev.key==='PageUp'?-1:1;handled=true;
      if(ev.shiftKey){if(i>=0)moveTab(selected,d);}else select(tabs[((i<0?0:i)+d+tabs.length)%tabs.length]);
    }else if(ev.altKey&&!ev.ctrlKey&&!ev.shiftKey&&/^Digit[1-9]$/.test(ev.code)&&ev.target.closest?.('.xterm,#live-terminal,#live-tabbar')){
      handled=true;const n=Number(ev.code.slice(5))-1;if(n<tabs.length)select(tabs[n]);
    }
    if(handled){ev.preventDefault();ev.stopPropagation();}
  },true);
  // A mouse wheel scrolls the tab strip sideways; when the strip changes width the active tab is brought back into view.
  new ResizeObserver(()=>activeInView()).observe($('live-tabs'));
  $('live-tabs').addEventListener('wheel',e=>{const t=$('live-tabs');if(t.scrollWidth>t.clientWidth&&Math.abs(e.deltaY)>Math.abs(e.deltaX)){t.scrollLeft+=e.deltaY;e.preventDefault();}},{passive:false});
  $('live-tab-add').onchange=()=>{const id=$('live-tab-add').value;if(okId(id))select(id);};
  document.addEventListener('visibilitychange',()=>{if(!document.hidden)wakePoll();});
  wakePoll=()=>{const s=current(),t=s&&terminals.get(`${s.id}:${s.generation}`);if(t)t.quiet=0;if(sleeper)sleeper();};
  // Optional resume at startup (Settings › General, off by default). Runs once per app start, after the remembered CLI inspections
  // are restored, and only when nothing runs yet. It resumes the sessions that were running when the app last closed: interrupted
  // ones (crash, reboot) and ones the app itself stopped while closing (exit_info CLOSED). Sessions the person stopped, or that
  // ended by themselves, stay stopped. Each close clears the marks of earlier ones and turns an interruption not resumed in that
  // run into a plain stop (sessions store), so only the last close counts. A refusal is listed and never retried.
  const autoCandidate=s=>s.status==='interrupted'||(s.status==='stopped'&&s.exit_info===CLOSED&&!!s.provider_session_id);
  async function autoResume(){
    if(autoDone)return;autoDone=true;
    // Decided on the first page load of this app start, whatever the setting is then: a later reload (a bundle import that
    // turns the setting on) never resumes in the middle of a run. If sessionStorage cannot be read or written, this load is
    // treated as already resumed: no automatic resume rather than one on every reload.
    let first=false;try{const seen=sessionStorage.getItem(AUTOKEY);sessionStorage.setItem(AUTOKEY,'1');first=!seen;}catch{}
    if(!first)return;
    const p=await AppPrefs.ready.catch(()=>null);if(!p?.settings?.resume_on_start)return;
    await toolsReady;
    let list;try{list=await invoke('live_snapshot');}catch(e){notice(`Resume at startup skipped: ${String(e)}`);return;}
    if(list.some(s=>['running','launching','bootstrapping'].includes(s.status))){notice('Resume at startup skipped: sessions are already running in this app.');return;}
    const todo=list.filter(autoCandidate);if(!todo.length)return;
    while(busy)await new Promise(r=>setTimeout(r,250));
    sessions=sessions.length?sessions:list;await resumeSessions(todo,2000,true);
  }
  toolsReady=loadTools();autoResume();
  (async function loop(){for(;;){const ms=(await pollTerminal().catch(()=>500))||120;await new Promise(r=>{sleeper=r;setTimeout(r,ms);});}})();
})();
