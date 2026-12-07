// Test-only layout audit for the real embedded UI: synthetic data, no provider process.
// For each view and interface scale, report text boxes that overlap other text boxes and text clipped by its box.
(async()=>{
  const $=id=>document.getElementById(id),invoke=(c,a={})=>window.__TAURI_INTERNALS__.invoke(c,a);
  const report=(k,v)=>{new Image().src=`/__workspace-report?${k}=${encodeURIComponent(v)}`;};
  const sleep=ms=>new Promise(r=>setTimeout(r,ms));
  async function until(fn,label){for(let i=0;i<200;i++){if(await fn())return;await sleep(100);}throw Error(`timeout ${label}`);}
  // Screen-reader-only text (.sr-only) is clipped to one pixel on purpose and is not part of the visible layout.
  const visible=e=>{if(e.closest('.sr-only'))return false;const s=getComputedStyle(e);if(s.visibility==='hidden'||s.display==='none'||+s.opacity===0)return false;for(let p=e;p;p=p.parentElement)if(p.hidden||getComputedStyle(p).display==='none')return false;return true;};
  // One frame level: a bordered box (all four sides, at least 120x40, not a control) inside another one is a nested frame.
  // A dialog or a positioned layer (drop-down, menu) starts a new level.
  const layer=e=>{const s=getComputedStyle(e);return e.tagName==='DIALOG'||s.position==='fixed'||s.position==='absolute';};
  const isFrame=e=>{if(['BUTTON','INPUT','SELECT','TEXTAREA','DIALOG'].includes(e.tagName))return false;const s=getComputedStyle(e);if(s.display==='none'||s.visibility==='hidden')return false;
    if(!['top','right','bottom','left'].every(k=>parseFloat(s[`border-${k}-width`])>0&&!['none','hidden'].includes(s[`border-${k}-style`])))return false;const r=e.getBoundingClientRect();return r.width>=120&&r.height>=40;};
  const name=e=>e.id?'#'+e.id:e.tagName.toLowerCase()+[...e.classList].map(c=>'.'+c).join('');
  function nestedFrames(){const out=[];for(const e of document.querySelectorAll('body *')){if(!e.getClientRects().length||!isFrame(e)||layer(e))continue;
    for(let p=e.parentElement;p&&p!==document.body;p=p.parentElement){if(layer(p))break;if(isFrame(p)){out.push(`${name(e)} in ${name(p)}`);break;}}}return out;}
  const framesSeen=new Set();
  function audit(){
    const boxes=[];const walker=document.createTreeWalker(document.body,NodeFilter.SHOW_TEXT);
    while(walker.nextNode()){
      const n=walker.currentNode;if(!n.nodeValue.trim())continue;const el=n.parentElement;
      if(!el||['SCRIPT','STYLE','OPTION'].includes(el.tagName)||el.closest('.xterm,pre,#live-terminal')||!visible(el))continue;
      const r=document.createRange();r.selectNodeContents(n);
      for(const q0 of r.getClientRects()){
        if(q0.width<2||q0.height<4)continue;
        // Intersect with every clipping ancestor and the viewport: scrolled-out text is not visible.
        let L=Math.max(q0.left,0),T=Math.max(q0.top,0),R=Math.min(q0.right,innerWidth),B=Math.min(q0.bottom,innerHeight);
        for(let p=el;p&&p!==document.documentElement;p=p.parentElement){
          const s=getComputedStyle(p);if(s.overflowX!=='visible'||s.overflowY!=='visible'){const c=p.getBoundingClientRect();L=Math.max(L,c.left);T=Math.max(T,c.top);R=Math.min(R,c.right);B=Math.min(B,c.bottom);}
        }
        if((R-L)*(B-T)<0.6*q0.width*q0.height)continue;
        // Text hidden behind an opaque element drawn on top (for example the sticky save bar) is not an overlap.
        const top=document.elementFromPoint((L+R)/2,(T+B)/2);if(top&&!top.contains(el)&&!el.contains(top))continue;
        boxes.push({el,n,x:L,y:T,w:R-L,h:B-T,t:n.nodeValue.trim().slice(0,30),q:q0});
      }
    }
    const clipped=[];const hits=[];
    for(let i=0;i<boxes.length;i++)for(let j=i+1;j<boxes.length;j++){
      const a=boxes[i],b=boxes[j];if(a.el===b.el||a.el.contains(b.el)&&a.n===b.n)continue;
      const ox=Math.min(a.x+a.w,b.x+b.w)-Math.max(a.x,b.x),oy=Math.min(a.y+a.h,b.y+b.h)-Math.max(a.y,b.y);
      if(ox>2&&oy>3&&ox*oy>12)hits.push(`${a.t}|${b.t}`);
    }
    for(const e of document.querySelectorAll('button,label,th,td,strong,small,h1,h2,h3,span,p,legend,summary,a')){
      if(!visible(e))continue;const s=getComputedStyle(e);
      if(e.scrollWidth>e.clientWidth+1&&e.clientWidth>0&&['hidden','clip'].includes(s.overflowX)&&s.textOverflow!=='ellipsis')clipped.push((e.textContent||'').trim().slice(0,30));
    }
    for(const b of boxes){
      const p=b.el.parentElement;if(!p||b.el===document.body)continue;
      const s=getComputedStyle(p);if(['auto','scroll','hidden','clip'].includes(s.overflowX)||s.display==='contents'||s.display==='inline')continue;
      {const own=getComputedStyle(b.el);if(['hidden','clip'].includes(own.overflowX)&&own.textOverflow==='ellipsis')continue;} // an ellipsised element is meant to be cut
      const c=p.getBoundingClientRect();if(c.width===0)continue;
      if(b.q.right>c.right+1.5||b.q.left<c.left-1.5)clipped.push('SPILL '+b.el.tagName+'#'+(b.el.id||b.el.className)+' in '+p.tagName+'#'+(p.id||p.className)+' '+b.t);
    }
    const frames=nestedFrames();frames.forEach(f=>framesSeen.add(f));
    return {hits,clipped,frames,scrollX:document.documentElement.scrollWidth>window.innerWidth+1};
  }
  const out=[];const findings=[];
  async function check(view,scale){
    await sleep(400);const r=audit();
    if(r.hits.length||r.clipped.length||r.scrollX)findings.push(`${view}@${scale}% overlaps=${r.hits.length} clipped=${r.clipped.length} hscroll=${r.scrollX}`);
    report('audit',`${view}@${scale}% w=${innerWidth} overlaps=${r.hits.length} clipped=${r.clipped.length} frames=${r.frames.length} hscroll=${r.scrollX} ${r.frames.slice(0,3).join(' ;; ')} ${r.hits.slice(0,6).join(' ;; ')} ${[...new Set(r.clipped)].slice(0,5).join(' ;; ')}`);
    return r;
  }
  const views=[['board','show-board'],['sessions','show-live'],['overview','show-overview'],['flow','show-flow'],['notes','show-notes'],['cc','show-cc'],['usage','show-usage'],['settings','show-settings']];
  async function setScale(v){
    $('show-settings').click();
    const e=$('pref-ui-scale');e.value=String(v);e.dispatchEvent(new Event('input',{bubbles:true}));
    const rev=(await invoke('app_settings_snapshot')).revision;
    $('settings-form').dispatchEvent(new Event('submit',{cancelable:true}));
    await until(async()=>(await invoke('app_settings_snapshot')).revision>rev,'saved');
    await until(()=>document.body.dataset.appliedScale===String(v),'applied');await sleep(500);
  }
  // Long synthetic values the real views render (paths, labels, session IDs, big counters).
  function stress(){
    const long='/home/user/projects/a-very-long-project-directory-name/with/many/nested/folders/and-a-long-final-name';
    const roster=$('live-roster');
    if(roster&&!roster.querySelector('[data-stress]')){for(const l of ['Example long-named coordinator with a long label','demo','example-coord']){
      // The same markup live.js draws for a roster row: state dot, name, state word.
      const b=document.createElement('button');b.type='button';b.className='live-session';b.dataset.stress='1';b.title=`${l} · Claude Code · running`;
      const d=document.createElement('span');d.className='dot running';d.setAttribute('aria-hidden','true');
      const n=document.createElement('span');n.className='live-row-name';n.textContent=l;const s=document.createElement('span');s.className='live-row-state';s.textContent='running';
      b.append(d,n,s);roster.append(b);}}
    if($('live-project')){$('live-project').textContent=long;$('live-name').textContent='Claude Code · Example long-named coordinator with a long label';
      $('live-identity').textContent=`${long} · App 0123456789abcdef0123456789abcdef · Provider 0123456789abcdef0123456789abcdef-0123 · 2.1.99 (Claude Code) · /nix/store/abcdefghijklmnopqrstuvwxyz0123456789-claude/bin/claude`;}
    for(const id of ['usage-agents','usage-days']){const tb=$(id);if(tb&&!tb.querySelector('[data-stress]')){
      const tr=document.createElement('tr');tr.dataset.stress='1';for(const v of [...(id==='usage-agents'?['Example long-named coordinator / session 0123456789abcdef','312.4k high']:['2026-11-23']),'123,456,789','98,765,432','1,234,567,890','12,345,678','2,469,135,780'])
        {const td=document.createElement('td');td.textContent=v;tr.append(td);}tb.append(tr);}}
  }
  try{
    await until(()=>document.body.dataset.ready==='true'&&document.body.dataset.preferencesReady==='true','ready');
    for(const scale of [100,125,150,80]){
      await setScale(scale);
      for(const [name,btn] of views){
        $(btn).click();await sleep(300);stress();
        await check(name,scale);
        if(name==='cc'){for(const tb of ['settings','skills','memory','history','projects']){window.AppCcTabs.select(tb);await check('cc-'+tb,scale);}}
        if(name==='settings'){for(const tab of ['data','notifications','about']){window.AppSettingsTabs.select(tab);await check('settings-'+tab,scale);}window.AppSettingsTabs.select('general');}
        if(name==='flow'){await sleep(1500);await until(()=>$('tasks-body').children.length>=3&&$('wfruns-body').children.length>=1,'seeded tasks and workflow rows');
          report('tasks',`rows=${$('tasks-body').children.length} runs=${$('wfruns-body').children.length}`);$('tasks-table').closest('.card').scrollIntoView({block:'start'});await sleep(300);
          // Synthetic sessions with subagents (the fixture has no live sessions): long names, every state, own and inherited models.
          const sid=i=>`0000000${i}-1c2d-4e5f-8a9b-0c1d2e3f4a5b`,mk=(i,state,age)=>({id:'a'+i,kind:i%2?'general-purpose':'Explore',description:'Review the very long synthetic description of what this subagent was asked to do here',state,depth:1+(i%3),age,
            tokens:i%3?null:{input:1234567,output:89012,cache_creation:3456,cache_read:9876543},tokens_why:'running; counted when it finishes',model:i===6?null:i===4?'claude-haiku-4-5':i%2?'claude-sonnet-5-5':'claude-opus-5-5',requested_model:i%2?'sonnet':null,inherits_main:!(i%2)&&i!==4,duration:i===5?null:age*7+93784});
          const rows=[0,1,2].map(i=>({id:sid(i),display_name:'Example long-named coordinator '+i,label:'',project:'a-very-long-synthetic-project-directory-name',provider:'claude',status:'running',running:true,idle_ms:0}));
          const rep={note:'',sessions:[{session:sid(0),main_model:'claude-opus-5-5',skipped:2,truncated:true,more_files:true,search_truncated:false,found:true,subs:[mk(1,'running',5),mk(2,'running',30),mk(3,'finished',120),mk(4,'stale',900),mk(5,'finished',1800),mk(6,'finished',7200)]},{session:sid(1),skipped:0,truncated:false,subs:[mk(7,'finished',60)]},{session:sid(2),skipped:0,truncated:false,subs:[]}]};
          window.AppFlow.show(rows,rep);await sleep(200);
          const body=$('subs-body'),subRows=body.querySelectorAll('.flow-row'),groups=body.querySelectorAll('.flow-group');
          if(subRows.length!==7||groups.length!==2)throw new Error(`subagent rows ${subRows.length}, session lines ${groups.length}`);
          if(!/6 subagents · 2 running · 2\.7M tokens \(2 of 6 counted\)/.test(groups[0].textContent))throw new Error('session total line: '+groups[0].textContent);
          const inh=body.querySelectorAll('.flow-inherit');if(inh.length!==2||[...inh].some(e=>e.textContent!=='inherits main model'))throw new Error('inherits flag on the two subagents with no model of their own that run on the main model');
          const own=body.querySelector('[data-id=a4] .flow-nomodel');if(!own||own.textContent!=='no model set'||getComputedStyle(own).color!==getComputedStyle(own.parentElement).color)throw new Error('a subagent whose type chose another model reads "no model set" in the row colour');
          const inhColour=where=>{const c=getComputedStyle(inh[0]).color,p=document.createElement('span');p.style.color='var(--yellow)';body.append(p);const ny=getComputedStyle(p).color;p.remove();
            if(c===getComputedStyle(inh[0].parentElement).color||c===ny)throw new Error(`inherits main model has its own warning colour, not the needs-you amber (${where}: ${c} vs ${ny})`);};
          inhColour('default');
          if(!body.querySelector('[data-id=a1] .flow-model').textContent.startsWith('sonnet-5-5'))throw new Error('model shown without the claude- prefix');
          if([...subRows].some(r=>r.getBoundingClientRect().height>30))throw new Error('one line per subagent');
          if($('flow-nosubs').hidden||!$('flow-nosubs').textContent.includes('coordinator 2'))throw new Error('sessions without subagents share one line');
          report('subs',`rows=${subRows.length} groups=${groups.length} inherit=${inh.length}`);
          await check('flow-subs',scale);$('subs-table').scrollIntoView({block:'start'});await sleep(300);report('capture',`flowsubs-${scale}`);await sleep(1300);
          if(scale===100){const was=AppPrefs.current?.theme;
            for(const [theme,shot] of [['papercolor-dark','flowpcdark'],['papercolor-light','flowpclight']]){await AppPrefs.patch({theme});await sleep(600);inhColour(theme);$('flow').scrollIntoView({block:'start'});await sleep(200);report('capture',`${shot}-${scale}`);await sleep(1500);}
            for(const theme of ['light','dark']){await AppPrefs.patch({theme});await sleep(400);inhColour(theme);}
            if(was)await AppPrefs.patch({theme:was});await sleep(300);}
          $('tasks-table').closest('.card').scrollIntoView({block:'start'});await sleep(300);}
        report('capture',`${name}-${scale}`);await sleep(1300);
      }
    }
    if(framesSeen.size)throw new Error('nested frames: '+[...framesSeen].slice(0,6).join(' ;; '));
    // Overlapping text, clipped text and a horizontal page scroll fail the run; the audit lines above say where.
    if(findings.length)throw new Error(`${findings.length} view(s) with layout findings: `+findings.slice(0,6).join(' ;; '));
    report('result','pass');
  }catch(e){report('result',`fail ${e.message}`);}
})();
