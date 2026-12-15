# Local token measurements

Status: implemented (the page is Token usage in the sidebar; the look has since changed to the current themes); authenticated
provider counter verification remains deferred. Source map:
[Claude architecture checkpoints](DESIGN-tauri.md), [session lifecycle](SHARED-SESSIONS.md),
and [observability plan](INTEGRATIONS.md). The preceding preview deliberately
showed all telemetry as Unavailable; that remains the fallback for absent data.

## Scope

The Usage view covers registered app-managed Claude Code and Codex sessions.
Coordinator labels come from those live records, not the simulated hierarchy.
Opening the view reads saved SQLite measurements. **Refresh local usage** reads
matching native session records without launching a CLI or sending a model turn.
An optional timed refresh (every 60, 300 or 900 seconds; manual by default)
runs only while the page is shown and the window is focused.
Provider home paths come from the native process environment; web content cannot
choose an arbitrary source path. No global settings or login files are changed.

Only usage metadata is retained. Prompts, answers, tool arguments, terminal text,
credentials and account details are not copied into the measurement store or UI.
Source records may contain conversation text; parsing discards it. This is local
reported usage, not an independently verified billing receipt.

## Counters and periods

Input includes reported cache reads and cache writes; cache columns are subsets.
Total is input plus output. Claude's raw ordinary input excludes both cache
categories, whereas Codex's cached input is already a subset of its input.
Unsupported or missing counters remain Unavailable rather than a measured zero.
Provider cards show reported subtotals with session coverage; they do not claim
complete machine-wide usage. A Claude session's totals include its subagents and
workflow agents (see Sources); unrelated sessions are outside this milestone.

Session totals, provider subtotals and daily UTC measurements can be filtered by
provider and all recorded time/today/last 7/last 30 days. Days without a measurement
are not filled with zero. Source state, last check and last measurement appear
per session. Historical measurements remain distinguishable from current checks.

## Plan pool and context

The top of the page is the plan pool: the 7-day window (and the 5-hour one when
the reading has it) as Claude Code last reported it to its status line, through
the one-line snippet in Settings › Notifications › Plan limits. It is never
estimated: "unknown" when the reading is older than 30 minutes or its reset
time has passed, "n/a" with no reading. The bar has marks at 85 % and 90 %: above 85 % it reads "high"
with a text-colour fill (never louder than "needs you"), above 90 % "near limit" in the error colour. The page
re-reads that 4 KB file every 30 s while it is shown, so the age stays current.
The Board has no pool column of its own: its plan figure is the 7-day part of the
machine line, read from the same file with the same 30-minute rule and the same
"high" / "near limit" word, so the two never disagree.

Each session row also shows its context: the input (with cache reads and writes)
of the newest measured Claude reply, or Codex's `last_token_usage.input_tokens`.
It is a figure from the log, never a sum or an estimate; above 250k it reads
"high", the word with a text-colour fill. It is stored as one extra key in the saved totals
JSON, so older app versions read and write the same rows. The Board shows the
same figure in an optional Context column (only once a session has one). While
the Board is shown and the window is active it refreshes on the interval of
Settings › Token usage › Refresh while visible, never more often than once every
5 minutes, and not at all with "Manual only" (the default), where it shows the
saved readings. Due is counted from the newest saved check, including one from
before a restart or from the Usage page, so starting the app is not a refresh by
itself. On the Board a high context is the word "high" in plain text. Times are relative ("12m ago"), with the
absolute time in the tooltip.

Actual API spend and estimated monetary cost remain unavailable. Tokens do not
establish a subscription percentage, and this view does not read credentials or
query billing endpoints.

## Sources and verification

The Claude adapter reads an exact project/session JSONL file. Its supported
counter subset is ordinary input, cache reads and cache writes, deduplicated by
message identity, plus output: the largest output value logged for each message. A message belongs to the UTC day of its first numeric record.
Later coherent revisions update its counts; conflicting cache distributions are
rejected. Ignored lower/equal replays cannot freshen the retained measurement time. **Claude output and total are lower bounds**, shown as "at least" (≥): a reliable final
output contract for this internal transcript format has not been established, and Claude Code can log less output than it used. A missing counter is still Unavailable.
The [SDK cost guide](https://platform.claude.com/docs/en/agent-sdk/cost-tracking)
warns that per-step output values can be placeholders; this is not proof that
every on-disk transcript has that behavior, so no broader claim is made.

New Codex sessions bind the exact rollout path returned by native bootstrap.
Older app records without that binding remain source_not_bound; refresh does not
search all sessions or bootstrap another thread. Cumulative token snapshots are
reconciled rather than summed, with timestamped differences attributed to UTC
days. Cached input is a subset; reasoning tokens are not added again to output.

These are versioned internal formats, not guaranteed provider APIs. Malformed,
changed, missing, ambiguous or unsupported sources must fail visibly and retain
historical values without inventing fresh usage. Custom Claude project directory
names and unsupported path encodings are not discovered by a global scan.

A log is read in full once and after that only its new lines. The app saves where
the last complete line ended, a hash of the 4 KiB before that point, and the
running figures (message IDs, times and numbers, never content). It resumes only
when the file, the conversation and those bytes are unchanged, and otherwise
reads from the start. A first read of a long log is spread over refreshes, at most
256 MiB of one log and 1 GiB in all per refresh; until it is finished the session
shows that it is still being read, and no partial figures. A refresh that has
used its budget leaves the remaining logs for the next one. Only lines that can
carry usage are parsed. A Claude reply is final once 4,096 newer messages have
followed it, and a later copy of it is not counted again.

Read bounds are 16 MiB per JSONL line and 4,096 daily buckets. Reaching a bound
preserves saved readings with a visible source status; it does not silently
truncate totals.

A Claude reply must carry the session's own ID and a working folder that is the
project folder or a folder below it (a worktree or subfolder); any other folder
is an identity mismatch.

Claude Code writes each subagent's turns to its own log in the session's folder,
`<session>/subagents/agent-<id>.jsonl`, and a workflow's agents to
`<session>/subagents/workflows/<run>/agent-<id>.jsonl`. These are counted with the
session, each with its own cursor; in a busy session they can be more than half
its input. In such a log only side-chain replies count, and each
must also carry the log's agent ID. The main log counts only its own turns, so
nothing is counted twice. Linked folders and linked logs are not followed. If
Claude Code later deletes a subagent log, the figures already read from it are
kept, so totals do not go down. The context figure is always the main
conversation's. Replies from the `<synthetic>` model (Claude Code's local
placeholders, such as an interrupted turn) are not model calls and are not
counted.
Each per-session counter is capped at 10^12 so aggregates across the maximum
64 managed sessions remain exact JavaScript integers. Refresh checks cancellation
between chunks. Linux `openat2` refuses symlinks/escapes; no unsafe fallback is used.
Source replacement, shrinkage, counter decreases and identity mismatch retain
historical readings rather than silently rebasing a conversation.

