// Appended only to the workspace-e2e debug feature. Exercises the real embedded UI.
(async () => {
  const $=id=>document.getElementById(id), invoke=(c,a={})=>window.__TAURI_INTERNALS__.invoke(c,a);
  const report=(k,v)=>{new Image().src=`/__workspace-report?${k}=${encodeURIComponent(v)}`;};
  const assert=(condition,label)=>{if(!condition)throw Error(label);report('check',label);};
  async function until(fn,label) {for(let i=0;i<200;i++){if(await fn())return;await new Promise(r=>setTimeout(r,100));}throw Error(`timeout ${label}; notice=${$('notice')?.textContent}`);}
  const snap=()=>invoke('workspace_snapshot',{agentId:'codex-app-coord'});
  try {
    await until(()=>document.body.dataset.ready==='true'&&document.body.dataset.preferencesReady==='true','workspace ready');
    // The Board is the startup page (the one-time welcome may open over it on a first run with nothing set up).
    assert(document.body.dataset.page==='board'||document.body.dataset.page==='welcome','the Board is the home page');
    await AppWelcome.firstRun();AppNav.navigate('board');assert(!$('home').hidden&&$('show-board').getAttribute('aria-current')==='page','the Board opens from its sidebar entry');
    await until(()=>!$('home-empty').hidden&&$('home-empty').textContent==='No sessions yet — + New session on the Sessions page','an empty Board is one line');
    await until(()=>/load [0-9.]+\/\d+/.test($('machine-line').textContent)&&/mem [0-9.]+\/[0-9.]+[GT]/.test($('machine-line').textContent)&&!$('machine-setup').hidden,'the machine line shows load and memory, and the setup link while nothing is chosen');
    assert($('machine-strip').getBoundingClientRect().height<=24&&!/disk|locks/.test($('machine-line').textContent),'the machine line is one quiet line with nothing personal by default');
    {const m=await invoke('machine_status');assert(m&&m.load&&m.memory&&Number.isSafeInteger(m.revision)&&Array.isArray(m.disks)&&m.disks.length===0&&m.locks===null,'machine_status answers in the workspace window');}
    await AppPrefs.patch({demo_mode:true});await until(()=>document.body.dataset.demo==='true','demo workspace enabled for this test');AppNav.navigate('agents');
    assert(document.body.dataset.demoTimer==='5000','the demo moves on every 5 s while its page is shown');
    AppNav.navigate('sessions');assert(document.body.dataset.demoTimer==='off','the demo timer stops while another page is shown');AppNav.navigate('agents');
    assert(document.body.dataset.demoTimer==='5000','the demo timer runs again when its page is shown');
    if(TEST_NARROW)assert(window.innerWidth<=800,'narrow viewport exercised');
    assert($('show-docs').getClientRects().length>0&&$('show-usage').getClientRects().length>0,'documents and usage navigation remain visible');
    {
      // Sidebar counts, Overview tile links and the first-run welcome page.
      AppNav.setCount('docs',3);assert(!$('nc-docs').hidden&&$('nc-docs').textContent==='3','a count badge shows its number');AppNav.setCount('docs',0);assert($('nc-docs').hidden,'a zero count is hidden');
      AppNav.navigate('overview');assert(document.querySelector('#ov-stats .stat-link[data-go="usage"]'),'Overview tiles link to their pages');
      document.querySelector('#ov-stats .stat-link[data-go="usage"]').click();await until(()=>!$('usage').hidden,'an Overview tile opens its page');
      AppWelcome.show();assert(!$('welcome').hidden&&document.querySelectorAll('[data-welcome]').length===3,'the welcome page offers three starting points');
      document.querySelector('[data-welcome="notes"]').click();await until(()=>!$('notes').hidden,'a welcome card opens its page');
      assert(localStorage.getItem('agentview.welcomeSeen')==='1','choosing marks the welcome as seen');
      // Pages load their data however they are opened, not only on a sidebar click.
      const gitNote=$('git-note').textContent;
      AppNav.navigate('cc');await until(()=>$('cc-projects').textContent!=='—','Claude config loads when opened without a click');
      AppNav.navigate('git');await until(()=>$('git-note').textContent!==gitNote||$('git-repo').options.length>0,'Git loads when opened without a click');
      {const first=[...document.querySelectorAll('.rail .nav-item')].find(b=>b.id!=='show-board'&&b.offsetParent!==null);
       document.body.dispatchEvent(new KeyboardEvent('keydown',{key:'1',altKey:true,bubbles:true}));assert(first.classList.contains('active')&&$('home').hidden,'Alt+1 still opens the first page after the Board');}
      document.body.dispatchEvent(new KeyboardEvent('keydown',{key:'0',altKey:true,bubbles:true}));await until(()=>!$('settings').hidden,'Alt+0 opens Settings');
      assert(!$('quit-box').hidden,'Quit sits on the General settings tab');
      AppSettingsTabs.select('data');assert($('quit-box').hidden,'Quit is not shown on other settings tabs');AppSettingsTabs.select('general');
      assert(!$('close-settings')&&!document.querySelector('.rail-bottom')&&!document.querySelector('footer').textContent.includes('Preview'),'leftover controls removed');
      AppNav.navigate('agents');
    }
    assert(document.querySelectorAll('.agent-row').length===8,'both intake trees and selected project descendants rendered');
    $('project-filter').value='';$('project-filter').dispatchEvent(new Event('input'));
    assert(document.querySelectorAll('.agent-row').length===14,'all projects available');
    report('capture','hierarchy');await new Promise(r=>setTimeout(r,1400));
    $('project-filter').value='Agent App';$('project-filter').dispatchEvent(new Event('input'));
    const s=await snap();assert(s.agents.filter(a=>a.role==='intake').length===2,'separate intake roots');
    $('project-view').click();assert($('roster').textContent.includes('AGENT APP'),'project groups rendered');
    assert($('roster').textContent.includes('Claude /')&&$('roster').textContent.includes('Codex /'),'both provider coordinators grouped');
    $('tree-view').click();
    $('search').value='app-worker';$('search').dispatchEvent(new Event('input'));
    assert(document.querySelectorAll('.agent-row').length===6,'search retains ancestor context');
    $('search').value='';$('search').dispatchEvent(new Event('input'));
    $('show-usage').click();assert(!$('usage').hidden&&$('deck').hidden,'usage view opens');
    await until(()=>$('usage-notice').textContent.includes('Showing saved'),'stored usage loaded');
    assert($('usage-agents').textContent.includes('No registered live sessions')&&$('usage').textContent.includes('Unavailable'),'simulated agents do not receive token measurements');
    report('capture','usage');await new Promise(r=>setTimeout(r,1400));
    $('close-usage').click();
    assert($('agent-name').textContent==='app-coordinator','default selected coordinator');
    if(TEST_PHASE==='first') {
      assert(s.messages.length===0,'isolated new conversation');
      document.querySelector('[data-state=busy]').click();
      await until(async()=>(await snap()).agents.find(a=>a.id==='codex-app-coord').availability==='busy','busy saved');
      $('message').value='Persisted GUI <script>window.pwned=1</script>';
      $('composer').dispatchEvent(new Event('submit',{cancelable:true}));
      await until(async()=>(await snap()).messages.length===1,'composer saved');
      await until(()=>$('messages').textContent.includes('Persisted GUI'),'message rendered');
      assert(!window.pwned&&!$('messages').querySelector('script'),'HTML rendered as text');
      assert((await snap()).messages[0].state==='queued','busy recipient remains queued');
      report('phase','first-restart-ready');
    } else {
      assert(s.messages.length===1&&s.messages[0].state==='queued','queued message survives process restart');
      assert(s.agents.find(a=>a.id==='codex-app-coord').availability==='busy','availability survives process restart');
      document.querySelector('[data-state=idle]').click();
      await until(async()=>(await snap()).messages.length===2,'resumed queued reply');
      const delivered=await snap();assert(delivered.messages[0].state==='delivered'&&delivered.messages[1].reply_to===delivered.messages[0].id,'exactly one reply to persisted message');
      $('message').value='Continue after restart';$('composer').dispatchEvent(new Event('submit',{cancelable:true}));
      await until(async()=>(await snap()).messages.length===4,'continued conversation');
      await until(()=>$('messages').querySelectorAll('.message').length===4,'continued conversation rendered');
      await invoke('workspace_tick');assert((await snap()).messages.length===4,'extra tick produces no duplicate');
      report('phase','restart-preview'); await new Promise(r=>setTimeout(r,2500));
      $('open-docs').click();
      await until(()=>new Promise(resolve=>{const script=document.createElement('script');script.src='/__workspace-docs-status.js';script.onload=()=>{script.remove();resolve(window.__docsDenied);};script.onerror=()=>{script.remove();resolve(false);};document.head.append(script);}),'docs rejects all workspace and session commands');
      await invoke('workspace_control',{agentId:'codex-app-coord',availability:'busy'});
      let firstQueued;
      for(let i=0;i<105;i++) {
        const id=await invoke('workspace_send',{agentId:'codex-app-coord',requestId:`pagination-${i}`,body:`History regression ${i}`});
        if(i===0)firstQueued=id;
      }
      await until(()=>$('messages').querySelectorAll('.message').length===100&&!$('load-older').hidden,'bounded latest page');
      $('load-older').click();await until(()=>$('messages').querySelectorAll('.message').length===109,'older page loaded');
      await invoke('workspace_control',{agentId:'codex-app-coord',availability:'idle'});await invoke('workspace_tick');
      await until(()=>$('messages').querySelector(`[data-message-id="${firstQueued}"] .message-state`)?.textContent.includes('Delivered'),'older loaded message updates after delivery');
      assert(true,'older loaded queue state refreshed');
      report('phase','restart-complete');
    }
    // Allow the runner to capture the actual workspace before ending this process.
    await new Promise(r=>setTimeout(r,2500));report('result','pass');
  } catch(e) {report('error',String(e));report('result','fail');}
})();
