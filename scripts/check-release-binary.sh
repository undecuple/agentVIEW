#!/usr/bin/env bash
# The release binary must not contain the debug-only overrides or the e2e page and report endpoints.
# Matched by prefix, so a new test variable or test endpoint is covered without editing this list: any AGENT_APP_TEST_*
# variable, any __workspace-* / __e2e* / __report* endpoint, and the two debug-only overrides AGENT_APP_CONFIG and
# AGENT_APP_DATA_DIR.
set -u
bin=${1:-target/release/agent-app}
[ -f "$bin" ] || { echo "build first: cargo build --release -p agent-app"; exit 2; }
# Strings in the binary are packed without separators, so a match is split again at each prefix; a reported name can
# carry a few characters of the string stored after it.
found=$(grep -aoE 'AGENT_APP_TEST_[A-Z0-9_]*|AGENT_APP_CONFIG|AGENT_APP_DATA_DIR|__workspace-[a-z0-9-]*|__e2e[a-z0-9_-]*|__report[a-z0-9_-]*' -- "$bin" \
  | sed 's/\(.\)\(AGENT_APP_TEST_\)/\1\n\2/g' | sort -u)
fail=0
while IFS= read -r s; do [ -n "$s" ] && { echo "FOUND in release binary: $s"; fail=1; }; done <<< "$found"
echo "release binary check: $([ $fail = 0 ] && echo PASS || echo FAIL)"
exit $fail
