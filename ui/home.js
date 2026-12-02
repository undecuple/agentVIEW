'use strict';
// Board, the home page: who needs you now. One row per registered session from `live_states` (terminal tail and session
// log, no hooks needed), waiting sessions first. Rows are patched in place by data-id; one read every 5 s while the Board
// is shown and the window is visible. It only reads: opening a row shows that session's tab, nothing is typed or sent.
(() => {
  const $=id=>document.getElementById(id),invoke=(c,a={})=>AppIPC.invoke(c,a);
  const ORDER=['needs_you','stuck','working','idle','stopped','refused'];
  // Status language shared with the tabs: a dot (filled = active, hollow = quiet, ✕ = cannot start) and always a word.
  const NAME={needs_you:'needs you',stuck:'stuck',working:'working',idle:'idle',stopped:'stopped',refused:"can't start"};
  const DOT={needs_you:'●',stuck:'●',working:'●',idle:'○',stopped:'○',refused:'✕'};
  let rows=null,resumable=0,error='',timer=null,reading=null,last=null;
  const shown=()=>!$('home').hidden;
  const dur=s=>s<60?`${s}s`:s<3600?`${Math.floor(s/60)}m`:s<172800?`${Math.floor(s/3600)}h`:`${Math.floor(s/86400)}d`;
  const rank=r=>{const i=ORDER.indexOf(r.state);return i<0?ORDER.indexOf('working'):i;};
  // Waiting longest first inside a state, then by name, so rows do not jump between reads.
  const sorted=list=>[...list].sort((a,b)=>rank(a)-rank(b)||a.since-b.since||a.label.localeCompare(b.label));
  const set=(el,text)=>{if(el.textContent!==text)el.textContent=text;};
  const waiting=()=>sorted(rows||[]).filter(r=>r.state==='needs_you');
  function open(id,key){last=id;if(window.AppLive)AppLive.open(id,key);}
  function row(id){
    const tr=document.createElement('tr');tr.dataset.id=id;tr.tabIndex=0;tr.className='home-row';
    for(let i=0;i<4;i++)tr.append(document.createElement('td'));
    const dot=document.createElement('span'),word=document.createElement('span');dot.className='home-dot';dot.setAttribute('aria-hidden','true');word.className='home-word';
    tr.children[0].append(dot,' ',word);tr.children[0].className='home-state';tr.children[1].className='home-name';tr.children[2].className='home-idle';tr.children[3].className='home-line';
    tr.onclick=()=>open(id);
    // Opened by a key: the terminal is focused only after that key is released (see AppLive.hold), so a held Enter never
    // reaches the CLI. A repeat is never an open.
    tr.onkeydown=e=>{if(e.key==='Enter'&&!e.altKey&&!e.ctrlKey&&!e.metaKey){e.preventDefault();if(!e.repeat)open(id,e.code||'Enter');}};
    return tr;
  }
  function render(){
    const body=$('home-body'),list=sorted(rows||[]),now=Math.floor(Date.now()/1000),focused=document.activeElement;
    const count=s=>list.filter(r=>r.state===s).length;
    if(window.AppNav)AppNav.setCount('board',count('needs_you'));
    if(!shown())return;
    counts(rows?[['needs_you',count('needs_you'),'need you'],['working',count('working'),'working'],['stopped',count('stopped'),'stopped']]:[]);
    const empty=error?'Session states could not be read — open the Board again to retry'
      :rows&&!rows.length?'No sessions yet — + New session on the Sessions page':'';
    set($('home-empty'),empty);$('home-empty').title=error;$('home-empty').hidden=!empty;$('home-table').hidden=!list.length;
    // Offered exactly when the Sessions page's Resume all would offer something (the same filter, from live.js).
    $('home-resume').hidden=!resumable;set($('home-resume'),`Resume all (${resumable})`);
    const keep=new Set(list.map(r=>r.id));
    for(const tr of [...body.children])if(!keep.has(tr.dataset.id))tr.remove();
    list.forEach((r,i)=>{
      const tr=[...body.children].find(x=>x.dataset.id===r.id)||row(r.id),[st,name,idle,line]=tr.children;
      const state=NAME[r.state]?r.state:'working';
      tr.dataset.state=state;set(st.children[0],DOT[state]);set(st.children[1],NAME[state]);set(name,r.label);
      set(idle,state==='working'?'—':dur(Math.max(0,now-r.since)));
      set(line,[...((r.last_line_redacted||'').trim()||'—')].slice(0,80).join(''));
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
  function note(text){const el=$('home-counts');el.dataset.key='';el.textContent=text;}
  // One live_states read (plus the roster, for the Resume all filter); concurrent callers share it.
  function read(){
    return reading||(reading=Promise.all([invoke('live_states'),invoke('live_snapshot').catch(()=>null)]).then(([list,roster])=>{
      rows=Array.isArray(list)?list:[];error='';
      if(Array.isArray(roster)&&window.AppLive?.resumable)resumable=roster.filter(AppLive.resumable).length;
    },e=>{error=String(e);}).finally(()=>{reading=null;render();}));
  }
  function tick(){if(!document.hidden&&shown())read();}
  function start(){stop();read();timer=setInterval(tick,5000);}
  function stop(){clearInterval(timer);timer=null;}
  AppNav.onShow('board',start);
  window.addEventListener('agentview:navigate',e=>{if(e.detail!=='board')stop();});
  document.addEventListener('visibilitychange',()=>{if(!document.hidden&&shown())read();});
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
  window.AppBoard={badge(){if(!shown()&&!document.hidden)return read();}};
})();
