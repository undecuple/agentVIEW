//! Read-only views of Claude Code's own settings and its skills, commands and agents. Fixed locations only
//! (the Claude config folder: settings.json, settings.local.json, skills/, commands/, agents/). Nothing is written.
//! Environment variable VALUES, hook arguments, helper commands and tokens are never returned: env shows names only,
//! hook and status-line commands show the program's file name, permission rules and descriptions pass the token redaction.
use agent_app_core::{policy, Config};
use serde::Serialize;
use serde_json::Value;
use std::io::Read;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;

const FILE_CAP: u64 = 1024 * 1024;
const HEAD_CAP: u64 = 4096;

/// Whether `root()` comes from CLAUDE_CONFIG_DIR (an absolute path) rather than `~/.claude`.
fn root_from_env() -> bool {
    #[cfg(feature = "workspace-e2e")]
    if std::env::var_os("AGENT_APP_TEST_CLAUDE_DIR").is_some() { return false; }
    std::env::var_os("CLAUDE_CONFIG_DIR").is_some_and(|p| Path::new(&p).is_absolute())
}
pub(crate) fn root() -> Option<PathBuf> {
    #[cfg(feature = "workspace-e2e")]
    if let Some(p) = std::env::var_os("AGENT_APP_TEST_CLAUDE_DIR") { return Some(PathBuf::from(p)); }
    std::env::var_os("CLAUDE_CONFIG_DIR").map(PathBuf::from).filter(|p| p.is_absolute())
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".claude")))
}
fn short(s: &str, n: usize) -> String { policy::redact(&s.chars().filter(|c| !c.is_control()).take(n).collect::<String>()) }

pub(crate) fn read_head(path: &Path, cap: u64) -> Option<String> {
    let f = std::fs::OpenOptions::new().read(true).custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK).open(path).ok().or_else(|| {
        // A symlinked entry (for example one managed by home-manager) is allowed when it resolves to a plain file.
        let real = std::fs::canonicalize(path).ok()?; if !real.is_file() { return None; }
        std::fs::OpenOptions::new().read(true).custom_flags(libc::O_NONBLOCK).open(real).ok() })?;
    if !f.metadata().ok()?.is_file() { return None; }
    let mut s = String::new(); f.take(cap).read_to_string(&mut s).ok()?; Some(s)
}

// ---------- settings ----------
#[derive(Serialize, Default, Debug, PartialEq)]
pub struct Rule { source: String, text: String }
#[derive(Serialize, Default, Debug, PartialEq)]
pub struct HookRow { source: String, event: String, matcher: String, kind: String, program: String, marker: &'static str, matched: bool }

/// Evidence only: the first agentVIEW log file name the command mentions anywhere ("" when none). It marks a hook as related to an
/// integration (shown as partial) but never makes it installed; `classify` takes the integration of a match from the parsed destination.
pub fn marker(command: &str) -> &'static str {
    const MARKERS: [(&str, &str); 3] = [("claude-notify.jsonl", "signals"), ("claude-files.jsonl", "files"), ("claude-tasks.jsonl", "tasks")];
    MARKERS.iter().find(|(file, _)| command.contains(file)).map(|(_, m)| *m).unwrap_or("")
}

/// The app's own log file per integration, so a hook counts as installed only when it appends exactly there. None when unknown.
#[derive(Default, Debug)]
pub struct Dests { pub signals: Option<String>, pub files: Option<String>, pub tasks: Option<String> }
impl Dests {
    fn current() -> Self {
        let s = |r: Result<PathBuf, String>| r.ok().map(|p| p.to_string_lossy().into_owned());
        Dests { signals: s(super::hooksignal::file()), files: s(super::filesaccess::file()), tasks: s(super::tasks::file()) }
    }
}

