// Test-only: read-only Claude config view with a synthetic file. Secrets must never reach the page.
(async()=>{
  const $=id=>document.getElementById(id);
  const report=(k,v)=>{new Image().src=`/__workspace-report?${k}=${encodeURIComponent(v)}`;};
  const sleep=ms=>new Promise(r=>setTimeout(r,ms));
  const invoke=(c,a={})=>AppIPC.invoke(c,a);
  const assert=(ok,label)=>{if(!ok)throw Error(label);report('check',label);};
  async function until(fn,label){for(let i=0;i<200;i++){if(await fn())return;await sleep(100);}throw Error('timeout '+label);}
  try{
    await until(()=>document.body.dataset.ready==='true'&&document.body.dataset.preferencesReady==='true','ready');
    $('show-cc').click();
    await until(()=>$('cc-body').children.length===2,'two projects listed');
    const page=$('cc').innerText+$('cc').innerHTML;
    assert(!/SECRET-TOKEN|sk-synthetic|--flag-arg|synthetic-address-value/.test(page),'no env value, argument, header or account detail reaches the page');
    assert($('cc-mcp').textContent.includes('deploy-tool')&&$('cc-body').textContent.includes('has secrets, hidden'),'MCP names shown, secrets only flagged');
    assert($('cc-projects').textContent==='2'&&$('cc-untrusted').textContent==='1'&&$('cc-missing').textContent==='1','counts');
    assert($('cc-help').title.includes('account data (not shown)')&&$('cc-help').getAttribute('aria-label')===$('cc-help').title,'account data noted in the ? mark, not shown');
    assert(!$('cc-note').textContent.includes('environment variables'),'page head is one short line');
    // Settings and inventory tabs: structure only
    window.AppCcTabs.select('settings');
    await until(()=>$('cs-allow').textContent==='2','settings loaded');
    const sp=$('cc').innerText+$('cc').innerHTML;
    assert(!/SECRET-HOOK-ARG|SECRET-ENV-VALUE|SECRET-HELPER|abcdefghijklmnopqrstuvwxyz012345/.test(sp),'no hook argument, env value, helper command or token reaches the settings tab');
    assert($('cs-hook-rows').textContent.includes('notify-tool')&&$('cs-hook-rows').textContent.includes('permission_prompt'),'hook shows program name and matcher');
    assert($('cs-other').textContent.includes('API_TOKEN')&&$('cs-other').textContent.includes('apiKeyHelper'),'env names and helper flag shown, values not');
    assert($('cs-mode').textContent.includes('acceptEdits'),'default permission mode shown');
    assert(/settings\.local\.json: not read — a symbolic link, not followed/.test($('cs-mode').textContent)&&!/SECRET-LINKED-RULE/.test(sp),'a symlinked settings file is refused with its reason and never read');
    assert(!/SECRET-REDIRECT|audit-hook/.test(sp),'a program word with shell text attached shows no name');
    window.AppCcTabs.select('skills');
    await until(()=>$('ci-rows').children.length===3,'three inventory entries');
    const ip=$('cc').innerText;
    assert(!/SECRET-BODY/.test(ip)&&ip.includes('Summarises synthetic text')&&ip.includes('Deploy the synthetic thing')&&ip.includes('model: synthetic-small'),'inventory shows names and descriptions, never bodies');
    window.AppCcTabs.select('memory');
    await until(()=>$('cm-select').options.length>=2&&$('cm-text').textContent.includes('Be brief'),'memory list and first file');
    $('cm-select').value=[...$('cm-select').options].find(o=>o.textContent.includes('pref.md')).value;$('cm-select').dispatchEvent(new Event('change'));
    await until(()=>$('cm-text').textContent.includes('synthetic data'),'second memory file shown');
    window.AppCcTabs.select('history');
    await until(()=>$('ch-rows').children.length===1,'one past session');
    const hp=$('cc').innerText;
    assert(hp.includes('claude --resume 11111111-2222-3333-4444-555555555555')&&hp.includes('-work-demo'),'history shows resume command and project');
    assert(!/SECRET-CONVERSATION-TEXT/.test(hp),'conversation text never opened');
    // Integration tab: state per integration from fixed fields only, snippets only to the clipboard, brief from installed state
    window.AppCcTabs.select('integration');
    await until(()=>window.AppIntegration.rows.length>=6,'integration rows');
    const st=k=>window.AppIntegration.rows.find(x=>x.key===k);
    const iv=await invoke('claude_settings_view',{integration:true});
    assert(!/SECRET|jsonl|jq|notify-tool|audit-hook|permission_prompt|Read\|Write|synthetic-model|API_TOKEN/.test(JSON.stringify(iv))&&iv.hooks.every(h=>!h.program&&!h.matcher)&&iv.allow.length===0&&iv.env_names.length===0,'the integration view carries fixed names and flags only');
    // signals: the generated (symlink-guarded) hook -> installed. files: the log file named only in a comment and another folder -> partial.
    // tasks: start in the earlier shape matches, the Stop filter lacks t -> partial, only Stop offered.
    assert(st('signals').state==='installed'&&/^Notification hook/.test(st('signals').detail),'signals installed: the generated hook shape and log file');
    assert(st('files').state==='partial'&&/^configured, no events seen yet — does not match the snippet; copy the PostToolUse entry and put it in place of the PostToolUse hook that does not match in ~\/\.claude\/settings\.json$/.test(st('files').detail)&&st('files').snippet,'files hook named only by file name is partial, says to replace it, snippet kept');
    assert(st('tasks').state==='partial'&&/only UserPromptSubmit matches the snippet; copy the Stop entry/.test(st('tasks').detail),'tasks: a Stop filter without t is not installed; only the Stop entry is offered');
    assert(st('codex').state==='missing'&&st('limits').state==='missing'&&st('alerts').state==='missing'&&st('background').state==='missing','nothing else claims to be installed');
    assert(window.AppIntegration.rows.filter(x=>x.state==='missing').every(x=>/ — /.test(x.detail)),'each not-installed row says why — action');
    assert(/merge, never replace/.test($('int-how').textContent)&&$('int-how').textContent.includes('~/.claude/settings.json')&&!/replace (the|your) (whole )?file/i.test($('cc-pane-integration').innerText),'instructions say to merge entries into the settings file, never to replace it');
    const rowsEl=$('int-rows');
    assert(['files','tasks'].every(k=>rowsEl.querySelector(`[data-key=${k}] button`)?.textContent==='Copy snippet')&&!rowsEl.querySelector('[data-key=signals] button'),'copy snippet on partial hook rows only');
    assert(rowsEl.querySelector('[data-key=codex] .int-state').textContent.includes('not installed'),'state is a word, not colour only');
    const ip2=$('cc').innerText+$('cc').innerHTML;
    assert(!/SECRET-FILES-ARG|SECRET-TASKS-ARG|claude-files\.jsonl|claude-tasks\.jsonl|jq -c/.test(ip2),'no hook command text or snippet reaches the page');
    const b=$('int-brief').textContent;
    assert(b===window.AppIntegration.brief&&b.includes('- Waiting signals:')&&!b.includes('- Files:')&&!b.includes('- Tasks:')&&!b.includes('- Alerts:')&&b.includes('## Never'),'brief promises only installed capabilities (partial files and tasks left out), plus the never-touch list');
    assert(/partial, left out: files hook, tasks hooks/.test($('int-brief-meta').textContent),'partial capabilities are named as left out');
    // Copy: each action clicked once; the exact payload reaches the clipboard call and nothing is written to a terminal.
    { const realInvoke=AppIPC.invoke,realExec=document.execCommand;let term=0;const copied=[];
      AppIPC.invoke=(c,a)=>{if(/^live_(write|start|create)$|^workspace_send$/.test(c))term++;return realInvoke(c,a);};
      document.execCommand=c=>{if(c!=='copy')return realExec.call(document,c);const t=document.body.lastElementChild;copied.push(t&&t.tagName==='TEXTAREA'?t.value:null);return true;};
      try{
        const files=(await invoke('files_access_status')).snippet,tasks=JSON.parse((await invoke('tasks_status')).snippet);
        const tasksStop=JSON.stringify({hooks:{Stop:tasks.hooks.Stop}},null,2);
        rowsEl.querySelector('[data-key=files] button').click();await until(()=>/copied the Files hook PostToolUse entry/.test($('int-note').textContent),'files copied');
        rowsEl.querySelector('[data-key=tasks] button').click();await until(()=>/copied the Tasks hooks Stop entry — merge into ~\/\.claude\/settings\.json yourself/.test($('int-note').textContent),'tasks copied');
        $('int-brief-copy').click();await until(()=>/brief copied/.test($('int-note').textContent),'brief copied');
        assert(copied.length===3&&copied[0]===files&&copied[1]===tasksStop&&copied[2]===window.AppIntegration.brief,'each copy action puts exactly its payload on the clipboard, once');
        assert(!copied[1].includes('UserPromptSubmit')&&copied[1].includes('"Stop"'),'a partial pair copies only the missing entry');
        assert(term===0,'no copy action writes to a terminal');
      }finally{AppIPC.invoke=realInvoke;document.execCommand=realExec;}
    }
    // Copy failure: both clipboard paths refuse; the page says so and nothing is written anywhere.
    { const realExec=document.execCommand,had=Object.getOwnPropertyDescriptor(navigator,'clipboard');
      document.execCommand=()=>false;Object.defineProperty(navigator,'clipboard',{configurable:true,value:{writeText:()=>Promise.reject(new Error('denied'))}});
      try{$('int-note').textContent='';$('int-brief-copy').click();await until(()=>/copy failed/.test($('int-note').textContent),'copy failure shown');assert(/copy failed — select the brief and copy it/.test($('int-note').textContent),'a clipboard failure is shown as copy failed, never as copied');}
      finally{document.execCommand=realExec;if(had)Object.defineProperty(navigator,'clipboard',had);else delete navigator.clipboard;}
    }
    const lib=window.AgentRoles.find(r=>r.key==='agentview-brief');
    for(const t of [b,lib.doc,lib.prompt])assert(!/mailbox|kanban|project board|queue|away/i.test(t),'brief does not advertise cut features');
    assert(!/[\r\n]/.test(lib.prompt)&&lib.prompt.length<=4000&&!lib.doc.includes('- Files:'),'library entry: one-line prompt, no-setup brief');
    for(const theme of ['papercolor-dark','papercolor-light']){await window.AppPrefs.patch({theme});await sleep(600);report('capture','integration-'+theme);await sleep(1500);}
    report('result','pass');
  }catch(e){report('result','fail:'+e.message);}
})();
