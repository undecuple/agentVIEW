'use strict';
// One status language for every place that shows a session's state (the Board, the Live tabs, the session bar, the Ctrl+K
// switcher, the sidebar badge, the needs-you pill and the window title). All of them draw the same `live_states` read, so they
// can never disagree. This file owns the only periodic read: one every 5 s while the Board or the Sessions page is shown, or
// while a view registered with `watch` (the Ctrl+K switcher) is open, and the window is visible. Otherwise the sidebar's 20 s
// tick asks for it. Concurrent callers share one read; `read(true)` (after a start, a stop or a changed roster) queues one
// more read when an older one is still running, so its answer is never the last word. Read-only: nothing is typed or sent.
(() => {
  const invoke=(c,a={})=>AppIPC.invoke(c,a);
  const ORDER=['needs_you','stuck','working','idle','stopped','refused'];
  const NAME={needs_you:'needs you',stuck:'stuck',working:'working',idle:'idle',stopped:'stopped',refused:"can't start"};
  const DOT={needs_you:'●',stuck:'●',working:'●',idle:'○',stopped:'○',refused:'✕'};
  const BASE='agentVIEW · Agent workspace',PULSE_MS=700,EVERY_MS=5000;
  let map=new Map(),list=null,error='',reading=null,again=null,timer=null,onPage=false;const entered=new Map(),subs=new Set(),views=new Set();
  const dur=s=>s<60?`${s}s`:s<3600?`${Math.floor(s/60)}m`:s<172800?`${Math.floor(s/3600)}h`:`${Math.floor(s/86400)}d`;
  const known=s=>NAME[s]?s:'working';
  const rank=r=>ORDER.indexOf(known(r.state));
  // Needs you first, waiting longest first inside a state, then by name, so rows do not jump between reads.
  const sorted=rows=>[...rows].sort((a,b)=>rank(a)-rank(b)||a.since-b.since||a.label.localeCompare(b.label));
  const waitingFor=r=>Math.max(0,Math.floor(Date.now()/1000)-r.since);
  // The word a one-line place shows: "idle 4m" for idle (time since the turn ended), the plain state word otherwise.
  const word=r=>{const st=known(r.state);return st==='idle'?`idle ${dur(waitingFor(r))}`:NAME[st];};
  // The "idle" column: time since the state began, nothing while working.
  const idle=r=>known(r.state)==='working'?'':`idle ${dur(waitingFor(r))}`;
  // A row belongs to the roster entry it is compared with only when both describe the same launch in the same process state.
  // A row from a read that started before a start or a stop (or from an earlier launch) says otherwise and is not used.
  const matches=(r,s)=>!!r&&!!s&&r.generation===s.generation&&r.status===s.status;
  function title(n){const t=n?`(${n}) ${BASE}`:BASE;if(document.title!==t)document.title=t;}
  function apply(rows){
    const now=Date.now(),next=new Map();
    for(const r of rows){const was=map.get(r.id);if(r.state==='needs_you'&&(!was||was.state!=='needs_you'))entered.set(r.id,now);next.set(r.id,r);}
    for(const id of [...entered.keys()])if(next.get(id)?.state!=='needs_you')entered.delete(id);
    map=next;list=rows;error='';
    const n=rows.filter(r=>r.state==='needs_you').length;
    if(window.AppNav)AppNav.setCount('board',n);title(n);
  }
  function emit(){for(const fn of subs){try{fn();}catch{}}}
  function once(){
    return reading=invoke('live_states').then(rows=>apply(Array.isArray(rows)?rows:[]),e=>{error=String(e);})
      .finally(()=>{reading=null;emit();});
  }
  // `fresh`: the caller knows something changed after the running read began; it waits for a read that starts after it.
  function read(fresh){
    if(!reading)return once();
    if(!fresh)return reading;
    return again||(again=reading.then(()=>{again=null;return reading||once();}));
  }
  const scheduled=()=>onPage||views.size>0;
  function tick(){if(!document.hidden&&scheduled())read();}
  function sync(){if(scheduled()){if(!timer)timer=setInterval(tick,EVERY_MS);}else if(timer){clearInterval(timer);timer=null;}}
  window.addEventListener('agentview:navigate',e=>{onPage=e.detail==='board'||e.detail==='sessions';sync();if(onPage)read();});
  document.addEventListener('visibilitychange',()=>{if(!document.hidden&&scheduled())read();});
  window.AppStates={
    ORDER,NAME,DOT,EVERY_MS,dur,sorted,word,idle,read,matches,
    get rows(){return list;},get error(){return error;},
    get(id){return map.get(id)||null;},
    // True while a needs-you dot that just entered that state should pulse (once; later redraws do not repeat it).
    fresh(id){const t=entered.get(id);return !!t&&Date.now()-t<PULSE_MS;},
    waiting(){return sorted(list||[]).filter(r=>r.state==='needs_you');},
    // Called after each read (or failed read), whatever asked for it.
    subscribe(fn){subs.add(fn);return()=>subs.delete(fn);},
    // A view that shows states on any page (the switcher) says when it is open; while one is, the 5 s schedule runs. It never
    // starts a timer of its own.
    watch(name,open){if(open)views.add(name);else views.delete(name);sync();},
    // True while the 5 s schedule runs (for the tests).
    get scheduled(){return !!timer;},
    // A read for the badge, the pill and the title while the 5 s schedule is off (from the sidebar's 20 s tick).
    background(){if(!scheduled()&&!document.hidden)return read();},
  };
})();
