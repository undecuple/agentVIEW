# Changelog

All notable changes to agentVIEW. Versions follow [semantic versioning](https://semver.org/).

## 0.2.0 - 2026-12-08

The first published release. No 0.1.0 release was published; 0.1.0 was the version number of the code before this one.

### Sessions
- Start, stop and resume Claude Code and Codex sessions in the app's own terminals. Up to 30 run at once across both providers.
- Sessions page: one tab per opened session, a session bar, Ctrl+K session switcher, and Ctrl+PageUp and Ctrl+PageDown to move between tabs. Closing a tab never stops its process.
- Terminal copy and paste: copy the selection, the last lines or all output; Ctrl+Shift+C and Ctrl+Shift+V. The Paste button and Ctrl+Shift+V paste one line without its line ending; Ctrl+V in the terminal is the terminal's own paste.
- The terminal refits and redraws when the display scale changes, for example when the window moves to another monitor.
- Resume is manual by default. Resume all lists stopped and interrupted sessions that have a saved conversation and keeps each refusal's reason. An optional setting, off by default, resumes interrupted sessions and those stopped when the app closed, when the app starts.
- Saved sessions follow Claude Code and Codex updates and the conversation a Claude session continues after `/resume`.
- Run in the background: a close-window preference stops and quits (the default) or hides the window and keeps sessions running.
- Native Nix package: the app can run on the host, so its sessions can use ssh, sshfs and setuid helpers.

### Board and attention
- Board home page: who needs you now, one row per session, waiting sessions first.
- One status language across tabs, the session bar, the switcher and the Board. A needs-you pill and the window title count waiting sessions.
- Alerts when a session has waited for you for a set number of minutes, retried when a notice was not delivered.
- Machine line on the Board: plan usage, load against CPUs, memory, free space and lock count.

### Token usage
- Token usage page with a plan pool bar, per-session context and kept history. Claude output and total are shown as at-least figures.
- Refresh is manual by default, with an optional timed refresh while the page is shown and the window is focused.

### Flow and Overview
- Overview with time per project and activity.
- Flow shows the subagents each Claude session spawned, a tasks timeline from two hooks you paste, and a files-accessed card from a hook you add.

### Documents, notes and prompts
- Documents page with app-managed shared folders. Unsafe paths are refused and the list is checked again on every call.
- Notes library with export and import bundles, and an rclone backup of the exports folder.
- A built-in library of ready-made prompts and saved presets.

### Claude config
- Read-only Claude config view: projects and MCP servers, settings, skills and agents, memory and instruction files, and past sessions. Environment values, command and hook arguments, helper commands, headers, tokens and account details are never shown; memory and instruction text is shown with secrets redacted.
- Integration tab: installed, partial or not installed per hook, with copy-only snippets.

### Notifications
- Several webhook destinations, each with its own events: quiet, error, finished, waiting and Claude plan limit.
- The webhook address check refuses hex, octal and short IPv4 forms and reserved ranges.

### Look and settings
- Terminal look in the logo colours: monospace type, square corners, double-line frames. Dark and light themes, plus PaperColor themes.
- Grouped sidebar with count badges, page heads, Alt+digit page keys, and a skippable welcome page on a fresh profile.
- One stylesheet and sentence case in the interface.

### Removed
- The Pre-PR review, Git, Queues, kanban board and demo Agents pages are gone from the UI, and their 13 commands are no longer registered. Their stored data is kept.

### Safety
- Git reads, used for a session's changes, run without repository helpers and fail closed.
- Redaction hides a whole private key block of up to 12,000 characters, including cut-off and PGP blocks; for a larger block only the header line is hidden.

### Build and release
- Portable AppImage built in a container from locked, offline crates, with a release-binary check that fails on any `AGENT_APP_TEST_*` variable name or test endpoint name.
- Tag builds no longer restore a build cache; only manual runs use it.
- The Nix package reads its version from the desktop crate.
