'use strict';
// Flow: what each session's subagents are doing. One line per subagent (state, type and description, model, tokens, time), grouped under
// a one-line total per session, from `subagents_report` (Claude Code's own session folders; no hook, never prompts or outputs).
// One shared 5 s tick drives this card and the Files and Tasks cards; it runs only while Flow is shown and the window is visible.
(() => {
  const $=id=>document.getElementById(id),invoke=(c,a={})=>AppIPC.invoke(c,a);
  const MAX_ROWS=150,TICK_MS=5000;
  let frozen=false,last=null,prefsInitialized=false;
  // Sessions whose folded "done" line was opened; kept while the page lives.
  const opened=new Set();
  // The shared tick: every registered loader runs once when Flow is shown (or the window becomes visible again) and then every 5 s.
  // A loader still running from the last tick is skipped, so a slow read never piles up.
  const loaders=new Set(),busy=new Set();let timer=null;
  const shown=()=>!$('flow').hidden;
  function run(){for(const fn of loaders){if(busy.has(fn))continue;busy.add(fn);Promise.resolve().then(fn).catch(()=>{}).finally(()=>busy.delete(fn));}}
  function arm(){const on=shown()&&!document.hidden;if(on&&!timer)timer=setInterval(run,TICK_MS);else if(!on&&timer){clearInterval(timer);timer=null;}}
  window.AppFlowTick={add(fn){loaders.add(fn);},running:()=>!!timer};
  window.addEventListener('agentview:navigate',e=>{if(e.detail==='flow'){frozen=false;run();}arm();});
  document.addEventListener('visibilitychange',()=>{if(!document.hidden&&shown()&&!timer)run();arm();});

  const ago=s=>s==null?'?':s<60?`${s}s ago`:s<3600?`${Math.round(s/60)} min ago`:s<86400?`${Math.round(s/3600)} h ago`:`${Math.round(s/86400)} d ago`;
  const dur=s=>s==null?'—':s<60?`${s}s`:s<3600?`${Math.floor(s/60)}m`:s<86400?`${Math.floor(s/3600)}h ${Math.floor(s%3600/60)}m`:`${Math.floor(s/86400)}d ${Math.floor(s%86400/3600)}h`;
  const num=n=>Number(n).toLocaleString();
  const compact=n=>n<1000?String(n):n<1e6?`${(n/1e3).toFixed(n<1e4?1:0)}k`:`${(n/1e6).toFixed(1)}M`;
  const fresh=t=>t.input+t.output+t.cache_creation;
  // "claude-opus-5-5" reads as "opus-5-5"; the full name stays in the tooltip.
  const shortModel=m=>m?m.replace(/^claude-/,''):'';
  const WORD={running:'running',finished:'done',stale:'quiet'},DOT={running:'●',finished:'○',stale:'○'};
  const td=(tr,cls,text,title)=>{const c=document.createElement('td');c.className=cls;if(text!=null)c.textContent=text;if(title)c.title=title;tr.append(c);return c;};
  function subRow(s,main){
    const tr=document.createElement('tr');const state=WORD[s.state]?s.state:'stale';tr.className='flow-row';tr.dataset.state=state;tr.dataset.id=s.id;
    const st=td(tr,'flow-state',null,state==='stale'?`Not finished and no change for ${ago(s.age).replace(' ago','')}`:`${WORD[state]}, last change ${ago(s.age)}`);
    const dot=document.createElement('span');dot.className='flow-dot';dot.setAttribute('aria-hidden','true');dot.textContent=DOT[state];st.append(dot,' ',WORD[state]);
    td(tr,'flow-what',`${s.depth>1?'↳ ':''}${s.kind} · ${s.description||'(no description)'}`,`${s.kind}, depth ${s.depth}: ${s.description}`);
    const m=td(tr,'flow-model',null);const model=s.model||s.requested_model||'';
    if(model){const t=document.createElement('span');t.textContent=shortModel(model);m.append(t);}
    if(!s.requested_model&&s.inherits_main){
      // No model of its own, and its first reply is unknown or came from the main session's model: it runs on the main model.
      // Warning colour plus the words, never colour alone.
      const w=document.createElement('span');w.className='flow-inherit';w.textContent='inherits main model';if(model)m.append(' · ');m.append(w);
      m.title=`No model of its own in its spawn record, so it inherits the main session's model${s.model?`; its first reply came from ${s.model}${main?', the same as the main session':''}`:'; no reply read yet'}.`;
    }else if(!s.requested_model){
      // No model in its spawn record, but its first reply came from another model than the main session's (its type chose one): plain text.
      const w=document.createElement('span');w.className='flow-nomodel';w.textContent='no model set';if(model)m.append(' · ');m.append(w);
      m.title=`No model of its own in its spawn record; its first reply came from ${s.model}${main?`, not the main session's ${main}`:''}, so its type (or a later model switch) chose it.`;
    }else m.title=`Asked for ${s.requested_model}${s.model?`; first reply from ${s.model}`:'; no reply read yet'}.`;
    const k=s.tokens;td(tr,'flow-tok',k?compact(fresh(k)):s.state==='running'?'—':'n/a',k?`${num(fresh(k))} tokens: input ${num(k.input)}, output ${num(k.output)}, cache written ${num(k.cache_creation)}; cache read ${num(k.cache_read)} (apart)`:s.tokens_why);
    td(tr,'flow-time',dur(s.duration),s.duration==null?'Start time not read yet':state==='running'?`Running for ${dur(s.duration)}`:`Ran ${dur(s.duration)}, last change ${ago(s.age)}`);
    return tr;
  }
  // One line per session: name, how many subagents, how many run, and the token total of the ones counted.
  function groupRow(name,subs){
    const tr=document.createElement('tr');tr.className='flow-group';const c=document.createElement('td');c.colSpan=5;tr.append(c);
    const running=subs.filter(s=>s.state==='running').length,counted=subs.filter(s=>s.tokens),total=counted.reduce((a,s)=>a+fresh(s.tokens),0),cache=counted.reduce((a,s)=>a+s.tokens.cache_read,0);
    const b=document.createElement('strong');b.textContent=name;c.append(b);
    c.append(` · ${subs.length} subagent${subs.length===1?'':'s'}${running?` · ${running} running`:''} · `);
    const t=document.createElement('span');t.className='flow-total';t.textContent=counted.length?`${compact(total)} tokens (${counted.length} of ${subs.length} counted)`:'tokens n/a';c.append(t);
    c.title=counted.length?`${num(total)} tokens from ${counted.length} of ${subs.length} subagents, plus ${num(cache)} cache read. Running ones are counted when they finish, and only the newest finished ones are read; nothing is estimated.`:'No subagent of this session was counted yet: running ones are counted when they finish, and only the newest finished ones are read.';
    return tr;
  }
  // The folded line of a session's finished subagents: how many, and the tokens of the counted ones. A button opens or closes it.
  function doneRow(session,done,open){
    const tr=document.createElement('tr');tr.className='flow-done-row';const c=document.createElement('td');c.colSpan=5;tr.append(c);
    const counted=done.filter(s=>s.tokens),total=counted.reduce((a,s)=>a+fresh(s.tokens),0);
    const b=document.createElement('button');b.type='button';b.className='flow-fold';b.dataset.session=session;b.setAttribute('aria-expanded',String(open));
    b.textContent=`${open?'▾':'▸'} ${done.length} done${counted.length?` · ${compact(total)} tokens`:''}`;
    b.title=open?'Fold the finished subagents into this line':'List the finished subagents of this session';c.append(b);return tr;
  }
  // `total`: every registered session (any provider); rows are the Claude ones. Only with no session at all is it "No sessions yet".
  function draw(rows,rep,total=rows.length){
    last=[rows,rep,total];
    const body=$('subs-body'),name=new Map(rows.map(a=>[a.id,a.display_name]));body.replaceChildren();
    // Done: Show lists every subagent; Collapse folds the finished ones of a session into one line that opens; Hide leaves them out.
    // The session line keeps its totals in every mode.
    const mode=$('flow-done').value;let drawn=0;
    $('flow-empty').hidden=total>0;$('flow').dataset.sessions=String(rows.length);
    $('subs-empty').textContent=rows.length?'No subagents in the registered Claude sessions':'No Claude sessions';
    let n=0,skipped=0,trunc=false,many=false,unsearched=0;const groups=[];
    for(const ss of rep.sessions){skipped+=ss.skipped;trunc=trunc||ss.truncated;many=many||ss.more_files;if(ss.search_truncated)unsearched++;if(ss.subs.length)groups.push(ss);}
    const has=new Set(groups.map(ss=>ss.session)),none=rows.filter(a=>!has.has(a.id)).map(a=>a.display_name);
    // Sessions with running subagents first, then the most recently active.
    const key=ss=>[ss.subs.some(s=>s.state==='running')?0:1,Math.min(...ss.subs.map(s=>s.age??Infinity))];
    groups.sort((a,b)=>{const x=key(a),y=key(b);return x[0]-y[0]||x[1]-y[1];});
    for(const ss of groups){
      if(n>=MAX_ROWS)break;body.append(groupRow(name.get(ss.session)||'?',ss.subs));drawn++;
      const done=ss.subs.filter(s=>s.state==='finished'),open=mode==='collapse'&&opened.has(ss.session);
      const list=mode==='show'||open?ss.subs:ss.subs.filter(s=>s.state!=='finished');
      for(const s of list){if(n>=MAX_ROWS)break;n++;body.append(subRow(s,ss.main_model));}
      if(mode==='collapse'&&done.length)body.append(doneRow(ss.session,done,open));
    }
    $('subs-empty').hidden=drawn>0||!total;$('subs-table').hidden=!drawn;
    $('flow-nosubs').hidden=!(n&&none.length);$('flow-nosubs').textContent=`No subagents: ${none.join(', ')}`;$('flow-nosubs').title=`Claude sessions with no subagents: ${none.join(', ')}`;
    const note=[rep.refused||'',skipped?`${skipped} file${skipped===1?'':'s'} skipped`:'',trunc?'newest 200 per session':'',many?'first 20,000 files only':'',unsearched?`${unsearched} session${unsearched===1?'':'s'} not found (over 5,000 project folders)`:'',n>=MAX_ROWS?`first ${MAX_ROWS} shown`:''].filter(Boolean).join(' · ');
    $('subs-note').textContent=note;$('subs-note').hidden=!note;$('subs-note').title=rep.note||'';
  }
  // A failed read clears the rows, so a subagent that finished meanwhile is never left showing "running"; the error is on the note line.
  function fail(e){
    if(frozen)return;
    $('subs-body').replaceChildren();$('subs-table').hidden=true;$('flow-nosubs').hidden=true;$('subs-empty').hidden=true;
    $('subs-note').textContent=`Not read: ${e}`;$('subs-note').title='';$('subs-note').hidden=false;
  }
  async function load(){
    if(frozen)return;
    let all;try{all=await invoke('live_activity');}catch(e){fail(e);return;}
    const rows=all.filter(a=>a.provider==='claude').sort((a,b)=>a.display_name.localeCompare(b.display_name));
    let rep={sessions:[],note:''};
    const ids=rows.map(a=>a.id).slice(0,32);
    if(ids.length){try{rep=await invoke('subagents_report',{sessions:ids});}catch(e){fail(e);return;}}
    if(!frozen)draw(rows,rep,all.length);
  }
  AppFlowTick.add(load);
  const redraw=()=>{if(last)draw(...last);};
  // Opening or closing a folded line redraws the rows and keeps keyboard focus on that line's button.
  $('subs-body').addEventListener('click',e=>{
    const b=e.target.closest('.flow-fold');if(!b)return;const id=b.dataset.session;
    if(opened.has(id))opened.delete(id);else opened.add(id);redraw();
    [...$('subs-body').querySelectorAll('.flow-fold')].find(x=>x.dataset.session===id)?.focus();
  });
  $('flow-done').onchange=()=>{redraw();AppPrefs.remember({flow_done:$('flow-done').value});};
  window.addEventListener('agentview:preferences',e=>{if(prefsInitialized)return;prefsInitialized=true;const p=e.detail;$('flow-done').value=p.remember_filters&&['show','collapse','hide'].includes(p.flow_done)?p.flow_done:'collapse';redraw();});
  $('flow-reload').addEventListener('click',()=>{frozen=false;run();});
  // A hook line's link opens Claude config › Integration with keyboard focus on that hook's row (claudecfg.js waits for the rows).
  $('flow').addEventListener('click',e=>{const b=e.target.closest('.flow-go[data-int]');if(!b)return;AppNav.navigate('cc');window.AppIntegration?.reveal(b.dataset.int);});
  // Layout tests draw synthetic rows here; the card stops refreshing until Flow is opened again.
  window.AppFlow={show(rows,rep,total){frozen=true;draw(rows,rep,total);}};
})();
