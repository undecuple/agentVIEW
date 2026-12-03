//! Test-only GUI probes, excluded from ordinary and release builds.
use std::sync::atomic::{AtomicBool,Ordering};
use tauri::http::{Request,Response};
static DOCS_DENIED: AtomicBool = AtomicBool::new(false);

fn response(mime: &str, body: &str) -> Response<Vec<u8>> {
    Response::builder().header("Content-Type",mime).header("Cache-Control","no-store")
        .header("Content-Security-Policy","default-src 'none'; script-src 'unsafe-inline'; img-src 'self'; connect-src ipc: http://ipc.localhost")
        .body(body.as_bytes().to_vec()).unwrap()
}

pub fn intercept(req: &Request<Vec<u8>>) -> Option<Response<Vec<u8>>> {
    match req.uri().path() {
        "/__workspace-test.js" => {
            let phase = match std::env::var("AGENT_APP_TEST_PHASE").as_deref(){Ok("restart")=>"restart",Ok("autoresume")=>"autoresume",Ok("corrupt")=>"corrupt",Ok("future")=>"future",_=>"first"};
            let narrow = std::env::var("AGENT_APP_TEST_WIDTH").ok().and_then(|s| s.parse::<u32>().ok()).is_some_and(|w| (480..=800).contains(&w));
            let script = format!("const TEST_PHASE='{phase}'; const TEST_NARROW={narrow};\n{}",include_str!("../../tests/workspace-e2e.js"));
            let script = if std::env::var_os("AGENT_APP_TEST_LIVE").is_some() {
                let root=std::env::var("AGENT_APP_TEST_PROJECT_ROOT").expect("fixture root");
                assert!(root.chars().all(|c| c.is_ascii_alphanumeric() || "/_- .".contains(c)));
                let bg=std::env::var("AGENT_APP_TEST_BG").ok().filter(|m|["default","background","reset","import","saved"].contains(&m.as_str()));
                let script=if let Some(mode)=&bg{format!("const BG_MODE='{mode}';\n{}",include_str!("../../tests/background-e2e.js"))}else if std::env::var_os("AGENT_APP_TEST_CANCEL").is_some(){include_str!("../../tests/live-close-e2e.js").to_string()}else{include_str!("../../tests/live-e2e.js").to_string()};
                let theme=if std::env::var("AGENT_APP_TEST_THEME").as_deref()==Ok("light"){"light"}else{"dark"};
                format!("const TEST_PHASE='{phase}'; const PROJECT_ROOT='{root}'; const TEST_LAYOUT={}; const TEST_THEME='{theme}';\n{}", std::env::var_os("AGENT_APP_TEST_LAYOUT").is_some(), script)
            } else if std::env::var_os("AGENT_APP_TEST_DIAG").is_some(){format!("const TEST_PHASE='{phase}';\n{}",include_str!("../../tests/diag-e2e.js"))} else if std::env::var_os("AGENT_APP_TEST_HOOKSIG").is_some(){format!("const TEST_PHASE='{phase}';\n{}",include_str!("../../tests/hooksig-e2e.js"))} else if std::env::var_os("AGENT_APP_TEST_SHOTS").is_some(){format!("const TEST_PHASE='{phase}';\n{}",include_str!("../../tests/shots-e2e.js"))} else if std::env::var_os("AGENT_APP_TEST_CURL").is_some(){format!("const TEST_PHASE='{phase}';\n{}",include_str!("../../tests/webhook-e2e.js"))} else if std::env::var_os("AGENT_APP_TEST_RCLONE").is_some(){format!("const TEST_PHASE='{phase}';\n{}",include_str!("../../tests/rclone-e2e.js"))} else if std::env::var_os("AGENT_APP_TEST_GIT").is_some(){format!("const TEST_PHASE='{phase}';\n{}",include_str!("../../tests/git-e2e.js"))} else if std::env::var_os("AGENT_APP_TEST_CCFG").is_some(){format!("const TEST_PHASE='{phase}';\n{}",include_str!("../../tests/claudecfg-e2e.js"))} else if std::env::var_os("AGENT_APP_TEST_NOTES").is_some(){format!("const TEST_PHASE='{phase}';\n{}",include_str!("../../tests/notes-e2e.js"))} else if std::env::var_os("AGENT_APP_TEST_REVIEW").is_some(){format!("const TEST_PHASE='{phase}';\n{}",include_str!("../../tests/review-e2e.js"))} else if std::env::var_os("AGENT_APP_TEST_OVERLAP").is_some(){format!("const TEST_PHASE='{phase}';\n{}",include_str!("../../tests/overlap-e2e.js"))} else if std::env::var_os("AGENT_APP_TEST_SETTINGS").is_some(){format!("const TEST_PHASE='{phase}';\n{}",include_str!("../../tests/settings-e2e.js"))} else {script};
            Some(response("text/javascript; charset=utf-8",&format!("try{{if(!{}){{localStorage.setItem('agentview.welcomeSeen','1');}}}}catch(e){{}}\n{script}",std::env::var_os("AGENT_APP_TEST_WELCOME").is_some())))
        },
        "/__workspace-report" => {
            let q = req.uri().query().unwrap_or(""); eprintln!("WORKSPACE_E2E {q}");
            if q=="result=pass" { std::process::exit(0); }
            if q.starts_with("result=fail") { std::process::exit(1); }
            Some(response("text/plain","ok"))
        },
        "/__workspace-cancel-status.js" => {
            let ready=std::env::var("AGENT_APP_TEST_PROJECT_ROOT").ok().is_some_and(|root|std::path::Path::new(&root).join("beta/.helper-started").is_file());
            Some(response("text/javascript",if ready{"window.__cancelReady=true;"}else{"window.__cancelReady=false;"}))
        },
        "/__workspace-bg-status.js" => Some(response("text/javascript",&format!("window.__bgShown={};",crate::background::SHOWN.load(Ordering::SeqCst)))),
        "/__workspace-docs-status.js" => Some(response("text/javascript",if DOCS_DENIED.load(Ordering::SeqCst){"window.__docsDenied=true;"}else{"window.__docsDenied=false;"})),
        _ => None,
    }
}

