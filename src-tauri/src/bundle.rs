//! Export and import bundle. Scope: preferences and the app-owned notes library, nothing else. Not included:
//! sessions, terminal content, conversations, usage records, manual-review labels, allow-lists, credentials or paths.
//! Bundles live only in the app's private exports folder; the UI never supplies a path, only a listed file name.
use agent_app_workspace::{notes::{Note, MAX_BODY}, settings::AppSettings};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::io::{Read, Write};
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt};
use std::path::PathBuf;

const FORMAT: u32 = 1;
const MAX_BUNDLE: u64 = 24 * 1024 * 1024;
const MAX_PAGES: usize = 2000;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Page { shelf: String, title: String, body: String }
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Payload { #[serde(serialize_with = "settings_without_machine")] settings: AppSettings, pages: Vec<Page> }
/// The settings fields that belong to this computer: never written into a bundle, not even empty, so a format-1 reader
/// from before they existed (which refuses unknown fields) still reads a new bundle.
const MACHINE_KEYS: [&str; 2] = ["machine_disks", "machine_lock_dir"];
fn settings_without_machine<S: serde::Serializer>(settings: &AppSettings, out: S) -> Result<S::Ok, S::Error> {
    let mut v = serde_json::to_value(settings).map_err(serde::ser::Error::custom)?;
    if let Some(o) = v.as_object_mut() { for k in MACHINE_KEYS { o.remove(k); } }
    v.serialize(out)
}
#[derive(Serialize)]
struct Bundle { format: u32, app: String, payload_sha256: String, payload: Payload }

#[derive(Serialize)]
pub struct BundleFile { name: String, size: u64 }
#[derive(Serialize)]
pub struct BundleSummary { name: String, app_version: String, pages: usize, shelves: usize, settings_included: bool, theme: String, resume_on_start_kept: Option<bool> }
#[derive(Serialize)]
pub struct ImportResult { pages_added: usize, pages_renamed: usize, settings_applied: bool }

pub(crate) fn dir() -> Result<PathBuf, String> {
    let base = super::app_data_dir()?;
    if std::fs::canonicalize(&base).map_err(|_| "Data directory unavailable")? != base { return Err("Bundle storage cannot use symlinks".into()); }
    let d = base.join("exports");
    match std::fs::DirBuilder::new().mode(0o700).create(&d) { Ok(()) => (), Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => (), Err(_) => return Err("Cannot create the exports folder".into()) }
    let m = std::fs::symlink_metadata(&d).map_err(|_| "Cannot inspect the exports folder")?;
    if !m.is_dir() || m.uid() != agent_app_core::sys::euid() || m.mode() & 0o077 != 0 { return Err("The exports folder must be private and owned by you".into()); }
    Ok(d)
}
fn valid_name(n: &str) -> bool {
    n.starts_with("agentview-bundle-") && n.ends_with(".json") && n.len() <= 80 && n.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'.' || b == b'_') && !n.contains("..")
}
fn digest(p: &Payload) -> Result<String, String> {
    Ok(hex(&serde_json::to_vec(p).map_err(|_| "Cannot encode the bundle")?))
}
fn hex(bytes: &[u8]) -> String { Sha256::digest(bytes).iter().map(|b| format!("{b:02x}")).collect() }
fn read(name: &str) -> Result<Bundle, String> {
    if !valid_name(name) { return Err("Not a bundle file name".into()); }
    let path = dir()?.join(name);
    let m = std::fs::symlink_metadata(&path).map_err(|_| "That bundle is not in the exports folder")?;
    if !m.is_file() || m.nlink() != 1 || m.len() > MAX_BUNDLE { return Err("That bundle cannot be read (not a plain file, linked, or over 24 MB)".into()); }
    let mut text = String::new();
    std::fs::OpenOptions::new().read(true).custom_flags(libc::O_NOFOLLOW).open(&path).and_then(|f| f.take(MAX_BUNDLE).read_to_string(&mut text)).map_err(|_| "Cannot read that bundle")?;
    parse(&text)
}
/// The digest is checked over the payload as written in the file, before it is read into the current preferences.
/// Reading first would fill in fields added since the bundle was made (with their defaults) and change the bytes, so a
/// valid bundle from an earlier version would fail the check.
fn parse(text: &str) -> Result<Bundle, String> {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Raw<'a> { format: u32, app: String, payload_sha256: String, #[serde(borrow)] payload: &'a serde_json::value::RawValue }
    let raw: Raw = serde_json::from_str(text).map_err(|_| "That file is not a valid agentVIEW bundle")?;
    if raw.format != FORMAT { return Err("This bundle was made by a different format version".into()); }
    if hex(&compact(raw.payload.get())) != raw.payload_sha256 { return Err("The bundle's integrity check failed; it was changed or damaged".into()); }
    let mut payload: Payload = serde_json::from_str(raw.payload.get()).map_err(|_| "That file is not a valid agentVIEW bundle")?;
    if payload.pages.len() > MAX_PAGES || payload.pages.iter().any(|p| p.body.len() > MAX_BODY) { return Err("The bundle exceeds the notes limits".into()); }
    payload.settings.migrate();
    payload.settings.validate().map_err(|e| format!("The bundle's preferences are invalid: {e}"))?;
    Ok(Bundle { format: raw.format, app: raw.app, payload_sha256: raw.payload_sha256, payload })
}
/// The export hashes the compact encoding and writes the file indented. Dropping the whitespace between tokens of the
/// (already valid) JSON text gives back exactly the bytes that were hashed; whitespace inside strings is kept.
fn compact(json: &str) -> Vec<u8> {
    let (mut out, mut in_string, mut escaped) = (Vec::with_capacity(json.len()), false, false);
    for &b in json.as_bytes() {
        if in_string {
            if escaped { escaped = false; } else if b == b'\\' { escaped = true; } else if b == b'"' { in_string = false; }
        } else if matches!(b, b' ' | b'\n' | b'\r' | b'\t') { continue; } else if b == b'"' { in_string = true; }
        out.push(b);
    }
    out
}
/// The preferences an import applies: the bundle's, except that "Resume sessions when the app starts" stays as it is
/// now. That setting starts CLI processes on the next launch, so only the person can turn it on, never a file.
fn imported_settings(bundle: &AppSettings, current: &AppSettings) -> AppSettings {
    // Machine paths belong to this computer: a bundle never carries them and an import keeps the ones set here.
    AppSettings { resume_on_start: current.resume_on_start, machine_disks: current.machine_disks.clone(), machine_lock_dir: current.machine_lock_dir.clone(), ..bundle.clone() }
}
/// The current value when the bundle carries a different one (the preview says it is kept), otherwise None.
fn resume_kept(bundle: &AppSettings, current: &AppSettings) -> Option<bool> {
    (bundle.resume_on_start != current.resume_on_start).then_some(current.resume_on_start)
}

