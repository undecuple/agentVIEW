# Front end

The workspace window loads one HTML page, `ui/workspace.html`, and a set of plain JavaScript files. There is no bundler. All files are compiled into the binary with `include_str!` and served by the `workspace://` scheme.

## Pages

`AppNav.navigate(page)` in `ui/prefs.js` shows one section and hides the rest. Valid page keys: `board`, `welcome`, `sessions`, `overview`, `flow`, `docs`, `notes`, `cc`, `usage`, `settings`. The keys of pages that were taken out (`agents`, `git`, `review`) open the Board; any other unknown key is ignored. `AppNav.onShow(page, fn)` runs `fn` every time that page is shown, however it was opened (sidebar click, Alt+digit, the startup page, a link from another page). Alt+1..9 open the visible sidebar pages after the Board, in sidebar order (Sessions, Overview, Flow, Token usage, Documents, Notes, Claude config, Settings), and Alt+0 opens Settings; none of them act inside a terminal. Page scripts load their data through it rather than through a click on the sidebar button.

| Page key | Section id | Sidebar button | Script |
|---|---|---|---|
| board (home, default startup page) | `home` | `show-board` | `home.js` (session states from `live_states`, read through `states.js`, shared with the Sessions tabs, bar and switcher; opens tabs through `AppLive` in `live.js`), `machine.js` (the machine line at the top from `machine_status`, read with the Board's state reads through `AppStates.subscribe`, at most once per 5 s while shown; no timer of its own; also Settings › Machine) |
| sessions | `live` | `show-live` | `live.js` (tab, bar, switcher and needs-you pill states from `states.js`) |
| overview | `overview` | `show-overview` | `overview.js` |
| welcome (first run only) | `welcome` | none | `welcome.js` (shown once when there is no session, shared folder or note; the seen flag is kept in `localStorage`) |
| docs | `docs` | `show-docs` | `docs.js` |
| notes | `notes` | `show-notes` | `notes.js` (also the Ctrl+K note switcher on the Notes page, `#qs-dialog`; elsewhere Ctrl+K is the session switcher in `live.js`) |
| cc (Claude config) | `cc` | `show-cc` | `claudecfg.js` |
| flow | `flow` | `show-flow` | `flow.js` |
| (Claude config tabs) Integration (first, with the agent brief), Projects & MCP, Settings, Skills & agents, Memory, History | in `cc` | `show-cc` | `claudecfg.js` (brief text: `AgentBrief` in `roles.js`) |
| (Settings tabs) General, Data, Notifications, Machine, About | in `settings` | `show-settings` | `tabs.js` (shows or hides blocks only) |
| (Settings cards) webhook, Claude hook, Codex notify, Claude plan limits, desktop notifications, blocked board cards (`kanban_alert`) | in `settings` | `show-settings` | `webhook.js` |
| (Settings card) backup | in `settings` | `show-settings` | `backup.js` |
| usage | `usage` | `show-usage` | `usage.js` |
| settings | `settings` | `show-settings` | `settings.js` (bundle export and import buttons are wired in `notes.js`) |

Sidebar groups: WORKSPACE (Board, Sessions, Overview, Flow, Token usage), LIBRARY (Documents, Notes), TOOLS (Claude config), APP (Settings). No page opens the separate read-only viewer window any more; `workspace_open_docs` stays registered and the GUI tests call it to check that the window has no command access. The sidebar collapses to icons; the choice is kept in the browser's `localStorage` under one key and works without it.

Page details added later: `away.js` is the Overview "I'm stepping away" card (`away_status`: toggle, parked questions, hook and instruction text). `projwrite.js` is the consent dialog (`window.ProjWrite.open`) used by the Onboarding card and the Handoff note; it calls `project_file_preview` then `project_file_write` (two-step confirm, optional backup). `roles.js` (loaded right after `prefs.js`) holds the built-in role onboarding documents and one-line role prompts as fixed text; it fills the "Onboarding templates" card on the Notes page and adds the role prompts to the quick-prompt library in `settings.js`. `issuehelper.js` builds the "Report a problem or suggest something" card in Settings, About (copy buttons and a prefilled link to the GitHub issue forms; it sends nothing). The Settings tab groups in `tabs.js` must list every card of a tab, or the card shows on all tabs. `resumestate.js` (loaded after `overview.js`, on the Overview page) joins `live_activity` with `claude_memory_list` to show whether each session's notes files look current, and builds a handoff note from `session_changes` and the file list (copy, or save to the Notes shelf "Handoffs" with `notes_save`); it adds no command. `overview.js` also shows the "Needs you" signals (`attention_list`, per-line Hide kept in `localStorage`) and the plan-limit line (`claude_limits_status`); `live.js` adds the Resume panel for interrupted sessions and for stopped or exited sessions with a saved ID (it calls the same `live_start` as the Start button, with the same gating), keeps each Resume all refusal as a tab marker and a "Not resumed" list with an action, and runs the optional resume at startup (`resume_on_start`) and the "Changes in this project" section (`session_changes`, refreshed every 10 s while open); `settings.js` holds the quick-prompt editor (up to 24) and the built-in prompt library.

## Shared helpers (all in `ui/prefs.js`, loaded first)

- `AppIPC.invoke(command, args)`: wraps the Tauri internal invoke.
- `AppPrefs`: `snapshot`, `current`, `save`, `reset`, `reload`, `patch`, `remember`, `ready`. Writes go through a queue with an optimistic revision number.
- `AppNav.navigate(page)` and `AppNav.onShow(page, fn)`: described above.
- `window.friendly(what, error)`: plain-language error text (what failed, the reason, a next step).
- Events on `window`: `agentview:navigate` (each page script starts or stops its polling), `agentview:preferences`, `agentview:theme` (the terminal re-themes).

## Themes and styles

Two stylesheets load: `vendor/xterm.css` (the terminal library's own rules, all under `.xterm`), then `terminal.css`, the app's one stylesheet. `terminal.css` is a single cascade read top to bottom: base layout, settings panels, the console structure with the PaperColor Light and Dark palettes, the shared spacing and card rules, then the Terminal look (the Dark and Light palettes, square corners, double-line frames), the Live page, the Board, Claude config › Integration, Flow and the Usage pool line. Theme tokens only (`--bg`, `--surface`, `--line`, `--text`, `--muted`, `--yellow` for needs you, `--accent` for selection and focus, …); sentence case everywhere except the sidebar group headers; one frame level (no bordered box inside another: `tests/overlap-e2e.js` fails on a nested frame); 4 px spacing. No page uses inline styles. Long help on working pages is one line plus a `?` mark (class `help`: the full text is its `title` and accessible name). `scripts/test-settings.sh` checks, in every theme, that `--text` and `--yellow` reach 4.5:1 against `--bg` and `--muted` 3:1.

Setting values: `dark` (Terminal Dark, the default), `light` (Terminal Light), `papercolor-light`, `papercolor-dark`, `system` (follows the operating system and picks `light` or `dark` only). `appearance()` in `prefs.js` sets `data-theme` and `data-density` on the root element and swaps the sidebar mark between the dark and light SVG.

## How assets are embedded and served

- `agent_app_workspace::asset(path)` (in `workspace/src/lib.rs`) is an exact-match table of routes: the page, the stylesheets, the page scripts, the vendored terminal library files and the two logo SVGs. Anything else, including paths with `..`, a query or a double slash, returns nothing (a test asserts this).
- To add a script: create `ui/<name>.js`, add a `<script defer src="/<name>.js">` tag to `workspace.html`, and add a route with `include_str!` in `asset()`.
- `src-tauri/src/main.rs` registers the `workspace` scheme. It answers only `GET` to host `localhost` with no port and no query, and sets these headers: a content-security policy (`default-src 'none'; script-src 'self'; style-src 'self' 'unsafe-inline'; connect-src ipc: http://ipc.localhost; img-src 'self'; base-uri 'none'; frame-ancestors 'none'; form-action 'none'`), `Cache-Control: no-store`, `nosniff`, `Referrer-Policy: no-referrer` and `Cross-Origin-Resource-Policy: same-origin`.
- Test-only routes (`/__workspace-test.js`, `/__workspace-report` and others) exist only with the `workspace-e2e` feature.
- A second scheme, `viewer://`, serves the read-only document viewer through `core::router::handle`.

## Notes on safety in the UI

Rendered Markdown comes from `core::markdown::render` (escape first, links shown as text, no HTML, no images). Page scripts set `textContent` for user data and use `innerHTML` only for that rendered output.

Documents page: `docs.js` (nav item `show-docs`, page `docs`). Folders and files shared with the app are added by typing a path, a review step shows the fully resolved path (`docs_check`), and a second click saves it (`docs_add` with that exact path). The list is stored in the app data folder (`docs-shared.json`, 0600, atomic writes, change log `docs-share.log`), merged with an optional `allowlist.toml`, and re-checked on every call. The document viewer window, Claude memory and Claude settings read this merged list. Terminal copy and paste: the bar above the terminal in `live.js` (Copy selection, Copy last 100 lines, Copy all output, Paste, Copy when I select text; Ctrl+Shift+C and Ctrl+Shift+V). Plain Ctrl+C still goes to the CLI. The terminal's own clipboard requests (OSC 52) stay blocked; only the opt-in "Copy when I select text" box copies a selection, and its choice is kept in `localStorage`.

`flow.js` is the Flow page: it calls `live_activity`, then `subagents_report` with the app session IDs of up to 32 Claude sessions, stopped ones included, and draws one line per subagent (dot and word, type and description, model, tokens, time; first 150) under a one-line total per session (count, running, tokens of the subagents counted); the card's Done control (`flow_done`: Show, Collapse by default, Hide; remembered when filters are remembered) lists finished subagents, folds them into one "▸ N done" line per session that opens in place, or leaves them out, and the session line keeps its totals in every mode; a subagent whose spawn record set no model (or "inherit") shows "inherits main model" in the warning orange (not the needs-you amber) when `inherits_main` is set, else "no model set" in plain text. A failed read clears the rows (error on the note line); with only Codex sessions the card says "No Claude sessions". The hook links open Claude config › Integration and move keyboard focus to that hook's row (`AppIntegration.reveal`, which waits for the rows to be drawn). It also owns Flow's one shared tick (`window.AppFlowTick.add(fn)`): every 5 s, only while Flow is shown and the window is visible, skipping a loader still running. `filesaccess.js` (Files accessed) and `tasks.js` (Tasks; workflow runs are read on open and on the page or card Reload only) register on it, and both cards are one line with a link to the hook's row in Claude config › Integration until their log has rows.

Terminal paste in `live.js`: the Paste button and Ctrl+Shift+V paste one line only. One trailing line break is dropped (xterm would turn it into Enter); a clipboard that still holds a line break, a control character (C0 except tab, DEL, C1) or a Unicode line or paragraph separator pastes nothing and the copy bar says "Paste has several lines — paste in the terminal itself to send it". A paste the person makes inside the terminal (its own paste event) is unchanged.
