use agent_app_workspace::{asset, trusted_window, validate_hierarchy, Store};
use rusqlite::Connection;
use std::sync::{Arc, Barrier};

/// No command reads the demo conversation or the manual review labels any more, but opening the store must keep every stored row.
#[test]
fn rows_of_removed_pages_are_kept_across_reopening() {
    let t = tempfile::tempdir().unwrap(); let path = t.path().join("state.db");
    drop(Store::open(&path).unwrap());
    let c = Connection::open(&path).unwrap();
    c.execute("INSERT INTO messages(agent_id,sender,body,state,request_id) VALUES ('codex-app-coord','user','kept','queued','request-0001')", []).unwrap();
    c.execute("INSERT INTO manual_reviews(path,sha256,checks) VALUES ('/d/pr.md',?1,'tests_run')", ["a".repeat(64)]).unwrap();
    drop(c);
    for _ in 0..2 { drop(Store::open(&path).unwrap()); }
    let c = Connection::open(&path).unwrap();
    let body: String = c.query_row("SELECT body FROM messages WHERE request_id='request-0001'", [], |r| r.get(0)).unwrap();
    let label: i64 = c.query_row("SELECT count(*) FROM manual_reviews WHERE path='/d/pr.md'", [], |r| r.get(0)).unwrap();
    let roster: i64 = c.query_row("SELECT count(*) FROM agents", [], |r| r.get(0)).unwrap();
    assert_eq!((body.as_str(), label, roster), ("kept", 1, 14));
}

#[test]
fn two_providers_have_valid_explicit_parentage() {
    let t=tempfile::tempdir().unwrap(); let s=Store::open(&t.path().join("state.db")).unwrap();
    let roster=s.agents().unwrap(); validate_hierarchy(&roster).unwrap();
    assert_eq!(roster.iter().filter(|a|a.role=="intake").count(),2);
    assert_eq!(roster.iter().filter(|a|a.role=="coordinator").count(),4);
    assert_eq!(roster.iter().filter(|a|a.role=="subagent").count(),8);
    for mutation in 0..6 {
        let mut bad=roster.clone(); let worker=bad.iter().position(|a|a.id=="codex-app-coord-worker").unwrap();
        match mutation {
            0=>bad[worker].parent_id=Some("claude-app-coord".into()),
            1=>bad[worker].parent_id=Some("codex-intake".into()),
            2=>bad[worker].project=Some("other project".into()),
            3=>bad[worker].parent_id=Some(bad[worker].id.clone()),
            4=>bad[worker].id=bad[0].id.clone(),
            _=>bad[worker].parent_id=None,
        }
        assert!(validate_hierarchy(&bad).is_err(),"case {mutation}");
    }
}

#[test]
fn simultaneous_first_open_seeds_once() {
    let t=tempfile::tempdir().unwrap();let path=t.path().join("state.db"); let barrier=Arc::new(Barrier::new(4));
    let handles:Vec<_>=(0..4).map(|_| {let path=path.clone();let barrier=barrier.clone();std::thread::spawn(move||{barrier.wait();Store::open(&path).unwrap().agents().unwrap().len()})}).collect();
    for h in handles {assert_eq!(h.join().unwrap(),14);}
}

#[test]
fn future_schema_is_preserved_and_links_refused() {
    let t=tempfile::tempdir().unwrap();let path=t.path().join("future.db");
    let c=Connection::open(&path).unwrap();c.execute_batch("PRAGMA user_version=99; CREATE TABLE future(content TEXT);INSERT INTO future VALUES('preserve');").unwrap();drop(c);
    let before=std::fs::read(&path).unwrap(); assert!(Store::open(&path).is_err());assert_eq!(std::fs::read(&path).unwrap(),before);
    let link=t.path().join("alias.db"); std::os::unix::fs::symlink(&path,&link).unwrap();assert!(Store::open(&link).is_err());
}

#[test]
fn viewer_origin_and_assets_are_not_workspace_authority() {
    assert!(trusted_window("workspace","workspace://localhost/"));
    for (label,url) in [("docs","workspace://localhost/"),("workspace","viewer://localhost/"),("docs","viewer://localhost/"),("workspace","workspace://localhost/?x=1"),("workspace","workspace://evil/"),("workspace","workspace://localhost:99/"),("workspace","workspace://user@localhost/")] {assert!(!trusted_window(label,url));}
    assert!(asset("/").is_some()); assert!(asset("/prefs.js").is_some()); assert!(asset("/workspace.js").is_none());
    for p in ["/../Cargo.toml","/etc/passwd","/prefs.js?x=1","//"] {assert!(asset(p).is_none());}
}