/// (jq filter, destination) when the whole command has one of the two shapes agentVIEW has generated: the current one, which
/// skips a symlinked log, `f="<file>"; [ -L "$f" ] || jq -c '<filter>' >> "$f"`, and the earlier `jq -c '<filter>' >> "<file>"`
/// (the file may also stand unquoted when it has no shell character). Anything else (extra shell text, a pipe, another
/// redirection) is None.
pub fn parse_hook(command: &str) -> Option<(&str, &str)> {
    let c = command.trim();
    if let Some(rest) = c.strip_prefix("f=\"") {
        let (dest, rest) = rest.split_once('"')?;
        let (filter, tail) = rest.strip_prefix("; [ -L \"$f\" ] || jq -c '")?.split_once('\'')?;
        return (tail.trim() == ">> \"$f\"" && !dest.is_empty()).then_some((filter, dest));
    }
    let (filter, tail) = c.strip_prefix("jq -c '")?.split_once('\'')?;
    let target = tail.trim().strip_prefix(">>")?.trim();
    let dest = match target.strip_prefix('"') { Some(t) => t.strip_suffix('"')?, None => target };
    let plain = !dest.is_empty() && !dest.contains(|ch: char| ch.is_whitespace() || ch.is_control() || "\"'`$\\;&|<>()".contains(ch));
    plain.then_some((filter, dest))
}

/// The filter agentVIEW generates for integration `mark` on `event`, with whether `matcher` covers what its snippet covers.
fn expected(mark: &str, event: &str, matcher: &str) -> Option<(&'static str, bool)> {
    let any = matcher.is_empty() || matcher == "*";
    match (mark, event) {
        ("signals", "Notification") => Some((super::hooksignal::NOTIFY_FILTER, any)),
        ("files", "PostToolUse") => Some((super::filesaccess::HOOK_FILTER,
            any || super::filesaccess::TOOLS.iter().all(|t| matcher.split('|').any(|m| m.trim() == *t)))),
        ("tasks", "UserPromptSubmit") => Some((super::tasks::START_FILTER, any)),
        ("tasks", "Stop") => Some((super::tasks::END_FILTER, any)),
        _ => None,
    }
}

/// (integration, installed) for one hook. Installed: a command hook on the expected event, with a matcher that covers the snippet's,
/// whose command parses to exactly the filter agentVIEW generates and appends to that integration's own log file. The integration of
/// such a hook comes from the parsed destination; a hook that does not parse to an app log file is only marked by a file name it
/// mentions (evidence for "partial"), never installed.
pub fn classify(event: &str, matcher: &str, kind: &str, command: &str, d: &Dests) -> (&'static str, bool) {
    let parsed = parse_hook(command);
    let by_dest = parsed.and_then(|(_, dest)| [("signals", &d.signals), ("files", &d.files), ("tasks", &d.tasks)].into_iter()
        .find(|(_, want)| want.as_deref() == Some(dest)).map(|(m, _)| m));
    let Some(mark) = by_dest else { return (marker(command), false) };
    let ok = kind == "command" && parsed.is_some_and(|(filter, _)| expected(mark, event, matcher).is_some_and(|(want, cover)| cover && filter == want));
    (mark, ok)
}

