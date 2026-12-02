'use strict';
(() => {
  const $=id=>document.getElementById(id),invoke=(c,a={})=>AppIPC.invoke(c,a);
  let prev=new Map(),rows=[],tokens=new Map(),timer=null,polling=false,freshWanted=false;
  // Automatic reads on this page run at most every 5 s, only while it is shown, and never overlap: the Overview and its
  // Resume state card share one live_activity request, and a reading younger than 4 s is reused. fresh skips the reuse
  // (after Stop all) but still waits for a request already under way.
  const TICK_MS=5000;
  window.ActivityFeed=(()=>{let inflight=null,last=null,at=0;
    const read=(fresh=false)=>{
      if(inflight)return fresh?inflight.catch(()=>{}).then(()=>read(true)):inflight;
      if(!fresh&&last&&performance.now()-at<4000)return Promise.resolve(last);
      inflight=invoke('live_activity').then(r=>{last=r;at=performance.now();return r;}).finally(()=>{inflight=null;});
      return inflight;};
    return {read,TICK_MS};})();
  const fmtB=n=>n<1024?`${Math.round(n)} B`:n<1048576?`${(n/1024).toFixed(1)} KB`:`${(n/1048576).toFixed(1)} MB`;
  const fmtN=n=>n==null?'—':n>=1e6?`${(n/1e6).toFixed(2)}M`:n>=1e3?`${(n/1e3).toFixed(1)}k`:String(n);
  const ago=ms=>ms==null?'—':ms<1500?'now':ms<60000?`${Math.round(ms/1000)}s ago`:ms<3600000?`${Math.round(ms/60000)} min ago`:`${Math.round(ms/3600000)} h ago`;
  const agoIso=s=>{if(!s)return null;const t=Date.parse(s);return Number.isNaN(t)?null:Math.max(0,Date.now()-t);};
  function cell(text,cls){const td=document.createElement('td');if(cls)td.className=cls;td.textContent=text;return td;}
  function sample(list){
    const now=performance.now(),next=new Map();
    for(const a of list){
      const p=prev.get(a.id);let out=0,inn=0;
      if(p&&a.running&&now>p.t){const dt=(now-p.t)/1000;out=Math.max(0,a.output_total-p.o)/dt;inn=Math.max(0,a.input_total-p.i)/dt;}
      next.set(a.id,{t:now,o:a.output_total,i:a.input_total,out,inn});
    }
    prev=next;
  }
  const IDLE_ATTENTION_MS=10*60*1000;
  function attention(a){
    if(a.status==='exited'&&a.exit_info&&a.exit_info!=='exit 0')return `ended with ${a.exit_info}`;
    if(a.status==='interrupted')return 'was running when the app closed';
    if(a.status==='bootstrap_unknown')return 'setup was interrupted';
    if(a.running&&a.idle_ms!=null&&a.idle_ms>IDLE_ATTENTION_MS)return `no output for ${Math.round(a.idle_ms/60000)} min`;
    return '';
  }
  let signals=[];
  const hiddenSet=()=>{try{return new Set(JSON.parse(localStorage.getItem('av-hidden-signals')||'[]'));}catch{return new Set();}};
  const saveHidden=s=>{try{localStorage.setItem('av-hidden-signals',JSON.stringify([...s].slice(-100)));}catch{}};
  let ticks=0;
  const samples=[];
  function spark(v){samples.push(v);if(samples.length>40)samples.shift();const max=Math.max(1,...samples),n=samples.length;
    $('st-flow-spark').firstElementChild.setAttribute('points',samples.map((s,i)=>`${n<2?0:(i*100/(n-1)).toFixed(1)},${(22-(s/max)*20).toFixed(1)}`).join(' '));}
  function bars(rows){
    const counts={running:0,quiet:0,error:0,stopped:0};
    for(const a of rows){if(!a.running){counts[a.status==='exited'&&a.exit_info&&a.exit_info!=='exit 0'||a.status==='interrupted'?'error':'stopped']++;}else if(a.idle_ms!=null&&a.idle_ms>IDLE_ATTENTION_MS)counts.quiet++;else counts.running++;}
    const box=$('ov-bars');box.replaceChildren();const max=Math.max(1,...Object.values(counts));
    for(const [k,label] of [['running','Running'],['quiet','Quiet 10+ min'],['error','Stopped with an error'],['stopped','Not running']]){
      const r=document.createElement('div');r.className='bar-row';r.dataset.kind=k;
      const l=document.createElement('span');l.textContent=label;const t=document.createElement('span');t.className='bar-track';const f=document.createElement('span');f.className='bar-fill';f.style.width=(counts[k]*100/max)+'%';t.append(f);
      const n=document.createElement('strong');n.textContent=String(counts[k]);r.append(l,t,n);box.append(r);
    }
  }
  const dur=ms=>{const m=Math.round(ms/60000);return m<1?(ms>0?'<1 min':'0'):m<60?`${m} min`:`${Math.floor(m/60)} h ${m%60} min`;};
  async function timeCard(){
    let rows;try{rows=await invoke('time_report');}catch{return;}
    const body=$('ov-time-body');body.replaceChildren();$('ov-time-empty').hidden=rows.length>0;$('ov-time').hidden=!rows.length;
    for(const r of rows){const tr=document.createElement('tr');tr.title=r.project;
      for(const v of [r.project.split('/').filter(Boolean).slice(-2).join('/')||r.project,dur(r.today_active_ms),dur(r.week_active_ms),dur(r.all_active_ms),dur(r.all_running_ms)]){const td=document.createElement('td');td.textContent=v;tr.append(td);}body.append(tr);}
  }
  function render(){
    const prov=$('ov-provider').value,state=$('ov-state').value,text=$('ov-text').value.trim().toLowerCase(),sort=$('ov-sort').value;
    let list=rows.filter(a=>(!prov||a.provider===prov)&&(!state||(state==='attention'?!!attention(a):(state==='running')===a.running))&&(!text||(a.display_name+' '+a.project).toLowerCase().includes(text)));
    const rate=a=>{const r=prev.get(a.id);return r?r.out+r.inn:0;},tok=a=>tokens.get(a.id)??-1;
    list.sort((a,b)=>sort==='name'?a.display_name.localeCompare(b.display_name):sort==='flow'?rate(b)-rate(a):sort==='tokens'?tok(b)-tok(a):(a.idle_ms??1e12)-(b.idle_ms??1e12));
    const body=$('ov-body');body.replaceChildren();
    for(const a of list){
      const tr=document.createElement('tr');tr.dataset.id=a.id;tr.dataset.running=String(a.running);
      tr.append(cell(a.display_name,'ov-name'),cell(a.running?`Running${a.idle_ms==null?'':' · output '+ago(a.idle_ms)}`:'Not running',a.running?'ov-run':'ov-stop'),
        cell(a.project?`${a.label} · ${a.project}`:a.label));
      const act=a.action?`${a.action}${a.action_at?' · '+ago(agoIso(a.action_at)):''}`:(a.provider==='codex'?'Not reported by Codex':a.running?'No tool use seen yet':'—');
      tr.append(cell(act));
      const r=prev.get(a.id)||{out:0,inn:0};
      tr.append(cell(a.running?`${fmtB(r.out)}/s out · ${fmtB(r.inn)}/s in`:'—'));
      tr.append(cell(fmtN(tokens.get(a.id))));
      body.append(tr);
    }
    const need=rows.map(a=>[a,attention(a)]).filter(x=>x[1]);
    const box=$('ov-attention');box.replaceChildren();
    if(!need.length){const p=document.createElement('p');p.className='muted';p.textContent='Nothing needs attention.';box.append(p);}
    for(const [a,why] of need){const p=document.createElement('p');const b=document.createElement('strong');b.textContent=a.display_name;p.append(b,' '+why);box.append(p);}
    const hidden=hiddenSet(),sig=signals.filter(x=>!hidden.has(x.t+x.text));
    if(sig.length){const h=document.createElement('p');h.className='muted';h.textContent='Recent signals (from agent hooks and the background check)';box.append(h);}
    for(const x of sig){const p=document.createElement('p');p.dataset.signal=x.kind;const tm=document.createElement('span');tm.className='muted';tm.textContent=new Date(x.t*1000).toLocaleTimeString()+' ';
      const b=document.createElement('button');b.type='button';b.textContent='Hide';b.onclick=()=>{hidden.add(x.t+x.text);saveHidden(hidden);render();};p.append(tm,x.text.replace(/^agentVIEW: /,'')+' ',b);box.append(p);}
    {const runningRows=rows.filter(a=>a.running);let out=0;for(const a of runningRows)out+=(prev.get(a.id)||{out:0}).out;
     let tk=0,any=false;for(const a of rows){const v=tokens.get(a.id);if(v!=null){tk+=v;any=true;}}
     $('st-running').textContent=String(runningRows.length);$('st-running-sub').textContent=`of ${rows.length} registered`;
     const nAttn=need.length+sig.length;$('st-attention').textContent=String(nAttn);$('st-attention').dataset.bad=String(nAttn>0);if(window.AppNav)AppNav.setCount('overview',nAttn);
     $('st-flow').textContent=`${fmtB(out)}/s`;spark(out);bars(rows);$('st-tokens').textContent=any?fmtN(tk):'—';}
    const running=rows.filter(a=>a.running).length;
    $('ov-stopall').disabled=!running;$('ov-stopall').textContent=running?`Stop all running (${running})`:'Stop all running';
    $('ov-summary').textContent=rows.length?`${list.length} shown of ${rows.length} registered · ${running} running`:'No sessions are registered yet. Add one on the Sessions page.';
  }
  async function poll(fresh=false){
    if(document.hidden||$('overview').hidden)return;
    // A fresh request that arrives while a tick is reading runs again once that read ends.
    if(polling){if(fresh)freshWanted=true;return;}
    polling=true;freshWanted=false;
    try{
      const [act,use]=await Promise.all([ActivityFeed.read(fresh),invoke('usage_snapshot').catch(()=>({sessions:[]}))]);
      signals=await invoke('attention_list').catch(()=>[]);
      {const ls=await invoke('claude_limits_status',{}).catch(()=>null),el=$('ov-limits'),l=ls&&ls.limits;
       const nowS=Date.now()/1000,live=w=>w&&w.resets_at>nowS?w:null,f5=l&&live(l.five),s7=l&&live(l.seven);
       el.hidden=!(f5||s7);if(f5||s7){const a=ls.age_s,age=a<90?'just now':a<5400?`${Math.round(a/60)} min ago`:`${Math.round(a/3600)} h ago`;el.textContent='Claude plan limits: '+[f5&&`5-hour ${Math.round(f5.pct)}%`,s7&&`7-day ${Math.round(s7.pct)}%`].filter(Boolean).join(' · ')+` (as of ${age}, from Claude Code's status line; may be out of date)`;}}
      rows=act;tokens=new Map((use.sessions||[]).map(s=>[s.app_session_id,s.totals&&s.totals.total_tokens]));
      sample(rows);render();$('ov-updated').textContent='Updated '+new Date().toLocaleTimeString();
    }catch(e){$('ov-summary').textContent=String(e);}
    finally{polling=false;}
    if(freshWanted){freshWanted=false;await poll(true);}
  }
  $('ov-stopall').onclick=()=>{$('ov-stopall').hidden=true;$('ov-stopall-confirm').hidden=false;$('ov-stopall-cancel').hidden=false;};
  const resetStop=()=>{$('ov-stopall').hidden=false;$('ov-stopall-confirm').hidden=true;$('ov-stopall-cancel').hidden=true;};
  $('ov-stopall-cancel').onclick=resetStop;
  $('ov-stopall-confirm').onclick=async()=>{resetStop();try{const n=await invoke('live_stop_all');$('ov-summary').textContent=`Stopped ${n} running session${n===1?'':'s'}.`;}catch(e){$('ov-summary').textContent=String(e);}await poll(true);};
  function start(){clearInterval(timer);poll();timeCard();timer=setInterval(()=>{if(document.hidden||$('overview').hidden)return;poll();if(++ticks%4===0)timeCard();},TICK_MS);}
  function stop(){clearInterval(timer);timer=null;}
  for(const id of ['ov-provider','ov-state','ov-text','ov-sort'])$(id).addEventListener('input',render);
  window.addEventListener('agentview:navigate',e=>{if(e.detail==='overview')start();else stop();});
  document.addEventListener('visibilitychange',()=>{if(!document.hidden&&!$('overview').hidden)poll();});
})();
