<p align="center">
  <picture><source media="(prefers-color-scheme: light)" srcset="assets/banner-light.svg"><img src="assets/banner.svg" width="1280" alt="agentVIEW — local Linux agent workspace"></picture>
</p>

<h1 align="center">agentVIEW</h1>

<p align="center"><b>A local workspace for seeing who is doing what.</b><br>
A Board of who needs you, and the terminals of your own Claude Code and Codex sessions.</p>

<p align="center">
  <a href="https://github.com/undecuple/agentVIEW/actions/workflows/ci.yml"><img src="https://github.com/undecuple/agentVIEW/actions/workflows/ci.yml/badge.svg?branch=main" alt="CI on main"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/licence-MIT-66d9ef?labelColor=232526" alt="Licence: MIT"></a>
  <img src="https://img.shields.io/badge/platform-Linux-f08cb0?labelColor=232526" alt="Platform: Linux">
  <img src="https://img.shields.io/badge/status-foundation_preview-66d9ef?labelColor=232526" alt="Status: foundation preview">
</p>

<p align="center">
  <a href="#quickstart">Quickstart</a> · <a href="#status">Status</a> ·
  <a href="docs/agentview-preview.png">Screenshot</a> · <a href="#building">Build</a> ·
  <a href="https://github.com/undecuple/agentVIEW/issues">Report an issue</a>
</p>

agentVIEW is a Tauri 2 desktop app with a Rust core. The **Board** lists each session on one line with its status, so you can see which one needs you.
The Board opens by default. A fresh profile with no session, shared folder or note shows a skippable Welcome page first. **Sessions** holds your own Claude Code and Codex terminals, started explicitly. Authenticated native-TUI conversation recovery is awaiting live verification; see [session status and limits](docs/SHARED-SESSIONS.md). Terminal Dark is Molokai-inspired, with neutral text and a soft pink accent; Terminal Light uses a rose accent. The usage previews may show an earlier look. Previews (synthetic data): [Sessions](docs/agentview-preview.png), [Notes](docs/agentview-notes.png), [Settings](docs/agentview-settings.png), [live-session test capture](docs/agentview-live-preview.png) and [usage](docs/agentview-usage-preview.png).

The **Settings** page controls Terminal Dark, Terminal Light, PaperColor Light/Dark and System appearance, scale/density, startup defaults, terminal preferences, visible-page usage refresh, coordinator prompt presets, and an export/import bundle of preferences and notes. Preferences stay local; provider login/models/permissions remain native. See [settings and recovery](docs/SETTINGS.md).

## Quickstart

Full instructions, including a NixOS section, are in the [install guide](docs/INSTALL.md).

1. **Get the source.** Clone this repository, then enter its directory.
2. **Enter the pinned environment.** Run `nix develop`; the committed flake lock selects the toolchain and libraries.
3. **Start the app.** Run `CARGO_HOME="$PWD/.cargo-home" cargo run --locked -p agent-app`.
4. **Open Sessions.** Select Claude Code or Codex, inspect the installed CLI, register an absolute project directory, review its resolved path/version, then start explicitly. Use native terminal prompts to log in or approve work. Closing the workspace stops owned processes (unless Settings says "Keep running sessions in the background": then closing only hides the window and launching agentVIEW again, or running the AppImage / `agentview` launcher with `--quit`, brings it back or stops everything). Reopening after a stop needs an explicit exact-ID resume, unless you turn on "Resume sessions when the app starts" in Settings (off by default). With systemd, each session runs in its own systemd scope and by default may use at most half of the RAM, so a process killed for lack of memory ends alone (see [docs/LIVE-SESSIONS.md](docs/LIVE-SESSIONS.md)).

<p align="center"><picture><source media="(prefers-color-scheme: light)" srcset="assets/divider-light.svg"><img src="assets/divider.svg" width="1280" alt=""></picture></p>

## Status

Tested locally on Linux with WebKitGTK and a private X display:

