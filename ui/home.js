'use strict';
// Board, the home page: who needs you now. One row per registered session from `live_states` (terminal tail and session
// log, no hooks needed), waiting sessions first. Rows are patched in place by data-id; the read is the shared one in
// states.js (every 5 s while the Board or Sessions is shown and the window is visible), so the tabs show the same states. It only reads: opening a row shows that session's tab, nothing is typed or sent.
// The optional Context column comes from the usage reading in usage.js (refreshed at most once every 5 min while shown).
(() => {
  const $=id=>document.getElementById(id),invoke=(c,a={})=>AppIPC.invoke(c,a);
  // The status language (words, dots, order) and the one live_states read are shared with the tabs and the switcher (states.js).
  const S=window.AppStates,NAME=S.NAME,DOT=S.DOT;
  let rows=null,resumable=0,error='',last=null,roster=null;
  const shown=()=>!$('home').hidden;
  const sorted=S.sorted;
  const set=(el,text)=>{if(el.textContent!==text)el.textContent=text;};
  const waiting=()=>S.waiting();
  function open(id,key){last=id;if(window.AppLive)AppLive.open(id,key);}
  function row(id){
    const tr=document.createElement('tr');tr.dataset.id=id;tr.tabIndex=0;tr.className='home-row';
    for(let i=0;i<5;i++)tr.append(document.createElement('td'));
    const dot=document.createElement('span'),word=document.createElement('span');dot.className='home-dot';dot.setAttribute('aria-hidden','true');word.className='home-word';
    tr.children[0].append(dot,' ',word);tr.children[0].className='home-state';tr.children[1].className='home-name';tr.children[2].className='home-idle';tr.children[3].className='home-line';tr.children[4].className='home-ctx';
    tr.onclick=()=>open(id);
    // Opened by a key: the terminal is focused only after that key is released (see AppLive.hold), so a held Enter never
    // reaches the CLI. A repeat is never an open.
    tr.onkeydown=e=>{if(e.key==='Enter'&&!e.altKey&&!e.ctrlKey&&!e.metaKey){e.preventDefault();if(!e.repeat)open(id,e.code||'Enter');}};
    return tr;
  }
  function render(){
    rows=S.rows;error=S.error;
    if(!shown())return;
    const body=$('home-body'),list=sorted(rows||[]),focused=document.activeElement;
    const count=s=>list.filter(r=>r.state===s).length;
    counts(rows?[['needs_you',count('needs_you'),'need you'],['working',count('working'),'working'],['stopped',count('stopped'),'stopped']]:[]);
    const empty=error?'Session states could not be read — open the Board again to retry'
      :rows&&!rows.length?'No sessions yet — + New session on the Sessions page':'';
    set($('home-empty'),empty);$('home-empty').title=error;$('home-empty').hidden=!empty;$('home-table').hidden=!list.length;
    renderResume();
    // The Context column appears only once a session has a context figure (from the Usage page's reading, see usage.js).
    const U=window.AppUsage,anyCtx=!!U&&list.some(r=>U.context(r.id));
    if(($('home-table').dataset.ctx==='on')!==anyCtx){if(anyCtx)$('home-table').dataset.ctx='on';else delete $('home-table').dataset.ctx;}
    const keep=new Set(list.map(r=>r.id));
    for(const tr of [...body.children])if(!keep.has(tr.dataset.id))tr.remove();
    list.forEach((r,i)=>{
      const tr=[...body.children].find(x=>x.dataset.id===r.id)||row(r.id),[st,name,idle,line,ctx]=tr.children;
      const state=NAME[r.state]?r.state:'working';
      tr.dataset.state=state;set(st.children[0],DOT[state]);set(st.children[1],NAME[state]);set(name,r.label);
      // The dot pulses once when the session enters needs you, not again when the Board is shown later.
      st.children[0].classList.toggle('pulse',S.fresh(r.id));
      set(idle,state==='working'?'—':S.dur(Math.max(0,Math.floor(Date.now()/1000)-r.since)));
      set(line,[...((r.last_line_redacted||'').trim()||'—')].slice(0,80).join(''));
      {const c=anyCtx?U.context(r.id):null;set(ctx,c?c.text:anyCtx?'n/a':'');ctx.dataset.high=String(!!c&&c.high);const t=c?c.title:'';if(ctx.title!==t)ctx.title=t;}
      const since=new Date(r.since*1000).toLocaleString(),tip=`${NAME[state]} since ${since}: ${r.reason}`;
      if(tr.title!==tip){tr.title=tip;tr.setAttribute('aria-label',`${r.label}, ${NAME[state]}, ${r.reason}. Enter opens its terminal.`);}
      if(body.children[i]!==tr)body.insertBefore(tr,body.children[i]||null);
    });
    if(focused&&focused.classList?.contains('home-row')&&document.activeElement!==focused&&focused.isConnected)focused.focus();
  }
  // Header line: each count in its state colour. Rebuilt only when a number changes; `note` replaces it for one message.
  function counts(parts){
    const el=$('home-counts'),key=JSON.stringify(parts);if(el.dataset.key===key)return;el.dataset.key=key;el.replaceChildren();
    parts.forEach(([state,n,word],i)=>{if(i)el.append(' · ');const b=document.createElement('span');b.className='home-count';b.dataset.state=state;b.textContent=String(n);el.append(b,` ${word}`);});
  }
  // Offered exactly when the Sessions page's Resume all would offer something (the same filter, from live.js).
  function renderResume(){$('home-resume').hidden=!resumable;set($('home-resume'),`Resume all (${resumable})`);}
  function note(text){const el=$('home-counts');el.dataset.key='';el.textContent=text;}
  // The roster (for the Resume all filter) is read with each state read while the Board is shown; concurrent callers share it.
  // The state rows are painted as soon as the states arrive; only Resume all waits for the roster.
  function readRoster(){
    return roster||(roster=invoke('live_snapshot').then(list=>{if(Array.isArray(list)&&window.AppLive?.resumable)resumable=list.filter(AppLive.resumable).length;},()=>{}).finally(()=>{roster=null;}));
  }
  const resumeLater=()=>readRoster().then(()=>{if(shown())renderResume();});
  function read(){return Promise.all([S.read(),shown()?resumeLater():null]);}
  S.subscribe(()=>{render();if(shown())resumeLater();});
  // usage.js loads after this file and announces each new usage reading with this event.
  window.addEventListener('agentview:usage',render);
  AppNav.onShow('board',()=>{render();resumeLater();});
  $('home-resume').onclick=()=>{if(window.AppLive)AppLive.resumeAll();};
  // The next session that needs you after the given id (the row focused, or the one opened last), wrapping around; the
  // first waiting session when that id is not waiting. Null when nothing waits.
  function next(after){const w=waiting();if(!w.length)return null;const i=w.findIndex(r=>r.id===after);return w[(i+1)%w.length];}
  const typing=t=>t&&t.closest&&t.closest('input,textarea,select,[contenteditable=""],[contenteditable=true],.xterm,#live-terminal');
  document.addEventListener('keydown',e=>{
    if(!shown()||e.key!=='n'||e.altKey||e.ctrlKey||e.metaKey||typing(e.target))return;
    const cur=document.activeElement?.closest?.('.home-row')?.dataset.id??last,r=next(cur);e.preventDefault();
    if(!r){note(rows?'0 need you · nothing is waiting for you':'Reading…');return;}
    $('home-body').querySelector(`tr[data-id="${CSS.escape(r.id)}"]`)?.focus();
  });
  // Ctrl+Shift+J from any page opens the next waiting session's tab, never while the focus is inside a terminal (the CLI
  // gets that key there). It reads the states fresh; with nothing waiting it shows the Board.
  window.addEventListener('keydown',async e=>{
    if(!(e.ctrlKey&&e.shiftKey&&!e.altKey&&!e.metaKey&&(e.code==='KeyJ'||e.key==='J'||e.key==='j')))return;
    if(e.target&&e.target.closest&&e.target.closest('.xterm,#live-terminal'))return;
    if(document.querySelector('dialog[open]'))return;
    e.preventDefault();if(e.repeat)return;
    // Held from this keydown, before the read, so a keyup that arrives while it runs still ends the hold.
    const key=e.code||'KeyJ';window.AppLive?.hold(key);
    await read();const r=next(last);
    if(r)open(r.id);else AppNav.navigate('board');
  },true);
  // Keeps the sidebar badge current while another page is shown (called from navcounts.js on its 20 s tick).
  window.AppBoard={badge(){return S.background();}};
})();
