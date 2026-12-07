# Runtime flows

Sequence diagrams of the main paths. "Shell" is `src-tauri`. Every command is scoped by the workspace capability and checks that the caller is the workspace window, directly or through a helper (see [COMMANDS.md](COMMANDS.md)).

## 1. App start

```mermaid
sequenceDiagram
  participant M as main()
  participant C as core::Config
  participant S as workspace::Store
  participant W as workspace window
  M->>C: load allowlist.toml if present (a missing file is normal, a broken one gives a note), shares from Documents are added on each read
  M->>S: Store::open(data dir / workspace.sqlite3)
  Note over S: immediate transaction, refuse newer schema,<br/>seed roster, create settings, reviews and notes tables
  M->>M: manage(LiveState::default()), no session manager yet
  M->>M: register commands and the workspace and viewer schemes
  M->>W: build window at workspace://localhost/ (new windows denied, navigation restricted)
  W->>M: prefs.js calls app_settings_snapshot
  W->>W: AppNav.navigate(saved default page, Board by default, a removed page opens the Board)
  W->>W: welcome.js: no session, shared folder or note yet, and not seen before: show Welcome once
```

A store error is kept in state and reported to the UI; it does not abort startup. The document window is not created at start: `workspace_open_docs` builds it on demand.

## 2. Live session: start and terminal output

```mermaid
sequenceDiagram
  participant UI as live.js
  participant L as live.rs
  participant SM as SessionManager
  participant P as CLI in a pty
  UI->>L: live_probe(provider)
  L->>SM: version and help checks, configure_provider
  UI->>L: live_create(provider, label, project_dir)
  L->>SM: create_for (limit 64 sessions)
  UI->>L: live_start(id)
  SM->>SM: checks: limits (30 running), executable identity, recipe, folder
  SM->>P: spawn in a pty (Claude: --session-id or --resume; Codex: resume --no-daemon)
  loop poll 120 ms, backing off to 1 s when idle, paused when hidden
    UI->>L: live_read(id, generation, offset)
    L->>SM: read from the ring buffer (max 64 KiB)
    SM-->>UI: base64 bytes, next_offset, truncated, running
  end
  UI->>L: live_write / live_resize
  UI->>L: live_stop(id, generation)
  SM->>P: SIGTERM to the group, then SIGKILL after 250 ms
```

When a child exits, `refresh()` records the exit status (`exit N` or `signal N`) and marks the session `exited`. Starting again clears it. When the close preference is background, a session runs (or the count cannot be read in time) and the control socket is still served, closing the workspace window only hides it and the sessions keep running. Otherwise closing the workspace window sets `closing`, stops all children and ends sessions as `stopped` (Codex sessions mid-bootstrap become `bootstrap_unknown`).

## 3. Usage refresh

```mermaid
sequenceDiagram
  participant UI as usage.js
  participant L as live.rs usage_view
  participant UV as UsageView (own connection and mutex)
  participant F as provider session record
  UI->>L: usage_refresh (button, or timed per the setting while the Usage page or, at most every 5 min, the Board is shown)
  L->>L: ensure main manager exists (migrations and lease)
  L->>UV: refresh_usage(roots)
  loop each registered session
    UV->>F: open the record (Claude: transcript found by project folder and saved ID, Codex: saved rollout binding), check owner, mode, links
    UV->>UV: compare identity with last reading; parse counters
    UV->>UV: upsert usage_readings (status, totals, daily)
  end
  UV-->>UI: snapshot of saved readings
```

Refresh is cancellable and has a total byte budget. Failures are stored as a status, never as zero usage.

## 4. Overview polling

```mermaid
sequenceDiagram
  participant UI as overview.js
  participant L as live.rs
  participant SM as SessionManager
  UI->>L: live_activity (one request at a time, shared with Resume state) and usage_snapshot every 5 s while visible
  L->>SM: probes(roots), under the manager lock
  SM->>SM: one exit check, one roster query (plus one Codex log-path query); copy each session's buffer handle and log location
  SM-->>L: probes (the lock is released here)
  L->>L: per session: output and input byte totals, idle time
  L->>L: Claude only: bytes appended to the session record since the last look (byte-offset cache, starts over on a new inode or a shorter file), name of the latest tool
  L-->>UI: Activity list
  UI->>UI: derive rates, attention queue, summary tiles
```