/// The file an export writes: the payload with its digest, indented. Machine paths are cleared and their keys left out.
fn export_bytes(settings: AppSettings, pages: Vec<Page>) -> Result<Vec<u8>, String> {
    let payload = Payload { settings: AppSettings { machine_disks: Vec::new(), machine_lock_dir: String::new(), ..settings }, pages };
    let bundle = Bundle { format: FORMAT, app: env!("CARGO_PKG_VERSION").into(), payload_sha256: digest(&payload)?, payload };
    serde_json::to_vec_pretty(&bundle).map_err(|_| "Cannot encode the bundle".to_string())
}

#[tauri::command]
pub fn bundle_export(window: tauri::WebviewWindow, state: tauri::State<super::WorkspaceState>) -> Result<BundleFile, String> {
    let (settings, notes) = super::with_store(&window, &state, |s| {
        let settings = s.settings_snapshot()?.settings;
        let mut pages = Vec::new();
        for m in s.notes_list("")? { let n: Note = s.note_get(m.id)?; pages.push(Page { shelf: n.shelf, title: n.title, body: n.body }); }
        Ok((settings, pages))
    })?;
    let bytes = export_bytes(settings, notes)?;
    if bytes.len() as u64 > MAX_BUNDLE { return Err("The bundle would exceed 24 MB".into()); }
    let nonce = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_err(|_| "Clock unavailable")?.as_secs();
    let name = format!("agentview-bundle-{nonce}-{}.json", std::process::id());
    let mut f = std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(dir()?.join(&name)).map_err(|_| "Cannot create the bundle")?;
    f.write_all(&bytes).and_then(|_| f.sync_all()).map_err(|_| "Cannot finish the bundle")?;
    Ok(BundleFile { name, size: bytes.len() as u64 })
}

#[tauri::command]
pub fn bundle_list(window: tauri::WebviewWindow) -> Result<Vec<BundleFile>, String> {
    super::authorized(&window)?;
    let mut out = Vec::new();
    for e in std::fs::read_dir(dir()?).map_err(|_| "Cannot list the exports folder")?.flatten().take(500) {
        let name = e.file_name().to_string_lossy().into_owned();
        if !valid_name(&name) { continue; }
        if let Ok(m) = e.metadata() { if m.is_file() { out.push(BundleFile { name, size: m.len() }); } }
    }
    out.sort_by(|a, b| b.name.cmp(&a.name));
    Ok(out)
}

