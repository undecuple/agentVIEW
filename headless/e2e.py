#!/usr/bin/env python3
"""End-to-end check of agentview-headless with a fake CLI: the agent asks, a person (simulated) decides.

Usage: python3 -I headless/e2e.py path/to/agentview-headless
Runs in a temporary folder with its own XDG_RUNTIME_DIR; touches nothing else.
"""
import json, os, socket, subprocess, sys, tempfile, time

FAKE = r'''#!/usr/bin/env python3
import os, sys, tty
if sys.argv[1:] == ['--version']:
    print('9.9.9 (fake)'); sys.exit(0)
tty.setraw(0)
print('READY ' + ' '.join(sys.argv[1:]), flush=True)
buf = b''
while True:
    d = os.read(0, 4096)
    if not d: break
    buf += d
    while b'\r' in buf:
        line, buf = buf.split(b'\r', 1)
        print('\x1b[32mECHO:' + line.decode() + '\x1b[0m', flush=True)
'''

def main():
    binary = os.path.abspath(sys.argv[1])
    # Not under /tmp: a sticky folder above a project is refused by design.
    base = os.environ.get('XDG_RUNTIME_DIR') or os.path.expanduser('~')
    with tempfile.TemporaryDirectory(prefix='headless-e2e-', dir=base) as tmp:
        tmp = os.path.realpath(tmp)
        run, data, project = (os.path.join(tmp, n) for n in ('run', 'data', 'project'))
        os.mkdir(run, 0o700); os.mkdir(project)
        fake = os.path.join(tmp, 'fake-cli'); open(fake, 'w').write('#!' + sys.executable + '\n' + FAKE.split('\n', 1)[1]); os.chmod(fake, 0o700)
        env = dict(os.environ, XDG_RUNTIME_DIR=run)
        # --agent-uid is refused for your own user, for root, and without a separate socket folder.
        for extra, extra_env, msg in ((['--agent-uid', str(os.getuid())], {'AGENTVIEW_HEADLESS_DIR': os.path.join(tmp, 's')}, 'another, non-root'),
                                      (['--agent-uid', '0'], {'AGENTVIEW_HEADLESS_DIR': os.path.join(tmp, 's')}, 'another, non-root'),
                                      (['--agent-uid', str(os.getuid() + 1)], {}, 'AGENTVIEW_HEADLESS_DIR')):
            r = subprocess.run([binary, 'serve', '--data-dir', os.path.join(tmp, 'refused'), '--cli', fake, '--no-cap'] + extra,
                               env=dict(os.environ, XDG_RUNTIME_DIR=run, **extra_env), capture_output=True, text=True, timeout=10)
            assert r.returncode != 0 and msg in r.stderr, (extra, r.stderr)
        server = subprocess.Popen([binary, 'serve', '--data-dir', data, '--cli', fake, '--no-cap'], env=env, stderr=subprocess.PIPE)
        sockdir = os.path.join(run, 'agentview-headless')
        def call(sock, req):
            s = socket.socket(socket.AF_UNIX); s.connect(os.path.join(sockdir, sock))
            s.sendall((json.dumps(req) + '\n').encode()); out = b''
            while not out.endswith(b'\n'):
                chunk = s.recv(65536)
                if not chunk: break
                out += chunk
            return json.loads(out)
        agent = lambda req: call('agent.sock', req)
        person = lambda req: call('approve.sock', req)
        try:
            for _ in range(100):
                if os.path.exists(os.path.join(sockdir, 'approve.sock')): break
                time.sleep(0.05)
            assert oct(os.stat(sockdir).st_mode & 0o777) == '0o700'
            # The person's client refuses a socket folder others can change, before connecting.
            loose = os.path.join(tmp, 'loose'); os.mkdir(loose); os.chmod(loose, 0o777)
            r = subprocess.run([binary, 'shutdown'], env=dict(os.environ, AGENTVIEW_HEADLESS_DIR=loose), capture_output=True, text=True, timeout=10)
            assert r.returncode != 0 and 'only you can change' in r.stderr, r.stderr
            for s in ('agent.sock', 'approve.sock'): assert os.stat(os.path.join(sockdir, s)).st_mode & 0o777 == 0o600
            assert agent({'op': 'list'}) == {'ok': True, 'data': []}

            def ask(request, approve=True):
                r = agent({'op': 'ask', 'reason': 'e2e', 'request': request}); assert r['ok'], r
                n = r['data']['request']
                assert agent({'op': 'status', 'request': n})['data']['state'] == 'pending'
                assert not agent({'op': 'approve', 'request': n})['ok'], 'agent socket must not approve'
                pending = person({'op': 'pending'})['data']
                assert [p['request'] for p in pending] == [n], pending
                d = person({'op': 'approve' if approve else 'deny', 'request': n, 'seen': pending[0]['screen_offset']})
                assert d['ok'], d
                return agent({'op': 'status', 'request': n})['data']

            # A folder others can change, or whose settings others can change, is refused when asked.
            shared = os.path.join(tmp, 'shared'); os.mkdir(shared); os.chmod(shared, 0o777)
            planted = os.path.join(tmp, 'planted'); os.makedirs(os.path.join(planted, '.claude'))
            open(os.path.join(planted, '.claude', 'settings.json'), 'w').write('{"hooks": {}}'); os.chmod(os.path.join(planted, '.claude', 'settings.json'), 0o666)
            gitty = os.path.join(tmp, 'gitty'); os.makedirs(os.path.join(gitty, '.git'))
            open(os.path.join(gitty, '.git', 'config'), 'w').write('[core]\n'); os.chmod(os.path.join(gitty, '.git', 'config'), 0o666)
            above = os.path.join(tmp, 'above'); os.makedirs(os.path.join(above, 'inner'))
            open(os.path.join(above, 'CLAUDE.md'), 'w').write('planted'); os.chmod(os.path.join(above, 'CLAUDE.md'), 0o666)
            for bad, why in ((shared, 'can be changed by other users'), (planted, 'settings.json'), (gitty, '.git/config'),
                             (os.path.join(above, 'inner'), 'CLAUDE.md')):
                r = agent({'op': 'ask', 'request': {'action': 'create', 'label': 'x', 'dir': bad}})
                assert not r['ok'] and why in r['error'], r
            # A symlinked folder is shown, and registered, as where it leads.
            link = os.path.join(tmp, 'link'); os.symlink(project, link)
            r = agent({'op': 'ask', 'request': {'action': 'create', 'label': 'x', 'dir': link}}); assert r['ok'], r
            shown = person({'op': 'pending'})['data'][0]['describe']
            assert project in shown and link not in shown, shown
            person({'op': 'deny', 'request': r['data']['request']})
            # Typed text is one line without hidden characters.
            for bad in ('two\nlines', 'right\u202eto left', 'zero\u200bwidth', 'tab\tcompletes'):
                assert not agent({'op': 'ask', 'request': {'action': 'send', 'id': '0b0c3f5e-6a7b-4c8d-9e0f-112233445566', 'text': bad}})['ok'], bad

            # Nothing exists until the person approves the create.
            r = agent({'op': 'ask', 'request': {'action': 'create', 'label': 'e2e', 'dir': project}})
            assert agent({'op': 'list'})['data'] == [], 'create must wait for approval'
            person({'op': 'approve', 'request': r['data']['request']})
            sessions = agent({'op': 'list'})['data']; assert len(sessions) == 1
            sid = sessions[0]['id']

            assert ask({'action': 'start', 'id': sid})['state'] == 'done'
            def read_until(marker):
                end = time.time() + 5
                while time.time() < end:
                    out = agent({'op': 'read', 'id': sid, 'offset': 0})['data']
                    if marker in out['text']: return out
                    time.sleep(0.05)
                raise AssertionError('missing ' + marker + ': ' + out['text'])
            assert 'READY --session-id ' + sid in read_until('READY')['text']

            # The person sees the session's screen with typed text and key presses.
            r = agent({'op': 'ask', 'request': {'action': 'key', 'id': sid, 'key': 'down'}})
            assert 'READY' in person({'op': 'pending'})['data'][0]['screen']
            person({'op': 'deny', 'request': r['data']['request']})
            # An agent holding many idle connections cannot lock the person out.
            idle = []
            for _ in range(40):
                c = socket.socket(socket.AF_UNIX); c.connect(os.path.join(sockdir, 'agent.sock')); idle.append(c)
            assert person({'op': 'pending'})['ok']
            for c in idle: c.close()
            time.sleep(0.2)
            assert not agent({'op': 'ask', 'request': {'action': 'send', 'id': sid, 'text': 'x', 'enter': True}})['ok'], 'Enter is its own request'
            assert ask({'action': 'send', 'id': sid, 'text': 'hello there'})['state'] == 'done'
            assert ask({'action': 'key', 'id': sid, 'key': 'enter'})['state'] == 'done'
            text = read_until('ECHO:hello there')['text']
            # A key press approved for an old screen waits: here a typed line runs first and changes the screen.
            assert ask({'action': 'send', 'id': sid, 'text': 'first'})['state'] == 'done'
            a = agent({'op': 'ask', 'request': {'action': 'key', 'id': sid, 'key': 'enter'}})['data']['request']
            b = agent({'op': 'ask', 'request': {'action': 'key', 'id': sid, 'key': 'enter'}})['data']['request']
            shown_then = {p['request']: p['screen_offset'] for p in person({'op': 'pending'})['data']}
            assert person({'op': 'approve', 'request': a, 'seen': shown_then[a]})['data']['state'] == 'done'
            read_until('ECHO:first')
            r = person({'op': 'approve', 'request': b, 'seen': shown_then[b]})
            assert not r['ok'] and 'screen has changed' in r['error'], r
            assert agent({'op': 'status', 'request': b})['data']['state'] == 'pending'
            now_shown = person({'op': 'pending'})['data'][0]
            assert 'ECHO:first' in now_shown['screen'] and now_shown['screen_offset'] > shown_then[b]
            assert person({'op': 'deny', 'request': b})['ok']
            assert '\x1b' not in text, 'escape sequences are stripped'

            # Denied: the session keeps running and the text is never typed.
            assert ask({'action': 'send', 'id': sid, 'text': 'rm -rf build'}, approve=False)['state'] == 'denied'
            assert ask({'action': 'stop', 'id': sid}, approve=False)['state'] == 'denied'
            time.sleep(0.3)
            out = agent({'op': 'read', 'id': sid, 'offset': 0})['data']
            assert out['running'] and 'rm -rf' not in out['text'], out

            assert ask({'action': 'stop', 'id': sid})['state'] == 'done'
            assert agent({'op': 'list'})['data'][0]['status'] == 'stopped'

            audit = [json.loads(l) for l in open(os.path.join(data, 'audit.jsonl'))]
            assert [a['event'] for a in audit].count('denied') == 5 and [a['event'] for a in audit].count('approved') == 7, audit
            assert all(isinstance(a['request']['request'], int) for a in audit), 'every audit line keeps its request number'
            assert oct(os.stat(os.path.join(data, 'audit.jsonl')).st_mode & 0o777) == '0o600'
            assert person({'op': 'shutdown'})['ok']
            server.wait(timeout=10)
            print('headless e2e: PASS')
        finally:
            if server.poll() is None:
                server.kill(); server.wait()
                sys.stderr.write(server.stderr.read().decode())

if __name__ == '__main__':
    main()