#[derive(Serialize, Default, Debug, PartialEq)]
pub struct FileInfo { name: String, found: bool, valid: bool, size: u64, refused: &'static str }
#[derive(Serialize, Default, Debug, PartialEq)]
pub struct SettingsView {
    files: Vec<FileInfo>, allow: Vec<Rule>, deny: Vec<Rule>, ask: Vec<Rule>, default_mode: Option<String>, hooks: Vec<HookRow>,
    env_names: Vec<String>, model: Option<String>, plugins: Vec<String>, status_line: Option<String>, helpers_set: Vec<&'static str>, note: &'static str,
    /// True when the folder comes from CLAUDE_CONFIG_DIR, so the page can name `$CLAUDE_CONFIG_DIR/settings.json` instead of `~/.claude/settings.json`.
    root_from_env: bool,
}

fn rules(src: &str, v: Option<&Value>, out: &mut Vec<Rule>) {
    for r in v.and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).take(300) { if out.len() < 600 { out.push(Rule { source: src.into(), text: short(r, 200) }); } }
}
/// Folds one settings file into the view. Pure, so it can be tested.
pub fn fold(src: &str, v: &Value, d: &Dests, out: &mut SettingsView) {
    let p = v.get("permissions");
    rules(src, p.and_then(|p| p.get("allow")), &mut out.allow);
    rules(src, p.and_then(|p| p.get("deny")), &mut out.deny);
    rules(src, p.and_then(|p| p.get("ask")), &mut out.ask);
    if let Some(m) = p.and_then(|p| p.get("defaultMode")).and_then(Value::as_str) { out.default_mode = Some(short(m, 30)); }
    if let Some(h) = v.get("hooks").and_then(Value::as_object) {
        for (event, groups) in h.iter().take(40) {
            for g in groups.as_array().into_iter().flatten().take(50) {
                let raw_matcher = g.get("matcher").and_then(Value::as_str).unwrap_or("");
                let matcher = short(raw_matcher, 60);
                for hk in g.get("hooks").and_then(Value::as_array).into_iter().flatten().take(20) {
                    let raw_kind = hk.get("type").and_then(Value::as_str).unwrap_or("command");
                    let kind = short(raw_kind, 20);
                    let command = hk.get("command").and_then(Value::as_str);
                    let program = command.map(super::claude_config::base).unwrap_or_default();
                    let (mark, matched) = command.map(|c| classify(event, raw_matcher, raw_kind, c, d)).unwrap_or(("", false));
                    if out.hooks.len() < 300 { out.hooks.push(HookRow { source: src.into(), event: short(event, 40), matcher: matcher.clone(), kind, program, marker: mark, matched }); }
                }
            }
        }
    }
    if let Some(e) = v.get("env").and_then(Value::as_object) { for k in e.keys().take(200) { let n = short(k, 60); if !out.env_names.contains(&n) { out.env_names.push(n); } } }
    if let Some(m) = v.get("model").and_then(Value::as_str) { out.model = Some(short(m, 60)); }
    if let Some(pl) = v.get("enabledPlugins").and_then(Value::as_object) { for (k, on) in pl.iter().take(100) { if on.as_bool() != Some(false) { let n = short(k, 80); if !out.plugins.contains(&n) { out.plugins.push(n); } } } }
    if let Some(c) = v.get("statusLine").and_then(|s| s.get("command")).and_then(Value::as_str) { out.status_line = Some(super::claude_config::base(c)); }
    if v.get("apiKeyHelper").is_some() && !out.helpers_set.contains(&"apiKeyHelper") { out.helpers_set.push("apiKeyHelper"); }
    if v.get("awsAuthRefresh").is_some() && !out.helpers_set.contains(&"awsAuthRefresh") { out.helpers_set.push("awsAuthRefresh"); }
}

/// One settings file `name` in the Claude config folder `root`, for reading only: opened relative to the (resolved) folder with
/// openat2 so no symbolic link is followed (a symlinked settings file is refused, not resolved), non-blocking so a FIFO can never hang
/// the read; then, on the open descriptor, it must be a regular file owned by this user and at most 1 MB. Ok(None): there is no such
/// file. Err: a one-line reason the page shows next to the file name. Kernels without openat2 get the same checks via O_NOFOLLOW.
pub(crate) fn read_settings(root: &Path, name: &str) -> Result<Option<(String, u64)>, &'static str> {
    let Ok(dir) = std::fs::canonicalize(root) else { return Ok(None) };
    let opened = match agent_app_core::sys::open_beneath(&dir, Path::new(name)) {
        Err(e) if e.raw_os_error() == Some(libc::ENOSYS) =>
            std::fs::OpenOptions::new().read(true).custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC).open(dir.join(name)),
        r => r,
    };
    let f = match opened {
        Ok(f) => f,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) if e.raw_os_error() == Some(libc::ELOOP) => return Err("a symbolic link, not followed"),
        Err(_) => return Err("could not be opened"),
    };
    let m = f.metadata().map_err(|_| "could not be opened")?;
    if !m.is_file() { return Err("not a regular file"); }
    if std::os::unix::fs::MetadataExt::uid(&m) != agent_app_core::sys::euid() { return Err("not owned by you"); }
    if m.len() > FILE_CAP { return Err("larger than 1 MB"); }
    let mut s = String::new();
    f.take(FILE_CAP).read_to_string(&mut s).map_err(|_| "not UTF-8 text")?;
    Ok(Some((s, m.len())))
}

