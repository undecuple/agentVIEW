#!/usr/bin/env bash
# Two-process GUI lifecycle test with synthetic CLI; no account/network/inference.
set -euo pipefail
cd "$(dirname "$0")/.."
run=${1:-$(mktemp -d /tmp/agentview-live.XXXXXX)}
mkdir -p "$run"; run=$(realpath "$run")
test ! -e "$run/data" || { echo 'Choose fresh evidence directory'; exit 2; }
mkdir -m700 "$run/data" "$run/config" "$run/alpha" "$run/beta" "$run/shared"
printf '# Shared note\nhello docs\n' > "$run/shared/readme.md"; printf 'SECRET=1\n' > "$run/shared/.env"
printf 'allow = []\n' > "$run/config/allowlist.toml"
chmod 600 "$run/config/allowlist.toml"
# alpha is a git repository with one commit and one untracked file, for the "Changes in this project" check
git -C "$run/alpha" init -q -b main && echo one > "$run/alpha/a.txt" && git -C "$run/alpha" add a.txt && git -C "$run/alpha" -c user.name=t -c user.email=125844332+test@users.noreply.github.com commit -q -m "fixture first commit" && echo two > "$run/alpha/new.txt"
# Fixed interpreter path from the pinned shell; no environment-selected CLI in release.
for provider in claude codex; do
  printf '#!%s\n' "$(command -v python3)" > "$run/$provider-fixture"
  tail -n +2 tests/live-cli-fixture.py >> "$run/$provider-fixture"; chmod 700 "$run/$provider-fixture"
done
export AGENT_APP_DATA_DIR="$run/data" AGENT_APP_CONFIG="$run/config/allowlist.toml"
export AGENT_APP_TEST_POLL_MS=300 AGENT_APP_TEST_LIVE=1 AGENT_APP_TEST_CLAUDE="$run/claude-fixture" AGENT_APP_TEST_CODEX="$run/codex-fixture" AGENT_APP_TEST_PROJECT_ROOT="$run"
export WEBKIT_DISABLE_COMPOSITING_MODE=1 WEBKIT_DISABLE_DMABUF_RENDERER=1 GDK_BACKEND=x11
mkdir -m700 "$run/data/signals"
for phase in first restart autoresume; do
  export AGENT_APP_TEST_PHASE="$phase"
  # A plan usage reading as a status line script writes it (7-day 87 %, 5-hour 40 %): the Usage pool bar reads it. Written again
  # at the start of each phase, so a slow run never sees a reading older than the 30 min after which it reads "unknown".
  printf '{"t":%s,"five":{"used_percentage":40,"resets_at":%s},"seven":{"used_percentage":87,"resets_at":%s}}' "$(date +%s)" "$(( $(date +%s) + 10000 ))" "$(( $(date +%s) + 200000 ))" > "$run/data/signals/claude-limits.json"
  # The second run left Claude running and closed: the app marks it as closed with the app; Codex was stopped by hand.
  if [ "$phase" = autoresume ]; then python3 -I - "$run/data/sessions/sessions.sqlite3" <<'PY'
import sqlite3,sys
c=sqlite3.connect(sys.argv[1]);rows=dict(c.execute("SELECT provider,status||'/'||coalesce(exit_info,'-') FROM sessions"))
assert rows=={'claude':'stopped/closed with the app','codex':'stopped/-'},rows
print("close marks:",rows)
# Two stale entries the third run must leave alone: one marked by an older close, one interrupted by an older crash. Their saved
# launch recipe is outdated, so a start refuses them (Register again) and nothing runs; the third close then clears both.
import uuid
c.row_factory=sqlite3.Row;src=dict(c.execute("SELECT * FROM sessions WHERE provider='codex'").fetchone())
for label,status,info in (('Stale marked','stopped','closed with the app'),('Stale interrupted','interrupted',None)):
  row={**src,'id':str(uuid.uuid4()),'label':label,'provider_session_id':str(uuid.uuid4()),'recipe':'outdated-recipe-fixture','status':status,'exit_info':info,'exit_at':None,'generation':''}
  c.execute(f"INSERT INTO sessions ({','.join(row)}) VALUES ({','.join('?'*len(row))})",list(row.values()))
# A third one interrupted after its identity was attempted but never saved: refused with "Open session" (identity review).
for label in ('Stale no id',):
  row={**src,'id':str(uuid.uuid4()),'label':label,'provider_session_id':None,'attempted':1,'status':'interrupted','exit_info':None,'exit_at':None,'generation':''}
  c.execute(f"INSERT INTO sessions ({','.join(row)}) VALUES ({','.join('?'*len(row))})",list(row.values()))
