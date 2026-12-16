// Test-only app-owned preferences: synthetic data, no provider process or login.
(async()=>{
  const $=id=>document.getElementById(id),invoke=(c,a={})=>window.__TAURI_INTERNALS__.invoke(c,a);
  const report=(key,value)=>{new Image().src=`/__workspace-report?${key}=${encodeURIComponent(value)}`;};
  const assert=(ok,label)=>{if(!ok)throw Error(label);report('check',label);};
  async function until(fn,label){for(let i=0;i<200;i++){if(await fn())return;await new Promise(r=>setTimeout(r,100));}throw Error(`timeout ${label}: ${$('settings-notice').textContent}`);}
  const input=(id,value)=>{const e=$(id);if(e.type==='checkbox')e.checked=value;else e.value=value;e.dispatchEvent(new Event('input',{bubbles:true}));};
  const snapshot=()=>invoke('app_settings_snapshot');
  async function save(){const before=(await snapshot()).revision;$('settings-form').dispatchEvent(new Event('submit',{cancelable:true}));await until(async()=>(await snapshot()).revision>before,'settings saved');await until(()=>$('settings-notice').textContent==='Preferences saved.','save UI completed');}
  async function capture(name){report('capture',name);await new Promise(r=>setTimeout(r,1400));}
  try{
    await until(()=>document.body.dataset.ready==='true'&&document.body.dataset.preferencesReady==='true','all startup listeners ready');
    if(TEST_PHASE==='first'){
      assert((await snapshot()).revision===0,'missing preferences load without a write');
      $('show-live').click();input('live-filter','codex');$('live-filter').dispatchEvent(new Event('change'));
      $('show-settings').click();
      input('pref-theme','light');input('pref-ui-scale',110);input('pref-density','compact');input('pref-default-page','usage');input('pref-provider','codex');input('pref-remember',true);
      assert(!$('pref-resume-start').checked&&(await snapshot()).settings.resume_on_start===false,'resume at startup is off by default');input('pref-resume-start',true);
      assert($('pref-memory-cap').checked&&(await snapshot()).settings.session_memory_cap===true,'memory cap is on by default');input('pref-memory-cap',false);
      input('pref-font-size',16);input('pref-scrollback',1000);input('pref-cursor-blink',false);input('pref-usage-provider','codex');input('pref-usage-period','today');input('pref-refresh',60);
      const row=$('settings-prompts').querySelector('[data-preset=inbox]');row.querySelector('input').value='Inbox fixture';row.querySelector('input').dispatchEvent(new Event('input',{bubbles:true}));
      row.querySelector('textarea').value='DIAGNOSTIC_SECRET_MARKER Review the shared inbox.';row.querySelector('textarea').dispatchEvent(new Event('input',{bubbles:true}));
      row.querySelector('[data-move=down]').click();
      const nativeApplyInvoke=AppIPC.invoke;let failedApply=false;
      AppIPC.invoke=(command,args)=>{if(command==='app_settings_apply'&&!failedApply){failedApply=true;return Promise.reject('synthetic scale failure');}return nativeApplyInvoke(command,args);};
      await save();await until(()=>$('preferences-notice').textContent.includes('scaling could not be applied'),'failed appearance remains visible after successful persistence');
      AppIPC.invoke=nativeApplyInvoke;$('settings-reload').click();
      await until(()=>document.body.dataset.appliedScale==='110','native scale applied');
      assert(!$('preferences-notice').textContent,'retry clears the scale error only after successful apply');
      const saved=await snapshot();assert(saved.settings.theme==='light'&&saved.settings.preferred_provider==='codex','appearance/provider preferences persisted');
      assert(saved.settings.resume_on_start===true,'resume at startup saved');assert(saved.settings.session_memory_cap===false,'memory cap off saved');
      assert(getComputedStyle(document.documentElement).getPropertyValue('--bg').trim()==='#fdfbfa','agentVIEW light palette applied');
      assert(saved.settings.quick_prompts[1].id==='inbox'&&saved.settings.quick_prompts[1].label==='Inbox fixture','preset edit and reorder persisted');
      assert((await invoke('live_snapshot')).length===0,'settings and About do not launch/register a CLI');
      let conflict=false;try{await invoke('app_settings_save',{expectedRevision:0,settings:saved.settings});}catch(_){conflict=true;}assert(conflict,'stale settings revision cannot overwrite a newer save');
      input('pref-font-size',18);
      await invoke('app_settings_save',{expectedRevision:saved.revision,settings:{...saved.settings,terminal_font_size:17}});
      $('settings-form').dispatchEvent(new Event('submit',{cancelable:true}));
      await until(()=>$('settings-notice').textContent.includes('draft is preserved'),'stale UI draft surfaced');
      assert($('pref-font-size').value==='18'&&(await snapshot()).settings.terminal_font_size===17,'stale form preserves draft and stored newer value');
      $('settings-reload').click();await until(()=>$('pref-font-size').value==='17','explicit reload');input('pref-font-size',16);await save();
      $('settings-export').click();await until(()=>$('settings-export-status').textContent.includes('Report saved locally:'),'native diagnostic export');
      assert(!$('settings-report').textContent.includes('DIAGNOSTIC_SECRET_MARKER')&&!$('settings-report').textContent.includes('/tmp/'),'diagnostics exclude preset text and filesystem paths');
      assert(document.documentElement.scrollWidth<=window.innerWidth+1,'settings fit the current viewport');
      document.scrollingElement.scrollTop=0;await capture('settings-light');
      input('pref-theme','dark');await save();document.scrollingElement.scrollTop=0;await capture('settings-dark');
      input('pref-theme','system');await save();assert(document.documentElement.dataset.theme===(matchMedia('(prefers-color-scheme: light)').matches?'light':'dark'),'System theme follows the OS preference');
      input('pref-theme','papercolor-light');await save();
      assert(document.documentElement.dataset.theme==='papercolor-light'&&getComputedStyle(document.documentElement).getPropertyValue('--bg').trim()==='#eeeeee'&&document.querySelector('.brand-symbol').src.endsWith('/agentview-light.svg'),'PaperColor Light applies with the light mark');
      input('pref-theme','papercolor-dark');await save();
      assert(document.documentElement.dataset.theme==='papercolor-dark'&&getComputedStyle(document.documentElement).getPropertyValue('--bg').trim()==='#1c1c1c','PaperColor Dark applies');
      // Contrast of the 12 px chrome words against the page: body text and the needs-you amber at least 4.5:1, dim text at least 3:1, in every theme.
      const lum=c=>{const v=c.match(/[\d.]+/g).slice(0,3).map(x=>{x/=255;return x<=0.03928?x/12.92:((x+0.055)/1.055)**2.4;});return 0.2126*v[0]+0.7152*v[1]+0.0722*v[2];};
      const tok=t=>{const e=document.createElement('span');e.style.color=`var(--${t})`;document.body.append(e);const c=getComputedStyle(e).color;e.remove();return c;};
      const ratio=(a,b)=>{const x=lum(tok(a)),y=lum(tok(b));return (Math.max(x,y)+0.05)/(Math.min(x,y)+0.05);};
      const rgb=c=>{const n=c.match(/[\d.]+/g).map(Number);const k=c.startsWith('color(')?255:1;return [n[0]*k,n[1]*k,n[2]*k,n.length>3?n[3]:1];};
      const over=(top,under)=>top[3]>=1?top:[0,1,2].map(i=>top[i]*top[3]+under[i]*(1-top[3])).concat(1);
      const bgOf=el=>{const c=rgb(getComputedStyle(el).backgroundColor);return c[3]>=1?c:over(c,el.parentElement?bgOf(el.parentElement):rgb(tok('bg')));};
      const lumOf=v=>{const w=v.slice(0,3).map(x=>{x/=255;return x<=0.03928?x/12.92:((x+0.055)/1.055)**2.4;});return 0.2126*w[0]+0.7152*w[1]+0.0722*w[2];};
      const shown=el=>{const b=bgOf(el),x=lumOf(over(rgb(getComputedStyle(el).color),b)),y=lumOf(b);return (Math.max(x,y)+0.05)/(Math.min(x,y)+0.05);};
      for(const theme of ['dark','light','papercolor-light','papercolor-dark']){
        input('pref-theme',theme);await save();await until(()=>document.documentElement.dataset.theme===theme,'theme '+theme);
        for(const [t,min] of [['text',4.5],['yellow',4.5],['muted',3]]){const r=ratio(t,'bg');assert(r>=min,`${theme}: --${t} on --bg is ${r.toFixed(2)}:1, needs ${min}:1`);}
        // Computed text and background together (the background read through transparent parents): an enabled Start button under
        // hover, with the stylesheet's hover rules copied in place for a class, and the preferences warning.
        {const start=$('live-start'),notice=$('preferences-notice'),wasDisabled=start.disabled,wasText=notice.textContent,added=[];
          const walk=list=>{for(let i=0;i<list.length;i++){const r=list[i];if(r instanceof CSSStyleRule){if(r.selectorText.includes(':hover')){const box=r.parentRule||r.parentStyleSheet;box.insertRule(r.cssText.replaceAll(':hover','.test-hover'),i+1);added.push(box.cssRules[i+1]);i++;}}else if(r.cssRules)walk(r.cssRules);}};
          for(const sheet of document.styleSheets)walk(sheet.cssRules);
          try{
            start.disabled=false;start.classList.add('test-hover');notice.textContent='Saved preferences could not be read; defaults are shown.';
            for(const [el,what] of [[start,'Start button under hover'],[notice,'preferences warning']]){const r=shown(el);assert(r>=4.5,`${theme}: ${what} text is ${r.toFixed(2)}:1 on its background, needs 4.5:1`);}
          }finally{
            start.classList.remove('test-hover');start.disabled=wasDisabled;notice.textContent=wasText;
            for(const rule of added.reverse()){const box=rule.parentRule||rule.parentStyleSheet;box.deleteRule([...box.cssRules].indexOf(rule));}
          }}
      }
      input('pref-theme','light');await save();
    }else if(TEST_PHASE==='restart'){
      await until(()=>!$('usage').hidden&&$('usage-notice').textContent.includes('Showing saved'),'saved default Usage page loads on fast startup');
      assert(document.documentElement.dataset.theme==='light'&&document.body.dataset.appliedScale==='110','theme and native scale restored on restart');
      assert($('usage-provider').value==='codex'&&$('usage-period').value==='today','usage defaults restored before rendering');
      {const h=(await snapshot()).settings;assert(h.hierarchy_project==='Agent App'&&h.hierarchy_view==='tree'&&h.demo_mode===false,'stored demo filters and the demo flag are kept as they were (no page edits them now)');}
      $('show-live').click();assert($('live-provider').value==='codex'&&$('live-filter').value==='codex','preferred provider and session filter restored');
      assert([...document.querySelectorAll('#quick-buttons button')][1].textContent==='Inbox fixture','custom quick buttons restored after restart');
      assert((await invoke('live_snapshot')).length===0,'opening saved Sessions page does not launch a CLI');
      $('show-settings').click();assert($('pref-resume-start').checked&&(await snapshot()).settings.resume_on_start===true,'resume at startup persisted across restart');assert(!$('pref-memory-cap').checked,'memory cap off persisted across restart');$('show-live').click();
      // Advance only the optional usage timer; real IPC/storage still run.
      const nativeTimeout=window.setTimeout,nativeFocus=document.hasFocus,nativeInvoke=AppIPC.invoke;
      const callbacks=[];let refreshes=0;document.hasFocus=()=>true;
      window.setTimeout=(fn,delay,...args)=>{if(delay===60000){callbacks.push(fn);return nativeTimeout.call(window,()=>{},60000);}return nativeTimeout.call(window,fn,delay,...args);};
      AppIPC.invoke=(command,args)=>{if(command==='usage_refresh')refreshes++;return nativeInvoke(command,args);};
      $('show-usage').click();await until(()=>callbacks.length>0&&$('usage-notice').textContent.includes('Showing saved'),'opt-in timer armed after saved snapshot loaded');
      await callbacks.pop()();assert(refreshes===1,'optional timer performs a real local refresh');
      const pending=callbacks.pop();$('show-settings').click();if(pending)await pending();assert(refreshes===1,'hidden Usage does not refresh from an old timer callback');
      window.setTimeout=nativeTimeout;document.hasFocus=nativeFocus;AppIPC.invoke=nativeInvoke;
      $('pref-reset-prompts').click();await save();assert((await snapshot()).settings.quick_prompts[0].label==='Review shared inbox','restore default presets works separately');
      { // tabs and the issue helper
        const vis=id=>!$(id).hidden;
        window.AppSettingsTabs.select('general');assert(!vis('hook-box')&&!vis('codexcfg-box')&&!vis('limits-box')&&!vis('desk-box')&&!vis('ih-box'),'notification and about cards are hidden on General');
        window.AppSettingsTabs.select('notifications');assert(vis('hook-box')&&vis('codexcfg-box')&&vis('limits-box')&&vis('desk-box')&&vis('wait-box')&&!vis('ih-box'),'all notification cards show on the Notifications tab only');
        { // wait alert: no choice saved means off, whatever channels are on; the minutes are range-checked
          const w=await invoke('wait_alert');assert(w.chosen===null&&w.minutes===10&&!w.enabled&&!$('wait-on').checked,'wait alert defaults: no choice, 10 minutes, off');
          $('wait-min').value='12';$('wait-min').dispatchEvent(new Event('change'));await until(async()=>(await invoke('wait_alert')).minutes===12,'wait alert minutes saved');{const m=await invoke('wait_alert');assert(m.chosen===null&&!m.enabled,'setting the minutes does not switch the alert on');}
          let refused=0;for(const m of [0,121])try{await invoke('wait_alert',{minutes:m});}catch(_){refused++;}assert(refused===2&&(await invoke('wait_alert')).minutes===12,'wait alert minutes outside 1-120 are refused');
          $('wait-on').checked=true;$('wait-on').dispatchEvent(new Event('change'));await until(async()=>(await invoke('wait_alert')).chosen===true,'wait alert switched on');
          $('wait-on').checked=false;$('wait-on').dispatchEvent(new Event('change'));await until(()=>$('wait-state').textContent==='Off.','wait alert switched off');
          const off=await invoke('wait_alert');assert(off.chosen===false&&!off.enabled&&off.minutes===12,'wait alert off keeps the minutes');
        }
        { // blocked-card alert: off by default, its switch on Notifications sets and clears the opt-in flag
          assert(vis('board-alert-box')&&!(await invoke('kanban_alert'))&&!$('board-alert').checked,'blocked-card alert is off by default and shown on Notifications');
          $('board-alert').checked=true;$('board-alert').dispatchEvent(new Event('change'));await until(async()=>(await invoke('kanban_alert'))===true&&$('board-alert-state').textContent==='On.','blocked-card alert switched on');
          $('board-alert').checked=false;$('board-alert').dispatchEvent(new Event('change'));await until(async()=>(await invoke('kanban_alert'))===false&&$('board-alert-state').textContent==='Off.','blocked-card alert switched off');
        }
        { // Settings › Machine: empty by default, shape-checked, symlinks refused, shown on the Board, never in a bundle
          window.AppSettingsTabs.select('machine');assert(vis('machine-box')&&!vis('wait-box')&&!vis('hook-box')&&!vis('bundle-box'),'the Machine card shows on its own tab');
          const s0=(await snapshot()).settings;assert(s0.machine_disks.length===0&&s0.machine_lock_dir===''&&$('machine-disks').value===''&&$('machine-locks').value==='','nothing is watched by default');
          const data=(await invoke('app_about')).data_directory,run=data.slice(0,data.lastIndexOf('/'));
          const mset=(id,v)=>{$(id).value=v;$(id).dispatchEvent(new Event('input'));};
          const msave=async(disks,lock)=>{mset('machine-disks',disks);mset('machine-locks',lock);$('machine-save').click();await until(()=>/^(Saved\.|Not saved|Up to|Use absolute)/.test($('machine-state').textContent),'machine save finished');return $('machine-state').textContent;};
          const rev=(await snapshot()).revision;
          assert((await msave('tmp','')).startsWith('Use absolute'),'a relative folder is refused');
          assert((await msave(Array.from({length:9},(_,i)=>'/d'+i).join('\n'),'')).startsWith('Up to 8'),'more than 8 folders are refused');
          assert(/symlink/.test(await msave(run+'/machine-link','')),'a symlinked folder is refused');
          assert(/symlink/.test(await msave('',run+'/machine-link')),'a symlinked lock folder is refused');
          assert((await msave(data+'/../data','')).startsWith('Not saved'),'a path with .. is refused');
          assert(/space at the start or end/.test(await msave(data+' ',''))&&/space at the start or end/.test(await msave('',' '+data)),'a path with a space at either end is refused, not trimmed');
          let rawSpace='';try{await invoke('app_settings_save',{expectedRevision:rev,settings:{...(await snapshot()).settings,machine_lock_dir:data+' '}});}catch(e){rawSpace=String(e);}assert(/starts or ends with a space/.test(rawSpace),'the command refuses a path with a surrounding space too');
          let raw=false;try{await invoke('app_settings_save',{expectedRevision:rev,settings:{...(await snapshot()).settings,machine_disks:['/x/']}});}catch(_){raw=true;}assert(raw,'the command refuses a badly shaped path too');
          assert((await snapshot()).revision===rev,'nothing refused was saved');
          mset('machine-disks','/\n'+data);mset('machine-locks',data);$('machine-save').click();
          assert($('machine-disks').disabled&&$('machine-locks').disabled&&$('machine-save').disabled,'both fields are disabled while the save runs');
          await until(()=>/^(Saved\.|Not saved)/.test($('machine-state').textContent),'machine save finished');
          assert($('machine-state').textContent==='Saved.'&&!$('machine-disks').disabled&&!$('machine-locks').disabled,'absolute canonical folders are saved and the fields come back');
          const st=(await snapshot()).settings;assert(st.machine_disks.join('|')==='/|'+data&&st.machine_lock_dir===data,'machine paths persisted in the app settings');
          const m=await invoke('machine_status');
          assert(m.load&&m.load.cpus>0&&m.memory&&m.memory.total>=m.memory.used&&m.disks.length===2&&m.disks.every(d=>!d.problem&&d.total>0),'load, memory and free space are read');
          assert(m.locks&&!m.locks.problem&&m.locks.count>=1&&m.locks.names.includes('workspace.sqlite3')&&!m.locks.more&&m.locks.names_note===null,'a private lock folder of this account is counted by name');
          assert(m.revision===(await snapshot()).revision,'the reading carries the settings revision it was taken for');
          AppNav.navigate('board');await until(()=>/load [0-9.]+\/\d+/.test($('machine-line').textContent)&&/mem /.test($('machine-line').textContent)&&/disk data /.test($('machine-line').textContent)&&/locks \d/.test($('machine-line').textContent),'the Board shows the machine line');
          assert($('machine-setup').hidden&&$('machine-strip').getBoundingClientRect().height<=24,'one line, no setup link once folders are chosen');
          const b=await invoke('bundle_export');assert(b.name,'bundle exported for the path check (done by the test script)');
          AppNav.navigate('settings');window.AppSettingsTabs.select('machine');
          assert((await msave('',''))==='Saved.'&&(await snapshot()).settings.machine_disks.length===0,'machine folders can be cleared');
          AppNav.navigate('board');await until(()=>!$('machine-setup').hidden&&!/disk/.test($('machine-line').textContent),'with nothing chosen: load and memory plus the setup link');
          $('machine-setup').click();await until(()=>!$('settings').hidden&&vis('machine-box'),'the setup link opens Settings › Machine');
        }
        window.AppSettingsTabs.select('about');assert(vis('ih-box')&&!vis('desk-box'),'the issue helper shows on the About tab');
        const set=(id,v)=>{$(id).value=v;$(id).dispatchEvent(new Event('input'));};
        await until(()=>$('ih-version').value.startsWith('agentVIEW '),'issue helper knows the version');
        set('ih-title','Terminal blank after resume');set('ih-what','It stays blank. Log in /'+'home/someone/proj/x.log');
        assert($('ih-copy-link').disabled&&/distribution/.test($('ih-note').textContent),'bug link needs the system field');
        set('ih-system','Arch Linux, WebKitGTK 2.46');
        assert(!$('ih-copy-link').disabled,'link enabled when the form is complete');
        const u=new URL($('ih-link').value);
        assert(u.origin+u.pathname==='https://github.com/undecuple/agentVIEW/issues/new'&&u.searchParams.get('template')==='bug_report.yml'&&u.searchParams.get('build').startsWith('agentVIEW ')&&u.searchParams.get('system')==='Arch Linux, WebKitGTK 2.46','link targets the bug form with its field ids');
        assert(u.searchParams.get('what').includes('~/proj/x.log')&&!u.searchParams.get('what').includes('/home/'),'home-folder paths are shortened');
        set('ih-what','token ghp_'+'abcdefghijklmnopqrstuvwxyz0123456789');
        assert($('ih-copy-link').disabled&&$('ih-copy-what').disabled&&/token/.test($('ih-note').textContent),'a token-shaped string blocks copying');
        set('ih-what','x');$('ih-kind').value='feature';$('ih-kind').dispatchEvent(new Event('input'));
        assert(new URL($('ih-link').value).searchParams.get('template')==='feature_request.yml'&&!new URL($('ih-link').value).searchParams.has('build'),'feature link uses the feature form');
        window.AppSettingsTabs.select('general');
      }
      assert([...$('pref-lib').options].some(o=>o.value==='role-worker'&&o.textContent==='Onboard: Worker'),'role onboarding prompts are in the library');
      $('pref-lib').value='pickup';$('pref-add-lib').click();$('pref-lib').value='pickup';$('pref-add-lib').click();await save();
      { const q=(await snapshot()).settings.quick_prompts;assert(q.length===4&&q[3].label==='Pick up from a handoff'&&q.filter(x=>x.label==='Pick up from a handoff').length===1&&/^lib_pickup_/.test(q[3].id),'a library prompt is added once and persists as an ordinary preset'); }
      { const cur=await snapshot();let refused=false;try{await invoke('app_settings_save',{expectedRevision:cur.revision,settings:{...cur.settings,default_page:'agents'}});}catch(_){refused=true;}
        assert(refused&&(await snapshot()).revision===cur.revision&&![...$('pref-default-page').options].some(o=>['agents','git','review'].includes(o.value))&&!$('pref-demo'),'a removed page cannot be chosen or saved as the startup page, and the demo switch is gone'); }
      await invoke('workspace_open_docs');await until(()=>new Promise(resolve=>{const s=document.createElement('script');s.src='/__workspace-docs-status.js';s.onload=()=>{s.remove();resolve(window.__docsDenied);};document.head.append(s);}), 'Documents denies Settings and export commands');
      report('phase','settings-restart');
    }else if(TEST_PHASE==='corrupt'){
      assert((await snapshot()).recovery==='corrupt_json','damaged saved preferences have visible recovery');$('show-settings').click();
      assert($('settings-save').disabled&&!$('settings-reset').disabled,'damaged settings require explicit reset');
      $('settings-reset').click();await until(()=>$('settings-notice').textContent.includes('App defaults restored'),'explicit recovery completed');
      assert((await snapshot()).recovery===null&&(await snapshot()).settings.theme==='dark','recovery restores valid defaults');
    }else if(TEST_PHASE==='future'){
      const future=await snapshot();assert(future.recovery==='newer_version'&&!future.writable,'future settings remain read-only');$('show-settings').click();
      assert($('settings-save').disabled&&$('settings-reset').disabled,'future settings cannot be overwritten by controls');
      let refused=false;try{await invoke('app_settings_reset',{expectedRevision:future.revision});}catch(_){refused=true;}assert(refused,'native reset also refuses a future format');
    }
    report('phase',`settings-${TEST_PHASE}-complete`);await new Promise(r=>setTimeout(r,1400));report('result','pass');
  }catch(e){report('error',String(e));report('result','fail');}
})();