#[tauri::command]
pub fn bundle_preview(window: tauri::WebviewWindow, state: tauri::State<super::WorkspaceState>, name: String) -> Result<BundleSummary, String> {
    super::authorized(&window)?;
    let b = read(&name)?;
    let current = super::with_store(&window, &state, |s| Ok(s.settings_snapshot()?.settings))?;
    let resume_on_start_kept = resume_kept(&b.payload.settings, &current);
    let shelves = b.payload.pages.iter().map(|p| p.shelf.to_lowercase()).collect::<std::collections::BTreeSet<_>>().len();
    Ok(BundleSummary { name, app_version: b.app, pages: b.payload.pages.len(), shelves, settings_included: true, theme: b.payload.settings.theme, resume_on_start_kept })
}

/// Pages are always added as new pages (a title clash gets " (imported)"); nothing existing is overwritten or deleted.
/// Preferences replace the current ones only when asked, through the normal validated save, and keep the current
/// "Resume sessions when the app starts" whatever the bundle says.
#[tauri::command]
pub fn bundle_import(window: tauri::WebviewWindow, state: tauri::State<super::WorkspaceState>, name: String, include_settings: bool) -> Result<ImportResult, String> {
    super::authorized(&window)?;
    let b = read(&name)?;
    let close = tauri::Manager::state::<super::background::CloseBehavior>(&window);
    super::with_store(&window, &state, |s| import_into(s, &b.payload, include_settings, &close))
}