c.commit()
PY
  fi
  # Simulate a crash or reboot between the phases: sessions the app was running are found "interrupted" at the next start.
  if [ "$phase" = restart ]; then python3 -I - "$run/data/sessions/sessions.sqlite3" <<'PY'
import sqlite3,sys
c=sqlite3.connect(sys.argv[1]);c.execute("UPDATE sessions SET status='interrupted'");c.commit()
print("simulated crash:",c.execute("SELECT count(*) FROM sessions WHERE status='interrupted'").fetchone()[0],"sessions interrupted")
PY
  fi
  timeout --kill-after=10 120 xvfb-run -a -s '-screen 0 1440x1000x24' bash -c '
    "$1" > "$2" 2>&1 & pid=$!
    trap '\''kill "$pid" 2>/dev/null || true'\'' EXIT
    for i in {1..1000}; do
      for page in usage usage-daily usage-papercolor-dark usage-papercolor-light tabs board-dark board-light board-papercolor-light board-papercolor-dark live-papercolor-dark live-papercolor-light switcher-papercolor-dark switcher-papercolor-light; do
        if grep -q "WORKSPACE_E2E capture=$page" "$2" && [ ! -e "${3%.png}-$page.png" ]; then import -window root "${3%.png}-$page.png"; fi
      done
      if grep -q "WORKSPACE_E2E phase=" "$2"; then import -window root "$3"; break; fi
      kill -0 "$pid" 2>/dev/null || break
      sleep .1
    done
    wait "$pid"
  ' _ "$PWD/target/debug/agent-app" "$run/$phase.log" "$run/$phase.png" || { tail -45 "$run/$phase.log"; exit 1; }
  grep '^WORKSPACE_E2E ' "$run/$phase.log"
  grep -qx 'WORKSPACE_E2E result=pass' "$run/$phase.log"
done
python3 - "$run" <<'PY'
import json,sys
from pathlib import Path
run=Path(sys.argv[1])
a=json.loads((run/'alpha/.agentview-fixture.json').read_text())
b=json.loads((run/'beta/.agentview-fixture.json').read_text())
assert a['id']!=b['id'] and len(a['turns'])==len(b['turns'])==1
assert a['provider']=='claude' and b['provider']=='codex'
assert (run/'beta/.bootstrap-count').read_text()=='1'
assert b'SYNTHETIC_CONTENT_MUST_NOT_PERSIST' not in (run/'data/sessions/sessions.sqlite3').read_bytes()
print('GUI fixture isolation and no input replay: PASS')
PY
# Only the last close counts: the third run closed with Claude running and never ran the stale entries.
python3 -I - "$run/data/sessions/sessions.sqlite3" <<'PY'
import sqlite3,sys
c=sqlite3.connect(sys.argv[1]);rows=dict(c.execute("SELECT label,status||'/'||coalesce(exit_info,'-')||'/'||attempted FROM sessions WHERE label LIKE 'Stale%' OR provider='claude'"))
assert rows['Stale marked']=='stopped/-/1' and rows['Stale interrupted']=='stopped/-/1',rows
assert rows['Stale no id']=='interrupted/-/1',rows  # no saved ID: stays interrupted so its identity can still be reviewed
assert [v for k,v in rows.items() if not k.startswith('Stale')]==['stopped/closed with the app/1'],rows
print('Stale close marks cleared at the next close: PASS')
PY
echo "Live GUI checks: PASS ($run)"
# Consent-gated write: the page wrote HANDOFF.md into the fixture folder, and the backup holds the first version
[ "$(cat "$run/alpha/HANDOFF.md")" = "# Changed" ] || { echo "HANDOFF.md was not replaced"; exit 1; }
bk=$(ls "$run/data/backups"/*_HANDOFF.md | head -1); head -1 "$bk" | grep -q '^# Handoff: ' || { echo "backup should hold the first version (the handoff note)"; exit 1; }
[ "$(stat -c %a "$run/data/backups")" = 700 ] && [ "$(stat -c %a "$bk")" = 600 ] || { echo "backup modes wrong"; exit 1; }
test ! -e "$run/beta/HANDOFF.md" || { echo "wrote into the wrong folder"; exit 1; }
echo "Project file write + backup: PASS"