pub fn viewer_intercept(target: &str) -> Option<Response<Vec<u8>>> {
    if target == "/__workspace-deny" {
        return Some(response("text/html",r#"<!doctype html><title>Workspace isolation test</title><p>Testing document viewer isolation.</p><script>
        (async()=>{
          const commands=[['workspace_snapshot',{agentId:'codex-app-coord'}],['workspace_send',{agentId:'codex-app-coord',requestId:'unauthorized-0001',body:'must not persist'}],['workspace_control',{agentId:'codex-app-coord',availability:'idle'}],['workspace_tick',{}],['workspace_open_docs',{}],['live_probe',{provider:'codex'}],['live_tools',{}],['live_forget_tool',{provider:'codex'}],['live_snapshot',{}],['live_follow_check',{}],['live_use_conversation',{id:'x',expected:'x',conversation:'x'}],['live_create',{provider:'codex',label:'forbidden',projectDir:'/tmp'}],['live_set_remote',{id:'forbidden',enabled:true}],['live_remove',{id:'forbidden'}],['docs_list',{}],['docs_check',{path:'/tmp'}],['docs_add',{path:'/tmp',expect:'/tmp'}],['docs_remove',{path:'/tmp'}],['docs_read',{path:'/tmp/x'}],['live_activity',{}],['live_states',{}],['live_stop_all',{}],['review_files',{}],['review_load',{path:'/x'}],['review_mark',{path:'/x',sha256:'0',checks:[]}],['review_clear',{path:'/x'}],['notes_list',{query:''}],['claude_config_view',{}],['git_repos',{}],['git_status',{path:'/x'}],['rclone_remotes',{}],['rclone_backup',{remote:'x',apply:false}],['webhook_status',{}],['webhook_save',{url:'https://x.example/y',enabled:true}],['webhook_clear',{}],['webhook_test',{}],['time_report',{}],['claude_hook_status',{}],['codex_hook_status',{}],['files_access_status',{}],['tasks_status',{}],['tasks_report',{}],['workflows_report',{}],['subagents_report',{sessions:[]}],['app_quit',{}],['files_access_report',{}],['claude_limits_status',{}],['machine_status',{}],['session_changes',{id:'x'}],['kanban_projects',{}],['kanban_board',{project:'x'}],['kanban_alert',{enabled:true}],['queues_view',{}],['away_status',{away:true}],['mailbox_status',{name:'x'}],['mailbox_list',{}],['project_file_preview',{id:'x',name:'CLAUDE.md',content:'x'}],['project_file_write',{id:'x',name:'CLAUDE.md',content:'x',expectedHash:'',backup:true,confirm:true}],['timeline_list',{}],['attention_list',{}],['desktop_notify',{}],['wait_alert',{enabled:true}],['claude_settings_view',{}],['claude_inventory',{}],['claude_memory_list',{}],['claude_memory_read',{key:'g|CLAUDE.md'}],['claude_sessions_list',{}],['notes_get',{id:1}],['notes_save',{id:null,shelf:'x',title:'x',body:'x',baseUpdated:null}],['notes_delete',{id:1}],['notes_revision',{id:1,revision:1}],['notes_render',{text:'x'}],['bundle_export',{}],['bundle_list',{}],['bundle_preview',{name:'x'}],['bundle_import',{name:'x',includeSettings:false}],['live_rename',{id:'forbidden',label:'forbidden'}],['live_start',{id:'forbidden'}],['live_read',{id:'forbidden',generation:'forbidden',offset:0}],['live_write',{id:'forbidden',generation:'forbidden',data:'forbidden'}],['live_resize',{id:'forbidden',generation:'forbidden',cols:80,rows:24}],['live_stop',{id:'forbidden',generation:'forbidden'}],['usage_snapshot',{}],['usage_refresh',{}],['app_settings_snapshot',{}],['app_settings_save',{expectedRevision:0,settings:{}}],['app_settings_reset',{expectedRevision:0}],['app_settings_apply',{}],['app_about',{}],['app_diagnostics_export',{}]];
          // Only the ACL's own rejection of this command in this window counts. A command that is missing, has no
          // permission entry, or reaches its handler (and is refused there, or answers) is listed as wrong instead.
          const refusedByAcl=(command,e)=>{const m=String(e);return m.startsWith(command+' not allowed on window ')||m.startsWith(command+' not allowed on origin ')||m==='Command '+command+' not allowed by ACL';};
          let denied=0;const wrong=[];
          for(const [command,args] of commands){try{await window.__TAURI_INTERNALS__.invoke(command,args);wrong.push(command+':answered');}catch(e){if(refusedByAcl(command,e))denied++;else wrong.push(command);}}
          new Image().src='/__workspace-deny-report?denied='+denied+(wrong.length?'&wrong='+encodeURIComponent(wrong.join(',')):'');
        })();</script>"#));
    }
    if let Some(q) = target.strip_prefix("/__workspace-deny-report?") {
        eprintln!("WORKSPACE_E2E docs-{q}");
        if q=="denied=90" { DOCS_DENIED.store(true,Ordering::SeqCst); }
        return Some(response("text/plain","ok"));
    }
    None
}

/// The e2e holds active right now, for the close log: "store+sessions", "store", "sessions" or "none".
pub fn holds() -> &'static str {
    match crate::background::CLOSE_HOLDS.load(Ordering::SeqCst) { 3 => "store+sessions", 1 => "store", 2 => "sessions", _ => "none" }
}

/// Holds the guard's flag in CLOSE_HOLDS until the close is decided or `limit` passes. Runs with the guard held: an
/// expiry is logged and the flag cleared before the guard is dropped, so the close never sees a hold that has ended.
fn hold_until_decided(what: &str, bit: u8, done: &dyn Fn() -> bool, limit: std::time::Duration, ready: &std::sync::mpsc::Sender<String>) {
    use crate::background::CLOSE_HOLDS;
    CLOSE_HOLDS.fetch_or(bit, Ordering::SeqCst);
    let _ = ready.send(what.to_string());
    let until = std::time::Instant::now() + limit;
    while !done() && std::time::Instant::now() < until { std::thread::sleep(std::time::Duration::from_millis(5)); }
    if !done() { eprintln!("WORKSPACE_E2E close-busy expired={what}"); }
    CLOSE_HOLDS.fetch_and(!bit, Ordering::SeqCst);
}

/// AGENT_APP_TEST_CLOSE_BUSY=store holds the workspace store from before the close until the close is decided (or 20 s);
/// "both" also holds the session manager that long, so the close cannot count the sessions within its wait. Returns once
/// the holds are in place, so the close that follows meets them.
pub fn hold_for_close(app: &tauri::AppHandle, manager: bool) {
    use tauri::Manager;
    let limit = std::time::Duration::from_secs(20);
    let decided = crate::background::CLOSE_DECIDED.load(Ordering::SeqCst);
    let done = move || crate::background::CLOSE_DECIDED.load(Ordering::SeqCst) != decided;
    let (ready, held) = std::sync::mpsc::channel();
    let (a, b) = (app.clone(), app.clone());
    let store = ready.clone();
    std::thread::spawn(move || {
        let state = a.state::<crate::WorkspaceState>();
        let Ok(m) = state.0.as_ref() else { return };
        let _g = m.lock();
        hold_until_decided("store", 1, &done, limit, &store);
    });
    if manager {
        std::thread::spawn(move || b.state::<crate::live::LiveState>().hold_manager(|| hold_until_decided("sessions", 2, &done, limit, &ready)));
    }
    for _ in 0..(1 + usize::from(manager)) { if let Ok(what) = held.recv_timeout(std::time::Duration::from_secs(5)) { eprintln!("WORKSPACE_E2E close-busy held={what}"); } }
}
