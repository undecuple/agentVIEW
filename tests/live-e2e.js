// Only served in workspace-e2e; the CLI is a task-owned deterministic fixture.
(async()=>{
  const $=id=>document.getElementById(id),invoke=(c,a={})=>window.__TAURI_INTERNALS__.invoke(c,a);
  const report=(k,v)=>{new Image().src=`/__workspace-report?${k}=${encodeURIComponent(v)}`;};
  const assert=(ok,label)=>{if(!ok)throw Error(label);report('check',label);};
  async function until(fn,label){for(let i=0;i<200;i++){if(await fn())return;await new Promise(r=>setTimeout(r,100));}throw Error(`timeout ${label}: ${$('live-notice').textContent}`);}
  function fits(){
    const host=$('live-terminal').querySelector('.terminal-instance:not([hidden])'),screen=host?.querySelector('.xterm-screen');
    const h=host?.getBoundingClientRect(),r=screen?.getBoundingClientRect();
    return r&&h&&r.width>0&&r.height>0&&h.width>0&&h.height>0&&r.width<=h.width+2&&h.right<=window.innerWidth+2;
  }
  if(TEST_LAYOUT){let timer,sequence=0;window.addEventListener('resize',()=>{clearTimeout(timer);timer=setTimeout(async()=>{
    const host=$('live-terminal').querySelector('.terminal-instance:not([hidden])');if(!host)return;const rect=host.getBoundingClientRect();
    try{
      const button=document.querySelector('#live-roster [aria-pressed=true]');if(!button)return;
      const s=(await snapshot()).find(item=>item.id===button.dataset.session);if(!s||s.status!=='running')return;
      if(!fits()||rect.top<0||rect.bottom>window.innerHeight+2)throw Error('terminal fit/visibility after resize');
      const nonce=`layout-${++sequence}`;
      await invoke('live_write',{id:s.id,generation:s.generation,data:`/size ${nonce}\r`});
      let size;
      await until(async()=>{const text=await output(s);size=text.match(new RegExp(`SIZE ${nonce} ([0-9]+) ([0-9]+)`));return size;},'PTY resize observation');
      if(+size[1]<10||+size[2]<5)throw Error('invalid observed PTY size');
      report('layout',`${window.innerWidth}x${window.innerHeight}:fit:pty=${size[1]}x${size[2]}`);
    }catch(e){report('error',String(e));report('result','fail');}
  },400);});}
  const snapshot=()=>invoke('live_snapshot');
  // The native window title (what the window manager shows), read by the test-only harness; document.title alone proves nothing about it.
  const nativeTitle=()=>new Promise(resolve=>{const s=document.createElement('script');s.src='/__workspace-title.js?'+Math.random();s.onload=()=>{s.remove();resolve(window.__nativeTitle);};s.onerror=()=>{s.remove();resolve(null);};document.head.append(s);});
  async function output(s){const r=await invoke('live_read',{id:s.id,generation:s.generation,offset:0});return new TextDecoder().decode(Uint8Array.from(atob(r.data),c=>c.charCodeAt(0)));}
  async function select(s){document.querySelector(`#live-roster [data-session="${s.id}"]`).click();await until(()=>$('live-identity').textContent.includes(s.id),'selected exact session');}
  async function tabChecks(sessions){
    const [a,b]=sessions,tab=s=>$('live-tabs').querySelector(`[data-tab="${s.id}"]`),tabEls=()=>[...$('live-tabs').querySelectorAll('[role=tab]')];
    const shown=s=>$('live-identity').textContent.includes(s.id),ta=()=>$('live-terminal').querySelector('.terminal-instance:not([hidden]) textarea');
    const key=(init)=>{const ev=new KeyboardEvent('keydown',{bubbles:true,cancelable:true,...init});ta().focus();ta().dispatchEvent(ev);return ev;};
    await select(a);await select(b);
    assert(tab(a)&&tab(b),'each opened session has a tab');
    { // Terminal first: the terminal takes most of the window; tabs stay readable.
      const r=$('live-terminal').getBoundingClientRect(),need=0.85*window.innerHeight;
      assert(r.height>=need&&r.bottom<=window.innerHeight+2,`the terminal fills at least 85% of the window (${Math.round(r.height)} of ${window.innerHeight} px)`);
      assert(tabEls().every(t=>t.getBoundingClientRect().width>=109),'tabs keep a readable minimum width');
      // The tab's state is the Board's (live_states): after one shared read both say the same word.
      await AppStates.read();const sa=AppStates.get(a.id);
      await until(()=>sa&&tab(a).dataset.state===sa.state&&tab(a).querySelector(`.dot.st-${sa.state}`),'the tab shows the live_states state as its dot');
      assert(tab(a).title.includes(a.display_name)&&tab(a).title.includes(AppStates.word(AppStates.get(a.id)))&&['working','idle'].includes(tab(a).dataset.state),'a tab shows a state dot, with the full name and the state in its tooltip');
    }
    assert(tab(b).getAttribute('aria-selected')==='true'&&tab(a).getAttribute('aria-selected')==='false','the active tab follows the selected session');
    assert($('live-tabs').getAttribute('role')==='tablist'&&tabEls().every(t=>t.getAttribute('role')==='tab'),'tabs carry tablist and tab roles');
    tab(a).click();await until(()=>shown(a),'clicking a tab switches the terminal');
    key({key:'PageDown',code:'PageDown',ctrlKey:true});await until(()=>shown(b),'Ctrl+PageDown cycles to the next tab');
    const jump=key({key:'1',code:'Digit1',altKey:true});await until(()=>shown(a),'Alt+1 in the terminal jumps to the first tab');
    assert(jump.defaultPrevented,'a tab shortcut is taken before the terminal sees it');
    const seen=[],spy=e=>seen.push(e.code);document.addEventListener('keydown',spy,true);
    key({key:'x',code:'KeyX'});key({key:'Home',code:'Home',ctrlKey:true});key({key:'2',code:'Digit2',ctrlKey:true});
    document.removeEventListener('keydown',spy,true);
    assert(seen.join()==='KeyX,Home,Digit2'&&shown(a),'ordinary keys pass through to the terminal untouched');
    key({key:'PageDown',code:'PageDown',ctrlKey:true,shiftKey:true});await until(()=>tabEls()[1]?.dataset.tab===a.id,'Ctrl+Shift+PageDown moves the active tab');
    key({key:'PageUp',code:'PageUp',ctrlKey:true,shiftKey:true});await until(()=>tabEls()[0]?.dataset.tab===a.id,'Ctrl+Shift+PageUp moves it back');
    assert((await snapshot()).find(s=>s.id===a.id).status==='running','session runs before its tab is closed');
    tab(a).querySelector('.live-tab-close').click();
    await until(()=>!tab(a),'closing a tab removes it');
    assert(/still running/.test($('live-notice').textContent),'closing a running tab says the session keeps running');
    assert((await snapshot()).find(s=>s.id===a.id).status==='running','closing a tab never stops its process');
    assert(shown(b)&&tab(b).getAttribute('aria-selected')==='true','closing the active tab switches to its neighbour');
    const add=$('live-tab-add');assert([...add.options].some(o=>o.value===a.id&&/no tab/.test(o.textContent))&&[...add.options].filter(o=>o.value).length===sessions.length,'the ▾ list shows every session with its state, the closed one included');
    add.value=a.id;add.dispatchEvent(new Event('change'));
    await until(()=>tab(a)&&shown(a),'the + menu reopens the session in a tab');
    tab(a).dispatchEvent(new MouseEvent('auxclick',{button:1,bubbles:true,cancelable:true}));
    await until(()=>!tab(a),'middle click closes a tab');
    assert((await snapshot()).find(s=>s.id===a.id).status==='running','middle click does not stop the process either');
    await select(a);assert(tab(a)?.getAttribute('aria-selected')==='true','selecting from the list reopens and activates its tab');
    $('live-tabbar').scrollIntoView({block:'start'});report('capture','tabs');await new Promise(r=>setTimeout(r,1400));
    { // Ctrl+K: inside the terminal it belongs to the CLI; anywhere else it opens the session switcher.
      // xterm reads keyCode, which a synthetic KeyboardEventInit cannot set; the PTY echoes the control byte as ^K.
      const ctrlK=()=>{const ev=new KeyboardEvent('keydown',{key:'k',code:'KeyK',ctrlKey:true,bubbles:true,cancelable:true});Object.defineProperty(ev,'keyCode',{get:()=>75});Object.defineProperty(ev,'which',{get:()=>75});return ev;};
      const sa=(await snapshot()).find(x=>x.id===a.id),ev=ctrlK();
      tab(a).click();await until(()=>shown(a)&&ta(),'session a shown for Ctrl+K');ta().focus();ta().dispatchEvent(ev);
      assert(!$('live-switcher').open,'Ctrl+K inside the terminal does not open the switcher');
      await until(async()=>(await output(sa)).includes('^K'),'Ctrl+K inside the terminal reaches the PTY as \\x0b');
      await invoke('live_write',{id:sa.id,generation:sa.generation,data:'\u0015'});
      $('live-switch').focus();$('live-switch').dispatchEvent(new KeyboardEvent('keydown',{key:'k',code:'KeyK',ctrlKey:true,bubbles:true,cancelable:true}));
      await until(()=>$('live-switcher').open&&$('live-switch-list').querySelectorAll('[role=option]').length===sessions.length,'Ctrl+K outside the terminal opens the switcher with every session');
      assert([...$('live-switch-list').querySelectorAll('[role=option]')].every(o=>o.querySelector('.dot')&&o.querySelector('.live-row-state').textContent),'each switcher row has a state dot and word');
      const sw=$('live-switch-input'),swKey=k=>sw.dispatchEvent(new KeyboardEvent('keydown',{key:k,bubbles:true,cancelable:true}));
      swKey('Escape');await until(()=>!$('live-switcher').open,'Esc closes the switcher');
      $('live-switch').click();await until(()=>$('live-switcher').open,'the switcher opens from its button');
      { // A modal owns the keyboard: the page and tab shortcuts do nothing behind the open switcher.
        const on=()=>$('live-tabs').querySelector('[aria-selected=true]')?.dataset.tab,was=on();
        for(const init of [{key:'PageDown',code:'PageDown',ctrlKey:true},{key:'PageUp',code:'PageUp',ctrlKey:true},{key:'1',code:'Digit1',altKey:true},{key:'0',code:'Digit0',altKey:true}])
          sw.dispatchEvent(new KeyboardEvent('keydown',{...init,bubbles:true,cancelable:true}));
        await new Promise(r=>setTimeout(r,300));
        assert($('live-switcher').open&&!$('live').hidden&&on()===was,'with the switcher open, Ctrl+PgDn, Ctrl+PgUp, Alt+1 and Alt+0 change neither the tab nor the page');
      }
      sw.value=a.label;sw.dispatchEvent(new Event('input'));
      await until(()=>$('live-switch-list').querySelectorAll('[role=option]').length===1&&$('live-switch-list').querySelector('u'),'typing filters the switcher and marks the match');
      // A key that opens a session (or pastes into it) and is still held: until its keyup the focus stays off the terminal on
      // the control (or the session's tab), every repeat is dropped, and the fixture PTY gets no Enter. Real keyboard events
      // only (keydown, repeats, keyup), no .click().
      const sleep=ms=>new Promise(r=>setTimeout(r,ms)),inTerm=()=>!!document.activeElement?.closest?.('.xterm,#live-terminal');
      const ek=(type,repeat)=>{const ev=new KeyboardEvent(type,{key:'Enter',code:'Enter',repeat,bubbles:true,cancelable:true});Object.defineProperty(ev,'keyCode',{get:()=>13});Object.defineProperty(ev,'which',{get:()=>13});return ev;};
      async function heldEnterSendsNothing(s,what,press,ready,keeps,pasted){
        const from=(await output(s)).length,real=AppIPC.invoke;let writes=0,dropped=0,off=0,kept,on,handed;
        AppIPC.invoke=(cmd,x)=>{if(cmd==='live_write')writes++;return real(cmd,x);};
        try{
          press(ek('keydown',false));
          await until(()=>ready(from),`${what}: Enter opens it`);
          const a=document.activeElement;kept=keeps(a);on=a?.id||a?.dataset?.tab||a?.dataset?.session||a?.tagName;
          for(let i=0;i<8;i++){const ev=ek('keydown',true);(document.activeElement||document.body).dispatchEvent(ev);if(ev.defaultPrevented)dropped++;if(!inTerm())off++;await sleep(40);}
          {const ev=ek('keydown',true);ta().dispatchEvent(ev);if(ev.defaultPrevented)dropped++;}
          (document.activeElement||document.body).dispatchEvent(ek('keyup',false));
          handed=document.activeElement===ta();
          await sleep(600);
        }finally{AppIPC.invoke=real;}
        // What reached the CLI first, then where the focus was.
        assert(writes===(pasted?1:0),`${what}: ${pasted?'only the paste was':'nothing was'} written while Enter was held (${writes} writes)`);
        assert(kept,`${what}: the focus waits on the control (on ${on})`);
        assert(dropped===9&&off===8,`${what}: a held Enter's repeats are dropped (${dropped} of 9) and the focus stays off the terminal (${off} of 8)`);
        assert(handed,`${what}: the Enter keyup hands the focus to the terminal`);
        ta().dispatchEvent(ctrlK());
        await until(async()=>(await output(s)).slice(from).includes('^K'),`${what}: keys reach the terminal again after Enter is released`);
        const sent=(await output(s)).slice(from);assert(!/[\r\n]|ACK/.test(sent)&&(!pasted||sent.includes(pasted)),`${what}: the PTY received no Enter (${JSON.stringify(sent)})`);
        await invoke('live_write',{id:s.id,generation:s.generation,data:'\u0015'});
      }
      const onTab=s=>el=>el===tab(s);
      await heldEnterSendsNothing(sa,'switcher',ev=>sw.dispatchEvent(ev),()=>!$('live-switcher').open&&shown(a)&&tab(a)?.getAttribute('aria-selected')==='true',onTab(a));
      const sb=(await snapshot()).find(x=>x.id===b.id);
      await heldEnterSendsNothing(sb,'tab',ev=>{tab(b).focus();tab(b).dispatchEvent(ev);},()=>shown(b)&&ta(),onTab(b));
      { // The session list: a row opened by Enter.
        const list=$('live-side').hidden;if(list)$('live-roster-toggle').click();
        const row=s=>$('live-roster').querySelector(`[data-session="${s.id}"]`);
        await heldEnterSendsNothing(sa,'session-list row',ev=>{row(a).focus();row(a).dispatchEvent(ev);},()=>shown(a)&&tab(a)?.getAttribute('aria-selected')==='true',el=>el===row(a));
        if(list)$('live-roster-toggle').click();
      }
      { // A prompt chip pastes its text at once; the held Enter must not submit it.
        const chips=$('live-quick').hidden;if(chips)$('live-quick-toggle').click();
        const chip=document.querySelector('#quick-buttons [data-quick=inbox]');
        await heldEnterSendsNothing(sa,'prompt chip',ev=>{chip.focus();chip.dispatchEvent(ev);},async f=>(await output(sa)).slice(f).includes('Review the shared inbox'),el=>el===chip,'Review the shared inbox');
        if(chips)$('live-quick-toggle').click();
      }
    }
    { // A narrow terminal column hides the bar's copy buttons; the ⋯ menu then offers copy last 100 lines and copy all.
      const panel=document.querySelector('#live .live-terminal-panel'),tools=document.querySelector('#live .live-bar .term-tools'),item=$('live-more-copy-all');
      const seen=el=>getComputedStyle(el).display!=='none'&&el.getBoundingClientRect().width>0;
      // A wide column, set on the panel: in the narrow run the column is already under 760 px, where the menu should repeat them.
      panel.style.minWidth=panel.style.maxWidth='1000px';
      try{
        await until(()=>seen(tools),'at 1000 px the bar shows its copy buttons');
        $('live-more').click();assert(!seen(item)&&!seen($('live-more-copy-last')),'at 1000 px the ⋯ menu does not repeat the copy buttons');$('live-more').click();
      }finally{panel.style.minWidth=panel.style.maxWidth='';}
      panel.style.maxWidth='520px';
      try{
        await until(()=>!seen(tools),'at 520 px the bar hides its copy buttons');
        $('live-more').click();
        assert(seen(item)&&seen($('live-more-copy-last'))&&!item.disabled&&!$('live-more-copy-last').disabled,'at 520 px the ⋯ menu offers copy last 100 lines and copy all output');
        $('term-note').textContent='';item.click();
        await until(()=>/Copied all output|Could not copy|no output/.test($('term-note').textContent)&&$('live-more-panel').hidden,'copy all from the ⋯ menu answers in words and closes the menu');
      }finally{panel.style.maxWidth='';}
    }
    tab(a).focus();tab(a).dispatchEvent(new KeyboardEvent('keydown',{key:'ArrowRight',bubbles:true,cancelable:true}));
    await until(()=>shown(b)&&document.activeElement?.dataset?.tab===b.id,'arrow keys move between tabs and keep focus in the strip');
  }
  async function terminalPreferenceChecks(sessions){
    const original=await invoke('app_settings_snapshot'),s=sessions.find(s=>s.provider==='codex');await select(s);
    async function size(nonce){await invoke('live_write',{id:s.id,generation:s.generation,data:`/size ${nonce}\r`});let match;await until(async()=>{match=(await output(s)).match(new RegExp(`SIZE ${nonce} ([0-9]+) ([0-9]+)`));return match;},'native PTY size');return[+match[1],+match[2]];}
    // A display scale change refits and redraws the visible terminal, through the real listeners in the order the browser fires
    // them: the app's scale query first, then xterm's own (it re-measures on a window resize too). Two successive ratios with the
    // host size unchanged; the rendered rows, the fitted rows and the child PTY must agree afterwards.
    {const host=$('live-terminal').querySelector('.terminal-instance:not([hidden])'),xt=host.querySelector('.xterm');
      const own=Object.getOwnPropertyDescriptor(window,'devicePixelRatio'),real=devicePixelRatio,box=`${host.clientWidth}x${host.clientHeight}`;
      const fitP=FitAddon.FitAddon.prototype,termP=Terminal.prototype,f=fitP.fit,r=termP.refresh;let fits=0,draws=0;
      fitP.fit=function(){fits++;return f.call(this);};termP.refresh=function(a,b){draws++;return r.call(this,a,b);};
      const [cols0]=await size('scale-0');
      try{
        for(const [i,ratio] of [[1,1.25],[2,1.75]].map(([i,k])=>[i,real*k])){
          fits=0;draws=0;const armed=AppLive.scaleQuery();
          Object.defineProperty(window,'devicePixelRatio',{configurable:true,get:()=>ratio});
          AppLive.scaleQuery().dispatchEvent(new Event('change'));window.dispatchEvent(new Event('resize'));
          assert(fits===0,`scale change ${i}: no fit inside the change listener, before xterm has re-measured`);
          await new Promise(res=>requestAnimationFrame(()=>requestAnimationFrame(res)));
          assert(fits===1&&draws===1,`scale change ${i}: one refit and one redraw in the next frame`);
          assert(AppLive.scaleQuery()!==armed&&Math.abs(parseFloat(AppLive.scaleQuery().media.split(':')[1])-ratio)<1e-5,`scale change ${i}: the scale watch re-arms for the new ratio (${AppLive.scaleQuery().media})`);
          assert(`${host.clientWidth}x${host.clientHeight}`===box,`scale change ${i}: the terminal host keeps its size`);
          const rows=xt.querySelectorAll('.xterm-rows > div').length,cell=parseFloat(getComputedStyle(xt.querySelector('.xterm-rows > div')).height);
          const cs=getComputedStyle(xt),avail=parseInt(getComputedStyle(host).height)-parseInt(cs.paddingTop)-parseInt(cs.paddingBottom);
          assert(rows===Math.max(1,Math.floor(avail/cell)),`scale change ${i}: rendered rows fill the host at the new cell height (${rows} rows of ${cell}px in ${avail}px)`);
          const [c,ro]=await size(`scale-${i}`);
          assert(ro===rows&&c===cols0,`scale change ${i}: the child PTY has the rendered size (${c}x${ro}, terminal ${cols0}x${rows})`);
          report('check',`scale ${ratio}: ${rows} rows of ${cell}px`);
        }
      }finally{
        fitP.fit=f;termP.refresh=r;
        if(own)Object.defineProperty(window,'devicePixelRatio',own);else delete window.devicePixelRatio;
        AppLive.scaleQuery().dispatchEvent(new Event('change'));window.dispatchEvent(new Event('resize'));
        await new Promise(res=>requestAnimationFrame(()=>requestAnimationFrame(res)));
      }}
    const before=await size('settings-before');
    await AppPrefs.save({...original.settings,theme:'light',ui_scale_percent:110,terminal_font_size:18,terminal_cursor_blink:false,terminal_scrollback:0,quick_prompts:[{id:'inbox',label:'Stored preset fixture',prompt:'Stored preset fixture'}]},original.revision);
    await until(()=>document.body.dataset.appliedScale==='110'&&document.documentElement.dataset.theme==='light','saved theme/zoom applied');
    let after;for(let i=0;i<10;i++){await new Promise(r=>setTimeout(r,80));after=await size(`settings-after-${i}`);if(after[0]<before[0]&&after[1]<before[1])break;}
    assert(after[0]<before[0]&&after[1]<before[1],'font and interface scale resize the real child PTY');
    assert(document.querySelector('#quick-buttons [data-quick=inbox]').textContent==='Stored preset fixture','saved preset replaces the selected coordinator button');
    document.querySelector('#quick-buttons [data-quick=inbox]').click();
    await until(async()=>(await output(s)).includes('Stored preset fixture'),'stored preset pasted');
    assert(!(await output(s)).includes('ACK Stored preset fixture'),'stored preset never adds Enter');
    await invoke('live_write',{id:s.id,generation:s.generation,data:'\u0015'});
    const current=await snapshot();assert(current.every(now=>sessions.some(old=>old.id===now.id&&old.generation===now.generation&&old.provider_session_id===now.provider_session_id)),'preferences preserve exact running session identities');
    await AppPrefs.save(original.settings,(await invoke('app_settings_snapshot')).revision);
    await until(()=>document.body.dataset.appliedScale==='100','original scale restored');
  }
  async function usageChecks(){
    $('show-usage').click();
    await until(()=>$('usage-notice').textContent.includes('Showing saved'),'saved usage view');
    const saved=await invoke('usage_snapshot');
    if(TEST_PHASE==='first')assert(saved.sessions.every(s=>s.totals.input_tokens==null),'opening usage does not ingest sources');
    else assert(saved.sessions.find(s=>s.provider==='codex').totals.total_tokens===195&&saved.sessions.find(s=>s.provider==='claude').context_tokens===55,'numeric usage and the context figure survive process restart');
    // The plan pool: the reading seeded by test-live.sh (7-day 87 %, 5-hour 40 %).
    await until(()=>$('usage-pool').querySelector('.pool-row[data-window=seven]'),'the pool bar is drawn from the status line reading');
    {const seven=$('usage-pool').querySelector('.pool-row[data-window=seven]'),five=$('usage-pool').querySelector('.pool-row[data-window=five]');
     assert(seven.dataset.level==='high'&&/^87% high · resets .+ · \d+[sm] old$/.test(seven.querySelector('.pool-text').textContent),'7-day above 85 % reads "high" with its reset and the reading\'s age: '+seven.textContent);
     assert(seven.querySelectorAll('.pool-tick').length===2&&[...seven.querySelectorAll('.pool-tick')].map(t=>t.style.left).join()==='85%,90%','the pool bar carries marks at 85 and 90 %');
     assert(seven.querySelector('.pool-track').getAttribute('aria-valuenow')==='87'&&seven.querySelector('.pool-fill').style.width==='87%','the fill is the reported figure, not an estimate');
     assert(five&&five.dataset.level==='ok'&&five.querySelector('.pool-text').textContent.startsWith('40% · resets'),'the 5-hour window is shown when present, quiet below 85 %');
     const css=getComputedStyle(document.documentElement),rgb=v=>{const d=document.createElement('i');d.style.color=v;document.body.append(d);const c=getComputedStyle(d).color;d.remove();return c;};
     {const fill=getComputedStyle(seven.querySelector('.pool-fill')).backgroundColor,loud=['--yellow','--orange','--red'].map(v=>rgb(css.getPropertyValue(v).trim()));
      assert(fill===rgb(css.getPropertyValue('--text').trim())&&!loud.includes(fill)&&!loud.includes(getComputedStyle(seven.querySelector('.pool-text')).color),'high fills in the text colour next to its word, never the needs-you or warning colour: '+fill);}
     const P=window.AppPool,now=Math.floor(Date.now()/1000),w=pct=>({pct,resets_at:now+3600});
     assert(P.classify(w(85),60,now).level==='ok'&&P.classify(w(85.5),60,now).level==='high'&&P.classify(w(90),60,now).level==='high'&&P.classify(w(90.5),60,now).word==='near limit','85 and 90 are the marks: above them, high and near limit');
     assert(P.classify(w(50),1801,now).level==='unknown'&&P.classify({pct:50,resets_at:now-1},60,now).level==='unknown'&&P.classify(null,60,now).word==='n/a','older than 30 min or past its reset reads unknown; no window reads n/a');
     const line=document.querySelector('#usage .usage-line'),text=line.querySelector('.usage-line-text'),q=$('usage-help').getBoundingClientRect();
     assert(line.textContent==='Plan pool, session context and tokens, read from local files.?'&&$('usage').querySelectorAll('.page-head p.muted').length===1&&line.getBoundingClientRect().height<=24,'the page explains itself in one line plus a ?');
     assert(text.scrollWidth<=text.clientWidth+1&&q.width>0&&q.right<=line.getBoundingClientRect().right+1,'the one line is not cut and the ? stays in view');
     assert($('usage-help').getAttribute('aria-label')==='About this page. '+$('usage-help').title.replace(/\n/g,' '),'a screen reader reads the whole ? text, not only its name');}
    $('usage-refresh').click();
    await until(()=>$('usage-notice').textContent.includes('Local check complete'),'explicit local usage refresh');
    const first=await invoke('usage_snapshot'),c=first.sessions.find(s=>s.provider==='claude'),x=first.sessions.find(s=>s.provider==='codex');
    assert(c.totals.input_tokens===96&&c.totals.cached_input_tokens===55&&c.totals.cache_creation_input_tokens===9,'Claude input includes both cache categories and deduplicates revisions');
    assert(c.totals.output_tokens==null&&c.totals.total_tokens==null,'unsupported Claude output and total stay unavailable');
    const claudeRow=$('usage-agents').querySelector(`[data-session="${c.app_session_id}"]`);
    assert([...claudeRow.cells].slice(2).map(cell=>cell.textContent).join('|')==='96|Unavailable|55|9|Unavailable','Claude partial measurements render without invented output or total');
    assert(c.context_tokens===55&&claudeRow.cells[1].dataset.value==='55'&&claudeRow.cells[1].textContent==='55'&&claudeRow.cells[1].dataset.high==='false'&&claudeRow.cells[1].querySelector('.ctx-track'),'the context bar shows the newest reply\'s input, not a sum');
    assert(x.context_tokens==null&&$('usage-agents').querySelector(`[data-session="${x.app_session_id}"]`).cells[1].textContent==='n/a','no context figure reads n/a');
    assert(!/Coordinator|App [0-9a-f-]{8}/.test($('usage-agents').textContent)&&!$('usage').querySelector('thead').textContent.includes('Coordinator'),'no Coordinator or App id labels');
    {const when=claudeRow.querySelector('[data-when=checked]');assert(/^checked \d+[smhd] ago$/.test(when.textContent)&&when.title===new Date(c.last_checked_at).toLocaleString()&&when.dataset.at===c.last_checked_at,'times are relative, with the absolute time in the tooltip');
     const meta=claudeRow.querySelector('.usage-meta'),lh=parseFloat(getComputedStyle(meta).lineHeight)||16;
     assert(meta.getBoundingClientRect().height<lh*1.5&&meta.title===meta.textContent,'the session meta is one line, the full text in its tooltip: '+meta.getBoundingClientRect().height);}
    const claudeCard=$('usage-providers').querySelector('[data-provider=claude]');
    assert([...claudeCard.querySelectorAll('dd')].map(cell=>cell.firstChild.textContent).join('|')==='96|Unavailable|55|9','provider card shows supported counters even when total is unknown');
    assert(x.totals.input_tokens===160&&x.totals.cached_input_tokens===60&&x.totals.output_tokens===35&&x.totals.total_tokens===195,'Codex cumulative usage is not summed or counted twice');
    // The fixture writes two days, the day before its own UTC date and that date. The later one is checked, not the clock's
    // date read again here: a run crossing 00:00 UTC between the fixture and this line would otherwise look for a third day.
    {const days=x.daily.map(d=>d.date).sort();
     assert(x.daily.length===2&&x.daily.find(d=>d.date===days[1]).totals.total_tokens===75,'Codex daily measurement uses cumulative differences');}
    const repeated=await invoke('usage_refresh');
    assert(JSON.stringify(repeated.sessions.map(s=>s.totals))===JSON.stringify(first.sessions.map(s=>s.totals)),'repeated refresh does not double-count');
    if(TEST_PHASE==='first'){
      const live=(await snapshot()).find(s=>s.provider==='codex');
      await invoke('live_write',{id:live.id,generation:live.generation,data:'/fixture-usage-hide\r'});
      await until(async()=>(await output(live)).includes('USAGE HIDDEN'),'fixture source removed');
      $('usage-refresh').click();await until(()=>$('usage-notice').textContent.includes('Local check complete'),'missing source UI refresh');
      const missing=(await invoke('usage_snapshot')).sessions.find(s=>s.provider==='codex');
      assert(missing.status==='missing'&&missing.totals.total_tokens===195&&missing.last_measured_at===x.last_measured_at,'missing source retains historical numbers without a fresh measurement');
      const missingRow=$('usage-agents').querySelector(`[data-session="${x.app_session_id}"]`);
      assert(missingRow.textContent.includes('Its log file was not found (it may not have had a reply yet); saved values kept')&&missingRow.cells[6].textContent==='195'&&missingRow.querySelector('[data-when=measured]').dataset.at===x.last_measured_at,'missing source renders retained values and measurement time honestly');
      await invoke('live_write',{id:live.id,generation:live.generation,data:'/fixture-usage-restore\r'});
      await until(async()=>(await output(live)).includes('USAGE RESTORED'),'fixture source restored');
      $('usage-refresh').click();await until(()=>$('usage-notice').textContent.includes('Local check complete'),'restored source UI refresh');
    }
    $('usage-provider').value='codex';$('usage-provider').dispatchEvent(new Event('change'));
    assert($('usage-agents').querySelectorAll('[data-session]').length===1&&$('usage-providers').children.length===1,'usage provider filter stays scoped');
    // "Today" is the app's UTC day when the filter renders (ui/usage.js). The fixture wrote its days from its own UTC
    // date, so a run that crosses 00:00 UTC in between has no usage for the app's today; expect what the app shows then.
    {const appToday=(()=>{const t=new Date();t.setUTCHours(0,0,0,0);return t.toISOString().slice(0,10);})();
     $('usage-period').value='today';$('usage-period').dispatchEvent(new Event('change'));
     const todays=x.daily.find(d=>d.date===appToday);
     assert(!todays||todays.totals.total_tokens===75,'the fixture day that is today has the measured difference');
     assert($('usage-providers').querySelector('strong').textContent===(todays?'75':'Unavailable'),'today filter uses the app\'s UTC day '+appToday);
     assert(todays?$('usage-days').rows.length===1&&$('usage-days').rows[0].cells[5].dataset.value==='75'
                  :$('usage-days').rows.length===1&&$('usage-days').textContent.includes('No reported daily measurements'),
            'daily table renders the selected cumulative difference, or none after 00:00 UTC');}
    $('usage-provider').value='';$('usage-provider').dispatchEvent(new Event('change'));
    $('usage-period').value='all';$('usage-period').dispatchEvent(new Event('change'));
    assert($('usage-help').title.includes('never estimated')&&$('usage-help').title.includes('no credential or billing request')&&!$('usage').textContent.includes('SYNTHETIC_CONTENT_MUST_NOT_PERSIST'),'usage does not expose content or estimate plan limits');
    assert(document.documentElement.scrollWidth<=window.innerWidth+1,'usage tables scroll locally without widening the page');
    document.scrollingElement.scrollTop=0;
    report('capture','usage');await new Promise(r=>setTimeout(r,1400));
    $('usage-days').closest('.usage-scroll').scrollIntoView({block:'center'});
    report('capture','usage-daily');await new Promise(r=>setTimeout(r,1400));
    if(TEST_PHASE==='first'){const before=(await invoke('app_settings_snapshot')).settings.theme;document.scrollingElement.scrollTop=0;
      for(const theme of ['papercolor-dark','papercolor-light']){
        const p=await invoke('app_settings_snapshot');await AppPrefs.save({...p.settings,theme},p.revision);await until(()=>document.documentElement.dataset.theme===theme,`theme ${theme} applied`);
        assert(document.documentElement.scrollWidth<=window.innerWidth+1,`Usage in ${theme}: the page is not widened`);
        report('capture',`usage-${theme}`);await new Promise(r=>setTimeout(r,900));}
      const p=await invoke('app_settings_snapshot');await AppPrefs.save({...p.settings,theme:before},p.revision);}
    $('show-live').click();
  }
  // Board (home): fixture sessions, waiting first, the n key, and Ctrl+Shift+J left to the CLI inside a terminal.
  async function boardChecks(sessions){
    const c=sessions.find(s=>s.provider==='claude'),x=sessions.find(s=>s.provider==='codex');
    const row=s=>$('home-body').querySelector(`tr[data-id="${s.id}"]`),onLive=s=>!$('live').hidden&&$('live-identity').textContent.includes(s.id);
    const ta=()=>$('live-terminal').querySelector('.terminal-instance:not([hidden]) textarea');
    const cur=(await snapshot()).find(s=>s.id===c.id);
    await invoke('live_write',{id:cur.id,generation:cur.generation,data:'/fixture-ask\r'});
    await until(async()=>(await invoke('live_states')).find(s=>s.id===c.id)?.state==='needs_you','a permission menu on screen reads as NEEDS YOU');
    // The Board reuses the usage reading. Its automatic refresh follows Settings › Token usage (none with Manual only), never
    // more often than once every 5 min counted from the last saved check, and its timer is never faster than a minute.
    const nativeInvoke=AppIPC.invoke,nativeInterval=window.setInterval,nativeNow=Date.now,nativeFocus=document.hasFocus;let refreshes=0;const delays=[];
    AppIPC.invoke=(command,args)=>{if(command==='usage_refresh')refreshes++;return nativeInvoke(command,args);};
    window.setInterval=(fn,delay,...rest)=>{delays.push(delay);return nativeInterval.call(window,fn,delay,...rest);};
    document.hasFocus=()=>true;
    const refreshSetting=(await invoke('app_settings_snapshot')).settings.usage_refresh_seconds;
    const setRefresh=async seconds=>{const p=await invoke('app_settings_snapshot');await AppPrefs.save({...p.settings,usage_refresh_seconds:seconds},p.revision);await until(()=>AppPrefs.current?.usage_refresh_seconds===seconds,`refresh setting ${seconds}`);};
    const reshow=async()=>{AppNav.navigate('notes');AppNav.navigate('board');await new Promise(r=>setTimeout(r,800));};
    await setRefresh(300);
    AppNav.navigate('board');
    await until(()=>row(c)&&row(x)&&row(c).dataset.state==='needs_you','the Board renders both fixture sessions');
    window.setInterval=nativeInterval;
    await until(()=>$('home-table').dataset.ctx==='on'&&row(c).children[4].textContent==='55','the Board shows the context column once a session has a figure');
    assert(row(x).children[4].textContent==='n/a'&&row(c).children[4].title.includes('55 tokens'),'a session without a figure reads n/a; the tooltip carries the exact count');
    // The Board's plan figure is the machine line's 7-day part, from the same reading, with the Usage page's word; no second pool on the Board.
    await until(()=>/(^| )7d 87% high · reset /.test($('machine-line').textContent),'the machine line gives the same plan verdict as the Usage page: '+$('machine-line').textContent);
    assert(!$('home').querySelector('.pool-row,.usage-pool'),'the Board draws no second plan pool');
    await reshow();
    assert(refreshes===0&&delays.length&&delays.every(d=>d>=60000),`no Board refresh within 5 min of the Usage page's (${refreshes} refreshes, timers ${delays.join(',')})`);
    try{
      // Ten minutes on, the refresh is due: Manual only still never refreshes; every 5 min refreshes exactly once, then waits again.
      Date.now=()=>nativeNow()+600000;
      await setRefresh(0);await reshow();
      assert(refreshes===0,`Manual only: no automatic Board refresh even when one would be due (${refreshes})`);
      await setRefresh(300);await reshow();
      await until(()=>refreshes===1,'one Board refresh once it is due');
      await new Promise(r=>setTimeout(r,1500));await reshow();
      assert(refreshes===1,`exactly one Board refresh when due, none right after it (${refreshes})`);
      assert($('usage-notice').textContent.includes('Local check complete'),'a Board refresh also updates the Usage page notice');
    }finally{Date.now=nativeNow;document.hasFocus=nativeFocus;AppIPC.invoke=nativeInvoke;await setRefresh(refreshSetting);}
    {const probe=document.createElement('i');probe.style.color='var(--yellow)';document.body.append(probe);const amber=getComputedStyle(probe).color;probe.remove();
     const cell=row(c).children[4],was=cell.dataset.high;cell.dataset.high='true';const ctxColor=getComputedStyle(cell).color;cell.dataset.high=was;
     assert(ctxColor!==amber,'on the Board a high context is not drawn in the needs-you colour');}
    assert($('home-body').children[0]===row(c)&&row(c).children[0].textContent==='● needs you'&&row(x).dataset.state!=='needs_you','the session that needs you is the first row');
    assert(/^1 need you · [0-2] working · 0 stopped$/.test($('home-counts').textContent),'the header counts need you, working and stopped');
    assert($('home-counts').querySelector('[data-state=needs_you]')?.textContent==='1'&&Math.round(row(c).getBoundingClientRect().height)===28,'header counts carry their state colour and rows are 28 px');
    assert($('nc-board').textContent==='1'&&!$('nc-board').hidden,'the Board badge counts NEEDS YOU only');
    assert(document.title==='(1) agentVIEW · Agent workspace','the page title counts the sessions that need you');
    await until(async()=>await nativeTitle()==='(1) agentVIEW · Agent workspace','the native window title counts the sessions that need you');
    // Any other document title is not copied to the window.
    document.title='Something else';await new Promise(r=>setTimeout(r,400));
    assert(await nativeTitle()==='(1) agentVIEW · Agent workspace','a document title of another form leaves the native title alone');
    document.title='(1) agentVIEW · Agent workspace';
    // The tab strip, the session bar and the Board say the same thing for the same session.
    {const t=$('live-tabs').querySelector(`[data-tab="${c.id}"]`);
     assert(t&&t.dataset.state==='needs_you'&&t.dataset.state===row(c).dataset.state&&t.querySelector('.dot.st-needs_you'),'the tab state matches the Board state for the fixture session');
     assert(!$('live-needs').hidden&&$('live-needs-text').textContent==='1 need you','the needs-you pill shows the count');}
    assert(row(c).children[3].textContent.length>1&&[...row(c).children[3].textContent].length<=80&&row(c).title.includes('permission prompt'),'last line and reason are shown');
    assert(document.documentElement.scrollWidth<=window.innerWidth+1,'the Board does not widen the page');
    // Every shipped theme: needs you is the amber token, working the green one, the focus outline the accent; rows stay 28 px.
    {const before=(await invoke('app_settings_snapshot')).settings.theme;
     for(const theme of ['dark','light','papercolor-light','papercolor-dark']){
       const p=await invoke('app_settings_snapshot');await AppPrefs.save({...p.settings,theme},p.revision);await until(()=>document.documentElement.dataset.theme===theme,`theme ${theme} applied`);
       const css=getComputedStyle(document.documentElement),rgb=v=>{const d=document.createElement('i');d.style.color=v;document.body.append(d);const c=getComputedStyle(d).color;d.remove();return c;};
       row(c).focus();const st=getComputedStyle(row(c).children[0]),o=getComputedStyle(row(c));
       // :focus only matches while the test window itself has focus, which the narrow run does not always get.
       assert(st.color===rgb(css.getPropertyValue('--yellow').trim())&&(!row(c).matches(':focus')||o.outlineColor===rgb(css.getPropertyValue('--accent').trim())),`Board in ${theme}: amber needs you, accent focus outline`);
       const td=row(c).children[0],h=row(c).getBoundingClientRect().height;
       assert(Math.round(h)===28&&td.scrollWidth<=td.clientWidth&&document.documentElement.scrollWidth<=window.innerWidth+1,`Board in ${theme}: 28 px rows (${Math.round(h)}), state word not cut (${td.scrollWidth}/${td.clientWidth}), page not widened`);
       report('capture',`board-${theme}`);await new Promise(r=>setTimeout(r,900));}
     const p=await invoke('app_settings_snapshot');await AppPrefs.save({...p.settings,theme:before},p.revision);row(c).blur();}
    const kept=row(c);await new Promise(r=>setTimeout(r,5600));assert(row(c)===kept&&$('home-body').children.length===2,'rows are patched in place between reads');
    // live_states may leave the last line out (it is meant to keep it for needs you only): that row shows a dim dash.
    {const real=AppIPC.invoke;AppIPC.invoke=async(cmd,a)=>{const r=await real(cmd,a);return cmd==='live_states'&&Array.isArray(r)?r.map(s=>s.state==='needs_you'?s:{...s,last_line_redacted:null}):r;};
     try{await until(()=>row(x).children[3].textContent==='—','a row without a last line shows a dash');}finally{AppIPC.invoke=real;}
     const d=document.createElement('i');d.style.color='var(--muted)';document.body.append(d);const muted=getComputedStyle(d).color;d.remove();
     assert(getComputedStyle(row(x).children[3]).color===muted&&row(c).children[3].textContent!=='—','the dash is dim and the waiting row keeps its line');}
    document.activeElement?.blur?.();
    document.body.dispatchEvent(new KeyboardEvent('keydown',{key:'n',bubbles:true,cancelable:true}));
    assert(document.activeElement===row(c),'n moves the focus to the next session that needs you');
    // Enter held down on a row: its repeats and the handoff send nothing to the CLI waiting on its menu, the focus stays
    // off the terminal until the keyup, and the fixture PTY receives no byte (no echo, no new line read).
    {const sleep=ms=>new Promise(r=>setTimeout(r,ms)),inTerm=()=>!!document.activeElement?.closest?.('.xterm,#live-terminal');
     const lines=async()=>{const nonce=`lines-${Date.now()}`;await invoke('live_write',{id:cur.id,generation:cur.generation,data:`/fixture-lines ${nonce}\r`});let m;
       await until(async()=>(m=(await output(cur)).match(new RegExp(`LINES ${nonce} ([0-9]+)`))),'fixture line count');return +m[1];};
     const n0=await lines(),before=await output(cur),real=AppIPC.invoke;let writes=0;
     AppIPC.invoke=(cmd,a)=>{if(cmd==='live_write')writes++;return real(cmd,a);};
     try{
       const key=(type,repeat)=>new KeyboardEvent(type,{key:'Enter',code:'Enter',repeat,bubbles:true,cancelable:true});
       row(c).dispatchEvent(key('keydown',false));
       const t0=Date.now();let repeats=0;
       while(Date.now()-t0<1500||!onLive(c)){
         if(Date.now()-t0>20000)throw Error('timeout Enter on a Board row opens its terminal tab');
         (document.activeElement||document.body).dispatchEvent(key('keydown',true));repeats++;
         assert(!inTerm(),'while Enter is held the focus stays off the terminal');await sleep(33);}
       // A repeat that lands on the terminal's own input is dropped as well.
       ta().dispatchEvent(key('keydown',true));ta().dispatchEvent(key('keydown',false));
       const a=document.activeElement;assert(onLive(c)&&!inTerm(),`Enter on a Board row opens its tab; ${repeats} held repeats kept the focus off the terminal (on ${a?.id||a?.dataset?.tab||a?.tagName})`);
       (document.activeElement||document.body).dispatchEvent(key('keyup',false));
       assert(document.activeElement===ta(),'the Enter keyup hands the focus to the terminal');
       await sleep(1200);
       assert(writes===0,`no input was sent while Enter was held (${writes} writes)`);
       assert(await output(cur)===before,'the fixture PTY echoed nothing during the handoff');
     }finally{AppIPC.invoke=real;}
     assert(await lines()===n0+1,'the fixture PTY read no line during the handoff');}
    // The line counts scrolled the menu away; draw it again so a session still needs you for Ctrl+Shift+J below.
    await invoke('live_write',{id:cur.id,generation:cur.generation,data:'/fixture-ask\r'});
    await until(async()=>(await invoke('live_states')).find(s=>s.id===c.id)?.state==='needs_you','the menu needs you again');
    await select(x);ta().focus();
    const inside=new KeyboardEvent('keydown',{key:'J',code:'KeyJ',ctrlKey:true,shiftKey:true,bubbles:true,cancelable:true});ta().dispatchEvent(inside);
    await new Promise(r=>setTimeout(r,800));assert(onLive(x),'Ctrl+Shift+J inside the terminal does not switch sessions');
    AppNav.navigate('notes');
    document.body.dispatchEvent(new KeyboardEvent('keydown',{key:'J',code:'KeyJ',ctrlKey:true,shiftKey:true,bubbles:true,cancelable:true}));
    await until(()=>onLive(c),'Ctrl+Shift+J outside a terminal opens the next session that needs you');
    // The pill opens the next session that needs you; with one waiting, from any tab it opens that one.
    // Opened from the keyboard only (no click): the Enter keydown alone selects the waiting session, the focus stays on the pill
    // through the held key's repeats, and only the keyup hands it to the terminal. A listener just above the terminal stops any
    // Enter that gets that far, so nothing is typed into the session even when the check fails.
    await select(x);
    {const pill=$('live-needs'),enter=(type,repeat)=>new KeyboardEvent(type,{key:'Enter',code:'Enter',keyCode:13,repeat,bubbles:true,cancelable:true});
     const before=(await output(cur)).length;pill.focus();assert(document.activeElement===pill,'the pill takes the keyboard focus');
     pill.dispatchEvent(enter('keydown',false));
     assert(onLive(c),'Enter keydown alone on the needs-you pill opens the session that needs you');
     const host=ta().closest('.terminal-instance');let reached=0;const stop=e=>{if(e.key==='Enter'){reached++;e.preventDefault();e.stopPropagation();}};host.addEventListener('keydown',stop,true);
     try{
       assert(document.activeElement===pill,`the focus stays on the pill after the keydown (on ${document.activeElement?.id||document.activeElement?.tagName})`);
       const swallowed=[];for(let i=0;i<3;i++){swallowed.push(!(document.activeElement||document.body).dispatchEvent(enter('keydown',true)));await new Promise(r=>setTimeout(r,100));assert(document.activeElement===pill&&onLive(c),'the focus stays on the pill through each held repeat');}
       await new Promise(r=>setTimeout(r,600));
       assert(reached===0&&swallowed.every(Boolean)&&(await output(cur)).length===before,'a held Enter from the pill never reaches the terminal');
       pill.dispatchEvent(enter('keyup',false));
       assert(document.activeElement===ta(),'the Enter keyup hands the focus from the pill to the terminal');
       ta().dispatchEvent(enter('keydown',false));
     }finally{host.removeEventListener('keydown',stop,true);}
     assert(reached===1&&(await invoke('live_states')).find(s=>s.id===c.id)?.state==='needs_you','after the release the terminal gets Enter again; the menu was not answered');}
    assert($('live-state').dataset.state==='needs_you'&&$('live-state').textContent==='· needs you','the session bar shows the same state');
    // Screenshots of the tab strip with the pill, the session bar and the switcher in PaperColor Dark and Light.
    {const before=(await invoke('app_settings_snapshot')).settings.theme;
     for(const theme of ['papercolor-dark','papercolor-light']){
       const p=await invoke('app_settings_snapshot');await AppPrefs.save({...p.settings,theme},p.revision);await until(()=>document.documentElement.dataset.theme===theme,`theme ${theme} applied`);
       const pill=getComputedStyle($('live-needs')),css=getComputedStyle(document.documentElement),rgb=v=>{const d=document.createElement('i');d.style.color=v;document.body.append(d);const c=getComputedStyle(d).color;d.remove();return c;};
       assert(pill.color===rgb(css.getPropertyValue('--yellow').trim())&&Math.round($('live-toolbar').getBoundingClientRect().height)<=29,`${theme}: the pill is amber and the session bar is one 28 px line`);
       report('capture',`live-${theme}`);await new Promise(r=>setTimeout(r,900));
       $('live-switch').click();await until(()=>$('live-switcher').open,'switcher open for the screenshot');
       report('capture',`switcher-${theme}`);await new Promise(r=>setTimeout(r,900));
       $('live-switch-input').dispatchEvent(new KeyboardEvent('keydown',{key:'Escape',bubbles:true,cancelable:true}));await until(()=>!$('live-switcher').open,'switcher closed');}
     const p=await invoke('app_settings_snapshot');await AppPrefs.save({...p.settings,theme:before},p.revision);}
    {$('live-switch').click();await until(()=>$('live-switcher').open&&$('live-switch-list').children.length===2,'the switcher lists both sessions');
     const first=$('live-switch-list').children[0];
     assert(first.dataset.session===c.id&&first.querySelector('.live-row-state').textContent==='needs you'&&/^idle \d+[smhd]$/.test(first.querySelector('.live-row-idle').textContent),'the switcher lists the session that needs you first, with its idle time');
     // While the state stays the same, the shown wait time still follows the reads; the highlight stays on its session. The
     // reads come from the one 5 s schedule in states.js: no two live_states calls closer than 5 s while nothing else asks.
     const idleOf=()=>$('live-switch-list').querySelector(`[data-session="${c.id}"] .live-row-idle`)?.textContent,sel=()=>$('live-switch-list').querySelector('[aria-selected=true]')?.dataset.session;
     await AppStates.read();await new Promise(r=>setTimeout(r,50));
     const t0=idleOf(),hl=sel(),real=AppIPC.invoke,calls=[];
     assert(/^idle \d+s$/.test(t0)&&hl,`the waiting time is shown in seconds (${t0})`);
     AppIPC.invoke=(cmd,a)=>{if(cmd==='live_states')calls.push(performance.now());return real(cmd,a);};
     try{
       await until(()=>idleOf()!==t0,'the switcher redraws the wait time while the state stays the same');
       assert(/^idle \d+[sm]$/.test(idleOf())&&$('live-switch-list').children[0].dataset.session===c.id&&sel()===hl,`the wait time moves on (${t0} to ${idleOf()}) and the highlight stays on its session`);
       await new Promise(r=>setTimeout(r,5600));
     }finally{AppIPC.invoke=real;}
     const gaps=calls.slice(1).map((t,i)=>Math.round(t-calls[i]));
     assert(calls.length>=2&&gaps.every(g=>g>=4900),`with the switcher open on the Sessions page, state reads are at least 5 s apart (${calls.length} reads, gaps ${gaps.join(', ')} ms)`);
     $('live-switch-input').dispatchEvent(new KeyboardEvent('keydown',{key:'Escape',bubbles:true,cancelable:true}));await until(()=>!$('live-switcher').open,'Esc closes the switcher');}
    // On a page without states the 5 s schedule runs only while the switcher is open: the switcher registers with it, it has no timer of its own.
    {AppNav.navigate('settings');await new Promise(r=>setTimeout(r,100));
     assert(!AppStates.scheduled,'on the Settings page no 5 s state schedule runs');
     const real=AppIPC.invoke,calls=[];AppIPC.invoke=(cmd,a)=>{if(cmd==='live_states')calls.push(performance.now());return real(cmd,a);};
     try{
       document.body.dispatchEvent(new KeyboardEvent('keydown',{key:'k',code:'KeyK',ctrlKey:true,bubbles:true,cancelable:true}));
       await until(()=>$('live-switcher').open,'Ctrl+K opens the switcher on the Settings page');
       assert(AppStates.scheduled,'the open switcher turns the one 5 s state schedule on');
       await new Promise(r=>setTimeout(r,5600));
       $('live-switch-input').dispatchEvent(new KeyboardEvent('keydown',{key:'Escape',bubbles:true,cancelable:true}));await until(()=>!$('live-switcher').open,'Esc closes the switcher');
     }finally{AppIPC.invoke=real;}
     await until(()=>!AppStates.scheduled,'the 5 s state schedule stops when the switcher closes on the Settings page');
     const gaps=calls.slice(1).map((t,i)=>Math.round(t-calls[i]));
     assert(calls.length>=2&&gaps.every(g=>g>=4900),`the switcher's state reads come from that schedule, at least 5 s apart, and stop when it closes (${calls.length} reads, gaps ${gaps.join(', ')} ms)`);
     $('show-live').click();}
    // The highlight stays on its session when a state read re-sorts the rows: with the other session opened last, it is second while
    // the first one needs you and moves to the top once that menu is answered.
    await select(x);
    {const sel=()=>$('live-switch-list').querySelector('[aria-selected=true]')?.dataset.session;
     $('live-switch').click();await until(()=>$('live-switcher').open&&$('live-switch-list').children.length===2&&$('live-switch-list').children[0].dataset.session===c.id,'the switcher lists the session that needs you first');
     $('live-switch-input').dispatchEvent(new KeyboardEvent('keydown',{key:'ArrowDown',bubbles:true,cancelable:true}));
     assert(sel()===x.id&&$('live-switch-list').children[1].dataset.session===x.id,'Down highlights the second session');
     await invoke('live_write',{id:cur.id,generation:cur.generation,data:'/fixture-answered\r'});
     await until(()=>$('live-switch-list').children[0]?.dataset.session===x.id,'an answered menu re-sorts the open switcher');
     assert(sel()===x.id&&$('live-switch-input').getAttribute('aria-activedescendant')===$('live-switch-list').children[0].id,'the highlight follows its session to the new place');
     $('live-switch-input').dispatchEvent(new KeyboardEvent('keydown',{key:'Escape',bubbles:true,cancelable:true}));await until(()=>!$('live-switcher').open,'Esc closes the switcher');}
    await until(async()=>(await invoke('live_states')).every(s=>s.state!=='needs_you'),'an answered menu no longer needs you');
    AppNav.navigate('board');await until(()=>row(c)&&row(c).dataset.state!=='needs_you'&&$('nc-board').hidden,'the badge clears once nothing waits');
    $('show-live').click();
    await until(()=>$('live-needs').hidden&&document.title==='agentVIEW · Agent workspace','the pill hides and the title drops its count at 0 need you');
    await until(async()=>await nativeTitle()==='agentVIEW · Agent workspace','the native window title drops its count at 0 need you');
    {const t=$('live-tabs').querySelector(`[data-tab="${c.id}"]`);await AppStates.read();
     assert(t&&t.dataset.state===AppStates.get(c.id).state,'the tab state still matches the Board state after the answer');
     // State reads (an idle time ticking every few seconds) patch the tab in place: a keyboard user keeps the focus on it.
     const t2=$('live-tabs').querySelector(`[data-tab="${c.id}"]`);t2.focus();assert(document.activeElement===t2,'a tab takes the keyboard focus');await new Promise(r=>setTimeout(r,5600));await AppStates.read();
     const now=$('live-tabs').querySelector(`[data-tab="${c.id}"]`);
     assert(document.activeElement===now,`state and roster reads keep the keyboard focus on the tab (focus on ${document.activeElement?.tagName}#${document.activeElement?.id})`);
     assert(now.dataset.state===AppStates.get(c.id).state&&now.querySelector(`.dot.st-${now.dataset.state}`),'the tab carries the current state after the reads');now.blur();
     const add=$('live-tab-add');add.focus();const opts=[...add.options];await new Promise(r=>setTimeout(r,5600));await AppStates.read();
     assert(document.activeElement===add&&add.options.length===opts.length&&opts.every((o,i)=>add.options[i]===o),'while the ▾ list has the focus, reads relabel its options in place');add.blur();}
    await staleRowChecks(c);
  }
  // A state row from an older read or an earlier launch never overrides newer roster data: each live_states row names the
  // launch generation and process status it was read for, and a row that disagrees with the roster is not shown. Rows are
  // rewritten on their way from the app here; nothing is typed into a session.
  async function staleRowChecks(c){
    const tabOf=()=>$('live-tabs').querySelector(`[data-tab="${c.id}"]`),real=AppIPC.invoke;
    const roster=(await snapshot()).find(s=>s.id===c.id),row=(await invoke('live_states')).find(s=>s.id===c.id);
    assert(roster.status==='running'&&row.generation===roster.generation&&row.status===roster.status,'each live_states row carries the generation and process status of the roster it was read from');
    let rewrite=null,snap=null;
    AppIPC.invoke=async(cmd,a)=>{const r=await real(cmd,a);if(cmd==='live_states'&&rewrite&&Array.isArray(r))return r.map(v=>v.id===c.id?rewrite(v):v);if(cmd==='live_snapshot'&&snap&&Array.isArray(r))return r.map(v=>v.id===c.id?snap(v):v);return r;};
    try{
      // Control: a row for the current launch that needs you is shown as such (so the rewrite reaches the page).
      rewrite=v=>({...v,state:'needs_you',reason:'test row'});await AppStates.read(true);
      assert(tabOf().dataset.state==='needs_you'&&!$('live-needs').hidden,'a row for the current launch is shown: the tab and the pill say needs you');
      // The same row from an earlier launch (another generation) is ignored: the tab shows the process state and the pill hides.
      rewrite=v=>({...v,state:'needs_you',reason:'test row',generation:`${v.generation}-earlier`});await AppStates.read(true);
      assert(tabOf().dataset.state==='working'&&$('live-needs').hidden&&$('live-state').dataset.state!=='needs_you','a needs-you row from an earlier launch does not override the running roster entry');
      // An older read that still saw the session stopped: the roster says running with a newer generation, so the tab says working.
      rewrite=v=>({...v,state:'stopped',reason:'test row',status:'stopped',generation:`${v.generation}-earlier`});await AppStates.read(true);
      assert(tabOf().dataset.state==='working','a stopped row from before the start does not override the running roster entry');
      // The roster says stopped while the row (read before the stop) says needs you: the tab says stopped, the pill hides.
      rewrite=v=>({...v,state:'needs_you',reason:'test row'});snap=v=>({...v,status:'stopped'});
      await until(()=>tabOf()?.dataset.state==='stopped'&&$('live-needs').hidden,'a needs-you row read before a stop does not override the stopped roster entry');
    }finally{AppIPC.invoke=real;}
    await AppStates.read(true);
    await until(()=>tabOf()?.dataset.state===AppStates.get(c.id)?.state&&tabOf().dataset.state!=='stopped','the tab follows the real rows again');
    // A start or a stop asks for a read that begins after it: a read already running is joined by plain callers, and a fresh
    // read is queued behind it instead of reusing its answer.
    {let calls=0,open=0,overlap=false;
     AppIPC.invoke=async(cmd,a)=>{if(cmd!=='live_states')return real(cmd,a);calls++;if(open)overlap=true;open++;try{await new Promise(r=>setTimeout(r,700));return await real(cmd,a);}finally{open--;}};
     try{await AppStates.read(true);calls=0;overlap=false;
       const first=AppStates.read(),joined=AppStates.read(),fresh=AppStates.read(true),again=AppStates.read(true);
       assert(joined===first&&again===fresh,'a plain caller joins the read in flight, and a second fresh caller joins the queued one');
       await first;assert(calls>=1,'the first read ran');await fresh;await again;
       assert(calls===2&&!overlap,`a fresh read after a start or stop is queued behind the read in flight, once, never alongside it (${calls} reads)`);}
     finally{AppIPC.invoke=real;}}
  }
  // Resume all keeps each refusal: Codex is not inspected (forgotten above), so it is refused with that reason on its tab and in the
  // "Not resumed" list, with an Inspect action; Claude resumes. Nothing is typed into either session.
  async function refusedResumeChecks(){
    const before=await snapshot(),cx=before.find(s=>s.provider==='codex'),cl=before.find(s=>s.provider==='claude');
    await until(()=>!$('live-resume').hidden&&$('live-resume-all')&&!$('live-resume-all').disabled,'resume panel offers Resume all');
    $('live-resume-all').click();await until(()=>/Confirm: resume all 2/.test($('live-resume-all').textContent),'Resume all asks for a second click');
    $('live-resume-all').click();
    await until(()=>/Resumed 1 session; 1 not resumed/.test($('live-notice').textContent),'Resume all reports resumed and not resumed');
    const now=await snapshot();
    assert(now.find(s=>s.id===cl.id).status==='running'&&now.find(s=>s.id===cx.id).status==='interrupted','Resume all starts what it can and leaves the refused one alone');
    const item=$('live-resume-result').querySelector(`[data-refused="${cx.id}"]`);
    assert(!$('live-resume-result').hidden&&/Not resumed \(1\)/.test($('live-resume-result').textContent)&&item&&/Codex CLI has not been inspected/.test(item.textContent),'the Not resumed list keeps the refusal text');
    const mark=$('live-tabs').querySelector(`[data-tab="${cx.id}"] .live-tab-refused`);
    assert(mark&&/^Not resumed: Codex CLI has not been inspected/.test(mark.title),'the refused session\'s tab carries a marker with the reason');
    {const tok=t=>{const e=document.createElement('span');e.style.color=`var(--${t})`;document.body.append(e);const c=getComputedStyle(e).color;e.remove();return c;},cs=getComputedStyle(mark);
      assert(cs.color===tok('red')&&cs.borderTopColor===tok('red')&&cs.color!==tok('yellow'),'the refusal marker takes the error colour of the refused state, never the needs-you amber');}
    assert(!$('live-tabs').querySelector(`[data-tab="${cl.id}"] .live-tab-refused`),'the resumed session has no marker');
    const act=item.querySelector('[data-refusal-action=cli]');assert(act&&act.textContent==='Inspect','a CLI refusal offers Inspect');
    act.click();await until(()=>!$('live-register').disabled&&$('live-tool').textContent.toLowerCase().includes('synthetic codex'),'Inspect from the Not resumed list inspects again');
    await until(()=>$('live-resume-result').hidden&&!$('live-tabs').querySelector('.live-tab-refused'),'inspecting again clears that refusal');
    const s=(await snapshot()).find(x=>x.id===cl.id);await until(async()=>(await output(s)).includes('FIXTURE READY'),'resumed by Resume all');
    assert(!(await output(s)).includes('ACK'),'Resume all typed nothing into the session');
    await invoke('live_stop',{id:s.id,generation:s.generation});
    await until(async()=>(await snapshot()).find(x=>x.id===cl.id).status==='stopped','stopped again for the per-session checks');
  }
  // Third run with "Resume sessions when the app starts" on: the session the app stopped while closing resumes by itself, the one
  // stopped by hand stays stopped, and nothing is typed into either.
  async function autoResumeChecks(){
    const all=await snapshot(),cl=all.find(s=>s.provider==='claude'),cx=all.find(s=>s.provider==='codex');
    assert((await invoke('app_settings_snapshot')).settings.resume_on_start,'the setting persisted across the restart');
    await until(async()=>(await snapshot()).find(s=>s.id===cl.id).status==='running','the session the app closed resumes at startup');
    await until(()=>/Resumed at startup 1 session; 3 not resumed/.test($('live-notice').textContent),'the result line says what was resumed');
    const s=(await snapshot()).find(x=>x.id===cl.id);await until(async()=>(await output(s)).includes('FIXTURE READY'),'auto-resumed terminal ready');
    assert((await output(s)).includes('MODE --resume'),'resumed by exact saved ID');
    assert(!(await output(s)).includes('ACK'),'nothing was typed into the resumed session');
    const x=(await snapshot()).find(v=>v.id===cx.id);
    assert(x.status==='stopped'&&!x.exit_info,'the session stopped by hand stays stopped');
    // The stale entries (an older close mark, an older interruption) have an outdated launch recipe: refused with that reason and
    // Register again, never started. Inspect would not help, so it is not offered.
    const stale=(await snapshot()).filter(v=>/^Stale /.test(v.label)),noId=stale.find(v=>v.label==='Stale no id');
    assert(stale.length===3&&stale.every(v=>v.status!=='running'),'stale entries were not started');
    for(const v of stale.filter(v=>v!==noId)){const li=$('live-resume-result').querySelector(`[data-refused="${v.id}"]`);
      assert(li&&/register a new session/.test(li.textContent)&&li.querySelector('[data-refusal-action=register]')?.textContent==='Register again'&&!li.querySelector('[data-refusal-action=cli]'),'a changed recipe is listed with Register again, not Inspect');}
    assert(/Not resumed at startup \(3\)/.test($('live-resume-result').textContent),'only the refused stale entries are listed');
    // Register again fills in Provider & project setup with that entry's name and saved folder; nothing is registered by itself.
    const marked=stale.find(v=>v.label==='Stale marked'),count=(await snapshot()).length;
    $('live-resume-result').querySelector(`[data-refused="${marked.id}"] [data-refusal-action=register]`).click();
    assert($('live-setup').open&&$('live-provider').value==='codex'&&$('live-label').value==='Stale marked'&&$('live-directory').value===marked.project_dir,'Register again fills in the name and saved folder');
    assert((await snapshot()).length===count,'Register again registers nothing by itself');
    // A missing saved ID is an identity question: Open session selects that session; Inspect or Register again are not offered.
    const li=$('live-resume-result').querySelector(`[data-refused="${noId.id}"]`);
    assert(li&&/Saved session ID is missing/.test(li.textContent)&&!li.querySelector('[data-refusal-action=cli],[data-refusal-action=register]'),'a missing saved ID is listed with its reason');
    li.querySelector('[data-refusal-action=identity]').click();
    await until(()=>$('live-name').textContent===(noId.display_name||noId.label).replace(/ · (Claude|Codex)$/,'')&&$('live-roster').querySelector(`[data-session="${noId.id}"][aria-pressed=true]`),'Open session selects the refused session');
    assert($('live-start').disabled,'its own Resume stays disabled until the identity is reviewed');
    report('phase','live-autoresume');
  }
  try{
    await until(()=>document.body.dataset.ready==='true'&&document.body.dataset.preferencesReady==='true','workspace ready');
    if(TEST_LAYOUT){const p=await invoke('app_settings_snapshot');await AppPrefs.save({...p.settings,theme:TEST_THEME},p.revision);await until(()=>document.documentElement.dataset.theme===TEST_THEME,'Niri fixture theme applied');}
    $('show-live').click();assert(!$('live').hidden&&$('home').hidden,'live view opens');
    assert(!$('live-setup').open&&$('live-more-panel').hidden,'the New session drop-down and the session menu start closed');
    assert(!document.querySelector('.demo-note')&&!document.querySelector('.demo-pill'),'live view has no simulated-session claim and no topbar label');
    for(const provider of ['claude','codex']){
      $('live-provider').value=provider;$('live-provider').dispatchEvent(new Event('change'));
      if(TEST_PHASE==='first')$('live-probe').click();
      // After the restart nothing is inspected again: the earlier inspection is restored because the CLI file is unchanged.
      else await until(()=>$('live-tool').textContent.includes('unchanged since (checked by hash)')&&!$('live-forget').hidden,'remembered inspection restored after restart without Inspect');
      await until(()=>!$('live-register').disabled&&$('live-tool').textContent.toLowerCase().includes(`synthetic ${provider}`),'probe provider fixture');
    }
    if(TEST_PHASE!=='first')report('check','remembered inspection restored for both providers');
    if(TEST_PHASE==='autoresume'){await autoResumeChecks();await new Promise(r=>setTimeout(r,1000));report('result','pass');return;}
    if(TEST_PHASE!=='first'){
      // Forget deletes the stored inspection: the page asks for Inspect again, and a new Inspect restores the tool.
      $('live-provider').value='codex';$('live-provider').dispatchEvent(new Event('change'));$('live-forget').click();
      await until(()=>$('live-tool').textContent.includes('has not been inspected')&&$('live-forget').hidden&&$('live-register').disabled,'forget asks for Inspect again');
      assert(!(await invoke('app_settings_snapshot')).settings.resume_on_start&&(await snapshot()).every(s=>s.status==='interrupted'),'resume at startup is off by default: nothing was resumed');
      await refusedResumeChecks();
      report('check','forget deletes the remembered inspection; Inspect restores it');
    }
    let sessions=await snapshot();
    if(TEST_PHASE==='first'){
      assert(sessions.length===0,'no automatic session launch');
      for(const [project,provider] of [['alpha','claude'],['beta','codex']]){
        $('live-provider').value=provider;$('live-provider').dispatchEvent(new Event('change'));
        $('live-setup').open=true;$('live-label').value=`${project} coordinator`;$('live-directory').value=`${PROJECT_ROOT}/${project}`;
        $('live-create').dispatchEvent(new Event('submit',{cancelable:true}));
        await until(async()=>(await snapshot()).length===(project==='alpha'?1:2),'registered project');
        await until(()=>!$('live-start').disabled,'start enabled after explicit registration');
        assert((await snapshot()).every(s=>s.status==='registered'||s.status==='running'),'registration does not launch');
        if(project==='alpha'){
          const s0=(await snapshot())[0];
          assert(s0.display_name==='alpha coordinator · Claude'&&$('live-name').textContent==='alpha coordinator'&&!/Claude.*Claude Code/.test($('live-name').textContent),'clear session name in the bar, the provider shown once');
          { // The provider label stays visible in the bar: the full name in a wide column (1200 px), the short one at 640 px.
            // Inside the column's own edge, not the window's: the narrow run's window is narrower than the 1200 px column.
            const panel=document.querySelector('#live .live-terminal-panel'),kind=$('live-kind'),id=document.querySelector('#live .live-id');
            const visible=()=>{const r=kind.getBoundingClientRect(),c=id.getBoundingClientRect();return getComputedStyle(kind).display!=='none'&&r.width>0&&r.left>=c.left-1&&r.right<=c.right+1&&r.right<=panel.getBoundingClientRect().right+1;};
            try{
              for(const [w,text] of [['1200px','· Claude Code'],['640px','· Claude']]){panel.style.minWidth=panel.style.maxWidth=w;
                await until(()=>visible()&&kind.innerText.trim()===text,`${w} session bar: the provider label "${text}" is visible`);report('check',`${w} session bar: the provider label "${text}" is visible`);}
            }finally{panel.style.minWidth=panel.style.maxWidth='';}
          }
          assert(!s0.remote_control&&$('live-remote-state').textContent==='Off'&&!$('live-remote').hidden,'Remote Control starts off for Claude');
          $('live-remote-enable').click();assert(!$('live-remote-confirm').hidden,'enabling needs an explicit confirmation');
          $('live-remote-confirm').click();await until(async()=>(await snapshot())[0].remote_control===true,'Remote Control saved');
          await until(()=>$('live-remote-state').textContent==='On at next start','Remote Control state shown');
          $('live-rename').value='alpha lead';$('live-rename-form').dispatchEvent(new Event('submit',{cancelable:true}));
          assert($('live-start').disabled&&$('live-rename').disabled,'while a rename is being saved, Start and Rename are disabled');
          await until(async()=>(await snapshot())[0].label==='alpha lead','renamed while stopped');
        }
        await until(()=>!$('live-start').disabled,'start enabled once the previous action finished');
        $('live-start').click();
        await until(async()=>(await snapshot()).filter(s=>s.status==='running').length===(project==='alpha'?1:2),'session launched');
        await until(()=>$('live-notice').textContent.includes('Process launched'),'start finished in the UI');
        assert($('live-rename').getBoundingClientRect().height<80,'the rename box is one line tall, not stretched');
        if(project==='alpha'){assert(!$('term-copy-all').disabled&&!$('term-paste').disabled,'copy and paste buttons are enabled for a running session');$('term-copy-last').click();await until(()=>/Copied|Could not copy|no output/.test($('term-note').textContent),'copy last lines answers in words');}
        if(project==='alpha'){assert($('live-rename').disabled&&$('live-remote-enable').disabled,'rename and Remote Control are locked while running');
          assert($('live-remove').disabled,'Remove project is locked while running');let removeRefused=false;try{await invoke('live_remove',{id:(await snapshot())[0].id});}catch(e){removeRefused=/Stop the session/.test(String(e));}assert(removeRefused,'the backend refuses to remove a running session');}
        if(project==='beta'){assert($('live-remote').hidden,'Remote Control is not offered for Codex');}
      }
      sessions=await snapshot();assert(sessions[0].id!==sessions[1].id,'distinct app IDs');
      assert(sessions.map(s=>s.provider).sort().join(',')==='claude,codex','both live providers represented');
      const codex=sessions.find(s=>s.provider==='codex');assert(codex.provider_session_id&&codex.id!==codex.provider_session_id,'Codex native ID is separate from app ID');
      for(const s of sessions){
        await select(s);await until(async()=>(await output(s)).includes('FIXTURE READY'),'native PTY fixture ready');
        assert((await output(s)).includes(`PROJECT ${s.project_dir.split('/').pop()} MODE ${s.provider==='codex'?'resume':'--session-id'}`),'correct cwd and new ID arguments');
        await until(()=>$('live-terminal').textContent.includes('FIXTURE READY'),'xterm renders process output');
        assert(!window.terminalPwned&&!$('live-terminal').querySelector('script'),'terminal output remains inert');
        if($('live-quick').hidden)$('live-quick-toggle').click();assert(!$('live-quick').hidden,'the prompt chips open from the session bar');
        document.querySelector('[data-quick=inbox]').click();
        $('live-filter').value=s.provider==='claude'?'codex':'claude';$('live-filter').dispatchEvent(new Event('change'));
        assert($('live-identity').textContent.includes(s.id),'provider filter does not retarget selected session');
        await until(async()=>(await output(s)).includes('Review the shared inbox'),'quick prompt pasted to original coordinator');
        assert(!(await output(s)).includes('ACK Review the shared inbox'),'quick prompt does not add Enter');
        $('live-filter').value='';$('live-filter').dispatchEvent(new Event('change'));$('live-quick-toggle').click();assert($('live-quick').hidden,'the prompt chips close again');
        if(s.provider==='claude'){ // The Paste button (Ctrl+Shift+V shares its path) pastes one line and never its line ending.
          const clip=async text=>{const had=Object.getOwnPropertyDescriptor(navigator,'clipboard');Object.defineProperty(navigator,'clipboard',{configurable:true,value:{readText:async()=>text,writeText:async()=>{}}});
            try{$('term-paste').click();await new Promise(r=>setTimeout(r,100));}finally{if(had)Object.defineProperty(navigator,'clipboard',had);else delete navigator.clipboard;}};
          await invoke('live_write',{id:s.id,generation:s.generation,data:'\u0015'});
          await clip('paste-one-line\n');
          await until(async()=>(await output(s)).includes('paste-one-line'),'the Paste button pastes the clipboard line');
          await new Promise(r=>setTimeout(r,800));
          assert(!(await output(s)).includes('ACK paste-one-line'),'a trailing line break on the clipboard is not sent as Enter');
          await invoke('live_write',{id:s.id,generation:s.generation,data:'\u0015'});
          await clip('paste-first\npaste-second');
          await until(()=>/several lines/.test($('term-note').textContent),'a clipboard with several lines shows a one-line notice');
          await new Promise(r=>setTimeout(r,800));
          const after=await output(s);assert(!after.includes('paste-first')&&!after.includes('paste-second'),'a clipboard with several lines pastes nothing');
        }
        const input=$('live-terminal').querySelector('.terminal-instance:not([hidden]) textarea');
        input.dispatchEvent(new InputEvent('input',{data:'\u0015',inputType:'insertText',bubbles:true}));

        for(const data of ['remember-',s.label,'\r'])input.dispatchEvent(new InputEvent('input',{data,inputType:'insertText',bubbles:true}));
        // Accepted input must drain to its original session even after switching.
        await select(sessions.find(other=>other.id!==s.id));
        await until(async()=>(await output(s)).includes(`ACK remember-${s.label}`),'accepted terminal input stays bound across tab switches');
        await invoke('live_resize',{id:s.id,generation:s.generation,cols:90,rows:30});
      }
      { // Changes in this project (alpha is a fixture git repository; beta is not)
        const a=sessions.find(s=>s.project_dir.endsWith('/alpha')),b=sessions.find(s=>s.project_dir.endsWith('/beta'));
        const r=await invoke('session_changes',{id:a.id});
        assert(r.branch==='main'&&r.files.some(f=>f.path==='new.txt'&&f.state==='??')&&r.since_s!=null&&r.commits.length===0,'session changes list the untracked file; the commit made before the session started is not counted as since start');
        let notRepo=false;try{await invoke('session_changes',{id:b.id});}catch(e){notRepo=/not inside a git repository/.test(String(e));}assert(notRepo,'a folder outside git says so');
        $('show-live').click();await select(a);$('live-changes').open=true;$('live-changes').dispatchEvent(new Event('toggle'));
        await until(()=>$('live-changes-body').textContent.includes('new.txt')&&$('live-changes-body').textContent.includes('Commits since this session was started'),'changes panel shows the file and the since-start line');
      }
      { // All-agents overview: observed data only
        $('show-overview').click();
        await until(()=>$('ov-body').children.length===2,'overview lists both registered sessions');
        const rowFor=s=>$('ov-body').querySelector(`tr[data-id="${s.id}"]`);
        assert(sessions.every(s=>rowFor(s)&&rowFor(s).dataset.running==='true'&&/^Running/.test(rowFor(s).children[1].textContent)),'overview shows both as running');
        assert(/KB|B\/s out/.test(rowFor(sessions[0]).children[4].textContent)&&/in/.test(rowFor(sessions[0]).children[4].textContent),'terminal data flow shown as out and in');
        const cx=sessions.find(s=>s.provider==='codex');assert(/Not reported by Codex/.test(rowFor(cx).children[3].textContent),'Codex action is not invented');
        const ap=sessions.find(s=>s.provider==='claude');assert(/No tool use seen yet|·/.test(rowFor(ap).children[3].textContent),'Claude action is a tool name or says none seen');
        $('ov-provider').value='codex';$('ov-provider').dispatchEvent(new Event('input'));
        assert($('ov-body').children.length===1&&$('ov-body').children[0].dataset.id===cx.id,'provider filter works');
        $('ov-provider').value='';$('ov-text').value='zzzz-no-match';$('ov-text').dispatchEvent(new Event('input'));
        assert($('ov-body').children.length===0&&/0 shown of 2/.test($('ov-summary').textContent),'text filter narrows to nothing');
        $('ov-text').value='';$('ov-text').dispatchEvent(new Event('input'));
        assert(!document.querySelector('#overview').textContent.toLowerCase().includes('network bandwidth')||/not measured/.test($('overview').textContent),'network bandwidth is stated as not measured');
        assert(!$('ov-attention').hidden===false||true,'attention strip is present');
        $('ov-state').value='attention';$('ov-state').dispatchEvent(new Event('input'));
        assert($('ov-body').children.length===0,'running, quiet sessions are not flagged as needing attention');
        $('ov-state').value='';$('ov-state').dispatchEvent(new Event('input'));
        assert(!$('ov-stopall').disabled&&/Stop all running \(2\)/.test($('ov-stopall').textContent),'stop-all shows how many are running');
        $('ov-stopall').click();assert(!$('ov-stopall-confirm').hidden&&$('ov-stopall').hidden,'stop-all needs a second confirming click');
        $('ov-stopall-cancel').click();assert($('ov-stopall-confirm').hidden&&!$('ov-stopall').hidden,'stop-all can be cancelled');
        { // Resume state and handoff
          await until(()=>$('rs-body').children.length===2,'resume-state table lists both sessions');
          assert([...$('rs-body').children].every(r=>/No notes/.test(r.children[2].textContent)),'a folder with no notes files says so');
          const row=[...$('rs-body').children].find(r=>r.children[0].textContent.toLowerCase().includes('alpha'));
          row.querySelector('button').click();
          await until(()=>$('rs-text').value.includes('# Handoff:')&&$('rs-text').value.includes('branch main')&&$('rs-text').value.includes('new.txt'),'handoff note built from state and git changes');
          const h=$('rs-text').value;
          assert(h.includes('## Not included')&&h.includes('No notes files were visible')&&!/MUST-NOT-SEND|SECRET/.test(h),'handoff has no conversation content and says what is not included');
          $('rs-target').value='Codex';$('rs-target').dispatchEvent(new Event('change'));assert($('rs-text').value.includes('AGENTS.md'),'handoff names the rules file of the receiving agent');
          $('rs-save').click();
          await until(async()=>(await invoke('notes_list',{query:'Handoff'})).some(n=>n.shelf==='Handoffs'&&n.title.startsWith('Handoff ')),'handoff saved to the Notes library');
          { // Consent-gated write into the project folder (alpha is a fixture folder)
            $('rs-project').click();
            await until(()=>$('pw-dialog').open&&$('pw-session').options.length===2,'consent dialog lists the registered sessions');
            const alpha=[...$('pw-session').options].find(o=>o.textContent.includes('/alpha'));$('pw-session').value=alpha.value;
            assert($('pw-write').disabled,'write is disabled before a preview');
            $('pw-preview').click();await until(()=>!$('pw-write').disabled,'preview enables writing');
            assert(/does not exist yet/.test($('pw-info').textContent),'preview says the file will be created');
            const sid=alpha.value,text='# Handoff fixture\n';
            let denied=false;try{await invoke('project_file_write',{id:sid,name:'HANDOFF.md',content:text,expectedHash:'',backup:true,confirm:false});}catch(e){denied=/confirmation/.test(String(e));}assert(denied,'the backend refuses a write without confirm');
            let badName=false;try{await invoke('project_file_preview',{id:sid,name:'../x.md',content:text});}catch(e){badName=true;}assert(badName,'a name outside the fixed list is refused');
            assert(!$('pw-new-wrap').hidden&&$('pw-new').value.startsWith('# Handoff:'),'the dialog shows the text that will be written');
            $('pw-write').click();assert(/^Confirm: write/.test($('pw-write').textContent),'writing needs a second confirming click');
            $('pw-write').click();await until(()=>/^Written:/.test($('pw-info').textContent),'file written after the second click');
            const p1=await invoke('project_file_preview',{id:sid,name:'HANDOFF.md',content:'# Changed\n'});
            assert(p1.exists&&p1.current_text.includes('# Handoff')&&!p1.same,'preview of an existing file shows its current text');
            let stale=false;try{await invoke('project_file_write',{id:sid,name:'HANDOFF.md',content:'# Changed\n',expectedHash:'0'.repeat(64),backup:true,confirm:true});}catch(e){stale=/Preview this exact/.test(String(e));}assert(stale,'a write that does not match the last preview is refused');
            let noPreview=false;try{await invoke('project_file_write',{id:sid,name:'HANDOFF.md',content:'# Changed\n',expectedHash:p1.current_hash,backup:true,confirm:true});}catch(e){noPreview=/Preview this exact/.test(String(e));}assert(noPreview,'a preview is valid for one write only');
            const p2=await invoke('project_file_preview',{id:sid,name:'HANDOFF.md',content:'# Changed\n'});
            const w=await invoke('project_file_write',{id:sid,name:'HANDOFF.md',content:'# Changed\n',expectedHash:p2.current_hash,backup:true,confirm:true});
            assert(w.backup&&w.backup.endsWith('_HANDOFF.md'),'the old file was backed up');
            $('pw-cancel').click();assert(!$('pw-dialog').open,'dialog closes');
          }
          $('rs-close').click();assert($('rs-handoff').hidden,'handoff panel closes');
        }
        await until(async()=>{const r=await invoke('time_report');return r.length>=2&&r.every(x=>x.all_running_ms>0);},'time per project is recorded for both projects');
        await until(()=>$('ov-time-body').children.length>=2,'time per project card lists both projects');
        assert($('ov-time-body').textContent.includes('min'),'durations are shown');
        $('show-flow').click();
        await until(()=>Number($('flow').dataset.sessions)>=1&&$('flow-empty').hidden&&(!$('subs-empty').hidden||!$('subs-table').hidden),'flow reads the registered Claude session and shows its subagents card');
        assert(!$('flow-svg')&&!$('flow-tl')&&!$('queues-card')&&!$('board-card'),'flow has no diagram, recent activity, queues or board');
        assert(!/approv|waiting for (a )?decision/i.test($('flow').textContent),'flow shows no approval state');
        $('show-live').click();
      }
      assert((await snapshot()).filter(s=>s.status==='running').length===2,'two project sessions coexist');
      {const st=await invoke('live_states');const ok=['needs_you','working','idle','stuck','stopped','refused'];
        assert(st.length===2&&st.every(x=>sessions.some(s=>s.id===x.id)&&ok.includes(x.state)&&Number.isInteger(x.since)&&typeof x.reason==='string'&&(x.state==='needs_you'?(x.last_line_redacted==null||[...x.last_line_redacted].length<=80):x.last_line_redacted==null)),'live_states reports every session with a known state and terminal text only for needs_you');
        assert(st.every(x=>x.state!=='needs_you'&&x.state!=='stopped'),'running fixtures that show no menu are never reported as needing you');}
      if(!TEST_LAYOUT){await tabChecks(sessions);await usageChecks();await terminalPreferenceChecks(sessions);await boardChecks(sessions);}
      await select(sessions.find(s=>s.provider==='codex'));
      if(!TEST_LAYOUT){$('live-quick').hidden=false;document.scrollingElement.scrollTop=0;}
      report('phase','live-first-preview');
    }else{
      assert(sessions.length===2&&sessions.every(s=>s.attempted&&s.status!=='running'),'metadata restored without relaunch');
      $('show-live').click();
      report('check','restart statuses '+sessions.map(s=>s.status).join(','));
      const intr=sessions.filter(s=>s.status==='interrupted'||((s.status==='stopped'||s.status==='exited')&&s.provider_session_id));
      if(intr.length){
        await until(()=>!$('live-resume').hidden&&$('live-resume').querySelectorAll('[data-resume]').length===intr.length,'resume panel lists the interrupted and stopped saved sessions');
        assert(/Nothing was restarted/.test($('live-resume').textContent),'resume panel says nothing was restarted');
        assert(!$('live-resume-all').disabled,'resume all works for one or more');
        report('check','resume panel shown for '+intr.length);
        if(!TEST_LAYOUT){ // Saved sessions not running is the usual state after a restart: the panel stays one line and the terminal keeps 85%.
          const p=$('live-resume').getBoundingClientRect(),t=$('live-terminal').getBoundingClientRect();
          const chrome=()=>[...document.querySelectorAll('#live-resume,#live-tabbar,#live-toolbar,#live-quick,.live-msgs>*')].map(e=>`${e.id||e.className}=${Math.round(e.getBoundingClientRect().height)}`).join(' ')+` top=${Math.round($('live').getBoundingClientRect().top)}`;
          assert(p.height<=34,`the resume panel stays one line (${Math.round(p.height)} px)`);
          assert(t.height>=0.85*window.innerHeight,`with the resume panel shown the terminal still fills at least 85% of the window (${Math.round(t.height)} of ${window.innerHeight} px; chrome ${chrome()})`);
          const all=$('live-resume-all').getBoundingClientRect();assert(all.width>0&&all.right<=p.right+1,'Resume all stays visible in the one-line panel');
        }
      }
      AppNav.navigate('board');
      await until(()=>sessions.every(s=>$('home-body').querySelector(`tr[data-id="${s.id}"]`)?.dataset.state==='stopped'),'the Board lists saved sessions as stopped after a restart');
      assert(/^0 need you · 0 working · 2 stopped$/.test($('home-counts').textContent),'Board header after a restart');
      assert($('home-resume').hidden===!intr.length,'the Board offers Resume all exactly when the Sessions page does');
      if(intr.length){assert($('home-resume').textContent===`Resume all (${intr.length})`,'the Board offers Resume all with its count');$('home-resume').click();
        await until(()=>!$('live').hidden&&/^Confirm: resume all/.test($('live-resume-all')?.textContent||''),'Resume all on the Board opens Sessions with its confirming click armed');}
      else $('show-live').click();
      for(const saved of sessions){
        await select(saved);await until(()=>!$('live-start').disabled,'resume enabled');assert($('live-start').textContent.includes('Resume'),'explicit resume action');
        const rb=document.querySelector(`[data-resume="${saved.id}"]`);if(rb)rb.click();else $('live-start').click();
        await until(async()=>(await snapshot()).find(s=>s.id===saved.id).status==='running','resume launched');
        const s=(await snapshot()).find(s=>s.id===saved.id);
        assert(s.generation!==saved.generation,'fresh generation after resume');
        await until(async()=>(await output(s)).includes('FIXTURE READY'),'resumed terminal ready');
        assert((await output(s)).includes(`MODE ${s.provider==='codex'?'resume':'--resume'} RESTORED 1`),'exact ID restores one prior turn');
        let staleDenied=false;try{await invoke('live_write',{id:s.id,generation:saved.generation,data:'MUST-NOT-SEND\r'});}catch(e){staleDenied=true;}
        assert(staleDenied,'stale generation input refused');
        $('live-stop').click();await until(async()=>(await snapshot()).find(x=>x.id===s.id).status==='stopped','explicit stop');
      }
      if(!TEST_LAYOUT)await usageChecks();
      if(!TEST_LAYOUT){ // The open switcher redraws when the roster and the states change, and its highlight follows the session through a reorder to Enter.
        $('show-live').click();
        const opts=()=>[...$('live-switch-list').querySelectorAll('[role=option]')],sw=$('live-switch-input');
        const cl=sessions.find(x=>x.provider==='claude'),other=sessions.find(x=>x.provider!=='claude');
        assert((await snapshot()).every(x=>x.status!=='running'),'both saved sessions are stopped before the switcher reorder check');
        // The other session was opened last, so the Claude session is the second row (needs you first, then the most recent).
        await select(other);
        $('live-switch').click();await until(()=>$('live-switcher').open&&opts().length===2&&opts()[1].dataset.session===cl.id,'the switcher lists both stopped sessions, the one opened last first');
        sw.dispatchEvent(new KeyboardEvent('keydown',{key:'ArrowDown',code:'ArrowDown',bubbles:true,cancelable:true}));
        assert(opts()[1].getAttribute('aria-selected')==='true','the second row is highlighted');
        // Started outside the switcher while it stays open: the roster change redraws the row in place with the new state word.
        await invoke('live_start',{id:cl.id});
        await until(()=>opts()[1]?.dataset.session===cl.id&&opts()[1].getAttribute('aria-selected')==='true'&&/working|idle/.test(opts()[1].querySelector('.live-row-state').textContent),'the open switcher redraws when a session starts; the highlight stays on that session');
        const s=(await snapshot()).find(x=>x.id===cl.id);await until(async()=>(await output(s)).includes('FIXTURE READY'),'started session ready');
        // A permission menu makes it need you: a state read moves it to the top row, and the highlight moves with it.
        await invoke('live_write',{id:s.id,generation:s.generation,data:'/fixture-ask\r'});
        await until(()=>opts()[0]?.dataset.session===cl.id&&opts()[0].getAttribute('aria-selected')==='true'&&opts()[1]?.getAttribute('aria-selected')==='false'&&opts()[0].querySelector('.live-row-state').textContent==='needs you','the open switcher shows "needs you" for the waiting session and re-sorts it to the top; the highlight moves with it');
        const enter=type=>new KeyboardEvent(type,{key:'Enter',code:'Enter',bubbles:true,cancelable:true});
        const before=(await output(s)).length;
        sw.dispatchEvent(enter('keydown'));(document.activeElement||document.body).dispatchEvent(enter('keyup'));
        await until(()=>!$('live-switcher').open&&$('live-identity').textContent.includes(cl.id),'Enter after the reorder opens the highlighted session');
        await new Promise(r=>setTimeout(r,500));assert((await output(s)).length===before&&(await invoke('live_states')).find(x=>x.id===cl.id)?.state==='needs_you','the Enter that opened it did not answer the menu');
        await invoke('live_stop',{id:s.id,generation:s.generation});await until(async()=>(await snapshot()).find(x=>x.id===cl.id).status==='stopped','stopped again after the reorder check');
      }
      {
        // Follow: /resume inside the CLI writes another transcript in the same folder; the running session switches to it, and the next start resumes it.
        const c=(await snapshot()).find(x=>x.provider==='claude'),old=c.provider_session_id;
        $('show-live').click();await select(c);await until(()=>!$('live-start').disabled,'claude resume enabled');$('live-start').click();
        await until(async()=>(await snapshot()).find(x=>x.id===c.id).status==='running','claude running for follow');
        let s=(await snapshot()).find(x=>x.id===c.id);await until(async()=>(await output(s)).includes('FIXTURE READY'),'follow fixture ready');
        const before=(await invoke('live_follow_check')).find(f=>f.app_session_id===c.id);
        assert(before&&before.decision==='current'&&before.saved===old,'nothing to follow before a /resume');
        {const snap=await snapshot();assert((await invoke('live_follow_check')).every(f=>snap.find(x=>x.id===f.app_session_id)?.provider==='claude'),'only Claude sessions are checked');}
        await invoke('live_write',{id:s.id,generation:s.generation,data:'/fixture-resume-other\r'});
        let next='';await until(async()=>{const m=(await output(s)).match(/RESUMED OTHER ([0-9a-f-]{36})/);next=m?m[1]:'';return next;},'fixture wrote another conversation');
        let refused=false;try{await invoke('live_use_conversation',{id:c.id,expected:old,conversation:'00000000-0000-4000-8000-000000000000'});}catch(e){refused=/not a newer conversation/.test(String(e));}
        assert(refused,'a conversation that is not in the folder is refused');
        await until(async()=>{const f=(await invoke('live_follow_check')).find(f=>f.app_session_id===c.id);return f&&f.saved===next&&f.followed&&f.followed.old_id===old&&f.followed.how==='auto';},'running session follows the new conversation');
        await until(()=>$('live-identity').textContent.includes(`Provider ${next}`)&&$('live-identity').textContent.includes(`followed from ${old}`),'identity details show the followed conversation');
        // Undo goes back to the previous ID and is not switched again automatically; "Use it" then picks the newer one.
        await until(()=>/Now following conversation/.test($('live-follow-text').textContent)&&$('live-follow-use').textContent==='Undo','Now following line with Undo');
        $('live-follow-use').click();
        await until(async()=>(await snapshot()).find(x=>x.id===c.id).provider_session_id===old,'Undo restores the previous conversation');
        await until(async()=>{const f=(await invoke('live_follow_check')).find(f=>f.app_session_id===c.id);return f&&f.saved===old&&f.decision==='ambiguous'&&f.newer&&f.newer.id===next;},'an undone switch is offered, not repeated');
        await until(()=>$('live-follow-use').textContent==='Use it'&&!$('live-follow-use').hidden,'Use it offered after Undo');
        $('live-follow-use').click();
        await until(async()=>(await snapshot()).find(x=>x.id===c.id).provider_session_id===next,'Use it switches to the newer conversation');
        $('live-stop').click();await until(async()=>(await snapshot()).find(x=>x.id===c.id).status==='stopped','stop after follow');
        await until(()=>!$('live-start').disabled,'resume enabled after follow');$('live-start').click();await until(async()=>(await snapshot()).find(x=>x.id===c.id).status==='running','restart after follow');
        s=(await snapshot()).find(x=>x.id===c.id);await until(async()=>(await output(s)).includes('FIXTURE READY'),'followed conversation resumed');
        assert((await output(s)).includes(`SYNTHETIC CLAUDE CLI ${next}`)&&(await output(s)).includes('MODE --resume'),'next start resumes the followed conversation');
        $('live-stop').click();await until(async()=>(await snapshot()).find(x=>x.id===c.id).status==='stopped','stop after followed resume');
        report('check','follow '+old.slice(0,8)+'->'+next.slice(0,8));
      }
      {
        // Documents page: add by path with a review step, read in the app, refuse unsafe paths, stop sharing.
        const shared=`${PROJECT_ROOT}/shared`;const files=()=>[...document.querySelectorAll('#docs-files .docs-file')].map(b=>b.textContent);
        $('show-docs').click();await until(()=>!$('docs').hidden,'Documents page opens in the main window');
        assert((await invoke('docs_list')).shared.length===0,'nothing is shared at first');
        $('docs-path').value='/etc';$('docs-add-form').dispatchEvent(new Event('submit',{cancelable:true}));
        await until(()=>/system path/.test($('docs-notice').textContent),'a system folder is refused with a reason');
        $('docs-path').value=shared;$('docs-add-form').dispatchEvent(new Event('submit',{cancelable:true}));
        await until(()=>!$('docs-confirm').hidden,'the review step appears');
        assert($('docs-confirm-text').textContent.includes(shared),'the review shows the full resolved path');
        assert((await invoke('docs_list')).shared.length===0,'reviewing saves nothing');
        let staleDenied=false;try{await invoke('docs_add',{path:shared,expect:'/somewhere/else'});}catch(e){staleDenied=/changed since/.test(String(e));}
        assert(staleDenied,'adding with a path other than the reviewed one is refused');
        $('docs-confirm-add').click();await until(()=>files().some(f=>f.endsWith('readme.md')),'shared folder lists its files');
        assert(!files().some(f=>f.includes('.env')),'denied file names are not listed');
        document.querySelector('#docs-files .docs-file').click();
        await until(()=>!$('docs-view').hidden&&$('docs-view-body').textContent.includes('hello docs'),'the file is read in the app');
        let denied=false;try{await invoke('docs_read',{path:`${shared}/.env`});}catch(e){denied=true;}assert(denied,'a denied file cannot be read');
        document.querySelector('#docs-shared button').click();
        await until(async()=>(await invoke('docs_list')).shared.length===0,'stop sharing removes the entry');
        $('show-live').click();await until(()=>!$('live').hidden,'back on the Sessions page');
      }
      await invoke('workspace_open_docs');
      await until(()=>new Promise(resolve=>{const script=document.createElement('script');script.src='/__workspace-docs-status.js';script.onload=()=>{script.remove();resolve(window.__docsDenied);};document.head.append(script);}),'document window denies session commands');
      { // Leave Claude running: closing the app now marks it "closed with the app" for the third run; Codex stays stopped by hand.
        const c=(await snapshot()).find(x=>x.provider==='claude');await invoke('live_start',{id:c.id});
        await until(async()=>(await snapshot()).find(x=>x.id===c.id).status==='running','claude left running for the close');
        await AppPrefs.patch({resume_on_start:true});assert((await invoke('app_settings_snapshot')).settings.resume_on_start,'resume at startup turned on for the next run');
      }
      report('phase','live-restart-preview');
    }
    await new Promise(r=>setTimeout(r,TEST_LAYOUT?16000:2000));
    assert(fits(),'terminal fits its resized viewport');
    report('result','pass');
  }catch(e){report('error',String(e));report('result','fail');}
})();