Accounting follows the saved native ID. When a Claude session continues a
different conversation of the same project folder inside the terminal, the app
switches the saved ID itself only while the session runs and the newer
conversation is unambiguous. Otherwise it offers the newer conversation for the
person to pick. Codex usage stays with the rollout bound at bootstrap.
A reading is kept with the native ID it measured. When the saved ID changes (a
follow or its undo), the next refresh moves the old conversation's reading to a
history table keyed by session and conversation, and reads the newly saved
conversation on its own (or brings back its kept reading, with its file identity,
after an undo). Nothing is deleted: earlier conversations stay counted in the
session's totals, the daily table and the provider cards (the row says "+N
earlier conversations"), while the status, times and context are the current
conversation's only, so the Board never shows the previous conversation's context
or its "high" flag. Removing the session removes its kept readings too.

Official references consulted for this milestone:

- [Claude session storage](https://code.claude.com/docs/en/sessions#where-transcripts-are-stored)
- [Claude token semantics](https://code.claude.com/docs/en/monitoring-usage#token-counter)
- [Codex App Server](https://learn.chatgpt.com/docs/app-server) and installed generated protocol schema

Acceptance includes duplicate and streaming revisions, restart, missing sources,
invalid identity/numbers, daily attribution and independent backend/integration
refutation. Synthetic GUI fixtures must never be presented as authenticated
provider turns. Authenticated native-TUI recovery remains a separate deferred gate.

## Candidate evidence

- Evidence snapshot at the time (current counts are in code-map/BUILD-TEST.md): pinned foundation runner passed 74 Python tests, 23 core Rust tests, 28 session
  tests and 8 workspace tests, viewer policy, Documents isolation from all 15
  commands, native-close cancellation, hierarchy/usage persistence and mixed
  provider session GUI checks at normal and 640-pixel widths.
- After the final freshness correction, all 10 current usage regressions passed
  (19 unchanged session tests filtered). This is an incremental check, not a
  second full-suite run. The normal binary was rebuilt by the foundation runner;
  the final candidate was then rebuilt for Niri checks.
- Independent backend refutation ran eight earlier usage tests and a separate
  public-API probe for identity, duplicate/partial records, missing/truncated
  sources, reopening, counter resets, cache coherence and numeric-only persistence.
  It inspected the final timestamp/partial-status changes; root ran those tests.
- Independent integration review challenged aggregate coverage and stale display
  claims. Provider breakdowns and daily cells now show counter-specific coverage,
  and real GUI assertions verify retained values/status/time after a source goes
  missing, partial Claude counters, UTC filters and refresh deduplication.

Actual private-display previews: [usage overview](agentview-usage-preview.png) and
[daily breakdown](agentview-usage-daily-preview.png). **All displayed counts are
synthetic fixture data**, not measurements from an authenticated conversation.
No personal transcripts, credentials, login changes, model turns or billing calls
were used. Internal format compatibility is conditional on the documented shapes;
authenticated native-TUI recovery and real counter reconciliation remain unverified.

The final native session fixture passed Niri 26.04 at 55%/100% columns and
100/125/150/200% scaling, with real child PTY dimensions observed after resize.
Usage tables separately passed the 640-pixel no-page-overflow assertion. This
is software-rendered Linux evidence; physical IME/clipboard, monitor transitions
and hardware performance remain outside the checks.

### Empty-record correction

The final bounded follow-up ignores records with no supported numeric counters
before assigning a message day or cumulative baseline. Empty/unsupported-only
Claude records cannot poison otherwise known totals; empty Codex snapshots cannot
consume the first numeric daily measurement. Reported zero counters remain valid
measurements. Both provider regression cases reproduced failure before the fix
and passed afterward, including independent focused refutation. The current
usage suite now has 12 tests (19 unchanged session tests filtered); root reran
that focused suite and rebuilt the normal app before packaging the final revision.
Prior full foundation, GUI captures and Niri checks remain the preceding evidence;
UI and non-usage lifecycle code did not change in this correction.