/// The import itself, inside the store lock. Imported settings are published to the in-memory close preference
/// after the save commits, under the same lock.
fn import_into(s: &mut agent_app_workspace::Store, payload: &Payload, include_settings: bool, close: &super::background::CloseBehavior) -> Result<ImportResult, String> {
    let existing = s.notes_list("")?;
    if existing.len() + payload.pages.len() > MAX_PAGES { return Err("Importing would exceed the 2000-page notes limit".into()); }
    let (mut added, mut renamed) = (0, 0);
    for p in &payload.pages {
        let clash = existing.iter().any(|m| m.shelf.eq_ignore_ascii_case(&p.shelf) && m.title.eq_ignore_ascii_case(&p.title));
        let title = if clash { renamed += 1; format!("{} (imported)", p.title.chars().take(100).collect::<String>()) } else { p.title.clone() };
        s.note_save(None, &p.shelf, &title, &p.body, None)?;
        added += 1;
    }
    let mut applied = false;
    if include_settings {
        let now = s.settings_snapshot()?;
        let saved = s.settings_save(now.revision, imported_settings(&payload.settings, &now.settings))?;
        close.remember(&saved.settings);
        applied = true;
    }
    Ok(ImportResult { pages_added: added, pages_renamed: renamed, settings_applied: applied })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn import_keeps_the_current_resume_on_start() {
        let current = AppSettings { resume_on_start: false, ..AppSettings::default() };
        let bundle = AppSettings { resume_on_start: true, theme: "light".into(), ..AppSettings::default() };
        let applied = imported_settings(&bundle, &current);
        assert!(!applied.resume_on_start, "a bundle with the setting on never turns it on");
        assert_eq!(applied.theme, "light", "the other preferences come from the bundle");
        assert_eq!(resume_kept(&bundle, &current), Some(false), "the preview says it is kept as off");
        let on = AppSettings { resume_on_start: true, ..AppSettings::default() };
        assert!(imported_settings(&current, &on).resume_on_start, "nor does a bundle with it off turn it off");
        assert_eq!(resume_kept(&bundle, &on), None, "same value: nothing to say");
    }
    #[test]
    fn import_keeps_this_computers_machine_paths() {
        let here = AppSettings { machine_disks: vec!["/srv".into()], machine_lock_dir: "/run/locks".into(), ..AppSettings::default() };
        let bundle = AppSettings { machine_disks: vec!["/elsewhere".into()], machine_lock_dir: "/elsewhere/locks".into(), ..AppSettings::default() };
        let applied = imported_settings(&bundle, &here);
        assert_eq!((applied.machine_disks, applied.machine_lock_dir), (here.machine_disks, here.machine_lock_dir));
    }

    #[test]
    fn an_exported_bundle_has_no_machine_keys_and_reads_back() {
        let here = AppSettings { theme: "light".into(), machine_disks: vec!["/srv/private".into()], machine_lock_dir: "/run/private-locks".into(), ..AppSettings::default() };
        let bytes = export_bytes(here, vec![Page { shelf: "Inbox".into(), title: "t".into(), body: "b".into() }]).unwrap();
        let text = String::from_utf8(bytes).unwrap();
        assert!(!text.contains("machine_") && !text.contains("/srv/private") && !text.contains("private-locks"), "{text}");
        // The settings keys are exactly those of the record before Machine existed: every current key but the two.
        let v: serde_json::Value = serde_json::from_str(&text).unwrap();
        let keys: std::collections::BTreeSet<String> = v["payload"]["settings"].as_object().unwrap().keys().cloned().collect();
        let mut before: std::collections::BTreeSet<String> = serde_json::to_value(AppSettings::default()).unwrap().as_object().unwrap().keys().cloned().collect();
        for k in MACHINE_KEYS { assert!(before.remove(k), "{k} is a current settings key"); }
        assert_eq!(keys, before);
        let b = parse(&text).expect("the new export reads back, digest included");
        assert_eq!((b.payload.settings.theme.as_str(), b.payload.settings.machine_disks.len(), b.payload.settings.machine_lock_dir.as_str()), ("light", 0, ""));
    }

    /// A bundle written by the version before `resume_on_start` existed: the same export code, with the settings record
    /// of that version (the current one without the new field), hashed and indented as the export does.
    fn bundle_without_resume_on_start(theme: &str) -> String {
        let payload = Payload { settings: AppSettings { theme: theme.into(), ..AppSettings::default() }, pages: vec![Page { shelf: "Inbox".into(), title: "Old page".into(), body: "line one\n  indented \"quoted\" line".into() }] };
        let compact = serde_json::to_string(&payload).unwrap();
        let field = ",\"resume_on_start\":false";
        assert_eq!(compact.matches(field).count(), 1);
        let old = compact.replacen(field, "", 1);
        let bundle = Bundle { format: FORMAT, app: "0.1.0".into(), payload_sha256: hex(old.as_bytes()), payload };
        let pretty = serde_json::to_string_pretty(&bundle).unwrap();
        let line = pretty.lines().find(|l| l.trim() == "\"resume_on_start\": false,").unwrap().to_string() + "\n";
        let text = pretty.replacen(&line, "", 1);
        assert!(!text.contains("resume_on_start"));
        text
    }

    /// An import with settings publishes the imported close preference, so the next close does not need the store.
    #[test]
    fn import_with_settings_publishes_the_close_preference() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = agent_app_workspace::Store::open(&dir.path().join("workspace.sqlite3")).unwrap();
        let close = crate::background::CloseBehavior::default();
        let payload = Payload { settings: AppSettings { close_behavior: "background".into(), ..AppSettings::default() }, pages: vec![] };
        import_into(&mut store, &payload, false, &close).unwrap();
        assert_eq!(close.get(), None, "pages only: the preference is untouched");
        assert!(import_into(&mut store, &payload, true, &close).unwrap().settings_applied);
        assert_eq!(close.get(), Some(true), "the imported preference is published");
        assert_eq!(store.settings_snapshot().unwrap().settings.close_behavior, "background");
    }

    #[test]
    fn a_bundle_made_before_resume_on_start_existed_passes_the_check() {
        let text = bundle_without_resume_on_start("light");
        let b = parse(&text).expect("a valid older bundle is accepted");
        assert_eq!(b.payload.settings.theme, "light");
        assert!(!b.payload.settings.resume_on_start, "the missing field reads as off");
        assert_eq!(b.payload.pages[0].body, "line one\n  indented \"quoted\" line", "whitespace inside strings is kept");
        assert_ne!(digest(&b.payload).unwrap(), b.payload_sha256, "hashing the payload after reading it would have refused this bundle");
    }

    #[test]
    fn the_check_still_refuses_a_changed_bundle_and_accepts_a_current_one() {
        let changed = bundle_without_resume_on_start("light").replacen("\"light\"", "\"dark\"", 1);
        assert!(parse(&changed).err().unwrap().contains("integrity check failed"));
        let inside = bundle_without_resume_on_start("light").replacen("line one\\n  indented", "line one\\n indented", 1);
        assert!(parse(&inside).err().unwrap().contains("integrity check failed"), "whitespace inside a string counts");
        let payload = Payload { settings: AppSettings { resume_on_start: true, ..AppSettings::default() }, pages: vec![] };
        let current = Bundle { format: FORMAT, app: "0.1.0".into(), payload_sha256: digest(&payload).unwrap(), payload };
        let b = parse(&serde_json::to_string_pretty(&current).unwrap()).expect("a current export is accepted");
        assert!(b.payload.settings.resume_on_start);
        let other = serde_json::to_string_pretty(&Bundle { format: 2, ..current }).unwrap();
        assert!(parse(&other).err().unwrap().contains("different format version"));
    }
}