`live_states` uses the same probes and cache and adds the terminal tail: a permission or question menu drawn by Claude Code or Codex that nothing was drawn after is `needs_you`. A menu stops counting when the screen is erased after it (a whole-line or display erase) or terminal input is written after it, until it is drawn again. A finished turn with a quiet terminal is `idle`; no terminal output and no log growth for 20 minutes is `stuck`; hook lines count only when matched by `session_id`, written since the current launch started, and nothing moved since. Anything unclear is `working`. Terminal text is returned only for `needs_you` with a recognised menu on screen: its question, redacted, at most 80 characters. `needs_you` from a hook with no recognised menu carries the fixed words "waiting for you" and no terminal text. The transcript cache's lock is held only to copy an entry and to publish one, never during file IO; a finished read is published only when the cached file identity and offset are still the ones it started from, so a slower reader never moves the cache back. The hook files are read outside that lock, opened non-blocking without following symlinks, and used only when they are regular files owned by the user. The same rule holds for the hook read positions and for each state's start time: their locks are held only to copy before and to publish after, never during a terminal, log or hook read, and a result is published only when the stored entry (file and offset, or state and start time) is still the one the read started from; otherwise it is dropped and the newer entry stays. `live_read` does not refresh the roster or query SQLite while the same launch runs. The Live page refreshes its roster every 5 s; only the visible terminal polls faster.

The Board (`ui/home.js`, the default startup page) draws `live_states`: one row per session, `needs_you` first, then `stuck`, `working`, `idle`, `stopped`, `refused`. The read is shared (`ui/states.js`, `AppStates`): one `live_states` read every 5 s while the Board or the Sessions page is shown, or a view registered with `AppStates.watch` (the Ctrl+K switcher) is open, and the window is visible; that is the only periodic state read. The Board, the Live tabs, the session bar, the Ctrl+K switcher, the sidebar badge, the "● N need you" pill in the tab strip and the window title all draw that same read, so a tab and its Board row never disagree. Each row also carries the `generation` and `status` of the roster it was read from; the Live page uses a row only while both match its own roster entry, so a row read before a start or a stop (or for an earlier launch) never overrides newer roster data, and a start, a stop or a changed roster queues one more read behind a read already in flight (`AppStates.read(true)`). The Board paints the state rows as soon as they arrive; only Resume all waits for its roster read. Rows are patched in place by `data-id`; the Live tabs, the `▾ all` list and the session list are patched in place too (`patchStates` in `live.js`), so a state read never takes the keyboard focus off a tab or replaces the options of an open list; only a change of tabs, names or filter redraws them. While another page is shown, the badge, the pill and the title are refreshed on the 20 s count tick in `navcounts.js`. The window title reads "(N) agentVIEW · Agent workspace" while N sessions need you: the page sets its document title and the app copies only that exact form to the window (`page_title` in `main.rs`). While the window is closing, and after a failed close until the next close attempt, the title keeps the close status instead (`LiveState::title_held`). A needs-you dot pulses once when it enters that state, not on later redraws. A click or Enter on a row, `n` then Enter, or Ctrl+Shift+J from any page (ignored while the focus is inside a terminal, where the key goes to the CLI) calls `AppLive.open(id)` in `live.js`, which only selects that session's tab. When a key opened it, `AppLive.hold` keeps the focus on the tab and drops that key's repeats until its keyup, and only then focuses the terminal, so a held Enter never reaches the CLI. A row with no last line shows a dim dash. The Board's Resume all (N) is shown exactly when the Sessions page's Resume panel would list something: it applies the same filter (`AppLive.resumable`) to a `live_snapshot` read taken with each `live_states` read. It opens the Sessions page with the existing Resume all button armed; it still needs its confirming click. Rows use the shared status language: a dot plus a word, amber only for needs you. Above the table, `machine.js` draws one quiet machine line from `machine_status`. It has no timer of its own: it reads when the Board is shown and after each `live_states` read (`AppStates.subscribe`), only while the Board is shown and the window is visible and at most once per 5 s, so it follows the 5 s state schedule: the 7-day plan usage reading (`n/a` when missing, `unknown` when older than 30 min, never estimated), load against the CPU count (error colour plus "high" only above it), memory in use, free space per Settings › Machine folder and the lock folder's entry count. The command reads the two Machine settings under the store lock and does every file read after releasing it; it never takes the session manager lock.

