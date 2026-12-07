# Build and test map

Run Nix-based commands from the repository root inside the development shell, for example `nix develop -c bash -c "bash scripts/check-rust.sh"`.

## Which command for which change

| You changed | Run |
|---|---|
| Rust in `core`, `sessions` or `workspace` | `bash scripts/check-rust.sh` (locked tests of every crate except `agent-app`, a normal build of the app, then the app's own unit tests with `-p agent-app --bins`) |
| A Tauri command, a page script, HTML or CSS | rebuild with `cargo build -p agent-app --features workspace-e2e`, then the matching GUI script below. The test JavaScript is embedded at compile time, so always rebuild before re-running. |
| Layout or text size | `scripts/test-overlap.sh` (Board, Sessions, Overview, Flow, Notes, Claude config, Usage and Settings, plus the Claude config tabs and the Settings Data, Notifications and About tabs, at 80, 100, 125 and 150 percent; Documents and Welcome are not audited) |
| Icon or README art | `python3 scripts/make-icon.py` / `make-readme-assets.py`, then the same with `--check` |
| Python, scripts or the viewer | `python3 -I -W error -m unittest discover -s tests` |
| Anything before a pull request | `python3 scripts/pre-pr-check.py --repo . --base <rev> --title "<area>: <what changed>" --body <file>`, then read the diff yourself |
| Release or packaging | `bash scripts/check-foundation.sh`, then the release workflow's own steps: `package-source.sh`, `build-appimage.sh` (runs `check-release-binary.sh` and the library and glibc checks), `test-appimage.sh` on the result and `release.py prepare` (checksums and provenance) |

## Scripts

- **Aggregates and static checks:** `check-foundation.sh` (17 steps: Python tests, icon and art checks, `check-rust.sh`, the settings unit tests, the viewer build and sandbox e2e, the workspace build, the workspace GUI test at full and narrow width, the live cancel test, the live GUI test at full and narrow width, the background test, the settings GUI test at full and narrow width, a normal build), `check-rust.sh`, `check-history.sh` (author and committer identity, forbidden message lines, file scan per commit), `scan-files.sh <rev>` (reads NUL-separated paths on stdin; blocks keys, archives, databases, files over 1 MiB and secret-shaped text), `check-release-binary.sh` (the release binary must contain no `AGENT_APP_TEST_*` variable, no `__workspace-*`, `__e2e*` or `__report*` endpoint, and neither `AGENT_APP_CONFIG` nor `AGENT_APP_DATA_DIR`; matched by prefix), `e2e.sh` (webview sandbox assertions).
- **GUI tests** (real WebKit under Xvfb; debug build with `--features workspace-e2e`; each uses a fresh evidence directory and synthetic data): `test-rclone.sh` (fake rclone program), `test-webhook.sh` (fake curl program), `test-hook-signal.sh` (Claude and Codex signals and plan limits to a webhook and the "Needs you" list, fake curl and fake notify-send), `make-screenshots.sh` (regenerates the preview PNGs from synthetic data), `test-workspace.sh` (twice against one database; also checks that the removed commands are gone and runs the denied-command probe), `test-settings.sh`, `test-background.sh` (close-window behaviour: default close stops, background close hides and keeps a session, a second launch shows it, `--quit` stops it, a hidden app exits when its last session ends, a stale socket is replaced, SIGTERM to a hidden app takes the quit path, an unresponsive first instance does not block a start unless it holds the sessions store; window visibility is asserted with `xwininfo` from the dev shell; also part of `check-foundation.sh`), `test-live.sh` and `test-live-cancel.sh` (use `tests/live-cli-fixture.py` as a fake CLI; the live test also simulates a crash to check the Resume panel, uses a fixture git repository for "Changes in this project" and checks the Flow activity table), `test-notes.sh`, `test-claude-config.sh` (synthetic state file with fake secrets), `test-overlap.sh`.
- **CI helper:** `install-ci-nix.sh` installs a pinned Nix in CI runners (aborts anywhere else).
- **Packaging:** `build-appimage.sh` (portable build in a container), `build-appimage-nixos.sh` (standalone NixOS build, local only), `test-agentview-appimage.sh`, `test-appimage.sh`, `test-appimage-nixos.sh`, `package-source.sh`, `test-niri.sh` with `niri-smoke.py`.
- **Python tools:** `release.py`, `pre-pr-check.py`, `init-repo.py`, `make-icon.py`, `make-readme-assets.py`.

`check-foundation.sh` does not run the notes, Claude config or overlap GUI tests; run those yourself when you touch those pages.

## Test environment variables

The app reads its `AGENT_APP_TEST_*` variables only when built with `--features workspace-e2e`: `PHASE` (`first`, `restart`, `corrupt`, `future`), `WIDTH`, `LIVE`, `CANCEL`, `BG`, `CLAUDE`, `CODEX`, `CLAUDE_DIR`, `CLAUDE_JSON`, `PROJECT_ROOT`, `LAYOUT`, `THEME`, `SETTINGS`, `NOTES`, `OVERLAP`, `CCFG`, `CURL`, `NOTIFYSEND`, `POLL_MS`, `RCLONE`, `HOOKSIG`, `DIAG`, `SHOTS`, `WELCOME`, `CLOSE_BUSY`. `check-release-binary.sh` fails on any of these names in a release binary. `AGENT_APP_TEST_SCREEN` is read only by `test-overlap.sh` (the Xvfb screen size). `AGENT_APP_DATA_DIR` and `AGENT_APP_CONFIG` redirect storage in debug builds only. Packaging tests also use `AGENTVIEW_ISOLATE_STORE` and `AGENTVIEW_SOFTWARE_RENDER`.

The two Cargo features are `e2e` (sandbox test page and report endpoint) and `workspace-e2e` (implies `e2e`; adds `workspace_e2e.rs` and the embedded test scripts). Both write to the same debug binary, so build them one after the other.

## Test counts (at the time of writing)

Counted in the source, not from a test run. Python: 87 test methods in 6 files. Rust `#[test]` declarations: `core` 30, `workspace` 28, `sessions` 76 (one latency test is ignored by default), `src-tauri` 179. Thirteen JavaScript GUI test files in `tests/`, all embedded by `workspace_e2e.rs`; no script sets `AGENT_APP_TEST_DIAG`, so `diag-e2e.js` has no driver in `scripts/`.

## Nix, packaging and CI

- `flake.nix`: a default development shell (Rust, Python, Xvfb, ImageMagick, WebKitGTK and GTK libraries), a `niri` shell, the default package `agentview` (the native app with an `agentview` link, desktop entry and icon), and `fonts-conf` and `standalone-extras` for the standalone build. nixpkgs follows `nixos-unstable`, pinned by `flake.lock`.
- `packaging/`: `AppRun` (portable launcher), `AppRun-nixos` (Nix-store launcher using bubblewrap), the desktop entry and two container files.
- `.github/workflows/ci.yml`: one `checks` job on every push and pull request: history and file scan, the Python tests, then `check-rust.sh` in the Nix shell. It does not run the GUI scripts.
- `.github/workflows/release.yml`: on version tags or manual dispatch; runs `check-foundation.sh`, builds the source archive and AppImage, tests it, and can create a **draft** release only.
- `.githooks/pre-commit` scans staged files with `scan-files.sh`. Enable once with `git config core.hooksPath .githooks`.

`scripts/test-queue-adapter.sh` checks the queue adapter against a fixture lock folder (needs `jq`; no app).
