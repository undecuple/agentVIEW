# App preferences and colour themes

Status: implemented and covered by GUI tests. Reuses
[Claude architecture checkpoints](DESIGN-tauri.md), [session boundaries](SHARED-SESSIONS.md)
and [usage source contracts](USAGE.md).

## Scope and persistence

Settings cover app appearance, what closing the window does (stop sessions and quit by default, or keep running sessions in the background; see [live sessions](LIVE-SESSIONS.md)), an export/import bundle of preferences and notes, startup page (the Board by default; a saved choice such as Overview is kept; a saved page that was taken out of the app, such as Agents, Git or Pre-PR review, opens the Board when it is read, from the stored preferences or a bundle)/preferred provider, remembered
session filters, terminal font/blink/bounded in-memory scrollback,
usage defaults/optional visible-page refresh, editable/reorderable quick
presets, following inspected Claude Code and Codex updates (on by default) and
resuming sessions when the app starts (off by default). Defaults never start,
resume, authenticate or configure a provider. The last CLI inspection per
provider is remembered in the sessions store, not in these preferences; the
Forget button deletes it.
Native provider models, permissions, login and global instruction files stay
outside this preference schema.

Preferences are versioned JSON in the app-owned workspace SQLite store. Saves
use revisions: a stale form cannot overwrite a newer save. Invalid values and
terminal control/separator characters are refused. Missing preferences use
factory defaults without a write. Damaged supported preferences require explicit
Restore app defaults and retain their original bounded record in private storage.
Newer formats, oversized records and invalid metadata remain read-only. Duplicate
JSON keys cannot conceal a newer format. Recovery never resets project/session
or conversation records.

Appearance and terminal changes apply after Save. Startup page/provider defaults
take effect predictably without a CLI launch. Only the separate opt-in "Resume
sessions when the app starts" launches sessions at startup. Usage refresh is manual by default;
opt-in intervals are 60/300/900 seconds and run only while Usage is visible and
the window is focused. There is no background system schedule. Preset buttons
always paste without Enter; adding a preset does not grant tool permissions.
Preset text is saved locally and excluded from diagnostics.

Settings › Machine holds what the Board's machine line watches besides load and
memory: up to 8 folders whose free space it shows and one lock folder whose
entries it counts (nothing in it is opened or followed). Entry names show on
hover only when the lock folder belongs to you and nobody else can write to it
(checked on the opened folder); names matching a deny rule are left out and
token-like text is redacted. Any other folder shows its count only, and a listing
that fails reads as n/a, never as a count. Both are empty by default. Paths must
be absolute and canonical, with no space at either end (refused, not trimmed); a symlink, or a
path through one, is refused when it is saved and again on every read (each part
of the path is opened in turn without following a symlink). They are
saved with the other preferences, left out of export bundles (an import keeps the
ones set on this computer) and out of diagnostics. The line is read with the
Board's session states (every 5 s at most) while the Board is shown and the
window is visible; it has no timer of its own. Each folder is read on its own
probe thread and waited for at most 2 s; a folder that does not answer (a stalled
network mount, say) reads as n/a, never has more than one read outstanding, and
at most 9 probe threads exist at once. A save waits the same 2 s per new folder
and fails if one does not answer.

## Palette and artwork

There are four palettes plus System, all in `ui/terminal.css`. Dark (the default) is Molokai-inspired: light text on charcoal #1b1d1e
with a soft pink #f08cb0 accent; Light is its light counterpart. A few soft background tints come from
[Cyberdream](https://github.com/scottmckendry/cyberdream.nvim/blob/eafadf5712e447bb813f8f7eab8012d1391fdba2/lua/cyberdream/colors.lua).
PaperColor Light and Dark are additional choices. Each has matching status colors. Muted text and surface shades are adjusted for application
readability. System mode follows the OS color-scheme preference. The established
layout and original lettering/icon geometry are retained.

Deterministic icon/banner/divider/social generators emit matching dark and light
assets. README pictures select the matching banner/divider automatically.
Cyberdream attribution is retained in assets/cyberdream-LICENSE.txt and included
with packaged licenses. Artwork derives from checked-in deterministic geometry, with no runtime downloads.

## About and diagnostics

About displays app/platform/storage information and conventional numeric CLI
versions saved with registered sessions. It does not probe executables or read
credentials. Diagnostic export projects a bounded JSON report of app version,
preference health, appearance/terminal settings and safe numeric version strings.
It excludes prompts, conversations, session IDs, filesystem paths, account details
and credential values. Export writes a new private file beneath app-owned exports;
web content supplies no destination path. The report preview is shown before sharing.

## Acceptance

Backend validation/recovery/CAS and duplicate-key controls have a distinct refuter.
Root integration has a separate terminal refuter. GUI coverage must include restart,
preference application, stale drafts, quick-paste safety, light/dark rendering,
visible-only scheduling, diagnostic privacy and Documents isolation. Narrow/Niri
captures and exact-head AppImage/source packages follow final review.

## Themes
Dark is a Molokai-inspired palette on `#1b1d1e` with a soft pink `#f08cb0` accent; Light is its light counterpart. PaperColor Light's amber (`--yellow`, the needs-you colour) is `#7a6100`, 5.1:1 on its background. PaperColor Light and PaperColor Dark are additional choices, inspired by the vim colour scheme PaperColor (MIT). Only colour values are used as inspiration; no code or assets were copied from these schemes. The setting values are `dark`, `light`, `system`, `papercolor-light` and `papercolor-dark`.
