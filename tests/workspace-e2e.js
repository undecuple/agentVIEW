// Appended only to the workspace-e2e debug feature. Exercises the real embedded UI.
(async () => {
  const $=id=>document.getElementById(id), invoke=(c,a={})=>window.__TAURI_INTERNALS__.invoke(c,a);
  const report=(k,v)=>{new Image().src=`/__workspace-report?${k}=${encodeURIComponent(v)}`;};
  const assert=(condition,label)=>{if(!condition)throw Error(label);report('check',label);};
  async function until(fn,label) {for(let i=0;i<200;i++){if(await fn())return;await new Promise(r=>setTimeout(r,100));}throw Error(`timeout ${label}; notice=${$('notice')?.textContent}`);}
  try {
    await until(()=>document.body.dataset.ready==='true'&&document.body.dataset.preferencesReady==='true','workspace ready');
    // The Board is the startup page (the one-time welcome may open over it on a first run with nothing set up).
    assert(document.body.dataset.page==='board'||document.body.dataset.page==='welcome','the Board is the home page');
    await AppWelcome.firstRun();AppNav.navigate('board');assert(!$('home').hidden&&$('show-board').getAttribute('aria-current')==='page','the Board opens from its sidebar entry');
    await until(()=>!$('home-empty').hidden&&$('home-empty').textContent==='No sessions yet — + New session on the Sessions page','an empty Board is one line');
    await until(()=>/load [0-9.]+\/\d+/.test($('machine-line').textContent)&&/mem [0-9.]+\/[0-9.]+[GT]/.test($('machine-line').textContent)&&!$('machine-setup').hidden,'the machine line shows load and memory, and the setup link while nothing is chosen');
    assert($('machine-strip').getBoundingClientRect().height<=24&&!/disk|locks/.test($('machine-line').textContent),'the machine line is one quiet line with nothing personal by default');
    {const m=await invoke('machine_status');assert(m&&m.load&&m.memory&&Number.isSafeInteger(m.revision)&&Array.isArray(m.disks)&&m.disks.length===0&&m.locks===null,'machine_status answers in the workspace window');}
    if(TEST_NARROW)assert(window.innerWidth<=800,'narrow viewport exercised');
    assert($('show-docs').getClientRects().length>0&&$('show-usage').getClientRects().length>0,'documents and usage navigation remain visible');
    {
      // Pages taken out of the app: no sidebar entry, no section, no script; a stale name opens the Board.
      for(const id of ['show-agents','show-git','show-review','deck','git','review','open-docs','pref-demo','back-demo','close-usage','composer','review-queue','git-repo'])assert(!$(id),`${id} is gone`);
      assert(!document.querySelector('script[src="/workspace.js"],script[src="/git.js"],script[src="/review.js"]'),'their scripts are not loaded');
      assert(!document.querySelector('.page-heading,.summary,.demo-note')&&![...$('pref-default-page').options].some(o=>o.value==='agents'),'no demo heading and no removed startup page');
      for(const page of ['agents','git','review']){AppNav.navigate('notes');AppNav.navigate(page);assert(document.body.dataset.page==='board'&&!$('home').hidden,`${page} opens the Board`);}
      AppNav.navigate('notes');AppNav.navigate('no-such-page');assert(document.body.dataset.page==='notes','an unknown page name is ignored');
      // Sidebar counts, Overview tile links and the first-run welcome page.
      AppNav.setCount('docs',3);assert(!$('nc-docs').hidden&&$('nc-docs').textContent==='3','a count badge shows its number');AppNav.setCount('docs',0);assert($('nc-docs').hidden,'a zero count is hidden');
      AppNav.navigate('overview');assert(document.querySelector('#ov-stats .stat-link[data-go="usage"]'),'Overview tiles link to their pages');
      document.querySelector('#ov-stats .stat-link[data-go="usage"]').click();await until(()=>!$('usage').hidden,'an Overview tile opens its page');
      AppNav.navigate('overview');document.querySelector('#ov-stats .stat-link[data-go="sessions"]').click();await until(()=>!$('live').hidden,'the Running tile opens Sessions');
      AppWelcome.show();assert(!$('welcome').hidden&&document.querySelectorAll('[data-welcome]').length===3,'the welcome page offers three starting points');
      for(const b of document.querySelectorAll('[data-welcome]'))assert(['live','docs','notes'].includes(b.dataset.welcome),'welcome links only to pages that exist');
      document.querySelector('[data-welcome="notes"]').click();await until(()=>!$('notes').hidden,'a welcome card opens its page');
      assert(localStorage.getItem('agentview.welcomeSeen')==='1','choosing marks the welcome as seen');
      // Pages load their data however they are opened, not only on a sidebar click.
      AppNav.navigate('cc');await until(()=>$('cc-projects').textContent!=='—','Claude config loads when opened without a click');
      // Flow: subagents per session; Files and Tasks are one line pointing at their hooks until they have rows; one shared 5 s tick while shown.
      assert(!AppFlowTick.running(),'no Flow tick while another page is shown');
      AppNav.navigate('flow');
      assert(!$('flow-svg')&&!$('flow-wrap')&&!$('queues-card')&&!$('board-card')&&!$('board-cols')&&!$('flow-tl'),'Flow has no diagram, queues, project board or recent activity');
      assert(AppFlowTick.running(),'the shared tick runs while Flow is shown');
      Object.defineProperty(document,'hidden',{configurable:true,get:()=>true});document.dispatchEvent(new Event('visibilitychange'));
      try{assert(!AppFlowTick.running(),'the Flow tick stops while the window is hidden');}finally{delete document.hidden;}
      document.dispatchEvent(new Event('visibilitychange'));assert(AppFlowTick.running(),'the Flow tick runs again when the window is visible');
      await until(()=>$('flow').dataset.sessions!==undefined,'the Subagents card loads when opened without a click');
      {const nativeInvoke=AppIPC.invoke;let runs=0;AppIPC.invoke=(c,a)=>{if(c==='workflows_report')runs++;return nativeInvoke(c,a);};
       try{$('flow-reload').click();await until(()=>runs>0,'the page Reload also reloads workflow runs');}finally{AppIPC.invoke=nativeInvoke;}}
      {// Stubbed reads: Codex-only sessions, a subagent whose type chose its own model, a failed read, a filter that matches nothing.
       const nativeInvoke=AppIPC.invoke,sid='0b0e5a5e-1c2d-4e5f-8a9b-0c1d2e3f4a5b';let mode='codex';
       const row=(id,name,provider)=>({id,display_name:name,label:'',project:'p',provider,status:'running',running:true,idle_ms:0});
       const fin=(id,tokens)=>({id,kind:'Explore',description:'Done '+id,state:'finished',depth:1,age:60,tokens,tokens_why:'not read',model:'claude-haiku-4-5',requested_model:null,inherits_main:false,duration:30});
       const done=[fin('f1',{input:1000,output:200,cache_creation:0,cache_read:5}),fin('f2',null)];
       const sub={id:'a1',kind:'Explore',description:'Find callers',state:'running',depth:1,age:5,tokens:null,tokens_why:'running; counted when it finishes',model:'claude-haiku-4-5',requested_model:null,inherits_main:false,duration:10};
       AppIPC.invoke=(c,a)=>{
         if(c==='live_activity')return Promise.resolve(mode==='codex'?[row('codex-x','Codex only','codex')]:[row('codex-x','Codex only','codex'),row(sid,'Claude one','claude')]);
         if(c==='subagents_report')return mode==='fail'?Promise.reject('stub read error'):Promise.resolve({note:'',refused:null,sessions:[{session:sid,skipped:0,truncated:false,more_files:false,search_truncated:false,found:true,main_model:'claude-opus-5-5',subs:mode==='mixed'?[sub,...done]:mode==='doneonly'?done:[sub]}]});
         if(c==='files_access_report')return Promise.resolve([{t:1700000000,session:'abcdefgh-x',project:'p',kind:'read',tool:'Read',path:'/srv/example/a.txt',hidden:false}]);
         return nativeInvoke(c,a);};
       try{
         $('flow-reload').click();await until(()=>$('flow-empty').hidden&&!$('subs-empty').hidden&&$('subs-empty').textContent==='No Claude sessions','with only Codex sessions Flow says "No Claude sessions", not "No sessions yet"');
         mode='claude';$('flow-reload').click();await until(()=>$('subs-body').querySelectorAll('.flow-row').length===1&&!$('subs-table').hidden,'a stubbed subagent row is drawn');
         assert($('subs-body').querySelector('.flow-nomodel')?.textContent==='no model set'&&!$('subs-body').querySelector('.flow-inherit'),'a subagent whose first reply is not the main model is not flagged as inheriting it');
         {// Done: Show / Collapse / Hide. The session line and its totals are the same in every mode.
          const rowsN=()=>$('subs-body').querySelectorAll('.flow-row').length,fold=()=>$('subs-body').querySelector('.flow-fold'),totals=()=>$('subs-body').querySelector('.flow-group')?.textContent;
          const pick=v=>{$('flow-done').value=v;$('flow-done').onchange();};
          mode='mixed';pick('collapse');$('flow-reload').click();
          await until(()=>rowsN()===1&&fold()?.textContent==='▸ 2 done · 1.2k tokens','Collapse folds the finished subagents into one line with their count and counted tokens');
          const t0=totals();assert(t0.includes('3 subagents')&&t0.includes('1 running'),'the session line counts finished subagents while they are folded');
          fold().click();assert(rowsN()===3&&fold().textContent.startsWith('▾ 2 done')&&fold().getAttribute('aria-expanded')==='true'&&document.activeElement===fold(),'the folded line opens in place and keeps keyboard focus');
          fold().click();assert(rowsN()===1&&fold().getAttribute('aria-expanded')==='false','the open line folds again');
          pick('hide');assert(rowsN()===1&&!fold()&&$('subs-body').querySelector('.flow-row').dataset.state==='running'&&totals()===t0,'Hide shows running subagents only and keeps the session totals');
          pick('show');assert(rowsN()===3&&!fold()&&totals()===t0,'Show lists every subagent');
          mode='doneonly';pick('hide');$('flow-reload').click();
          await until(()=>rowsN()===0&&$('subs-body').querySelectorAll('.flow-group').length===1&&!$('subs-table').hidden&&$('subs-empty').hidden,'with only finished subagents, Hide keeps the session line instead of saying there are none');
          pick('collapse');}
         mode='fail';$('flow-reload').click();await until(()=>$('subs-note').textContent.includes('stub read error'),'a failed read shows on the note line');
         assert(!$('subs-body').children.length&&$('subs-table').hidden,'a failed read clears the rows instead of leaving them as they were');
         $('files-kind').value='write';await $('files-kind').onchange();
         assert(!$('files-empty').hidden&&$('files-empty').textContent==='Nothing for this filter'&&$('files-table').hidden&&!$('files-tools').hidden,'Files accessed says when the filter matches nothing');
       }finally{AppIPC.invoke=nativeInvoke;}
       $('files-kind').value='all';await $('files-kind').onchange();$('flow-reload').click();}
      await until(()=>!$('files-empty').hidden&&$('files-empty').textContent==='Needs the files hook — Claude config › Integration'&&$('files-tools').hidden&&$('files-table').hidden,'Files accessed is one line until it has rows');
      await until(()=>!$('tasks-empty').hidden&&$('tasks-empty').textContent==='Needs the tasks hooks — Claude config › Integration'&&$('tasks-tools').hidden,'Tasks is one line until it has rows');
      for(const id of ['files-empty','tasks-empty'])assert($(id).getBoundingClientRect().height<=24,`${id} is one line`);
      assert(!$('flow').querySelector('.card-head p'),'no paragraphs on the Flow cards');
      $('tasks-empty').querySelector('[data-int="tasks"]').click();
      await until(()=>!$('cc').hidden&&document.querySelector('#cc-tabs [data-cc-tab="integration"]').getAttribute('aria-selected')==='true'&&document.activeElement?.matches?.('#int-rows .int-row[data-key="tasks"]'),'the tasks hook line opens Claude config › Integration with focus on the tasks row');
      AppNav.navigate('flow');$('files-empty').querySelector('[data-int="files"]').click();
      await until(()=>!$('cc').hidden&&document.activeElement?.matches?.('#int-rows .int-row[data-key="files"]'),'the files hook line focuses the files row');
      AppNav.navigate('flow');assert(AppFlowTick.running(),'the tick runs again when Flow is shown');AppNav.navigate('cc');
      assert(!AppFlowTick.running(),'the Flow tick stops when Flow is left');
      {// Alt+1..9 follow the visible sidebar pages after the Board, in order.
       const items=[...document.querySelectorAll('.rail .nav-item')].filter(b=>b.id!=='show-board'&&b.offsetParent!==null);
       assert(items.map(b=>b.id).join()==='show-live,show-overview,show-flow,show-usage,show-docs,show-notes,show-cc,show-settings','the sidebar lists the remaining pages in order');
       items.slice(0,9).forEach((b,i)=>{AppNav.navigate('board');document.body.dispatchEvent(new KeyboardEvent('keydown',{key:String(i+1),altKey:true,bubbles:true}));assert(b.classList.contains('active')&&$('home').hidden,`Alt+${i+1} opens ${b.id}`);});
       AppNav.navigate('board');document.body.dispatchEvent(new KeyboardEvent('keydown',{key:'9',altKey:true,bubbles:true}));assert(!$('home').hidden,'Alt+9 does nothing when there is no ninth page');}
      document.body.dispatchEvent(new KeyboardEvent('keydown',{key:'0',altKey:true,bubbles:true}));await until(()=>!$('settings').hidden,'Alt+0 opens Settings');
      assert(!$('quit-box').hidden,'Quit sits on the General settings tab');
      AppSettingsTabs.select('data');assert($('quit-box').hidden,'Quit is not shown on other settings tabs');AppSettingsTabs.select('general');
      assert(!$('close-settings')&&!document.querySelector('.rail-bottom')&&!document.querySelector('footer').textContent.includes('Preview'),'leftover controls removed');
      $('show-usage').click();assert(!$('usage').hidden&&$('home').hidden,'usage view opens');
      await until(()=>$('usage-notice').textContent.includes('Showing saved'),'stored usage loaded');
      report('capture','usage');await new Promise(r=>setTimeout(r,1400));
      AppNav.navigate('board');report('capture','board');await new Promise(r=>setTimeout(r,1400));
    }
    // The demo conversation commands are unregistered; their table stays in the database (checked by the workspace crate tests).
    // A missing-argument error would also throw, so only Tauri's unknown-command or ACL rejection counts as removed. That alone
    // cannot tell an unregistered command from a denied one: the app crate's unit test checks that all 13 are absent from the
    // manifest, generate_handler!, the command functions, the capability and the permission files.
    for(const c of ['workspace_snapshot','workspace_send','workspace_control','workspace_tick','review_files','review_load','review_mark','review_clear','git_repos','git_status','kanban_projects','kanban_board','queues_view']){let why='it still answers';try{await invoke(c,{});}catch(e){why=String(e&&e.message||e);}assert(/not allowed by ACL|not found|not allowed\. Command not found/.test(why)&&!/missing required key|invalid args/.test(why),`${c} is no longer a command (got: ${why})`);}
    if(TEST_PHASE==='first') {
      report('phase','first-restart-ready');
    } else {
      report('phase','restart-preview'); await new Promise(r=>setTimeout(r,2500));
      // The document window has no entry point in the UI any more; the command still opens it, and it must deny every command.
      await invoke('workspace_open_docs');
      await until(()=>new Promise(resolve=>{const script=document.createElement('script');script.src='/__workspace-docs-status.js';script.onload=()=>{script.remove();resolve(window.__docsDenied);};script.onerror=()=>{script.remove();resolve(false);};document.head.append(script);}),'docs rejects all workspace and session commands');
      report('phase','restart-complete');
    }
    // Allow the runner to capture the actual workspace before ending this process.
    await new Promise(r=>setTimeout(r,2500));report('result','pass');
  } catch(e) {report('error',String(e));report('result','fail');}
})();