/// Settings with `integration` true is what Claude config › Integration needs and nothing more: per hook that relates to an
/// agentVIEW log file, the fixed event name, source, integration and installed flag (never program, matcher or any command text),
/// plus the file states. Otherwise the Settings tab's structure view.
#[tauri::command]
pub fn claude_settings_view(window: tauri::WebviewWindow, integration: Option<bool>) -> Result<SettingsView, String> {
    super::authorized(&window)?;
    let mut out = SettingsView { note: "Read-only. Environment values, hook arguments, helper commands and tokens are never shown: env lists names only and hooks show the program name.", ..Default::default() };
    let Some(root) = root() else { return Err("Home folder unknown".into()) };
    out.root_from_env = root_from_env();
    let dests = Dests::current();
    for (name, label) in [("settings.json", "user"), ("settings.local.json", "local")] {
        let mut info = FileInfo { name: name.into(), ..Default::default() };
        match read_settings(&root, name) {
            Ok(None) => {}
            Ok(Some((text, size))) => {
                info.found = true; info.size = size;
                if let Ok(v) = serde_json::from_str::<Value>(&text) { info.valid = true; fold(label, &v, &dests, &mut out); }
            }
            Err(why) => { info.found = true; info.refused = why; }
        }
        out.files.push(info);
    }
    out.env_names.sort(); out.plugins.sort();
    if integration == Some(true) { return Ok(integration_view(out)); }
    Ok(out)
}

/// Only fixed strings and flags: hooks without an integration marker are dropped, event names outside the four the snippets use
/// become "other", program and matcher are emptied, and rules, env names, model, plugins and the status line are not carried over.
pub fn integration_view(v: SettingsView) -> SettingsView {
    const EVENTS: [&str; 4] = ["Notification", "PostToolUse", "UserPromptSubmit", "Stop"];
    let hooks = v.hooks.into_iter().filter(|h| !h.marker.is_empty()).map(|h| HookRow {
        source: if h.source == "local" { "local" } else { "user" }.into(),
        event: EVENTS.iter().find(|e| **e == h.event).copied().unwrap_or("other").into(),
        matcher: String::new(), kind: String::new(), program: String::new(), marker: h.marker, matched: h.matched }).collect();
    SettingsView { files: v.files, hooks, root_from_env: v.root_from_env, note: "Integration view: fixed names and flags only.", ..Default::default() }
}

// ---------- skills, commands, agents ----------
#[derive(Serialize, Debug, PartialEq)]
pub struct Entry { kind: &'static str, name: String, description: String, extra: String }

/// `key: value` lines of a leading `---` block. A block scalar (`>` or `|`) takes its first indented line.
pub fn frontmatter(text: &str) -> Vec<(String, String)> {
    let mut lines = text.lines();
    if lines.next().map(str::trim) != Some("---") { return vec![]; }
    let mut out: Vec<(String, String)> = Vec::new();
    let mut pending: Option<String> = None;
    for l in lines {
        if l.trim() == "---" { break; }
        if let Some(k) = pending.take() { let v = l.trim(); if !v.is_empty() { out.push((k, v.to_string())); continue; } }
        let Some((k, v)) = l.split_once(':') else { continue };
        if k.starts_with(' ') || k.is_empty() { continue; }
        let v = v.trim().trim_matches(|c| c == '"' || c == '\'');
        if matches!(v, ">" | "|" | ">-" | "|-") { pending = Some(k.trim().to_string()); } else { out.push((k.trim().to_string(), v.to_string())); }
    }
    out
}
fn field(fm: &[(String, String)], key: &str) -> String { fm.iter().find(|(k, _)| k == key).map(|(_, v)| v.clone()).unwrap_or_default() }
fn first_body_line(text: &str) -> String {
    let body = if text.starts_with("---") { text.splitn(3, "---").nth(2).unwrap_or("") } else { text };
    body.lines().map(|l| l.trim().trim_start_matches('#').trim()).find(|l| !l.is_empty()).unwrap_or("").to_string()
}
pub(crate) fn ok_name(n: &str) -> bool { !n.is_empty() && n.len() <= 80 && n.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b':')) }

