# agentview-headless (proof of concept)

agentVIEW's session manager without a window. An agent drives it over a local socket. Every change needs a person's approval first.

```
agentview-headless serve [--data-dir DIR] [--cli PATH] [--no-cap] [--agent-uid UID]
agentview-headless agent '{"op":"list"}'
agentview-headless review [--watch]
agentview-headless shutdown
```

## How it works

- `serve` opens its own session store. The default is `~/.local/share/agent-app-headless`, so it never takes the desktop app's sessions or its lock.
  - It inspects the CLI once (`--cli`, or `claude` on PATH) and starts sessions the same way the app does.
  - Each session gets its own systemd scope. Sessions are capped at half of RAM unless `--no-cap` is given.
- There are two sockets, both in `$XDG_RUNTIME_DIR/agentview-headless/`. The folder is mode 0700 and each socket is mode 0600. Each socket answers only peers with the same user ID.
  - **agent.sock** is for the agent:
    - `list`, `read {id, offset}` (terminal output with escape sequences removed), `status {request}` and `requests` answer at once;
    - `ask {request, reason}` only queues a request.
  - **approve.sock** is for the person:
    - `pending` and `history`;
    - `approve {request, seen}` runs the action at once and stores its result; `deny {request}` refuses it. For typed text and key presses, `seen` must be the `screen_offset` that `pending` showed; if the screen has moved on since, the request stays pending;
    - `shutdown`.
- Requests an agent can make:

  | Request | Effect once approved |
  |---|---|
  | `create {label, dir}` | registers a session in an existing folder (see the folder rule below) |
  | `start {id}` | starts or resumes it, with the exact ID |
  | `stop {id}` | stops it |
  | `send {id, text}` | types one line of text, without Enter |
  | `remove {id}` | removes the record |
  | `key {id, key}` | presses one named key: enter, escape, up, down, left, right, tab, backspace or ctrl_c. A prompt is a `send` and then a `key enter`, approved one after the other: typed text can itself change the screen (answer a dialog, open a menu), so Enter is approved against the screen as it is then |

- Limits on requests:
  - Requests are validated when they are made. Typed text is one line of at most 4 KB. It may not contain control or escape characters (tab included: use the `tab` key), or invisible format characters such as bidirectional overrides and zero-width spaces. Labels and folders follow the same rule.
  - **Folder rule.** The CLI reads settings, hooks and instructions from the project folder and the folders above it, and runs git there. So `create` and `start` are refused unless all of these hold:
    - the folder, and every folder above it, is owned by you or root and writable by no one else. That rules out projects under /tmp and other sticky folders: anyone may add a `CLAUDE.md` there after the check;
    - in each of them, `.claude/`, `.mcp.json`, `CLAUDE.md`, `CLAUDE.local.md`, `AGENTS.md` and `.git/` (its `config`, `hooks/` and `info/`) follow the same rule and are not symlinks. In the project folder `.claude/` is checked all the way down, above it only its first level;
    - the folder is not a linked git worktree or submodule (a `.git` file): where those point is not checked.
  - The folder is resolved (symlinks, `..`) when the agent asks, and the person is shown the resolved path. Both checks run again at approval; if the answer differs, nothing runs.
  - At most 16 requests can wait at once. A request that waits 10 minutes expires.
  - A decided request can't be decided again.