| Area | Current state |
| --- | --- |
| Board | The home page: one row per session with its state as a word (needs you, stuck, working, idle, stopped), idle time and last line; `n` moves to the next session that needs you |
| Overview | All registered sessions: state, terminal data flow, token totals from local records, latest Claude tool name, an attention queue and stop-all. Sub-agents and network bandwidth are not observable and are not shown |
| Flow | What each session's subagents are doing (from Claude Code's own session folders, no hook): one line per subagent with state, type and short redacted description, model ("inherits main model" flagged when it runs on the main session's model), tokens and time, under a per-session token total; Files accessed and Tasks cards; no approval state |
| Webhooks | Up to five private https destinations, each choosing which events to send ("may be waiting for you" after 10 quiet minutes, stopped with an error, finished, an agent is waiting for you, plan usage reached the alert level); the address is never shown again |
| Backup | Copies the app's exports folder to an rclone remote you already set up, dry run first, add-only |
| Claude hook | Optional: paste one hook into your own Claude settings so the app can tell you exactly when Claude is waiting for a permission decision; the app only reads the signal file and never approves anything |
| Claude settings | Read-only tabs on the Claude config page: an Integration checklist (installed / partial / not installed per hook, copy-only snippets) with an agent brief built from what is on, permission rules, hooks, env names (no values), skills, commands and agents |
| Claude memory and history | Read-only tabs: memory notes and CLAUDE.md files, and past Claude sessions with a resume command (conversations are never opened) |
| Notes | Markdown library on shelves in the app's own storage: editor, live preview, save history, search; never touches your repositories |
| Claude config | Read-only, redacted view of Claude Code's state file (folders, trust flags, MCP server names); never shows secrets and never writes |
| Bundles | Export and import preferences and notes through the app's private exports folder |
| Documents | Read notes and docs from folders you share, in the app; read-only, keys and tokens never shown |
| Usage | Numeric counters read from local provider session records. Claude input and cache counts and Codex counts are measured; Claude output and total are shown as "at least" (≥) figures, because Claude Code can log less output than it used. Missing values stay unavailable, never zero |
| Live sessions | App-owned Claude/Codex PTYs (up to 30 running and 64 registered sessions), separate provider IDs, explicit exact-ID resume and native login/approval UI; authenticated terminal recovery deferred |
| Coordinator prompts | Inbox/status/handoff presets and custom text paste into the selected terminal without Enter |
| Source and AppImage | Local source archives and unsigned Linux AppImage previews; no GitHub Release yet |
| CI | Locked Rust library tests, desktop compilation, desktop-crate unit tests, Python tests and repository checks |

GUI checks exercise the Board, Sessions, Overview, Flow, Notes, Claude config and Settings pages, restart, layout at several scales and the document-window command boundary. `check-foundation.sh` runs the foundation set; run `scripts/test-notes.sh`, `test-claude-config.sh` and `test-overlap.sh` when you change those pages. The Python tests run with `python3 -I -m unittest discover -s tests`. See the [code map](docs/code-map/README.md) for which command fits which change.
AppImage smoke checks passed in Ubuntu 22.04 containers, with a negative control that rejects a process which exits immediately.
Native Wayland rendering, tiling and scaling were checked under isolated Niri. Live synthetic terminals also exercise 100/125/150/200% scaling and 640-pixel layouts; see [test scope and limits](docs/NIRI.md).
FUSE, other distributions and physical desktop interaction remain unvalidated.
The release workflow runs GUI and release-binary gates; dependency audit/deny remains unfinished.

**Known dependency issue:** `glib` 0.18.5 is affected by GHSA-wrw7-89jp-8q8g, concerning `VariantStrIter` iterators.
The direct project sources do not use that API; dependency call sites have not been checked.
The documented fix is in `glib` 0.20 or later and needs compatible Tauri/GTK dependency updates; advisory status has not been freshly rechecked.

## What goes online

The **Token usage** view stores numeric measurements in SQLite and reads matching app-managed session records when you click **Refresh local usage**, and on the optional automatic interval while the Usage page or the Board is shown (on the Board never more often than every 5 minutes, for its Context column). It includes provider/session breakdowns and UTC daily reported subtotals. Claude input/cache counters are supported. Claude output/total are lower bounds, shown with "≥", because Claude Code can log less output than it used. New Codex sessions bind their exact rollout source; older records without that binding remain unavailable. A plan pool bar shows the 7-day (and 5-hour) plan usage as Claude Code last reported it to its status line, with its age and marks at 85 and 90 %; each session shows its context at the last measured reply. Monetary spend is unavailable. See [sources, bounds and verification](docs/USAGE.md).

The app has no network listener or app telemetry upload. It sends data out only when you set it up: messages to the https webhooks you saved, and rclone backups you start. Explicitly launched Claude Code and Codex use their native network, login, settings and tools; typing a prompt may incur the usage/billing configured in that CLI.
The older document viewer window blocks external navigation and new windows.
Building may fetch pinned Nix inputs, locked crates, container packages and the hash-checked AppImage runtime.
The badge images on this README are loaded by GitHub and Shields.io, outside the desktop app.

## Where your data goes

- Preferences, notes and the earlier demo's agents and conversations (kept, no longer shown): `$XDG_DATA_HOME/agent-app/workspace.sqlite3`, falling back to `~/.local/share/agent-app/workspace.sqlite3`.
- Live launch metadata: a separate `sessions/sessions.sqlite3` under the same app data directory. Terminal output remains in bounded memory; provider conversation storage is managed by each native CLI.
- The app's data directory must be owned by you and private (mode `700`). It is separate from allow-listed documents.
- Shared documents: folders and files you share on the Documents page are listed in `docs-shared.json` in the app data directory. An optional `~/.config/agent-app/allowlist.toml` can add entries and deny names. Use [the example](allowlist.example.toml); both the file and its directory must be owned by you and not group/other writable.
- The app does not store provider credentials. Pattern redaction is best effort; keep secrets out of allow-listed files and conversations.

<p align="center"><picture><source media="(prefers-color-scheme: light)" srcset="assets/divider-light.svg"><img src="assets/divider.svg" width="1280" alt=""></picture></p>

## Getting it

This is a source-first preview. There is no published GitHub Release, installer signature or automatic updater.
Build locally using the commands below. Source archives contain committed files, excluding local state and caches.
AppImage filenames include the source commit; each artifact has a SHA-256 file. A checksum verifies integrity, not authenticity.
The [release workflow](docs/RELEASING.md) provides manual artifact builds and draft releases for validated version tags. Adding the workflow does not publish a release.

## Requirements

- Linux x86_64. AppImage builds require glibc **2.34 or newer**.
- System **WebKitGTK 4.1 and GTK 3**; the portable build does not bundle them. (A local NixOS standalone build that does bundle them exists: `docs/STANDALONE-NIXOS.md`; it is not published.) Keep them patched through your distribution.
  Debian/Ubuntu: `libwebkit2gtk-4.1-0 libgtk-3-0`; Fedora: `webkit2gtk4.1 gtk3`; Arch: `webkit2gtk-4.1 gtk3`.
- Normal AppImage mounting needs FUSE 3 (`fusermount3`). Without it, use `--appimage-extract-and-run`; only that mode has been tested.
- Live terminals: installed Claude Code (`--session-id`/`--resume`) or Codex with compatible native resume/app-server support, with native login configured by the user. No CLI binary or provider login is bundled.
- Development: Nix with flakes enabled. Packaging also needs rootless Podman and access to the required images and locked crate cache.

## Building

```sh
nix develop
export CARGO_HOME="$PWD/.cargo-home"
cargo run --locked -p agent-app
```

Run the complete local foundation checks:

```sh
nix develop --command bash scripts/check-foundation.sh
```

The helper saves full logs and desktop screenshots in a fresh temporary directory and prints a short summary.
It uses synthetic data on a private X display. See [the implementation and validation notes](docs/FOUNDATION.md).

Build artifacts from a clean committed tree. The AppImage compile runs offline, so a fresh clone first fetches the locked crates:

```sh
CARGO_HOME="$PWD/.cargo-home" nix develop --command cargo fetch --locked --target x86_64-unknown-linux-gnu
nix develop --command bash scripts/package-source.sh
nix develop --command bash scripts/build-appimage.sh
nix develop --command bash scripts/test-appimage.sh
```

Outputs and SHA-256 files go into ignored `dist-appimage/`. File names include the source commit, so builds of other commits are kept; rebuilding the same commit replaces its files.
On rootless Podman hosts without subordinate UID mappings, set `AGENT_APP_CONTAINER_USERNS=host` for the AppImage build and test commands.
This uses the existing rootless namespace; it does not grant host root privileges.

Regenerate or verify the deterministic icon and repository art:

```sh
nix develop --command python3 scripts/make-icon.py --check
nix develop --command python3 scripts/make-readme-assets.py --check
```

Omit `--check` to regenerate. Both generators use embedded geometry, no font downloads or external image services.
The social preview is [assets/social-preview.png](assets/social-preview.png), with a [matching light variant](assets/social-preview-light.png), 1280×640 and under 1 MB.

<p align="center"><picture><source media="(prefers-color-scheme: light)" srcset="assets/divider-light.svg"><img src="assets/divider.svg" width="1280" alt=""></picture></p>

## How it works

- **Board and Sessions:** the Board shows one line per session with its status; the Sessions page holds the terminals you started.
- **Workspace:** a Rust library owns SQLite records and transactional simulated delivery. The UI sends narrowly scoped commands.
- **Documents:** a page in the main window reads only the folders and files you share, through the path allow-list and deny rules, and never writes to them. The older separate viewer window is kept but has no entry point in the UI.
- **Usage:** provider totals and agent rows distinguish unavailable telemetry from measured counts. Subscription limits and API spend are separate.
- **Packaging:** the AppImage uses the host browser libraries, includes dependency licences and records its source commit.

The AppImage type2 runtime is a third-party binary, release `20251108`, pinned to SHA-256:
`2fca8b443c92510f1483a883f60061ad09b46b978b2631c807cd873a47ec260d`.
It is not built from source here and its signature has not been verified. See [NOTICE.md](NOTICE.md).

## How AI was used

Developed with AI agent assistance under the maintainer's direction. Changes are checked locally before publication.

## Roadmap

Next: verify authenticated native-TUI recovery, then durable jobs and revision-aware document reviews. Native Claude settings/approvals remain authoritative.
Local Claude/Codex token counters and exact-ID resume are implemented. Attaching to external sessions, live provider verification and a metrics export are separate work; unknown values stay explicit.
The project's wish list includes a Web UI and a possible Android client reaching PC-hosted sessions over NetBird. Those clients and any listener are future work.
The [sandbox/activity proposal](docs/SANDBOX-ACTIVITY-DESIGN.md) covers Bubblewrap inspection, blocked actions, approval/recovery controls and when PostgreSQL would become useful.
Instructions & Skills will include a [central onboarding document](docs/CENTRAL-ONBOARDING-DESIGN.md) for shared global rules, linked by Codex and Claude with approved, versioned edits.
The [database design](docs/DATABASES-DESIGN.md) covers SQLite operational state, optional DuckDB analytics and scoped project database access for coordinators.
The [integration plan](docs/INTEGRATIONS.md) covers attaching to external sessions, Prometheus/Grafana and install-aware tool update reminders.
The [credential-management design](docs/VAULT-DESIGN.md) adds a planned vault and explicit project/coordinator/subagent access grants for SSH identities and API tokens.

## Related projects

- **[Cyberdream](https://github.com/scottmckendry/cyberdream.nvim):** dark/light color palette inspiration, adapted for app readability; MIT attribution retained.
- **[undecuple/me](https://github.com/undecuple/me):** status site and visual inspiration for the double rules, dither and framing. agentVIEW has its own lettering, hierarchy dividers and palette.
- **[Tauri](https://github.com/tauri-apps/tauri):** desktop shell and platform webview integration.
- **[SQLite](https://sqlite.org/):** local transactional storage for the workspace.

## Official channels

The project repository is [undecuple/agentVIEW](https://github.com/undecuple/agentVIEW), maintained through the [undecuple account](https://github.com/undecuple).
Use its issues for feature requests and bug reports. No other download channel is announced here.

<p align="center"><picture><source media="(prefers-color-scheme: light)" srcset="assets/divider-light.svg"><img src="assets/divider.svg" width="1280" alt=""></picture></p>

## Contributing

See [CONTRIBUTING.md](CONTRIBUTING.md). Report security issues through [SECURITY.md](SECURITY.md).
Keep fixtures synthetic and changes scoped; include the checks you actually ran.

## Repository layout

```text
core/        Read-only document policy and routing
workspace/   SQLite store (settings, notes, review labels, demo roster) and workspace assets
sessions/    Provider-aware PTYs and durable native launch identities
ui/          Workspace interface and original icon
src-tauri/   Desktop shell and command boundary
viewer/      Python document viewer
scripts/     Checks, packaging and deterministic art generators
assets/      README banner, hierarchy divider and social preview
docs/        Design, validation, screenshots and the code map (docs/code-map)
tests/       Python tests and the JavaScript GUI tests
packaging/   AppImage launchers and container files
.github/     CI and release workflows
licenses/    Third-party licence texts
```

## Licence

Project code, documentation and original artwork: **MIT**, see [LICENSE](LICENSE).
Third-party components and credits: [NOTICE.md](NOTICE.md), with full texts under [licenses/](licenses/).