fn scan(dir: &Path, kind: &'static str, cfg: &Config, out: &mut Vec<Entry>) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    let mut entries: Vec<_> = rd.flatten().take(400).collect();
    entries.sort_by_key(|e| e.file_name());
    for e in entries {
        if out.len() >= 600 { return; }
        let fname = e.file_name().to_string_lossy().into_owned();
        let path = e.path();
        let real = std::fs::canonicalize(&path).unwrap_or(path.clone());
        if super::gitview::denied_name(&real.to_string_lossy(), cfg) { continue; }
        let (name, file) = if kind == "skill" {
            if !real.is_dir() { continue; }
            (fname.clone(), path.join("SKILL.md"))
        } else if real.is_dir() {
            // one level of namespace folders: commands/ns/name.md becomes ns:name
            let Ok(sub) = std::fs::read_dir(&path) else { continue };
            for s in sub.flatten().take(100) {
                let sn = s.file_name().to_string_lossy().into_owned();
                if let Some(stem) = sn.strip_suffix(".md").filter(|st| ok_name(st) && ok_name(&fname)) {
                    if out.len() < 600 { if let Some(t) = read_head(&s.path(), HEAD_CAP) { out.push(entry(kind, format!("{fname}:{stem}"), &t)); } }
                }
            }
            continue;
        } else {
            match fname.strip_suffix(".md") { Some(stem) => (stem.to_string(), path.clone()), None => continue }
        };
        if !ok_name(&name) { continue; }
        if let Some(t) = read_head(&file, HEAD_CAP) { out.push(entry(kind, name, &t)); }
    }
}
fn entry(kind: &'static str, name: String, text: &str) -> Entry {
    let fm = frontmatter(text);
    let d = field(&fm, "description");
    let d = if d.is_empty() { first_body_line(text) } else { d };
    let description = short(&d, 200);
    let extra = if kind == "agent" { [("model", field(&fm, "model")), ("tools", field(&fm, "tools"))].iter().filter(|(_, v)| !v.is_empty()).map(|(k, v)| format!("{k}: {}", short(v, 80))).collect::<Vec<_>>().join(" · ") } else { String::new() };
    Entry { kind, name, description, extra }
}