The attention queue flags sessions that ended with a non-zero exit or a signal, were interrupted, have unknown bootstrap, or are running with no output for over 10 minutes. "Stop all running" asks for a second click and then calls `live_stop_all`.

## 5. Pre-PR review labels (stored only)

The Pre-PR review page and its `review_*` commands are gone. The `manual_reviews` table is still created on open and the stored labels are kept; nothing reads or writes them.

## 6. Notes and bundles

```mermaid
sequenceDiagram
  participant UI as notes.js
  participant N as notes.rs / bundle.rs
  participant S as Store
  participant X as exports folder
  UI->>N: notes_render(text) after 250 ms
  UI->>N: notes_save(id, shelf, title, body, base_updated)
  N->>S: transaction: refuse if updated differs; keep old text as a revision; keep last 20
  UI->>N: bundle_export
  N->>S: read preferences and all pages
  N->>X: write agentview-bundle-*.json (0600, create-new, SHA-256)
  UI->>N: bundle_list / bundle_preview(name)
  N->>X: read by listed name only (no symlinks, size cap, integrity check)
  UI->>N: bundle_import(name, include_settings)
  N->>S: add pages as new (clash gets " (imported)"); replace preferences only if asked, keeping the current resume_on_start
```

## 6. Agent signals to the "Needs you" list, desktop and webhooks

```mermaid
sequenceDiagram
  participant H as Claude hook, Codex notify, status line (person's own settings)
  participant F as signals/ files
  participant M as notify.rs monitor (every 30 s)
  participant UI as overview.js
  participant N as notify-send and curl
  H->>F: append one JSON line (or rewrite claude-limits.json)
  M->>F: read new complete lines only (symlinks refused, caps, redaction)
  M->>M: also compares session activity (quiet 10 min, ended, started) and plan-limit percentages against the saved threshold
  M->>M: wait alert (when on): live_states rows that stayed needs_you or stuck for N minutes, once per wait (marked only after a channel accepted it; a failure is tried again after 1, 2, 4 min, 4 tries at most), at most 6 per 10 min
  M->>M: dedupe, then record in memory (needs-you list, timeline)
  M->>N: desktop notification (if switched on) and webhooks that chose the event
  UI->>M: attention_list, claude_limits_status (read only)
```

Nothing here answers or approves a prompt. A Claude "waiting" line, a finished Codex turn and a plan-limit percentage are data that the agent tool reported. Plan-limit alerts go first in a tick and a window already over the threshold at app start is not alerted again. The wait alert uses the same states as `live_states` (roster copied under the session lock with `try_lock`, terminal and log tails read after it is released, hook files read the same hardened way before the transcript cache is locked) and its text is only "agentVIEW: <session name> needs you (N min)" or "... looks stuck (N min)"; it goes to the desktop (if on) and to webhook destinations that chose "waiting". It is off until the person switches it on in Settings; a webhook or desktop channel alone does not switch it on.

## 7. Resume after a restart

```mermaid
sequenceDiagram
  participant SM as SessionManager (open)
  participant UI as live.js
  participant L as live.rs
  SM->>SM: running and launching sessions become interrupted
  UI->>L: live_snapshot
  UI->>UI: Resume panel lists interrupted sessions, and stopped or exited ones with a saved ID (nothing started)
  UI->>L: live_start(id) after a click (Resume all needs a second click)
  L->>SM: start_with: exact saved ID, claude --resume or codex resume, own folder
  L->>L: remember the start time for "Changes in this project"
```

No input is replayed. The same checks as the Start button apply (CLI inspected, saved ID present), and `SessionManager::start_with` repeats them. With "Follow Claude Code and Codex updates" on, `start_with` may switch the saved record to a newer inspected CLI program when the launch recipe is the same; the saved conversation is kept.

With "Resume sessions when the app starts" on, the first page load of an app start resumes on its own: only when no session is running yet, and only interrupted sessions and sessions stopped by closing the app with a saved ID.
