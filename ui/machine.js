'use strict';
// The Board's machine line (one quiet line at the top) and Settings › Machine. It has no timer of its own: it reads
// `machine_status` when the Board is shown and after each Board state read (`AppStates.subscribe`; that 5 s schedule in
// states.js runs only while the Board or Sessions is shown and the window is visible), only while the Board is shown and
// the window is visible, and at most once per 5 s (every refresh, a save's included, goes through one gate): plan usage as Claude Code last reported it (never estimated; "n/a" when a
// window is missing, "unknown" when the reading is older than 30 min, and the Usage page's "high"/"near limit" word), load against the CPU count, memory in use, free
// space on the folders chosen in Settings › Machine and the number of entries in the lock folder (names on hover only).
// Only a load above the CPU count or a nearly full folder gets a colour, the error one, always with a word next to it.
// Lock entry names come only for a folder this account owns and others cannot write to, already filtered by the deny
// rules and redacted by the app; otherwise the folder shows its count only. A reading taken for older settings than the
// page has is dropped.
(() => {
  const $=id=>document.getElementById(id),invoke=(c,a={})=>AppIPC.invoke(c,a);
  const STALE_S=1800,TIP_NAMES=30,MIN_MS=5000;
  let reading=null,last=-Infinity,edited=false,saving=false;
  const shown=()=>!$('home').hidden;
  const gib=b=>b/1073741824;
  // 41G, 9.6G, 1.8T: two or three significant figures, binary units.
  const size=b=>{const g=gib(b);return g>=1024?`${(g/1024).toFixed(g>=10240?0:1)}T`:g>=10?`${Math.round(g)}G`:`${g.toFixed(1)}G`;};
  // used/total in the total's unit: 41/62G.
  const pair=(u,t)=>{const tera=gib(t)>=1024,f=b=>tera?gib(b)/1024:gib(b),d=v=>v>=10?Math.round(v):v.toFixed(1);return `${d(f(u))}/${d(f(t))}${tera?'T':'G'}`;};
  const age=s=>s<60?`${s}s`:s<3600?`${Math.floor(s/60)}m`:s<172800?`${Math.floor(s/3600)}h`:`${Math.floor(s/86400)}d`;
  const when=t=>new Date(t*1000).toLocaleString([], {weekday:'short',hour:'2-digit',minute:'2-digit',hour12:false});
  const label=p=>p==='/'?'/':p.slice(p.lastIndexOf('/')+1);
  // Each part: [id, text, tooltip, hot]. The id is stable across reads, so a part is updated in place and keeps focus.
  // A hot part is drawn in the error colour and its text carries the word.
  function parts(m){
    const out=[],now=Math.floor(Date.now()/1000);
    if(m.limits_seen){
      const l=m.limits,w=l&&l.seven,old=m.limits_age_s;
      const five=l&&l.five?` 5-hour window ${Math.round(l.five.pct)}%, resets ${when(l.five.resets_at)}.`:'';
      if(!w)out.push(['plan','7d n/a','Plan usage, 7-day window: no reading in the status line file (Settings › Notifications › Plan limits).'+five]);
      else if(old>STALE_S||w.resets_at<=now)out.push(['plan','7d unknown',`Plan usage, 7-day window: the last reading is ${age(old)} old${w.resets_at<=now?' and its reset time has passed':''}, so it is not shown. Claude Code sends a new one with its next reply.`+five]);
      else{
        // The word ("high" above 85 %, "near limit" above 90 %) is the Usage page's pool verdict (window.AppPool in usage.js), so both say the same.
        const c=window.AppPool?AppPool.classify(w,old,now):null,word=c&&c.word?` ${c.word}`:'';
        out.push(['plan',`7d ${Math.round(w.pct)}%${word} · reset ${when(w.resets_at)} · ${age(old)} old`,`Plan usage as Claude Code last reported it (${age(old)} ago), 7-day window ${w.pct.toFixed(1)}%${word?`, ${word.trim()}`:''}; the Usage page draws it as a bar.`+five]);
      }
    }
    if(m.load){const {one,five,fifteen,cpus}=m.load,hot=one>cpus;
      out.push(['load',`load ${one.toFixed(1)}/${cpus}${hot?' high':''}`,`Load average over 1, 5 and 15 minutes: ${one.toFixed(2)}, ${five.toFixed(2)}, ${fifteen.toFixed(2)} on ${cpus} CPUs${hot?'; above the CPU count':''}.`,hot]);}
    else out.push(['load','load n/a','Load average could not be read.']);
    if(m.memory)out.push(['mem',`mem ${pair(m.memory.used,m.memory.total)}`,`Memory in use (total minus available): ${gib(m.memory.used).toFixed(1)} GiB of ${gib(m.memory.total).toFixed(1)} GiB.`]);
    else out.push(['mem','mem n/a','Memory could not be read.']);
    for(const d of m.disks||[]){
      if(d.problem){out.push(['disk:'+d.path,`disk ${label(d.path)} ${d.problem.includes('symlink')?'refused':'n/a'}`,`${d.path}: ${d.problem}.`,true]);continue;}
      const low=d.total>0&&(d.free/d.total<0.05||d.free<1073741824);
      out.push(['disk:'+d.path,`disk ${label(d.path)} ${size(d.free)}${low?' low':''}`,`${d.path}: ${gib(d.free).toFixed(1)} GiB free of ${gib(d.total).toFixed(1)} GiB${low?'; under 5% or 1 GiB free':''}.`,low]);
    }
    if(m.locks){const k=m.locks;
      if(k.problem)out.push(['locks',k.problem.includes('symlink')?'locks refused':'locks n/a',`Lock folder ${k.path}: ${k.problem}.`,true]);
      else{const names=k.names.slice(0,TIP_NAMES),rest=k.names.length-names.length;
        const tail=rest>0?`\n…and ${rest}${k.more?'+':''} more`:k.more?'\n…and more':'';
        const note=k.names_note?`\n(${k.names_note}.)`:'';
        out.push(['locks',`locks ${k.count}${k.more?'+':''}`,`Lock folder ${k.path}: ${k.count}${k.more?' or more':''} ${k.count===1?'entry':'entries'} (nothing is opened).`+note+(names.length?'\n'+names.join('\n')+tail:'')]);}
    }
    return out;
  }
  // Updates the parts in place by id; only a part that appears or goes away is added or removed, so keyboard focus on a
  // reading stays where it is when another reading changes.
  function draw(m,error){
    const line=$('machine-line'),list=error?[['machine','machine n/a',`The machine line could not be read: ${error}`]]:parts(m);
    const have=new Map([...line.querySelectorAll('.machine-part')].map(s=>[s.dataset.id,s])),ids=list.map(p=>p[0]);
    if([...have.keys()].join('\n')!==ids.join('\n')){
      const focused=document.activeElement;
      for(const [id,s] of have)if(!ids.includes(id))s.remove();
      line.querySelectorAll('.machine-sep').forEach(x=>x.remove());
      list.forEach(([id],i)=>{let s=have.get(id);if(!s){s=document.createElement('span');s.className='machine-part';s.dataset.id=id;s.tabIndex=0;}
        if(i){const sep=document.createElement('span');sep.className='machine-sep';sep.setAttribute('aria-hidden','true');sep.textContent='│';line.append(sep);}
        line.append(s);have.set(id,s);});
      if(focused&&focused!==document.activeElement&&line.contains(focused))focused.focus();
    }
    for(const [id,text,tip,hot] of list){const s=have.get(id);
      if(s.textContent!==text)s.textContent=text;if(s.title!==tip)s.title=tip;
      const aria=`${text}. ${tip}`;if(s.getAttribute('aria-label')!==aria)s.setAttribute('aria-label',aria);
      if(hot)s.dataset.hot='true';else delete s.dataset.hot;}
    // With nothing chosen in Settings › Machine, one dim link says where to add disks.
    $('machine-setup').hidden=!!error||!!((m.disks||[]).length||m.locks);
  }
  // The one gate every refresh goes through: window visible, Board shown, no read running and 5 s since the last one
  // (monotonic clock).
  function refresh(){if(document.hidden||!shown()||reading||performance.now()-last<MIN_MS)return;read();}
  function read(){
    last=performance.now();
    reading=invoke('machine_status').then(m=>{if(m.revision>=(AppPrefs.snapshot?.revision??0))draw(m,'');},e=>draw(null,String(e))).finally(()=>{reading=null;});
    return reading;
  }
  // Each Board state read (from the shared 5 s schedule, a show or the window turning visible) may refresh the line too.
  AppNav.onShow('board',refresh);
  AppStates.subscribe(refresh);
  $('machine-setup').onclick=()=>{AppNav.navigate('settings');window.AppSettingsTabs?.select('machine');$('machine-disks').focus();};

  // Settings › Machine. Saved with the other preferences (same revision check); the app checks each new path on save.
  function fill(force){
    const s=AppPrefs.current;if(!s||((edited||saving)&&!force))return;
    $('machine-disks').value=(s.machine_disks||[]).join('\n');$('machine-locks').value=s.machine_lock_dir||'';edited=false;
    const snap=AppPrefs.snapshot,blocked=!snap?.writable||!!snap?.recovery;
    for(const id of ['machine-disks','machine-locks','machine-save'])$(id).disabled=blocked;
  }
  const state=t=>{$('machine-state').textContent=t;};
  for(const id of ['machine-disks','machine-locks'])$(id).addEventListener('input',()=>{edited=true;state('Unsaved changes.');});
  window.addEventListener('agentview:preferences',()=>fill(false));
  AppNav.onShow('settings',()=>fill(false));
  // While a save runs, both fields are disabled, so nothing typed meanwhile can be replaced by the saved values.
  const busy=on=>{saving=on;const snap=AppPrefs.snapshot,blocked=!snap?.writable||!!snap?.recovery;for(const id of ['machine-disks','machine-locks','machine-save'])$(id).disabled=on||blocked;};
  $('machine-save').onclick=async()=>{
    const snap=AppPrefs.snapshot;if(!snap||!snap.writable||snap.recovery){state('Preferences are read-only until they are recovered (General).');return;}
    // Paths are kept exactly as typed: one with a space at either end is refused (the app refuses it too), never trimmed.
    const lines=$('machine-disks').value.split('\n').filter(x=>x!==''),lock=$('machine-locks').value;
    const spaced=[...lines,lock].find(p=>p!==''&&p.trim()!==p);if(spaced!==undefined){state(`Not saved: remove the space at the start or end of "${spaced.slice(0,64)}".`);return;}
    const disks=[...new Set(lines)];
    if(disks.length>8){state(`Up to 8 folders; ${disks.length} given.`);return;}
    const bad=[...disks,lock].find(p=>p&&!p.startsWith('/'));if(bad){state(`Use absolute paths: ${bad.slice(0,64)}`);return;}
    busy(true);state('Saving…');
    try{await AppPrefs.save({...snap.settings,machine_disks:disks,machine_lock_dir:lock},snap.revision);edited=false;fill(true);state('Saved.');refresh();}
    catch(e){state(`Not saved: ${String(e)}`);}
    finally{busy(false);}
  };
  window.AppMachine={refresh};
})();
