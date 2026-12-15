'use strict';
// Usage: plan pool control. The pool bar is the 7-day (and 5-hour) plan usage as Claude Code last reported it to its status
// line (the plan limits file of Settings › Notifications › Plan limits: never estimated, "unknown" after 30 min). Below it each
// session's context at its last measured reply and the reported token counts from its own log. Opening the page reads saved
// numbers; Refresh (and the automatic checks of Settings › Token usage, here and on the Board) reads the matching local session logs.
(() => {
  const $ = id => document.getElementById(id);
  const invoke = (command, args) => AppIPC.invoke(command, args);
  const fields = ['input_tokens','output_tokens','cached_input_tokens','cache_creation_input_tokens','total_tokens'];
  const node = (tag, cls, text) => { const e=document.createElement(tag); if(cls)e.className=cls; if(text!==undefined)e.textContent=text; return e; };
  const providerName = p => p==='codex'?'Codex':'Claude Code';
  const sourceName = value => ({claude_jsonl_v1:'Claude session record (v1)',codex_rollout_v1:'Codex rollout (v1)'})[value]||'No supported source';
  const stateName = value => ({ok:'Read successfully',partial:'Some counters are missing',no_usage:'No replies recorded in its log yet',conversation_changed:'Now follows another conversation; Refresh reads it',not_started:'Not started yet',source_not_bound:'No source bound for this session',missing:'Its log file was not found (it may not have had a reply yet); saved values kept',unsupported:'Unsupported source format or path',identity_mismatch:'Source identity mismatch; saved values retained',source_replaced:'Source changed; saved values retained',source_truncated:'Source shortened; saved values retained',counter_reset:'Counter reset; saved values retained',too_large:'Source limit reached',catching_up:'Reading a long log for the first time; counts appear when it is done',read_error:'Source unreadable; saved values retained',cancelled:'Check cancelled',budget_exceeded:'Refresh limit reached'})[value]||'Source unavailable';
  const count = n => Number.isSafeInteger(n)&&n>=0 ? n.toLocaleString() : 'Unavailable';
  // Claude Code can log less output than it used, so its output and total are shown as "at least" (≥).
  const lowerFields = ['output_tokens','total_tokens'];
  const shown = (field, n, lower) => (lower && lowerFields.includes(field) && Number.isSafeInteger(n) && n>=0) ? `≥ ${count(n)}` : count(n);
  // 4m, 3h, 2d: short ages.
  const age = s => s<60?`${s}s`:s<3600?`${Math.floor(s/60)}m`:s<172800?`${Math.floor(s/3600)}h`:`${Math.floor(s/86400)}d`;
  // "12m ago" with the absolute local time for the tooltip; null for a missing or unreadable stamp.
  function rel(iso){
    const t=typeof iso==='string'?Date.parse(iso):NaN;if(Number.isNaN(t))return null;
    return {text:`${age(Math.max(0,Math.floor((Date.now()-t)/1000)))} ago`,title:new Date(t).toLocaleString()};
  }
  const short = n => n<1000?String(n):n<1e6?`${(n/1000).toFixed(n<9950?1:0)}k`:`${(n/1e6).toFixed(2)}M`;

  // ---- Plan pool (its rules are exposed as window.AppPool so other views can give the same verdict) ----
  const POOL={HIGH:85,LIMIT:90,STALE_S:1800};
  const resets=t=>new Date(t*1000).toLocaleString([], {weekday:'short',hour:'2-digit',minute:'2-digit',hour12:false});
  // One window of a reading: level none (no figure in the reading), unknown (too old or its reset passed), ok, high (above
  // 85 %) or limit (above 90 %). The word goes next to the fill everywhere it is drawn; only limit takes a colour (the error token).
  function classify(w,ageS,now){
    if(!w)return {level:'none',word:'n/a'};
    if(!(ageS<=POOL.STALE_S)||w.resets_at<=now)return {level:'unknown',word:'unknown',pct:w.pct,resets_at:w.resets_at,stale:w.resets_at<=now?'its reset time has passed':`the reading is ${age(ageS)} old`};
    const level=w.pct>POOL.LIMIT?'limit':w.pct>POOL.HIGH?'high':'ok';
    return {level,word:level==='limit'?'near limit':level==='high'?'high':'',pct:w.pct,resets_at:w.resets_at};
  }
  window.AppPool={...POOL,classify,age,resets};
  let pool=null,poolError='',poolReading=null;
  function readPool(){
    return poolReading||(poolReading=invoke('claude_limits_status',{}).then(s=>{pool=s;poolError='';},e=>{poolError=String(e);})
      .finally(()=>{poolReading=null;drawPool();}));
  }
  function poolRow(name,label,c,ageS){
    const row=node('div','pool-row');row.dataset.window=name;row.dataset.level=c.level;
    const track=node('span','pool-track');track.setAttribute('role','meter');track.setAttribute('aria-valuemin','0');track.setAttribute('aria-valuemax','100');
    const fill=node('span','pool-fill');
    if(c.level!=='none'&&c.level!=='unknown'){fill.style.width=`${Math.min(100,Math.max(0,c.pct))}%`;track.setAttribute('aria-valuenow',String(Math.round(c.pct)));}
    track.append(fill);
    for(const at of [POOL.HIGH,POOL.LIMIT]){const t=node('span','pool-tick');t.style.left=`${at}%`;t.setAttribute('aria-hidden','true');track.append(t);}
    let text,tip;
    if(c.level==='none'){text='n/a';tip=`Plan usage, ${label} window: no figure in the status line reading.`;}
    else if(c.level==='unknown'){text=`unknown · ${c.stale}`;tip=`Plan usage, ${label} window: ${c.stale}, so it is not shown. Claude Code sends a new reading with its next reply.`;}
    else{text=`${Math.round(c.pct)}%${c.word?' '+c.word:''} · resets ${resets(c.resets_at)} · ${age(ageS)} old`;
      tip=`Plan usage as Claude Code last reported it (${age(ageS)} ago), ${label} window ${c.pct.toFixed(1)}%. Marks at ${POOL.HIGH}% (high) and ${POOL.LIMIT}% (near limit).`;}
    track.setAttribute('aria-label',`${label} plan usage: ${text}`);row.title=tip;
    row.append(node('span','pool-name',label),track,node('span','pool-text',text));
    return row;
  }
  function drawPool(){
    const box=$('usage-pool'),now=Math.floor(Date.now()/1000),l=pool&&pool.limits,list=[];
    if(poolError)list.push(node('p','pool-empty',`Plan usage n/a: ${poolError}`));
    else if(!l){const p=node('p','pool-empty','Plan usage n/a — no status line reading yet (Settings › Notifications › Plan limits)');p.title='The pool comes only from what Claude Code reports to its status line; it is never estimated.';list.push(p);}
    else{
      list.push(poolRow('seven','7-day',classify(l.seven,pool.age_s,now),pool.age_s));
      if(l.five)list.push(poolRow('five','5-hour',classify(l.five,pool.age_s,now),pool.age_s));
    }
    box.replaceChildren(...list);
  }

  // ---- Token and context numbers ----
  // Context above this many tokens is flagged "high" (the word, with a text-colour fill); the small bar spans twice that.
  const CTX_HIGH=250000,CTX_SPAN=500000;
  let snapshot={sessions:[]},busy=false,version=0,lastRefresh=0,loaded=false;
  function context(s){
    const n=s&&s.context_tokens;if(!Number.isSafeInteger(n)||n<0)return null;
    const when=rel(s.last_measured_at),high=n>CTX_HIGH;
    return {n,high,text:`${short(n)}${high?' high':''}`,title:`Context at the last measured reply: ${n.toLocaleString()} tokens${when?` (${when.text}, ${when.title})`:''}. Above ${short(CTX_HIGH)} is flagged high.`};
  }
  function contextCell(s){
    const cell=node('td','usage-ctx'),c=context(s);
    if(!c){cell.textContent='n/a';cell.title='No context figure in this session\'s last reading.';cell.dataset.value='unavailable';return cell;}
    cell.dataset.value=String(c.n);cell.dataset.high=String(c.high);cell.title=c.title;
    const track=node('span','ctx-track'),fill=node('span','ctx-fill'),tick=node('span','ctx-tick');
    fill.style.width=`${Math.min(100,c.n*100/CTX_SPAN)}%`;track.setAttribute('aria-hidden','true');track.append(fill,tick);
    cell.append(track,node('span','ctx-text',c.text));return cell;
  }
  function inPeriod(date) {
    const period=$('usage-period').value;
    if(period==='all')return true;
    const today=new Date();today.setUTCHours(0,0,0,0);
    const days=period==='today'?1:Number(period);
    return date>=new Date(today.getTime()-(days-1)*86400000).toISOString().slice(0,10)&&date<=today.toISOString().slice(0,10);
  }
  // A subtotal is available only if at least one source reports that field.
  // Never substitute zero for an absent measurement or an unobserved day.
  function sum(items) {
    const result={};
    for(const field of fields){
      const values=items.map(t=>t?.[field]).filter(n=>Number.isSafeInteger(n)&&n>=0);
      const total=values.reduce((a,b)=>a+b,0);
      result[field]=values.length&&Number.isSafeInteger(total)?total:null;
    }
    return result;
  }
  function totals(session) {
    return $('usage-period').value==='all'?session.totals:sum(session.daily.filter(d=>inPeriod(d.date)).map(d=>d.totals));
  }
  function cells(row, values, samples, denominator, lower){
    for(const field of fields){
      const cell=node('td','');cell.dataset.value=String(values?.[field]??'unavailable');
      cell.append(node('span','usage-number',shown(field,values?.[field],lower)));
      if(samples&&values?.[field]!=null)cell.append(node('small','',`${samples.filter(t=>t?.[field]!=null).length}/${denominator} sessions`));
      row.append(cell);
    }
  }
  function render() {
    const sessions=snapshot.sessions.filter(s=>!$('usage-provider').value||s.provider===$('usage-provider').value);
    $('usage-providers').replaceChildren();
    for(const provider of ['claude','codex'].filter(p=>!$('usage-provider').value||p===$('usage-provider').value)){
      const rows=sessions.filter(s=>s.provider===provider),values=sum(rows.map(totals));
      const measured=rows.filter(s=>totals(s)?.total_tokens!=null).length;
      const card=node('div','usage-card');card.dataset.provider=provider;
      card.title=provider==='claude'?'At least this many tokens: Claude Code may log less output than it used.':'Reported token subtotal.';
      card.append(node('h3','',providerName(provider)),node('strong','',shown('total_tokens',values.total_tokens,provider==='claude')),node('small','',`${measured} of ${rows.length} sessions report a total`));
      const breakdown=node('dl','usage-breakdown');
      for(const [label,field] of [['Input','input_tokens'],['Output','output_tokens'],['Cache read','cached_input_tokens'],['Cache write','cache_creation_input_tokens']]){const value=node('dd','',shown(field,values[field],provider==='claude'));if(values[field]!=null)value.append(node('small','',` · ${rows.filter(s=>totals(s)?.[field]!=null).length}/${rows.length}`));breakdown.append(node('dt','',label),value);};
      card.append(breakdown);
      $('usage-providers').append(card);
    }
    $('usage-agents').replaceChildren();
    for(const s of sessions){
      const row=node('tr','');row.dataset.session=s.app_session_id;
      const label=node('td','usage-who'),meta=node('small','usage-meta');
      label.append(node('strong','',s.label));
      meta.append(`${providerName(s.provider)} · `);
      const st=node('span','usage-status',stateName(s.status));st.title=`Source: ${sourceName(s.source)}`;meta.append(st);
      // Conversations this session followed before: their counts stay in the totals; the context and times are the current one's.
      const earlier=Number.isSafeInteger(s.earlier_conversations)?s.earlier_conversations:0;
      if(earlier>0){const e=node('span','usage-earlier',`+${earlier} earlier conversation${earlier===1?'':'s'}`);e.dataset.earlier=String(earlier);e.title='The counts include the conversations this session followed before; the context is the current conversation\'s.';meta.append(' · ',e);}
      // Relative times; the absolute local time is in the tooltip and the stamp itself in data-at.
      for(const [word,iso] of [['checked',s.last_checked_at],['measured',s.last_measured_at]]){
        const r=rel(iso),t=node('span','usage-when',r?`${word} ${r.text}`:`${word} never`);t.dataset.when=word;
        if(r){t.title=r.title;t.dataset.at=iso;}meta.append(' · ',t);
      }
      meta.title=meta.textContent;label.append(meta);row.append(label,contextCell(s));cells(row,totals(s),null,0,s.output_lower_bound);$('usage-agents').append(row);
    }
    if(!sessions.length){const row=node('tr','');const cell=node('td','muted','No registered live sessions in this view. Usage is Unavailable.');cell.colSpan=7;row.append(cell);$('usage-agents').append(row);}
    const days=new Map();
    for(const s of sessions)for(const day of s.daily){if(inPeriod(day.date)){if(!days.has(day.date))days.set(day.date,[]);days.get(day.date).push(day.totals);}}
    $('usage-days').replaceChildren();
    for(const date of [...days.keys()].sort().reverse()){
      const row=node('tr',''),label=node('td','');
      const measured=days.get(date).filter(t=>t.total_tokens!=null).length;
      label.append(node('strong','',date),node('small','',`${measured} of ${sessions.length} sessions report a total`));
      row.append(label);cells(row,sum(days.get(date)),days.get(date),sessions.length,sessions.some(s=>s.output_lower_bound));$('usage-days').append(row);
    }
    if(!days.size){const row=node('tr','');const cell=node('td','muted','No reported daily measurements in this period.');cell.colSpan=6;row.append(cell);$('usage-days').append(row);}
  }
  // The Board redraws its Context column on this event.
  function emit(){window.dispatchEvent(new Event('agentview:usage'));}
  // lastRefresh is the start of the last refresh attempt, set before the call, whether it then succeeds or fails, so the Board's
  // 5-min timer is not pushed back by the call's latency and a failed refresh is not retried on every Board show.
  function apply(next){snapshot=next;loaded=true;render();emit();}
  async function load(refresh) {
    if(busy)return;busy=true;const request=++version;$('usage-refresh').disabled=true;
    $('usage-notice').textContent=refresh?'Reading matching local session records…':'Loading saved measurements…';
    if(refresh){lastRefresh=Date.now();readPool();}
    try{
      const next=await invoke(refresh?'usage_refresh':'usage_snapshot');
      if(request!==version)return;
      apply(next);
      $('usage-notice').textContent=refresh?'Local check complete. Hover a status or a time for details.':'Showing saved measurements. Refresh to check local sources.';
    }catch(e){$('usage-notice').textContent=`Usage could not be ${refresh?'refreshed':'loaded'}: ${String(e)}. Displayed values have not been refreshed.`;render();}
    finally{busy=false;$('usage-refresh').disabled=false;}
  }
  let timer=null,lastDefaults=null;
  const active=()=>!$('usage').hidden&&!document.hidden&&document.hasFocus();
  function schedule(){
    clearTimeout(timer);timer=null;
    const seconds=AppPrefs.current?.usage_refresh_seconds||0;
    if(!seconds||!active())return;
    timer=setTimeout(async()=>{timer=null;if(active())await load(true);schedule();},seconds*1000);
  }
  // The reading's age moves on its own: one re-read of the 4 KB status line file every 30 s while this page is shown.
  let poolTimer=null;
  function poolWatch(){
    clearInterval(poolTimer);poolTimer=null;if($('usage').hidden)return;
    poolTimer=setInterval(()=>{if($('usage').hidden){clearInterval(poolTimer);poolTimer=null;return;}if(!document.hidden)readPool();},30000);
  }
  window.addEventListener('agentview:preferences',e=>{
    const p=e.detail,key=`${p.usage_provider}:${p.usage_period}`;
    if(lastDefaults!==key){lastDefaults=key;$('usage-provider').value=p.usage_provider;$('usage-period').value=p.usage_period;render();}schedule();
  });
  window.addEventListener('agentview:navigate',e=>{if(e.detail==='usage'){render();readPool();load(false);}poolWatch();schedule();});
  document.addEventListener('visibilitychange',()=>{schedule();if(!document.hidden&&!$('usage').hidden)readPool();});
  window.addEventListener('focus',schedule);window.addEventListener('blur',()=>{clearTimeout(timer);timer=null;});
  $('usage-refresh').onclick=()=>load(true);
  $('usage-provider').onchange=render;$('usage-period').onchange=render;

  // ---- The Board's context column ----
  // While the Board is shown: the saved numbers at once. Automatic refreshes follow Settings › Token usage › Refresh while
  // visible, never more often than once every 5 min: none with "Manual only", none while the window is hidden or not
  // active. Due is counted from the newest saved check (also one made before a restart, or from this page), so opening the
  // app is not a refresh by itself. Board results take a version like Usage page loads, so an older result never wins.
  const BOARD_MIN_MS=300000,BOARD_TICK_MS=60000,TIMER_SLACK_MS=1000;let boardTimer=null,boardBusy=false;
  const boardShown=()=>{const h=$('home');return !!h&&!h.hidden&&!document.hidden;};
  const boardEvery=()=>{const s=AppPrefs.current?.usage_refresh_seconds||0;return s>0?Math.max(BOARD_MIN_MS,s*1000):0;};
  function lastChecked(){
    let t=lastRefresh;for(const s of snapshot.sessions){const c=Date.parse(s.last_checked_at||'');if(c>t)t=c;}return t;
  }
  async function boardRead(command){
    const request=++version,next=await invoke(command);
    if(request!==version)return false;
    apply(next);$('usage-notice').textContent=command==='usage_refresh'?'Local check complete. Hover a status or a time for details.':'Showing saved measurements. Refresh to check local sources.';
    return true;
  }
  async function boardTick(){
    if(!boardShown()||busy||boardBusy)return;
    boardBusy=true;
    try{
      if(!loaded&&!await boardRead('usage_snapshot'))return;
      const every=boardEvery();
      if(!every||busy||!boardShown()||!document.hasFocus()||Date.now()-lastChecked()<every-TIMER_SLACK_MS)return;
      lastRefresh=Date.now();await boardRead('usage_refresh');
    }catch{}finally{boardBusy=false;}
  }
  function boardStart(){
    clearInterval(boardTimer);boardTick();
    boardTimer=setInterval(()=>{if($('home').hidden){clearInterval(boardTimer);boardTimer=null;return;}boardTick();},BOARD_TICK_MS);
  }
  AppNav.onShow('board',boardStart);
  window.addEventListener('agentview:navigate',e=>{if(e.detail!=='board'){clearInterval(boardTimer);boardTimer=null;}});
  document.addEventListener('visibilitychange',()=>{if(boardTimer)boardTick();});
  window.addEventListener('focus',()=>{if(boardTimer)boardTick();});
  window.AppUsage={
    // The Board's cell for one session: {n, high, text, title}, or null when its last reading has no context figure.
    context(id){return context(snapshot.sessions.find(s=>s.app_session_id===id));},
  };
})();