#[tauri::command]
pub fn claude_inventory(window: tauri::WebviewWindow, cfg: tauri::State<Arc<Config>>) -> Result<Vec<Entry>, String> {
    super::authorized(&window)?;
    let cfg = super::docshare::viewer_config(&cfg); // allowlist.toml plus the folders shared on the Documents page
    let root = root().ok_or("Home folder unknown")?;
    let mut out = Vec::new();
    scan(&root.join("skills"), "skill", &cfg, &mut out);
    scan(&root.join("commands"), "command", &cfg, &mut out);
    scan(&root.join("agents"), "agent", &cfg, &mut out);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn settings_never_expose_values() {
        let tok = format!("Bearer {}{}", "abcdefghijkl", "mnopqrstuvwxyz012345"); // assembled at run time so no secret-shaped literal sits in the source
        let v = serde_json::json!({"permissions":{"allow":["Bash(git status)", format!("Bash(curl -H 'Authorization: {tok}' x)")],"deny":["Read(./.env)"],"defaultMode":"acceptEdits"},
          "hooks":{"Notification":[{"matcher":"permission_prompt","hooks":[{"type":"command","command":"/usr/bin/notify --token SECRET-ARG"}]}]},
          "env":{"API_TOKEN":"SECRET-VALUE","FOO":"bar"},"model":"opus","apiKeyHelper":"/bin/get-key SECRET-HELPER","statusLine":{"type":"command","command":"bash -c 'echo SECRET-STATUS'"},"enabledPlugins":{"a@b":true,"c@d":false}});
        let mut out = SettingsView::default(); fold("user", &v, &Dests::default(), &mut out);
        let all = serde_json::to_string(&out).unwrap();
        for s in ["SECRET-VALUE", "SECRET-ARG", "SECRET-HELPER", "SECRET-STATUS", "abcdefghijklmnopqrstuvwxyz012345"] { assert!(!all.contains(s), "{s} leaked"); }
        assert_eq!(out.env_names, vec!["API_TOKEN".to_string(), "FOO".to_string()]);
        assert_eq!((out.hooks[0].program.as_str(), out.hooks[0].matcher.as_str()), ("notify", "permission_prompt"));
        assert_eq!(out.helpers_set, vec!["apiKeyHelper"]); assert_eq!(out.plugins, vec!["a@b".to_string()]); assert_eq!(out.default_mode.as_deref(), Some("acceptEdits"));
        assert_eq!(out.allow.len(), 2); assert_eq!(out.deny.len(), 1);
    }
    #[test] fn frontmatter_and_fallbacks() {
        let t = "---\nname: x\ndescription: >\n  Does a thing well\n  more\nmodel: opus\n---\n# Heading\nBody";
        let fm = frontmatter(t); assert_eq!(field(&fm, "description"), "Does a thing well"); assert_eq!(field(&fm, "model"), "opus");
        assert_eq!(first_body_line("# Title line\nmore"), "Title line"); assert_eq!(first_body_line(t), "Heading");
        assert!(frontmatter("no block").is_empty());
        let e = entry("agent", "a".into(), "---\ndescription: \"Reviews code\"\ntools: Read, Grep\nmodel: sonnet\n---\n");
        assert_eq!((e.description.as_str(), e.extra.as_str()), ("Reviews code", "model: sonnet · tools: Read, Grep"));
    }
    // ----- finding 3: the Integration view and the program field carry no command text -----
    #[test] fn integration_view_has_fixed_fields_only() {
        let v = serde_json::json!({"permissions":{"allow":["Bash(SECRET-RULE)"]},"env":{"SECRET_ENV_NAME":"x"},"model":"SECRET-MODEL","hooks":{
          "Notification":[{"matcher":"SECRET-MATCHER","hooks":[{"type":"command","command":"jq -c '{t:1}' >> \"/d/signals/claude-notify.jsonl\" SECRET-ARG"}]}],
          "SECRET-EVENT":[{"hooks":[{"type":"command","command":"/usr/bin/x SECRET-EVENT-ARG claude-tasks.jsonl"}]}],
          "PostToolUse":[{"matcher":"Read|Edit","hooks":[{"type":"command","command":"jq -c . >> /d/signals/claude-files.jsonl"},{"type":"command","command":"/usr/bin/other SECRET-OTHER"}]}]}});
        let mut out = SettingsView::default(); fold("local", &v, &Dests::default(), &mut out);
        let iv = integration_view(out);
        let got: Vec<(&str, &str, &str)> = iv.hooks.iter().map(|h| (h.event.as_str(), h.marker, h.source.as_str())).collect();
        assert_eq!(got, vec![("Notification", "signals", "local"), ("PostToolUse", "files", "local"), ("other", "tasks", "local")]);
        assert!(iv.hooks.iter().all(|h| h.program.is_empty() && h.matcher.is_empty() && h.kind.is_empty()));
        let all = serde_json::to_string(&iv).unwrap();
        for s in ["SECRET", "jsonl", "/d/", "jq", "other", "Read|Edit"] { assert!(!all.replace("\"other\"", "").contains(s), "{s} in the integration view: {all}"); }
    }
    #[test] fn settings_program_is_a_literal_name_or_nothing() {
        let v = serde_json::json!({"hooks":{"Notification":[{"hooks":[
            {"type":"command","command":"./audit-hook>SECRET-LOG"}, {"type":"command","command":"/usr/local/bin/audit-hook --x SECRET"},
            {"type":"command","command":"KEY=SECRET hook"}, {"type":"command","command":"\"/opt/my hook\" SECRET"}]}]},
          "statusLine":{"type":"command","command":"cat>SECRET-STATUS"}});
        let mut out = SettingsView::default(); fold("user", &v, &Dests::default(), &mut out);
        assert_eq!(out.hooks.iter().map(|h| h.program.as_str()).collect::<Vec<_>>(), vec!["", "audit-hook", "", ""]);
        assert_eq!(out.status_line.as_deref(), Some(""));
        assert!(!serde_json::to_string(&out).unwrap().contains("SECRET"));
    }
    // ----- finding 4: installed = generated filter (or the earlier unguarded shape) appending to the integration's own file -----
    fn dests() -> Dests { Dests { signals: Some("/d/signals/claude-notify.jsonl".into()), files: Some("/d/signals/claude-files.jsonl".into()), tasks: Some("/d/signals/claude-tasks.jsonl".into()) } }
    #[test] fn generated_hooks_and_the_earlier_shape_are_installed() {
        let d = dests();
        let notify = super::super::hooksignal::hook_command(d.signals.as_deref().unwrap());
        let files = super::super::filesaccess::hook_command(d.files.as_deref().unwrap());
        let (start, end) = super::super::tasks::hook_commands(d.tasks.as_deref().unwrap());
        let all_tools = super::super::filesaccess::TOOLS.join("|");
        assert!(notify.starts_with("f=\"/d/signals/claude-notify.jsonl\"; [ -L \"$f\" ] || jq -c '"), "{notify}");
        assert_eq!(classify("Notification", "", "command", &notify, &d), ("signals", true));
        assert_eq!(classify("PostToolUse", &all_tools, "command", &files, &d), ("files", true));
        assert_eq!(classify("PostToolUse", "*", "command", &files, &d), ("files", true));
        assert_eq!(classify("UserPromptSubmit", "", "command", &start, &d), ("tasks", true));
        assert_eq!(classify("Stop", "", "command", &end, &d), ("tasks", true));
        // the earlier generated commands, verbatim as the previous version built them (no symlink guard): an explicitly supported variant
        let p = "/d/signals/claude-tasks.jsonl";
        let old_start = format!("jq -c '{{t:(now|floor),s:.session_id,c:.cwd,tp:.transcript_path,k:\"start\",m:(((.prompt // \"\")|split(\"\\n\")[0] // \"\")|.[0:200])}}' >> \"{p}\"");
        let old_end = format!("jq -c '{{t:(now|floor),s:.session_id,c:.cwd,tp:.transcript_path,k:\"end\"}}' >> \"{p}\"");
        let old_files = format!("jq -c '{{t:(now|floor),s:.session_id,c:.cwd,k:.tool_name,p:(.tool_input.file_path // .tool_input.notebook_path // \"\")}}' >> \"{}\"", d.files.as_deref().unwrap());
        assert_eq!(classify("UserPromptSubmit", "", "command", &old_start, &d), ("tasks", true));
        assert_eq!(classify("Stop", "", "command", &old_end, &d), ("tasks", true));
        assert_eq!(classify("PostToolUse", "", "command", &old_files.replace("\"/d/signals/claude-files.jsonl\"", "/d/signals/claude-files.jsonl"), &d), ("files", true), "unquoted file");
        // the integration comes from the destination, not from the first file name in the command
        let odd = Dests { files: Some("/d/claude-notify.jsonl.d/claude-files.jsonl".into()), ..dests() };
        let f2 = super::super::filesaccess::hook_command(odd.files.as_deref().unwrap());
        assert_eq!(marker(&f2), "signals");
        assert_eq!(classify("PostToolUse", "", "command", &f2, &odd), ("files", true));
    }
    #[test] fn a_file_name_alone_or_a_changed_filter_is_not_installed() {
        let d = dests();
        let files = super::super::filesaccess::hook_command(d.files.as_deref().unwrap());
        let (start, end) = super::super::tasks::hook_commands(d.tasks.as_deref().unwrap());
        let all_tools = super::super::filesaccess::TOOLS.join("|");
        let no_t = end.replace("t:(now|floor),", "");
        assert!(no_t != end);
        for (why, event, matcher, kind, cmd, mark) in [
            ("tasks end filter without t", "Stop", "", "command", no_t.clone(), "tasks"),
            ("tasks start filter without t", "UserPromptSubmit", "", "command", start.replace("t:(now|floor),", ""), "tasks"),
            ("legacy shape, filter without t", "Stop", "", "command", "jq -c '{s:.session_id,c:.cwd,k:\"end\"}' >> \"/d/signals/claude-tasks.jsonl\"".to_string(), "tasks"),
            ("filter with fewer fields", "PostToolUse", all_tools.as_str(), "command", "jq -c '{t:1,s:.session_id,k:.tool_name,p:.tool_input.file_path}' >> /d/signals/claude-files.jsonl".to_string(), "files"),
            ("jq -c .", "PostToolUse", all_tools.as_str(), "command", "jq -c . >> \"/d/signals/claude-files.jsonl\"".to_string(), "files"),
            ("comment", "PostToolUse", all_tools.as_str(), "command", "/usr/bin/other # claude-files.jsonl".to_string(), "files"),
            ("other folder", "PostToolUse", all_tools.as_str(), "command", files.replace("/d/signals/", "/elsewhere/"), "files"),
            ("extra shell", "PostToolUse", all_tools.as_str(), "command", format!("{files}; rm -f x"), "files"),
            ("piped first", "PostToolUse", all_tools.as_str(), "command", format!("tee /tmp/x | {files}"), "files"),
            ("second redirection", "PostToolUse", all_tools.as_str(), "command", format!("{files} 2>/tmp/x"), "files"),
            ("guard removed", "PostToolUse", all_tools.as_str(), "command", files.replace("[ -L \"$f\" ] || ", ""), "files"),
            ("narrow matcher", "PostToolUse", "Read|Edit", "command", files.clone(), "files"),
            ("wrong event", "PreToolUse", all_tools.as_str(), "command", files.clone(), "files"),
            ("not a command hook", "PostToolUse", all_tools.as_str(), "prompt", files.clone(), "files"),
            ("start filter on Stop", "Stop", "", "command", start.clone(), "tasks"),
            ("tasks filter into the files log", "Stop", "", "command", end.replace("claude-tasks", "claude-files"), "files"),
            ("narrow notification", "Notification", "permission_prompt", "command", super::super::hooksignal::hook_command(d.signals.as_deref().unwrap()), "signals"),
        ] { assert_eq!(classify(event, matcher, kind, &cmd, &d), (mark, false), "{why}"); }
        assert_eq!(classify("PostToolUse", &all_tools, "command", &files, &Dests::default()), ("files", false), "unknown log file never matches");
        assert_eq!(classify("Stop", "", "command", "/usr/bin/x", &d), ("", false));
        // fold: one hook of the snippet's shape and one that only names the file
        let v = serde_json::json!({"hooks":{"PostToolUse":[{"matcher": all_tools, "hooks":[{"type":"command","command": files},{"type":"command","command":"echo claude-files.jsonl"}]}],
            "Stop":[{"hooks":[{"type":"command","command": no_t}]}]}});
        let mut out = SettingsView::default(); fold("user", &v, &d, &mut out);
        assert_eq!(out.hooks.iter().map(|h| (h.marker, h.matched)).collect::<Vec<_>>(), vec![("files", true), ("files", false), ("tasks", false)]);
    }
    // ----- finding 1: the settings reader never follows a link, never blocks, reads only regular files -----
    #[test] fn settings_reader_never_blocks_on_a_fifo() {
        // A FIFO with no writer: the read must return at once (a blocking open would hang; the thread bounds the test).
        let dir = tempfile::tempdir().unwrap();
        let fifo = std::ffi::CString::new(dir.path().join("settings.json").into_os_string().into_encoded_bytes()).unwrap();
        assert_eq!(unsafe { libc::mkfifo(fifo.as_ptr(), 0o600) }, 0);
        let r = dir.path().to_path_buf();
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || { let _ = tx.send(read_settings(&r, "settings.json")); });
        assert_eq!(rx.recv_timeout(std::time::Duration::from_secs(5)).expect("reading a FIFO blocked"), Err("not a regular file"));
    }
    #[test] fn settings_reader_refuses_links_and_folders() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        std::fs::write(root.join("settings.json"), br#"{"model":"x"}"#).unwrap();
        let outside = tempfile::tempdir().unwrap();
        std::fs::write(outside.path().join("shared.json"), br#"{"permissions":{"allow":["Bash(SECRET-SHARED)"]}}"#).unwrap();
        std::os::unix::fs::symlink(outside.path().join("shared.json"), root.join("settings.local.json")).unwrap();
        assert_eq!(read_settings(root, "settings.json"), Ok(Some((r#"{"model":"x"}"#.to_string(), 13))));
        assert_eq!(read_settings(root, "settings.local.json"), Err("a symbolic link, not followed"));
        assert_eq!(read_settings(root, "missing.json"), Ok(None));
        std::fs::create_dir(root.join("dir.json")).unwrap();
        assert_eq!(read_settings(root, "dir.json"), Err("not a regular file"));
        std::fs::write(root.join("big.json"), vec![b' '; FILE_CAP as usize + 1]).unwrap();
        assert_eq!(read_settings(root, "big.json"), Err("larger than 1 MB"));
        // a link to a folder or a dangling link is refused the same way
        std::os::unix::fs::symlink(outside.path(), root.join("dirlink.json")).unwrap();
        std::os::unix::fs::symlink(root.join("nowhere"), root.join("dangling.json")).unwrap();
        assert_eq!(read_settings(root, "dirlink.json"), Err("a symbolic link, not followed"));
        assert_eq!(read_settings(root, "dangling.json"), Err("a symbolic link, not followed"));
        // a symlinked config folder itself is still read (the folder is resolved; only the file must not be a link)
        let link_root = outside.path().join("claude-link");
        std::os::unix::fs::symlink(root, &link_root).unwrap();
        assert!(matches!(read_settings(&link_root, "settings.json"), Ok(Some(_))));
        assert_eq!(read_settings(&link_root, "settings.local.json"), Err("a symbolic link, not followed"));
    }
    #[test] fn names_are_checked() { assert!(ok_name("my-skill_1") && ok_name("ns:cmd") && !ok_name("../x") && !ok_name("a b") && !ok_name("")); }
}