- `review` reads each pending request in full and asks `Approve? [y/N]` on `/dev/tty`. The default answer is no.
  - For a `send`, it shows the exact text that would be typed, after `| `, and its length.
  - For a `send` or a `key`, it first shows the last lines of the session's screen, so the person sees what an Enter or a menu key would answer. It asks about one request at a time, fetched just before asking, and the approval names that screen.
  - Every request about a session also shows the session's label and folder.
  - Characters that could move the cursor or fake a prompt are shown as `?`. Anything typed before the question appears is thrown away.
  - `review` and `shutdown` talk only to a socket folder only you can change, and only to a server running as you. (`agent` may run as the agent's own user, so it does not check.)
- If only part of the typed text reaches the terminal, the request fails.
- An agent can hold at most 32 connections on its socket, and each has 10 seconds to send its line. The person's socket has its own limit.
- Every request, decision, expiry and result is added to `audit.jsonl` (mode 0600) in the data folder.

## Example (agent side)

```
agentview-headless agent '{"op":"ask","reason":"run the tests","request":{"action":"send","id":"<id>","text":"run the tests"}}'
# -> {"ok":true,"data":{"request":3,"state":"pending",...}}
agentview-headless agent '{"op":"ask","reason":"submit it","request":{"action":"key","id":"<id>","key":"enter"}}'
agentview-headless agent '{"op":"status","request":3}'
agentview-headless agent '{"op":"read","id":"<id>","offset":0}'
```

## Honest limits (proof of concept)

- **The approval is a real boundary only when the agent runs as a different user** (`--agent-uid`).
  - Without that option, both sockets accept only your own user ID. An agent running as you can reach approve.sock, or run any command you could.
  - With `--agent-uid UID` and `AGENTVIEW_HEADLESS_DIR=/some/folder`:
    - the folder is mode 0711;
    - agent.sock is mode 0666 but accepts only you and that user ID;
    - approve.sock is mode 0600 and accepts only you.
  - The server refuses `--agent-uid` set to your own user ID or to root, and refuses it without the separate folder.
  - Run the agent as that user, for example in a systemd unit with `User=`, and give it `AGENTVIEW_HEADLESS_DIR`.
  - The data folder and audit log stay yours (mode 0700 and 0600).
  - Put `AGENTVIEW_HEADLESS_DIR` where only you can create files (not directly in /tmp): if the agent creates it first, the server refuses to start.
  - Sessions still run as you: what an approved `send` types runs with your rights. That is why every request is shown in full.
  - The folder rule checks the files the CLI and git read at startup, by name. It does not follow what they point to:
    - files a `CLAUDE.md` imports with `@`;
    - scripts a hook or MCP command runs;
    - git `include.path`, `includeIf` and `core.hooksPath` (for example `.husky/`);
    - `.gitattributes` filters and `.lfsconfig`;
    - `CLAUDE.md` and `.claude/` in subfolders, which the CLI loads when it works there.
  - Any other file in the project may have been written by the agent, if it could ever write there. With a separate agent user, approve sessions only in folders that user has never been able to write to; the folder rule is a backstop, not a scan.
  - Typed text is shown in full, but some leading characters change its meaning in the CLI: `!` runs a shell command, `/` a command and `@` names a file, and a trailing `\` makes Enter a new line.
  - Not yet tested with a real second user: the build box has only one. The unit test checks the decision for each socket; the e2e test checks the refusals.
- No desktop or phone prompt yet: approval happens in a terminal.
  - Next steps: a desktop notification with Approve and Deny, or a "Requests" panel in agentVIEW itself.
- Requests and history live in memory. A restart clears them; the audit log stays.
- Claude Code only. Codex sessions and Remote Control are not wired up.
- `read` returns the terminal output with escape sequences removed, not a rendered screen.
  - A full-screen terminal app redraws in place, so the text is partly run together. Waiting for a marker works; reading a long reply word for word does not. The screen lines shown to the person have the same limit.
  - Next step: a terminal-screen model, so `read` returns the screen as a person sees it.
- Requests are handled one at a time. An agent sending many requests can slow the person's socket down, though not lock it out.
- One JSON line per connection. There is no streaming; agents poll `read` with `next_offset`.

## Tests

Tried by hand with real sessions, every step an approved request (the trust menu came up in the first run only):
  - create and start;
  - the folder-trust menu answered with `key` down and enter;
  - the prompt typed with `send`, then submitted with `key enter`;
  - the reply appeared on screen and in the session's own log;
  - stop.

- `cargo test -p agent-app-headless`: the queue and both protocols, with a fake manager.
- `python3 -I headless/e2e.py target/debug/agentview-headless`: a real server with a fake CLI in a temporary folder:
  - create, start, send and stop all wait for approval;
  - the agent socket cannot approve;
  - denied text is never typed;
  - escape sequences are removed;
  - socket and audit-log modes are checked;
  - audit-log counts are checked.
